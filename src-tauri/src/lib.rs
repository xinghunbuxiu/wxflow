mod commands;
mod analysis_skills;
mod automation_readiness;
mod wechat_accessibility;
mod wechat_key_store;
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

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct KeyHelperResponse {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    key_candidate: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    elapsed_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    target_module: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    target_address: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    target_kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

impl KeyHelperResponse {
    fn failure(pid: Option<u32>, code: &str, message: String) -> Self {
        Self {
            ok: false,
            pid,
            key_candidate: None,
            elapsed_ms: None,
            target_module: None,
            target_address: None,
            target_kind: None,
            error_code: Some(code.to_owned()),
            error: Some(message),
        }
    }
}

fn parse_key_helper_args(args: &[String]) -> Result<(u32, u64, bool), String> {
    let mut pid = None;
    let mut timeout_seconds = None;
    let mut ready_signal = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--pid" => {
                index += 1;
                let value = args.get(index).ok_or("--pid 缺少参数")?;
                pid = Some(value.parse::<u32>().map_err(|_| format!("无效的 PID：{value}"))?);
            }
            "--timeout" => {
                index += 1;
                let value = args.get(index).ok_or("--timeout 缺少参数")?;
                timeout_seconds = Some(
                    value
                        .parse::<u64>()
                        .map_err(|_| format!("无效的超时秒数：{value}"))?,
                );
            }
            "--ready-signal" => ready_signal = true,
            other => return Err(format!("未知参数：{other}")),
        }
        index += 1;
    }
    let pid = pid.ok_or("必须提供 --pid")?;
    let timeout_seconds = timeout_seconds.ok_or("必须提供 --timeout")?;
    if pid == 0 || timeout_seconds == 0 || timeout_seconds > 900 {
        return Err("PID 必须大于 0，超时秒数必须在 1 到 900 之间".to_owned());
    }
    Ok((pid, timeout_seconds, ready_signal))
}

/// Runs the elevated key-capture helper mode and writes one JSON object to
/// stdout. The helper intentionally exits with status 0 even on capture errors,
/// so the invoking AppleScript `do shell script` call returns our structured
/// error instead of replacing it with a generic shell failure.
pub fn run_key_helper_cli(args: &[String]) -> i32 {
    let (pid, timeout_seconds, ready_signal) = match parse_key_helper_args(args) {
        Ok(parsed) => parsed,
        Err(message) => {
            let response = KeyHelperResponse::failure(None, "invalid_request", message);
            println!("{}", serde_json::to_string(&response).unwrap_or_else(|_| {
                "{\"ok\":false,\"errorCode\":\"internal_error\",\"error\":\"无法序列化助手结果\"}"
                    .to_owned()
            }));
            return 0;
        }
    };
    let response = match wxflow_core::wechat_macos_capture::capture_database_key_with_ready(
        pid,
        std::time::Duration::from_secs(timeout_seconds),
        || {
            if ready_signal {
                eprintln!("WXFLOW_HELPER_READY");
            }
        },
    ) {
        Ok(captured) => KeyHelperResponse {
            ok: true,
            pid: Some(captured.pid),
            key_candidate: Some(captured.expose_hex().to_owned()),
            elapsed_ms: Some(u64::try_from(captured.elapsed.as_millis()).unwrap_or(u64::MAX)),
            target_module: Some(captured.target_module.clone()),
            target_address: Some(format!("{:#x}", captured.target_address)),
            target_kind: Some(captured.target_kind.to_owned()),
            error_code: None,
            error: None,
        },
        Err(error) => KeyHelperResponse::failure(Some(pid), error.kind.code(), error.message),
    };
    let line = serde_json::to_string(&response).unwrap_or_else(|_| {
        "{\"ok\":false,\"errorCode\":\"internal_error\",\"error\":\"无法序列化助手结果\"}".to_owned()
    });
    println!("{line}");
    0
}

#[cfg(test)]
mod key_helper_arg_tests {
    use super::parse_key_helper_args;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn ready_signal_is_opt_in() {
        assert_eq!(
            parse_key_helper_args(&args(&["--pid", "42", "--timeout", "30"])),
            Ok((42, 30, false))
        );
    }

    #[test]
    fn ready_signal_flag_is_parsed() {
        assert_eq!(
            parse_key_helper_args(&args(&[
                "--ready-signal",
                "--pid",
                "42",
                "--timeout",
                "30",
            ])),
            Ok((42, 30, true))
        );
    }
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
            commands::list_tracking_targets,
            commands::save_tracking_selection,
            commands::list_tracking_records,
            commands::get_workspace_overview,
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
            commands::list_engagement_task_items,
            commands::get_engagement_plan_preview,
            commands::review_engagement_plan,
            commands::read_local_conversation_timeline,
            commands::get_customer_analysis_workspace,
            commands::get_or_create_daily_report,
            commands::save_daily_report_draft,
            commands::publish_daily_report,
            commands::get_report_notification_settings,
            commands::save_report_notification_settings,
            commands::test_report_notification,
            commands::review_customer_insight_candidate,
            commands::review_group_insight_candidate,
            commands::list_customer_tasks,
            commands::update_customer_task,
            commands::open_local_wechat_attachment,
            commands::archive_source_account,
            commands::restore_source_account,
            commands::list_provider_instances,
            commands::create_provider_instance,
            commands::set_provider_instance_enabled,
            commands::get_host_platform,
            analysis_skills::get_analysis_skill_settings,
            analysis_skills::save_analysis_skill_settings,
            commands::discover_wechat_accounts,
            commands::run_wechat_doctor,
            commands::get_wechat_key_acquisition_readiness,
            commands::load_saved_wechat_database_keys,
            commands::capture_wechat_database_key,
            commands::capture_wechat_database_key_via_clone,
            commands::inspect_wechat_database,
            commands::read_wechat_database_messages,
            commands::get_wechat_media_account_metadata,
            commands::read_wechat_database_resources,
            commands::decode_wechat_image_dat,
            commands::link_wechat_resources_to_messages,
            commands::import_native_wechat_messages,
            commands::native_wechat_contact_profiles_need_sync,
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
