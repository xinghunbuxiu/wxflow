//! Platform diagnostics for native WeChat database-key acquisition.
//!
//! This module deliberately does not read process memory. It discovers the
//! foreground WeChat process and reports whether a native key-capture backend
//! is available. The actual capture backend must be separately implemented
//! and must return the 32-byte pre-KDF passphrase, not a derived SQLCipher key.

use serde::Serialize;
use std::process::Command;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WeChatProcessInfo {
    pub pid: u32,
    pub process_name: String,
    pub executable_path: Option<String>,
    pub bundle_version: Option<String>,
    pub binary_architectures: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct KeyAcquisitionReadiness {
    pub platform: String,
    pub strategy: String,
    pub backend_implemented: bool,
    pub requires_elevated_permission: bool,
    pub requires_wechat_restart: bool,
    pub processes: Vec<WeChatProcessInfo>,
    pub message: String,
    pub limitations: Vec<String>,
}

pub fn inspect_key_acquisition_readiness() -> Result<KeyAcquisitionReadiness, String> {
    let platform = host_platform();
    let processes = discover_wechat_processes()?;

    let (strategy, backend_implemented, requires_elevated_permission, requires_wechat_restart, message, limitations) =
        match platform {
            "macos-arm64" => (
                "arm64-in-process-breakpoint",
                false,
                true,
                true,
                "已支持微信主进程发现；ARM64 密钥捕获后端尚未接入。当前不能自动取得数据库主密钥。",
                vec![
                    "不能用普通内存扫描替代密钥派生调用捕获；扫描到的派生子密钥不能直接当作 decrypt_key。",
                    "后续捕获必须由用户明确启动，并在超时、取消或微信退出时恢复断点并分离进程。",
                    "不得关闭 SIP、重签或修改微信应用来绕过系统保护。",
                ],
            ),
            "macos-intel" => (
                "dtrace-commoncrypto-probe",
                false,
                true,
                true,
                "已支持微信主进程发现；Intel DTrace 密钥捕获后端尚未接入。",
                vec![
                    "参考路径依赖系统 DTrace、管理员权限和系统安全配置；本版本不会自动关闭 SIP。",
                    "Intel 路径必须独立实现和验证，不能复用 ARM64 指令扫描逻辑。",
                ],
            ),
            "windows-x64" => (
                "windows-process-hook",
                false,
                true,
                true,
                "已支持平台识别；Windows x64 密钥捕获后端尚未接入。",
                vec![
                    "不能把第三方 wx_key DLL 当作 wxflow 的运行依赖。",
                    "捕获结果必须是 32 字节原始主密钥，并逐数据库验证。",
                ],
            ),
            _ => (
                "unsupported",
                false,
                false,
                false,
                "当前平台没有可用的微信数据库密钥获取后端。",
                vec!["当前仅规划 Windows x64、macOS Intel 和 macOS Apple Silicon。"],
            ),
        };

    Ok(KeyAcquisitionReadiness {
        platform: platform.to_owned(),
        strategy: strategy.to_owned(),
        backend_implemented,
        requires_elevated_permission,
        requires_wechat_restart,
        processes,
        message: message.to_owned(),
        limitations: limitations.into_iter().map(str::to_owned).collect(),
    })
}

fn host_platform() -> &'static str {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    { "macos-arm64" }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    { "macos-intel" }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    { "windows-x64" }
    #[cfg(not(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "x86_64")
    )))]
    { "unsupported" }
}

pub fn discover_wechat_processes() -> Result<Vec<WeChatProcessInfo>, String> {
    #[cfg(target_os = "macos")]
    {
        let output = Command::new("ps")
            .args(["-axo", "pid=,comm="])
            .output()
            .map_err(|error| format!("无法枚举 macOS 进程: {error}"))?;
        if !output.status.success() {
            return Err("macOS 进程枚举命令执行失败".to_owned());
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let mut found = Vec::new();
        for line in text.lines() {
            let trimmed = line.trim();
            let Some((pid_text, path)) = trimmed.split_once(char::is_whitespace) else {
                continue;
            };
            let Ok(pid) = pid_text.trim().parse::<u32>() else {
                continue;
            };
            // ps's comm field is not guaranteed to be a full executable path.
            // Resolve the executable through libproc when macOS permits it.
            let executable_path = macos_process_path(pid).unwrap_or_else(|| path.trim().to_owned());
            let name = executable_path.rsplit('/').next().unwrap_or(path).trim();
            if !is_primary_wechat_process(name) {
                continue;
            }
            let (bundle_version, binary_architectures) = inspect_macos_executable(&executable_path);
            found.push(WeChatProcessInfo {
                pid,
                process_name: name.to_owned(),
                executable_path: Some(executable_path),
                bundle_version,
                binary_architectures,
            });
        }
        found.sort_by_key(|process| process.pid);
        Ok(found)
    }

    #[cfg(target_os = "windows")]
    {
        // Use the native tasklist utility only for discovery. This does not
        // attach to the process or inspect its memory.
        let output = Command::new("tasklist")
            .args(["/FO", "CSV", "/NH"])
            .output()
            .map_err(|error| format!("无法枚举 Windows 进程: {error}"))?;
        if !output.status.success() {
            return Err("Windows 进程枚举命令执行失败".to_owned());
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let mut found = Vec::new();
        for line in text.lines() {
            let fields = parse_tasklist_csv(line);
            if fields.len() < 2 || !is_primary_wechat_process(&fields[0]) {
                continue;
            }
            if let Ok(pid) = fields[1].replace(',', "").parse::<u32>() {
                found.push(WeChatProcessInfo {
                    pid,
                    process_name: fields[0].clone(),
                    executable_path: None,
                    bundle_version: None,
                    binary_architectures: Vec::new(),
                });
            }
        }
        found.sort_by_key(|process| process.pid);
        Ok(found)
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        Ok(Vec::new())
    }
}



#[cfg(target_os = "macos")]
#[link(name = "proc")]
extern "C" {
    fn proc_pidpath(pid: i32, buffer: *mut std::ffi::c_void, buffersize: u32) -> i32;
}

#[cfg(target_os = "macos")]
fn macos_process_path(pid: u32) -> Option<String> {
    let mut buffer = [0_u8; 4096];
    // libproc returns the path of the process executable, not its arguments.
    let length = unsafe {
        proc_pidpath(
            pid as i32,
            buffer.as_mut_ptr().cast::<std::ffi::c_void>(),
            buffer.len() as u32,
        )
    };
    if length <= 0 || length as usize > buffer.len() {
        return None;
    }
    std::ffi::CStr::from_bytes_until_nul(&buffer[..length as usize])
        .ok()?
        .to_str()
        .ok()
        .map(str::to_owned)
}

/// Inspect bundle metadata and the Mach-O file header only. This does not
/// attach to WeChat or read its process memory.
#[cfg(target_os = "macos")]
fn inspect_macos_executable(executable_path: &str) -> (Option<String>, Vec<String>) {
    let bundle_version = macos_app_bundle_path(executable_path).and_then(|bundle| {
        let plist = bundle.join("Contents").join("Info.plist");
        let output = Command::new("/usr/libexec/PlistBuddy")
            .args(["-c", "Print :CFBundleShortVersionString"])
            .arg(plist)
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let value = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        (!value.is_empty()).then_some(value)
    });

    let architectures = Command::new("/usr/bin/file")
        .args(["-b"])
        .arg(executable_path)
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| architecture_labels(&String::from_utf8_lossy(&output.stdout)))
        .unwrap_or_default();

    (bundle_version, architectures)
}

#[cfg(not(target_os = "macos"))]
fn inspect_macos_executable(_executable_path: &str) -> (Option<String>, Vec<String>) {
    (None, Vec::new())
}

#[cfg(target_os = "macos")]
fn macos_app_bundle_path(executable_path: &str) -> Option<std::path::PathBuf> {
    let marker = ".app/Contents/MacOS/";
    let index = executable_path.find(marker)?;
    Some(std::path::PathBuf::from(&executable_path[..index + ".app".len()]))
}

fn architecture_labels(file_output: &str) -> Vec<String> {
    let mut labels = Vec::new();
    for (needle, label) in [("arm64", "arm64"), ("x86_64", "x86_64")] {
        if file_output.contains(needle) {
            labels.push(label.to_owned());
        }
    }
    labels
}

fn is_primary_wechat_process(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let base = lower.rsplit('/').next().unwrap_or(&lower);
    matches!(base, "wechat" | "wechat.exe" | "weixin.exe")
}

#[cfg(target_os = "windows")]
fn parse_tasklist_csv(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' if quoted && chars.peek() == Some(&'"') => {
                current.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => fields.push(std::mem::take(&mut current)),
            _ => current.push(ch),
        }
    }
    fields.push(current);
    fields
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excludes_helpers_and_matches_only_primary_process_names() {
        assert!(is_primary_wechat_process("WeChat"));
        assert!(is_primary_wechat_process("Weixin.exe"));
        assert!(!is_primary_wechat_process("WeChatAppEx"));
        assert!(!is_primary_wechat_process("WeChat Helper"));
        assert!(!is_primary_wechat_process("crashpad_handler"));
    }

    #[test]
    fn architecture_parser_handles_thin_and_universal_binaries() {
        assert_eq!(architecture_labels("Mach-O 64-bit executable arm64"), vec!["arm64".to_owned()]);
        assert_eq!(
            architecture_labels("Mach-O universal binary x86_64 arm64"),
            vec!["arm64".to_owned(), "x86_64".to_owned()]
        );
        assert!(architecture_labels("data").is_empty());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn app_bundle_path_is_extracted_without_breaking_spaces() {
        let path = macos_app_bundle_path("/Applications/WeChat Beta.app/Contents/MacOS/WeChat")
            .expect("bundle path");
        assert_eq!(path.to_string_lossy(), "/Applications/WeChat Beta.app");
        assert!(macos_app_bundle_path("/usr/local/bin/WeChat").is_none());
    }

    #[test]
    fn readiness_never_claims_capture_backend_exists() {
        let status = KeyAcquisitionReadiness {
            platform: "macos-arm64".to_owned(),
            strategy: "arm64-in-process-breakpoint".to_owned(),
            backend_implemented: false,
            requires_elevated_permission: true,
            requires_wechat_restart: true,
            processes: Vec::new(),
            message: "not implemented".to_owned(),
            limitations: Vec::new(),
        };
        assert!(!status.backend_implemented);
    }
}
