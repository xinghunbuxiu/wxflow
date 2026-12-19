mod commands;
mod automation_readiness;
mod wechat_accessibility;
mod wechat_process_lock;
mod wechat_selector_profile;

use std::{
    fs,
    path::PathBuf,
    sync::Mutex,
};

use tauri::Manager;
use tokio::sync::oneshot;

pub struct RuntimeState {
    database_ready: bool,
    endpoint: String,
    token: String,
    shutdown: Mutex<Option<oneshot::Sender<()>>>,
    sync_store: wxflow_core::sync::SyncStore,
    database_pool: sqlx::SqlitePool,
    outbound_transports: wxflow_core::outbound::OutboundTransportRegistry,
    wechat_process_locks: wechat_process_lock::WeChatProcessLockRegistry,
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
        .plugin(tauri_plugin_notification::init())
        .invoke_handler(tauri::generate_handler![
            commands::get_service_status,
            commands::get_mcp_connection_info,
            commands::import_bundle,
            commands::list_accounts,
            commands::list_local_conversations,
            commands::get_engagement_delivery_readiness,
            commands::list_pending_delivery_holds,
            commands::reconcile_delivery_hold,
            commands::retry_reconciled_delivery_item,
            commands::get_wechat_automation_readiness,
            commands::inspect_wechat_accessibility_tree,
            commands::control_engagement_plan,
            commands::list_engagement_notifications,
            commands::mark_engagement_notification_read,
            commands::list_pending_engagement_plans,
            commands::get_engagement_plan_preview,
            commands::review_engagement_plan,
            commands::read_local_conversation_timeline,
            commands::open_local_wechat_attachment,
            commands::archive_source_account,
            commands::restore_source_account,
            commands::list_provider_instances,
            commands::create_provider_instance,
            commands::set_provider_instance_enabled,
            commands::get_host_platform,
            commands::discover_wechat_accounts,
            commands::run_wechat_doctor,
            commands::get_wechat_key_acquisition_readiness,
            commands::inspect_wechat_database,
            commands::read_wechat_database_messages,
            commands::get_wechat_media_account_metadata,
            commands::read_wechat_database_resources,
            commands::decode_wechat_image_dat,
            commands::link_wechat_resources_to_messages,
            commands::import_native_wechat_messages,
            commands::import_native_wechat_contacts,
            commands::persist_wechat_message_resources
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
            let sync_store = wxflow_core::sync::SyncStore::new(database.pool());
            let (address, shutdown) = tauri::async_runtime::block_on(
                wxflow_mcp::start(database.pool(), sync_store.clone(), token.clone()),
            )
            .map_err(|error| std::io::Error::other(error.to_string()))?;

            app.manage(RuntimeState {
                database_ready: true,
                endpoint: format!("http://{address}/mcp"),
                token,
                shutdown: Mutex::new(Some(shutdown)),
                sync_store,
                database_pool: database.pool(),
                outbound_transports: wxflow_core::outbound::OutboundTransportRegistry::new(),
                wechat_process_locks: wechat_process_lock::WeChatProcessLockRegistry::new(),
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
