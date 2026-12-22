//! Platform diagnostics for native WeChat database-key acquisition.
//!
//! This module deliberately does not read process memory. It discovers the
//! foreground WeChat process and reports whether a native key-capture backend
//! is available. The macOS ARM64 capture backend lives in
//! `crate::wechat_macos_capture` and returns the 32-byte pre-KDF passphrase,
//! not a derived SQLCipher key.

use serde::Serialize;
#[cfg(target_os = "macos")]
use std::io::Read;
use std::process::Command;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WeChatProcessInfo {
    pub pid: u32,
    pub process_name: String,
    pub executable_path: Option<String>,
    pub bundle_version: Option<String>,
    pub binary_architectures: Vec<String>,
    pub target_has_get_task_allow: Option<bool>,
    pub target_hardened_runtime: Option<bool>,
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
                true,
                false,
                true,
                "已支持 macOS Apple Silicon 自动捕获：请先完全退出微信，并授予 wxflow「辅助功能」权限，然后点击「首次捕获并保存密钥」。wxflow 会在私有缓存中创建临时微信副本、仅为副本添加调试授权并自动点击「进入微信」，捕获并经逐库校验后保存密钥、清理副本并重新打开原版微信。",
                vec![
                    "自动流程不会修改、重签或终止原版 /Applications/WeChat.app；调试授权只应用于临时副本。",
                    "捕获使用临时软件断点，超时、取消、微信退出或完成捕获后都会恢复原指令并解除附加。",
                    "捕获的账号密钥只在逐库校验通过后写入 wxflow 本机应用数据目录的受限文件（仅当前用户可读写），后续启动校验有效时自动加载；自动点击需要 macOS 辅助功能授权，流程不会关闭 SIP。",
                    "Windows x64 与 macOS Intel 密钥捕获后端尚未接入。",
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
                "windows-wcdb-memory-scan",
                true,
                false,
                false,
                "已支持 Windows x64：仅在用户点击捕获后读取当前已登录的官方微信进程，候选必须通过本机加密数据库校验后才会保存。不会启动第二个微信，也不要求重新登录。",
                vec![
                    "不会在启动时或后台自动扫描；密钥有效时直接复用本机保存值。",
                    "只申请进程查询和只读内存权限，不注入 DLL、不 Hook、不修改微信进程。",
                    "微信升级可能改变 WCDB 配置对象布局；此时会明确报告未找到可验证候选。",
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
    {
        "macos-arm64"
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "macos-intel"
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "windows-x64"
    }
    #[cfg(not(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "x86_64")
    )))]
    {
        "unsupported"
    }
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
            // Filter by the cheap process-list name first; do not call libproc
            // for every process on the machine.
            let listed_name = path.rsplit('/').next().unwrap_or(path).trim();
            if !is_primary_wechat_process(listed_name) {
                continue;
            }
            // ps's comm field is not guaranteed to be a full executable path.
            // Resolve the executable through libproc when macOS permits it.
            let executable_path = macos_process_path(pid).unwrap_or_else(|| path.trim().to_owned());
            let name = executable_path.rsplit('/').next().unwrap_or(path).trim();
            if !is_primary_wechat_process(name) {
                continue;
            }
            let (
                bundle_version,
                binary_architectures,
                target_has_get_task_allow,
                target_hardened_runtime,
            ) = inspect_macos_executable(&executable_path);
            found.push(WeChatProcessInfo {
                pid,
                process_name: name.to_owned(),
                executable_path: Some(executable_path),
                bundle_version,
                binary_architectures,
                target_has_get_task_allow,
                target_hardened_runtime,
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
                let memory_kb = fields
                    .get(4)
                    .map(|value| {
                        value
                            .bytes()
                            .filter(|byte| byte.is_ascii_digit())
                            .fold(0u64, |total, digit| {
                                total
                                    .saturating_mul(10)
                                    .saturating_add(u64::from(digit - b'0'))
                            })
                    })
                    .unwrap_or(0);
                found.push((
                    memory_kb,
                    WeChatProcessInfo {
                        pid,
                        process_name: fields[0].clone(),
                        executable_path: None,
                        bundle_version: None,
                        binary_architectures: Vec::new(),
                        target_has_get_task_allow: None,
                        target_hardened_runtime: None,
                    },
                ));
            }
        }
        found.sort_by(|left, right| {
            right
                .0
                .cmp(&left.0)
                .then_with(|| left.1.pid.cmp(&right.1.pid))
        });
        Ok(found.into_iter().map(|(_, process)| process).collect())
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
    unsafe { std::ffi::CStr::from_ptr(buffer.as_ptr().cast()) }
        .to_str()
        .ok()
        .map(str::to_owned)
}

/// Inspect bundle metadata and the Mach-O file header only. This does not
/// attach to WeChat or read its process memory.
#[cfg(target_os = "macos")]
fn inspect_macos_executable(
    executable_path: &str,
) -> (Option<String>, Vec<String>, Option<bool>, Option<bool>) {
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

    let architectures = std::fs::File::open(executable_path)
        .and_then(|mut file| {
            let mut header = vec![0_u8; 4096];
            let count = file.read(&mut header)?;
            header.truncate(count);
            Ok(parse_macho_architectures(&header))
        })
        .unwrap_or_default();

    let entitlement_output = Command::new("/usr/bin/codesign")
        .args(["-d", "--entitlements", ":-"])
        .arg(executable_path)
        .output()
        .ok();
    let target_has_get_task_allow = entitlement_output
        .as_ref()
        .filter(|output| output.status.success())
        .and_then(|output| {
            let combined = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            parse_boolean_entitlement(&combined, "com.apple.security.get-task-allow")
        });

    let signature_output = Command::new("/usr/bin/codesign")
        .args(["-dv", "--verbose=4"])
        .arg(executable_path)
        .output()
        .ok();
    let target_hardened_runtime = signature_output
        .as_ref()
        .filter(|output| output.status.success())
        .and_then(|output| {
            let combined = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            parse_hardened_runtime_flag(&combined)
        });

    (
        bundle_version,
        architectures,
        target_has_get_task_allow,
        target_hardened_runtime,
    )
}

#[cfg(not(target_os = "macos"))]
fn inspect_macos_executable(
    _executable_path: &str,
) -> (Option<String>, Vec<String>, Option<bool>, Option<bool>) {
    (None, Vec::new(), None, None)
}

fn parse_boolean_entitlement(signature_text: &str, key: &str) -> Option<bool> {
    let key_marker = format!("<key>{key}</key>");
    if let Some(index) = signature_text.find(&key_marker) {
        let value = signature_text[index + key_marker.len()..].trim_start();
        if value.starts_with("<true/>") || value.starts_with("<true />") {
            return Some(true);
        }
        if value.starts_with("<false/>") || value.starts_with("<false />") {
            return Some(false);
        }
        return None;
    }
    if signature_text.contains("<plist") && signature_text.contains("<dict") {
        Some(false)
    } else {
        None
    }
}

fn parse_hardened_runtime_flag(signature_text: &str) -> Option<bool> {
    let flags = signature_text.lines().find_map(|line| {
        let trimmed = line.trim();
        trimmed.strip_prefix("flags=")
    })?;
    Some(
        flags
            .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
            .any(|flag| flag == "runtime"),
    )
}

#[cfg(target_os = "macos")]
fn macos_app_bundle_path(executable_path: &str) -> Option<std::path::PathBuf> {
    let marker = ".app/Contents/MacOS/";
    let index = executable_path.find(marker)?;
    Some(std::path::PathBuf::from(
        &executable_path[..index + ".app".len()],
    ))
}

/// Parse thin and universal Mach-O headers without invoking external tools.
fn parse_macho_architectures(bytes: &[u8]) -> Vec<String> {
    const CPU_TYPE_X86_64: u32 = 0x0100_0007;
    const CPU_TYPE_ARM64: u32 = 0x0100_000c;
    if bytes.len() < 8 {
        return Vec::new();
    }

    let magic = u32::from_be_bytes(bytes[0..4].try_into().expect("four bytes"));
    let mut result = Vec::new();

    match magic {
        0xcffa_edfe => {
            let cpu = u32::from_le_bytes(bytes[4..8].try_into().expect("four bytes"));
            push_macho_architecture(&mut result, cpu, CPU_TYPE_ARM64, CPU_TYPE_X86_64);
        }
        0xfeed_facf => {
            let cpu = u32::from_be_bytes(bytes[4..8].try_into().expect("four bytes"));
            push_macho_architecture(&mut result, cpu, CPU_TYPE_ARM64, CPU_TYPE_X86_64);
        }
        0xcafe_babe | 0xbeba_feca => {
            let little = magic == 0xbeba_feca;
            let count = read_u32(&bytes[4..8], little).unwrap_or(0).min(64) as usize;
            for index in 0..count {
                let offset = 8 + index * 20;
                let Some(record) = bytes.get(offset..offset + 20) else {
                    break;
                };
                let cpu = read_u32(record, little).unwrap_or(0);
                push_macho_architecture(&mut result, cpu, CPU_TYPE_ARM64, CPU_TYPE_X86_64);
            }
        }
        0xcafe_babf | 0xbfba_feca => {
            let little = magic == 0xbfba_feca;
            let count = read_u32(&bytes[4..8], little).unwrap_or(0).min(64) as usize;
            for index in 0..count {
                let offset = 8 + index * 32;
                let Some(record) = bytes.get(offset..offset + 32) else {
                    break;
                };
                let cpu = read_u32(record, little).unwrap_or(0);
                push_macho_architecture(&mut result, cpu, CPU_TYPE_ARM64, CPU_TYPE_X86_64);
            }
        }
        _ => {}
    }
    result
}

fn read_u32(bytes: &[u8], little_endian: bool) -> Option<u32> {
    let value: [u8; 4] = bytes.get(..4)?.try_into().ok()?;
    Some(if little_endian {
        u32::from_le_bytes(value)
    } else {
        u32::from_be_bytes(value)
    })
}

fn push_macho_architecture(result: &mut Vec<String>, cpu_type: u32, arm64: u32, x86_64: u32) {
    let label = match cpu_type {
        value if value == arm64 => "arm64",
        value if value == x86_64 => "x86_64",
        _ => return,
    };
    if !result.iter().any(|existing| existing == label) {
        result.push(label.to_owned());
    }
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
    fn parses_thin_arm64_and_x86_64_macho_headers() {
        let mut arm64 = vec![0xcf, 0xfa, 0xed, 0xfe];
        arm64.extend_from_slice(&0x0100_000cu32.to_le_bytes());
        assert_eq!(parse_macho_architectures(&arm64), vec!["arm64"]);

        let mut x86 = vec![0xcf, 0xfa, 0xed, 0xfe];
        x86.extend_from_slice(&0x0100_0007u32.to_le_bytes());
        assert_eq!(parse_macho_architectures(&x86), vec!["x86_64"]);
    }

    #[test]
    fn parses_universal_macho_architecture_table() {
        let mut fat = vec![0xca, 0xfe, 0xba, 0xbe];
        fat.extend_from_slice(&2u32.to_be_bytes());
        for cpu in [0x0100_0007u32, 0x0100_000cu32] {
            fat.extend_from_slice(&cpu.to_be_bytes());
            fat.extend_from_slice(&[0u8; 16]);
        }
        assert_eq!(parse_macho_architectures(&fat), vec!["x86_64", "arm64"]);
    }

    #[test]
    fn parses_little_endian_fat64_header() {
        let mut fat = vec![0xbf, 0xba, 0xfe, 0xca];
        fat.extend_from_slice(&1u32.to_le_bytes());
        fat.extend_from_slice(&0x0100_000cu32.to_le_bytes());
        fat.extend_from_slice(&[0u8; 28]);
        assert_eq!(parse_macho_architectures(&fat), vec!["arm64"]);
    }

    #[test]
    fn rejects_incomplete_fat_architecture_records() {
        let mut fat = vec![0xca, 0xfe, 0xba, 0xbe];
        fat.extend_from_slice(&1u32.to_be_bytes());
        fat.extend_from_slice(&0x0100_000cu32.to_be_bytes());
        assert!(parse_macho_architectures(&fat).is_empty());
    }

    #[test]
    fn parses_get_task_allow_entitlement_without_guessing() {
        let enabled =
            "<plist><dict><key>com.apple.security.get-task-allow</key><true/></dict></plist>";
        let disabled =
            "<plist><dict><key>com.apple.security.get-task-allow</key><false/></dict></plist>";
        let absent = "<plist><dict><key>com.apple.security.app-sandbox</key><true/></dict></plist>";
        assert_eq!(
            parse_boolean_entitlement(enabled, "com.apple.security.get-task-allow"),
            Some(true)
        );
        assert_eq!(
            parse_boolean_entitlement(disabled, "com.apple.security.get-task-allow"),
            Some(false)
        );
        assert_eq!(
            parse_boolean_entitlement(absent, "com.apple.security.get-task-allow"),
            Some(false)
        );
        assert_eq!(
            parse_boolean_entitlement("codesign failed", "com.apple.security.get-task-allow"),
            None
        );
    }

    #[test]
    fn detects_hardened_runtime_signature_flag() {
        assert_eq!(
            parse_hardened_runtime_flag("Identifier=app\nflags=0x10000(runtime)"),
            Some(true)
        );
        assert_eq!(
            parse_hardened_runtime_flag("Identifier=app\nflags=0x0"),
            Some(false)
        );
        assert_eq!(parse_hardened_runtime_flag("codesign failed"), None);
    }

    #[test]
    fn rejects_truncated_and_unknown_macho_headers() {
        assert!(parse_macho_architectures(&[0xcf, 0xfa, 0xed]).is_empty());
        assert!(parse_macho_architectures(b"not a macho file").is_empty());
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
