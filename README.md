# NO_UAC

把程序加入 Windows UAC 白名单的小工具：通过桌面快捷方式启动时不再弹 UAC，同时程序依然拥有管理员权限。

本项目是 [XIU2/UACWhitelistTool](https://github.com/XIU2/UACWhitelistTool)（GPL-3.0）的 Rust + [egui](https://github.com/emilk/egui) 重写版。

## 功能

- **添加程序到白名单**：注册一个 `RunLevel=HighestAvailable` 的计划任务，并在桌面生成指向它的快捷方式
- **任务管理**：查看、按任务名/路径筛选、删除已创建的 `noUAC.` 任务，目标文件不存在时会标出
- **多种选择方式**：拖放文件、文件对话框、手动输入
- **界面**：深色/浅色主题切换、中文界面、紧凑布局

## 原理

1. 用 Task Scheduler COM API 创建计划任务，运行级别为“最高权限”
2. 生成桌面快捷方式，目标为 `%SystemRoot%\System32\schtasks.exe`，参数 `/run /tn "noUAC.xxx"`
3. 计划任务服务以最高权限启动目标程序，因此不触发 UAC 弹窗

**注意**：只有通过生成的快捷方式启动才免 UAC，直接运行原程序仍会弹。

## 使用

1. 从 [Releases](https://github.com/QLNPLUS/uacwhitelist-rs/releases) 下载 `NO_UAC-x.x.x-win-x64.zip` 并解压
2. 双击 `NO_UAC.exe`（启动时会弹一次 UAC，因为它需要管理员权限写计划任务）
3. 选择程序 → 填写名称（默认取文件名）→ 添加到 UAC 白名单
4. 桌面会生成 `noUAC.xxx.lnk`，之后用它启动即可

## 构建

要求：

- Rust 1.95+
- mingw-w64（提供 `windres`，用于打包 manifest、图标和版本信息）
- 目标：`x86_64-pc-windows-gnu`

```bash
cargo build --release
# 产物：target/release/NO_UAC.exe
```

开发时不希望每次弹 UAC，可以跳过 `requireAdministrator` 清单：

```bash
UACWT_NO_ADMIN=1 cargo build
```

## 项目结构

| 路径 | 说明 |
|---|---|
| `src/main.rs` | egui 界面、自绘标题栏、拖放入口、文件对话框 |
| `src/task_service.rs` | Task Scheduler COM：创建 / 枚举 / 删除任务 |
| `src/shortcut.rs` | `IShellLinkW` 生成桌面快捷方式（不依赖 WSH） |
| `build.rs` | 用 `windres` 打包 manifest、`ICON`、`VERSIONINFO` |
| `app.manifest` | `requireAdministrator`、PerMonitorV2 DPI、longPathAware |
| `icon.ico` / `make-icon.js` | 应用图标及其生成脚本 |

## 已知限制

- **只有快捷方式生效**：直接运行原程序仍会弹 UAC
- **未签名**：Windows SmartScreen 可能拦截，点“仍要运行”即可；彻底解决需要代码签名证书
- **提权面**：如果被加入白名单的程序位于普通用户可写的目录，替换该文件即可获得管理员权限，建议只对可信程序使用
- **依赖桌面目录**：快捷方式生成在当前用户的桌面（`%USERPROFILE%\Desktop`）

## 许可证

GPL-3.0，详见 [LICENSE](LICENSE)。原始项目版权归 [XIU2](https://github.com/XIU2) 所有。
