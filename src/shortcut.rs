//! 用 IShellLinkW 生成桌面快捷方式（不依赖 Windows Script Host）。

use windows::core::{BSTR, Interface};
use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

/// lnk_path: 快捷方式保存位置
/// target:   快捷方式指向的程序（这里是 schtasks.exe）
/// arguments: 传给程序的参数
/// icon:     图标来源（目标程序本身）
pub fn create_shortcut(
    lnk_path: &str,
    target: &str,
    arguments: &str,
    icon: &str,
) -> Result<(), String> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
            .map_err(|err| format!("创建 ShellLink 失败: {err}"))?;

        link.SetPath(&BSTR::from(target))
            .map_err(|err| format!("设置快捷方式目标失败: {err}"))?;
        link.SetArguments(&BSTR::from(arguments))
            .map_err(|err| format!("设置快捷方式参数失败: {err}"))?;
        if !icon.is_empty() {
            link.SetIconLocation(&BSTR::from(icon), 0)
                .map_err(|err| format!("设置快捷方式图标失败: {err}"))?;
        }

        let persist: IPersistFile = link
            .cast()
            .map_err(|err| format!("转换 IPersistFile 失败: {err}"))?;
        persist
            .Save(&BSTR::from(lnk_path), true)
            .map_err(|err| format!("保存快捷方式失败: {err}"))?;
    }

    Ok(())
}
