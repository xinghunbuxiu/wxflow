use tauri::State;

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

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpConnectionInfo {
    pub endpoint: String,
    pub token: String,
}
