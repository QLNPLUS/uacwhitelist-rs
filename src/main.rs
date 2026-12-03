//! NO_UAC —— 通过计划任务把程序加入 UAC 白名单
//!
//! 起源：XIU2/UACWhitelistTool（GPL-3.0）。原理与原项目一致：把目标程序注册为
//! `RunLevel=HighestAvailable` 的计划任务，再生成一个指向 `schtasks /run` 的桌面
//! 快捷方式，从而在保留 UAC 的前提下免掉每次启动的提权提示。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod shortcut;
mod task_service;

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Ole::RevokeDragDrop;
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
    OPENFILENAMEW,
};
use windows_sys::Win32::UI::Shell::{
    DefSubclassProc, DragAcceptFiles, DragFinish, DragQueryFileW, SetWindowSubclass, HDROP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, EnumWindows, FindWindowW, GetWindowThreadProcessId,
    IsWindowVisible, CHANGEFILTERSTRUCT, MSGFLT_ALLOW,
};

const WM_DROPFILES: u32 = 0x0233;
const WM_COPYGLOBALDATA: u32 = 0x0049;
const WM_COPYDATA: u32 = 0x004A;

const APP_NAME: &str = "NO_UAC";
const TOAST_SECONDS: f32 = 3.0;

const BROWSE_WIDTH: f32 = 58.0;
const ADD_WIDTH: f32 = 58.0;
const THEME_SIZE: f32 = 26.0;
const ROW_HEIGHT: f32 = 26.0;

fn main() -> eframe::Result<()> {
    task_service::init_com();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_decorations(false)
            .with_inner_size([600.0, 560.0])
            .with_min_inner_size([600.0, 560.0])
            .with_title(APP_NAME)
            .with_icon(load_window_icon()),
        ..Default::default()
    };

    eframe::run_native(
        APP_NAME,
        options,
        Box::new(|cc| {
            install_system_fonts(&cc.egui_ctx);
            apply_theme(&cc.egui_ctx);
            Ok(Box::new(WhitelistApp::default()))
        }),
    )
}

/// 任务栏 / Alt-Tab 用的是窗口图标（WM_SETICON），不是 exe 里的 ICON 资源，
/// 这里把 icon.ico 解码成 IconData 交给 winit。界面内部不绘制任何图标。
fn load_window_icon() -> egui::IconData {
    const ICON_BYTES: &[u8] = include_bytes!("../icon.ico");
    match image::load_from_memory_with_format(ICON_BYTES, image::ImageFormat::Ico) {
        Ok(image) => {
            let rgba = image.to_rgba8();
            let (width, height) = rgba.dimensions();
            egui::IconData {
                rgba: rgba.into_raw(),
                width,
                height,
            }
        }
        Err(err) => {
            eprintln!("窗口图标加载失败: {err}");
            egui::IconData {
                rgba: vec![0, 0, 0, 0],
                width: 1,
                height: 1,
            }
        }
    }
}

/// 使用系统默认字体：拉丁/数字用 Segoe UI，中文回退到微软雅黑
/// （msyh.ttc 的 face 0 即 Microsoft YaHei UI，也是 Win10/11 的默认中文 UI 字体），
/// 末尾再挂 Segoe UI Symbol 提供 ☀ 这类符号字形。
fn install_system_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();

    if let Ok(bytes) = std::fs::read("C:/Windows/Fonts/segoeui.ttf") {
        fonts.font_data.insert(
            "segoe".to_owned(),
            Arc::new(egui::FontData::from_owned(bytes)),
        );
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "segoe".to_owned());
    }

    let cjk_candidates = ["C:/Windows/Fonts/msyh.ttc", "C:/Windows/Fonts/simhei.ttf"];
    let mut cjk_loaded = false;
    for path in cjk_candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert(
                "cjk".to_owned(),
                Arc::new(egui::FontData::from_owned(bytes)),
            );
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .push("cjk".to_owned());
            fonts
                .families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .push("cjk".to_owned());
            cjk_loaded = true;
            break;
        }
    }

    if let Ok(bytes) = std::fs::read("C:/Windows/Fonts/seguisym.ttf") {
        fonts.font_data.insert(
            "symbol".to_owned(),
            Arc::new(egui::FontData::from_owned(bytes)),
        );
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .push("symbol".to_owned());
    }

    if !cjk_loaded {
        eprintln!("未找到可用的中文字体，界面中文可能显示为方块");
    }

    ctx.set_fonts(fonts);
}

/// 同时配置深色与浅色两套主题，切换按钮只改 ThemePreference。
fn apply_theme(ctx: &egui::Context) {
    ctx.set_theme(egui::ThemePreference::Dark);

    for (theme, visuals) in [
        (egui::Theme::Dark, egui::Visuals::dark()),
        (egui::Theme::Light, egui::Visuals::light()),
    ] {
        // 只改“选中文字的背景高亮”和文本光标；控件边框保持 egui 默认，
        // 输入框聚焦边框由 styled_text_edit 自绘。
        let (selection_fill, caret_color, selection_text) = match theme {
            egui::Theme::Dark => (
                egui::Color32::from_rgb(0x4a, 0x50, 0x56),
                egui::Color32::from_rgb(0xb8, 0xbc, 0xc0),
                egui::Color32::from_rgb(0xf0, 0xf0, 0xf0),
            ),
            egui::Theme::Light => (
                egui::Color32::from_rgb(0xc8, 0xcc, 0xd0),
                egui::Color32::from_rgb(0x50, 0x54, 0x58),
                egui::Color32::from_rgb(0x1b, 0x1b, 0x1b),
            ),
        };

        ctx.style_mut_of(theme, |style| {
            style.visuals = visuals;
            style.visuals.window_corner_radius = egui::CornerRadius::same(10);
            style.visuals.popup_shadow = egui::Shadow::NONE;
            style.visuals.selection.bg_fill = selection_fill;
            style.visuals.selection.stroke = egui::Stroke::new(1.0, selection_text);
            style.visuals.text_cursor.stroke = egui::Stroke::new(1.5, caret_color);
            style.visuals.widgets.noninteractive.corner_radius = egui::CornerRadius::same(6);
            style.visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(6);
            style.visuals.widgets.hovered.corner_radius = egui::CornerRadius::same(6);
            style.visuals.widgets.active.corner_radius = egui::CornerRadius::same(6);
            style.spacing.item_spacing = egui::vec2(8.0, 8.0);
            style.spacing.button_padding = egui::vec2(10.0, 5.0);
        });
    }
}

struct Toast {
    text: String,
    created: Instant,
}

struct WhitelistApp {
    program_path: String,
    program_name: String,
    arguments: String,
    workdir: String,
    tasks: Vec<task_service::TaskInfo>,
    tasks_error: Option<String>,
    toast: Option<Toast>,
    dark: bool,
    filter: String,
    dropped: Arc<Mutex<Option<String>>>,
    drop_installed: bool,
}

impl Default for WhitelistApp {
    fn default() -> Self {
        let mut app = Self {
            program_path: String::new(),
            program_name: String::new(),
            arguments: String::new(),
            workdir: String::new(),
            tasks: Vec::new(),
            tasks_error: None,
            toast: None,
            dark: true,
            filter: String::new(),
            dropped: Arc::new(Mutex::new(None)),
            drop_installed: false,
        };
        app.refresh_tasks();
        app
    }
}

impl WhitelistApp {
    fn apply_path(&mut self, path: String) {
        if let Some(name) = Path::new(&path).file_stem().and_then(|s| s.to_str()) {
            self.program_name = name.to_owned();
        }
        self.program_path = path;
    }

    fn refresh_tasks(&mut self) {
        match task_service::list_tasks() {
            Ok(tasks) => {
                self.tasks = tasks;
                self.tasks_error = None;
            }
            Err(err) => {
                self.tasks = Vec::new();
                self.tasks_error = Some(err);
            }
        }
    }

    fn toast(&mut self, text: impl Into<String>) {
        self.toast = Some(Toast {
            text: text.into(),
            created: Instant::now(),
        });
    }

    fn add_to_whitelist(&mut self) {
        let path = self.program_path.trim().to_owned();
        if path.is_empty() || !Path::new(&path).exists() {
            self.toast("请先选择一个存在的程序文件");
            return;
        }

        let mut name = self.program_name.trim().to_owned();
        if name.is_empty() {
            name = Path::new(&path)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("app")
                .to_owned();
        }
        if !name.starts_with(task_service::PREFIX) {
            name = format!("{}{}", task_service::PREFIX, name);
        }

        match task_service::create_task(&name, &path, &self.arguments, &self.workdir) {
            Ok(()) => {
                let system_root =
                    std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_owned());
                let target = format!("{system_root}\\System32\\schtasks.exe");
                let args = format!("/run /tn \"{name}\"");

                match desktop_dir() {
                    Some(desktop) => {
                        let lnk = desktop.join(format!("{name}.lnk"));
                        match shortcut::create_shortcut(
                            lnk.to_string_lossy().as_ref(),
                            &target,
                            &args,
                            &path,
                        ) {
                            Ok(()) => self.toast(format!("已添加 {name}")),
                            Err(err) => self.toast(err),
                        }
                    }
                    None => self.toast("找不到桌面目录"),
                }

                self.refresh_tasks();
            }
            Err(err) => self.toast(err),
        }
    }
}

impl eframe::App for WhitelistApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let visuals = ui.visuals();

        // 整窗背景先铺满，避免标题栏和面板之间露出 eframe 的近黑色 clear color
        let full_rect = ui.max_rect();
        ui.painter()
            .rect_filled(full_rect, egui::CornerRadius::same(0), visuals.panel_fill);

        // 提权进程里 winit 的 OLE 拖放会被 UIPI 挡掉，这里改用 WM_DROPFILES。
        install_drop_target(self, ui.ctx());
        let dropped_path = self.dropped.lock().ok().and_then(|mut slot| slot.take());
        if let Some(path) = dropped_path {
            self.apply_path(path);
        }

        // 自绘标题栏（窗口已关闭系统装饰），颜色跟随当前主题
        let bar_color = if self.dark {
            egui::Color32::from_rgb(0x25, 0x25, 0x25)
        } else {
            egui::Color32::from_rgb(0xf3, 0xf3, 0xf3)
        };
        let title_color = if self.dark {
            egui::Color32::from_rgb(0xe6, 0xe6, 0xe6)
        } else {
            egui::Color32::from_rgb(0x1b, 0x1b, 0x1b)
        };

        let bar_rect = egui::Rect::from_min_size(
            ui.cursor().min,
            egui::vec2(ui.available_width(), 36.0),
        );
        ui.allocate_rect(bar_rect, egui::Sense::hover());
        ui.painter()
            .rect_filled(bar_rect, egui::CornerRadius::same(0), bar_color);

        let drag_rect = egui::Rect::from_min_max(
            bar_rect.min,
            egui::pos2(bar_rect.right() - 88.0, bar_rect.bottom()),
        );
        let drag = ui.interact(
            drag_rect,
            ui.scope_id().with("title-bar-drag"),
            egui::Sense::drag(),
        );
        if drag.dragged() {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }

        ui.painter().text(
            bar_rect.left_center() + egui::vec2(12.0, 0.0),
            egui::Align2::LEFT_CENTER,
            APP_NAME,
            egui::FontId::proportional(13.0),
            title_color,
        );

        let btn_size = egui::vec2(44.0, bar_rect.height());
        let close_rect = egui::Rect::from_min_size(
            egui::pos2(bar_rect.right() - btn_size.x, bar_rect.top()),
            btn_size,
        );
        let min_rect = close_rect.translate(egui::vec2(-btn_size.x, 0.0));

        if ui
            .put(
                min_rect,
                egui::Button::new("—").frame(false).min_size(btn_size),
            )
            .clicked()
        {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        if ui
            .put(
                close_rect,
                egui::Button::new("×").frame(false).min_size(btn_size),
            )
            .clicked()
        {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Close);
        }

        egui::CentralPanel::default()
            .frame(
                egui::Frame::central_panel(ui.style())
                    .inner_margin(egui::Margin::symmetric(18, 14)),
            )
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0, 7.0);

                let label_width = 76.0;

                ui.horizontal(|ui| {
                    label_cell(ui, label_width, ROW_HEIGHT, "程序位置");

                    let buttons_width = BROWSE_WIDTH + ADD_WIDTH + THEME_SIZE + 6.0 * 3.0;
                    let width = (ui.available_width() - buttons_width).max(120.0);
                    styled_text_edit(
                        ui,
                        [width, ROW_HEIGHT],
                        &mut self.program_path,
                        "拖入文件，或点“浏览”选择",
                    );

                    if ui
                        .add(
                            egui::Button::new("浏览")
                                .min_size(egui::vec2(BROWSE_WIDTH, ROW_HEIGHT)),
                        )
                        .on_hover_text("选择要加入白名单的程序文件")
                        .clicked()
                    {
                        if let Some(path) = open_file_dialog() {
                            self.apply_path(path);
                        }
                    }

                    if ui
                        .add(egui::Button::new("添加").min_size(egui::vec2(ADD_WIDTH, ROW_HEIGHT)))
                        .on_hover_text("创建计划任务并生成桌面快捷方式")
                        .clicked()
                    {
                        self.add_to_whitelist();
                    }

                    if theme_button(ui, THEME_SIZE) {
                        self.dark = !self.dark;
                        ui.ctx().set_theme(if self.dark {
                            egui::ThemePreference::Dark
                        } else {
                            egui::ThemePreference::Light
                        });
                    }
                });

                ui.horizontal(|ui| {
                    label_cell(ui, label_width, ROW_HEIGHT, "程序名称");
                    styled_text_edit(
                        ui,
                        [ui.available_width(), ROW_HEIGHT],
                        &mut self.program_name,
                        "默认取文件名",
                    );
                });

                ui.horizontal(|ui| {
                    label_cell(ui, label_width, ROW_HEIGHT, "启动参数");
                    styled_text_edit(
                        ui,
                        [ui.available_width(), ROW_HEIGHT],
                        &mut self.arguments,
                        "可选",
                    );
                });

                ui.horizontal(|ui| {
                    label_cell(ui, label_width, ROW_HEIGHT, "起始位置");
                    styled_text_edit(
                        ui,
                        [ui.available_width(), ROW_HEIGHT],
                        &mut self.workdir,
                        "可选",
                    );
                });

                ui.add_space(12.0);

                ui.horizontal(|ui| {
                    ui.label("已经创建的任务");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(egui::Button::new("刷新").min_size(egui::vec2(56.0, 24.0)))
                            .on_hover_text("重新读取已创建的任务列表")
                            .clicked()
                        {
                            self.refresh_tasks();
                        }
                        styled_text_edit(
                            ui,
                            [170.0, 24.0],
                            &mut self.filter,
                            "按任务名或路径筛选",
                        );
                    });
                });

                if let Some(err) = &self.tasks_error {
                    ui.label(format!("读取任务失败：{err}"));
                }

                let list_height = ui.available_height().max(160.0);
                let mut to_delete = None;

                egui::Frame::NONE
                    .fill(ui.visuals().faint_bg_color)
                    .corner_radius(egui::CornerRadius::same(8))
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_min_size(egui::vec2(
                            ui.available_width(),
                            (list_height - 20.0).max(120.0),
                        ));

                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                if self.tasks.is_empty() {
                                    ui.add_space(((list_height - 80.0).max(0.0)) / 2.0);
                                    ui.vertical_centered(|ui| {
                                        ui.weak("暂无由本工具创建的任务");
                                    });
                                }

                                let filter = self.filter.trim().to_lowercase();
                                for task in self.tasks.iter().filter(|task| {
                                    filter.is_empty()
                                        || task.name.to_lowercase().contains(&filter)
                                        || task.path.to_lowercase().contains(&filter)
                                }) {
                                    egui::Frame::group(ui.style())
                                        .inner_margin(egui::Margin::same(8))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());

                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    egui::RichText::new(&task.name).strong(),
                                                );
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(
                                                        egui::Align::Center,
                                                    ),
                                                    |ui| {
                                                        if ui
                                                            .button("删除")
                                                            .on_hover_text("删除该计划任务")
                                                            .clicked()
                                                        {
                                                            to_delete =
                                                                Some(task.name.clone());
                                                        }
                                                    },
                                                );
                                            });

                                            ui.add_space(2.0);
                                            ui.label(
                                                egui::RichText::new(&task.path).small().weak(),
                                            );

                                            if !task.arguments.is_empty() {
                                                ui.add_space(2.0);
                                                ui.label(
                                                    egui::RichText::new(format!(
                                                        "参数：{}",
                                                        task.arguments
                                                    ))
                                                    .small()
                                                    .weak(),
                                                );
                                            }

                                            ui.add_space(2.0);
                                            ui.horizontal(|ui| {
                                                ui.weak(task.state_text());
                                                if !task.target_exists() {
                                                    ui.weak("· 目标不存在");
                                                }
                                                if task.last_result != 0 {
                                                    ui.weak(format!(
                                                        "· 上次结果 {}",
                                                        task.last_result
                                                    ));
                                                }
                                            });
                                        });
                                    ui.add_space(4.0);
                                }
                            });
                    });

                if let Some(name) = to_delete {
                    match task_service::delete_task(&name) {
                        Ok(()) => {
                            self.toast(format!("已删除 {name}"));
                            self.refresh_tasks();
                        }
                        Err(err) => {
                            self.toast(err);
                        }
                    }
                }
            });

        // 窗口内操作提示气泡：固定宽度、3 秒后自动消失
        if self
            .toast
            .as_ref()
            .is_some_and(|toast| toast.created.elapsed().as_secs_f32() >= TOAST_SECONDS)
        {
            self.toast = None;
        }
        if let Some(toast) = &self.toast {
            egui::Area::new(egui::Id::new("toast"))
                .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -16.0))
                .interactable(false)
                .show(ui.ctx(), |ui| {
                    egui::Frame::popup(ui.style())
                        .inner_margin(egui::Margin::symmetric(16, 9))
                        .show(ui, |ui| {
                            ui.set_min_width(300.0);
                            ui.set_max_width(520.0);
                            ui.label(&toast.text);
                        });
                });
            ui.ctx()
                .request_repaint_after(Duration::from_millis(200));
        }
    }
}

struct DropShared {
    path: Arc<Mutex<Option<String>>>,
    ctx: egui::Context,
}

/// 提权进程里 winit 的 OLE IDropTarget 收不到资源管理器的拖放（UIPI 会拦截），
/// 注销它并改回 DragAcceptFiles + WM_DROPFILES 这条路径（提权下唯一可行的路径）。
fn install_drop_target(app: &mut WhitelistApp, ctx: &egui::Context) {
    if app.drop_installed {
        return;
    }
    let Some(hwnd) = main_window_hwnd() else {
        return;
    };
    app.drop_installed = true;

    unsafe {
        let _ = RevokeDragDrop(hwnd);
        DragAcceptFiles(hwnd, 1);

        let mut filter = CHANGEFILTERSTRUCT {
            cbSize: std::mem::size_of::<CHANGEFILTERSTRUCT>() as u32,
            ExtStatus: 0,
        };
        for message in [WM_DROPFILES, WM_COPYGLOBALDATA, WM_COPYDATA] {
            if ChangeWindowMessageFilterEx(hwnd, message, MSGFLT_ALLOW, &mut filter) == 0 {
                eprintln!("提示: ChangeWindowMessageFilterEx({message:#x}) 失败（非提权下属正常）");
            }
        }

        let shared = Box::into_raw(Box::new(DropShared {
            path: app.dropped.clone(),
            ctx: ctx.clone(),
        })) as usize;
        if SetWindowSubclass(hwnd, Some(subclass_proc), 1, shared) == 0 {
            eprintln!("拖放注册失败: SetWindowSubclass");
        }
    }

    ctx.request_repaint();
}

fn main_window_hwnd() -> Option<HWND> {
    let title: Vec<u16> = format!("{APP_NAME}\0").encode_utf16().collect();
    let hwnd = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
    if !hwnd.is_null() {
        return Some(hwnd);
    }

    struct Search {
        found: HWND,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> i32 {
        let search = &mut *(lparam as *mut Search);
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != GetCurrentProcessId() {
            return 1;
        }
        search.found = hwnd;
        0
    }

    let mut search = Search {
        found: std::ptr::null_mut(),
    };
    unsafe {
        EnumWindows(Some(enum_proc), &mut search as *mut Search as LPARAM);
    }

    if search.found.is_null() {
        None
    } else {
        Some(search.found)
    }
}

unsafe extern "system" fn subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    refdata: usize,
) -> LRESULT {
    if msg == WM_DROPFILES {
        let hdrop = wparam as HDROP;
        let shared = &*(refdata as *const DropShared);
        if let Some(path) = first_dropped_path(hdrop) {
            if let Ok(mut slot) = shared.path.lock() {
                *slot = Some(path);
            }
            shared.ctx.request_repaint();
        }
        DragFinish(hdrop);
        return 0;
    }
    DefSubclassProc(hwnd, msg, wparam, lparam)
}

unsafe fn first_dropped_path(hdrop: HDROP) -> Option<String> {
    let mut buffer = vec![0u16; 1024];
    let length = DragQueryFileW(hdrop, 0, buffer.as_mut_ptr(), buffer.len() as u32);
    if length == 0 {
        return None;
    }
    let end = (length as usize).min(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..end]))
}

/// 输入框统一走这里：不画 egui 自带的 accent 蓝聚焦边框，
/// 获得焦点时由我们自己画一圈灰白边框（失去焦点时不画，保持默认外观）。
fn styled_text_edit(
    ui: &mut egui::Ui,
    size: [f32; 2],
    text: &mut String,
    hint: &str,
) -> egui::Response {
    let visuals = ui.visuals().clone();
    let response = ui.add_sized(
        size,
        egui::TextEdit::singleline(text)
            .hint_text(hint)
            .frame(
                egui::Frame::new()
                    .fill(visuals.extreme_bg_color)
                    .stroke(egui::Stroke::NONE)
                    .corner_radius(egui::CornerRadius::same(6))
                    .inner_margin(egui::Margin::symmetric(6, 3)),
            ),
    );

    if response.has_focus() {
        let color = if visuals.dark_mode {
            egui::Color32::from_rgb(0xc8, 0xcc, 0xd0)
        } else {
            egui::Color32::from_rgb(0x50, 0x54, 0x58)
        };
        ui.painter().rect_stroke(
            response.rect,
            egui::CornerRadius::same(6),
            egui::Stroke::new(1.5, color),
            egui::StrokeKind::Inside,
        );
    }

    response
}

/// 固定宽度、左对齐、垂直居中的标签单元格，保证表单左边缘统一。
fn label_cell(ui: &mut egui::Ui, width: f32, height: f32, text: &str) {
    ui.allocate_ui_with_layout(
        egui::vec2(width, height),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.label(text);
        },
    );
}

/// 正方形自绘主题按钮：始终显示 ☀，点击在深/浅色之间切换。
fn theme_button(ui: &mut egui::Ui, size: f32) -> bool {
    let response = ui.allocate_response(egui::vec2(size, size), egui::Sense::click());
    let visuals = ui.visuals();

    let background = if response.is_pointer_button_down_on() {
        visuals.widgets.active.weak_bg_fill
    } else if response.hovered() {
        visuals.widgets.hovered.weak_bg_fill
    } else {
        visuals.widgets.inactive.weak_bg_fill
    };

    ui.painter()
        .rect_filled(response.rect, egui::CornerRadius::same(6), background);
    ui.painter().text(
        response.rect.center(),
        egui::Align2::CENTER_CENTER,
        "☀",
        egui::FontId::proportional(15.0),
        visuals.strong_text_color(),
    );

    response.on_hover_text("切换深色 / 浅色模式").clicked()
}

fn desktop_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("USERPROFILE").map(|home| std::path::PathBuf::from(home).join("Desktop"))
}

fn open_file_dialog() -> Option<String> {
    unsafe {
        let mut file = vec![0u16; 1024];
        let filter: Vec<u16> =
            "程序文件 (*.exe;*.bat;*.lnk)\0*.exe;*.bat;*.lnk\0所有文件 (*.*)\0*.*\0\0"
                .encode_utf16()
                .collect();
        let title: Vec<u16> = "选择要加入白名单的程序\0".encode_utf16().collect();

        let owner: HWND = std::ptr::null_mut();
        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = owner;
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = file.as_mut_ptr();
        ofn.nMaxFile = file.len() as u32;
        ofn.lpstrTitle = title.as_ptr();
        ofn.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;

        if GetOpenFileNameW(&mut ofn) == 0 {
            return None;
        }

        let end = file.iter().position(|&c| c == 0).unwrap_or(file.len());
        Some(String::from_utf16_lossy(&file[..end]))
    }
}
