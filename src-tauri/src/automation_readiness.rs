//! Platform-specific desktop accessibility preflight.
//! This only inspects permission and process availability; it never sends input.

#[cfg(target_os = "macos")]
pub fn inspect() -> serde_json::Value {
    let trusted=axuielement::prelude::is_process_trusted();
    let process=["WeChat","Weixin"].iter().any(|name|
        std::process::Command::new("pgrep").args(["-x",name]).output()
            .map(|output|output.status.success()).unwrap_or(false));
    serde_json::json!({
        "platform":"macos",
        "accessibilityPermission":trusted,
        "wechatProcessDetected":process,
        "readyForUiInspection":trusted && process,
        "readyForSending":false,
        "reason":if !trusted {
            "wxflow has not been granted macOS Accessibility permission. Enable it in System Settings → Privacy & Security → Accessibility."
        } else if !process {
            "WeChat desktop process was not detected. Open the official WeChat desktop app first."
        } else {
            "Accessibility permission and WeChat process are present. The WeChat-specific recipient and receipt selectors still need validation."
        }
    })
}

#[cfg(target_os = "windows")]
pub fn inspect() -> serde_json::Value {
    let process=std::process::Command::new("tasklist")
        .args(["/FO","CSV","/NH"])
        .output().map(|output|{
            let list=String::from_utf8_lossy(&output.stdout);
            list.contains("WeChat.exe") || list.contains("Weixin.exe")
        }).unwrap_or(false);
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
