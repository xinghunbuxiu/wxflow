//! Automated macOS ARM64 database-key capture through a temporary debug copy.
//!
//! The official `/Applications/WeChat.app` is never modified, re-signed or
//! terminated by this module. Instead the workflow:
//!
//! 1. verifies the environment (official app present, Accessibility granted,
//!    no running primary WeChat process) and removes stale debug copies;
//! 2. creates a temporary APFS copy-on-write clone of the official app inside
//!    wxflow's cache directory;
//! 3. ad-hoc re-signs only the clone, preserving its original entitlements and
//!    adding `com.apple.security.get-task-allow`, so the unprivileged helper
//!    process can attach to it without an administrator password;
//! 4. launches the clone, locates the “进入微信” button in the login window
//!    through the Accessibility tree and clicks its center with CoreGraphics
//!    mouse events once the helper reports that its breakpoint is installed;
//! 5. captures the 32-byte WeChat account passphrase from the helper JSON,
//!    validates it against encrypted databases read-only and fills nothing on
//!    disk;
//! 6. always terminates the clone process tree and deletes the temporary copy
//!    on every exit path, then tries to reopen the official WeChat.
//!
//! The passphrase is returned as 64 lowercase hexadecimal characters in memory
//! only. It is the account passphrase, not a derived per-database SQLCipher key.

use std::path::{Path, PathBuf};

use serde::Serialize;

pub const ORIGINAL_WECHAT_APP: &str = "/Applications/WeChat.app";
pub const DEFAULT_CAPTURE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(90);

const GET_TASK_ALLOW_KEY: &str = "com.apple.security.get-task-allow";
const MINIMAL_ENTITLEMENTS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\"><plist version=\"1.0\"><dict><key>com.apple.security.get-task-allow</key><true/></dict></plist>";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CloneCaptureStage {
    Preflight,
    Clone,
    Sign,
    Launch,
    Capture,
    Verify,
    Cleanup,
}

impl CloneCaptureStage {
    pub fn code(self) -> &'static str {
        match self {
            Self::Preflight => "preflight",
            Self::Clone => "clone",
            Self::Sign => "sign",
            Self::Launch => "launch",
            Self::Capture => "capture",
            Self::Verify => "verify",
            Self::Cleanup => "cleanup",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Preflight => "检查环境与辅助功能授权",
            Self::Clone => "创建临时微信副本",
            Self::Sign => "仅为副本重签调试授权",
            Self::Launch => "启动副本并定位登录窗口",
            Self::Capture => "安装断点并自动点击「进入微信」",
            Self::Verify => "逐库校验捕获的 32 字节口令",
            Self::Cleanup => "清理副本与临时文件",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CloneCaptureStatus {
    Running,
    Done,
    Failed,
}

impl CloneCaptureStatus {
    pub fn code(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloneCaptureResult {
    pub key_candidate: String,
    pub pid: u32,
    pub elapsed_ms: u64,
    pub target_module: String,
    pub target_address: String,
    pub target_kind: String,
    pub verified_account_id: String,
    pub verified_database: String,
    pub encrypted_database_count: usize,
    pub cleanup_warning: Option<String>,
    pub original_reopened: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedDatabaseKey {
    pub account_id: String,
    pub database_relative_path: String,
    pub encrypted_database_count: usize,
}

/// Extracts the plist document from `codesign -d --entitlements :-` output.
/// Some macOS releases prefix diagnostics on the same stream, so only the
/// `<plist>...</plist>` document is kept.
pub fn extract_entitlements_xml(stdout: &str) -> Option<String> {
    let plist_start = stdout.find("<plist")?;
    let xml_start = stdout[..plist_start]
        .rfind("<?xml")
        .unwrap_or(plist_start);
    let plist_end = stdout.rfind("</plist>")? + "</plist>".len();
    if plist_end <= xml_start {
        return None;
    }
    Some(stdout[xml_start..plist_end].to_owned())
}

/// Returns a copy of the entitlements plist with
/// `com.apple.security.get-task-allow` set to `<true/>`. Other entitlements
/// (including the sandbox, application groups, and identifiers) are preserved
/// byte-for-byte so the debug clone keeps sharing the original container.
pub fn entitlements_with_get_task_allow(xml: Option<&str>) -> String {
    let Some(xml) = xml else {
        return MINIMAL_ENTITLEMENTS.to_owned();
    };
    let key_marker = format!("<key>{GET_TASK_ALLOW_KEY}</key>");
    if let Some(key_position) = xml.find(&key_marker) {
        let after_key = key_position + key_marker.len();
        let Some(value_offset) = xml[after_key..].find('<') else {
            return MINIMAL_ENTITLEMENTS.to_owned();
        };
        let value_start = after_key + value_offset;
        let Some(value_end_offset) = xml[value_start..].find('>') else {
            return MINIMAL_ENTITLEMENTS.to_owned();
        };
        let value_end = value_start + value_end_offset + 1;
        let mut updated = String::with_capacity(xml.len() + 8);
        updated.push_str(&xml[..value_start]);
        updated.push_str("<true/>");
        updated.push_str(&xml[value_end..]);
        return updated;
    }
    let Some(dict_end) = xml.rfind("</dict>") else {
        return MINIMAL_ENTITLEMENTS.to_owned();
    };
    let mut updated = String::with_capacity(xml.len() + key_marker.len() + 24);
    updated.push_str(&xml[..dict_end]);
    updated.push_str(&key_marker);
    updated.push_str("<true/>");
    updated.push_str(&xml[dict_end..]);
    updated
}

/// Checks that the entitlement key is present and followed by `<true/>`.
pub fn has_get_task_allow_true(xml: &str) -> bool {
    let key_marker = format!("<key>{GET_TASK_ALLOW_KEY}</key>");
    let Some(key_position) = xml.find(&key_marker) else {
        return false;
    };
    let rest = xml[key_position + key_marker.len()..].trim_start();
    rest.starts_with("<true/>") || rest.starts_with("<true></true>") || rest.starts_with("<true />")
}

/// Validates a captured 32-byte passphrase against discovered encrypted
/// WeChat databases, read-only through wxflow's private snapshot cache.
pub fn verify_captured_database_key(
    key_candidate: &str,
    cache_root: &Path,
) -> Result<VerifiedDatabaseKey, String> {
    let parsed_candidate = crate::wechat_keys::DatabaseKeyCandidate::parse(key_candidate)?;
    let accounts = crate::wechat::discover_accounts()?;
    let mut candidates = Vec::new();
    for account in &accounts {
        for database in &account.databases {
            if database.format == crate::wechat::DatabaseFileFormat::EncryptedOrUnknown {
                candidates.push((account, database));
            }
        }
    }
    let encrypted_database_count = candidates.len();
    // Prefer small, reliable databases first so key validation is fast and
    // copies as little user data as possible into the private snapshot cache.
    candidates.sort_by_key(|(_, database)| {
        let category_rank = match database.category.as_str() {
            "contact" => 0,
            "session" => 1,
            "message" => 2,
            "resource" => 3,
            _ => 4,
        };
        (category_rank, database.size_bytes)
    });
    let mut attempts = 0usize;
    let mut last_error = None;
    for (account, database) in candidates {
        let source_path = Path::new(&account.account_path).join(&database.relative_path);
        match parsed_candidate.matches_database(&source_path) {
            Ok(true) => {}
            Ok(false) => continue,
            Err(error) => {
                last_error = Some(error);
                continue;
            }
        }
        if attempts >= 24 {
            break;
        }
        attempts += 1;
        match crate::wechat_schema::open_database_file(
            Path::new(&account.account_path),
            &database.relative_path,
            cache_root,
            Some(key_candidate),
        ) {
            Ok(opened) => {
                drop(opened);
                return Ok(VerifiedDatabaseKey {
                    account_id: account.account_id.clone(),
                    database_relative_path: database.relative_path.clone(),
                    encrypted_database_count,
                });
            }
            Err(error) => last_error = Some(error),
        }
    }
    Err(match last_error {
        Some(detail) => format!(
            "捕获到 32 字节候选口令，但无法通过任一加密微信数据库校验（已尝试 {attempts} 个）：{detail}"
        ),
        None => "没有发现可用于校验的加密微信数据库".to_owned(),
    })
}

/// Runs the full clone-capture workflow. `work_root` is the dedicated
/// `wechat-debug-clone` directory under wxflow's cache directory;
/// `snapshot_cache_root` is the existing `wechat-snapshots` cache directory.
/// Progress is reported synchronously through `on_progress`.
pub fn capture_database_key_via_clone(
    helper_program: &Path,
    work_root: &Path,
    snapshot_cache_root: &Path,
    capture_timeout: std::time::Duration,
    on_progress: &mut dyn FnMut(CloneCaptureStage, CloneCaptureStatus, Option<&str>),
) -> Result<CloneCaptureResult, String> {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        platform::run(
            helper_program,
            work_root,
            snapshot_cache_root,
            capture_timeout,
            on_progress,
        )
    }
    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    {
        let _ = (helper_program, work_root, snapshot_cache_root, capture_timeout);
        on_progress(CloneCaptureStage::Preflight, CloneCaptureStatus::Running, None);
        let message = "自动克隆副本捕获流程目前只支持 macOS Apple Silicon（ARM64）";
        on_progress(
            CloneCaptureStage::Preflight,
            CloneCaptureStatus::Failed,
            Some(message),
        );
        Err(message.to_owned())
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod platform {
    use super::*;

    use std::collections::VecDeque;
    use std::ffi::c_void;
    use std::io::{BufRead, BufReader, Read};
    use std::process::{Command, Stdio};
    use std::sync::mpsc::{self, RecvTimeoutError};
    use std::time::{Duration, Instant};

    use axuielement::AXUIElement;

    const HELPER_READY_MARKER: &str = "WXFLOW_HELPER_READY";
    const READY_TIMEOUT: Duration = Duration::from_secs(40);
    const WINDOW_TIMEOUT: Duration = Duration::from_secs(30);
    const LAUNCH_TIMEOUT: Duration = Duration::from_secs(25);
    const POLL_INTERVAL: Duration = Duration::from_millis(200);

    const CG_EVENT_SOURCE_STATE_HID_SYSTEM: i32 = 1;
    const CG_HID_EVENT_TAP: u32 = 0;
    const CG_EVENT_MOUSE_MOVED: u32 = 5;
    const CG_EVENT_LEFT_MOUSE_DOWN: u32 = 1;
    const CG_EVENT_LEFT_MOUSE_UP: u32 = 2;
    const CG_MOUSE_BUTTON_LEFT: u32 = 0;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGPoint {
        x: f64,
        y: f64,
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventSourceCreate(state_id: i32) -> *mut c_void;
        fn CGEventCreateMouseEvent(
            source: *mut c_void,
            mouse_type: u32,
            mouse_cursor_position: CGPoint,
            mouse_button: u32,
        ) -> *mut c_void;
        fn CGEventPost(tap: u32, event: *mut c_void);
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFRelease(value: *const c_void);
    }

    struct Progress<'a> {
        callback: &'a mut dyn FnMut(CloneCaptureStage, CloneCaptureStatus, Option<&str>),
        current: Option<(CloneCaptureStage, String)>,
    }

    impl<'a> Progress<'a> {
        fn new(
            callback: &'a mut dyn FnMut(CloneCaptureStage, CloneCaptureStatus, Option<&str>),
        ) -> Self {
            Self {
                callback,
                current: None,
            }
        }

        fn start(&mut self, stage: CloneCaptureStage, detail: &str) {
            self.current = Some((stage, detail.to_owned()));
            (self.callback)(stage, CloneCaptureStatus::Running, Some(detail));
        }

        fn note(&mut self, detail: &str) {
            if let Some((stage, current_detail)) = &mut self.current {
                *current_detail = detail.to_owned();
                (self.callback)(*stage, CloneCaptureStatus::Running, Some(detail));
            }
        }

        fn finish(&mut self, detail: &str) {
            if let Some((stage, _)) = self.current.take() {
                (self.callback)(stage, CloneCaptureStatus::Done, Some(detail));
            }
        }

        fn fail_with_detail(&mut self, detail: &str) {
            if let Some((stage, _)) = self.current.take() {
                (self.callback)(stage, CloneCaptureStatus::Failed, Some(detail));
            }
        }
    }

    impl Drop for Progress<'_> {
        fn drop(&mut self) {
            if let Some((stage, detail)) = self.current.take() {
                (self.callback)(stage, CloneCaptureStatus::Failed, Some(&detail));
            }
        }
    }

    struct CapturedHelperKey {
        key_candidate: String,
        elapsed_ms: u64,
        target_module: String,
        target_address: String,
        target_kind: String,
    }

    #[derive(Debug, serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct KeyHelperResult {
        ok: bool,
        key_candidate: Option<String>,
        elapsed_ms: Option<u64>,
        target_module: Option<String>,
        target_address: Option<String>,
        target_kind: Option<String>,
        error_code: Option<String>,
        error: Option<String>,
    }

    pub(super) fn run(
        helper_program: &Path,
        work_root: &Path,
        snapshot_cache_root: &Path,
        capture_timeout: Duration,
        on_progress: &mut dyn FnMut(CloneCaptureStage, CloneCaptureStatus, Option<&str>),
    ) -> Result<CloneCaptureResult, String> {
        let started = Instant::now();
        let capture_timeout = if capture_timeout.is_zero() {
            DEFAULT_CAPTURE_TIMEOUT
        } else {
            capture_timeout.clamp(Duration::from_secs(15), Duration::from_secs(300))
        };

        let mut progress = Progress::new(on_progress);

        progress.start(
            CloneCaptureStage::Preflight,
            "检查官方微信、辅助功能授权与残留副本",
        );
        preflight(work_root)?;
        progress.finish("环境就绪：官方微信已安装、辅助功能已授权、没有运行中的微信");

        progress.start(
            CloneCaptureStage::Clone,
            "创建 APFS 写时复制临时副本（原版 /Applications/WeChat.app 保持不动）",
        );
        let mut run = CloneRun::create(work_root)?;
        progress.finish("已创建临时副本 WeChat-debug.app，原版微信未被改动");

        let outcome: Result<(VerifiedDatabaseKey, CapturedHelperKey, u32), String> = (|| {
            progress.start(
                CloneCaptureStage::Sign,
                "读取原版权限并仅为副本重签 ad-hoc 调试授权",
            );
            let original_entitlements = read_original_entitlements()?;
            let debug_entitlements = entitlements_with_get_task_allow(Some(&original_entitlements));
            let entitlements_path = run.write_entitlements(&debug_entitlements)?;
            sign_clone(&run.clone_app, &entitlements_path)?;
            progress.finish(
                "副本已重签并启用 get-task-allow（无需管理员密码、无需关闭 SIP）",
            );

            progress.start(
                CloneCaptureStage::Launch,
                "启动临时副本并等待登录窗口出现",
            );
            let initial_center = run.launch_and_locate_login()?;
            let pid = run.pid.ok_or_else(|| "临时副本 PID 未知".to_owned())?;
            progress.finish(&format!(
                "已启动临时副本（PID {pid}）并定位「进入微信」按钮"
            ));

            progress.start(
                CloneCaptureStage::Capture,
                "启动捕获助手并安装临时断点",
            );
            let captured = capture_with_auto_click(
                &mut run,
                helper_program,
                capture_timeout,
                initial_center,
                &mut progress,
            )?;
            progress.finish(&format!(
                "断点命中并捕获 32 字节账号口令（{} ms，目标 {} @ {}）",
                captured.elapsed_ms, captured.target_kind, captured.target_address
            ));

            progress.start(
                CloneCaptureStage::Verify,
                "用捕获的口令只读校验 SQLCipher 加密数据库",
            );
            let verified = verify_captured_database_key(&captured.key_candidate, snapshot_cache_root)?;
            progress.finish(&format!(
                "校验通过：{} · 共发现 {} 个加密或未知格式数据库",
                verified.database_relative_path, verified.encrypted_database_count
            ));
            Ok((verified, captured, pid))
        })();

        progress.start(
            CloneCaptureStage::Cleanup,
            "终止副本进程并删除临时副本与授权文件",
        );
        let cleanup_warning = run.cleanup();
        let original_reopened = reopen_original_wechat();
        if let Some(warning) = &cleanup_warning {
            progress.fail_with_detail(warning);
        } else if original_reopened {
            progress.finish("副本进程与临时文件已清理，已重新打开原版微信");
        } else {
            progress.finish("副本进程与临时文件已清理；请手动打开原版微信");
        }

        match outcome {
            Ok((verified, captured, pid)) => Ok(CloneCaptureResult {
                key_candidate: captured.key_candidate,
                pid,
                elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                target_module: captured.target_module,
                target_address: captured.target_address,
                target_kind: captured.target_kind,
                verified_account_id: verified.account_id,
                verified_database: verified.database_relative_path,
                encrypted_database_count: verified.encrypted_database_count,
                cleanup_warning,
                original_reopened,
            }),
            Err(error) => Err(match cleanup_warning {
                Some(warning) => format!("{error}；另外清理临时副本时出现问题：{warning}"),
                None => error,
            }),
        }
    }

    fn preflight(work_root: &Path) -> Result<(), String> {
        if !Path::new(ORIGINAL_WECHAT_APP).exists() {
            return Err("未找到 /Applications/WeChat.app，请先安装官方微信。".to_owned());
        }
        if !axuielement::prelude::is_process_trusted() {
            return Err(
                "未获得 macOS「辅助功能」授权，自动点击「进入微信」无法执行。请打开 系统设置 → 隐私与安全性 → 辅助功能，开启 wxflow 后重试。"
                    .to_owned(),
            );
        }
        cleanup_stale_runs(work_root)?;
        let running = crate::wechat_key_acquisition::discover_wechat_processes()?;
        if let Some(process) = running.first() {
            return Err(format!(
                "检测到正在运行的微信主进程（{}，PID {}）。为避免与原版微信的容器与单实例冲突，请先完全退出微信（⌘Q）后再开始自动流程。",
                process.process_name, process.pid
            ));
        }
        Ok(())
    }

    fn cleanup_stale_runs(work_root: &Path) -> Result<(), String> {
        if !work_root.exists() {
            return Ok(());
        }
        for pid in pids_under_dir(work_root) {
            terminate_pid(pid);
        }
        let entries = std::fs::read_dir(work_root)
            .map_err(|error| format!("无法读取临时副本目录 {}：{error}", work_root.display()))?;
        for entry in entries {
            let entry = entry.map_err(|error| format!("无法读取临时副本目录项：{error}"))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with("run-") {
                continue;
            }
            let path = entry.path();
            for pid in pids_under_dir(&path) {
                terminate_pid(pid);
            }
            remove_dir_all_with_retry(&path).map_err(|error| {
                format!("无法清理残留副本目录 {}：{error}", path.display())
            })?;
        }
        Ok(())
    }

    fn reopen_original_wechat() -> bool {
        Command::new("/usr/bin/open")
            .arg(ORIGINAL_WECHAT_APP)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }

    struct CloneRun {
        run_dir: PathBuf,
        clone_app: PathBuf,
        pid: Option<u32>,
        cleaned: bool,
    }

    impl CloneRun {
        fn create(work_root: &Path) -> Result<Self, String> {
            std::fs::create_dir_all(work_root)
                .map_err(|error| format!("无法创建临时副本目录 {}：{error}", work_root.display()))?;
            let work_root = resolved_path(work_root);
            let run_dir = work_root.join(format!("run-{}", uuid::Uuid::new_v4().simple()));
            std::fs::create_dir_all(&run_dir)
                .map_err(|error| format!("无法创建本次运行目录 {}：{error}", run_dir.display()))?;
            let clone_app = run_dir.join("WeChat-debug.app");
            let run = Self {
                run_dir,
                clone_app,
                pid: None,
                cleaned: false,
            };
            clone_app_bundle(&run.clone_app)?;
            Ok(run)
        }

        fn write_entitlements(&self, xml: &str) -> Result<PathBuf, String> {
            let path = self.run_dir.join("debug-entitlements.plist");
            std::fs::write(&path, xml)
                .map_err(|error| format!("无法写入临时授权文件：{error}"))?;
            Ok(path)
        }

        fn launch_and_locate_login(&mut self) -> Result<(f64, f64), String> {
            let output = Command::new("/usr/bin/open")
                .arg("-n")
                .arg(&self.clone_app)
                .stdin(Stdio::null())
                .output()
                .map_err(|error| format!("无法启动临时副本：{error}"))?;
            if !output.status.success() {
                return Err(format!(
                    "启动临时副本失败：{}",
                    summarize_command_error(&output.stderr)
                ));
            }
            let launch_started = Instant::now();
            let expected_main = format!("{}/Contents/MacOS/WeChat", self.clone_app.display());
            let pid = loop {
                let mut found = None;
                for candidate in pids_under_dir(&self.run_dir) {
                    if process_path(candidate).as_deref() == Some(expected_main.as_str()) {
                        found = Some(candidate);
                        break;
                    }
                }
                if let Some(pid) = found {
                    break pid;
                }
                if launch_started.elapsed() >= LAUNCH_TIMEOUT {
                    return Err(
                        "临时微信副本启动超时，未找到副本主进程。请确认原版微信已完全退出后重试。"
                            .to_owned(),
                    );
                }
                std::thread::sleep(POLL_INTERVAL);
            };
            self.pid = Some(pid);
            let window_started = Instant::now();
            loop {
                if !crate::wechat_macos_capture::process_exists(pid) {
                    return Err("临时微信副本在等待登录窗口时退出。".to_owned());
                }
                if let Some(center) = locate_enter_button(pid) {
                    return Ok(center);
                }
                if window_started.elapsed() >= WINDOW_TIMEOUT {
                    return Err(
                        "等待临时副本的登录窗口超时（未找到「进入微信」按钮）。请确认当前微信账号停留在登录确认界面。"
                            .to_owned(),
                    );
                }
                std::thread::sleep(Duration::from_millis(400));
            }
        }

        fn cleanup(&mut self) -> Option<String> {
            if self.cleaned {
                return None;
            }
            self.cleaned = true;
            let mut warnings = Vec::new();
            if let Some(pid) = self.pid.take() {
                terminate_pid(pid);
                if crate::wechat_macos_capture::process_exists(pid) {
                    warnings.push(format!("副本主进程（PID {pid}）未能退出"));
                }
            }
            for _ in 0..4 {
                let pids = pids_under_dir(&self.run_dir);
                if pids.is_empty() {
                    break;
                }
                for pid in pids {
                    terminate_pid(pid);
                }
                std::thread::sleep(Duration::from_millis(120));
            }
            let leftover = pids_under_dir(&self.run_dir);
            if !leftover.is_empty() {
                warnings.push(format!("仍有副本子进程未退出：{leftover:?}"));
            }
            if self.run_dir.exists() {
                if let Err(error) = remove_dir_all_with_retry(&self.run_dir) {
                    warnings.push(format!(
                        "未能删除临时副本目录 {}：{error}",
                        self.run_dir.display()
                    ));
                }
            }
            if warnings.is_empty() {
                None
            } else {
                Some(warnings.join("；"))
            }
        }
    }

    impl Drop for CloneRun {
        fn drop(&mut self) {
            let _ = self.cleanup();
        }
    }

    fn clone_app_bundle(destination: &Path) -> Result<(), String> {
        let source = Path::new(ORIGINAL_WECHAT_APP);
        let info_plist = destination.join("Contents").join("Info.plist");
        let clone_output = Command::new("/bin/cp")
            .arg("-cR")
            .arg(source)
            .arg(destination)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("无法调用 /bin/cp 克隆微信副本：{error}"))?;
        if clone_output.status.success() && info_plist.exists() {
            return Ok(());
        }
        let clone_error = summarize_command_error(&clone_output.stderr);
        let _ = std::fs::remove_dir_all(destination);
        let fallback = Command::new("/bin/cp")
            .arg("-R")
            .arg(source)
            .arg(destination)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("无法调用 /bin/cp 复制微信副本：{error}"))?;
        if fallback.status.success() && info_plist.exists() {
            return Ok(());
        }
        let _ = std::fs::remove_dir_all(destination);
        let fallback_error = summarize_command_error(&fallback.stderr);
        Err(format!(
            "克隆微信副本失败：APFS 克隆错误（{clone_error}），普通复制错误（{fallback_error}）"
        ))
    }

    fn read_original_entitlements() -> Result<String, String> {
        let output = Command::new("/usr/bin/codesign")
            .args(["-d", "--entitlements", ":-"])
            .arg(ORIGINAL_WECHAT_APP)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("无法调用 codesign 读取微信权限：{error}"))?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        if let Some(xml) = extract_entitlements_xml(&stdout) {
            return Ok(xml);
        }
        Err(format!(
            "无法读取官方微信的签名权限信息：{}",
            summarize_command_error(&output.stderr)
        ))
    }

    fn sign_clone(clone_app: &Path, entitlements_path: &Path) -> Result<(), String> {
        let output = Command::new("/usr/bin/codesign")
            .args(["--force", "--sign", "-", "--entitlements"])
            .arg(entitlements_path)
            .args(["--timestamp=none"])
            .arg(clone_app)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("无法调用 codesign 重签临时副本：{error}"))?;
        if !output.status.success() {
            return Err(format!(
                "重签临时副本失败：{}",
                summarize_command_error(&output.stderr)
            ));
        }
        let verify = Command::new("/usr/bin/codesign")
            .args(["-d", "--entitlements", ":-"])
            .arg(clone_app)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("无法校验临时副本签名：{error}"))?;
        let stdout = String::from_utf8_lossy(&verify.stdout);
        if !has_get_task_allow_true(&stdout) {
            return Err("临时副本重签后未包含 get-task-allow 调试授权".to_owned());
        }
        Ok(())
    }

    fn capture_with_auto_click(
        run: &mut CloneRun,
        helper_program: &Path,
        capture_timeout: Duration,
        initial_center: (f64, f64),
        progress: &mut Progress,
    ) -> Result<CapturedHelperKey, String> {
        let pid = run.pid.ok_or_else(|| "临时副本 PID 未知".to_owned())?;
        if !helper_program.exists() {
            return Err(format!(
                "无法定位捕获助手程序：{}",
                helper_program.display()
            ));
        }
        let mut child = Command::new(helper_program)
            .arg("--wechat-key-helper")
            .arg("--pid")
            .arg(pid.to_string())
            .arg("--timeout")
            .arg(capture_timeout.as_secs().to_string())
            .arg("--ready-signal")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("无法启动密钥捕获助手：{error}"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "无法读取捕获助手输出".to_owned())?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| "无法读取捕获助手诊断输出".to_owned())?;

        let (ready_tx, ready_rx) = mpsc::channel::<()>();
        let stderr_handle = std::thread::spawn(move || {
            let reader = BufReader::new(stderr);
            let mut collected = String::new();
            let mut signaled = false;
            for line in reader.lines() {
                let Ok(line) = line else {
                    break;
                };
                if !signaled && line.trim() == HELPER_READY_MARKER {
                    signaled = true;
                    let _ = ready_tx.send(());
                }
                if collected.len() < 4096 {
                    collected.push_str(&line);
                    collected.push('\n');
                }
            }
            collected
        });
        let stdout_handle = std::thread::spawn(move || {
            let mut text = String::new();
            let mut reader = BufReader::new(stdout);
            let _ = reader.read_to_string(&mut text);
            text
        });

        let ready_deadline = Instant::now() + READY_TIMEOUT;
        let mut ready = false;
        loop {
            if Instant::now() >= ready_deadline {
                break;
            }
            match ready_rx.recv_timeout(Duration::from_millis(100)) {
                Ok(()) => {
                    ready = true;
                    break;
                }
                Err(RecvTimeoutError::Timeout) => {
                    if let Ok(Some(status)) = child.try_wait() {
                        let stdout_text = stdout_handle.join().unwrap_or_default();
                        let stderr_text = stderr_handle.join().unwrap_or_default();
                        return Err(helper_failure_message(
                            &stdout_text,
                            &stderr_text,
                            Some(status),
                        ));
                    }
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }

        if !ready {
            if let Ok(Some(status)) = child.try_wait() {
                let stdout_text = stdout_handle.join().unwrap_or_default();
                let stderr_text = stderr_handle.join().unwrap_or_default();
                return Err(helper_failure_message(
                    &stdout_text,
                    &stderr_text,
                    Some(status),
                ));
            }
            let _ = child.kill();
            let _ = child.wait();
            let stdout_text = stdout_handle.join().unwrap_or_default();
            let stderr_text = stderr_handle.join().unwrap_or_default();
            return Err(helper_failure_message(&stdout_text, &stderr_text, None));
        }

        progress.note("断点已就绪，正在将副本窗口置前并自动点击「进入微信」");
        if let Some(center) = locate_enter_button(pid) {
            activate_and_click(pid, center)?;
        } else {
            activate_and_click(pid, initial_center)?;
        }

        let deadline = Instant::now() + capture_timeout + Duration::from_secs(15);
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        let _ = stdout_handle.join();
                        let _ = stderr_handle.join();
                        return Err(format!(
                            "等待捕获口令超时（{} 秒内未命中密钥派生调用）。已自动点击「进入微信」，请确认副本登录窗口显示的是当前账号的登录确认界面。",
                            capture_timeout.as_secs()
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("等待捕获助手退出失败：{error}"));
                }
            }
        };
        let stdout_text = stdout_handle.join().unwrap_or_default();
        let stderr_text = stderr_handle.join().unwrap_or_default();
        if !status.success() {
            return Err(helper_failure_message(
                &stdout_text,
                &stderr_text,
                Some(status),
            ));
        }
        let result_line = stdout_text
            .lines()
            .rev()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .ok_or_else(|| helper_failure_message(&stdout_text, &stderr_text, Some(status)))?;
        let helper: KeyHelperResult = serde_json::from_str(result_line)
            .map_err(|_| "密钥捕获助手返回了无法解析的结果".to_owned())?;
        if !helper.ok {
            let code = helper
                .error_code
                .unwrap_or_else(|| "capture_failed".to_owned());
            let message = helper
                .error
                .unwrap_or_else(|| "数据库密钥捕获失败".to_owned());
            return Err(format!("密钥捕获失败（{code}）：{message}"));
        }
        let key_candidate = helper
            .key_candidate
            .ok_or_else(|| "密钥捕获助手没有返回密钥候选".to_owned())?;
        Ok(CapturedHelperKey {
            key_candidate,
            elapsed_ms: helper.elapsed_ms.unwrap_or(0),
            target_module: helper.target_module.unwrap_or_default(),
            target_address: helper.target_address.unwrap_or_default(),
            target_kind: helper.target_kind.unwrap_or_default(),
        })
    }

    fn helper_failure_message(
        stdout_text: &str,
        stderr_text: &str,
        status: Option<std::process::ExitStatus>,
    ) -> String {
        if let Some(line) = stdout_text
            .lines()
            .rev()
            .map(str::trim)
            .find(|line| !line.is_empty())
        {
            if let Ok(helper) = serde_json::from_str::<KeyHelperResult>(line) {
                if !helper.ok {
                    let code = helper
                        .error_code
                        .unwrap_or_else(|| "capture_failed".to_owned());
                    let message = helper
                        .error
                        .unwrap_or_else(|| "数据库密钥捕获失败".to_owned());
                    return format!("密钥捕获失败（{code}）：{message}");
                }
            }
        }
        let cleaned_stderr: String = stderr_text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && *line != HELPER_READY_MARKER)
            .take(6)
            .collect::<Vec<_>>()
            .join(" / ");
        match status {
            Some(status) => {
                let code = status
                    .code()
                    .map(|code| code.to_string())
                    .unwrap_or_else(|| "signal".to_owned());
                if cleaned_stderr.is_empty() {
                    format!("密钥捕获助手异常退出（{code}），没有返回结果")
                } else {
                    format!("密钥捕获助手异常退出（{code}）：{}", truncate_text(&cleaned_stderr, 400))
                }
            }
            None => {
                if cleaned_stderr.is_empty() {
                    "等待密钥捕获助手安装断点超时".to_owned()
                } else {
                    format!(
                        "等待密钥捕获助手安装断点超时：{}",
                        truncate_text(&cleaned_stderr, 400)
                    )
                }
            }
        }
    }

    fn summarize_command_error(stderr: &[u8]) -> String {
        let text = String::from_utf8_lossy(stderr);
        let joined = text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .take(4)
            .collect::<Vec<_>>()
            .join(" / ");
        if joined.is_empty() {
            "无错误输出".to_owned()
        } else {
            truncate_text(&joined, 400)
        }
    }

    fn truncate_text(value: &str, max_chars: usize) -> String {
        let mut out: String = value.chars().take(max_chars).collect();
        if value.chars().count() > max_chars {
            out.push('…');
        }
        out
    }

    fn locate_enter_button(pid: u32) -> Option<(f64, f64)> {
        let app = AXUIElement::from_pid(i32::try_from(pid).ok()?)?;
        let _ = app.set_timeout(0.5);
        let mut queue: VecDeque<(AXUIElement, usize)> = VecDeque::new();
        let windows = app
            .element_array_attribute("AXWindows")
            .unwrap_or_default();
        if windows.is_empty() {
            for child in app.children().unwrap_or_default() {
                queue.push_back((child, 1));
            }
        } else {
            for window in windows {
                queue.push_back((window, 1));
            }
        }
        let mut visited = 0usize;
        while let Some((element, depth)) = queue.pop_front() {
            if visited >= 900 || depth > 12 {
                continue;
            }
            visited += 1;
            let role = element
                .string_attribute("AXRole")
                .ok()
                .flatten()
                .unwrap_or_default();
            if role == "AXButton" {
                let title = element
                    .string_attribute("AXTitle")
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                let description = element
                    .string_attribute("AXDescription")
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                if is_enter_wechat_label(&format!("{title} {description}")) {
                    if let Some(center) = element_center(&element) {
                        return Some(center);
                    }
                }
            }
            if depth < 12 {
                for child in element.children().unwrap_or_default() {
                    queue.push_back((child, depth + 1));
                }
            }
        }
        None
    }

    fn is_enter_wechat_label(label: &str) -> bool {
        let lower = label.to_ascii_lowercase();
        label.contains("进入微信")
            || lower.contains("enter wechat")
    }

    #[cfg(test)]
    mod button_label_tests {
        use super::is_enter_wechat_label;

        #[test]
        fn accepts_enter_wechat_but_rejects_generic_login() {
            assert!(is_enter_wechat_label("进入微信"));
            assert!(is_enter_wechat_label("Enter WeChat"));
            assert!(!is_enter_wechat_label("登录"));
            assert!(!is_enter_wechat_label("Log in"));
            assert!(!is_enter_wechat_label("Sign in"));
        }
    }

    fn element_center(element: &AXUIElement) -> Option<(f64, f64)> {
        let position = element.point_attribute("AXPosition").ok().flatten()?;
        let size = element.size_attribute("AXSize").ok().flatten()?;
        if size.width <= 0.0 || size.height <= 0.0 {
            return None;
        }
        Some((
            position.x + size.width / 2.0,
            position.y + size.height / 2.0,
        ))
    }

    fn activate_and_click(pid: u32, point: (f64, f64)) -> Result<(), String> {
        if let Some(app) = AXUIElement::from_pid(i32::try_from(pid).map_err(|_| "副本 PID 无效")?) {
            let _ = app.set_timeout(1.0);
            let _ = app.set_bool_attribute("AXFrontmost", true);
        }
        std::thread::sleep(Duration::from_millis(300));
        let center = locate_enter_button(pid).unwrap_or(point);
        post_mouse_click(center)
    }

    fn post_mouse_click(point: (f64, f64)) -> Result<(), String> {
        let source = unsafe { CGEventSourceCreate(CG_EVENT_SOURCE_STATE_HID_SYSTEM) };
        if source.is_null() {
            return Err("无法创建鼠标事件源（辅助功能授权可能未生效）".to_owned());
        }
        let location = CGPoint {
            x: point.0,
            y: point.1,
        };
        let post = |event_type: u32| -> bool {
            let event = unsafe {
                CGEventCreateMouseEvent(source, event_type, location, CG_MOUSE_BUTTON_LEFT)
            };
            if event.is_null() {
                return false;
            }
            unsafe {
                CGEventPost(CG_HID_EVENT_TAP, event);
                CFRelease(event as *const c_void);
            }
            true
        };
        let result = (|| {
            if !post(CG_EVENT_MOUSE_MOVED) {
                return Err("发送鼠标移动事件失败".to_owned());
            }
            std::thread::sleep(Duration::from_millis(80));
            if !post(CG_EVENT_LEFT_MOUSE_DOWN) || !post(CG_EVENT_LEFT_MOUSE_UP) {
                return Err("发送自动点击鼠标事件失败".to_owned());
            }
            Ok(())
        })();
        unsafe {
            CFRelease(source as *const c_void);
        }
        result
    }

    fn resolved_path(path: &Path) -> PathBuf {
        if let Ok(canonical) = std::fs::canonicalize(path) {
            return canonical;
        }
        if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
            return resolved_path(parent).join(name);
        }
        path.to_path_buf()
    }

    fn process_path(pid: u32) -> Option<String> {
        let ok_pid = i32::try_from(pid).ok()?;
        if ok_pid <= 0 {
            return None;
        }
        let mut buffer = [0u8; 4096];
        let length = unsafe {
            libc::proc_pidpath(
                ok_pid,
                buffer.as_mut_ptr().cast::<c_void>(),
                buffer.len() as u32,
            )
        };
        if length <= 0 || length as usize > buffer.len() {
            return None;
        }
        let bytes = &buffer[..length as usize];
        let end = bytes.iter().position(|byte| *byte == 0).unwrap_or(bytes.len());
        std::str::from_utf8(&bytes[..end]).ok().map(str::to_owned)
    }

    fn all_pids() -> Vec<u32> {
        let mut buffer = vec![0i32; 8192];
        let byte_len = (buffer.len() * std::mem::size_of::<i32>()) as i32;
        let count =
            unsafe { libc::proc_listallpids(buffer.as_mut_ptr().cast::<c_void>(), byte_len) };
        if count <= 0 {
            return Vec::new();
        }
        let count = (count as usize).min(buffer.len());
        buffer
            .into_iter()
            .take(count)
            .filter_map(|pid| u32::try_from(pid).ok())
            .filter(|pid| *pid > 0 && *pid != std::process::id())
            .collect()
    }

    fn pids_under_dir(dir: &Path) -> Vec<u32> {
        let prefix = resolved_path(dir);
        let own_pid = std::process::id();
        let mut found = Vec::new();
        for pid in all_pids() {
            if pid == own_pid {
                continue;
            }
            let Some(path) = process_path(pid) else {
                continue;
            };
            if Path::new(&path).starts_with(&prefix) {
                found.push(pid);
            }
        }
        found
    }

    fn terminate_pid(pid: u32) {
        if pid == 0 || pid == std::process::id() {
            return;
        }
        unsafe {
            libc::kill(pid as i32, libc::SIGTERM);
        }
        if wait_for_process_exit(pid, Duration::from_millis(1500)) {
            return;
        }
        unsafe {
            libc::kill(pid as i32, libc::SIGKILL);
        }
        let _ = wait_for_process_exit(pid, Duration::from_millis(1000));
    }

    fn wait_for_process_exit(pid: u32, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if !crate::wechat_macos_capture::process_exists(pid) {
                return true;
            }
            if Instant::now() >= deadline {
                return !crate::wechat_macos_capture::process_exists(pid);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn remove_dir_all_with_retry(path: &Path) -> std::io::Result<()> {
        let mut last_error = None;
        for attempt in 0..5 {
            match std::fs::remove_dir_all(path) {
                Ok(()) => return Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(error) => {
                    last_error = Some(error);
                    if attempt < 4 {
                        std::thread::sleep(Duration::from_millis(150));
                    }
                }
            }
        }
        Err(last_error.unwrap_or_else(|| std::io::Error::other("删除临时副本目录失败")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGINAL_XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\"><plist version=\"1.0\"><dict><key>com.apple.application-identifier</key><string>TEAM.com.tencent.xinWeChat</string><key>com.apple.security.app-sandbox</key><true/><key>com.apple.security.application-groups</key><array><string>TEAM.com.tencent.xinWeChat</string></array></dict></plist>";

    #[test]
    fn extracts_plist_from_codesign_stdout_with_prefix() {
        let output = format!("Executable=/Applications/WeChat.app/Contents/MacOS/WeChat\n{ORIGINAL_XML}\n");
        assert_eq!(extract_entitlements_xml(&output).as_deref(), Some(ORIGINAL_XML));
        assert_eq!(extract_entitlements_xml("no plist here"), None);
    }

    #[test]
    fn inserts_get_task_allow_and_preserves_other_entitlements() {
        let updated = entitlements_with_get_task_allow(Some(ORIGINAL_XML));
        assert!(has_get_task_allow_true(&updated));
        assert!(updated.contains("<key>com.apple.security.app-sandbox</key><true/>"));
        assert!(updated.contains(
            "<key>com.apple.security.application-groups</key><array><string>TEAM.com.tencent.xinWeChat</string></array>"
        ));
        assert!(updated.ends_with("</plist>"));
    }

    #[test]
    fn replaces_existing_false_get_task_allow() {
        let xml = "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>com.apple.security.get-task-allow</key><false/><key>a</key><true/></dict></plist>";
        let updated = entitlements_with_get_task_allow(Some(xml));
        assert!(has_get_task_allow_true(&updated));
        assert!(!updated.contains("<false/>"));
        assert!(updated.contains("<key>a</key><true/>"));
    }

    #[test]
    fn keeps_existing_true_get_task_allow_idempotently() {
        let inserted = entitlements_with_get_task_allow(Some(ORIGINAL_XML));
        let again = entitlements_with_get_task_allow(Some(&inserted));
        assert_eq!(inserted, again);
        assert!(has_get_task_allow_true(&again));
    }

    #[test]
    fn falls_back_to_minimal_entitlements_without_original_plist() {
        let minimal = entitlements_with_get_task_allow(None);
        assert!(has_get_task_allow_true(&minimal));
        assert!(!has_get_task_allow_true(ORIGINAL_XML));
    }

    #[test]
    fn stage_codes_and_labels_are_stable() {
        assert_eq!(CloneCaptureStage::Preflight.code(), "preflight");
        assert_eq!(CloneCaptureStage::Capture.code(), "capture");
        assert_eq!(CloneCaptureStage::Cleanup.code(), "cleanup");
        assert_eq!(CloneCaptureStatus::Running.code(), "running");
        assert_eq!(CloneCaptureStatus::Done.code(), "done");
        assert_eq!(CloneCaptureStatus::Failed.code(), "failed");
        assert!(!CloneCaptureStage::Verify.label().is_empty());
    }
}
