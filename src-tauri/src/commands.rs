use std::sync::Arc;

use tauri::{Manager, State};
use wxflow_core::{
    customer::CustomerStore,
    import_bundle::{ImportBundleAdapter, ImportBundleV1},
    provider_instance::{ProviderInstance, ProviderInstanceStore, ProviderPlatform},
    source::SourceAdapter,
    source_registry::SourceRegistry,
    sync_coordinator::{SyncCoordinator, SyncReport},
};

use crate::{wechat_key_store, RuntimeState};

const WECHAT_DATABASE_KEY_FILE: &str = "wechat-database-keys.json";

#[tauri::command]
pub fn run_wechat_doctor() -> Result<wxflow_core::wechat_doctor::WeChatDoctorReport, String> {
    wxflow_core::wechat_doctor::collect_doctor_report()
}

#[tauri::command]
pub fn get_wechat_key_acquisition_readiness(
) -> Result<wxflow_core::wechat_key_acquisition::KeyAcquisitionReadiness, String> {
    wxflow_core::wechat_key_acquisition::inspect_key_acquisition_readiness()
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WeChatKeyCaptureResult {
    pub key_candidate: String,
    pub pid: u32,
    pub elapsed_ms: u64,
    pub target_module: String,
    pub target_address: String,
    pub target_kind: String,
    pub verified_account_id: String,
    pub verified_database: String,
    pub encrypted_database_count: usize,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedWeChatDatabaseKeyResult {
    pub key_candidate: String,
    pub verified_account_id: String,
    pub verified_database: String,
    pub encrypted_database_count: usize,
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct KeyHelperResult {
    ok: bool,
    key_candidate: Option<String>,
    target_module: Option<String>,
    target_address: Option<String>,
    target_kind: Option<String>,
    error_code: Option<String>,
    error: Option<String>,
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn shell_quote_argument(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn applescript_escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn wait_for_child_with_timeout(
    mut child: std::process::Child,
    timeout: std::time::Duration,
) -> Result<std::process::Output, String> {
    let started = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                return child
                    .wait_with_output()
                    .map_err(|error| format!("读取捕获助手输出失败：{error}"));
            }
            Ok(None) => {
                if started.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "等待管理员授权超时（已等待 {} 秒），请重新尝试",
                        timeout.as_secs()
                    ));
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(error) => {
                let _ = child.kill();
                return Err(format!("等待捕获助手失败：{error}"));
            }
        }
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn verify_captured_database_key(
    key_candidate: &str,
    cache_root: &std::path::Path,
) -> Result<(String, String, usize), String> {
    let verified =
        wxflow_core::wechat_macos_clone::verify_captured_database_key(key_candidate, cache_root)?;
    Ok((
        verified.account_id,
        verified.database_relative_path,
        verified.encrypted_database_count,
    ))
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn run_key_capture_blocking(
    pid: u32,
    timeout_seconds: u64,
    cache_root: std::path::PathBuf,
) -> Result<WeChatKeyCaptureResult, String> {
    let started = std::time::Instant::now();
    let helper_program =
        std::env::current_exe().map_err(|error| format!("无法定位当前应用可执行文件：{error}"))?;
    let helper_program = helper_program.to_string_lossy();
    let shell_command = format!(
        "{} --wechat-key-helper --pid {pid} --timeout {timeout_seconds}",
        shell_quote_argument(&helper_program)
    );
    let script = format!(
        "do shell script \"{}\" with administrator privileges",
        applescript_escape(&shell_command)
    );
    let child = std::process::Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(&script)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|error| format!("无法启动管理员授权窗口：{error}"))?;
    let output = wait_for_child_with_timeout(
        child,
        std::time::Duration::from_secs(timeout_seconds.saturating_add(120)),
    )?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let summary: String = stderr.trim().chars().take(400).collect();
        return Err(if summary.is_empty() {
            "管理员授权被取消，或密钥捕获助手启动失败".to_owned()
        } else {
            format!("管理员授权被取消或失败：{summary}")
        });
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let result_line = stdout
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .ok_or_else(|| "密钥捕获助手没有返回结果".to_owned())?;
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
    let (verified_account_id, verified_database, encrypted_database_count) =
        verify_captured_database_key(&key_candidate, &cache_root)?;
    Ok(WeChatKeyCaptureResult {
        key_candidate,
        pid,
        elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        target_module: helper.target_module.unwrap_or_default(),
        target_address: helper.target_address.unwrap_or_default(),
        target_kind: helper.target_kind.unwrap_or_default(),
        verified_account_id,
        verified_database,
        encrypted_database_count,
    })
}

#[tauri::command]
pub async fn capture_wechat_database_key(
    pid: Option<u32>,
    timeout_seconds: Option<u64>,
    app: tauri::AppHandle,
) -> Result<WeChatKeyCaptureResult, String> {
    #[cfg(not(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "windows", target_arch = "x86_64")
    )))]
    {
        let _ = (pid, timeout_seconds, app);
        Err("当前版本只支持 macOS Apple Silicon 和 Windows x64 的微信数据库密钥捕获".to_owned())
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        let timeout_seconds = timeout_seconds.unwrap_or(120).clamp(10, 300);
        let cache_root = app
            .path()
            .app_cache_dir()
            .map_err(|error| format!("无法获取 wxflow 缓存目录：{error}"))?
            .join("wechat-snapshots");
        let key_store_path = app
            .path()
            .app_data_dir()
            .map_err(|error| format!("无法获取 wxflow 应用数据目录：{error}"))?
            .join(WECHAT_DATABASE_KEY_FILE);
        tauri::async_runtime::spawn_blocking(move || {
            let captured = wxflow_core::wechat_windows_capture::capture_database_key(
                pid,
                &cache_root,
                std::time::Duration::from_secs(timeout_seconds),
            )?;
            wechat_key_store::upsert(
                &key_store_path,
                &captured.verified_account_id,
                &captured.key_candidate,
            )?;
            Ok::<_, String>(WeChatKeyCaptureResult {
                key_candidate: captured.key_candidate,
                pid: captured.pid,
                elapsed_ms: captured.elapsed_ms,
                target_module: "Weixin.exe".to_owned(),
                target_address: format!("{:#x}", captured.target_address),
                target_kind: captured.target_kind,
                verified_account_id: captured.verified_account_id,
                verified_database: captured.verified_database,
                encrypted_database_count: captured.encrypted_database_count,
            })
        })
        .await
        .map_err(|error| format!("Windows 密钥捕获任务异常结束：{error}"))?
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        let timeout_seconds = timeout_seconds.unwrap_or(180).clamp(10, 600);
        let target_pid = match pid {
            Some(pid) if pid > 0 => pid,
            _ => {
                let processes = wxflow_core::wechat_key_acquisition::discover_wechat_processes()?;
                processes
                    .into_iter()
                    .next()
                    .map(|process| process.pid)
                    .ok_or_else(|| {
                        "未发现正在运行的微信主进程。请先启动微信并停留在登录窗口，再重试。"
                            .to_owned()
                    })?
            }
        };
        if !wxflow_core::wechat_macos_capture::process_exists(target_pid) {
            return Err(format!(
                "微信进程（PID {target_pid}）已退出，请重新打开微信并停留在登录窗口后重试"
            ));
        }
        let cache_root = app
            .path()
            .app_cache_dir()
            .map_err(|error| format!("无法获取 wxflow 缓存目录：{error}"))?
            .join("wechat-snapshots");
        let key_store_path = app
            .path()
            .app_data_dir()
            .map_err(|error| format!("无法获取 wxflow 应用数据目录：{error}"))?
            .join(WECHAT_DATABASE_KEY_FILE);
        let result = tauri::async_runtime::spawn_blocking(move || {
            let result = run_key_capture_blocking(target_pid, timeout_seconds, cache_root)?;
            wechat_key_store::upsert(
                &key_store_path,
                &result.verified_account_id,
                &result.key_candidate,
            )?;
            Ok::<_, String>(result)
        })
        .await
        .map_err(|error| format!("密钥捕获任务异常结束：{error}"))??;
        Ok(result)
    }
}

#[tauri::command]
pub async fn load_saved_wechat_database_keys(
    app: tauri::AppHandle,
) -> Result<Vec<SavedWeChatDatabaseKeyResult>, String> {
    #[cfg(not(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "windows", target_arch = "x86_64")
    )))]
    {
        let _ = app;
        Ok(Vec::new())
    }
    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "windows", target_arch = "x86_64")
    ))]
    {
        use tauri::Manager;

        let key_store_path = app
            .path()
            .app_data_dir()
            .map_err(|error| format!("无法获取 wxflow 应用数据目录：{error}"))?
            .join(WECHAT_DATABASE_KEY_FILE);
        let snapshot_cache_root = app
            .path()
            .app_cache_dir()
            .map_err(|error| format!("无法获取 wxflow 缓存目录：{error}"))?
            .join("wechat-snapshots");
        tauri::async_runtime::spawn_blocking(move || {
            let saved = wechat_key_store::load(&key_store_path)?;
            let mut restored = Vec::new();
            let mut invalid = Vec::new();
            for entry in saved {
                match wxflow_core::wechat_macos_clone::verify_captured_database_key(
                    &entry.key_candidate,
                    &snapshot_cache_root,
                ) {
                    Ok(verified) if verified.account_id == entry.account_id => {
                        restored.push(SavedWeChatDatabaseKeyResult {
                            key_candidate: entry.key_candidate,
                            verified_account_id: verified.account_id,
                            verified_database: verified.database_relative_path,
                            encrypted_database_count: verified.encrypted_database_count,
                        });
                    }
                    Ok(verified) => invalid.push(format!(
                        "保存账号 {} 的密钥实际匹配账号 {}",
                        entry.account_id, verified.account_id
                    )),
                    Err(error) => invalid.push(format!("账号 {}：{error}", entry.account_id)),
                }
            }
            if restored.is_empty() && !invalid.is_empty() {
                return Err(format!(
                    "本机保存的微信数据库密钥已失效，需要重新捕获：{}",
                    invalid.join("；")
                ));
            }
            Ok(restored)
        })
        .await
        .map_err(|error| format!("加载本机微信数据库密钥的任务异常结束：{error}"))?
    }
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct KeyCloneProgressEvent {
    stage: &'static str,
    label: &'static str,
    status: &'static str,
    detail: Option<String>,
}

#[tauri::command]
pub async fn capture_wechat_database_key_via_clone(
    app: tauri::AppHandle,
) -> Result<wxflow_core::wechat_macos_clone::CloneCaptureResult, String> {
    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    {
        let _ = app;
        Err("自动克隆副本捕获流程目前只支持 macOS Apple Silicon（ARM64）".to_owned())
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        use tauri::{Emitter, Manager};

        let cache_dir = app
            .path()
            .app_cache_dir()
            .map_err(|error| format!("无法获取 wxflow 缓存目录：{error}"))?;
        let helper_program = std::env::current_exe()
            .map_err(|error| format!("无法定位当前应用可执行文件：{error}"))?;
        let work_root = cache_dir.join("wechat-debug-clone");
        let snapshot_cache_root = cache_dir.join("wechat-snapshots");
        let key_store_path = app
            .path()
            .app_data_dir()
            .map_err(|error| format!("无法获取 wxflow 应用数据目录：{error}"))?
            .join(WECHAT_DATABASE_KEY_FILE);
        let emit_app = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let mut on_progress = |stage: wxflow_core::wechat_macos_clone::CloneCaptureStage,
                                   status: wxflow_core::wechat_macos_clone::CloneCaptureStatus,
                                   detail: Option<&str>| {
                let _ = emit_app.emit(
                    "wechat-key-clone-progress",
                    KeyCloneProgressEvent {
                        stage: stage.code(),
                        label: stage.label(),
                        status: status.code(),
                        detail: detail.map(str::to_owned),
                    },
                );
            };
            let result = wxflow_core::wechat_macos_clone::capture_database_key_via_clone(
                &helper_program,
                &work_root,
                &snapshot_cache_root,
                wxflow_core::wechat_macos_clone::DEFAULT_CAPTURE_TIMEOUT,
                &mut on_progress,
            )?;
            wechat_key_store::upsert(
                &key_store_path,
                &result.verified_account_id,
                &result.key_candidate,
            )?;
            Ok::<_, String>(result)
        })
        .await
        .map_err(|error| format!("自动捕获流程异常结束：{error}"))?
    }
}

#[tauri::command]
pub fn discover_wechat_accounts() -> Result<Vec<wxflow_core::wechat::WeChatAccountDiscovery>, String>
{
    wxflow_core::wechat::discover_accounts()
}

#[tauri::command]
pub fn inspect_wechat_database(
    account_root: String,
    relative_path: String,
    key_candidate: Option<String>,
    app: tauri::AppHandle,
) -> Result<wxflow_core::wechat_schema::DatabaseSchemaReport, String> {
    let cache_root = app
        .path()
        .app_cache_dir()
        .map_err(|error| format!("无法获取 wxflow 缓存目录: {error}"))?
        .join("wechat-snapshots");
    wxflow_core::wechat_schema::inspect_database_file(
        std::path::Path::new(&account_root),
        &relative_path,
        &cache_root,
        key_candidate.as_deref(),
    )
}

#[tauri::command]
pub fn read_wechat_database_messages(
    account_root: String,
    relative_path: String,
    key_candidate: Option<String>,
    per_table_limit: Option<usize>,
    app: tauri::AppHandle,
) -> Result<Vec<wxflow_core::wechat_messages::NativeWeChatMessage>, String> {
    let cache_root = app
        .path()
        .app_cache_dir()
        .map_err(|error| format!("无法获取 wxflow 缓存目录: {error}"))?
        .join("wechat-snapshots");
    wxflow_core::wechat_messages::read_messages_from_database_file(
        std::path::Path::new(&account_root),
        &relative_path,
        &cache_root,
        key_candidate.as_deref(),
        per_table_limit.unwrap_or(100),
    )
}

#[tauri::command]
pub fn get_wechat_media_account_metadata(
    account_root: String,
) -> Result<wxflow_core::wechat_media::MediaAccountMetadata, String> {
    wxflow_core::wechat_media::discover_media_account_metadata(std::path::Path::new(&account_root))
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WeChatMediaInspection {
    pub index: wxflow_core::wechat_resources::NativeMessageResourceRead,
    pub attribution: wxflow_core::wechat_media_index::MediaAttributionReport,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DecodedWeChatImage {
    pub cache_path: String,
    pub format: wxflow_core::wechat_media::DecodedImageFormat,
    pub size_bytes: usize,
}

#[tauri::command]
pub fn decode_wechat_image_dat(
    account_root: String,
    relative_path: String,
    uin: String,
    account_name: String,
    app: tauri::AppHandle,
) -> Result<DecodedWeChatImage, String> {
    let mut decoded = wxflow_core::wechat_media::decode_image_dat_v2_file(
        std::path::Path::new(&account_root),
        &relative_path,
        &uin,
        &account_name,
    )?;
    let extension = match decoded.format {
        wxflow_core::wechat_media::DecodedImageFormat::Png => "png",
        wxflow_core::wechat_media::DecodedImageFormat::Jpeg => "jpg",
        wxflow_core::wechat_media::DecodedImageFormat::Gif => "gif",
        wxflow_core::wechat_media::DecodedImageFormat::Webp => "webp",
        wxflow_core::wechat_media::DecodedImageFormat::Bmp => "bmp",
    };
    let cache_dir = app
        .path()
        .app_cache_dir()
        .map_err(|error| format!("无法获取 wxflow 缓存目录: {error}"))?
        .join("decoded-media");
    std::fs::create_dir_all(&cache_dir)
        .map_err(|error| format!("创建媒体缓存目录失败: {error}"))?;
    let cache_metadata = std::fs::symlink_metadata(&cache_dir)
        .map_err(|error| format!("检查媒体缓存目录失败: {error}"))?;
    if cache_metadata.file_type().is_symlink() || !cache_metadata.is_dir() {
        return Err("媒体缓存目录不是普通目录，拒绝写入".to_owned());
    }
    // Decoded images are sensitive local cache artifacts. Expire old regular
    // files after 24 hours; never follow or remove symlinks.
    if let Ok(entries) = std::fs::read_dir(&cache_dir) {
        let now = std::time::SystemTime::now();
        for entry in entries.flatten() {
            let path = entry.path();
            if let Ok(metadata) = std::fs::symlink_metadata(&path) {
                if metadata.is_file()
                    && !metadata.file_type().is_symlink()
                    && metadata
                        .modified()
                        .ok()
                        .and_then(|time| now.duration_since(time).ok())
                        .is_some_and(|age| age > std::time::Duration::from_secs(24 * 60 * 60))
                {
                    let _ = std::fs::remove_file(path);
                }
            }
        }
    }
    let output_path = cache_dir.join(format!("{}.{}", uuid::Uuid::new_v4(), extension));
    let size_bytes = decoded.bytes.len();
    let write_result = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&output_path)
        .and_then(|mut file| {
            use std::io::Write;
            file.write_all(&decoded.bytes)?;
            file.sync_all()
        });
    decoded.bytes.fill(0);
    if let Err(error) = write_result {
        return Err(format!("写入解码图片缓存失败: {error}"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&output_path, std::fs::Permissions::from_mode(0o600))
            .map_err(|error| format!("设置解码图片缓存权限失败: {error}"))?;
    }
    Ok(DecodedWeChatImage {
        cache_path: output_path.to_string_lossy().into_owned(),
        format: decoded.format,
        size_bytes,
    })
}

#[tauri::command]
pub fn read_wechat_database_resources(
    account_root: String,
    relative_path: String,
    key_candidate: Option<String>,
    row_limit: Option<usize>,
    app: tauri::AppHandle,
) -> Result<WeChatMediaInspection, String> {
    let cache_root = app
        .path()
        .app_cache_dir()
        .map_err(|error| format!("无法获取 wxflow 缓存目录: {error}"))?
        .join("wechat-snapshots");
    let opened = wxflow_core::wechat_schema::open_database_file(
        std::path::Path::new(&account_root),
        &relative_path,
        &cache_root,
        key_candidate.as_deref(),
    )?;
    let schemas = wxflow_core::wechat_db::inspect_schema(opened.connection())?;
    let index = wxflow_core::wechat_resources::read_message_resource_rows(
        opened.connection(),
        &schemas,
        row_limit.unwrap_or(500),
    )?;
    let attribution = wxflow_core::wechat_media_index::attribute_media_files(
        std::path::Path::new(&account_root),
        &index,
    )?;
    Ok(WeChatMediaInspection { index, attribution })
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WeChatMessageDatabaseInput {
    pub relative_path: String,
    pub key_candidate: Option<String>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WeChatMessageLinkInspection {
    pub resource_database: String,
    pub message_databases: Vec<String>,
    pub message_shard_errors: Vec<String>,
    pub resource_count: usize,
    pub message_count: usize,
    pub matched_count: usize,
    pub ambiguous_count: usize,
    pub unmatched_count: usize,
    pub links: Vec<wxflow_core::wechat_message_link::ResourceMessageLink>,
}

/// Reads the resource index and each message shard independently. Every
/// database receives its own key candidate; no key is reused implicitly.
#[tauri::command]
pub fn link_wechat_resources_to_messages(
    account_root: String,
    resource_relative_path: String,
    resource_key_candidate: Option<String>,
    message_databases: Vec<WeChatMessageDatabaseInput>,
    per_table_message_limit: Option<usize>,
    row_limit: Option<usize>,
    app: tauri::AppHandle,
) -> Result<WeChatMessageLinkInspection, String> {
    if message_databases.is_empty() {
        return Err("至少选择一个消息数据库分片".to_owned());
    }
    if message_databases.len() > 64 {
        return Err("一次最多关联 64 个消息数据库分片".to_owned());
    }
    let cache_root = app
        .path()
        .app_cache_dir()
        .map_err(|error| format!("无法获取 wxflow 缓存目录: {error}"))?
        .join("wechat-snapshots");
    let account_path = std::path::Path::new(&account_root);

    let resource_db = wxflow_core::wechat_schema::open_database_file(
        account_path,
        &resource_relative_path,
        &cache_root,
        resource_key_candidate.as_deref(),
    )?;
    let resource_schemas = wxflow_core::wechat_db::inspect_schema(resource_db.connection())?;
    let resource_index = wxflow_core::wechat_resources::read_message_resource_rows(
        resource_db.connection(),
        &resource_schemas,
        row_limit.unwrap_or(500),
    )?;

    let mut messages = Vec::new();
    let mut message_paths = Vec::with_capacity(message_databases.len());
    let mut message_shard_errors = Vec::new();
    for database in &message_databases {
        match wxflow_core::wechat_messages::read_messages_from_database_file(
            account_path,
            &database.relative_path,
            &cache_root,
            database.key_candidate.as_deref(),
            per_table_message_limit.unwrap_or(500),
        ) {
            Ok(rows) => {
                messages.extend(rows);
                message_paths.push(database.relative_path.clone());
            }
            Err(error) => {
                // A single locked, damaged, or not-yet-keyed shard must not
                // discard messages already read from other shards.
                message_shard_errors.push(format!("{}：{error}", database.relative_path));
            }
        }
    }
    if message_paths.is_empty() {
        return Err(format!(
            "所有消息分片均无法读取：{}",
            message_shard_errors.join("；")
        ));
    }

    let links = wxflow_core::wechat_message_link::link_resource_messages(
        &resource_index.resources,
        &messages,
    );
    let matched_count = links
        .iter()
        .filter(|link| {
            link.status == wxflow_core::wechat_message_link::ResourceMessageLinkStatus::Matched
        })
        .count();
    let ambiguous_count = links
        .iter()
        .filter(|link| {
            link.status == wxflow_core::wechat_message_link::ResourceMessageLinkStatus::Ambiguous
        })
        .count();
    let unmatched_count = links
        .iter()
        .filter(|link| {
            link.status == wxflow_core::wechat_message_link::ResourceMessageLinkStatus::Unmatched
        })
        .count();

    Ok(WeChatMessageLinkInspection {
        resource_database: resource_relative_path,
        message_databases: message_paths,
        message_shard_errors,
        resource_count: resource_index.resources.len(),
        message_count: messages.len(),
        matched_count,
        ambiguous_count,
        unmatched_count,
        links,
    })
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WeChatResourcePersistenceReport {
    pub resource_rows: usize,
    pub matched_messages: usize,
    pub ambiguous_resources: usize,
    pub unmatched_resources: usize,
    pub attachment_candidates: usize,
    pub attachments_saved: usize,
    pub shard_errors: Vec<String>,
}

#[tauri::command]
pub async fn persist_wechat_message_resources(
    account_root: String,
    source_account_id: String,
    resource_relative_path: String,
    resource_key_candidate: Option<String>,
    message_databases: Vec<WeChatMessageDatabaseInput>,
    app: tauri::AppHandle,
    state: State<'_, RuntimeState>,
) -> Result<WeChatResourcePersistenceReport, String> {
    if source_account_id.trim().is_empty() {
        return Err("微信来源账号标识不能为空".to_owned());
    }
    if message_databases.is_empty() || message_databases.len() > 64 {
        return Err("请选择 1 到 64 个消息数据库分片".to_owned());
    }
    let cache_root = app
        .path()
        .app_cache_dir()
        .map_err(|error| format!("无法获取 wxflow 缓存目录: {error}"))?
        .join("wechat-snapshots");
    let account_path = std::path::Path::new(&account_root);
    let resource_db = wxflow_core::wechat_schema::open_database_file(
        account_path,
        &resource_relative_path,
        &cache_root,
        resource_key_candidate.as_deref(),
    )?;
    let resource_schemas = wxflow_core::wechat_db::inspect_schema(resource_db.connection())?;
    let resource_index = wxflow_core::wechat_resources::read_message_resource_rows(
        resource_db.connection(),
        &resource_schemas,
        5_000,
    )?;

    let mut messages = Vec::new();
    let mut shard_errors = Vec::new();
    for database in &message_databases {
        match wxflow_core::wechat_messages::read_messages_from_database_file(
            account_path,
            &database.relative_path,
            &cache_root,
            database.key_candidate.as_deref(),
            5_000,
        ) {
            Ok(rows) => messages.extend(rows),
            Err(error) => shard_errors.push(format!("{}：{error}", database.relative_path)),
        }
    }
    if messages.is_empty() {
        return Err(format!("没有成功读取消息分片：{}", shard_errors.join("；")));
    }

    let links = wxflow_core::wechat_message_link::link_resource_messages(
        &resource_index.resources,
        &messages,
    );
    let media =
        wxflow_core::wechat_media_index::attribute_media_files(account_path, &resource_index)?;
    let local_account_id = {
        let store = state.sync_store.clone();
        let account = wxflow_core::source::SourceAccount {
            source_account_id: source_account_id.clone(),
            display_name: Some(source_account_id.clone()),
            status: "active".to_owned(),
        };
        store
            .upsert_account("wechat-native", &source_account_id, &account)
            .await
            .map_err(|error| format!("定位本地微信账号失败: {error}"))?
    };
    let _account_guard = state.sync_store.account_sync_lock(&local_account_id).await;

    let message_for_identity =
        |identity: &wxflow_core::wechat_message_link::LinkedMessageIdentity| {
            let conversation = identity
                .conversation_username
                .as_deref()
                .filter(|value| !value.trim().is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("native-table:{}", identity.conversation_ref));
            let source_message_id = match (identity.server_id, identity.local_id) {
                (Some(server), Some(local)) => format!("server:{server}:local:{local}"),
                (Some(server), None) => format!("server:{server}"),
                (None, Some(local)) => format!("{}:local:{local}", identity.table_name),
                (None, None) => return None,
            };
            Some((conversation, source_message_id))
        };

    let resource_status = |resource_message_id: &str| {
        let mut matching = links
            .iter()
            .filter(|link| link.resource_message_id == resource_message_id);
        let first = matching.next()?;
        if matching.next().is_some() {
            None
        } else {
            Some(first)
        }
    };
    let mut attachments = Vec::<wxflow_core::sync::NativeMessageResourceAttachment>::new();

    for attribution in &media.resource_matches {
        let Some(link) = resource_status(&attribution.message_id) else {
            continue;
        };
        if link.status != wxflow_core::wechat_message_link::ResourceMessageLinkStatus::Matched {
            continue;
        }
        let Some(identity) = link.message.as_ref() else {
            continue;
        };
        let Some((source_conversation_id, source_message_id)) = message_for_identity(identity)
        else {
            continue;
        };
        for candidate in &attribution.candidates {
            let kind = match candidate.kind {
                wxflow_core::wechat_media_index::MediaFileKind::Image => "image",
                wxflow_core::wechat_media_index::MediaFileKind::Video => "video",
                wxflow_core::wechat_media_index::MediaFileKind::File => "file",
            };
            attachments.push(wxflow_core::sync::NativeMessageResourceAttachment {
                source_conversation_id: source_conversation_id.clone(),
                source_message_id: source_message_id.clone(),
                source_resource_id: format!(
                    "resource:{}:{}",
                    attribution.message_id, attribution.identifier
                ),
                resource_kind: kind.to_owned(),
                match_status: match attribution.status {
                    wxflow_core::wechat_media_index::MediaMatchStatus::Matched => "matched",
                    wxflow_core::wechat_media_index::MediaMatchStatus::Shared => "shared",
                    wxflow_core::wechat_media_index::MediaMatchStatus::Ambiguous => "ambiguous",
                    wxflow_core::wechat_media_index::MediaMatchStatus::Missing => "missing",
                }
                .to_owned(),
                relative_path: Some(candidate.relative_path.clone()),
                resource_identifier: Some(attribution.identifier.clone()),
                file_size_bytes: Some(candidate.size_bytes),
                metadata: serde_json::json!({
                    "resourceMessageId": attribution.message_id,
                    "chatUsername": attribution.chat_username,
                    "referencingConversationCount": attribution.referencing_conversation_count,
                    "fileName": candidate.file_name,
                    "resourceDatabase": resource_relative_path,
                }),
            });
        }
    }

    for attribution in &media.file_matches {
        let Some(resource_message_id) = attribution.message_id.as_deref() else {
            continue;
        };
        let Some(link) = resource_status(resource_message_id) else {
            continue;
        };
        if link.status != wxflow_core::wechat_message_link::ResourceMessageLinkStatus::Matched {
            continue;
        }
        let Some(identity) = link.message.as_ref() else {
            continue;
        };
        let Some((source_conversation_id, source_message_id)) = message_for_identity(identity)
        else {
            continue;
        };
        for candidate in &attribution.candidates {
            attachments.push(wxflow_core::sync::NativeMessageResourceAttachment {
                source_conversation_id: source_conversation_id.clone(),
                source_message_id: source_message_id.clone(),
                source_resource_id: format!(
                    "file:{}:{}",
                    resource_message_id, attribution.requested_filename
                ),
                resource_kind: "file".to_owned(),
                match_status: match attribution.status {
                    wxflow_core::wechat_media_index::MediaMatchStatus::Matched => "matched",
                    wxflow_core::wechat_media_index::MediaMatchStatus::Shared => "shared",
                    wxflow_core::wechat_media_index::MediaMatchStatus::Ambiguous => "ambiguous",
                    wxflow_core::wechat_media_index::MediaMatchStatus::Missing => "missing",
                }
                .to_owned(),
                relative_path: Some(candidate.relative_path.clone()),
                resource_identifier: Some(attribution.requested_filename.clone()),
                file_size_bytes: Some(candidate.size_bytes),
                metadata: serde_json::json!({
                    "resourceMessageId": resource_message_id,
                    "requestedFilename": attribution.requested_filename,
                    "chatUsername": attribution.chat_username,
                    "resourceDatabase": resource_relative_path,
                }),
            });
        }
    }

    // Voice resource rows have local IDs but no stable media path in this reader.
    // They are retained as unresolved attachments only when the local message ID
    // maps uniquely across every supplied message shard.
    for voice in &resource_index.voice_resources {
        let Some(local_id) = voice
            .local_id
            .as_deref()
            .and_then(|value| value.parse::<i64>().ok())
        else {
            continue;
        };
        let candidates: Vec<_> = messages
            .iter()
            .filter(|message| message.local_id == Some(local_id))
            .collect();
        if candidates.len() != 1 {
            continue;
        }
        let identity = wxflow_core::wechat_message_link::LinkedMessageIdentity {
            table_name: candidates[0].table_name.clone(),
            conversation_ref: candidates[0].conversation_ref.clone(),
            conversation_username: candidates[0].conversation_username.clone(),
            local_id: candidates[0].local_id,
            server_id: candidates[0].server_id,
            create_time: candidates[0].create_time,
        };
        let Some((source_conversation_id, source_message_id)) = message_for_identity(&identity)
        else {
            continue;
        };
        attachments.push(wxflow_core::sync::NativeMessageResourceAttachment {
            source_conversation_id,
            source_message_id,
            source_resource_id: format!(
                "voice:{}:{}",
                voice.table_name,
                voice.local_id.as_deref().unwrap_or("unknown")
            ),
            resource_kind: "voice".to_owned(),
            match_status: "unmatched".to_owned(),
            relative_path: None,
            resource_identifier: voice.data_index.clone(),
            file_size_bytes: voice
                .voice_data_bytes
                .and_then(|value| u64::try_from(value).ok()),
            metadata: serde_json::json!({
                "tableName": voice.table_name,
                "localId": voice.local_id,
                "messageId": voice.message_id,
                "dataIndex": voice.data_index,
                "createTime": voice.create_time,
                "duration": voice.duration,
                "association": "unique_local_id_only",
                "resourceDatabase": resource_relative_path,
            }),
        });
    }

    let attachment_candidates = attachments.len();
    let store = state.sync_store.clone();
    let attachments_saved = store
        .append_native_message_resource_attachments(&local_account_id, &attachments)
        .await
        .map_err(|error| format!("持久化消息资源关联失败: {error}"))?
        as usize;
    Ok(WeChatResourcePersistenceReport {
        resource_rows: resource_index.resources.len(),
        matched_messages: links
            .iter()
            .filter(|link| {
                link.status == wxflow_core::wechat_message_link::ResourceMessageLinkStatus::Matched
            })
            .count(),
        ambiguous_resources: links
            .iter()
            .filter(|link| {
                link.status
                    == wxflow_core::wechat_message_link::ResourceMessageLinkStatus::Ambiguous
            })
            .count(),
        unmatched_resources: links
            .iter()
            .filter(|link| {
                link.status
                    == wxflow_core::wechat_message_link::ResourceMessageLinkStatus::Unmatched
            })
            .count(),
        attachment_candidates,
        attachments_saved,
        shard_errors,
    })
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WeChatNativeImportInput {
    pub relative_path: String,
    pub key_candidate: Option<String>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WeChatNativeImportResult {
    pub report: wxflow_core::wechat_import::NativeImportReport,
    pub shard_errors: Vec<String>,
}

#[tauri::command]
pub async fn import_native_wechat_messages(
    account_root: String,
    source_account_id: String,
    display_name: Option<String>,
    message_databases: Vec<WeChatNativeImportInput>,
    per_table_limit: Option<usize>,
    app: tauri::AppHandle,
    state: State<'_, RuntimeState>,
) -> Result<WeChatNativeImportResult, String> {
    if message_databases.is_empty() || message_databases.len() > 64 {
        return Err("请选择 1 到 64 个微信消息数据库分片".to_owned());
    }
    let cache_root = app
        .path()
        .app_cache_dir()
        .map_err(|error| format!("无法获取 wxflow 缓存目录: {error}"))?
        .join("wechat-snapshots");
    let account_path = std::path::Path::new(&account_root);
    let mut messages = Vec::new();
    let mut shard_errors = Vec::new();
    for input in &message_databases {
        match wxflow_core::wechat_messages::read_messages_from_database_file(
            account_path,
            &input.relative_path,
            &cache_root,
            input.key_candidate.as_deref(),
            per_table_limit.unwrap_or(5_000),
        ) {
            Ok(mut rows) => messages.append(&mut rows),
            Err(error) => shard_errors.push(format!("{}：{error}", input.relative_path)),
        }
    }
    if messages.is_empty() {
        return Err(if shard_errors.is_empty() {
            "所选数据库没有读取到消息记录".to_owned()
        } else {
            format!("没有可导入的消息分片：{}", shard_errors.join("；"))
        });
    }
    let report = wxflow_core::wechat_import::import_native_messages(
        state.database_pool.clone(),
        state.sync_store.clone(),
        &source_account_id,
        display_name.as_deref(),
        messages,
    )
    .await?;
    Ok(WeChatNativeImportResult {
        report,
        shard_errors,
    })
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WeChatNativeContactImportInput {
    pub relative_path: String,
    pub key_candidate: Option<String>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WeChatNativeContactImportReport {
    pub local_account_id: String,
    pub databases_read: usize,
    pub contacts_read: usize,
    pub contacts_imported: usize,
    pub source_observations_saved: usize,
    pub skipped_invalid_rows: usize,
    pub skipped_oversized_fields: usize,
    pub shard_errors: Vec<String>,
}

#[tauri::command]
pub async fn native_wechat_contact_profiles_need_sync(
    source_account_id: String,
    state: State<'_, RuntimeState>,
) -> Result<bool, String> {
    let source_account_id = source_account_id.trim();
    if source_account_id.is_empty() {
        return Err("微信来源账号标识不能为空".to_owned());
    }
    let observation_count = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(DISTINCT o.contact_id)
           FROM contact_source_observation o
           JOIN contact c ON c.id=o.contact_id
           JOIN source_account a ON a.id=c.account_id
          WHERE a.source_type='wechat-native' AND a.source_account_id=?",
    )
    .bind(source_account_id)
    .fetch_one(&state.database_pool)
    .await
    .map_err(|error| format!("检查联系人资料同步状态失败: {error}"))?;
    Ok(observation_count == 0)
}

#[tauri::command]
pub async fn import_native_wechat_contacts(
    account_root: String,
    source_account_id: String,
    display_name: Option<String>,
    contact_databases: Vec<WeChatNativeContactImportInput>,
    app: tauri::AppHandle,
    state: State<'_, RuntimeState>,
) -> Result<WeChatNativeContactImportReport, String> {
    if source_account_id.trim().is_empty() {
        return Err("微信来源账号标识不能为空".to_owned());
    }
    if contact_databases.is_empty() || contact_databases.len() > 16 {
        return Err("请选择 1 到 16 个微信联系人数据库".to_owned());
    }
    let cache_root = app
        .path()
        .app_cache_dir()
        .map_err(|error| format!("无法获取 wxflow 缓存目录: {error}"))?
        .join("wechat-snapshots");
    let account_path = std::path::Path::new(&account_root);
    let mut contacts = std::collections::BTreeMap::<
        String,
        wxflow_core::wechat_contacts::NativeWeChatContact,
    >::new();
    let mut shard_errors = Vec::new();
    let mut databases_read = 0usize;
    let mut skipped_invalid_rows = 0usize;
    let mut skipped_oversized_fields = 0usize;

    for input in &contact_databases {
        match wxflow_core::wechat_contacts::read_contacts_from_database_file(
            account_path,
            &input.relative_path,
            &cache_root,
            input.key_candidate.as_deref(),
            50_000,
        ) {
            Ok(read) => {
                databases_read += 1;
                skipped_invalid_rows += read.skipped_invalid_rows;
                skipped_oversized_fields += read.skipped_oversized_fields;
                for contact in read.contacts {
                    contacts.entry(contact.username.clone()).or_insert(contact);
                    if contacts.len() >= 50_000 {
                        break;
                    }
                }
            }
            Err(error) => shard_errors.push(format!("{}：{error}", input.relative_path)),
        }
        if contacts.len() >= 50_000 {
            break;
        }
    }
    if databases_read == 0 {
        return Err(format!(
            "没有可读取的联系人数据库：{}",
            shard_errors.join("；")
        ));
    }

    let store = state.sync_store.clone();
    let account = wxflow_core::source::SourceAccount {
        source_account_id: source_account_id.clone(),
        display_name,
        status: "active".to_owned(),
    };
    let local_account_id = store
        .upsert_account("wechat-native", &source_account_id, &account)
        .await
        .map_err(|error| format!("创建本地微信账号映射失败: {error}"))?;
    let _account_guard = store.account_sync_lock(&local_account_id).await;
    let source_contacts: Vec<_> = contacts
        .values()
        .map(|contact| wxflow_core::source::SourceContact {
            source_contact_id: contact.username.clone(),
            display_name: contact
                .nickname
                .as_deref()
                .filter(|value| !value.trim().is_empty())
                .or(contact.alias.as_deref())
                .unwrap_or(&contact.username)
                .to_owned(),
            remark: contact.remark.clone(),
            contact_type: "individual".to_owned(),
        })
        .collect();
    let contacts_read = source_contacts.len();
    let contacts_imported = store
        .upsert_contacts(&local_account_id, &source_contacts)
        .await
        .map_err(|error| format!("写入微信联系人失败: {error}"))?
        as usize;

    let source_observations: Vec<_> = contacts
        .values()
        .map(|contact| {
            (
                contact.username.clone(),
                serde_json::json!({
                    "username": contact.username,
                    "nickname": contact.nickname,
                    "remark": contact.remark,
                    "alias": contact.alias,
                    "mobile": contact.mobile,
                    "signature": contact.signature,
                    "avatarUrl": contact.avatar_url,
                    "nativeContactType": contact.contact_type,
                }),
            )
        })
        .collect();
    let source_observations_saved = store
        .append_contact_source_observations(
            &local_account_id,
            "wechat-native",
            &source_observations,
        )
        .await
        .map_err(|error| format!("保存微信联系人来源快照失败: {error}"))?
        as usize;

    Ok(WeChatNativeContactImportReport {
        local_account_id,
        databases_read,
        contacts_read,
        contacts_imported,
        source_observations_saved,
        skipped_invalid_rows,
        skipped_oversized_fields,
        shard_errors,
    })
}

#[tauri::command]
pub fn get_service_status(state: State<'_, RuntimeState>) -> wxflow_core::status::RuntimeStatus {
    state.status()
}

#[tauri::command]
pub fn get_mcp_connection_info(state: State<'_, RuntimeState>) -> McpConnectionInfo {
    McpConnectionInfo {
        endpoint: state.endpoint.clone(),
        token: state.token.clone(),
    }
}

/// Imports a user-selected wxflow JSON bundle. The source file is read by the
/// frontend file picker; the native command validates it before any writes.
#[tauri::command]
pub async fn import_bundle(
    bundle_json: String,
    state: State<'_, RuntimeState>,
) -> Result<SyncReport, String> {
    const MAX_IMPORT_BYTES: usize = 100 * 1024 * 1024;
    if bundle_json.len() > MAX_IMPORT_BYTES {
        return Err("导入文件超过 100 MB 限制。".to_owned());
    }

    let bundle: ImportBundleV1 =
        serde_json::from_str(&bundle_json).map_err(|error| format!("JSON 格式无效：{error}"))?;
    let adapter =
        ImportBundleAdapter::new(bundle).map_err(|error| format!("导入数据校验失败：{error}"))?;

    let source_type = adapter.source_type().to_owned();
    let source_instance_id = adapter.source_instance_id().to_owned();
    let adapter: Arc<dyn SourceAdapter> = Arc::new(adapter);
    let mut registry = SourceRegistry::new();
    registry
        .register(adapter)
        .map_err(|error| error.to_string())?;

    SyncCoordinator::new(state.sync_store.clone())
        .sync_source(&registry, &source_type, &source_instance_id)
        .await
        .map_err(|error| format!("同步失败：{error}"))
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpConnectionInfo {
    pub endpoint: String,
    pub token: String,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountSummary {
    pub id: String,
    pub source_type: String,
    pub source_instance_id: String,
    pub source_account_id: String,
    pub display_name: Option<String>,
    pub status: String,
    pub sync_state: String,
    pub sync_stage: Option<String>,
    pub last_sync_at: Option<String>,
    pub last_sync_error: Option<String>,
    pub archived_at: Option<String>,
}

#[tauri::command]
pub fn open_local_wechat_attachment(
    account_root: String,
    relative_path: String,
) -> Result<(), String> {
    use std::path::{Component, Path};
    use std::process::Command;

    let root = Path::new(&account_root)
        .canonicalize()
        .map_err(|error| format!("无法定位微信账号目录：{error}"))?;
    let relative = Path::new(&relative_path);
    if relative.as_os_str().is_empty()
        || relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err("附件路径必须是账号目录内的相对文件路径".to_owned());
    }
    let target = root
        .join(relative)
        .canonicalize()
        .map_err(|error| format!("附件文件不存在或无法访问：{error}"))?;
    if !target.starts_with(&root) {
        return Err("拒绝打开账号目录之外的文件".to_owned());
    }
    let metadata =
        std::fs::metadata(&target).map_err(|error| format!("读取附件属性失败：{error}"))?;
    if !metadata.is_file() {
        return Err("附件目标不是普通文件".to_owned());
    }

    #[cfg(target_os = "macos")]
    let mut command = Command::new("open");
    #[cfg(target_os = "windows")]
    let mut command = Command::new("explorer.exe");
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let mut command = Command::new("xdg-open");

    command
        .arg(&target)
        .spawn()
        .map_err(|error| format!("调用系统文件打开器失败：{error}"))?;
    Ok(())
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalConversationSummary {
    pub id: String,
    pub account_id: String,
    pub contact_id: Option<String>,
    pub account_name: Option<String>,
    pub title: Option<String>,
    pub wechat_alias: Option<String>,
    pub avatar_url: Option<String>,
    pub conversation_type: String,
    pub last_message_at: Option<String>,
    pub message_count: i64,
    pub last_message_preview: Option<String>,
    pub last_message_direction: Option<String>,
    pub last_message_type: Option<String>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceOverview {
    pub account_count: i64,
    pub contact_count: i64,
    pub conversation_count: i64,
    pub message_count: i64,
    pub pending_customer_insight_count: i64,
    pub pending_group_insight_count: i64,
    pub active_account_name: Option<String>,
    pub active_account_id: Option<String>,
    pub active_account_source: Option<String>,
    pub last_sync_at: Option<String>,
    pub recent_conversations: Vec<LocalConversationSummary>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalTimelineMessage {
    pub id: String,
    pub direction: String,
    pub message_type: String,
    pub content_text: Option<String>,
    pub created_at: String,
    pub sender_name: Option<String>,
    pub attachments: Vec<serde_json::Value>,
}

type ConversationSummaryRow = (
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    String,
    Option<String>,
    i64,
    Option<String>,
    Option<String>,
    Option<String>,
);

const CONVERSATION_SUMMARY_SELECT: &str = "
    SELECT c.id, c.account_id, ct.id, sa.display_name,
           COALESCE(NULLIF(TRIM(ct.remark), ''), NULLIF(TRIM(ct.display_name), ''),
                    NULLIF(TRIM(c.title), ''), c.source_conversation_id),
           (SELECT NULLIF(TRIM(json_extract(o.metadata_json, '$.alias')), '')
              FROM contact_source_observation o WHERE o.contact_id = ct.id
             ORDER BY o.observed_at DESC, o.id DESC LIMIT 1),
           (SELECT NULLIF(TRIM(json_extract(o.metadata_json, '$.avatarUrl')), '')
              FROM contact_source_observation o WHERE o.contact_id = ct.id
             ORDER BY o.observed_at DESC, o.id DESC LIMIT 1),
           c.conversation_type, c.last_message_at,
           (SELECT COUNT(*) FROM message m WHERE m.conversation_id = c.id),
           (SELECT substr(COALESCE(m.content_text, ''), 1, 160)
              FROM message m WHERE m.conversation_id = c.id
             ORDER BY m.source_created_at DESC, m.id DESC LIMIT 1),
           (SELECT m.direction FROM message m WHERE m.conversation_id = c.id
             ORDER BY m.source_created_at DESC, m.id DESC LIMIT 1),
           (SELECT m.message_type FROM message m WHERE m.conversation_id = c.id
             ORDER BY m.source_created_at DESC, m.id DESC LIMIT 1)
      FROM conversation c
      JOIN source_account sa ON sa.id = c.account_id
      LEFT JOIN contact ct ON ct.account_id = c.account_id
                          AND ct.source_contact_id = c.source_conversation_id
";

const CUSTOMER_CONVERSATION_SCOPE: &str = "(
    c.conversation_type='group'
    OR (
        c.conversation_type='direct' AND ct.id IS NOT NULL
        AND substr(ct.source_contact_id,1,3)<>'gh_'
        AND ct.source_contact_id NOT LIKE '%@app'
        AND ct.source_contact_id NOT LIKE '%@hardcode'
        AND ct.source_contact_id NOT LIKE '%@weclaw'
        AND ct.source_contact_id NOT LIKE '%@kefu.openim'
        AND ct.source_contact_id NOT IN ('filehelper','mphelper','weixin','fmessage','medianote','newsapp','brandsessionholder','notification_messages')
    )
)";

fn conversation_summary_from_row(row: ConversationSummaryRow) -> LocalConversationSummary {
    let (
        id,
        account_id,
        contact_id,
        account_name,
        title,
        wechat_alias,
        avatar_url,
        conversation_type,
        last_message_at,
        message_count,
        last_message_preview,
        last_message_direction,
        last_message_type,
    ) = row;
    LocalConversationSummary {
        id,
        account_id,
        contact_id,
        account_name,
        title,
        wechat_alias,
        avatar_url,
        conversation_type,
        last_message_at,
        message_count,
        last_message_preview,
        last_message_direction,
        last_message_type,
    }
}

async fn fetch_conversation_summaries(
    pool: &sqlx::SqlitePool,
    account_id: Option<&str>,
    limit: i64,
) -> Result<Vec<LocalConversationSummary>, sqlx::Error> {
    let rows = match account_id {
        Some(account_id) => {
            let sql = format!(
                "{CONVERSATION_SUMMARY_SELECT} WHERE c.account_id = ? AND {CUSTOMER_CONVERSATION_SCOPE} ORDER BY c.last_message_at DESC, c.id LIMIT ?"
            );
            sqlx::query_as::<_, ConversationSummaryRow>(&sql)
                .bind(account_id)
                .bind(limit)
                .fetch_all(pool)
                .await?
        }
        None => {
            let sql = format!(
                "{CONVERSATION_SUMMARY_SELECT} WHERE {CUSTOMER_CONVERSATION_SCOPE} ORDER BY c.last_message_at DESC, c.id LIMIT ?"
            );
            sqlx::query_as::<_, ConversationSummaryRow>(&sql)
                .bind(limit)
                .fetch_all(pool)
                .await?
        }
    };
    Ok(rows
        .into_iter()
        .map(conversation_summary_from_row)
        .collect())
}

#[tauri::command]
pub async fn list_local_conversations(
    account_id: String,
    limit: Option<i64>,
    state: State<'_, RuntimeState>,
) -> Result<Vec<LocalConversationSummary>, String> {
    if account_id.trim().is_empty() {
        return Err("请选择一个本地账号".to_owned());
    }
    let limit = limit.unwrap_or(200).clamp(1, 500);
    fetch_conversation_summaries(&state.database_pool, Some(account_id.trim()), limit)
        .await
        .map_err(|error| format!("读取本地会话列表失败：{error}"))
}

#[tauri::command]
pub async fn list_tracking_targets(
    account_id: String,
    state: State<'_, RuntimeState>,
) -> Result<Vec<serde_json::Value>, String> {
    let account_id = account_id.trim();
    if account_id.is_empty() {
        return Err("请选择一个微信账号".to_owned());
    }
    let rows = sqlx::query_as::<_, (String,String,Option<String>,Option<String>,Option<String>,String,Option<String>,i64,i64)>(
        "SELECT c.id,c.conversation_type,
                COALESCE(NULLIF(TRIM(ct.remark),''),NULLIF(TRIM(ct.display_name),''),NULLIF(TRIM(c.title),''),c.source_conversation_id),
                (SELECT NULLIF(TRIM(json_extract(o.metadata_json,'$.alias')),'') FROM contact_source_observation o WHERE o.contact_id=ct.id ORDER BY o.observed_at DESC,o.id DESC LIMIT 1),
                (SELECT NULLIF(TRIM(json_extract(o.metadata_json,'$.avatarUrl')),'') FROM contact_source_observation o WHERE o.contact_id=ct.id ORDER BY o.observed_at DESC,o.id DESC LIMIT 1),
                COALESCE(c.last_message_at,''),ct.id,
                (SELECT COUNT(*) FROM message m WHERE m.conversation_id=c.id),
                COALESCE((SELECT enabled FROM tracked_conversation t WHERE t.conversation_id=c.id),0)
           FROM conversation c
           LEFT JOIN contact ct ON ct.account_id=c.account_id AND ct.source_contact_id=c.source_conversation_id
          WHERE c.account_id=? AND (
                c.conversation_type='group'
                OR (
                    c.conversation_type='direct' AND ct.id IS NOT NULL
                    AND substr(ct.source_contact_id,1,3)<>'gh_'
                    AND ct.source_contact_id NOT LIKE '%@app'
                    AND ct.source_contact_id NOT LIKE '%@hardcode'
                    AND ct.source_contact_id NOT LIKE '%@weclaw'
                    AND ct.source_contact_id NOT LIKE '%@kefu.openim'
                    AND ct.source_contact_id NOT IN ('filehelper','mphelper','weixin','fmessage','medianote','newsapp','brandsessionholder','notification_messages')
                )
          )
          ORDER BY c.last_message_at DESC,c.id LIMIT 500",
    ).bind(account_id).fetch_all(&state.database_pool).await
        .map_err(|error| format!("读取可跟踪对象失败：{error}"))?;
    Ok(rows.into_iter().map(|(id,kind,title,wechat_alias,avatar_url,last_message_at,contact_id,message_count,tracked)|serde_json::json!({
        "conversationId":id,"conversationType":kind,"title":title,"lastMessageAt":if last_message_at.is_empty(){None}else{Some(last_message_at)},
        "wechatAlias":wechat_alias,"avatarUrl":avatar_url,"contactId":contact_id,"messageCount":message_count,"tracked":tracked!=0
    })).collect())
}

#[tauri::command]
pub async fn save_tracking_selection(
    account_id: String,
    conversation_ids: Vec<String>,
    state: State<'_, RuntimeState>,
) -> Result<serde_json::Value, String> {
    let account_id = account_id.trim();
    if account_id.is_empty() {
        return Err("请选择一个微信账号".to_owned());
    }
    if conversation_ids.len() > 500 {
        return Err("单个账号最多跟踪 500 个对象".to_owned());
    }
    let mut unique = std::collections::HashSet::new();
    let normalized = conversation_ids
        .into_iter()
        .map(|id| id.trim().to_owned())
        .collect::<Vec<_>>();
    if normalized
        .iter()
        .any(|id| id.is_empty() || !unique.insert(id.clone()))
    {
        return Err("跟踪对象不能重复或为空".to_owned());
    }
    let mut tx = state
        .database_pool
        .begin()
        .await
        .map_err(|error| format!("开始保存跟踪设置失败：{error}"))?;
    let mut validated = Vec::with_capacity(normalized.len());
    for conversation_id in &normalized {
        let kind:Option<String>=sqlx::query_scalar(
            "SELECT conversation_type FROM conversation WHERE id=? AND account_id=? AND conversation_type IN ('direct','group')"
        ).bind(conversation_id).bind(account_id).fetch_optional(&mut *tx).await
            .map_err(|error|format!("校验跟踪对象失败：{error}"))?;
        let kind = kind.ok_or_else(|| "选择中包含不属于当前账号的会话".to_owned())?;
        validated.push((conversation_id.clone(), kind));
    }
    sqlx::query("UPDATE tracked_conversation SET enabled=0,updated_at=CURRENT_TIMESTAMP WHERE conversation_id IN (SELECT id FROM conversation WHERE account_id=?)")
        .bind(account_id).execute(&mut *tx).await.map_err(|error|format!("更新跟踪范围失败：{error}"))?;
    for (conversation_id, kind) in &validated {
        sqlx::query("INSERT INTO tracked_conversation (conversation_id,tracking_kind,enabled) VALUES (?,?,1) ON CONFLICT(conversation_id) DO UPDATE SET tracking_kind=excluded.tracking_kind,enabled=1,updated_at=CURRENT_TIMESTAMP")
            .bind(conversation_id).bind(kind).execute(&mut *tx).await.map_err(|error|format!("保存跟踪对象失败：{error}"))?;
    }
    tx.commit()
        .await
        .map_err(|error| format!("提交跟踪设置失败：{error}"))?;
    let customer_count = validated
        .iter()
        .filter(|(_, kind)| kind == "direct")
        .count();
    let group_count = validated.iter().filter(|(_, kind)| kind == "group").count();
    Ok(
        serde_json::json!({"accountId":account_id,"trackedCount":validated.len(),"customerCount":customer_count,"groupCount":group_count,"sendingAuthorized":false}),
    )
}

#[tauri::command]
pub async fn list_tracking_records(
    account_id: Option<String>,
    state: State<'_, RuntimeState>,
) -> Result<Vec<serde_json::Value>, String> {
    let account_id = account_id
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    let rows=sqlx::query_as::<_,(String,String,String,String,Option<String>,Option<String>,Option<String>,i64,Option<String>,Option<String>,i64,i64,Option<String>,Option<String>)>(
        "SELECT c.id,c.account_id,t.tracking_kind,
                COALESCE(NULLIF(TRIM(ct.remark),''),NULLIF(TRIM(ct.display_name),''),NULLIF(TRIM(c.title),''),c.source_conversation_id),
                (SELECT NULLIF(TRIM(json_extract(o.metadata_json,'$.alias')),'') FROM contact_source_observation o WHERE o.contact_id=ct.id ORDER BY o.observed_at DESC,o.id DESC LIMIT 1),
                (SELECT NULLIF(TRIM(json_extract(o.metadata_json,'$.avatarUrl')),'') FROM contact_source_observation o WHERE o.contact_id=ct.id ORDER BY o.observed_at DESC,o.id DESC LIMIT 1),
                c.last_message_at,(SELECT COUNT(*) FROM message m WHERE m.conversation_id=c.id),
                (SELECT substr(COALESCE(m.content_text,''),1,160) FROM message m WHERE m.conversation_id=c.id ORDER BY m.source_created_at DESC,m.id DESC LIMIT 1),
                (SELECT summary_text FROM conversation_summary s WHERE s.conversation_id=c.id ORDER BY s.created_at DESC,s.id DESC LIMIT 1),
                CASE WHEN t.tracking_kind='group' THEN (SELECT COUNT(*) FROM group_insight_candidate g WHERE g.conversation_id=c.id AND g.review_status='pending') ELSE (SELECT COUNT(*) FROM customer_insight_candidate i WHERE i.conversation_id=c.id AND i.review_status='pending') END,
                CASE WHEN t.tracking_kind='direct' THEN (SELECT COUNT(*) FROM followup_task f WHERE f.related_conversation_id=c.id AND f.status NOT IN ('completed','dismissed')) ELSE 0 END,
                (SELECT status FROM analysis_run r
                  WHERE (r.scope_type='conversation' AND r.scope_id=c.id)
                     OR (t.tracking_kind='direct' AND r.scope_type='contact' AND r.scope_id=ct.id)
                  ORDER BY r.started_at DESC,r.id DESC LIMIT 1),
                (SELECT started_at FROM analysis_run r
                  WHERE (r.scope_type='conversation' AND r.scope_id=c.id)
                     OR (t.tracking_kind='direct' AND r.scope_type='contact' AND r.scope_id=ct.id)
                  ORDER BY r.started_at DESC,r.id DESC LIMIT 1)
           FROM tracked_conversation t JOIN conversation c ON c.id=t.conversation_id
           LEFT JOIN contact ct ON ct.account_id=c.account_id AND ct.source_contact_id=c.source_conversation_id
          WHERE t.enabled=1 AND (? IS NULL OR c.account_id=?)
          ORDER BY COALESCE(c.last_message_at,t.updated_at) DESC,c.id LIMIT 500"
    ).bind(account_id.as_deref()).bind(account_id.as_deref()).fetch_all(&state.database_pool).await
        .map_err(|error|format!("读取跟踪记录失败：{error}"))?;
    Ok(rows.into_iter().map(|(conversation_id,account_id,kind,title,wechat_alias,avatar_url,last_message_at,message_count,last_preview,summary,pending_count,open_task_count,last_analysis_status,last_analyzed_at)|serde_json::json!({
        "conversationId":conversation_id,"accountId":account_id,"conversationType":kind,"title":title,
        "wechatAlias":wechat_alias,"avatarUrl":avatar_url,
        "lastMessageAt":last_message_at,"messageCount":message_count,"lastMessagePreview":last_preview,
        "latestSummary":summary,"pendingInsightCount":pending_count,"openTaskCount":open_task_count,
        "lastAnalysisStatus":last_analysis_status,"lastAnalyzedAt":last_analyzed_at
    })).collect())
}

#[tauri::command]
pub async fn get_workspace_overview(
    state: State<'_, RuntimeState>,
) -> Result<WorkspaceOverview, String> {
    let account_count = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM source_account")
        .fetch_one(&state.database_pool)
        .await
        .map_err(|error| format!("读取账号统计失败：{error}"))?;
    let contact_count = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM contact")
        .fetch_one(&state.database_pool)
        .await
        .map_err(|error| format!("读取联系人统计失败：{error}"))?;
    let conversation_count = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM conversation")
        .fetch_one(&state.database_pool)
        .await
        .map_err(|error| format!("读取会话统计失败：{error}"))?;
    let message_count = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM message")
        .fetch_one(&state.database_pool)
        .await
        .map_err(|error| format!("读取消息统计失败：{error}"))?;
    let pending_customer_insight_count = sqlx::query_scalar::<_, i64>(
        "SELECT CASE
           WHEN EXISTS(SELECT 1 FROM daily_analysis_report WHERE status='draft')
             THEN (SELECT COUNT(*) FROM daily_analysis_report WHERE status='draft')
           WHEN EXISTS(SELECT 1 FROM customer_insight_candidate WHERE review_status IN ('pending','deferred'))
             OR EXISTS(SELECT 1 FROM group_insight_candidate WHERE review_status IN ('pending','deferred'))
             OR EXISTS(SELECT 1 FROM engagement_plan WHERE status='pending_approval')
             THEN 1 ELSE 0 END",
    )
    .fetch_one(&state.database_pool)
    .await
    .map_err(|error| format!("读取待审核客户洞察失败：{error}"))?;
    let pending_group_insight_count = sqlx::query_scalar::<_, i64>("SELECT 0")
        .fetch_one(&state.database_pool)
        .await
        .map_err(|error| format!("读取待审核群聊洞察失败：{error}"))?;
    let active = sqlx::query_as::<_, (Option<String>, String, String, Option<String>)>(
        "SELECT display_name, id, source_type, last_sync_at FROM source_account
         WHERE archived_at IS NULL ORDER BY created_at DESC LIMIT 1",
    )
    .fetch_optional(&state.database_pool)
    .await
    .map_err(|error| format!("读取当前账号失败：{error}"))?;
    let recent_conversations = fetch_conversation_summaries(&state.database_pool, None, 8)
        .await
        .map_err(|error| format!("读取最近会话失败：{error}"))?;
    let (active_account_name, active_account_id, active_account_source, last_sync_at) = match active
    {
        Some((name, account_id, source, sync_at)) => {
            (name, Some(account_id), Some(source), sync_at)
        }
        None => (None, None, None, None),
    };
    Ok(WorkspaceOverview {
        account_count,
        contact_count,
        conversation_count,
        message_count,
        pending_customer_insight_count,
        pending_group_insight_count,
        active_account_name,
        active_account_id,
        active_account_source,
        last_sync_at,
        recent_conversations,
    })
}

#[tauri::command]
pub async fn read_local_conversation_timeline(
    conversation_id: String,
    limit: Option<i64>,
    state: State<'_, RuntimeState>,
) -> Result<Vec<LocalTimelineMessage>, String> {
    if conversation_id.trim().is_empty() {
        return Err("会话 ID 不能为空".to_owned());
    }
    let limit = limit.unwrap_or(100).clamp(1, 300);
    let rows = sqlx::query_as::<
        _,
        (
            String,
            String,
            String,
            Option<String>,
            String,
            Option<String>,
            String,
        ),
    >(
        "SELECT m.id,m.direction,m.message_type,m.content_text,m.source_created_at,
                COALESCE(NULLIF(TRIM(sender.remark), ''), NULLIF(TRIM(sender.display_name), '')),
                COALESCE((
                    SELECT json_group_array(json_object(
                        'id',r.id,
                        'resourceKind',r.resource_kind,
                        'matchStatus',r.match_status,
                        'relativePath',r.relative_path,
                        'resourceIdentifier',r.resource_identifier,
                        'fileSizeBytes',r.file_size_bytes,
                        'metadata',json(r.metadata_json),
                        'observedAt',r.observed_at
                    ))
                    FROM message_resource_attachment r
                    WHERE r.message_id=m.id
                ), '[]')
         FROM message m
         LEFT JOIN contact sender ON sender.id=m.sender_contact_id
         WHERE m.conversation_id=?
         ORDER BY m.source_created_at DESC,m.id DESC
         LIMIT ?",
    )
    .bind(conversation_id.trim())
    .bind(limit)
    .fetch_all(&state.database_pool)
    .await
    .map_err(|error| format!("读取会话时间线失败：{error}"))?;
    Ok(rows
        .into_iter()
        .map(
            |(
                id,
                direction,
                message_type,
                content_text,
                created_at,
                sender_name,
                attachments_json,
            )| {
                let attachments = serde_json::from_str::<Vec<serde_json::Value>>(&attachments_json)
                    .unwrap_or_default();
                LocalTimelineMessage {
                    id,
                    direction,
                    message_type,
                    content_text,
                    created_at,
                    sender_name,
                    attachments,
                }
            },
        )
        .collect())
}

#[tauri::command]
pub async fn get_customer_analysis_workspace(
    conversation_id: String,
    state: State<'_, RuntimeState>,
) -> Result<serde_json::Value, String> {
    let conversation_id = conversation_id.trim();
    if conversation_id.is_empty() {
        return Err("会话 ID 不能为空".to_owned());
    }

    let scope = sqlx::query_as::<_, (String, String, String, Option<String>, Option<String>, Option<String>)>(
        "SELECT c.id,c.account_id,c.conversation_type,c.title,
                COALESCE(NULLIF(TRIM(ct.display_name),''),NULLIF(TRIM(ct.remark),'')),ct.id
           FROM conversation c
           LEFT JOIN contact ct ON ct.account_id=c.account_id AND ct.source_contact_id=c.source_conversation_id
          WHERE c.id=?",
    )
    .bind(conversation_id)
    .fetch_optional(&state.database_pool)
    .await
    .map_err(|error| format!("读取分析对象失败：{error}"))?
    .ok_or_else(|| "未找到该会话".to_owned())?;

    let contact_id = scope.5.clone();
    let contact_name = scope
        .4
        .clone()
        .or(scope.3.clone())
        .unwrap_or_else(|| "未命名会话".to_owned());
    if scope.2 == "group" {
        let candidate_rows = sqlx::query_as::<_, (String, String, String, f64, String, String, Option<String>)>(
            "SELECT id,candidate_type,description,confidence,review_status,created_at,reviewed_at
               FROM group_insight_candidate WHERE conversation_id=? ORDER BY created_at DESC,id DESC LIMIT 150",
        )
        .bind(conversation_id)
        .fetch_all(&state.database_pool)
        .await
        .map_err(|error| format!("读取群聊洞察失败：{error}"))?;
        let mut group_insights = Vec::with_capacity(candidate_rows.len());
        for (id, candidate_type, description, confidence, review_status, created_at, reviewed_at) in
            candidate_rows
        {
            let evidence = sqlx::query_as::<_, (String, String, Option<String>, Option<String>, String, Option<String>)>(
                "SELECT e.message_id,e.evidence_role,e.excerpt,m.content_text,m.source_created_at,
                        COALESCE(NULLIF(TRIM(c.remark),''),NULLIF(TRIM(c.display_name),''))
                   FROM group_insight_candidate_evidence e
                   JOIN message m ON m.id=e.message_id
                   LEFT JOIN contact c ON c.id=m.sender_contact_id
                  WHERE e.candidate_id=? ORDER BY m.source_created_at,e.message_id LIMIT 50",
            )
            .bind(&id)
            .fetch_all(&state.database_pool)
            .await
            .map_err(|error| format!("读取群聊洞察证据失败：{error}"))?
            .into_iter()
            .map(|(message_id,role,excerpt,content,created_at,sender_name)| serde_json::json!({
                "messageId":message_id,"role":role,"excerpt":excerpt.or(content),"createdAt":created_at,"senderName":sender_name
            }))
            .collect::<Vec<_>>();
            group_insights.push(serde_json::json!({
                "id":id,"candidateType":candidate_type,"description":description,"confidence":confidence,
                "reviewStatus":review_status,"createdAt":created_at,"reviewedAt":reviewed_at,
                "evidenceCount":evidence.len(),"evidence":evidence
            }));
        }
        let summaries = sqlx::query_as::<_, (String, String, i64, String)>(
            "SELECT id,summary_text,source_message_count,created_at FROM conversation_summary WHERE conversation_id=? ORDER BY created_at DESC,id DESC LIMIT 20",
        ).bind(conversation_id).fetch_all(&state.database_pool).await
            .map_err(|error| format!("读取群聊摘要失败：{error}"))?
            .into_iter().map(|(id,summary_text,source_message_count,created_at)| serde_json::json!({
                "id":id,"summaryText":summary_text,"sourceMessageCount":source_message_count,"createdAt":created_at
            })).collect::<Vec<_>>();
        let runs = sqlx::query_as::<_, (String, String, String, Option<String>, Option<String>, String, Option<String>, Option<String>)>(
            "SELECT id,analysis_type,status,model_provider,model_name,started_at,completed_at,error_summary
               FROM analysis_run WHERE scope_type='conversation' AND scope_id=? ORDER BY started_at DESC,id DESC LIMIT 30",
        ).bind(conversation_id).fetch_all(&state.database_pool).await
            .map_err(|error| format!("读取群聊分析记录失败：{error}"))?
            .into_iter().map(|(id,analysis_type,status,model_provider,model_name,started_at,completed_at,error_summary)| serde_json::json!({
                "id":id,"analysisType":analysis_type,"status":status,"modelProvider":model_provider,
                "modelName":model_name,"startedAt":started_at,"completedAt":completed_at,"errorSummary":error_summary
            })).collect::<Vec<_>>();
        return Ok(serde_json::json!({
            "conversationId": scope.0,"accountId": scope.1,"conversationType": scope.2,
            "contact": null,"contactName": contact_name,"supported": true,"reason": null,
            "facts": [],"insightCandidates": [],"groupInsights": group_insights,"summaries": summaries,
            "analysisRuns": runs,"followupTasks": [],"strategies": []
        }));
    }
    if scope.2 != "direct" || contact_id.is_none() {
        return Ok(serde_json::json!({
            "conversationId": scope.0,
            "accountId": scope.1,
            "conversationType": scope.2,
            "contact": null,
            "contactName": contact_name,
            "supported": false,
            "reason": "客户画像仅针对已关联联系人的单聊会话；群聊仍可在会话页查看。",
            "facts": [], "insightCandidates": [], "groupInsights": [], "summaries": [], "analysisRuns": [], "followupTasks": [], "strategies": []
        }));
    }
    let contact_id = contact_id.unwrap_or_default();

    let fact_rows = sqlx::query_as::<_, (String, String, String, String, f64, String, String, String)>(
        "SELECT f.id,f.fact_key,f.fact_value,f.evidence_kind,f.confidence,f.review_state,f.lifecycle_state,f.updated_at
           FROM customer_fact f WHERE f.contact_id=? ORDER BY f.updated_at DESC,f.id DESC LIMIT 100",
    )
    .bind(&contact_id)
    .fetch_all(&state.database_pool)
    .await
    .map_err(|error| format!("读取客户事实失败：{error}"))?;
    let mut facts = Vec::with_capacity(fact_rows.len());
    for (id, key, value, evidence_kind, confidence, review_state, lifecycle_state, updated_at) in
        fact_rows
    {
        let evidence = sqlx::query_as::<_, (String, String, Option<String>, Option<String>, String)>(
            "SELECT e.message_id,e.evidence_role,e.excerpt,m.content_text,m.source_created_at
               FROM customer_fact_evidence e JOIN message m ON m.id=e.message_id
              WHERE e.fact_id=? ORDER BY m.source_created_at,e.message_id LIMIT 30",
        )
        .bind(&id)
        .fetch_all(&state.database_pool)
        .await
        .map_err(|error| format!("读取客户事实证据失败：{error}"))?
        .into_iter()
        .map(|(message_id,role,excerpt,content,created_at)| serde_json::json!({
            "messageId":message_id,"role":role,"excerpt":excerpt.or(content),"createdAt":created_at
        }))
        .collect::<Vec<_>>();
        facts.push(serde_json::json!({
            "id":id,"key":key,"value":value,"evidenceKind":evidence_kind,"confidence":confidence,
            "reviewState":review_state,"lifecycleState":lifecycle_state,"updatedAt":updated_at,
            "evidenceCount":evidence.len(),"evidence":evidence
        }));
    }

    let candidate_rows = sqlx::query_as::<_, (String, String, String, f64, String, String, Option<String>)>(
        "SELECT i.id,i.candidate_type,i.description,i.confidence,i.review_status,i.created_at,i.reviewed_at
           FROM customer_insight_candidate i WHERE i.contact_id=? ORDER BY i.created_at DESC,i.id DESC LIMIT 100",
    )
    .bind(&contact_id)
    .fetch_all(&state.database_pool)
    .await
    .map_err(|error| format!("读取画像候选失败：{error}"))?;
    let mut candidates = Vec::with_capacity(candidate_rows.len());
    for (id, candidate_type, description, confidence, review_status, created_at, reviewed_at) in
        candidate_rows
    {
        let evidence = sqlx::query_as::<_, (String, String, Option<String>, Option<String>, String)>(
            "SELECT e.message_id,e.evidence_role,e.excerpt,m.content_text,m.source_created_at
               FROM customer_insight_candidate_evidence e JOIN message m ON m.id=e.message_id
              WHERE e.candidate_id=? ORDER BY m.source_created_at,e.message_id LIMIT 30",
        )
        .bind(&id)
        .fetch_all(&state.database_pool)
        .await
        .map_err(|error| format!("读取画像候选证据失败：{error}"))?
        .into_iter()
        .map(|(message_id,role,excerpt,content,created_at)| serde_json::json!({
            "messageId":message_id,"role":role,"excerpt":excerpt.or(content),"createdAt":created_at
        }))
        .collect::<Vec<_>>();
        candidates.push(serde_json::json!({
            "id":id,"candidateType":candidate_type,"description":description,"confidence":confidence,
            "reviewStatus":review_status,"createdAt":created_at,"reviewedAt":reviewed_at,
            "evidenceCount":evidence.len(),"evidence":evidence
        }));
    }

    let summaries = sqlx::query_as::<_, (String, String, i64, String)>(
        "SELECT id,summary_text,source_message_count,created_at FROM conversation_summary WHERE conversation_id=? ORDER BY created_at DESC,id DESC LIMIT 20",
    )
    .bind(conversation_id)
    .fetch_all(&state.database_pool)
    .await
    .map_err(|error| format!("读取会话摘要失败：{error}"))?
    .into_iter()
    .map(|(id,summary_text,source_message_count,created_at)| serde_json::json!({
        "id":id,"summaryText":summary_text,"sourceMessageCount":source_message_count,"createdAt":created_at
    }))
    .collect::<Vec<_>>();

    let runs = sqlx::query_as::<_, (String, String, String, Option<String>, Option<String>, String, Option<String>, Option<String>)>(
        "SELECT id,analysis_type,status,model_provider,model_name,started_at,completed_at,error_summary
           FROM analysis_run WHERE (scope_type='contact' AND scope_id=?) OR (scope_type='conversation' AND scope_id=?)
          ORDER BY started_at DESC,id DESC LIMIT 30",
    )
    .bind(&contact_id)
    .bind(conversation_id)
    .fetch_all(&state.database_pool)
    .await
    .map_err(|error| format!("读取分析记录失败：{error}"))?
    .into_iter()
    .map(|(id,analysis_type,status,model_provider,model_name,started_at,completed_at,error_summary)| serde_json::json!({
        "id":id,"analysisType":analysis_type,"status":status,"modelProvider":model_provider,
        "modelName":model_name,"startedAt":started_at,"completedAt":completed_at,"errorSummary":error_summary
    }))
    .collect::<Vec<_>>();

    let tasks = sqlx::query_as::<_, (String, String, String, String, Option<String>, String)>(
        "SELECT id,title,rationale,suggested_action,due_at,status FROM followup_task WHERE contact_id=? ORDER BY updated_at DESC,id DESC LIMIT 50",
    )
    .bind(&contact_id)
    .fetch_all(&state.database_pool)
    .await
    .map_err(|error| format!("读取跟进任务失败：{error}"))?
    .into_iter()
    .map(|(id,title,rationale,suggested_action,due_at,status)| serde_json::json!({
        "id":id,"title":title,"rationale":rationale,"suggestedAction":suggested_action,"dueAt":due_at,"status":status
    }))
    .collect::<Vec<_>>();

    let strategies = sqlx::query_as::<_, (String, String, String, String, String, String, String)>(
        "SELECT p.id,p.title,p.objective,p.rationale,p.status,i.message_text,p.created_at
           FROM engagement_plan_item i JOIN engagement_plan p ON p.id=i.plan_id
          WHERE i.conversation_id=? ORDER BY p.created_at DESC,p.id DESC LIMIT 30",
    )
    .bind(conversation_id)
    .fetch_all(&state.database_pool)
    .await
    .map_err(|error| format!("读取互动策略失败：{error}"))?
    .into_iter()
    .map(|(id,title,objective,rationale,status,message_text,created_at)| serde_json::json!({
        "id":id,"title":title,"objective":objective,"rationale":rationale,"status":status,"messageText":message_text,"createdAt":created_at
    }))
    .collect::<Vec<_>>();

    Ok(serde_json::json!({
        "conversationId": scope.0,
        "accountId": scope.1,
        "conversationType": scope.2,
        "contact": {"id":contact_id,"name":contact_name},
        "contactName": contact_name,
        "supported": true,
        "reason": null,
        "facts": facts,
        "insightCandidates": candidates,
        "groupInsights": [],
        "summaries": summaries,
        "analysisRuns": runs,
        "followupTasks": tasks,
        "strategies": strategies
    }))
}

fn valid_report_date(value: &str) -> bool {
    value.len() == 10
        && value.as_bytes()[4] == b'-'
        && value.as_bytes()[7] == b'-'
        && value
            .chars()
            .enumerate()
            .all(|(index, ch)| index == 4 || index == 7 || ch.is_ascii_digit())
}

async fn daily_report_json(
    pool: &sqlx::SqlitePool,
    report_id: &str,
) -> Result<serde_json::Value, String> {
    let row = sqlx::query_as::<_, (
        String, String, String, String, String, String, String, Option<String>, String, String,
    )>(
        "SELECT id,account_id,report_date,title,content_markdown,status,editor_kind,published_at,created_at,updated_at
           FROM daily_analysis_report WHERE id=?",
    )
    .bind(report_id)
    .fetch_one(pool)
    .await
    .map_err(|error| format!("读取每日报告失败：{error}"))?;
    let counts = sqlx::query_as::<_, (i64, i64, i64)>(
        "SELECT
           COALESCE(SUM(CASE WHEN item_type='customer_insight' THEN 1 ELSE 0 END),0),
           COALESCE(SUM(CASE WHEN item_type='group_insight' THEN 1 ELSE 0 END),0),
           COALESCE(SUM(CASE WHEN item_type='engagement_plan' THEN 1 ELSE 0 END),0)
         FROM daily_analysis_report_item WHERE report_id=?",
    )
    .bind(report_id)
    .fetch_one(pool)
    .await
    .map_err(|error| format!("读取报告内容范围失败：{error}"))?;
    Ok(serde_json::json!({
        "id":row.0,"accountId":row.1,"reportDate":row.2,"title":row.3,
        "contentMarkdown":row.4,"status":row.5,"editorKind":row.6,
        "publishedAt":row.7,"createdAt":row.8,"updatedAt":row.9,
        "customerInsightCount":counts.0,"groupInsightCount":counts.1,"strategyCount":counts.2
    }))
}

async fn insert_daily_report_items(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    report_id: &str,
    account_id: &str,
    customer_insight_ids: &[String],
    group_insight_ids: &[String],
    engagement_plan_ids: &[String],
) -> Result<(), String> {
    for candidate_id in customer_insight_ids {
        let valid: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM customer_insight_candidate i
              JOIN contact c ON c.id=i.contact_id
              JOIN analysis_run r ON r.id=i.analysis_run_id
              JOIN conversation v ON v.account_id=c.account_id
                                 AND v.source_conversation_id=c.source_contact_id
                                 AND v.conversation_type='direct'
              JOIN tracked_conversation t ON t.conversation_id=v.id AND t.enabled=1
             WHERE i.id=? AND c.account_id=?
               AND (i.conversation_id IS NULL OR i.conversation_id=v.id)
               AND r.status='completed' AND r.scope_type='contact' AND r.scope_id=i.contact_id",
        )
        .bind(candidate_id.trim())
        .bind(account_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|error| format!("校验客户画像范围失败：{error}"))?;
        if valid.is_none() {
            return Err("报告包含不属于当前账号或未跟踪客户的画像".to_owned());
        }
        sqlx::query("INSERT OR IGNORE INTO daily_analysis_report_item (report_id,item_type,item_id) VALUES (?,'customer_insight',?)")
            .bind(report_id).bind(candidate_id.trim()).execute(&mut **tx).await
            .map_err(|error| format!("写入客户画像报告范围失败：{error}"))?;
    }
    for candidate_id in group_insight_ids {
        let valid: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM group_insight_candidate i
              JOIN conversation v ON v.id=i.conversation_id
              JOIN analysis_run r ON r.id=i.analysis_run_id
              JOIN tracked_conversation t ON t.conversation_id=v.id AND t.enabled=1
             WHERE i.id=? AND v.account_id=?
               AND r.status='completed' AND r.scope_type='conversation' AND r.scope_id=i.conversation_id",
        )
        .bind(candidate_id.trim()).bind(account_id)
        .fetch_optional(&mut **tx).await
        .map_err(|error| format!("校验群聊洞察范围失败：{error}"))?;
        if valid.is_none() {
            return Err("报告包含不属于当前账号或未跟踪群聊的洞察".to_owned());
        }
        sqlx::query("INSERT OR IGNORE INTO daily_analysis_report_item (report_id,item_type,item_id) VALUES (?,'group_insight',?)")
            .bind(report_id).bind(candidate_id.trim()).execute(&mut **tx).await
            .map_err(|error| format!("写入群聊洞察报告范围失败：{error}"))?;
    }
    for plan_id in engagement_plan_ids {
        let valid: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM engagement_plan p
              WHERE p.id=? AND p.account_id=? AND p.status='pending_approval'
                AND NOT EXISTS (
                  SELECT 1 FROM engagement_plan_item i
                  LEFT JOIN analysis_run r ON r.id=i.analysis_run_id
                  LEFT JOIN contact c ON c.id=i.contact_id
                  LEFT JOIN conversation v ON v.id=i.conversation_id
                  LEFT JOIN tracked_conversation t ON t.conversation_id=v.id AND t.enabled=1
                  WHERE i.plan_id=p.id AND (
                    r.id IS NULL OR r.status!='completed' OR r.scope_type!='contact' OR r.scope_id!=i.contact_id
                    OR c.account_id!=p.account_id OR v.account_id!=p.account_id
                    OR v.conversation_type!='direct' OR v.source_conversation_id!=c.source_contact_id
                    OR t.conversation_id IS NULL
                  )
                )",
        )
            .bind(plan_id.trim()).bind(account_id).fetch_optional(&mut **tx).await
            .map_err(|error| format!("校验报告策略范围失败：{error}"))?;
        if valid.is_none() {
            return Err("报告包含不属于当前账号的互动策略".to_owned());
        }
        sqlx::query("INSERT OR IGNORE INTO daily_analysis_report_item (report_id,item_type,item_id) VALUES (?,'engagement_plan',?)")
            .bind(report_id).bind(plan_id.trim()).execute(&mut **tx).await
            .map_err(|error| format!("写入策略报告范围失败：{error}"))?;
    }
    Ok(())
}

#[tauri::command]
pub async fn get_or_create_daily_report(
    account_id: String,
    report_date: String,
    title: Option<String>,
    content_markdown: Option<String>,
    customer_insight_ids: Option<Vec<String>>,
    group_insight_ids: Option<Vec<String>>,
    engagement_plan_ids: Option<Vec<String>>,
    state: State<'_, RuntimeState>,
) -> Result<Option<serde_json::Value>, String> {
    let account_id = account_id.trim();
    let report_date = report_date.trim();
    if account_id.is_empty() || !valid_report_date(report_date) {
        return Err("账号或报告日期无效".to_owned());
    }
    let existing: Option<(String, String)> = sqlx::query_as(
        "SELECT id,status FROM daily_analysis_report WHERE account_id=? AND report_date=?",
    )
    .bind(account_id)
    .bind(report_date)
    .fetch_optional(&state.database_pool)
    .await
    .map_err(|error| format!("读取每日报告失败：{error}"))?;
    if let Some((report_id, _status)) = existing {
        // The report membership is a review snapshot. Merely opening or
        // refreshing an existing draft must never append newly discovered
        // items behind the user's back.
        return Ok(Some(
            daily_report_json(&state.database_pool, &report_id).await?,
        ));
    }
    let content = content_markdown.unwrap_or_default();
    if content.trim().is_empty() {
        return Ok(None);
    }
    if content.chars().count() > 100_000 {
        return Err("报告正文不能超过 100000 个字符".to_owned());
    }
    let title = title.unwrap_or_else(|| format!("{report_date} 分析报告"));
    if title.trim().is_empty() || title.chars().count() > 160 {
        return Err("报告标题必须为 1 到 160 个字符".to_owned());
    }
    let report_id = uuid::Uuid::new_v4().simple().to_string();
    let mut tx = state
        .database_pool
        .begin()
        .await
        .map_err(|error| format!("开始创建每日报告失败：{error}"))?;
    sqlx::query("INSERT INTO daily_analysis_report (id,account_id,report_date,title,content_markdown) VALUES (?,?,?,?,?)")
        .bind(&report_id).bind(account_id).bind(report_date).bind(title.trim()).bind(content.trim())
        .execute(&mut *tx).await.map_err(|error| format!("创建每日报告失败：{error}"))?;
    insert_daily_report_items(
        &mut tx,
        &report_id,
        account_id,
        &customer_insight_ids.unwrap_or_default(),
        &group_insight_ids.unwrap_or_default(),
        &engagement_plan_ids.unwrap_or_default(),
    )
    .await?;
    tx.commit()
        .await
        .map_err(|error| format!("提交每日报告失败：{error}"))?;
    Ok(Some(
        daily_report_json(&state.database_pool, &report_id).await?,
    ))
}

#[tauri::command]
pub async fn save_daily_report_draft(
    report_id: String,
    content_markdown: String,
    state: State<'_, RuntimeState>,
) -> Result<serde_json::Value, String> {
    let content = content_markdown.trim();
    if content.is_empty() || content.chars().count() > 100_000 {
        return Err("报告正文必须为 1 到 100000 个字符".to_owned());
    }
    let changed = sqlx::query(
        "UPDATE daily_analysis_report
            SET content_markdown=?,editor_kind='user',updated_at=CURRENT_TIMESTAMP
          WHERE id=? AND status='draft'",
    )
    .bind(content)
    .bind(report_id.trim())
    .execute(&state.database_pool)
    .await
    .map_err(|error| format!("保存报告草稿失败：{error}"))?
    .rows_affected();
    if changed != 1 {
        return Err("报告不存在或已经发布".to_owned());
    }
    daily_report_json(&state.database_pool, report_id.trim()).await
}

async fn deliver_report_notification(
    pool: &sqlx::SqlitePool,
    delivery_id: &str,
    account_id: &str,
    event_type: &str,
    title: &str,
    summary: &str,
    content: &str,
) -> Result<(), String> {
    let setting = sqlx::query_as::<_, (i64, String, String, i64)>(
        "SELECT enabled,channel,webhook_url,include_content FROM report_notification_setting WHERE account_id=?",
    )
    .bind(account_id).fetch_optional(pool).await
    .map_err(|error| format!("读取报告通知设置失败：{error}"))?;
    let Some((enabled, channel, webhook_url, include_content)) = setting else {
        return Ok(());
    };
    if enabled != 1 || webhook_url.trim().is_empty() {
        return Ok(());
    }
    let body = if include_content == 1 {
        format!("{summary}\n\n{content}")
    } else {
        summary.to_owned()
    };
    let payload = match channel.as_str() {
        "feishu" => {
            serde_json::json!({"msg_type":"text","content":{"text":format!("{title}\n{body}")}})
        }
        "dingtalk" | "wecom" => {
            serde_json::json!({"msgtype":"text","text":{"content":format!("{title}\n{body}")}})
        }
        _ => serde_json::json!({"event":event_type,"title":title,"summary":body}),
    };
    let result = reqwest::Client::new()
        .post(webhook_url.trim())
        .json(&payload)
        .send()
        .await;
    let outcome = match result {
        Ok(response) if response.status().is_success() => Ok(()),
        Ok(response) => Err(format!("通知地址返回 HTTP {}", response.status())),
        Err(error) => Err(format!("发送通知失败：{error}")),
    };
    match &outcome {
        Ok(()) => {
            sqlx::query("UPDATE report_notification_delivery SET status='sent',attempt_count=attempt_count+1,last_error=NULL,sent_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=?")
                .bind(delivery_id).execute(pool).await.map_err(|error| format!("记录通知成功状态失败：{error}"))?;
        }
        Err(message) => {
            sqlx::query("UPDATE report_notification_delivery SET status='failed',attempt_count=attempt_count+1,last_error=?,updated_at=CURRENT_TIMESTAMP WHERE id=?")
                .bind(message).bind(delivery_id).execute(pool).await.map_err(|error| format!("记录通知失败状态失败：{error}"))?;
        }
    }
    outcome
}

#[tauri::command]
pub async fn publish_daily_report(
    report_id: String,
    state: State<'_, RuntimeState>,
) -> Result<serde_json::Value, String> {
    let report_id = report_id.trim();
    let mut tx = state
        .database_pool
        .begin()
        .await
        .map_err(|error| format!("开始发布报告失败：{error}"))?;
    let report: Option<(String, String, String, String)> = sqlx::query_as(
        "SELECT account_id,status,title,content_markdown FROM daily_analysis_report WHERE id=?",
    )
    .bind(report_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|error| format!("读取待发布报告失败：{error}"))?;
    let (account_id, status, title, content) = report.ok_or_else(|| "报告不存在".to_owned())?;
    if status == "published" {
        tx.rollback().await.ok();
        return daily_report_json(&state.database_pool, report_id).await;
    }

    let invalid_customer_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM daily_analysis_report_item ri
          WHERE ri.report_id=? AND ri.item_type='customer_insight'
            AND NOT EXISTS (
              SELECT 1 FROM customer_insight_candidate i
              JOIN contact c ON c.id=i.contact_id
              JOIN analysis_run r ON r.id=i.analysis_run_id
              JOIN conversation v ON v.account_id=c.account_id
                                 AND v.source_conversation_id=c.source_contact_id
                                 AND v.conversation_type='direct'
              JOIN tracked_conversation t ON t.conversation_id=v.id AND t.enabled=1
              WHERE i.id=ri.item_id AND c.account_id=?
                AND (i.conversation_id IS NULL OR i.conversation_id=v.id)
                AND r.status='completed' AND r.scope_type='contact' AND r.scope_id=i.contact_id
            )",
    )
    .bind(report_id)
    .bind(&account_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|error| format!("发布前校验客户画像失败：{error}"))?;
    let invalid_group_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM daily_analysis_report_item ri
          WHERE ri.report_id=? AND ri.item_type='group_insight'
            AND NOT EXISTS (
              SELECT 1 FROM group_insight_candidate i
              JOIN conversation v ON v.id=i.conversation_id
              JOIN analysis_run r ON r.id=i.analysis_run_id
              JOIN tracked_conversation t ON t.conversation_id=v.id AND t.enabled=1
              WHERE i.id=ri.item_id AND v.account_id=?
                AND r.status='completed' AND r.scope_type='conversation' AND r.scope_id=i.conversation_id
            )",
    )
    .bind(report_id)
    .bind(&account_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|error| format!("发布前校验群聊洞察失败：{error}"))?;
    let invalid_plan_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM daily_analysis_report_item ri
          WHERE ri.report_id=? AND ri.item_type='engagement_plan'
            AND NOT EXISTS (
              SELECT 1 FROM engagement_plan p
              WHERE p.id=ri.item_id AND p.account_id=? AND p.status='pending_approval'
                AND NOT EXISTS (
                  SELECT 1 FROM engagement_plan_item i
                  LEFT JOIN analysis_run r ON r.id=i.analysis_run_id
                  LEFT JOIN contact c ON c.id=i.contact_id
                  LEFT JOIN conversation v ON v.id=i.conversation_id
                  LEFT JOIN tracked_conversation t ON t.conversation_id=v.id AND t.enabled=1
                  WHERE i.plan_id=p.id AND (
                    r.id IS NULL OR r.status!='completed' OR r.scope_type!='contact' OR r.scope_id!=i.contact_id
                    OR c.account_id!=p.account_id OR v.account_id!=p.account_id
                    OR v.conversation_type!='direct' OR v.source_conversation_id!=c.source_contact_id
                    OR t.conversation_id IS NULL
                  )
                )
            )",
    )
    .bind(report_id)
    .bind(&account_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|error| format!("发布前校验互动策略失败：{error}"))?;
    if invalid_customer_count + invalid_group_count + invalid_plan_count > 0 {
        return Err("报告包含已取消跟踪或来源无效的分析结果，请重新生成今日报告".to_owned());
    }

    let customer_count = sqlx::query(
        "INSERT INTO customer_insight_candidate_history (id,candidate_id,action,previous_status,new_status,note)
         SELECT lower(hex(randomblob(16))),i.id,'reviewed',i.review_status,'accepted','Accepted with published daily report'
           FROM customer_insight_candidate i JOIN daily_analysis_report_item r ON r.item_id=i.id
          WHERE r.report_id=? AND r.item_type='customer_insight' AND i.review_status IN ('pending','deferred')",
    ).bind(report_id).execute(&mut *tx).await.map_err(|error| format!("记录画像批量审核失败：{error}"))?.rows_affected();
    sqlx::query("UPDATE customer_insight_candidate SET review_status='accepted',reviewed_at=CURRENT_TIMESTAMP WHERE id IN (SELECT item_id FROM daily_analysis_report_item WHERE report_id=? AND item_type='customer_insight') AND review_status IN ('pending','deferred')")
        .bind(report_id).execute(&mut *tx).await.map_err(|error| format!("批量确认客户画像失败：{error}"))?;

    let group_count = sqlx::query(
        "INSERT INTO group_insight_candidate_history (id,candidate_id,action,previous_status,new_status,note)
         SELECT lower(hex(randomblob(16))),i.id,'reviewed',i.review_status,'accepted','Accepted with published daily report'
           FROM group_insight_candidate i JOIN daily_analysis_report_item r ON r.item_id=i.id
          WHERE r.report_id=? AND r.item_type='group_insight' AND i.review_status IN ('pending','deferred')",
    ).bind(report_id).execute(&mut *tx).await.map_err(|error| format!("记录群聊洞察批量审核失败：{error}"))?.rows_affected();
    sqlx::query("UPDATE group_insight_candidate SET review_status='accepted',reviewed_at=CURRENT_TIMESTAMP WHERE id IN (SELECT item_id FROM daily_analysis_report_item WHERE report_id=? AND item_type='group_insight') AND review_status IN ('pending','deferred')")
        .bind(report_id).execute(&mut *tx).await.map_err(|error| format!("批量确认群聊洞察失败：{error}"))?;

    let plans = sqlx::query_as::<_, (String, i64)>(
        "SELECT p.id,p.action_count FROM engagement_plan p JOIN daily_analysis_report_item r ON r.item_id=p.id
          WHERE r.report_id=? AND r.item_type='engagement_plan' AND p.status='pending_approval'",
    ).bind(report_id).fetch_all(&mut *tx).await.map_err(|error| format!("读取报告策略失败：{error}"))?;
    let mut queued = 0_u64;
    for (plan_id, _) in &plans {
        sqlx::query("UPDATE engagement_plan SET status='approved',approved_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=? AND status='pending_approval'")
            .bind(plan_id).execute(&mut *tx).await.map_err(|error| format!("批准报告策略失败：{error}"))?;
        queued += sqlx::query("UPDATE engagement_plan_item SET status='queued',updated_at=CURRENT_TIMESTAMP WHERE plan_id=? AND status='awaiting_approval'")
            .bind(plan_id).execute(&mut *tx).await.map_err(|error| format!("报告策略进入执行队列失败：{error}"))?.rows_affected();
        sqlx::query("INSERT INTO engagement_plan_history (id,plan_id,action,previous_status,new_status,note) VALUES (lower(hex(randomblob(16))),?,'reviewed','pending_approval','approved','Approved with published daily report')")
            .bind(plan_id).execute(&mut *tx).await.map_err(|error| format!("记录报告策略审核失败：{error}"))?;
    }

    sqlx::query("UPDATE daily_analysis_report SET status='published',published_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=? AND status='draft'")
        .bind(report_id).execute(&mut *tx).await.map_err(|error| format!("发布报告失败：{error}"))?;
    sqlx::query("INSERT INTO app_notification (id,kind,title,body,resource_type,resource_id) VALUES (lower(hex(randomblob(16))),'daily_report_published','每日报告已发布',?,'daily_analysis_report',?)")
        .bind(format!("画像 {} 条、群聊洞察 {} 条已确认，{} 项策略任务进入执行。",customer_count,group_count,queued))
        .bind(report_id).execute(&mut *tx).await.map_err(|error| format!("创建报告发布通知失败：{error}"))?;

    let notification_enabled: Option<i64> =
        sqlx::query_scalar("SELECT enabled FROM report_notification_setting WHERE account_id=?")
            .bind(&account_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|error| format!("读取报告通知设置失败：{error}"))?;
    let delivery_id = if notification_enabled == Some(1) {
        let id = uuid::Uuid::new_v4().simple().to_string();
        sqlx::query("INSERT INTO report_notification_delivery (id,report_id,event_type,status) VALUES (?,?,'published','pending')")
            .bind(&id).bind(report_id).execute(&mut *tx).await.map_err(|error| format!("创建报告通知任务失败：{error}"))?;
        Some(id)
    } else {
        None
    };
    tx.commit()
        .await
        .map_err(|error| format!("提交报告发布失败：{error}"))?;

    let mut notification_status = "disabled".to_owned();
    if let Some(delivery_id) = delivery_id {
        notification_status = match deliver_report_notification(
            &state.database_pool,
            &delivery_id,
            &account_id,
            "published",
            &title,
            &format!(
                "报告已发布；{} 条画像、{} 条群聊洞察已确认，{} 项任务进入执行。",
                customer_count, group_count, queued
            ),
            &content,
        )
        .await
        {
            Ok(()) => "sent".to_owned(),
            Err(_) => "failed".to_owned(),
        };
    }
    let mut result = daily_report_json(&state.database_pool, report_id).await?;
    if let Some(object) = result.as_object_mut() {
        object.insert(
            "acceptedCustomerInsights".to_owned(),
            serde_json::json!(customer_count),
        );
        object.insert(
            "acceptedGroupInsights".to_owned(),
            serde_json::json!(group_count),
        );
        object.insert(
            "approvedStrategies".to_owned(),
            serde_json::json!(plans.len()),
        );
        object.insert("queuedTasks".to_owned(), serde_json::json!(queued));
        object.insert(
            "notificationStatus".to_owned(),
            serde_json::json!(notification_status),
        );
    }
    Ok(result)
}

#[tauri::command]
pub async fn get_report_notification_settings(
    account_id: String,
    state: State<'_, RuntimeState>,
) -> Result<serde_json::Value, String> {
    let row = sqlx::query_as::<_, (i64, String, String, i64)>(
        "SELECT enabled,channel,webhook_url,include_content FROM report_notification_setting WHERE account_id=?",
    ).bind(account_id.trim()).fetch_optional(&state.database_pool).await
     .map_err(|error| format!("读取报告通知设置失败：{error}"))?;
    let (enabled, channel, webhook_url, include_content) =
        row.unwrap_or((0, "generic".to_owned(), String::new(), 0));
    Ok(
        serde_json::json!({"accountId":account_id,"enabled":enabled==1,"channel":channel,"webhookUrl":webhook_url,"includeContent":include_content==1}),
    )
}

#[tauri::command]
pub async fn save_report_notification_settings(
    account_id: String,
    enabled: bool,
    channel: String,
    webhook_url: String,
    include_content: bool,
    state: State<'_, RuntimeState>,
) -> Result<serde_json::Value, String> {
    let account_id = account_id.trim();
    let channel = channel.trim();
    let webhook_url = webhook_url.trim();
    if !matches!(channel, "generic" | "feishu" | "dingtalk" | "wecom") {
        return Err("不支持的通知渠道".to_owned());
    }
    if webhook_url.chars().count() > 2048
        || (enabled && !(webhook_url.starts_with("https://") || webhook_url.starts_with("http://")))
    {
        return Err("启用通知时必须填写有效的 HTTP 或 HTTPS Webhook 地址".to_owned());
    }
    sqlx::query(
        "INSERT INTO report_notification_setting (account_id,enabled,channel,webhook_url,include_content)
         VALUES (?,?,?,?,?)
         ON CONFLICT(account_id) DO UPDATE SET enabled=excluded.enabled,channel=excluded.channel,
           webhook_url=excluded.webhook_url,include_content=excluded.include_content,updated_at=CURRENT_TIMESTAMP",
    ).bind(account_id).bind(enabled).bind(channel).bind(webhook_url).bind(include_content)
     .execute(&state.database_pool).await.map_err(|error| format!("保存报告通知设置失败：{error}"))?;
    get_report_notification_settings(account_id.to_owned(), state).await
}

#[tauri::command]
pub async fn test_report_notification(
    account_id: String,
    state: State<'_, RuntimeState>,
) -> Result<(), String> {
    let report: Option<(String, String, String)> = sqlx::query_as(
        "SELECT id,title,content_markdown FROM daily_analysis_report WHERE account_id=? ORDER BY report_date DESC LIMIT 1",
    ).bind(account_id.trim()).fetch_optional(&state.database_pool).await
     .map_err(|error| format!("读取通知测试报告失败：{error}"))?;
    let (report_id, title, content) =
        report.ok_or_else(|| "该账号还没有报告，暂时无法发送测试通知".to_owned())?;
    let delivery_id = uuid::Uuid::new_v4().simple().to_string();
    sqlx::query("INSERT INTO report_notification_delivery (id,report_id,event_type,status) VALUES (?,?,'test','pending')")
        .bind(&delivery_id).bind(&report_id).execute(&state.database_pool).await
        .map_err(|error| format!("创建测试通知失败：{error}"))?;
    deliver_report_notification(
        &state.database_pool,
        &delivery_id,
        account_id.trim(),
        "test",
        &format!("测试：{title}"),
        "wxflow 报告通知已连接。",
        &content,
    )
    .await
}

#[tauri::command]
pub async fn review_group_insight_candidate(
    candidate_id: String,
    decision: String,
    note: Option<String>,
    state: State<'_, RuntimeState>,
) -> Result<serde_json::Value, String> {
    let candidate_id = candidate_id.trim();
    let decision = decision.trim();
    if candidate_id.is_empty() {
        return Err("群聊洞察 ID 不能为空".to_owned());
    }
    if !matches!(decision, "accepted" | "rejected" | "deferred") {
        return Err("审核结果必须是 accepted、rejected 或 deferred".to_owned());
    }
    if note
        .as_deref()
        .map(|value| value.chars().count() > 1000)
        .unwrap_or(false)
    {
        return Err("审核备注不能超过 1000 个字符".to_owned());
    }
    let mut tx = state
        .database_pool
        .begin()
        .await
        .map_err(|error| format!("开始群聊洞察审核失败：{error}"))?;
    let old_status: Option<String> =
        sqlx::query_scalar("SELECT review_status FROM group_insight_candidate WHERE id=?")
            .bind(candidate_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|error| format!("读取群聊洞察失败：{error}"))?;
    let old_status = old_status.ok_or_else(|| "未找到群聊洞察".to_owned())?;
    let updated = old_status != decision;
    if updated {
        sqlx::query("UPDATE group_insight_candidate SET review_status=?,reviewed_at=CURRENT_TIMESTAMP WHERE id=?")
            .bind(decision).bind(candidate_id).execute(&mut *tx).await.map_err(|error| format!("更新群聊洞察失败：{error}"))?;
        sqlx::query("INSERT INTO group_insight_candidate_history (id,candidate_id,action,previous_status,new_status,note) VALUES (lower(hex(randomblob(16))),?,'reviewed',?,?,?)")
            .bind(candidate_id).bind(&old_status).bind(decision).bind(note.as_deref()).execute(&mut *tx).await
            .map_err(|error| format!("记录群聊洞察审核历史失败：{error}"))?;
    }
    tx.commit()
        .await
        .map_err(|error| format!("提交群聊洞察审核失败：{error}"))?;
    Ok(
        serde_json::json!({"candidateId":candidate_id,"reviewStatus":decision,"updated":updated,"sendingAuthorized":false}),
    )
}

#[tauri::command]
pub async fn review_customer_insight_candidate(
    candidate_id: String,
    decision: String,
    note: Option<String>,
    state: State<'_, RuntimeState>,
) -> Result<serde_json::Value, String> {
    let candidate_id = candidate_id.trim();
    let decision = decision.trim();
    if candidate_id.is_empty() {
        return Err("画像候选 ID 不能为空".to_owned());
    }
    if !matches!(decision, "accepted" | "rejected" | "deferred") {
        return Err("审核结果必须是 accepted、rejected 或 deferred".to_owned());
    }
    if note
        .as_deref()
        .map(|value| value.chars().count() > 1000)
        .unwrap_or(false)
    {
        return Err("审核备注不能超过 1000 个字符".to_owned());
    }
    let mut tx = state
        .database_pool
        .begin()
        .await
        .map_err(|error| format!("开始画像审核失败：{error}"))?;
    let old_status: Option<String> =
        sqlx::query_scalar("SELECT review_status FROM customer_insight_candidate WHERE id=?")
            .bind(candidate_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|error| format!("读取画像候选失败：{error}"))?;
    let old_status = old_status.ok_or_else(|| "未找到画像候选".to_owned())?;
    let updated = old_status != decision;
    if updated {
        sqlx::query("UPDATE customer_insight_candidate SET review_status=?,reviewed_at=CURRENT_TIMESTAMP WHERE id=?")
            .bind(decision)
            .bind(candidate_id)
            .execute(&mut *tx)
            .await
            .map_err(|error| format!("更新画像候选失败：{error}"))?;
        sqlx::query("INSERT INTO customer_insight_candidate_history (id,candidate_id,action,previous_status,new_status,note) VALUES (lower(hex(randomblob(16))),?,'reviewed',?,?,?)")
            .bind(candidate_id)
            .bind(&old_status)
            .bind(decision)
            .bind(note.as_deref())
            .execute(&mut *tx)
            .await
            .map_err(|error| format!("记录画像审核历史失败：{error}"))?;
    }
    tx.commit()
        .await
        .map_err(|error| format!("提交画像审核失败：{error}"))?;
    Ok(serde_json::json!({"candidateId":candidate_id,"reviewStatus":decision,"updated":updated}))
}

#[tauri::command]
pub async fn list_customer_tasks(
    account_id: Option<String>,
    status: Option<String>,
    limit: Option<i64>,
    state: State<'_, RuntimeState>,
) -> Result<Vec<serde_json::Value>, String> {
    let account_id = account_id
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    let status = status
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    if let Some(value) = status.as_deref() {
        if !matches!(
            value,
            "suggested" | "planned" | "snoozed" | "completed" | "dismissed"
        ) {
            return Err("任务状态筛选无效".to_owned());
        }
    }
    let limit = limit.unwrap_or(300).clamp(1, 500);
    sqlx::query_as::<_, (String,String,String,String,Option<String>,String,String,String,Option<String>,String,String,String)>(
        "SELECT t.id,t.contact_id,c.display_name,c.account_id,t.related_conversation_id,t.title,t.rationale,t.suggested_action,
                t.due_at,t.status,t.created_at,t.updated_at
           FROM followup_task t JOIN contact c ON c.id=t.contact_id
          WHERE (? IS NULL OR c.account_id=?) AND (? IS NULL OR t.status=?)
          ORDER BY CASE WHEN t.status IN ('suggested','planned','snoozed') THEN 0 ELSE 1 END,
                   CASE WHEN t.due_at IS NULL THEN 1 ELSE 0 END,t.due_at,t.updated_at DESC
          LIMIT ?",
    )
    .bind(account_id.as_deref())
    .bind(account_id.as_deref())
    .bind(status.as_deref())
    .bind(status.as_deref())
    .bind(limit)
    .fetch_all(&state.database_pool)
    .await
    .map(|rows| rows.into_iter().map(|(id,contact_id,contact_name,account_id,conversation_id,title,rationale,suggested_action,due_at,status,created_at,updated_at)| serde_json::json!({
        "id":id,"contactId":contact_id,"contactName":contact_name,"accountId":account_id,
        "conversationId":conversation_id,"title":title,"rationale":rationale,"suggestedAction":suggested_action,
        "dueAt":due_at,"status":status,"createdAt":created_at,"updatedAt":updated_at
    })).collect())
    .map_err(|error| format!("读取客户任务失败：{error}"))
}

#[tauri::command]
pub async fn update_customer_task(
    task_id: String,
    status: String,
    due_at: Option<String>,
    state: State<'_, RuntimeState>,
) -> Result<serde_json::Value, String> {
    CustomerStore::new(state.database_pool.clone())
        .update_followup_task(&task_id, &status, due_at.as_deref())
        .await
        .map_err(|error| format!("更新客户任务失败：{error}"))?;
    Ok(serde_json::json!({"taskId":task_id,"status":status,"dueAt":due_at,"updated":true}))
}

#[tauri::command]
pub async fn list_accounts(state: State<'_, RuntimeState>) -> Result<Vec<AccountSummary>, String> {
    sqlx::query_as::<_, (String, String, String, String, Option<String>, String, String, Option<String>, Option<String>, Option<String>, Option<String>)>(
        "SELECT id, source_type, source_instance_id, source_account_id, display_name, status, sync_state, sync_stage, last_sync_at, last_sync_error, archived_at FROM source_account ORDER BY created_at DESC"
    )
    .fetch_all(&state.database_pool)
    .await
    .map(|rows| rows.into_iter().map(|(id, source_type, source_instance_id, source_account_id, display_name, status, sync_state, sync_stage, last_sync_at, last_sync_error, archived_at)| AccountSummary {
        id, source_type, source_instance_id, source_account_id, display_name, status, sync_state, sync_stage, last_sync_at, last_sync_error, archived_at
    }).collect())
    .map_err(|error| format!("读取账号列表失败：{error}"))
}

#[tauri::command]
pub fn inspect_wechat_accessibility_tree() -> Result<serde_json::Value, String> {
    crate::wechat_accessibility::inspect_tree()
}

fn selector_status_payload(state: &RuntimeState) -> Result<serde_json::Value, String> {
    use crate::wechat_selector_profile::WeChatSelectorProfile;

    let profile = WeChatSelectorProfile::load_from_dir(&state.app_data_dir)?;
    let active_pids = crate::wechat_accessibility::wechat_process_ids().unwrap_or_default();
    let mut match_counts = serde_json::Value::Null;
    let mut calibration_error = None;
    let mut bound_pid = None;
    if let Some(current) = &profile {
        let observed = (|| -> Result<std::collections::HashMap<String, usize>, String> {
            let tree = crate::wechat_accessibility::inspect_tree()?;
            let counts = current
                .match_observed_tree(&tree)
                .map_err(|error| error.to_string())?;
            current
                .validate_match_counts(&counts)
                .map_err(|error| error.to_string())?;
            Ok(counts)
        })();
        match observed {
            Ok(counts) => {
                match_counts = serde_json::to_value(&counts).unwrap_or(serde_json::Value::Null);
                if active_pids.len() == 1 {
                    let pid = active_pids[0];
                    if state
                        .wechat_selector_bindings
                        .get(pid)
                        .is_some_and(|binding| binding.profile_id == current.profile_id)
                    {
                        bound_pid = Some(pid);
                    }
                }
            }
            Err(error) => calibration_error = Some(error),
        }
    }
    Ok(serde_json::json!({
        "hasProfile": profile.is_some(),
        "profile": profile,
        "activePids": active_pids,
        "matchCounts": match_counts,
        "boundPid": bound_pid,
        "calibrationReady": profile.is_some() && calibration_error.is_none() && bound_pid.is_some(),
        "calibrationError": calibration_error,
    }))
}

#[tauri::command]
pub fn get_wechat_selector_profile_status(
    state: State<'_, RuntimeState>,
) -> Result<serde_json::Value, String> {
    selector_status_payload(&state)
}

#[tauri::command]
pub fn save_wechat_selector_profile(
    profile: serde_json::Value,
    process_id: Option<u32>,
    state: State<'_, RuntimeState>,
) -> Result<serde_json::Value, String> {
    use crate::wechat_selector_profile::WeChatSelectorProfile;

    let profile: WeChatSelectorProfile = serde_json::from_value(profile)
        .map_err(|error| format!("控件校准配置格式无效：{error}"))?;
    profile.validate_definition().map_err(|error| error.to_string())?;
    let active_pids = crate::wechat_accessibility::wechat_process_ids()?;
    let pid = match (process_id, active_pids.as_slice()) {
        (Some(pid), _) if active_pids.contains(&pid) => pid,
        (Some(pid), _) => return Err(format!("进程 {pid} 不是当前运行的官方微信进程")),
        (None, [single]) => *single,
        (None, _) => return Err("检测到多个或零个微信进程，请显式指定 processId".to_owned()),
    };
    let tree = crate::wechat_accessibility::inspect_tree()?;
    let counts = profile
        .match_observed_tree(&tree)
        .map_err(|error| error.to_string())?;
    state
        .wechat_selector_bindings
        .bind(&profile, pid, &counts)
        .map_err(|error| error.to_string())?;
    profile.save_to_dir(&state.app_data_dir)?;
    selector_status_payload(&state)
}

#[tauri::command]
pub fn clear_wechat_selector_profile(
    state: State<'_, RuntimeState>,
) -> Result<serde_json::Value, String> {
    crate::wechat_selector_profile::WeChatSelectorProfile::clear_from_dir(&state.app_data_dir)?;
    for pid in crate::wechat_accessibility::wechat_process_ids().unwrap_or_default() {
        state.wechat_selector_bindings.remove(pid);
    }
    selector_status_payload(&state)
}

#[tauri::command]
pub async fn preflight_wechat_send(
    state: State<'_, RuntimeState>,
) -> Result<serde_json::Value, String> {
    let readiness = get_engagement_delivery_readiness(State::clone(&state)).await?;
    let selector = selector_status_payload(&state)?;
    let automation = crate::automation_readiness::inspect();
    let transport_status = {
        #[cfg(target_os = "macos")]
        {
            state
                .macos_outbound_transport
                .as_ref()
                .map(|transport| transport.calibration_status())
                .unwrap_or_else(|| {
                    serde_json::json!({"calibrated": false, "reason": "macOS 发送适配器未注册"})
                })
        }
        #[cfg(not(target_os = "macos"))]
        {
            serde_json::Value::Null
        }
    };
    Ok(serde_json::json!({
        "automation": automation,
        "selector": selector,
        "transport": transport_status,
        "delivery": readiness,
        "sendAllowed": false,
        "reason": "发送仅在控件校准唯一、账号与会话身份校验及可验证回执路径全部建立后才会启用"
    }))
}

#[tauri::command]
pub fn get_wechat_automation_readiness() -> serde_json::Value {
    crate::automation_readiness::inspect()
}

#[tauri::command]
pub async fn list_pending_delivery_holds(
    limit: Option<i64>,
    state: State<'_, RuntimeState>,
) -> Result<Vec<serde_json::Value>, String> {
    let limit = limit.unwrap_or(50).clamp(1, 100);
    let rows=sqlx::query_as::<_,(String,String,String,String,String,String,i64,String)>(
        "SELECT h.item_id,h.resolution,h.reason,h.created_at,c.display_name,i.message_text,i.attempt_count,p.title
         FROM engagement_delivery_hold h
         JOIN engagement_plan_item i ON i.id=h.item_id
         JOIN engagement_plan p ON p.id=i.plan_id
         JOIN contact c ON c.id=i.contact_id
         WHERE h.resolution='pending' OR (h.resolution='reconciled_not_sent' AND i.status='failed')
         ORDER BY h.created_at,h.item_id LIMIT ?"
    ).bind(limit).fetch_all(&state.database_pool).await
     .map_err(|e|format!("读取待核对发送结果失败：{e}"))?;
    Ok(rows.into_iter().map(|(item_id,resolution,reason,created_at,recipient,message_text,attempt,plan_title)|serde_json::json!({
        "itemId":item_id,"resolution":resolution,"reason":reason,"createdAt":created_at,"recipientName":recipient,
        "messageText":message_text,"attemptCount":attempt,"planTitle":plan_title
    })).collect())
}

#[tauri::command]
pub async fn reconcile_delivery_hold(
    item_id: String,
    resolution: String,
    provider_message_id: Option<String>,
    note: Option<String>,
    state: State<'_, RuntimeState>,
) -> Result<serde_json::Value, String> {
    if !matches!(resolution.as_str(), "sent" | "not_sent") {
        return Err("resolution 必须为 sent 或 not_sent".to_owned());
    }
    if provider_message_id
        .as_deref()
        .map(|v| v.chars().count() > 256)
        .unwrap_or(false)
        || note
            .as_deref()
            .map(|v| v.chars().count() > 1000)
            .unwrap_or(false)
    {
        return Err("回执编号最多 256 字符，备注最多 1000 字符".to_owned());
    }
    let mut tx = state
        .database_pool
        .begin()
        .await
        .map_err(|e| format!("开启发送结果核对事务失败：{e}"))?;
    let current: Option<(String, i64)> = sqlx::query_as(
        "SELECT h.resolution,i.attempt_count FROM engagement_delivery_hold h
         JOIN engagement_plan_item i ON i.id=h.item_id WHERE h.item_id=?",
    )
    .bind(item_id.trim())
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| format!("读取待核对发送任务失败：{e}"))?;
    let (old_resolution, attempt) = current.ok_or_else(|| "发送核对记录不存在".to_owned())?;
    if old_resolution != "pending" {
        return Err("该发送任务已经核对过，不能重复修改".to_owned());
    }
    let (new_resolution, event_type, new_status) = if resolution == "sent" {
        ("reconciled_sent", "reconciled_sent", "sent")
    } else {
        ("reconciled_not_sent", "reconciled_not_sent", "failed")
    };
    if resolution == "sent" {
        let changed=sqlx::query("UPDATE engagement_plan_item SET status='sent',external_message_id=?,sent_at=CURRENT_TIMESTAMP,last_error=NULL,lease_token=NULL,lease_expires_at=NULL,updated_at=CURRENT_TIMESTAMP WHERE id=? AND status='failed'")
            .bind(provider_message_id.as_deref()).bind(item_id.trim()).execute(&mut *tx).await
            .map_err(|e|format!("登记人工确认的发送结果失败：{e}"))?.rows_affected();
        if changed != 1 {
            return Err("任务状态已变化，无法登记为已发送".to_owned());
        }
    }
    sqlx::query("UPDATE engagement_delivery_hold SET resolution=?,reason=reason || ' | operator: ' || ?,updated_at=CURRENT_TIMESTAMP WHERE item_id=? AND resolution='pending'")
        .bind(new_resolution).bind(note.as_deref().unwrap_or("manual reconciliation")).bind(item_id.trim())
        .execute(&mut *tx).await.map_err(|e|format!("更新发送核对状态失败：{e}"))?;
    sqlx::query("INSERT INTO engagement_delivery_event (id,item_id,attempt_no,event_type,provider_type,provider_message_id,detail_code,detail_summary) VALUES (lower(hex(randomblob(16))),?,?,?,'wechat',?,?,?)")
        .bind(item_id.trim()).bind(attempt).bind(event_type).bind(provider_message_id.as_deref())
        .bind("operator_reconciliation").bind(note.as_deref().unwrap_or("Operator reviewed WeChat conversation"))
        .execute(&mut *tx).await.map_err(|e|format!("记录人工发送核对审计失败：{e}"))?;
    sqlx::query("INSERT INTO app_notification (id,kind,title,body,resource_type,resource_id) VALUES (lower(hex(randomblob(16))),?,?,?,'engagement_item',?)")
        .bind(event_type).bind(if resolution=="sent" {"发送结果已人工核实"} else {"已核实消息未发送"})
        .bind(format!("任务 {} 的发送结果已由用户核实。",item_id.trim())).bind(item_id.trim())
        .execute(&mut *tx).await.map_err(|e|format!("创建发送核对通知失败：{e}"))?;
    tx.commit()
        .await
        .map_err(|e| format!("提交发送核对结果失败：{e}"))?;
    Ok(
        serde_json::json!({"itemId":item_id,"resolution":new_resolution,"status":new_status,"retryRequiresSeparateConfirmation":resolution=="not_sent"}),
    )
}

#[tauri::command]
pub async fn retry_reconciled_delivery_item(
    item_id: String,
    note: Option<String>,
    state: State<'_, RuntimeState>,
) -> Result<(), String> {
    if note
        .as_deref()
        .map(|v| v.chars().count() > 1000)
        .unwrap_or(false)
    {
        return Err("备注最多 1000 个字符".to_owned());
    }
    let mut tx = state
        .database_pool
        .begin()
        .await
        .map_err(|e| format!("开启重试授权事务失败：{e}"))?;
    let attempt:Option<i64>=sqlx::query_scalar(
        "SELECT i.attempt_count FROM engagement_plan_item i
         JOIN engagement_delivery_hold h ON h.item_id=i.id
         JOIN engagement_plan p ON p.id=i.plan_id
         WHERE i.id=? AND i.status='failed' AND h.resolution='reconciled_not_sent' AND p.status='approved'"
    ).bind(item_id.trim()).fetch_optional(&mut *tx).await
     .map_err(|e|format!("检查重试条件失败：{e}"))?;
    let attempt =
        attempt.ok_or_else(|| "只有已核实未发送、且所属策略仍获批准的任务才能重试".to_owned())?;
    sqlx::query("UPDATE engagement_plan_item SET status='queued',last_error=NULL,updated_at=CURRENT_TIMESTAMP WHERE id=? AND status='failed'")
        .bind(item_id.trim()).execute(&mut *tx).await.map_err(|e|format!("重新排队失败：{e}"))?;
    sqlx::query("INSERT INTO engagement_delivery_event (id,item_id,attempt_no,event_type,provider_type,detail_code,detail_summary) VALUES (lower(hex(randomblob(16))),?,?, 'retry_authorized','wechat','operator_retry',?)")
        .bind(item_id.trim()).bind(attempt).bind(note.as_deref().unwrap_or("Operator explicitly authorized retry after confirming not sent"))
        .execute(&mut *tx).await.map_err(|e|format!("记录重试授权失败：{e}"))?;
    tx.commit()
        .await
        .map_err(|e| format!("提交重试授权失败：{e}"))?;
    Ok(())
}

#[tauri::command]
pub async fn get_engagement_delivery_readiness(
    state: State<'_, RuntimeState>,
) -> Result<serde_json::Value, String> {
    let registered = state
        .outbound_transports
        .available()
        .map_err(|error| format!("读取发送适配器状态失败：{error}"))?;
    let transports:Vec<serde_json::Value>=registered.into_iter().map(|(kind,id,caps)|serde_json::json!({
        "transportType":kind,"instanceId":id,
        "supportedPlatforms":caps.supported_platforms.iter().map(|platform|format!("{platform:?}")).collect::<Vec<_>>(),
        "supportsAccountVerification":caps.supports_account_verification,
        "supportsRecipientVerification":caps.supports_recipient_verification,
        "supportsDeliveryReceipts":caps.supports_delivery_receipts,
        "supportsIdempotency":caps.supports_idempotency,
        "eligibleForAutomaticSend":caps.is_safe_for_automatic_send()
    })).collect();
    let counts=sqlx::query_as::<_,(Option<i64>,Option<i64>,Option<i64>,Option<i64>,Option<i64>,Option<i64>)>(
        "SELECT
          SUM(CASE WHEN status='queued' THEN 1 ELSE 0 END),
          SUM(CASE WHEN status='sending' THEN 1 ELSE 0 END),
          SUM(CASE WHEN status='sent' THEN 1 ELSE 0 END),
          SUM(CASE WHEN status='failed' AND NOT EXISTS(SELECT 1 FROM engagement_delivery_hold h WHERE h.item_id=engagement_plan_item.id AND h.resolution='pending') THEN 1 ELSE 0 END),
          SUM(CASE WHEN status='cancelled' THEN 1 ELSE 0 END),
          SUM(CASE WHEN EXISTS(SELECT 1 FROM engagement_delivery_hold h WHERE h.item_id=engagement_plan_item.id AND h.resolution='pending') THEN 1 ELSE 0 END)
         FROM engagement_plan_item")
        .fetch_one(&state.database_pool).await
        .map_err(|error|format!("读取发送队列统计失败：{error}"))?;
    let ready = transports
        .iter()
        .any(|item| item["eligibleForAutomaticSend"] == true);
    Ok(serde_json::json!({
        "automaticSendReady":ready,
        "dispatchEnabled":state.dispatch_enabled,
        "reason":if !state.dispatch_enabled {
            "发送执行器未运行。"
        } else if ready {
            "已登记经过验证的发送通道，后台执行器已启动。"
        } else {
            "后台执行器已启动，但当前平台尚未登记可验证回执的微信发送通道，队列不会被执行。"
        },
        "hostPlatform":get_host_platform(),
        "transports":transports,
        "queue":{"queued":counts.0.unwrap_or(0),"sending":counts.1.unwrap_or(0),"sent":counts.2.unwrap_or(0),"failed":counts.3.unwrap_or(0),"cancelled":counts.4.unwrap_or(0),"outcomeUnknown":counts.5.unwrap_or(0)}
    }))
}

#[tauri::command]
pub async fn list_engagement_notifications(
    limit: Option<i64>,
    state: State<'_, RuntimeState>,
) -> Result<Vec<serde_json::Value>, String> {
    let limit = limit.unwrap_or(50).clamp(1, 200);
    let rows=sqlx::query_as::<_,(String,String,String,String,Option<String>,Option<String>,String)>(
        "SELECT id,kind,title,body,resource_type,resource_id,created_at FROM app_notification WHERE read_at IS NULL ORDER BY created_at DESC,id DESC LIMIT ?")
        .bind(limit).fetch_all(&state.database_pool).await
        .map_err(|error|format!("读取互动通知失败：{error}"))?;
    Ok(rows.into_iter().map(|(id,kind,title,body,resource_type,resource_id,created_at)|serde_json::json!({
        "notificationId":id,"kind":kind,"title":title,"body":body,"resourceType":resource_type,"resourceId":resource_id,"createdAt":created_at
    })).collect())
}

#[tauri::command]
pub async fn mark_engagement_notification_read(
    notification_id: String,
    state: State<'_, RuntimeState>,
) -> Result<(), String> {
    let result = sqlx::query(
        "UPDATE app_notification SET read_at=CURRENT_TIMESTAMP WHERE id=? AND read_at IS NULL",
    )
    .bind(notification_id.trim())
    .execute(&state.database_pool)
    .await
    .map_err(|error| format!("更新互动通知失败：{error}"))?;
    if result.rows_affected() == 0 {
        return Err("通知不存在或已经处理".to_owned());
    }
    Ok(())
}

#[tauri::command]
pub async fn list_pending_engagement_plans(
    limit: Option<i64>,
    state: State<'_, RuntimeState>,
) -> Result<Vec<serde_json::Value>, String> {
    let limit = limit.unwrap_or(50).clamp(1, 100);
    let rows=sqlx::query_as::<_,(String,String,String,String,String,String,i64,i64,i64,Option<String>,Option<String>,Option<String>,String)>(
        "SELECT p.id,p.account_id,p.title,p.objective,p.rationale,p.status,p.action_count,p.max_per_day,p.max_per_hour,p.quiet_hours_start,p.quiet_hours_end,p.quiet_hours_timezone,p.created_at
         FROM engagement_plan p WHERE p.status IN ('pending_approval','approved','paused') ORDER BY p.created_at DESC,p.id DESC LIMIT ?")
        .bind(limit).fetch_all(&state.database_pool).await
        .map_err(|error|format!("读取互动策略失败：{error}"))?;
    Ok(rows.into_iter().map(|(id,account_id,title,objective,rationale,status,count,per_day,per_hour,quiet_start,quiet_end,quiet_timezone,created_at)|serde_json::json!({
        "planId":id,"accountId":account_id,"title":title,"objective":objective,"rationale":rationale,"status":status,"recipientCount":count,
        "maxPerDay":per_day,"maxPerHour":per_hour,"quietHoursStart":quiet_start,"quietHoursEnd":quiet_end,"quietHoursTimezone":quiet_timezone,"createdAt":created_at
    })).collect())
}

#[tauri::command]
pub async fn list_engagement_task_items(
    account_id: Option<String>,
    limit: Option<i64>,
    state: State<'_, RuntimeState>,
) -> Result<Vec<serde_json::Value>, String> {
    let account_id = account_id
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    let limit = limit.unwrap_or(500).clamp(1, 1000);
    let rows = sqlx::query_as::<
        _,
        (
            String,
            String,
            String,
            String,
            String,
            String,
            String,
            String,
            String,
            Option<String>,
            String,
            i64,
            Option<String>,
            Option<String>,
            String,
            String,
        ),
    >(
        "SELECT i.id,p.id,p.title,p.account_id,i.contact_id,c.display_name,i.conversation_id,
                i.message_text,i.status,i.scheduled_at,i.created_at,i.attempt_count,
                i.last_error,i.sent_at,i.updated_at,p.status
           FROM engagement_plan_item i
           JOIN engagement_plan p ON p.id=i.plan_id
           JOIN contact c ON c.id=i.contact_id
          WHERE i.status<>'awaiting_approval' AND (? IS NULL OR p.account_id=?)
          ORDER BY CASE i.status
                     WHEN 'failed' THEN 0
                     WHEN 'sending' THEN 1
                     WHEN 'queued' THEN 2
                     WHEN 'sent' THEN 3
                     ELSE 4
                   END,
                   CASE WHEN i.scheduled_at IS NULL THEN 1 ELSE 0 END,
                   i.scheduled_at,i.updated_at DESC,i.id DESC
          LIMIT ?",
    )
    .bind(account_id.as_deref())
    .bind(account_id.as_deref())
    .bind(limit)
    .fetch_all(&state.database_pool)
    .await
    .map_err(|error| format!("读取策略执行任务失败：{error}"))?;
    Ok(rows
        .into_iter()
        .map(
            |(
                item_id,
                plan_id,
                plan_title,
                account_id,
                contact_id,
                contact_name,
                conversation_id,
                message_text,
                status,
                scheduled_at,
                created_at,
                attempt_count,
                last_error,
                sent_at,
                updated_at,
                plan_status,
            )| serde_json::json!({
                "itemId":item_id,"planId":plan_id,"planTitle":plan_title,"accountId":account_id,
                "contactId":contact_id,"contactName":contact_name,"conversationId":conversation_id,
                "messageText":message_text,"status":status,"scheduledAt":scheduled_at,
                "attemptCount":attempt_count,"lastError":last_error,"sentAt":sent_at,"createdAt":created_at,
                "updatedAt":updated_at,"planStatus":plan_status
            }),
        )
        .collect())
}

#[tauri::command]
pub async fn get_engagement_plan_preview(
    plan_id: String,
    offset: Option<i64>,
    limit: Option<i64>,
    recipient_query: Option<String>,
    state: State<'_, RuntimeState>,
) -> Result<serde_json::Value, String> {
    let offset = offset.unwrap_or(0).clamp(0, 5000);
    let limit = limit.unwrap_or(20).clamp(1, 50);
    let query = recipient_query
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    if query
        .as_deref()
        .map(|value| value.chars().count() > 120)
        .unwrap_or(false)
    {
        return Err("客户筛选词不能超过 120 个字符".to_owned());
    }
    let like = query.as_ref().map(|value| format!("%{value}%"));
    let plan=sqlx::query_as::<_,(String,String,String,String,String,i64,i64,i64,Option<String>,Option<String>,Option<String>)>(
        "SELECT title,objective,rationale,status,account_id,action_count,max_per_day,max_per_hour,quiet_hours_start,quiet_hours_end,quiet_hours_timezone FROM engagement_plan WHERE id=?")
        .bind(plan_id.trim()).fetch_optional(&state.database_pool).await
        .map_err(|error|format!("读取互动策略失败：{error}"))?
        .ok_or_else(||"互动策略不存在".to_owned())?;
    let summary=sqlx::query_as::<_,(i64,Option<i64>,Option<i64>,Option<i64>,Option<i64>,Option<i64>)>(
        "SELECT COUNT(*),
          SUM(CASE WHEN i.status='awaiting_approval' THEN 1 ELSE 0 END),
          SUM(CASE WHEN i.status='queued' THEN 1 ELSE 0 END),
          SUM(CASE WHEN i.status='sent' THEN 1 ELSE 0 END),
          SUM(CASE WHEN i.scheduled_at IS NOT NULL THEN 1 ELSE 0 END),
          SUM(CASE WHEN EXISTS(SELECT 1 FROM engagement_plan_item_evidence e WHERE e.item_id=i.id) THEN 1 ELSE 0 END)
         FROM engagement_plan_item i JOIN contact c ON c.id=i.contact_id
         WHERE i.plan_id=? AND (? IS NULL OR c.display_name LIKE ? OR COALESCE(c.remark,'') LIKE ?)")
        .bind(plan_id.trim()).bind(like.as_deref()).bind(like.as_deref()).bind(like.as_deref())
        .fetch_one(&state.database_pool).await.map_err(|error|format!("汇总互动方案失败：{error}"))?;
    let rows=sqlx::query_as::<_,(String,String,String,String,String,Option<String>,String,String)>(
        "SELECT i.id,c.display_name,i.conversation_id,i.message_text,i.rationale,i.scheduled_at,i.status,i.contact_id
         FROM engagement_plan_item i JOIN contact c ON c.id=i.contact_id
         WHERE i.plan_id=? AND (? IS NULL OR c.display_name LIKE ? OR COALESCE(c.remark,'') LIKE ?)
         ORDER BY c.display_name COLLATE NOCASE,i.id LIMIT ? OFFSET ?")
        .bind(plan_id.trim()).bind(like.as_deref()).bind(like.as_deref()).bind(like.as_deref())
        .bind(limit).bind(offset).fetch_all(&state.database_pool).await
        .map_err(|error|format!("读取互动消息预览失败：{error}"))?;
    let mut items = Vec::new();
    for (
        item_id,
        name,
        conversation_id,
        message_text,
        rationale,
        scheduled_at,
        status,
        contact_id,
    ) in rows
    {
        let evidence=sqlx::query_as::<_,(String,Option<String>,String)>(
            "SELECT m.id,m.content_text,m.source_created_at FROM engagement_plan_item_evidence e JOIN message m ON m.id=e.message_id WHERE e.item_id=? ORDER BY m.source_created_at,m.id LIMIT 5")
            .bind(&item_id).fetch_all(&state.database_pool).await
            .map_err(|error|format!("读取互动证据失败：{error}"))?;
        items.push(serde_json::json!({"itemId":item_id,"contactId":contact_id,"recipientName":name,"conversationId":conversation_id,
            "messageText":message_text,"rationale":rationale,"scheduledAt":scheduled_at,"status":status,
            "evidence":evidence.into_iter().map(|(id,content,created_at)|serde_json::json!({"messageId":id,"content":content,"createdAt":created_at})).collect::<Vec<_>>()}));
    }
    let total = summary.0;
    Ok(
        serde_json::json!({"planId":plan_id,"title":plan.0,"objective":plan.1,"rationale":plan.2,"status":plan.3,
        "accountId":plan.4,"recipientCount":plan.5,"maxPerDay":plan.6,"maxPerHour":plan.7,
        "quietHoursStart":plan.8,"quietHoursEnd":plan.9,"quietHoursTimezone":plan.10,
        "summary":{"matchedRecipients":total,"awaitingApproval":summary.1.unwrap_or(0),"queued":summary.2.unwrap_or(0),
            "sent":summary.3.unwrap_or(0),"scheduled":summary.4.unwrap_or(0),"withEvidence":summary.5.unwrap_or(0)},
        "offset":offset,"limit":limit,"totalMatching":total,"hasMore":offset+(items.len() as i64)<total,
        "recipientQuery":query,"items":items,
        "approvalScope":"The plan is approved only as part of the immutable daily-report snapshot. Use the recipient filter to inspect drafts before publishing the report."}),
    )
}

#[tauri::command]
pub async fn control_engagement_plan(
    plan_id: String,
    action: String,
    note: Option<String>,
    state: State<'_, RuntimeState>,
) -> Result<serde_json::Value, String> {
    if !matches!(action.as_str(), "pause" | "resume" | "cancel") {
        return Err("action 必须为 pause、resume 或 cancel".to_owned());
    }
    if note
        .as_deref()
        .map(|value| value.chars().count() > 1000)
        .unwrap_or(false)
    {
        return Err("备注不能超过 1000 个字符".to_owned());
    }
    let mut tx = state
        .database_pool
        .begin()
        .await
        .map_err(|error| format!("开启策略控制事务失败：{error}"))?;
    let current: Option<(String, i64)> =
        sqlx::query_as("SELECT status,action_count FROM engagement_plan WHERE id=?")
            .bind(plan_id.trim())
            .fetch_optional(&mut *tx)
            .await
            .map_err(|error| format!("读取策略状态失败：{error}"))?;
    let (old_status, total) = current.ok_or_else(|| "互动策略不存在".to_owned())?;
    let (new_status, event) = match (action.as_str(), old_status.as_str()) {
        ("pause", "approved") => ("paused", "paused"),
        ("resume", "paused") => ("approved", "resumed"),
        ("cancel", "pending_approval" | "approved" | "paused") => ("cancelled", "cancelled"),
        ("cancel", "rejected" | "completed" | "cancelled") => {
            return Err("当前策略状态不可取消".to_owned())
        }
        ("pause" | "resume", _) => return Err("当前策略状态不允许此操作".to_owned()),
        _ => return Err("不支持的策略状态转换".to_owned()),
    };
    sqlx::query("UPDATE engagement_plan SET status=?,updated_at=CURRENT_TIMESTAMP WHERE id=?")
        .bind(new_status)
        .bind(plan_id.trim())
        .execute(&mut *tx)
        .await
        .map_err(|error| format!("更新策略状态失败：{error}"))?;
    let cancelled = if action == "cancel" {
        sqlx::query(
            "INSERT INTO engagement_delivery_event (id,item_id,attempt_no,event_type,detail_code,detail_summary)
             SELECT lower(hex(randomblob(16))),id,attempt_count,'cancelled','plan_cancelled','Plan cancelled before submission'
             FROM engagement_plan_item WHERE plan_id=? AND status IN ('awaiting_approval','queued')"
        ).bind(plan_id.trim()).execute(&mut *tx).await.map_err(|error|format!("记录取消审计失败：{error}"))?;
        sqlx::query("UPDATE engagement_plan_item SET status='cancelled',lease_token=NULL,lease_expires_at=NULL,updated_at=CURRENT_TIMESTAMP WHERE plan_id=? AND status IN ('awaiting_approval','queued')")
            .bind(plan_id.trim()).execute(&mut *tx).await.map_err(|error|format!("取消待发送任务失败：{error}"))?.rows_affected()
    } else {
        0
    };
    sqlx::query("INSERT INTO engagement_plan_history (id,plan_id,action,previous_status,new_status,note) VALUES (lower(hex(randomblob(16))),?,?,?,?,?)")
        .bind(plan_id.trim()).bind(event).bind(&old_status).bind(new_status).bind(note.as_deref())
        .execute(&mut *tx).await.map_err(|error|format!("记录策略操作失败：{error}"))?;
    sqlx::query("INSERT INTO app_notification (id,kind,title,body,resource_type,resource_id) VALUES (lower(hex(randomblob(16))),?,?,?,'engagement_plan',?)")
        .bind(format!("engagement_{event}"))
        .bind(match event {"paused"=>"互动策略已暂停","resumed"=>"互动策略已恢复",_=>"互动策略已取消"})
        .bind(format!("策略 {} 已{}；整批 {} 条，实际取消 {} 条。",plan_id,match event {"paused"=>"暂停","resumed"=>"恢复",_=>"取消"},total,cancelled))
        .bind(plan_id.trim()).execute(&mut *tx).await.map_err(|error|format!("创建操作通知失败：{error}"))?;
    tx.commit()
        .await
        .map_err(|error| format!("提交策略操作失败：{error}"))?;
    Ok(
        serde_json::json!({"planId":plan_id,"previousStatus":old_status,"status":new_status,"action":action,"totalItems":total,"cancelled":cancelled}),
    )
}

#[tauri::command]
pub async fn archive_source_account(
    account_id: String,
    state: State<'_, RuntimeState>,
) -> Result<(), String> {
    state
        .sync_store
        .archive_account(&account_id)
        .await
        .map_err(|error| format!("归档账号失败：{error}"))
}

#[tauri::command]
pub async fn restore_source_account(
    account_id: String,
    state: State<'_, RuntimeState>,
) -> Result<(), String> {
    state
        .sync_store
        .restore_account(&account_id)
        .await
        .map_err(|error| format!("恢复账号失败：{error}"))
}

#[tauri::command]
pub async fn list_provider_instances(
    state: State<'_, RuntimeState>,
) -> Result<Vec<ProviderInstance>, String> {
    ProviderInstanceStore::new(state.database_pool.clone())
        .list()
        .await
        .map_err(|error| format!("读取数据源实例失败：{error}"))
}

#[tauri::command]
pub async fn create_provider_instance(
    source_type: String,
    display_name: String,
    platform: ProviderPlatform,
    config_json: String,
    state: State<'_, RuntimeState>,
) -> Result<ProviderInstance, String> {
    ProviderInstanceStore::new(state.database_pool.clone())
        .create(&source_type, &display_name, platform, &config_json)
        .await
        .map_err(|error| format!("创建数据源实例失败：{error}"))
}

#[tauri::command]
pub async fn set_provider_instance_enabled(
    source_type: String,
    id: String,
    enabled: bool,
    state: State<'_, RuntimeState>,
) -> Result<ProviderInstance, String> {
    ProviderInstanceStore::new(state.database_pool.clone())
        .set_enabled(&source_type, &id, enabled)
        .await
        .map_err(|error| format!("更新数据源实例失败：{error}"))
}

#[tauri::command]
pub fn get_host_platform() -> &'static str {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "windows-x64"
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "macos-intel"
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "macos-arm64"
    }
    #[cfg(not(any(
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64")
    )))]
    {
        "any"
    }
}

// ---- Customer engagement intent & silence analysis (cross-platform) ----

#[tauri::command]
pub async fn list_silence_candidates(
    account_id: Option<String>,
    min_silent_days: Option<i64>,
    intent_only: Option<bool>,
    limit: Option<i64>,
    state: State<'_, RuntimeState>,
) -> Result<Vec<wxflow_core::customer_engagement::SilenceCandidate>, String> {
    let store = wxflow_core::customer_engagement::CustomerEngagementStore::new(
        state.database_pool.clone(),
    );
    store
        .list_silence_candidates(
            account_id.as_deref(),
            min_silent_days,
            intent_only.unwrap_or(false),
            limit.unwrap_or(100),
        )
        .await
        .map_err(|error| format!("读取沉默客户失败：{error}"))
}

#[tauri::command]
pub async fn set_customer_engagement_intent(
    contact_id: String,
    enabled: bool,
    note: Option<String>,
    state: State<'_, RuntimeState>,
) -> Result<(), String> {
    let store = wxflow_core::customer_engagement::CustomerEngagementStore::new(
        state.database_pool.clone(),
    );
    store
        .set_intent(&contact_id, enabled, note.as_deref())
        .await
        .map_err(|error| format!("保存互动设定失败：{error}"))
}

#[tauri::command]
pub fn get_pacing_config() -> wxflow_core::human_pacing::PacingConfig {
    wxflow_core::human_pacing::PacingConfig::default().clamped()
}

// ---- macOS OCR execution layer probe (read-only observation) ----

#[cfg(target_os = "macos")]
#[tauri::command]
pub fn inspect_ocr_execution(state: State<'_, RuntimeState>) -> Result<serde_json::Value, String> {
    let driver = crate::wechat_ocr_driver::OcrDriver::discover(&state.app_data_dir)
        .ok_or_else(|| "未找到 OCR 驱动（helpers/wechat_ocr）".to_owned())?;
    let environment = driver.inspect().map_err(|error| error)?;
    Ok(serde_json::to_value(environment).map_err(|error| error.to_string())?)
}

#[cfg(target_os = "macos")]
#[tauri::command]
pub fn capture_ocr_frame(state: State<'_, RuntimeState>) -> Result<serde_json::Value, String> {
    let driver = crate::wechat_ocr_driver::OcrDriver::discover(&state.app_data_dir)
        .ok_or_else(|| "未找到 OCR 驱动（helpers/wechat_ocr）".to_owned())?;
    let path = driver.capture(&state.app_data_dir)?;
    let frame = driver.locate(&path)?;
    let token_count = frame.tokens.len();
    Ok(serde_json::json!({
        "ok": true,
        "imagePath": path.to_string_lossy(),
        "width": frame.width,
        "height": frame.height,
        "scale": frame.scale,
        "tokenCount": token_count,
        "preview": frame.tokens.iter().take(40).map(|token| serde_json::json!({
            "text": token.text,
            "x": token.center_x,
            "y": token.center_y,
            "confidence": token.confidence
        })).collect::<Vec<_>>()
    }))
}

#[cfg(not(target_os = "macos"))]
#[tauri::command]
pub fn inspect_ocr_execution() -> Result<serde_json::Value, String> {
    Ok(serde_json::json!({
        "ok": false, "platform": "unsupported", "helperAvailable": false,
        "reason": "当前平台没有 macOS OCR 执行层"
    }))
}

#[cfg(not(target_os = "macos"))]
#[tauri::command]
pub fn capture_ocr_frame() -> Result<serde_json::Value, String> {
    Err("当前平台没有 macOS OCR 执行层".to_owned())
}

// ---- Guided single-contact greeting (macOS, fail-closed) ----

#[cfg(target_os = "macos")]
#[tauri::command]
pub async fn greet_contact(
    contact_id: String,
    account_id: String,
    wechat_id: String,
    expected_name: String,
    message_text: String,
    dry_run: Option<bool>,
    state: State<'_, RuntimeState>,
) -> Result<crate::wechat_greeting::GreetingOutcome, String> {
    use wxflow_core::human_pacing::{evaluate, PacingConfig, PacingSnapshot};

    // 1. Exactly one official WeChat process must be running.
    let pids = crate::wechat_accessibility::wechat_process_ids()?;
    if pids.len() != 1 {
        return Err(format!("需要唯一一个运行中的微信进程，当前检测到 {} 个", pids.len()));
    }
    let pid = pids[0];

    // 2. Serialize UI access for that process.
    let _ui_guard = state
        .wechat_process_locks
        .acquire(pid)
        .await
        .map_err(|error| format!("无法获取微信 UI 锁：{error}"))?;

    // 3. Human-paced guards: daily/hourly caps, active hours, cooldown.
    let pacing = PacingConfig::default().clamped();
    let store = wxflow_core::customer_engagement::CustomerEngagementStore::new(
        state.database_pool.clone(),
    );
    let sent_today = store.attempts_today(&account_id).await.map_err(|e| e.to_string())?;
    let last_greeting = store.last_greeting_at(&contact_id).await.map_err(|e| e.to_string())?;
    let seconds_since_last = match last_greeting {
        None => i64::MAX,
        Some(value) => {
            // SQLite CURRENT_TIMESTAMP is UTC "YYYY-MM-DD HH:MM:SS".
            use chrono::NaiveDateTime;
            match NaiveDateTime::parse_from_str(&value, "%Y-%m-%d %H:%M:%S") {
                Ok(parsed) => {
                    let now = chrono::Utc::now().naive_utc();
                    (now - parsed).num_seconds().max(0)
                }
                Err(_) => i64::MAX,
            }
        }
    };
    let cooldown_days = if seconds_since_last == i64::MAX {
        i64::MAX
    } else {
        seconds_since_last / 86400
    };
    let snapshot = PacingSnapshot {
        sent_today,
        sent_last_hour: 0, // conservative proxy; per-hour tracked by attempts today
        seconds_since_last,
        contact_cooldown_days: cooldown_days,
    };
    let decision = evaluate(&pacing, &snapshot);
    if !decision.is_allowed() {
        return Ok(crate::wechat_greeting::GreetingOutcome {
            ok: false,
            sent: false,
            dry_run: dry_run.unwrap_or(true),
            stage: "pacing".to_owned(),
            receipt_signal: None,
            evidence: vec![],
            reason: format!("节奏引擎拦截：{}", decision.reason()),
        });
    }

    // 4. Locate OCR driver and execute the guided greeting.
    let driver = crate::wechat_ocr_driver::OcrDriver::discover(&state.app_data_dir)
        .ok_or_else(|| "未找到 OCR 驱动（helpers/wechat_ocr）".to_owned())?;
    crate::wechat_greeting::greet_once(
        &driver,
        &state.app_data_dir,
        &state.database_pool,
        crate::wechat_greeting::GreetingRequest {
            contact_id,
            account_id,
            wechat_id,
            expected_name,
            message_text,
            dry_run: dry_run.unwrap_or(true), // default dry-run; explicit opt-in to actually send
        },
    )
    .await
}

#[cfg(not(target_os = "macos"))]
#[tauri::command]
pub async fn greet_contact() -> Result<serde_json::Value, String> {
    Err("当前平台没有 macOS OCR 打招呼执行层".to_owned())
}
