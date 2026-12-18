use std::sync::Arc;

use tauri::State;
use wxflow_core::{
    import_bundle::{ImportBundleAdapter, ImportBundleV1},
    source::SourceAdapter,
    source_registry::SourceRegistry,
    sync_coordinator::{SyncCoordinator, SyncReport},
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
    let adapter: Arc<dyn SourceAdapter> = Arc::new(adapter);
    let mut registry = SourceRegistry::new();
    registry.register(adapter).map_err(|error| error.to_string())?;

    SyncCoordinator::new(state.sync_store.clone())
        .sync_source(&registry, &source_type)
        .await
        .map_err(|error| format!("同步失败：{error}"))
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpConnectionInfo {
    pub endpoint: String,
    pub token: String,
}
