#[tauri::command]
pub fn get_service_status() -> wxflow_core::ServiceStatus {
    wxflow_core::service_status()
}
