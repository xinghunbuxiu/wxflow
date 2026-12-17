mod commands;

use std::{
    fs,
    path::PathBuf,
    sync::Mutex,
};

use tauri::{Manager, path::BaseDirectory};
use tokio::sync::oneshot;

pub struct RuntimeState {
    database_ready: bool,
    endpoint: String,
    token: String,
    shutdown: Mutex<Option<oneshot::Sender<()>>>,
}

impl RuntimeState {
    fn status(&self) -> wxflow_core::status::RuntimeStatus {
        wxflow_core::status::RuntimeStatus::new(
            self.database_ready,
            Some(self.endpoint.clone()),
        )
    }
}

fn load_or_create_token(app_data_dir: &PathBuf) -> Result<String, Box<dyn std::error::Error>> {
    let token_path = app_data_dir.join("mcp.token");
    if token_path.exists() {
        return Ok(fs::read_to_string(token_path)?.trim().to_string());
    }

    let token = uuid::Uuid::new_v4().to_string() + &uuid::Uuid::new_v4().simple().to_string();
    fs::write(&token_path, &token)?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600))?;
    }

    Ok(token)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            commands::get_service_status,
            commands::get_mcp_connection_info
        ])
        .setup(|app| {
            let app_data_dir = app.path().app_data_dir()?;
            fs::create_dir_all(&app_data_dir)?;

            let database_path = app_data_dir.join("wxflow.sqlite3");
            let database = tauri::async_runtime::block_on(
                wxflow_core::LocalDatabase::connect(&database_path),
            )?;

            let token = load_or_create_token(&app_data_dir)?;
            let (address, shutdown) = tauri::async_runtime::block_on(
                wxflow_mcp::start(database.pool(), token.clone()),
            )?;

            app.manage(RuntimeState {
                database_ready: database.ping().await.is_ok(),
                endpoint: format!("http://{address}/mcp"),
                token,
                shutdown: Mutex::new(Some(shutdown)),
            });

            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building wxflow desktop application");

    app.run(|_handle, event| {
        if let tauri::RunEvent::Exit = event {
            if let Some(state) = _handle.try_state::<RuntimeState>() {
                if let Ok(mut guard) = state.shutdown.lock() {
                    if let Some(shutdown) = guard.take() {
                        let _ = shutdown.send(());
                    }
                }
            }
        }
    });
}
