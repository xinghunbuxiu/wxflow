use tauri::{AppHandle, Manager};

use wxflow_core::analysis_config::{
    load_settings, payload_from_settings, save_settings, AnalysisTaskSettings,
    AnalysisTaskSettingsPayload,
};

#[tauri::command]
pub fn get_analysis_task_settings(app: AppHandle) -> Result<AnalysisTaskSettingsPayload, String> {
    let app_data_dir = app
        .path()
        .app_data_dir()
        .map_err(|error| format!("无法定位 wxflow 应用数据目录：{error}"))?;
    load_settings(&app_data_dir).map(payload_from_settings)
}

#[tauri::command]
pub fn save_analysis_task_settings(
    app: AppHandle,
    settings: AnalysisTaskSettings,
) -> Result<AnalysisTaskSettingsPayload, String> {
    let app_data_dir = app
        .path()
        .app_data_dir()
        .map_err(|error| format!("无法定位 wxflow 应用数据目录：{error}"))?;
    save_settings(&app_data_dir, settings).map(payload_from_settings)
}
