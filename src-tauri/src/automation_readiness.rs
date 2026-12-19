//! Platform-specific desktop accessibility preflight.
//! This only inspects permission and process availability; it never sends input.

#[cfg(target_os = "macos")]
pub fn inspect() -> serde_json::Value {
    let trusted=axuielement::prelude::is_process_trusted();
    let process=crate::wechat_accessibility::wechat_process_ids().map(|ids|!ids.is_empty()).unwrap_or(false);
    serde_json::json!({
        "platform":"macos",
        "accessibilityPermission":trusted,
        "wechatProcessDetected":process,
        "readyForUiInspection":trusted && process,
        "readyForSending":false,
        "reason":if !trusted {
            "尚未授予 wxflow macOS 辅助功能权限，请前往「系统设置 → 隐私与安全性 → 辅助功能」开启。"
        } else if !process {
            "未检测到微信桌面进程，请先打开并登录官方微信。"
        } else {
            "辅助功能权限与微信进程均已就绪，可只读检查微信界面；收件人与回执选择器仍需进一步验证。"
        }
    })
}

#[cfg(target_os = "windows")]
pub fn inspect() -> serde_json::Value {
    let process=crate::wechat_accessibility::wechat_process_ids().map(|ids|!ids.is_empty()).unwrap_or(false);
    let automation= uiautomation::UIAutomation::new().is_ok();
    serde_json::json!({
        "platform":"windows_x64",
        "accessibilityPermission":automation,
        "wechatProcessDetected":process,
        "readyForUiInspection":automation && process,
        "readyForSending":false,
        "reason":if !automation {
            "Windows UI Automation initialization failed."
        } else if !process {
            "WeChat desktop process was not detected. Open the official WeChat desktop app first."
        } else {
            "UI Automation and WeChat process are present. The WeChat-specific recipient and receipt selectors still need validation."
        }
    })
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn inspect() -> serde_json::Value {
    serde_json::json!({
        "platform":"unsupported",
        "accessibilityPermission":false,
        "wechatProcessDetected":false,
        "readyForUiInspection":false,
        "readyForSending":false,
        "reason":"This build target has no WeChat desktop automation backend."
    })
}
