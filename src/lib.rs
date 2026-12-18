mod commands;
mod provider_process;
mod provider_runtime;

use std::{
    fs,
    path::PathBuf,
    sync::Mutex,
};

use tauri::Manager;
use tokio::sync::oneshot;
use wxflow_core::{provider_instance::ProviderInstanceStore, provider_runtime::ProviderRuntimeManager};

pub struct RuntimeState {
    database_ready: bool,
    endpoint: String,
    token: String,
    shutdown: Mutex<Option<oneshot::Sender<()>>>,
    sync_store: wxflow_core::sync::SyncStore,
    database_pool: sqlx::SqlitePool,
    provider_runtime: ProviderRuntimeManager,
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
        let token = fs::read_to_string(token_path)?;
        let token = token.trim();
        if token.len() >= 32 {
            return Ok(token.to_string());
        }
        return Err("existing MCP token is invalid; remove mcp.token to regenerate it".into());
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
            commands::get_mcp_connection_info,
            commands::import_bundle,
            commands::list_accounts,
            commands::list_provider_instances,
            commands::create_provider_instance,
            commands::set_provider_instance_enabled,
            commands::start_provider_instance,
            commands::stop_provider_instance
        ])
        .setup(|app| {
            let app_data_dir = app.path().app_data_dir()?;
            fs::create_dir_all(&app_data_dir)?;

            let database_path = app_data_dir.join("wxflow.sqlite3");
            let database = tauri::async_runtime::block_on(
                wxflow_core::LocalDatabase::connect(&database_path),
            )
            .map_err(|error| std::io::Error::other(error.to_string()))?;

            let token = load_or_create_token(&app_data_dir)?;
            let (address, shutdown) = tauri::async_runtime::block_on(
                wxflow_mcp::start(database.pool(), token.clone()),
            )
            .map_err(|error| std::io::Error::other(error.to_string()))?;

            let provider_runtime = ProviderRuntimeManager::new(ProviderInstanceStore::new(database.pool()));
            #[cfg(target_os = "windows")]
            tauri::async_runtime::block_on(provider_runtime.register(
                "wxauto", std::sync::Arc::new(provider_runtime::WxautoSidecarRuntime::new(app.handle().clone()))
            ));

            app.manage(RuntimeState {
                database_ready: true,
                endpoint: format!("http://{address}/mcp"),
                token,
                shutdown: Mutex::new(Some(shutdown)),
                sync_store: wxflow_core::sync::SyncStore::new(database.pool()),
                database_pool: database.pool(),
                provider_runtime,
            });

            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building wxflow desktop application");

    app.run(|handle, event| {
        if let tauri::RunEvent::Exit = event {
            if let Some(state) = handle.try_state::<RuntimeState>() {
                if let Ok(mut guard) = state.shutdown.lock() {
                    if let Some(shutdown) = guard.take() {
                        let _ = shutdown.send(());
                    }
                }
            }
        }
    });
}
