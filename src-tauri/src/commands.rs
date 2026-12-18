use std::sync::Arc;

use tauri::State;
use wxflow_core::{
    import_bundle::{ImportBundleAdapter, ImportBundleV1},
    source::SourceAdapter,
    source_registry::SourceRegistry,
    sync_coordinator::{SyncCoordinator, SyncReport},
    provider_instance::{ProviderInstance, ProviderInstanceStore, ProviderPlatform},
    weflow::WeFlowHttpAdapter,
};

use crate::RuntimeState;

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
pub async fn import_bundle(bundle_json: String, state: State<'_, RuntimeState>) -> Result<SyncReport, String> {
    const MAX_IMPORT_BYTES: usize = 100 * 1024 * 1024;
    if bundle_json.len() > MAX_IMPORT_BYTES {
        return Err("导入文件超过 100 MB 限制。".to_owned());
    }

    let bundle: ImportBundleV1 = serde_json::from_str(&bundle_json)
        .map_err(|error| format!("JSON 格式无效：{error}"))?;
    let adapter = ImportBundleAdapter::new(bundle)
        .map_err(|error| format!("导入数据校验失败：{error}"))?;

    let source_type = adapter.source_type().to_owned();
    let source_instance_id = adapter.source_instance_id().to_owned();
    let adapter: Arc<dyn SourceAdapter> = Arc::new(adapter);
    let mut registry = SourceRegistry::new();
    registry.register(adapter).map_err(|error| error.to_string())?;

    SyncCoordinator::new(state.sync_store.clone())
        .sync_source(&registry, &source_type, &source_instance_id)
        .await
        .map_err(|error| format!("同步失败：{error}"))
}


#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WeFlowSyncResult {
    pub provider: ProviderInstance,
    pub report: SyncReport,
}

#[tauri::command]
pub async fn sync_weflow_provider(
    source_instance_id: String,
    api_token: String,
    state: State<'_, RuntimeState>,
) -> Result<WeFlowSyncResult, String> {
    const SOURCE_TYPE: &str = "weflow-cli";
    let store = ProviderInstanceStore::new(state.database_pool.clone());
    let mut instance = store.get(SOURCE_TYPE, &source_instance_id).await
        .map_err(|error| format!("读取 WeFlow 实例失败：{error}"))?;
    if !instance.enabled {
        return Err("该 WeFlow 实例已禁用。".to_owned());
    }
    let config: serde_json::Value = serde_json::from_str(&instance.config_json)
        .map_err(|error| format!("WeFlow 实例配置无效：{error}"))?;
    let endpoint = config.get("endpoint").and_then(serde_json::Value::as_str)
        .ok_or_else(|| "WeFlow 实例缺少 endpoint 配置。".to_owned())?;
    let account_id = config.get("account_id").and_then(serde_json::Value::as_str)
        .ok_or_else(|| "WeFlow 实例缺少 account_id 配置。".to_owned())?;

    let adapter = Arc::new(WeFlowHttpAdapter::new(endpoint, api_token, &instance.id, account_id)
        .map_err(|error| format!("WeFlow 连接配置无效：{error}"))?);
    let was_ready = instance.lifecycle_state == "ready";
    if instance.lifecycle_state == "starting" {
        return Err("该 WeFlow 实例正在同步，请稍后再试。".to_owned());
    }
    if !was_ready {
        instance = store.transition(SOURCE_TYPE, &instance.id, "starting", None).await
            .map_err(|error| format!("启动 WeFlow 同步失败：{error}"))?;
    }

    if let Err(error) = adapter.health_check().await {
        let state_name = if was_ready { "degraded" } else { "failed" };
        let message = error.to_string();
        let _ = store.transition(SOURCE_TYPE, &instance.id, state_name, Some(&message)).await;
        return Err(format!("WeFlow API 健康检查失败：{message}"));
    }

    let mut registry = SourceRegistry::new();
    let source: Arc<dyn SourceAdapter> = adapter;
    registry.register(source).map_err(|error| error.to_string())?;
    let report = match SyncCoordinator::new(state.sync_store.clone())
        .sync_source(&registry, SOURCE_TYPE, &instance.id).await {
        Ok(report) => report,
        Err(error) => {
            let state_name = if was_ready { "degraded" } else { "failed" };
            let message = error.to_string();
            let _ = store.transition(SOURCE_TYPE, &instance.id, state_name, Some(&message)).await;
            return Err(format!("WeFlow 同步失败：{message}"));
        }
    };

    let next_state = if report.accounts_failed > 0 { "degraded" } else { "ready" };
    if instance.lifecycle_state != next_state {
        let message = (report.accounts_failed > 0).then(|| format!("{} 个账号同步失败", report.accounts_failed));
        instance = store.transition(SOURCE_TYPE, &instance.id, next_state, message.as_deref()).await
            .map_err(|error| format!("更新 WeFlow 实例状态失败：{error}"))?;
    } else {
        instance = store.get(SOURCE_TYPE, &instance.id).await
            .map_err(|error| format!("读取 WeFlow 实例状态失败：{error}"))?;
    }
    Ok(WeFlowSyncResult { provider: instance, report })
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
    pub last_sync_at: Option<String>,
    pub last_sync_error: Option<String>,
}

#[tauri::command]
pub async fn list_accounts(state: State<'_, RuntimeState>) -> Result<Vec<AccountSummary>, String> {
    sqlx::query_as::<_, (String, String, String, String, Option<String>, String, String, Option<String>, Option<String>)>(
        "SELECT id, source_type, source_instance_id, source_account_id, display_name, status, sync_state, last_sync_at, last_sync_error FROM source_account ORDER BY created_at DESC"
    )
    .fetch_all(&state.database_pool)
    .await
    .map(|rows| rows.into_iter().map(|(id, source_type, source_instance_id, source_account_id, display_name, status, sync_state, last_sync_at, last_sync_error)| AccountSummary {
        id, source_type, source_instance_id, source_account_id, display_name, status, sync_state, last_sync_at, last_sync_error
    }).collect())
    .map_err(|error| format!("读取账号列表失败：{error}"))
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
    { "windows-x64" }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    { "macos-intel" }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    { "macos-arm64" }
    #[cfg(not(any(
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64")
    )))]
    { "any" }
}
