use std::{net::SocketAddr, path::PathBuf, sync::Arc};

use axum::{
    extract::State,
    http::{header::AUTHORIZATION, Request, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use rmcp::{
    handler::server::wrapper::Parameters,
    schemars, tool, tool_router,
    transport::streamable_http_server::{
        session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService,
    },
};
use sqlx::SqlitePool;
use subtle::ConstantTimeEq;
use tokio::{net::TcpListener, sync::oneshot};
use wxflow_core::{customer::CustomerStore, sync::SyncStore};

#[derive(Clone)]
struct WxflowMcp {
    pool: SqlitePool,
    sync_store: SyncStore,
    app_data_dir: PathBuf,
}

impl WxflowMcp {
    fn new(pool: SqlitePool, sync_store: SyncStore, app_data_dir: PathBuf) -> Self {
        Self {
            pool,
            sync_store,
            app_data_dir,
        }
    }
}

#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct AccountListArgs {
    /// Maximum number of accounts to return (1-100).
    limit: Option<i64>,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct AccountIdArgs {
    account_id: String,
}

#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct AnalysisTaskConfigArgs {
    /// Optional local wxflow account ID. When supplied, tracked targets are limited to that account.
    account_id: Option<String>,
}

#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct ScopedListArgs {
    /// Optional local wxflow account ID. Omit to list across local accounts.
    account_id: Option<String>,
    /// Maximum number of records to return (1-200).
    limit: Option<i64>,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct WeChatExecutionTargetsArgs {
    /// Optional local wxflow account ID.
    account_id: Option<String>,
    /// Optional local conversation ID for resolving one exact target.
    conversation_id: Option<String>,
    /// Defaults to true. Set false only when configuring a new tracking target.
    tracked_only: Option<bool>,
    /// Maximum number of targets to return (1-500).
    limit: Option<i64>,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct MessageListArgs {
    /// Local wxflow conversation ID.
    conversation_id: String,
    /// Maximum number of messages to return (1-200).
    limit: Option<i64>,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct MessageResourceArgs {
    /// Stable local wxflow message ID.
    message_id: String,
    /// Maximum number of attachment records to return (1-100).
    limit: Option<i64>,
}

#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct MessageSearchArgs {
    /// Text to search for in locally stored message bodies.
    query: String,
    /// Optional local wxflow account ID. Omit to search across all accounts.
    account_id: Option<String>,
    /// Maximum number of matches to return (1-100).
    limit: Option<i64>,
}

#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct ContactProfileArgs {
    /// Stable local wxflow contact ID.
    contact_id: String,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct RecordCustomerFactArgs {
    /// Stable local wxflow contact ID.
    contact_id: String,
    /// Normalized fact key.
    fact_key: String,
    /// Fact value.
    fact_value: String,
    /// explicit, observed, or inferred.
    evidence_kind: String,
    /// Local wxflow message IDs supporting this fact.
    evidence_message_ids: Vec<String>,
    /// Confidence from 0.0 to 1.0.
    confidence: f64,
}

#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct ProposeCustomerInsightArgs {
    /// Stable local wxflow contact ID.
    contact_id: String,
    /// need, purchase_intent, budget, objection, commitment, or followup.
    candidate_type: String,
    /// Concise hypothesis grounded in the cited messages; never phrase an inference as a customer quote.
    description: String,
    /// Confidence from 0.0 to 1.0.
    confidence: f64,
    /// Primary supporting message IDs from this contact's direct conversation.
    evidence_message_ids: Vec<String>,
    /// Optional messages that contradict or qualify the hypothesis.
    contradicting_evidence_message_ids: Option<Vec<String>>,
    /// Optional messages that provide context but do not directly support the hypothesis.
    context_evidence_message_ids: Option<Vec<String>>,
    /// Optional local conversation ID; if supplied it must be in the contact's account.
    conversation_id: Option<String>,
    /// Optional analysis run that produced this candidate.
    analysis_run_id: Option<String>,
}

#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct ProposeCustomerInsightsArgs {
    /// 1-30 candidate hypotheses to persist for this contact.
    candidates: Vec<ProposeCustomerInsightArgs>,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct ListCustomerInsightCandidatesArgs {
    contact_id: String,
    /// Optional pending, accepted, rejected, or deferred filter.
    review_status: Option<String>,
    /// Maximum number of candidates (1-100).
    limit: Option<i64>,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct CustomerInsightCandidateIdArgs {
    candidate_id: String,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct AddCustomerInsightEvidenceArgs {
    /// Existing candidate ID.
    candidate_id: String,
    /// Message IDs to append as evidence.
    message_ids: Vec<String>,
    /// supporting, contradicting, or context.
    evidence_role: String,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct AddCustomerFactEvidenceArgs {
    /// Stable local wxflow fact ID.
    fact_id: String,
    /// Local wxflow message ID authored by the fact's contact.
    message_id: String,
    /// supports or contradicts.
    evidence_role: String,
}

#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct ReviewCustomerFactArgs {
    fact_id: String,
    review_state: String,
    lifecycle_state: String,
    corrected_value: Option<String>,
    note: Option<String>,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct SupersedeCustomerFactArgs {
    old_fact_id: String,
    new_fact_id: String,
    note: Option<String>,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct CreateCustomerEventArgs {
    contact_id: String,
    event_type: String,
    description: String,
    occurred_at: String,
    evidence_message_ids: Vec<String>,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct CreateFollowupTaskArgs {
    analysis_run_id: String,
    contact_id: String,
    related_conversation_id: Option<String>,
    related_event_id: Option<String>,
    title: String,
    rationale: String,
    suggested_action: String,
    due_at: Option<String>,
    evidence_message_ids: Vec<String>,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct UpdateFollowupTaskArgs {
    task_id: String,
    status: String,
    due_at: Option<String>,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct EngagementPlanItemInput {
    analysis_run_id: String,
    contact_id: String,
    conversation_id: String,
    message_text: String,
    rationale: String,
    scheduled_at: Option<String>,
    evidence_message_ids: Vec<String>,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct CreateEngagementPlanArgs {
    account_id: String,
    title: String,
    objective: String,
    rationale: String,
    max_per_day: i64,
    max_per_hour: i64,
    quiet_hours_start: Option<String>,
    quiet_hours_end: Option<String>,
    quiet_hours_timezone: Option<String>,
    items: Vec<EngagementPlanItemInput>,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct EngagementPlanIdArgs {
    plan_id: String,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct ListEngagementPlansArgs {
    account_id: Option<String>,
    status: Option<String>,
    limit: Option<i64>,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct ListEngagementNotificationsArgs {
    limit: Option<i64>,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct MarkEngagementNotificationReadArgs {
    notification_id: String,
}

#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct SaveConversationSummaryArgs {
    analysis_run_id: String,
    conversation_id: String,
    summary_text: String,
    time_range_start: Option<String>,
    time_range_end: Option<String>,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct SaveDailyAnalysisReportArgs {
    /// Local wxflow account ID covered by this report.
    account_id: String,
    /// Local calendar date in YYYY-MM-DD form.
    report_date: String,
    /// Human-readable report title.
    title: String,
    /// Complete consolidated report in Markdown. This is the one document the user edits and publishes.
    content_markdown: String,
    /// Customer insight candidate IDs included in the report snapshot.
    customer_insight_candidate_ids: Vec<String>,
    /// Group insight candidate IDs included in the report snapshot.
    group_insight_candidate_ids: Vec<String>,
    /// Pending engagement plan IDs included in the report snapshot.
    engagement_plan_ids: Vec<String>,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct ContactIdArgs {
    contact_id: String,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct ConversationIdArgs {
    conversation_id: String,
}

#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct CustomerAnalysisContextArgs {
    analysis_run_id: String,
    contact_id: String,
    conversation_id: Option<String>,
    message_limit: Option<i64>,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct GroupAnalysisContextArgs {
    analysis_run_id: String,
    conversation_id: String,
    message_limit: Option<i64>,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct ProposeGroupInsightArgs {
    conversation_id: String,
    /// active_member, topic, unanswered_question, opportunity, risk, or reply_suggestion.
    candidate_type: String,
    /// Concise observation or reply draft grounded in the cited group messages.
    description: String,
    /// Confidence from 0.0 to 1.0.
    confidence: f64,
    evidence_message_ids: Vec<String>,
    contradicting_evidence_message_ids: Option<Vec<String>>,
    context_evidence_message_ids: Option<Vec<String>>,
    /// Optional conversation-scoped analysis run that produced this candidate.
    analysis_run_id: Option<String>,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct ProposeGroupInsightsArgs {
    candidates: Vec<ProposeGroupInsightArgs>,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct StartCustomerAnalysisRunArgs {
    scope_type: String,
    scope_id: String,
    analysis_type: String,
    model_provider: Option<String>,
    model_name: Option<String>,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct FinishCustomerAnalysisRunArgs {
    analysis_run_id: String,
    status: String,
    error_summary: Option<String>,
}

#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct FactIdArgs {
    fact_id: String,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct EventIdArgs {
    event_id: String,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct TaskIdArgs {
    task_id: String,
}
#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct UpdateCustomerEventArgs {
    event_id: String,
    status: String,
}

fn is_report_date(value: &str) -> bool {
    value.len() == 10
        && value.as_bytes()[4] == b'-'
        && value.as_bytes()[7] == b'-'
        && value
            .chars()
            .enumerate()
            .all(|(index, ch)| index == 4 || index == 7 || ch.is_ascii_digit())
}

async fn send_report_webhook(
    pool: &SqlitePool,
    delivery_id: &str,
    account_id: &str,
    title: &str,
    summary: &str,
    content: &str,
) -> Result<(), String> {
    let setting = sqlx::query_as::<_, (i64, String, String, i64)>(
        "SELECT enabled,channel,webhook_url,include_content FROM report_notification_setting WHERE account_id=?",
    ).bind(account_id).fetch_optional(pool).await.map_err(|error| error.to_string())?;
    let Some((enabled, channel, webhook_url, include_content)) = setting else {
        return Ok(());
    };
    if enabled != 1 || webhook_url.trim().is_empty() {
        return Ok(());
    }
    let text = if include_content == 1 {
        format!("{summary}\n\n{content}")
    } else {
        summary.to_owned()
    };
    let payload = match channel.as_str() {
        "feishu" => {
            serde_json::json!({"msg_type":"text","content":{"text":format!("{title}\n{text}")}})
        }
        "dingtalk" | "wecom" => {
            serde_json::json!({"msgtype":"text","text":{"content":format!("{title}\n{text}")}})
        }
        _ => serde_json::json!({"event":"ready_for_review","title":title,"summary":text}),
    };
    let outcome = match reqwest::Client::new()
        .post(webhook_url.trim())
        .json(&payload)
        .send()
        .await
    {
        Ok(response) if response.status().is_success() => Ok(()),
        Ok(response) => Err(format!("webhook returned HTTP {}", response.status())),
        Err(error) => Err(error.to_string()),
    };
    match &outcome {
        Ok(()) => {
            sqlx::query("UPDATE report_notification_delivery SET status='sent',attempt_count=attempt_count+1,last_error=NULL,sent_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=?")
                .bind(delivery_id).execute(pool).await.map_err(|error| error.to_string())?;
        }
        Err(message) => {
            sqlx::query("UPDATE report_notification_delivery SET status='failed',attempt_count=attempt_count+1,last_error=?,updated_at=CURRENT_TIMESTAMP WHERE id=?")
                .bind(message).bind(delivery_id).execute(pool).await.map_err(|error| error.to_string())?;
        }
    }
    outcome
}

#[tool_router(server_handler)]
impl WxflowMcp {
    #[tool(
        description = "Return the local wxflow service status. No conversation content is returned."
    )]
    async fn get_service_status(&self) -> String {
        "wxflow local runtime is online; data remains on this device".to_string()
    }

    #[tool(
        description = "Read the user's external-AI work configuration before running analysis: enabled diagnoses, message window, preferred schedule, explicitly tracked customers/groups, task outputs, and writing rules for reply drafts. This is the source of truth for what the AI should analyse. wxflow itself does not run a model, approve strategies, operate WeChat, or send messages."
    )]
    async fn get_analysis_task_config(
        &self,
        Parameters(args): Parameters<AnalysisTaskConfigArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        let account_id = args
            .account_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let settings =
            wxflow_core::analysis_config::load_settings(&self.app_data_dir).map_err(|error| {
                rmcp::ErrorData::internal_error(
                    format!("failed to read local analysis task settings: {error}"),
                    None,
                )
            })?;
        let payload = wxflow_core::analysis_config::payload_from_settings(settings);
        let enabled_task_ids: std::collections::HashSet<&str> = payload
            .enabled_task_ids
            .iter()
            .map(String::as_str)
            .collect();
        let enabled_rule_ids: std::collections::HashSet<&str> = payload
            .enabled_rule_ids
            .iter()
            .map(String::as_str)
            .collect();
        let enabled_tasks: Vec<_> = payload
            .analysis_tasks
            .into_iter()
            .filter(|task| enabled_task_ids.contains(task.id))
            .collect();
        let writing_rules: Vec<_> = payload
            .writing_rules
            .into_iter()
            .filter(|rule| enabled_rule_ids.contains(rule.id.as_str()))
            .collect();
        let tracked_targets = wxflow_core::wechat_execution::list_execution_targets(
            &self.pool, account_id, None, true, 500,
        )
        .await
        .map_err(db_error)?;
        let customer_count = tracked_targets
            .iter()
            .filter(|target| target.conversation_type == "direct")
            .count();
        let group_count = tracked_targets
            .iter()
            .filter(|target| target.conversation_type == "group")
            .count();
        let message_window = match payload.analysis_window.as_str() {
            "last_24_hours" => "Only changes and messages from the last 24 hours.",
            "last_7_days" => "Only changes and messages from the last 7 days.",
            _ => "Changes and messages since the last successful analysis; use the bounded MCP context on the first run.",
        };

        Ok(serde_json::json!({
            "executionOwner":"external_ai_client",
            "wxflowRunsModel":false,
            "scope":{
                "accountId":account_id,
                "trackedOnly":true,
                "customerCount":customer_count,
                "groupCount":group_count,
                "targets":tracked_targets
            },
            "schedule":{
                "preferredLocalTime":payload.preferred_run_time,
                "advisoryOnly":true,
                "instruction":"An external scheduler may use this preference. If the user asks to run now, do not wait for this time."
            },
            "messageWindow":{
                "id":payload.analysis_window,
                "instruction":message_window
            },
            "enabledDiagnoses":enabled_tasks,
            "taskAssignment":{
                "customerFollowup":"Create a follow-up task only when message evidence supports a concrete next action; check open tasks first to avoid duplicates.",
                "contactStrategy":"Create a pending engagement plan only when contact is needed. It requires human approval and must not be approved or sent by the AI.",
                "dailyReport":"Save one complete draft report after all tracked targets are processed. Do not publish it."
            },
            "writingRules":{
                "appliesOnlyTo":"reply_and_engagement_drafts",
                "mustNotInfluenceDiagnosis":true,
                "rules":writing_rules
            },
            "boundaries":[
                "Analyse only targets returned in scope.targets.",
                "Every diagnosis must cite message IDs returned by wxflow MCP.",
                "Do not infer a personal customer profile from group messages.",
                "Do not approve reports, insights, strategies, or delivery.",
                "Do not operate the WeChat UI or send messages."
            ]
        })
        .to_string())
    }

    #[tool(
        description = "Return the executable work plan for the connected external AI. Each enabled user task is paired only with currently tracked targets of the configured type and includes machine-readable output, evidence, approval and sending constraints."
    )]
    async fn get_analysis_work_plan(
        &self,
        Parameters(args): Parameters<AnalysisTaskConfigArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        let account_id = args
            .account_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let settings = wxflow_core::analysis_config::load_settings(&self.app_data_dir)
            .map_err(|error| rmcp::ErrorData::internal_error(error, None))?;
        let targets = wxflow_core::wechat_execution::list_execution_targets(
            &self.pool, account_id, None, true, 500,
        )
        .await
        .map_err(db_error)?;
        let jobs = settings
            .tasks
            .iter()
            .filter(|task| task.enabled)
            .map(|task| {
                let task_targets = targets
                    .iter()
                    .filter(|target| target.conversation_type == task.target_kind)
                    .collect::<Vec<_>>();
                serde_json::json!({
                    "task":task,
                    "targets":task_targets,
                    "executionContract":{
                        "trackedTargetsOnly":true,
                        "allowedOutputs":task.outputs,
                        "evidenceMessageIdsRequired":true,
                        "deduplicateOpenTasks":true,
                        "approvalMode":"daily_report_once",
                        "sendingOwner":"wxflow_local_transport",
                        "aiMayOperateWechat":false,
                        "aiMayApproveOrPublish":false
                    }
                })
            })
            .collect::<Vec<_>>();
        Ok(serde_json::json!({
            "accountId":account_id,
            "jobs":jobs,
            "instruction":"Start one analysis run per task and target using the task id as analysis_type. Only create outputs listed by that task. Save one daily report draft after all jobs finish."
        }).to_string())
    }

    #[tool(
        description = "List configured local source provider instances and their lifecycle states. Never returns provider configuration or credentials. Does not start or stop providers."
    )]
    async fn list_provider_instances(&self) -> Result<String, rmcp::ErrorData> {
        let rows = sqlx::query_as::<_, (String, String, String, String, i64, Option<String>, String, String, Option<String>)>(
            "SELECT id, source_type, display_name, platform, enabled, last_error, lifecycle_state, created_at, updated_at FROM source_instance ORDER BY created_at DESC"
        )
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;

        let items: Vec<serde_json::Value> = rows
            .into_iter()
            .map(
                |(
                    id,
                    source_type,
                    display_name,
                    platform,
                    enabled,
                    last_error,
                    lifecycle_state,
                    created_at,
                    updated_at,
                )| {
                    serde_json::json!({
                        "id": id,
                        "sourceType": source_type,
                        "displayName": display_name,
                        "platform": platform,
                        "enabled": enabled != 0,
                        "lifecycleState": lifecycle_state,
                        "lastError": last_error,
                        "createdAt": created_at,
                        "updatedAt": updated_at
                    })
                },
            )
            .collect();

        serde_json::to_string(&items).map_err(json_error)
    }

    #[tool(
        description = "List locally configured WeChat source accounts. Returns an empty list until a source adapter is connected."
    )]
    async fn list_accounts(
        &self,
        Parameters(args): Parameters<AccountListArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        let limit = args.limit.unwrap_or(50).clamp(1, 100);
        let rows = sqlx::query_as::<_, (String, String, String, String, Option<String>, String, String, Option<String>, Option<String>, Option<String>, Option<String>)>(
            "SELECT id, source_type, source_instance_id, source_account_id, display_name, status, sync_state, sync_stage, last_sync_at, last_sync_error, archived_at FROM source_account ORDER BY created_at DESC LIMIT ?",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(|error| rmcp::ErrorData::internal_error(
            format!("local database query failed: {error}"),
            None,
        ))?;

        let accounts: Vec<serde_json::Value> = rows
            .into_iter()
            .map(
                |(
                    id,
                    source_type,
                    source_instance_id,
                    source_account_id,
                    display_name,
                    status,
                    sync_state,
                    sync_stage,
                    last_sync_at,
                    last_sync_error,
                    archived_at,
                )| {
                    serde_json::json!({
                        "id": id,
                        "sourceType": source_type,
                        "sourceInstanceId": source_instance_id,
                        "sourceAccountId": source_account_id,
                        "displayName": display_name,
                        "status": status,
                        "syncState": sync_state,
                        "syncStage": sync_stage,
                        "lastSyncAt": last_sync_at,
                        "lastSyncError": last_sync_error,
                        "archivedAt": archived_at
                    })
                },
            )
            .collect();

        serde_json::to_string(&accounts).map_err(|error| {
            rmcp::ErrorData::internal_error(
                format!("failed to serialize account list: {error}"),
                None,
            )
        })
    }

    #[tool(
        description = "Archive a local source account without deleting its messages, contacts, customer facts, events, tasks or evidence. Archived accounts cannot be synchronized until restored."
    )]
    async fn archive_account(
        &self,
        Parameters(args): Parameters<AccountIdArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        self.sync_store
            .archive_account(&args.account_id)
            .await
            .map_err(|e| rmcp::ErrorData::invalid_params(e.to_string(), None))?;
        Ok(
            serde_json::json!({"accountId":args.account_id,"archived":true,"dataDeleted":false})
                .to_string(),
        )
    }

    #[tool(
        description = "Restore an archived local source account. Its retained conversations, messages and customer history become available for synchronization again."
    )]
    async fn restore_account(
        &self,
        Parameters(args): Parameters<AccountIdArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        self.sync_store
            .restore_account(&args.account_id)
            .await
            .map_err(|e| rmcp::ErrorData::invalid_params(e.to_string(), None))?;
        Ok(serde_json::json!({"accountId":args.account_id,"archived":false,"historyPreserved":true}).to_string())
    }

    #[tool(
        description = "List contacts already stored in the local wxflow database. Does not access the network."
    )]
    async fn list_contacts(
        &self,
        Parameters(args): Parameters<ScopedListArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        let limit = args.limit.unwrap_or(100).clamp(1, 200);
        let rows = sqlx::query_as::<
            _,
            (
                String,
                String,
                String,
                String,
                Option<String>,
                String,
                Option<String>,
            ),
        >(
            "SELECT c.id,c.account_id,c.source_contact_id,c.display_name,c.remark,c.contact_type,
                    (SELECT NULLIF(TRIM(json_extract(o.metadata_json,'$.alias')),'')
                       FROM contact_source_observation o WHERE o.contact_id=c.id
                      ORDER BY o.observed_at DESC,o.id DESC LIMIT 1)
               FROM contact c WHERE (? IS NULL OR c.account_id=?)
              ORDER BY c.account_id,c.display_name COLLATE NOCASE LIMIT ?",
        )
        .bind(&args.account_id)
        .bind(&args.account_id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        let items:Vec<serde_json::Value>=rows.into_iter().map(|(id,account_id,source_contact_id,display_name,remark,contact_type,wechat_id)|serde_json::json!({
            "id":id,"accountId":account_id,"sourceContactId":source_contact_id,"wechatId":wechat_id,
            "displayName":display_name,"remark":remark,"contactType":contact_type
        })).collect();
        serde_json::to_string(&items).map_err(json_error)
    }

    #[tool(
        description = "List conversations already stored in the local wxflow database. Does not access the network."
    )]
    async fn list_conversations(
        &self,
        Parameters(args): Parameters<ScopedListArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        let limit = args.limit.unwrap_or(100).clamp(1, 200);
        let rows=sqlx::query_as::<_,(String,String,String,Option<String>,String,Option<String>,Option<String>,i64)>(
            "SELECT v.id,v.account_id,v.source_conversation_id,v.title,v.conversation_type,v.last_message_at,
                    (SELECT NULLIF(TRIM(json_extract(o.metadata_json,'$.alias')),'')
                       FROM contact c JOIN contact_source_observation o ON o.contact_id=c.id
                      WHERE c.account_id=v.account_id AND c.source_contact_id=v.source_conversation_id
                      ORDER BY o.observed_at DESC,o.id DESC LIMIT 1),
                    CASE WHEN t.enabled=1 THEN 1 ELSE 0 END
               FROM conversation v LEFT JOIN tracked_conversation t ON t.conversation_id=v.id
              WHERE (? IS NULL OR v.account_id=?) ORDER BY v.account_id,v.last_message_at DESC LIMIT ?")
            .bind(&args.account_id).bind(&args.account_id).bind(limit).fetch_all(&self.pool).await.map_err(db_error)?;
        let items:Vec<serde_json::Value>=rows.into_iter().map(|(id,account_id,source_conversation_id,title,conversation_type,last_message_at,wechat_id,tracked)|serde_json::json!({
            "id":id,"accountId":account_id,"sourceConversationId":source_conversation_id,"title":title,
            "conversationType":conversation_type,"wechatId":wechat_id,"tracked":tracked!=0,"lastMessageAt":last_message_at
        })).collect();
        serde_json::to_string(&items).map_err(json_error)
    }

    #[tool(
        description = "Return the deterministic WeChat page workflow and exact execution targets available to the connected AI. Direct chats use the complete public WeChat ID; groups use the complete group name. The AI may create an approval plan but must never drive the WeChat window, use fuzzy matching, approve its own plan, retry an uncertain submission, or claim that a configured target has been sent."
    )]
    async fn get_wechat_execution_workflow(
        &self,
        Parameters(args): Parameters<WeChatExecutionTargetsArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        let account_id = args
            .account_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let conversation_id = args
            .conversation_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let tracked_only = args.tracked_only.unwrap_or(true);
        let limit = args.limit.unwrap_or(200).clamp(1, 500);
        let targets = wxflow_core::wechat_execution::list_execution_targets(
            &self.pool,
            account_id,
            conversation_id,
            tracked_only,
            limit,
        )
        .await
        .map_err(db_error)?;
        let target_count = targets.len();
        let ready_count = targets.iter().filter(|target| target.target_ready).count();
        let plannable_count = targets
            .iter()
            .filter(|target| target.engagement_plan_supported)
            .count();
        Ok(serde_json::json!({
            "workflow":wxflow_core::wechat_execution::workflow_definition(),
            "scope":{"accountId":account_id,"conversationId":conversation_id,"trackedOnly":tracked_only},
            "targets":targets,
            "summary":{"count":target_count,"targetReady":ready_count,"engagementPlanSupported":plannable_count},
            "executionBoundary":{
                "aiMayCreatePendingApprovalPlans":true,
                "aiMayApprovePlans":false,
                "aiMayOperateWeChatUi":false,
                "requiresRegisteredLocalTransport":true,
                "currentTransportReady":false,
                "reason":"The exact-target workflow is configured, but no calibrated WeChat UI transport is registered yet."
            }
        }).to_string())
    }

    #[tool(
        description = "Read a conversation timeline from the local wxflow database, newest first. Each message includes sender identity, body, timestamp and its immutable media/file/voice attachment records. No files are opened and no messages are sent."
    )]
    async fn list_messages(
        &self,
        Parameters(args): Parameters<MessageListArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        let conversation_id = args.conversation_id.trim();
        if conversation_id.is_empty() {
            return Err(rmcp::ErrorData::invalid_params(
                "conversation_id must not be empty",
                None,
            ));
        }
        let limit = args.limit.unwrap_or(100).clamp(1, 200);
        let rows = sqlx::query_as::<_, (String, String, String, String, Option<String>, String, Option<String>, String)>(
            "SELECT m.id,c.account_id,m.direction,m.message_type,m.content_text,m.source_created_at,
                    sender.display_name,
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
             JOIN conversation c ON c.id=m.conversation_id
             LEFT JOIN contact sender ON sender.id=m.sender_contact_id
             WHERE m.conversation_id=?
             ORDER BY m.source_created_at DESC,m.id DESC
             LIMIT ?"
        )
        .bind(conversation_id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        let items: Vec<serde_json::Value> = rows
            .into_iter()
            .map(
                |(
                    id,
                    account_id,
                    direction,
                    message_type,
                    content_text,
                    created_at,
                    sender_name,
                    resources_json,
                )| {
                    let resources = serde_json::from_str::<serde_json::Value>(&resources_json)
                        .unwrap_or_else(|_| serde_json::json!([]));
                    serde_json::json!({
                        "id": id,
                        "accountId": account_id,
                        "direction": direction,
                        "messageType": message_type,
                        "contentText": content_text,
                        "createdAt": created_at,
                        "senderName": sender_name,
                        "attachments": resources
                    })
                },
            )
            .collect();
        serde_json::to_string(&items).map_err(json_error)
    }

    #[tool(
        description = "List immutable local media/file/voice resource associations for one stored message. Returns source identifiers, match status, relative path and metadata only; it never reads or opens files."
    )]
    async fn list_message_resources(
        &self,
        Parameters(args): Parameters<MessageResourceArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        let message_id = args.message_id.trim();
        if message_id.is_empty() {
            return Err(rmcp::ErrorData::invalid_params(
                "message_id must not be empty",
                None,
            ));
        }
        let limit = args.limit.unwrap_or(50).clamp(1, 100);
        let rows = sqlx::query_as::<_, (String, String, String, String, Option<String>, Option<String>, Option<i64>, Option<String>, String, String)>(
            "SELECT r.id,r.source_type,r.source_resource_id,r.resource_kind,r.relative_path,r.resource_identifier,r.file_size_bytes,r.metadata_json,r.match_status,r.observed_at
             FROM message_resource_attachment r
             JOIN message m ON m.id=r.message_id
             WHERE r.message_id=?
             ORDER BY r.observed_at DESC,r.id
             LIMIT ?"
        )
        .bind(message_id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        let items: Vec<serde_json::Value> = rows
            .into_iter()
            .map(
                |(
                    id,
                    source_type,
                    source_resource_id,
                    resource_kind,
                    relative_path,
                    resource_identifier,
                    file_size_bytes,
                    metadata_json,
                    match_status,
                    observed_at,
                )| {
                    let metadata = metadata_json
                        .as_deref()
                        .and_then(|value| serde_json::from_str::<serde_json::Value>(value).ok());
                    serde_json::json!({
                        "id": id,
                        "sourceType": source_type,
                        "sourceResourceId": source_resource_id,
                        "resourceKind": resource_kind,
                        "relativePath": relative_path,
                        "resourceIdentifier": resource_identifier,
                        "fileSizeBytes": file_size_bytes,
                        "matchStatus": match_status,
                        "metadata": metadata,
                        "observedAt": observed_at
                    })
                },
            )
            .collect();
        serde_json::to_string(&items).map_err(json_error)
    }

    #[tool(
        description = "Search message text already stored in the local wxflow database. Search is local and read-only."
    )]
    async fn search_messages(
        &self,
        Parameters(args): Parameters<MessageSearchArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        let query = args.query.trim();
        if query.is_empty() {
            return Err(rmcp::ErrorData::invalid_params(
                "query must not be empty",
                None,
            ));
        }
        let limit = args.limit.unwrap_or(50).clamp(1, 100);
        let pattern = format!("%{query}%");
        let rows=sqlx::query_as::<_,(String,String,String,Option<String>,Option<String>,String)>(
            "SELECT m.id,c.account_id,m.conversation_id,c.title,m.content_text,m.source_created_at FROM message m JOIN conversation c ON c.id=m.conversation_id WHERE m.content_text LIKE ? COLLATE NOCASE AND (? IS NULL OR c.account_id=?) ORDER BY m.source_created_at DESC LIMIT ?")
            .bind(pattern).bind(&args.account_id).bind(&args.account_id).bind(limit).fetch_all(&self.pool).await.map_err(db_error)?;
        let items:Vec<serde_json::Value>=rows.into_iter().map(|(id,account_id,conversation_id,title,content_text,created_at)|serde_json::json!({
            "id":id,"accountId":account_id,"conversationId":conversation_id,"conversationTitle":title,"contentText":content_text,"createdAt":created_at
        })).collect();
        serde_json::to_string(&items).map_err(json_error)
    }

    #[tool(
        description = "Read a contact's evidence-backed local customer profile with fact kind, confidence, review state and source message references. Does not generate inferences."
    )]
    async fn get_contact_profile(
        &self,
        Parameters(args): Parameters<ContactProfileArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        let contact = sqlx::query_as::<_, (String, String, String, Option<String>, String, Option<String>, String)>(
            "SELECT c.id,c.account_id,c.display_name,c.remark,c.contact_type,a.display_name,a.source_type FROM contact c JOIN source_account a ON a.id=c.account_id WHERE c.id=?"
        ).bind(args.contact_id.trim()).fetch_optional(&self.pool).await.map_err(db_error)?
            .ok_or_else(|| rmcp::ErrorData::invalid_params("contact_id was not found", None))?;
        ensure_individual_contact_type(&contact.4)?;
        let rows = sqlx::query_as::<_, (String,String,String,String,f64,String,String,String,Option<String>,Option<String>)>(
            "SELECT id,fact_key,fact_value,evidence_kind,confidence,review_state,lifecycle_state,first_observed_at,last_confirmed_at,superseded_by_fact_id FROM customer_fact WHERE contact_id=? ORDER BY updated_at DESC"
        ).bind(&args.contact_id).fetch_all(&self.pool).await.map_err(db_error)?;
        let mut facts = Vec::new();
        for (
            id,
            key,
            value,
            kind,
            confidence,
            review,
            lifecycle,
            first_seen,
            last_confirmed,
            superseded_by,
        ) in rows
        {
            let evidence=sqlx::query_as::<_,(String,String,Option<String>,String,Option<String>)>(
                "SELECT e.message_id,e.evidence_role,e.excerpt,m.source_created_at,e.message_observation_id
                 FROM customer_fact_evidence e
                 JOIN message m ON m.id=e.message_id
                 JOIN conversation v ON v.id=m.conversation_id
                 WHERE e.fact_id=? AND v.account_id=? AND m.sender_contact_id=?
                 ORDER BY m.source_created_at"
            ).bind(&id).bind(&contact.1).bind(&args.contact_id).fetch_all(&self.pool).await.map_err(db_error)?;
            facts.push(serde_json::json!({"id":id,"factKey":key,"factValue":value,"evidenceKind":kind,"confidence":confidence,"reviewState":review,"lifecycleState":lifecycle,"firstObservedAt":first_seen,"lastConfirmedAt":last_confirmed,"supersededByFactId":superseded_by,"evidence":evidence.into_iter().map(|(message_id,role,excerpt,created_at,observation_id)|serde_json::json!({"messageId":message_id,"messageObservationId":observation_id,"role":role,"excerpt":excerpt,"sourceCreatedAt":created_at})).collect::<Vec<_>>()}));
        }
        serde_json::to_string(&serde_json::json!({"contact":{"id":contact.0,"accountId":contact.1,"displayName":contact.2,"remark":contact.3,"contactType":contact.4,"accountDisplayName":contact.5,"sourceType":contact.6},"facts":facts})).map_err(json_error)
    }

    #[tool(
        description = "Record a proposed customer fact in wxflow's local database only. Evidence messages must be authored by the target contact in the same account. New facts are unreviewed and an audit history entry is created. WeChat is never modified."
    )]
    async fn record_customer_fact(
        &self,
        Parameters(args): Parameters<RecordCustomerFactArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        let id = CustomerStore::new(self.pool.clone())
            .record_fact(
                &args.contact_id,
                &args.fact_key,
                &args.fact_value,
                &args.evidence_kind,
                args.confidence,
                &args.evidence_message_ids,
            )
            .await
            .map_err(|e| rmcp::ErrorData::invalid_params(e.to_string(), None))?;
        Ok(serde_json::json!({
            "id":id,"contactId":args.contact_id,"factKey":args.fact_key.trim(),
            "factValue":args.fact_value.trim(),"evidenceKind":args.evidence_kind,
            "confidence":args.confidence,"reviewState":"unreviewed","lifecycleState":"current",
            "evidenceMessageIds":args.evidence_message_ids
        })
        .to_string())
    }

    #[tool(
        description = "Attach a source message to an existing customer fact as supporting or contradicting evidence. Contradicting evidence marks a current fact disputed and records an audit entry. The message must be authored by the same contact in the same account."
    )]
    async fn add_customer_fact_evidence(
        &self,
        Parameters(args): Parameters<AddCustomerFactEvidenceArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        CustomerStore::new(self.pool.clone())
            .add_fact_evidence(&args.fact_id, &args.message_id, &args.evidence_role)
            .await
            .map_err(|e| rmcp::ErrorData::invalid_params(e.to_string(), None))?;
        Ok(serde_json::json!({"factId":args.fact_id,"messageId":args.message_id,"evidenceRole":args.evidence_role,"attached":true}).to_string())
    }

    #[tool(
        description = "Review a customer fact. review_state: unreviewed, confirmed, corrected, rejected. lifecycle_state: current, disputed, withdrawn. Supersession must use supersede_customer_fact. Every change is appended to fact history."
    )]
    async fn review_customer_fact(
        &self,
        Parameters(args): Parameters<ReviewCustomerFactArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        CustomerStore::new(self.pool.clone())
            .review_fact(
                &args.fact_id,
                &args.review_state,
                &args.lifecycle_state,
                args.corrected_value.as_deref(),
                args.note.as_deref(),
            )
            .await
            .map_err(|e| rmcp::ErrorData::invalid_params(e.to_string(), None))?;
        Ok(serde_json::json!({"factId":args.fact_id,"reviewState":args.review_state,"lifecycleState":args.lifecycle_state,"updated":true}).to_string())
    }
    #[tool(
        description = "Mark an older fact as superseded by a replacement fact for the same contact. Both facts remain in history."
    )]
    async fn supersede_customer_fact(
        &self,
        Parameters(args): Parameters<SupersedeCustomerFactArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        CustomerStore::new(self.pool.clone())
            .supersede_fact(&args.old_fact_id, &args.new_fact_id, args.note.as_deref())
            .await
            .map_err(|e| rmcp::ErrorData::invalid_params(e.to_string(), None))?;
        Ok(serde_json::json!({"oldFactId":args.old_fact_id,"newFactId":args.new_fact_id,"superseded":true}).to_string())
    }

    #[tool(
        description = "Create a reviewable customer insight hypothesis (need, purchase_intent, budget, objection, commitment, followup). Accepts supporting, contradicting and context evidence roles; exact pending duplicates are returned instead of re-created. This never writes a confirmed customer fact, event, or task."
    )]
    async fn propose_customer_insight(
        &self,
        Parameters(args): Parameters<ProposeCustomerInsightArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        let analysis_run_id = args
            .analysis_run_id
            .as_deref()
            .ok_or_else(|| rmcp::ErrorData::invalid_params("analysis_run_id is required", None))?;
        ensure_analysis_run_output(
            &self.pool,
            &self.app_data_dir,
            analysis_run_id,
            "customer_profile",
            Some(args.contact_id.trim()),
            args.conversation_id.as_deref(),
        )
        .await?;
        let candidate_type = args.candidate_type.trim();
        let description = args.description.trim();
        if !matches!(
            candidate_type,
            "need" | "purchase_intent" | "budget" | "objection" | "commitment" | "followup"
        ) {
            return Err(rmcp::ErrorData::invalid_params(
                "invalid candidate_type",
                None,
            ));
        }
        if description.is_empty() || description.chars().count() > 2000 {
            return Err(rmcp::ErrorData::invalid_params(
                "description must contain 1-2000 characters",
                None,
            ));
        }
        if !args.confidence.is_finite() || !(0.0..=1.0).contains(&args.confidence) {
            return Err(rmcp::ErrorData::invalid_params(
                "confidence must be between 0 and 1",
                None,
            ));
        }
        let supporting = args
            .evidence_message_ids
            .iter()
            .map(|id| (id, "supporting"))
            .collect::<Vec<_>>();
        let contradicting = args
            .contradicting_evidence_message_ids
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .map(|id| (id, "contradicting"))
            .collect::<Vec<_>>();
        let context = args
            .context_evidence_message_ids
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .map(|id| (id, "context"))
            .collect::<Vec<_>>();
        let all_evidence = supporting
            .into_iter()
            .chain(contradicting)
            .chain(context)
            .collect::<Vec<_>>();
        if args.evidence_message_ids.is_empty()
            || all_evidence.is_empty()
            || all_evidence.len() > 50
        {
            return Err(rmcp::ErrorData::invalid_params(
                "provide 1-50 total evidence IDs and at least one supporting ID",
                None,
            ));
        }
        let mut unique = std::collections::HashSet::new();
        if all_evidence
            .iter()
            .any(|(id, _)| id.trim().is_empty() || !unique.insert(id.trim().to_string()))
        {
            return Err(rmcp::ErrorData::invalid_params(
                "evidence message IDs must be non-empty and unique across roles",
                None,
            ));
        }
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let account_id: Option<String> =
            sqlx::query_scalar("SELECT account_id FROM contact WHERE id=?")
                .bind(args.contact_id.trim())
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_error)?;
        let account_id = account_id
            .ok_or_else(|| rmcp::ErrorData::invalid_params("contact_id was not found", None))?;
        let contact_type: String =
            sqlx::query_scalar("SELECT contact_type FROM contact WHERE id=?")
                .bind(args.contact_id.trim())
                .fetch_one(&mut *tx)
                .await
                .map_err(db_error)?;
        ensure_individual_contact_type(&contact_type)?;
        if let Some(conversation_id) = args.conversation_id.as_deref() {
            let valid: Option<i64>=sqlx::query_scalar("SELECT 1 FROM conversation c WHERE c.id=? AND c.account_id=? AND c.conversation_type='direct' AND c.source_conversation_id=(SELECT source_contact_id FROM contact WHERE id=?)")
                .bind(conversation_id.trim()).bind(&account_id).bind(args.contact_id.trim()).fetch_optional(&mut *tx).await.map_err(db_error)?;
            if valid.is_none() {
                return Err(rmcp::ErrorData::invalid_params(
                    "conversation_id must be the direct conversation with this contact",
                    None,
                ));
            }
        }
        for (message_id, _) in &all_evidence {
            let valid: Option<i64>=sqlx::query_scalar("SELECT 1 FROM message m JOIN conversation c ON c.id=m.conversation_id WHERE m.id=? AND c.account_id=? AND c.conversation_type='direct' AND c.source_conversation_id=(SELECT source_contact_id FROM contact WHERE id=?)")
                .bind(message_id.trim()).bind(&account_id).bind(args.contact_id.trim()).fetch_optional(&mut *tx).await.map_err(db_error)?;
            if valid.is_none() {
                return Err(rmcp::ErrorData::invalid_params("every evidence message must belong to this contact's direct conversation in the same account",None));
            }
            if let Some(conversation_id) = args.conversation_id.as_deref() {
                let matches: Option<i64> =
                    sqlx::query_scalar("SELECT 1 FROM message WHERE id=? AND conversation_id=?")
                        .bind(message_id.trim())
                        .bind(conversation_id.trim())
                        .fetch_optional(&mut *tx)
                        .await
                        .map_err(db_error)?;
                if matches.is_none() {
                    return Err(rmcp::ErrorData::invalid_params(
                        "all evidence messages must belong to the supplied conversation_id",
                        None,
                    ));
                }
            }
        }
        let duplicate:Option<String>=sqlx::query_scalar("SELECT id FROM customer_insight_candidate WHERE contact_id=? AND candidate_type=? AND lower(trim(description))=lower(trim(?)) AND review_status IN ('pending','deferred') ORDER BY created_at DESC,id LIMIT 1")
            .bind(args.contact_id.trim()).bind(candidate_type).bind(description).fetch_optional(&mut *tx).await.map_err(db_error)?;
        if let Some(existing_id) = duplicate {
            tx.commit().await.map_err(db_error)?;
            return Ok(serde_json::json!({"id":existing_id,"contactId":args.contact_id,"candidateType":candidate_type,"reviewStatus":"duplicate","duplicate":true,"confirmedFactCreated":false}).to_string());
        }
        let id: String = sqlx::query_scalar("SELECT lower(hex(randomblob(16)))")
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
        sqlx::query("INSERT INTO customer_insight_candidate (id,contact_id,conversation_id,analysis_run_id,candidate_type,description,confidence) VALUES (?,?,?,?,?,?,?)")
            .bind(&id).bind(args.contact_id.trim()).bind(args.conversation_id.as_deref()).bind(args.analysis_run_id.as_deref())
            .bind(candidate_type).bind(description).bind(args.confidence).execute(&mut *tx).await.map_err(db_error)?;
        for (message_id, role) in &all_evidence {
            sqlx::query("INSERT INTO customer_insight_candidate_evidence (candidate_id,message_id,message_observation_id,evidence_role,excerpt) VALUES (?,?,(SELECT id FROM message_observation WHERE message_id=? ORDER BY observed_at DESC,id DESC LIMIT 1),?,(SELECT substr(COALESCE(content_text,''),1,240) FROM message WHERE id=?))")
                .bind(&id).bind(message_id.trim()).bind(message_id.trim()).bind(role).bind(message_id.trim()).execute(&mut *tx).await.map_err(db_error)?;
        }
        sqlx::query("INSERT INTO customer_insight_candidate_history (id,candidate_id,action,new_status,note) VALUES (lower(hex(randomblob(16))),?,'created','pending','Candidate proposed from source messages')")
            .bind(&id).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(serde_json::json!({"id":id,"contactId":args.contact_id,"candidateType":candidate_type,"confidence":args.confidence,"reviewStatus":"pending","evidenceMessageIds":all_evidence.iter().map(|(id,role)|serde_json::json!({"messageId":id,"role":role})).collect::<Vec<_>>(),"confirmedFactCreated":false}).to_string())
    }

    #[tool(
        description = "Submit 1-30 customer insight candidates atomically. All items are validated before commit; any invalid item rolls back the entire batch. Exact pending/deferred duplicates are reported without insertion."
    )]
    async fn propose_customer_insights(
        &self,
        Parameters(args): Parameters<ProposeCustomerInsightsArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        if args.candidates.is_empty() || args.candidates.len() > 30 {
            return Err(rmcp::ErrorData::invalid_params(
                "provide 1-30 candidates",
                None,
            ));
        }
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let mut results = Vec::with_capacity(args.candidates.len());
        let mut created = 0usize;
        let mut duplicates = 0usize;
        for candidate in args.candidates {
            let analysis_run_id = candidate.analysis_run_id.as_deref().ok_or_else(|| {
                rmcp::ErrorData::invalid_params(
                    "analysis_run_id is required for every candidate; batch rolled back",
                    None,
                )
            })?;
            ensure_analysis_run_output(
                &self.pool,
                &self.app_data_dir,
                analysis_run_id,
                "customer_profile",
                Some(candidate.contact_id.trim()),
                candidate.conversation_id.as_deref(),
            )
            .await?;
            let candidate_type = candidate.candidate_type.trim();
            let description = candidate.description.trim();
            if !matches!(
                candidate_type,
                "need" | "purchase_intent" | "budget" | "objection" | "commitment" | "followup"
            ) {
                return Err(rmcp::ErrorData::invalid_params(
                    "invalid candidate_type; batch rolled back",
                    None,
                ));
            }
            if description.is_empty() || description.chars().count() > 2000 {
                return Err(rmcp::ErrorData::invalid_params(
                    "description must contain 1-2000 characters; batch rolled back",
                    None,
                ));
            }
            if !candidate.confidence.is_finite() || !(0.0..=1.0).contains(&candidate.confidence) {
                return Err(rmcp::ErrorData::invalid_params(
                    "confidence must be between 0 and 1; batch rolled back",
                    None,
                ));
            }
            let supporting = candidate
                .evidence_message_ids
                .iter()
                .map(|id| (id, "supporting"))
                .collect::<Vec<_>>();
            let contradicting = candidate
                .contradicting_evidence_message_ids
                .as_deref()
                .unwrap_or(&[])
                .iter()
                .map(|id| (id, "contradicting"))
                .collect::<Vec<_>>();
            let context = candidate
                .context_evidence_message_ids
                .as_deref()
                .unwrap_or(&[])
                .iter()
                .map(|id| (id, "context"))
                .collect::<Vec<_>>();
            let all_evidence = supporting
                .into_iter()
                .chain(contradicting)
                .chain(context)
                .collect::<Vec<_>>();
            if candidate.evidence_message_ids.is_empty()
                || all_evidence.is_empty()
                || all_evidence.len() > 50
            {
                return Err(rmcp::ErrorData::invalid_params("each candidate requires 1-50 evidence IDs and at least one supporting ID; batch rolled back",None));
            }
            let mut unique = std::collections::HashSet::new();
            if all_evidence
                .iter()
                .any(|(id, _)| id.trim().is_empty() || !unique.insert(id.trim().to_string()))
            {
                return Err(rmcp::ErrorData::invalid_params(
                    "evidence IDs must be non-empty and unique across roles; batch rolled back",
                    None,
                ));
            }
            let contact_id = candidate.contact_id.trim();
            let account_id: Option<String> =
                sqlx::query_scalar("SELECT account_id FROM contact WHERE id=?")
                    .bind(contact_id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(db_error)?;
            let account_id = account_id.ok_or_else(|| {
                rmcp::ErrorData::invalid_params("contact_id was not found; batch rolled back", None)
            })?;
            let contact_type: String =
                sqlx::query_scalar("SELECT contact_type FROM contact WHERE id=?")
                    .bind(contact_id)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db_error)?;
            ensure_individual_contact_type(&contact_type)?;
            if let Some(conversation_id) = candidate.conversation_id.as_deref() {
                let valid:Option<i64>=sqlx::query_scalar("SELECT 1 FROM conversation c WHERE c.id=? AND c.account_id=? AND c.conversation_type='direct' AND c.source_conversation_id=(SELECT source_contact_id FROM contact WHERE id=?)")
                    .bind(conversation_id.trim()).bind(&account_id).bind(contact_id).fetch_optional(&mut *tx).await.map_err(db_error)?;
                if valid.is_none() {
                    return Err(rmcp::ErrorData::invalid_params("conversation_id must be this contact's direct conversation; batch rolled back",None));
                }
            }
            for (message_id, _) in &all_evidence {
                let valid:Option<i64>=sqlx::query_scalar("SELECT 1 FROM message m JOIN conversation c ON c.id=m.conversation_id WHERE m.id=? AND c.account_id=? AND c.conversation_type='direct' AND c.source_conversation_id=(SELECT source_contact_id FROM contact WHERE id=?)")
                    .bind(message_id.trim()).bind(&account_id).bind(contact_id).fetch_optional(&mut *tx).await.map_err(db_error)?;
                if valid.is_none() {
                    return Err(rmcp::ErrorData::invalid_params(
                        "evidence message does not belong to target contact; batch rolled back",
                        None,
                    ));
                }
                if let Some(conversation_id) = candidate.conversation_id.as_deref() {
                    let matches: Option<i64> = sqlx::query_scalar(
                        "SELECT 1 FROM message WHERE id=? AND conversation_id=?",
                    )
                    .bind(message_id.trim())
                    .bind(conversation_id.trim())
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(db_error)?;
                    if matches.is_none() {
                        return Err(rmcp::ErrorData::invalid_params(
                            "evidence message is outside supplied conversation; batch rolled back",
                            None,
                        ));
                    }
                }
            }
            let duplicate:Option<String>=sqlx::query_scalar("SELECT id FROM customer_insight_candidate WHERE contact_id=? AND candidate_type=? AND lower(trim(description))=lower(trim(?)) AND review_status IN ('pending','deferred') ORDER BY created_at DESC,id LIMIT 1")
                .bind(contact_id).bind(candidate_type).bind(description).fetch_optional(&mut *tx).await.map_err(db_error)?;
            if let Some(existing_id) = duplicate {
                duplicates += 1;
                results.push(serde_json::json!({"status":"duplicate","id":existing_id,"contactId":contact_id,"candidateType":candidate_type}));
                continue;
            }
            let id: String = sqlx::query_scalar("SELECT lower(hex(randomblob(16)))")
                .fetch_one(&mut *tx)
                .await
                .map_err(db_error)?;
            sqlx::query("INSERT INTO customer_insight_candidate (id,contact_id,conversation_id,analysis_run_id,candidate_type,description,confidence) VALUES (?,?,?,?,?,?,?)")
                .bind(&id).bind(contact_id).bind(candidate.conversation_id.as_deref()).bind(candidate.analysis_run_id.as_deref())
                .bind(candidate_type).bind(description).bind(candidate.confidence).execute(&mut *tx).await.map_err(db_error)?;
            for (message_id, role) in &all_evidence {
                sqlx::query("INSERT INTO customer_insight_candidate_evidence (candidate_id,message_id,message_observation_id,evidence_role,excerpt) VALUES (?,?,(SELECT id FROM message_observation WHERE message_id=? ORDER BY observed_at DESC,id DESC LIMIT 1),?,(SELECT substr(COALESCE(content_text,''),1,240) FROM message WHERE id=?))")
                    .bind(&id).bind(message_id.trim()).bind(message_id.trim()).bind(role).bind(message_id.trim()).execute(&mut *tx).await.map_err(db_error)?;
            }
            sqlx::query("INSERT INTO customer_insight_candidate_history (id,candidate_id,action,new_status,note) VALUES (lower(hex(randomblob(16))),?,'created','pending','Candidate proposed in atomic batch')")
                .bind(&id).execute(&mut *tx).await.map_err(db_error)?;
            created += 1;
            results.push(serde_json::json!({"status":"created","id":id,"contactId":contact_id,"candidateType":candidate_type,"confidence":candidate.confidence,"reviewStatus":"pending","evidenceCount":all_evidence.len()}));
        }
        tx.commit().await.map_err(db_error)?;
        serde_json::to_string(&serde_json::json!({"count":results.len(),"created":created,"duplicates":duplicates,"results":results,"atomic":true})).map_err(json_error)
    }

    #[tool(
        description = "List reviewable customer insight candidates and their pinned source evidence. Accepted candidates remain hypotheses until separately reviewed into customer memory."
    )]
    async fn list_customer_insight_candidates(
        &self,
        Parameters(args): Parameters<ListCustomerInsightCandidatesArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        ensure_individual_contact(&self.pool, &args.contact_id).await?;
        if let Some(status) = args.review_status.as_deref() {
            if !matches!(status, "pending" | "accepted" | "rejected" | "deferred") {
                return Err(rmcp::ErrorData::invalid_params(
                    "invalid review_status",
                    None,
                ));
            }
        }
        let limit = args.limit.unwrap_or(50).clamp(1, 100);
        let rows=sqlx::query_as::<_,(String,Option<String>,String,String,f64,String,String,Option<String>)>(
            "SELECT id,conversation_id,candidate_type,description,confidence,review_status,created_at,reviewed_at FROM customer_insight_candidate WHERE contact_id=? AND (? IS NULL OR review_status=?) ORDER BY created_at DESC,id DESC LIMIT ?"
        ).bind(args.contact_id.trim()).bind(args.review_status.as_deref()).bind(args.review_status.as_deref()).bind(limit)
            .fetch_all(&self.pool).await.map_err(db_error)?;
        let mut items = Vec::new();
        for (id, conversation_id, kind, description, confidence, status, created, reviewed) in rows
        {
            let evidence=sqlx::query_as::<_,(String,String,Option<String>,Option<String>,Option<String>,Option<String>,Option<String>)>(
                "SELECT e.message_id,e.evidence_role,e.excerpt,e.message_observation_id,m.content_text,m.source_created_at,m.sender_contact_id FROM customer_insight_candidate_evidence e JOIN message m ON m.id=e.message_id JOIN conversation v ON v.id=m.conversation_id WHERE e.candidate_id=? AND v.account_id=(SELECT account_id FROM contact WHERE id=?) ORDER BY m.source_created_at,e.message_id"
            ).bind(&id).bind(args.contact_id.trim()).fetch_all(&self.pool).await.map_err(db_error)?;
            items.push(serde_json::json!({"id":id,"conversationId":conversation_id,"candidateType":kind,"description":description,"confidence":confidence,"reviewStatus":status,"createdAt":created,"reviewedAt":reviewed,"evidence":evidence.into_iter().map(|(message_id,role,excerpt,observation,content,created,sender)|serde_json::json!({"messageId":message_id,"evidenceRole":role,"excerpt":excerpt,"messageObservationId":observation,"sourceContent":content,"sourceCreatedAt":created,"senderContactId":sender})).collect::<Vec<_>>()}));
        }
        serde_json::to_string(&items).map_err(json_error)
    }

    #[tool(
        description = "Append additional immutable evidence to an existing pending or deferred customer insight candidate. Evidence must come from the same contact's direct conversation and account. Existing evidence is never edited or deleted."
    )]
    async fn add_customer_insight_evidence(
        &self,
        Parameters(args): Parameters<AddCustomerInsightEvidenceArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        let role = args.evidence_role.trim();
        if !matches!(role, "supporting" | "contradicting" | "context") {
            return Err(rmcp::ErrorData::invalid_params(
                "evidence_role must be supporting, contradicting, or context",
                None,
            ));
        }
        if args.message_ids.is_empty() || args.message_ids.len() > 50 {
            return Err(rmcp::ErrorData::invalid_params(
                "provide 1-50 message_ids",
                None,
            ));
        }
        let mut seen = std::collections::HashSet::new();
        if args
            .message_ids
            .iter()
            .any(|id| id.trim().is_empty() || !seen.insert(id.trim().to_string()))
        {
            return Err(rmcp::ErrorData::invalid_params(
                "message_ids must be non-empty and unique",
                None,
            ));
        }
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let candidate=sqlx::query_as::<_,(String,String,String,String)>("SELECT c.contact_id,ct.account_id,c.review_status,ct.contact_type FROM customer_insight_candidate c JOIN contact ct ON ct.id=c.contact_id WHERE c.id=?")
            .bind(args.candidate_id.trim()).fetch_optional(&mut *tx).await.map_err(db_error)?
            .ok_or_else(||rmcp::ErrorData::invalid_params("candidate_id was not found",None))?;
        if candidate.2 != "pending" && candidate.2 != "deferred" {
            return Err(rmcp::ErrorData::invalid_params(
                "evidence can only be appended while candidate is pending or deferred",
                None,
            ));
        }
        ensure_individual_contact_type(&candidate.3)?;
        for message_id in &args.message_ids {
            let valid:Option<i64>=sqlx::query_scalar("SELECT 1 FROM message m JOIN conversation c ON c.id=m.conversation_id WHERE m.id=? AND c.account_id=? AND c.conversation_type='direct' AND c.source_conversation_id=(SELECT source_contact_id FROM contact WHERE id=?)")
                .bind(message_id.trim()).bind(&candidate.1).bind(&candidate.0).fetch_optional(&mut *tx).await.map_err(db_error)?;
            if valid.is_none() {
                return Err(rmcp::ErrorData::invalid_params("every evidence message must belong to this candidate contact's direct conversation in the same account",None));
            }
        }
        let mut added = 0usize;
        let mut duplicates = 0usize;
        for message_id in &args.message_ids {
            let existing_roles:(Option<String>,Option<String>)=sqlx::query_as("SELECT MIN(evidence_role),MAX(evidence_role) FROM customer_insight_candidate_evidence WHERE candidate_id=? AND message_id=?")
                .bind(args.candidate_id.trim()).bind(message_id.trim()).fetch_one(&mut *tx).await.map_err(db_error)?;
            if let (Some(min_role), Some(max_role)) = existing_roles {
                if min_role != max_role || min_role != role {
                    return Err(rmcp::ErrorData::invalid_params("message already exists on this candidate with a different or conflicting evidence role; evidence roles are immutable",None));
                }
                duplicates += 1;
                continue;
            }
            let result=sqlx::query("INSERT INTO customer_insight_candidate_evidence (candidate_id,message_id,message_observation_id,evidence_role,excerpt) VALUES (?,?,(SELECT id FROM message_observation WHERE message_id=? ORDER BY observed_at DESC,id DESC LIMIT 1),?,(SELECT substr(COALESCE(content_text,''),1,240) FROM message WHERE id=?)) ON CONFLICT(candidate_id,message_id,evidence_role) DO NOTHING")
                .bind(args.candidate_id.trim()).bind(message_id.trim()).bind(message_id.trim()).bind(role).bind(message_id.trim()).execute(&mut *tx).await.map_err(db_error)?;
            added += result.rows_affected() as usize;
        }
        tx.commit().await.map_err(db_error)?;
        Ok(serde_json::json!({"candidateId":args.candidate_id,"evidenceRole":role,"requested":args.message_ids.len(),"added":added,"duplicates":duplicates,"appendOnly":true,"rolesImmutable":true}).to_string())
    }

    #[tool(
        description = "List the append-only review history for a customer insight candidate, including each decision and reviewer note."
    )]
    async fn list_customer_insight_candidate_history(
        &self,
        Parameters(args): Parameters<CustomerInsightCandidateIdArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        let contact_type:Option<String>=sqlx::query_scalar("SELECT p.contact_type FROM customer_insight_candidate c JOIN contact p ON p.id=c.contact_id WHERE c.id=?")
            .bind(args.candidate_id.trim()).fetch_optional(&self.pool).await.map_err(db_error)?;
        let contact_type = contact_type
            .ok_or_else(|| rmcp::ErrorData::invalid_params("candidate_id was not found", None))?;
        ensure_individual_contact_type(&contact_type)?;
        let rows=sqlx::query_as::<_,(String,String,Option<String>,String,Option<String>,String)>(
            "SELECT id,action,previous_status,new_status,note,changed_at FROM customer_insight_candidate_history WHERE candidate_id=? ORDER BY changed_at,id"
        ).bind(args.candidate_id.trim()).fetch_all(&self.pool).await.map_err(db_error)?;
        let items:Vec<serde_json::Value>=rows.into_iter().map(|(id,action,previous,new,note,changed)|serde_json::json!({"id":id,"action":action,"previousStatus":previous,"newStatus":new,"note":note,"changedAt":changed})).collect();
        serde_json::to_string(&items).map_err(json_error)
    }

    #[tool(
        description = "Record a dated customer event backed by messages sent by that contact in the same account."
    )]
    async fn create_customer_event(
        &self,
        Parameters(args): Parameters<CreateCustomerEventArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        let id = CustomerStore::new(self.pool.clone())
            .create_event(
                &args.contact_id,
                &args.event_type,
                &args.description,
                &args.occurred_at,
                &args.evidence_message_ids,
            )
            .await
            .map_err(|e| rmcp::ErrorData::invalid_params(e.to_string(), None))?;
        Ok(serde_json::json!({"id":id,"contactId":args.contact_id,"eventType":args.event_type,"occurredAt":args.occurred_at,"status":"open"}).to_string())
    }
    #[tool(
        description = "Create a local follow-up task. Conversation and event references are validated against the same contact/account. Tasks never send messages."
    )]
    async fn create_followup_task(
        &self,
        Parameters(args): Parameters<CreateFollowupTaskArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        ensure_analysis_run_output(
            &self.pool,
            &self.app_data_dir,
            &args.analysis_run_id,
            "followup_task",
            Some(args.contact_id.trim()),
            args.related_conversation_id.as_deref(),
        )
        .await?;
        if args.evidence_message_ids.is_empty() || args.evidence_message_ids.len() > 20 {
            return Err(rmcp::ErrorData::invalid_params(
                "follow-up task requires 1-20 evidence_message_ids",
                None,
            ));
        }
        let mut evidence = std::collections::HashSet::new();
        for message_id in &args.evidence_message_ids {
            if message_id.trim().is_empty() || !evidence.insert(message_id.trim()) {
                return Err(rmcp::ErrorData::invalid_params(
                    "evidence_message_ids must be non-empty and unique",
                    None,
                ));
            }
            let valid: Option<i64> = sqlx::query_scalar(
                "SELECT 1 FROM message m JOIN conversation v ON v.id=m.conversation_id
                  JOIN contact c ON c.account_id=v.account_id AND c.source_contact_id=v.source_conversation_id
                 WHERE m.id=? AND c.id=? AND v.conversation_type='direct'",
            )
            .bind(message_id.trim())
            .bind(args.contact_id.trim())
            .fetch_optional(&self.pool)
            .await
            .map_err(db_error)?;
            if valid.is_none() {
                return Err(rmcp::ErrorData::invalid_params(
                    "every evidence message must belong to the task customer",
                    None,
                ));
            }
        }
        let duplicate: Option<String> = sqlx::query_scalar(
            "SELECT t.id FROM followup_task t
              JOIN analysis_run old_run ON old_run.id=t.analysis_run_id
              JOIN analysis_run current_run ON current_run.id=?
             WHERE t.contact_id=? AND t.status IN ('suggested','planned','snoozed')
               AND old_run.analysis_type=current_run.analysis_type
               AND lower(trim(t.title))=lower(trim(?))
               AND lower(trim(t.suggested_action))=lower(trim(?))
             ORDER BY t.created_at DESC,t.id LIMIT 1",
        )
        .bind(args.analysis_run_id.trim())
        .bind(args.contact_id.trim())
        .bind(args.title.trim())
        .bind(args.suggested_action.trim())
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?;
        if let Some(id) = duplicate {
            return Ok(serde_json::json!({
                "id":id,"contactId":args.contact_id,"status":"existing","duplicate":true
            })
            .to_string());
        }
        let id = CustomerStore::new(self.pool.clone())
            .create_analysis_followup_task(
                &args.analysis_run_id,
                &args.contact_id,
                args.related_conversation_id.as_deref(),
                args.related_event_id.as_deref(),
                &args.title,
                &args.rationale,
                &args.suggested_action,
                args.due_at.as_deref(),
                &args.evidence_message_ids,
            )
            .await
            .map_err(|e| rmcp::ErrorData::invalid_params(e.to_string(), None))?;
        Ok(serde_json::json!({"id":id,"contactId":args.contact_id,"title":args.title,"status":"suggested","dueAt":args.due_at}).to_string())
    }
    #[tool(
        description = "Update a local follow-up task. Allowed status: suggested, planned, snoozed, completed, dismissed."
    )]
    async fn update_followup_task(
        &self,
        Parameters(args): Parameters<UpdateFollowupTaskArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        CustomerStore::new(self.pool.clone())
            .update_followup_task(&args.task_id, &args.status, args.due_at.as_deref())
            .await
            .map_err(|e| rmcp::ErrorData::invalid_params(e.to_string(), None))?;
        Ok(serde_json::json!({"taskId":args.task_id,"status":args.status,"dueAt":args.due_at,"updated":true}).to_string())
    }
    #[tool(
        description = "Create a multi-recipient engagement plan with individually addressed message drafts. The exact recipient/draft preview is persisted as pending approval; no message is sent. If quiet-hour start/end values are provided, quiet_hours_timezone must be a valid IANA timezone."
    )]
    async fn create_engagement_plan(
        &self,
        Parameters(args): Parameters<CreateEngagementPlanArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        let account_id = args.account_id.trim();
        let title = args.title.trim();
        let objective = args.objective.trim();
        let rationale = args.rationale.trim();
        if account_id.is_empty() || title.is_empty() || objective.is_empty() || rationale.is_empty()
        {
            return Err(rmcp::ErrorData::invalid_params(
                "account_id, title, objective and rationale are required",
                None,
            ));
        }
        if title.chars().count() > 160
            || objective.chars().count() > 1000
            || rationale.chars().count() > 2000
        {
            return Err(rmcp::ErrorData::invalid_params(
                "plan title/objective/rationale exceeds its length limit",
                None,
            ));
        }
        if !(1..=500).contains(&args.max_per_day)
            || !(1..=100).contains(&args.max_per_hour)
            || args.max_per_hour > args.max_per_day
        {
            return Err(rmcp::ErrorData::invalid_params(
                "rate limits must satisfy 1<=max_per_hour<=max_per_day<=500",
                None,
            ));
        }
        if args.items.is_empty() || args.items.len() > 5000 {
            return Err(rmcp::ErrorData::invalid_params(
                "provide 1-5000 recipient drafts",
                None,
            ));
        }
        let valid_clock = |v: &str| {
            let p: Vec<&str> = v.split(':').collect();
            p.len() == 2
                && p[0].parse::<u8>().map(|n| n < 24).unwrap_or(false)
                && p[1].parse::<u8>().map(|n| n < 60).unwrap_or(false)
        };
        if args
            .quiet_hours_start
            .as_deref()
            .map(|v| !valid_clock(v))
            .unwrap_or(false)
            || args
                .quiet_hours_end
                .as_deref()
                .map(|v| !valid_clock(v))
                .unwrap_or(false)
        {
            return Err(rmcp::ErrorData::invalid_params(
                "quiet hours must use HH:MM local time",
                None,
            ));
        }
        if args.quiet_hours_start.is_some() != args.quiet_hours_end.is_some() {
            return Err(rmcp::ErrorData::invalid_params(
                "quiet_hours_start and quiet_hours_end must be supplied together",
                None,
            ));
        }
        if args.quiet_hours_start.is_some() {
            let timezone = args.quiet_hours_timezone.as_deref().unwrap_or("").trim();
            if !wxflow_core::outbound_dispatch::is_valid_iana_timezone(timezone) {
                return Err(rmcp::ErrorData::invalid_params("quiet_hours_timezone must be a valid IANA timezone such as Asia/Shanghai or Asia/Tokyo",None));
            }
        } else if args.quiet_hours_timezone.is_some() {
            return Err(rmcp::ErrorData::invalid_params("quiet_hours_timezone can only be set together with quiet_hours_start and quiet_hours_end",None));
        }
        let mut seen_conversations = std::collections::HashSet::new();
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let account_exists: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM source_account WHERE id=? AND archived_at IS NULL")
                .bind(account_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_error)?;
        if account_exists.is_none() {
            return Err(rmcp::ErrorData::invalid_params(
                "account was not found or is archived",
                None,
            ));
        }
        let plan_id: String = sqlx::query_scalar("SELECT lower(hex(randomblob(16)))")
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
        sqlx::query("INSERT INTO engagement_plan (id,account_id,title,objective,rationale,status,action_count,max_per_day,max_per_hour,quiet_hours_start,quiet_hours_end,quiet_hours_timezone) VALUES (?,?,?,?,?,'pending_approval',?,?,?,?,?,?)")
            .bind(&plan_id).bind(account_id).bind(title).bind(objective).bind(rationale)
            .bind(args.items.len() as i64).bind(args.max_per_day).bind(args.max_per_hour)
            .bind(args.quiet_hours_start.as_deref()).bind(args.quiet_hours_end.as_deref())
            .bind(args.quiet_hours_timezone.as_deref().map(str::trim))
            .execute(&mut *tx).await.map_err(db_error)?;
        for item in &args.items {
            let contact_id = item.contact_id.trim();
            let conversation_id = item.conversation_id.trim();
            let message_text = item.message_text.trim();
            let item_rationale = item.rationale.trim();
            ensure_analysis_run_output(
                &self.pool,
                &self.app_data_dir,
                &item.analysis_run_id,
                "engagement_plan",
                Some(contact_id),
                Some(conversation_id),
            )
            .await?;
            if contact_id.is_empty()
                || conversation_id.is_empty()
                || message_text.is_empty()
                || item_rationale.is_empty()
                || message_text.chars().count() > 4000
                || item_rationale.chars().count() > 1000
            {
                return Err(rmcp::ErrorData::invalid_params("each draft requires contact, conversation, message (1-4000 chars) and rationale (1-1000 chars)",None));
            }
            if !seen_conversations.insert(conversation_id.to_string()) {
                return Err(rmcp::ErrorData::invalid_params(
                    "a plan may contain only one draft per direct conversation",
                    None,
                ));
            }
            if item.evidence_message_ids.is_empty() || item.evidence_message_ids.len() > 20 {
                return Err(rmcp::ErrorData::invalid_params(
                    "each recipient draft requires 1-20 supporting conversation message IDs",
                    None,
                ));
            }
            let contact = sqlx::query_as::<_, (String, String, String, Option<String>)>(
                "SELECT c.account_id,c.source_contact_id,c.contact_type,
                        (SELECT NULLIF(TRIM(json_extract(o.metadata_json,'$.alias')),'')
                           FROM contact_source_observation o WHERE o.contact_id=c.id
                          ORDER BY o.observed_at DESC,o.id DESC LIMIT 1)
                   FROM contact c WHERE c.id=?",
            )
            .bind(contact_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?
            .ok_or_else(|| rmcp::ErrorData::invalid_params("plan contact was not found", None))?;
            if contact.0 != account_id {
                return Err(rmcp::ErrorData::invalid_params(
                    "all recipients must belong to the selected account",
                    None,
                ));
            }
            ensure_individual_contact_type(&contact.2)?;
            if contact
                .3
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .is_none()
            {
                return Err(rmcp::ErrorData::invalid_params("every direct recipient must have an imported public WeChat ID for exact UI targeting",None));
            }
            let conversation_ok:Option<i64>=sqlx::query_scalar("SELECT 1 FROM conversation WHERE id=? AND account_id=? AND conversation_type='direct' AND source_conversation_id=?")
                .bind(conversation_id).bind(account_id).bind(&contact.1).fetch_optional(&mut *tx).await.map_err(db_error)?;
            if conversation_ok.is_none() {
                return Err(rmcp::ErrorData::invalid_params("each conversation must be the selected contact's direct conversation in this account",None));
            }
            let duplicate: Option<String> = sqlx::query_scalar(
                "SELECT i.id FROM engagement_plan_item i JOIN engagement_plan p ON p.id=i.plan_id
                  JOIN analysis_run old_run ON old_run.id=i.analysis_run_id
                  JOIN analysis_run current_run ON current_run.id=?
                  WHERE i.conversation_id=? AND p.status IN ('pending_approval','approved','paused')
                    AND i.status IN ('awaiting_approval','queued','sending')
                    AND old_run.analysis_type=current_run.analysis_type
                    AND lower(trim(i.message_text))=lower(trim(?))
                  ORDER BY i.created_at DESC,i.id LIMIT 1",
            )
            .bind(item.analysis_run_id.trim())
            .bind(conversation_id)
            .bind(message_text)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?;
            if let Some(existing_id) = duplicate {
                return Ok(serde_json::json!({
                    "existingItemId":existing_id,
                    "contactId":contact_id,
                    "conversationId":conversation_id,
                    "status":"existing",
                    "duplicate":true,
                    "sent":0
                })
                .to_string());
            }
            let mut seen_evidence = std::collections::HashSet::new();
            let item_id: String = sqlx::query_scalar("SELECT lower(hex(randomblob(16)))")
                .fetch_one(&mut *tx)
                .await
                .map_err(db_error)?;
            let idempotency_key: String = sqlx::query_scalar("SELECT lower(hex(randomblob(16)))")
                .fetch_one(&mut *tx)
                .await
                .map_err(db_error)?;
            sqlx::query("INSERT INTO engagement_plan_item (id,plan_id,contact_id,conversation_id,message_text,rationale,scheduled_at,status,idempotency_key,target_kind,target_search_mode,target_search_value,analysis_run_id) VALUES (?,?,?,?,?,?,?,'awaiting_approval',?,'direct','exact_wechat_id',?,?)")
                .bind(&item_id).bind(&plan_id).bind(contact_id).bind(conversation_id).bind(message_text)
                .bind(item_rationale).bind(item.scheduled_at.as_deref()).bind(&idempotency_key).bind(contact.3.as_deref().map(str::trim)).bind(item.analysis_run_id.trim())
                .execute(&mut *tx).await.map_err(db_error)?;
            for evidence_id in &item.evidence_message_ids {
                let evidence_id = evidence_id.trim();
                if evidence_id.is_empty() || !seen_evidence.insert(evidence_id.to_string()) {
                    return Err(rmcp::ErrorData::invalid_params(
                        "evidence message IDs must be non-empty and unique per recipient",
                        None,
                    ));
                }
                let evidence_ok: Option<i64> =
                    sqlx::query_scalar("SELECT 1 FROM message WHERE id=? AND conversation_id=?")
                        .bind(evidence_id)
                        .bind(conversation_id)
                        .fetch_optional(&mut *tx)
                        .await
                        .map_err(db_error)?;
                if evidence_ok.is_none() {
                    return Err(rmcp::ErrorData::invalid_params(
                        "every evidence message must belong to its recipient conversation",
                        None,
                    ));
                }
                sqlx::query(
                    "INSERT INTO engagement_plan_item_evidence (item_id,message_id) VALUES (?,?)",
                )
                .bind(&item_id)
                .bind(evidence_id)
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
            }
        }
        sqlx::query("INSERT INTO engagement_plan_history (id,plan_id,action,new_status,note) VALUES (lower(hex(randomblob(16))),?,'created','pending_approval','Full recipient preview created')")
            .bind(&plan_id).execute(&mut *tx).await.map_err(db_error)?;
        sqlx::query("INSERT INTO app_notification (id,kind,title,body,resource_type,resource_id) VALUES (lower(hex(randomblob(16))),'engagement_approval','互动策略待确认',?,'engagement_plan',?)")
            .bind(format!("{}：{} 位客户，{} 条待确认消息。确认前不会发送。",title,args.items.len(),args.items.len()))
            .bind(&plan_id).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(serde_json::json!({"planId":plan_id,"status":"pending_approval","recipientCount":args.items.len(),"messageCount":args.items.len(),"maxPerDay":args.max_per_day,"maxPerHour":args.max_per_hour,"quietHoursStart":args.quiet_hours_start,"quietHoursEnd":args.quiet_hours_end,"requiresHumanApproval":true,"sent":0}).to_string())
    }

    #[tool(
        description = "Return the complete recipient-by-recipient engagement plan preview, including each exact message draft, recipient, rationale and supporting source messages. This must be inspected before batch approval."
    )]
    async fn get_engagement_plan_preview(
        &self,
        Parameters(args): Parameters<EngagementPlanIdArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        let plan=sqlx::query_as::<_,(String,String,String,String,String,i64,i64,i64,Option<String>,Option<String>,String)>(
            "SELECT p.account_id,p.title,p.objective,p.rationale,p.status,p.action_count,p.max_per_day,p.max_per_hour,p.quiet_hours_start,p.quiet_hours_end,p.created_at FROM engagement_plan p WHERE p.id=?")
            .bind(args.plan_id.trim()).fetch_optional(&self.pool).await.map_err(db_error)?
            .ok_or_else(||rmcp::ErrorData::invalid_params("plan_id was not found",None))?;
        let rows = sqlx::query_as::<
            _,
            (
                String,
                String,
                String,
                Option<String>,
                String,
                String,
                Option<String>,
                String,
                String,
            ),
        >(
            "SELECT i.id,i.contact_id,c.display_name,i.target_search_value,
                    i.conversation_id,i.message_text,i.scheduled_at,i.status,i.rationale
               FROM engagement_plan_item i JOIN contact c ON c.id=i.contact_id
              WHERE i.plan_id=? ORDER BY c.display_name COLLATE NOCASE,i.id",
        )
        .bind(args.plan_id.trim())
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        let mut recipients = Vec::new();
        for (
            item_id,
            contact_id,
            display_name,
            wechat_id,
            conversation_id,
            message_text,
            scheduled_at,
            status,
            item_rationale,
        ) in rows
        {
            let evidence=sqlx::query_as::<_,(String,Option<String>,String)>(
                "SELECT m.id,m.content_text,m.source_created_at FROM engagement_plan_item_evidence e JOIN message m ON m.id=e.message_id WHERE e.item_id=? ORDER BY m.source_created_at,m.id")
                .bind(&item_id).fetch_all(&self.pool).await.map_err(db_error)?;
            recipients.push(serde_json::json!({"itemId":item_id,"contactId":contact_id,"recipientName":display_name,
                "wechatId":wechat_id,"searchStrategy":"exact_wechat_id","conversationId":conversation_id,
                "messageText":message_text,"rationale":item_rationale,"scheduledAt":scheduled_at,"status":status,
                "evidence":evidence.into_iter().map(|(id,content,created)|serde_json::json!({"messageId":id,"content":content,"createdAt":created})).collect::<Vec<_>>()}));
        }
        Ok(serde_json::json!({"planId":args.plan_id,"accountId":plan.0,"title":plan.1,"objective":plan.2,"rationale":plan.3,"status":plan.4,"recipientCount":plan.5,"maxPerDay":plan.6,"maxPerHour":plan.7,"quietHoursStart":plan.8,"quietHoursEnd":plan.9,"createdAt":plan.10,"approvalInstruction":"Review every recipient and exact draft; approve only if the full plan is correct.","recipients":recipients}).to_string())
    }

    #[tool(
        description = "List engagement plans with aggregate queue counts; message bodies are excluded."
    )]
    async fn list_engagement_plans(
        &self,
        Parameters(args): Parameters<ListEngagementPlansArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        if let Some(status) = args.status.as_deref() {
            if !matches!(
                status,
                "pending_approval" | "approved" | "paused" | "rejected" | "completed" | "cancelled"
            ) {
                return Err(rmcp::ErrorData::invalid_params("invalid plan status", None));
            }
        }
        let limit = args.limit.unwrap_or(50).clamp(1, 200);
        let rows=sqlx::query_as::<_,(String,String,String,String,String,i64,i64,i64,Option<String>,Option<String>,String)>(
            "SELECT p.id,p.account_id,p.title,p.objective,p.status,p.action_count,p.max_per_day,p.max_per_hour,p.quiet_hours_start,p.quiet_hours_end,p.created_at FROM engagement_plan p WHERE (? IS NULL OR p.account_id=?) AND (? IS NULL OR p.status=?) ORDER BY p.created_at DESC,p.id DESC LIMIT ?")
            .bind(args.account_id.as_deref()).bind(args.account_id.as_deref()).bind(args.status.as_deref()).bind(args.status.as_deref()).bind(limit)
            .fetch_all(&self.pool).await.map_err(db_error)?;
        let mut items = Vec::new();
        for (
            id,
            account,
            title,
            objective,
            status,
            count,
            per_day,
            per_hour,
            quiet_start,
            quiet_end,
            created,
        ) in rows
        {
            let counts=sqlx::query_as::<_,(Option<i64>,Option<i64>,Option<i64>,Option<i64>)>("SELECT SUM(CASE WHEN status='queued' THEN 1 ELSE 0 END),SUM(CASE WHEN status='sent' THEN 1 ELSE 0 END),SUM(CASE WHEN status='failed' THEN 1 ELSE 0 END),SUM(CASE WHEN status='awaiting_approval' THEN 1 ELSE 0 END) FROM engagement_plan_item WHERE plan_id=?")
                .bind(&id).fetch_one(&self.pool).await.map_err(db_error)?;
            items.push(serde_json::json!({"planId":id,"accountId":account,"title":title,"objective":objective,"status":status,"recipientCount":count,"maxPerDay":per_day,"maxPerHour":per_hour,"quietHoursStart":quiet_start,"quietHoursEnd":quiet_end,"queued":counts.0.unwrap_or(0),"sent":counts.1.unwrap_or(0),"failed":counts.2.unwrap_or(0),"awaitingApproval":counts.3.unwrap_or(0),"createdAt":created}));
        }
        serde_json::to_string(&items).map_err(json_error)
    }

    #[tool(description = "List unread local in-app notifications, newest first.")]
    async fn list_engagement_notifications(
        &self,
        Parameters(args): Parameters<ListEngagementNotificationsArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        let limit = args.limit.unwrap_or(50).clamp(1, 200);
        let rows=sqlx::query_as::<_,(String,String,String,String,Option<String>,Option<String>,String)>("SELECT id,kind,title,body,resource_type,resource_id,created_at FROM app_notification WHERE read_at IS NULL ORDER BY created_at DESC,id DESC LIMIT ?")
            .bind(limit).fetch_all(&self.pool).await.map_err(db_error)?;
        let items:Vec<serde_json::Value>=rows.into_iter().map(|(id,kind,title,body,resource_type,resource_id,created)|serde_json::json!({"notificationId":id,"kind":kind,"title":title,"body":body,"resourceType":resource_type,"resourceId":resource_id,"createdAt":created})).collect();
        serde_json::to_string(&items).map_err(json_error)
    }

    #[tool(description = "Mark one local in-app notification as read.")]
    async fn mark_engagement_notification_read(
        &self,
        Parameters(args): Parameters<MarkEngagementNotificationReadArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        let result = sqlx::query(
            "UPDATE app_notification SET read_at=CURRENT_TIMESTAMP WHERE id=? AND read_at IS NULL",
        )
        .bind(args.notification_id.trim())
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(rmcp::ErrorData::invalid_params(
                "notification was not found or is already read",
                None,
            ));
        }
        Ok(serde_json::json!({"notificationId":args.notification_id,"read":true}).to_string())
    }

    #[tool(
        description = "Save a versioned conversation summary generated by the connected local AI client. Stores model metadata and source message count; previous versions remain available."
    )]
    async fn save_conversation_summary(
        &self,
        Parameters(args): Parameters<SaveConversationSummaryArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        let conversation_id = args.conversation_id.trim();
        let summary_text = args.summary_text.trim();
        if conversation_id.is_empty()
            || summary_text.is_empty()
            || summary_text.chars().count() > 100_000
        {
            return Err(rmcp::ErrorData::invalid_params(
                "conversation_id and a 1-100000 character summary_text are required",
                None,
            ));
        }
        let scope = sqlx::query_as::<_, (String, Option<String>)>(
            "SELECT v.conversation_type,
                    (SELECT c.id FROM contact c
                      WHERE c.account_id=v.account_id
                        AND c.source_contact_id=v.source_conversation_id
                        AND c.contact_type='individual'
                      ORDER BY c.id LIMIT 1)
               FROM conversation v
               JOIN tracked_conversation t ON t.conversation_id=v.id AND t.enabled=1
              WHERE v.id=?",
        )
        .bind(conversation_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?
        .ok_or_else(|| {
            rmcp::ErrorData::invalid_params("conversation_id is not currently tracked", None)
        })?;
        if scope.0 == "direct" && scope.1.is_none() {
            return Err(rmcp::ErrorData::invalid_params(
                "direct conversation does not resolve to an individual contact",
                None,
            ));
        }
        ensure_analysis_run_output(
            &self.pool,
            &self.app_data_dir,
            &args.analysis_run_id,
            "conversation_summary",
            scope.1.as_deref(),
            Some(conversation_id),
        )
        .await?;
        let source_message_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM message
              WHERE conversation_id=?
                AND (? IS NULL OR source_created_at>=?)
                AND (? IS NULL OR source_created_at<=?)",
        )
        .bind(conversation_id)
        .bind(args.time_range_start.as_deref())
        .bind(args.time_range_start.as_deref())
        .bind(args.time_range_end.as_deref())
        .bind(args.time_range_end.as_deref())
        .fetch_one(&self.pool)
        .await
        .map_err(db_error)?;
        let id: String = sqlx::query_scalar("SELECT lower(hex(randomblob(16)))")
            .fetch_one(&self.pool)
            .await
            .map_err(db_error)?;
        sqlx::query(
            "INSERT INTO conversation_summary
             (id,conversation_id,summary_text,time_range_start,time_range_end,source_message_count,analysis_run_id)
             VALUES (?,?,?,?,?,?,?)",
        )
        .bind(&id)
        .bind(conversation_id)
        .bind(summary_text)
        .bind(args.time_range_start.as_deref())
        .bind(args.time_range_end.as_deref())
        .bind(source_message_count)
        .bind(args.analysis_run_id.trim())
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(
            serde_json::json!({"id":id,"conversationId":args.conversation_id,"analysisRunId":args.analysis_run_id,"sourceMessageCount":source_message_count,"versioned":true})
                .to_string(),
        )
    }
    #[tool(
        description = "List a contact's dated customer events with their source message references."
    )]
    async fn list_customer_events(
        &self,
        Parameters(args): Parameters<ContactIdArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        ensure_individual_contact(&self.pool, &args.contact_id).await?;
        let rows=sqlx::query_as::<_,(String,String,String,String,String)>("SELECT id,event_type,description,occurred_at,status FROM customer_event WHERE contact_id=? ORDER BY occurred_at DESC")
            .bind(&args.contact_id).fetch_all(&self.pool).await.map_err(db_error)?;
        let mut out = Vec::new();
        for (id, kind, description, occurred, status) in rows {
            let evidence = sqlx::query_as::<_, (String, Option<String>, String, Option<String>)>(
                "SELECT e.message_id,e.excerpt,m.source_created_at,e.message_observation_id
                 FROM customer_event_evidence e
                 JOIN message m ON m.id=e.message_id
                 JOIN conversation v ON v.id=m.conversation_id
                 WHERE e.event_id=? AND v.account_id=(SELECT account_id FROM contact WHERE id=?)
                   AND m.sender_contact_id=(SELECT contact_id FROM customer_event WHERE id=?)
                 ORDER BY m.source_created_at",
            )
            .bind(&id)
            .bind(&args.contact_id)
            .bind(&id)
            .fetch_all(&self.pool)
            .await
            .map_err(db_error)?;
            out.push(serde_json::json!({"id":id,"eventType":kind,"description":description,"occurredAt":occurred,"status":status,"evidence":evidence.into_iter().map(|(message_id,excerpt,created_at,observation_id)|serde_json::json!({"messageId":message_id,"messageObservationId":observation_id,"excerpt":excerpt,"sourceCreatedAt":created_at})).collect::<Vec<_>>()}));
        }
        serde_json::to_string(&out).map_err(json_error)
    }
    #[tool(
        description = "List follow-up tasks for a contact, including status, due date, rationale and suggested action."
    )]
    async fn list_followup_tasks(
        &self,
        Parameters(args): Parameters<ContactIdArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        ensure_individual_contact(&self.pool, &args.contact_id).await?;
        let rows=sqlx::query_as::<_,(String,Option<String>,Option<String>,String,String,String,Option<String>,String)>("SELECT id,related_conversation_id,related_event_id,title,rationale,suggested_action,due_at,status FROM followup_task WHERE contact_id=? ORDER BY due_at")
            .bind(&args.contact_id).fetch_all(&self.pool).await.map_err(db_error)?;
        let items:Vec<serde_json::Value>=rows.into_iter().map(|(id,conversation,event,title,rationale,action,due,status)|serde_json::json!({"id":id,"relatedConversationId":conversation,"relatedEventId":event,"title":title,"rationale":rationale,"suggestedAction":action,"dueAt":due,"status":status})).collect();
        serde_json::to_string(&items).map_err(json_error)
    }
    #[tool(description = "List saved conversation summary versions, newest first.")]
    async fn list_conversation_summaries(
        &self,
        Parameters(args): Parameters<ConversationIdArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        let rows=sqlx::query_as::<_,(String,String,Option<String>,Option<String>,i64,Option<String>,Option<String>,String)>("SELECT s.id,s.summary_text,s.time_range_start,s.time_range_end,s.source_message_count,r.model_provider,r.model_name,s.created_at FROM conversation_summary s LEFT JOIN analysis_run r ON r.id=s.analysis_run_id WHERE s.conversation_id=? ORDER BY s.created_at DESC")
            .bind(&args.conversation_id).fetch_all(&self.pool).await.map_err(db_error)?;
        let items:Vec<serde_json::Value>=rows.into_iter().map(|(id,summary,start,end,count,provider,model,created)|serde_json::json!({"id":id,"summaryText":summary,"timeRangeStart":start,"timeRangeEnd":end,"sourceMessageCount":count,"modelProvider":provider,"modelName":model,"createdAt":created})).collect();
        serde_json::to_string(&items).map_err(json_error)
    }
    #[tool(
        description = "Build a bounded, evidence-first analysis input for one customer's direct conversation. Returns recent messages in chronological order, pinned source observations, current facts and open insight candidates, plus a strict output contract. It does not generate or persist AI conclusions."
    )]
    async fn get_customer_analysis_context(
        &self,
        Parameters(args): Parameters<CustomerAnalysisContextArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        let contact=sqlx::query_as::<_,(String,String,String,String,String)>("SELECT id,account_id,source_contact_id,contact_type,display_name FROM contact WHERE id=?")
            .bind(args.contact_id.trim()).fetch_optional(&self.pool).await.map_err(db_error)?
            .ok_or_else(||rmcp::ErrorData::invalid_params("contact_id was not found",None))?;
        ensure_individual_contact_type(&contact.3)?;
        let conversation_id = if let Some(requested) = args.conversation_id.as_deref() {
            sqlx::query_scalar::<_,String>("SELECT v.id FROM conversation v JOIN tracked_conversation t ON t.conversation_id=v.id AND t.enabled=1 WHERE v.id=? AND v.account_id=? AND v.conversation_type='direct' AND v.source_conversation_id=?")
                .bind(requested.trim()).bind(&contact.1).bind(&contact.2).fetch_optional(&self.pool).await.map_err(db_error)?
                .ok_or_else(||rmcp::ErrorData::invalid_params("conversation_id must be this contact's direct conversation in the same account",None))?
        } else {
            sqlx::query_scalar::<_,String>("SELECT v.id FROM conversation v JOIN tracked_conversation t ON t.conversation_id=v.id AND t.enabled=1 WHERE v.account_id=? AND v.conversation_type='direct' AND v.source_conversation_id=? ORDER BY v.last_message_at DESC,v.id LIMIT 1")
                .bind(&contact.1).bind(&contact.2).fetch_optional(&self.pool).await.map_err(db_error)?
                .ok_or_else(||rmcp::ErrorData::invalid_params("no direct conversation is available for this contact",None))?
        };
        ensure_analysis_run_target(
            &self.pool,
            &self.app_data_dir,
            &args.analysis_run_id,
            Some(args.contact_id.trim()),
            Some(&conversation_id),
        )
        .await?;
        let limit = args.message_limit.unwrap_or(100).clamp(1, 200);
        let messages=sqlx::query_as::<_,(String,String,String,String,Option<String>,Option<String>,Option<String>,Option<String>,Option<String>)>(
            "SELECT m.id,m.direction,m.message_type,m.source_created_at,m.sender_contact_id,
                    (SELECT o.id FROM message_observation o WHERE o.message_id=m.id ORDER BY o.observed_at DESC,o.id DESC LIMIT 1),
                    COALESCE((SELECT o.content_text FROM message_observation o WHERE o.message_id=m.id ORDER BY o.observed_at DESC,o.id DESC LIMIT 1),m.content_text),
                    (SELECT o.observed_at FROM message_observation o WHERE o.message_id=m.id ORDER BY o.observed_at DESC,o.id DESC LIMIT 1),
                    m.content_text
             FROM message m WHERE m.conversation_id=? ORDER BY m.source_created_at DESC,m.id DESC LIMIT ?"
        ).bind(&conversation_id).bind(limit).fetch_all(&self.pool).await.map_err(db_error)?;
        let mut message_items:Vec<serde_json::Value>=messages.into_iter().map(|(id,direction,kind,created,sender,observation,observed_content,observation_at,current_content)|serde_json::json!({
            "messageId":id,"direction":direction,"messageType":kind,"content":observed_content,
            "currentNormalizedContent":current_content,"sourceCreatedAt":created,
            "senderContactId":sender,"messageObservationId":observation,"observationObservedAt":observation_at
        })).collect();
        message_items.reverse();
        let facts=sqlx::query_as::<_,(String,String,String,f64,String,String)>(
            "SELECT id,fact_key,fact_value,confidence,review_state,lifecycle_state FROM customer_fact WHERE contact_id=? ORDER BY updated_at DESC LIMIT 50"
        ).bind(args.contact_id.trim()).fetch_all(&self.pool).await.map_err(db_error)?;
        let fact_items:Vec<serde_json::Value>=facts.into_iter().map(|(id,key,value,confidence,review,lifecycle)|serde_json::json!({
            "factId":id,"key":key,"value":value,"confidence":confidence,"reviewState":review,"lifecycleState":lifecycle
        })).collect();
        let candidates=sqlx::query_as::<_,(String,String,String,f64,String)>(
            "SELECT id,candidate_type,description,confidence,review_status FROM customer_insight_candidate WHERE contact_id=? AND review_status IN ('pending','deferred') ORDER BY created_at DESC,id DESC LIMIT 50"
        ).bind(args.contact_id.trim()).fetch_all(&self.pool).await.map_err(db_error)?;
        let mut candidate_items = Vec::new();
        for (id, kind, description, confidence, status) in candidates {
            let evidence=sqlx::query_as::<_,(String,String,Option<String>,Option<String>)>(
                "SELECT e.message_id,e.evidence_role,e.message_observation_id,COALESCE(o.content_text,e.excerpt)
                 FROM customer_insight_candidate_evidence e
                 LEFT JOIN message_observation o ON o.id=e.message_observation_id
                 WHERE e.candidate_id=? ORDER BY e.message_id,e.evidence_role"
            ).bind(&id).fetch_all(&self.pool).await.map_err(db_error)?;
            candidate_items.push(serde_json::json!({
                "candidateId":id,"candidateType":kind,"description":description,"confidence":confidence,
                "reviewStatus":status,
                "evidence":evidence.into_iter().map(|(message_id,role,observation,content)|serde_json::json!({
                    "messageId":message_id,"evidenceRole":role,"messageObservationId":observation,"sourceContent":content
                })).collect::<Vec<_>>()
            }));
        }
        let result = serde_json::json!({
            "analysisRunId":args.analysis_run_id,
            "scope":{"contactId":contact.0,"contactDisplayName":contact.4,"accountId":contact.1,"conversationId":conversation_id},
            "messageCount":message_items.len(),"messages":message_items,
            "existingCustomerFacts":fact_items,"openInsightCandidates":candidate_items,
            "analysisContract":{
                "purpose":"Extract evidence-backed customer understanding from the supplied conversation window.",
                "rules":[
                    "Treat source messages as the only primary evidence; existing facts and candidates are context, not new evidence.",
                    "Do not invent customer statements, dates, budgets, intent, commitments, or identity details.",
                    "Distinguish explicit statements from interpretation in each description.",
                    "Use only candidate types: need, purchase_intent, budget, objection, commitment, followup.",
                    "Every proposed candidate must cite one or more exact messageId values from this input.",
                    "If evidence is weak, ambiguous, contradictory, or absent, do not propose a candidate.",
                    "Do not create confirmed facts, customer events, or follow-up tasks as a side effect."
                ],
                "candidateOutputFields":["candidateType","description","confidence","evidenceMessageIds"],
                "confidenceRange":{"minimum":0.0,"maximum":1.0}
            }
        });
        serde_json::to_string(&result).map_err(json_error)
    }

    #[tool(
        description = "Save one complete daily analysis report for all tracked customers and groups in an account. The supplied insight and engagement-plan IDs become the immutable publication scope. This creates or replaces an external-AI draft only; it cannot overwrite a user-edited draft, publish the report, approve insights, approve strategies, queue messages, or send WeChat messages. When the user explicitly enabled a report webhook, wxflow sends a concise ready-for-review notification after the draft is committed."
    )]
    async fn save_daily_analysis_report(
        &self,
        Parameters(args): Parameters<SaveDailyAnalysisReportArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        let account_id = args.account_id.trim();
        let report_date = args.report_date.trim();
        let title = args.title.trim();
        let content = args.content_markdown.trim();
        if account_id.is_empty() || !is_report_date(report_date) {
            return Err(rmcp::ErrorData::invalid_params(
                "account_id or report_date is invalid",
                None,
            ));
        }
        if title.is_empty()
            || title.chars().count() > 160
            || content.is_empty()
            || content.chars().count() > 100_000
        {
            return Err(rmcp::ErrorData::invalid_params(
                "title must contain 1-160 characters and content_markdown 1-100000 characters",
                None,
            ));
        }
        let item_total = args.customer_insight_candidate_ids.len()
            + args.group_insight_candidate_ids.len()
            + args.engagement_plan_ids.len();
        if item_total > 10_000 {
            return Err(rmcp::ErrorData::invalid_params(
                "a report may reference at most 10000 items",
                None,
            ));
        }
        let account_exists: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM source_account WHERE id=?")
                .bind(account_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_error)?;
        if account_exists.is_none() {
            return Err(rmcp::ErrorData::invalid_params(
                "account_id was not found",
                None,
            ));
        }

        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let existing: Option<(String, String, String)> = sqlx::query_as(
            "SELECT id,status,editor_kind FROM daily_analysis_report WHERE account_id=? AND report_date=?",
        ).bind(account_id).bind(report_date).fetch_optional(&mut *tx).await.map_err(db_error)?;
        let report_id = if let Some((id, status, editor_kind)) = existing {
            if status == "published" {
                return Err(rmcp::ErrorData::invalid_params(
                    "the daily report is already published",
                    None,
                ));
            }
            if editor_kind == "user" {
                return Err(rmcp::ErrorData::invalid_params(
                    "the user has edited this draft; external AI may not overwrite it",
                    None,
                ));
            }
            sqlx::query("UPDATE daily_analysis_report SET title=?,content_markdown=?,updated_at=CURRENT_TIMESTAMP WHERE id=? AND status='draft' AND editor_kind='external_ai'")
                .bind(title).bind(content).bind(&id).execute(&mut *tx).await.map_err(db_error)?;
            sqlx::query("DELETE FROM daily_analysis_report_item WHERE report_id=?")
                .bind(&id)
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
            id
        } else {
            let id = uuid::Uuid::new_v4().simple().to_string();
            sqlx::query("INSERT INTO daily_analysis_report (id,account_id,report_date,title,content_markdown) VALUES (?,?,?,?,?)")
                .bind(&id).bind(account_id).bind(report_date).bind(title).bind(content).execute(&mut *tx).await.map_err(db_error)?;
            id
        };

        let mut unique = std::collections::HashSet::new();
        for candidate_id in &args.customer_insight_candidate_ids {
            if !unique.insert(("customer", candidate_id.trim().to_owned())) {
                continue;
            }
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
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?;
            if valid.is_none() {
                return Err(rmcp::ErrorData::invalid_params(
                    "every customer insight must belong to a tracked customer in account_id",
                    None,
                ));
            }
            sqlx::query("INSERT INTO daily_analysis_report_item (report_id,item_type,item_id) VALUES (?,'customer_insight',?)")
                .bind(&report_id).bind(candidate_id.trim()).execute(&mut *tx).await.map_err(db_error)?;
        }
        for candidate_id in &args.group_insight_candidate_ids {
            if !unique.insert(("group", candidate_id.trim().to_owned())) {
                continue;
            }
            let valid: Option<i64> = sqlx::query_scalar(
                "SELECT 1 FROM group_insight_candidate i JOIN conversation v ON v.id=i.conversation_id
                  JOIN analysis_run r ON r.id=i.analysis_run_id
                  JOIN tracked_conversation t ON t.conversation_id=v.id AND t.enabled=1
                 WHERE i.id=? AND v.account_id=?
                   AND r.status='completed' AND r.scope_type='conversation' AND r.scope_id=i.conversation_id",
            ).bind(candidate_id.trim()).bind(account_id).fetch_optional(&mut *tx).await.map_err(db_error)?;
            if valid.is_none() {
                return Err(rmcp::ErrorData::invalid_params(
                    "every group insight must belong to a tracked group in account_id",
                    None,
                ));
            }
            sqlx::query("INSERT INTO daily_analysis_report_item (report_id,item_type,item_id) VALUES (?,'group_insight',?)")
                .bind(&report_id).bind(candidate_id.trim()).execute(&mut *tx).await.map_err(db_error)?;
        }
        for plan_id in &args.engagement_plan_ids {
            if !unique.insert(("plan", plan_id.trim().to_owned())) {
                continue;
            }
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
                .bind(plan_id.trim()).bind(account_id).fetch_optional(&mut *tx).await.map_err(db_error)?;
            if valid.is_none() {
                return Err(rmcp::ErrorData::invalid_params(
                    "every engagement plan must be pending approval in account_id",
                    None,
                ));
            }
            sqlx::query("INSERT INTO daily_analysis_report_item (report_id,item_type,item_id) VALUES (?,'engagement_plan',?)")
                .bind(&report_id).bind(plan_id.trim()).execute(&mut *tx).await.map_err(db_error)?;
        }
        sqlx::query("INSERT INTO app_notification (id,kind,title,body,resource_type,resource_id) VALUES (lower(hex(randomblob(16))),'daily_report_ready','今日分析报告待确认',?,'daily_analysis_report',?)")
            .bind(format!("{} 条客户画像、{} 条群聊洞察、{} 个策略已汇总。",args.customer_insight_candidate_ids.len(),args.group_insight_candidate_ids.len(),args.engagement_plan_ids.len()))
            .bind(&report_id).execute(&mut *tx).await.map_err(db_error)?;
        let notify: Option<i64> = sqlx::query_scalar(
            "SELECT enabled FROM report_notification_setting WHERE account_id=?",
        )
        .bind(account_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?;
        let delivery_id = if notify == Some(1) {
            let id = uuid::Uuid::new_v4().simple().to_string();
            sqlx::query("INSERT INTO report_notification_delivery (id,report_id,event_type,status) VALUES (?,?,'ready_for_review','pending')")
                .bind(&id).bind(&report_id).execute(&mut *tx).await.map_err(db_error)?;
            Some(id)
        } else {
            None
        };
        tx.commit().await.map_err(db_error)?;
        let notification_status = if let Some(delivery_id) = delivery_id {
            match send_report_webhook(
                &self.pool,
                &delivery_id,
                account_id,
                title,
                &format!("{} 的分析报告已生成，等待整体确认发布。", report_date),
                content,
            )
            .await
            {
                Ok(()) => "sent",
                Err(_) => "failed",
            }
        } else {
            "disabled"
        };
        serde_json::to_string(&serde_json::json!({
            "reportId":report_id,"accountId":account_id,"reportDate":report_date,"status":"draft",
            "customerInsightCount":args.customer_insight_candidate_ids.len(),
            "groupInsightCount":args.group_insight_candidate_ids.len(),
            "engagementPlanCount":args.engagement_plan_ids.len(),
            "notificationStatus":notification_status,"publicationAuthorized":false,"sendingAuthorized":false
        })).map_err(json_error)
    }

    #[tool(
        description = "Build a bounded, evidence-first input for one group conversation. Returns chronological messages, sender identity when available, open group insights and a strict group-tracking contract. It never creates personal customer facts or sends replies."
    )]
    async fn get_group_analysis_context(
        &self,
        Parameters(args): Parameters<GroupAnalysisContextArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        let conversation = sqlx::query_as::<_, (String, String, Option<String>)>(
            "SELECT v.account_id,v.conversation_type,v.title FROM conversation v JOIN tracked_conversation t ON t.conversation_id=v.id AND t.enabled=1 WHERE v.id=?",
        )
        .bind(args.conversation_id.trim())
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?
        .ok_or_else(|| rmcp::ErrorData::invalid_params("conversation_id was not found", None))?;
        if conversation.1 != "group" {
            return Err(rmcp::ErrorData::invalid_params(
                "conversation_id must identify a group conversation",
                None,
            ));
        }
        ensure_analysis_run_target(
            &self.pool,
            &self.app_data_dir,
            &args.analysis_run_id,
            None,
            Some(args.conversation_id.trim()),
        )
        .await?;
        let limit = args.message_limit.unwrap_or(160).clamp(1, 300);
        let rows=sqlx::query_as::<_,(String,String,String,String,Option<String>,Option<String>,Option<String>,Option<String>)>(
            "SELECT m.id,m.direction,m.message_type,m.source_created_at,m.sender_contact_id,
                    COALESCE(NULLIF(TRIM(c.remark),''),NULLIF(TRIM(c.display_name),'')),
                    (SELECT o.id FROM message_observation o WHERE o.message_id=m.id ORDER BY o.observed_at DESC,o.id DESC LIMIT 1),
                    COALESCE((SELECT o.content_text FROM message_observation o WHERE o.message_id=m.id ORDER BY o.observed_at DESC,o.id DESC LIMIT 1),m.content_text)
               FROM message m LEFT JOIN contact c ON c.id=m.sender_contact_id
              WHERE m.conversation_id=? ORDER BY m.source_created_at DESC,m.id DESC LIMIT ?"
        ).bind(args.conversation_id.trim()).bind(limit).fetch_all(&self.pool).await.map_err(db_error)?;
        let mut messages=rows.into_iter().map(|(id,direction,kind,created,sender_id,sender_name,observation_id,content)|serde_json::json!({
            "messageId":id,"direction":direction,"messageType":kind,"sourceCreatedAt":created,
            "senderContactId":sender_id,"senderName":sender_name,"messageObservationId":observation_id,"content":content
        })).collect::<Vec<_>>();
        messages.reverse();
        let open=sqlx::query_as::<_,(String,String,String,f64,String)>(
            "SELECT id,candidate_type,description,confidence,review_status FROM group_insight_candidate WHERE conversation_id=? AND review_status IN ('pending','deferred') ORDER BY created_at DESC,id DESC LIMIT 100"
        ).bind(args.conversation_id.trim()).fetch_all(&self.pool).await.map_err(db_error)?;
        let existing=open.into_iter().map(|(id,kind,description,confidence,status)|serde_json::json!({
            "candidateId":id,"candidateType":kind,"description":description,"confidence":confidence,"reviewStatus":status
        })).collect::<Vec<_>>();
        serde_json::to_string(&serde_json::json!({
            "analysisRunId":args.analysis_run_id,
            "scope":{"conversationId":args.conversation_id,"accountId":conversation.0,"conversationType":"group","title":conversation.2},
            "messageCount":messages.len(),"messages":messages,"openGroupInsights":existing,
            "analysisContract":{"purpose":"Track useful group activity without treating group statements as personal customer facts.","rules":[
                "Use only candidate types: active_member, topic, unanswered_question, opportunity, risk, reply_suggestion.",
                "Every candidate must cite exact messageId values from this group conversation.",
                "An active_member observation describes visible participation only; do not infer identity, authority, intent, or private traits.",
                "A reply_suggestion is a pending draft for human review, never permission to send.",
                "Do not create or mutate customer facts, customer events, follow-up tasks, engagement plans, or delivery state."
            ]}
        })).map_err(json_error)
    }

    #[tool(
        description = "Submit 1-30 evidence-backed group tracking candidates atomically. Candidate types are active_member, topic, unanswered_question, opportunity, risk, and reply_suggestion. Reply suggestions remain review-only drafts and are never sent."
    )]
    async fn propose_group_insights(
        &self,
        Parameters(args): Parameters<ProposeGroupInsightsArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        if args.candidates.is_empty() || args.candidates.len() > 30 {
            return Err(rmcp::ErrorData::invalid_params(
                "provide 1-30 candidates",
                None,
            ));
        }
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let mut results = Vec::with_capacity(args.candidates.len());
        let mut created = 0usize;
        let mut duplicates = 0usize;
        for candidate in args.candidates {
            let conversation_id = candidate.conversation_id.trim();
            let analysis_run_id = candidate.analysis_run_id.as_deref().ok_or_else(|| {
                rmcp::ErrorData::invalid_params(
                    "analysis_run_id is required for every group insight; batch rolled back",
                    None,
                )
            })?;
            ensure_analysis_run_output(
                &self.pool,
                &self.app_data_dir,
                analysis_run_id,
                "group_insight",
                None,
                Some(conversation_id),
            )
            .await?;
            let kind = candidate.candidate_type.trim();
            let description = candidate.description.trim();
            if !matches!(
                kind,
                "active_member"
                    | "topic"
                    | "unanswered_question"
                    | "opportunity"
                    | "risk"
                    | "reply_suggestion"
            ) {
                return Err(rmcp::ErrorData::invalid_params(
                    "invalid group candidate_type; batch rolled back",
                    None,
                ));
            }
            if description.is_empty() || description.chars().count() > 2000 {
                return Err(rmcp::ErrorData::invalid_params(
                    "description must contain 1-2000 characters; batch rolled back",
                    None,
                ));
            }
            if !candidate.confidence.is_finite() || !(0.0..=1.0).contains(&candidate.confidence) {
                return Err(rmcp::ErrorData::invalid_params(
                    "confidence must be between 0 and 1; batch rolled back",
                    None,
                ));
            }
            let is_group: Option<i64> = sqlx::query_scalar(
                "SELECT 1 FROM conversation WHERE id=? AND conversation_type='group'",
            )
            .bind(conversation_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?;
            if is_group.is_none() {
                return Err(rmcp::ErrorData::invalid_params(
                    "every conversation_id must identify a group conversation; batch rolled back",
                    None,
                ));
            }
            let supporting = candidate
                .evidence_message_ids
                .iter()
                .map(|id| (id, "supporting"))
                .collect::<Vec<_>>();
            let contradicting = candidate
                .contradicting_evidence_message_ids
                .as_deref()
                .unwrap_or(&[])
                .iter()
                .map(|id| (id, "contradicting"))
                .collect::<Vec<_>>();
            let context = candidate
                .context_evidence_message_ids
                .as_deref()
                .unwrap_or(&[])
                .iter()
                .map(|id| (id, "context"))
                .collect::<Vec<_>>();
            let evidence = supporting
                .into_iter()
                .chain(contradicting)
                .chain(context)
                .collect::<Vec<_>>();
            if candidate.evidence_message_ids.is_empty() || evidence.len() > 50 {
                return Err(rmcp::ErrorData::invalid_params("each candidate requires 1-50 evidence IDs and at least one supporting ID; batch rolled back",None));
            }
            let mut unique = std::collections::HashSet::new();
            if evidence
                .iter()
                .any(|(id, _)| id.trim().is_empty() || !unique.insert(id.trim().to_owned()))
            {
                return Err(rmcp::ErrorData::invalid_params(
                    "evidence IDs must be non-empty and unique across roles; batch rolled back",
                    None,
                ));
            }
            for (message_id, _) in &evidence {
                let valid: Option<i64> =
                    sqlx::query_scalar("SELECT 1 FROM message WHERE id=? AND conversation_id=?")
                        .bind(message_id.trim())
                        .bind(conversation_id)
                        .fetch_optional(&mut *tx)
                        .await
                        .map_err(db_error)?;
                if valid.is_none() {
                    return Err(rmcp::ErrorData::invalid_params("every evidence message must belong to the target group conversation; batch rolled back",None));
                }
            }
            let duplicate:Option<String>=sqlx::query_scalar("SELECT id FROM group_insight_candidate WHERE conversation_id=? AND candidate_type=? AND lower(trim(description))=lower(trim(?)) AND review_status IN ('pending','deferred') ORDER BY created_at DESC,id LIMIT 1")
                .bind(conversation_id).bind(kind).bind(description).fetch_optional(&mut *tx).await.map_err(db_error)?;
            if let Some(id) = duplicate {
                duplicates += 1;
                results.push(serde_json::json!({"status":"duplicate","id":id,"conversationId":conversation_id,"candidateType":kind}));
                continue;
            }
            let id: String = sqlx::query_scalar("SELECT lower(hex(randomblob(16)))")
                .fetch_one(&mut *tx)
                .await
                .map_err(db_error)?;
            sqlx::query("INSERT INTO group_insight_candidate (id,conversation_id,analysis_run_id,candidate_type,description,confidence) VALUES (?,?,?,?,?,?)")
                .bind(&id).bind(conversation_id).bind(candidate.analysis_run_id.as_deref()).bind(kind).bind(description).bind(candidate.confidence).execute(&mut *tx).await.map_err(db_error)?;
            for (message_id, role) in &evidence {
                sqlx::query("INSERT INTO group_insight_candidate_evidence (candidate_id,message_id,message_observation_id,evidence_role,excerpt) VALUES (?,?,(SELECT id FROM message_observation WHERE message_id=? ORDER BY observed_at DESC,id DESC LIMIT 1),?,(SELECT substr(COALESCE(content_text,''),1,240) FROM message WHERE id=?))")
                    .bind(&id).bind(message_id.trim()).bind(message_id.trim()).bind(role).bind(message_id.trim()).execute(&mut *tx).await.map_err(db_error)?;
            }
            sqlx::query("INSERT INTO group_insight_candidate_history (id,candidate_id,action,new_status,note) VALUES (lower(hex(randomblob(16))),?,'created','pending','Group insight proposed from source messages')")
                .bind(&id).execute(&mut *tx).await.map_err(db_error)?;
            created += 1;
            results.push(serde_json::json!({"status":"created","id":id,"conversationId":conversation_id,"candidateType":kind,"reviewStatus":"pending","evidenceCount":evidence.len()}));
        }
        tx.commit().await.map_err(db_error)?;
        serde_json::to_string(&serde_json::json!({"count":results.len(),"created":created,"duplicates":duplicates,"results":results,"atomic":true,"sendingAuthorized":false})).map_err(json_error)
    }

    #[tool(
        description = "Start an auditable local analysis run scoped to a contact or conversation. Returns an analysis_run_id that can be attached to every proposed insight candidate."
    )]
    async fn start_customer_analysis_run(
        &self,
        Parameters(args): Parameters<StartCustomerAnalysisRunArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        let scope_type = args.scope_type.trim();
        let scope_id = args.scope_id.trim();
        let analysis_type = args.analysis_type.trim();
        if !matches!(scope_type, "contact" | "conversation") || scope_id.is_empty() {
            return Err(rmcp::ErrorData::invalid_params(
                "scope_type must be contact or conversation and scope_id must not be empty",
                None,
            ));
        }
        if analysis_type.is_empty()
            || analysis_type.len() > 64
            || !analysis_type
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(rmcp::ErrorData::invalid_params(
                "analysis_type must be a 1-64 character identifier",
                None,
            ));
        }
        if args
            .model_provider
            .as_deref()
            .map(|v| v.chars().count() > 80)
            .unwrap_or(false)
            || args
                .model_name
                .as_deref()
                .map(|v| v.chars().count() > 120)
                .unwrap_or(false)
        {
            return Err(rmcp::ErrorData::invalid_params(
                "model metadata exceeds its length limit",
                None,
            ));
        }
        let settings = wxflow_core::analysis_config::load_settings(&self.app_data_dir)
            .map_err(|error| rmcp::ErrorData::internal_error(error, None))?;
        let task = settings
            .tasks
            .iter()
            .find(|task| task.enabled && task.id == analysis_type)
            .ok_or_else(|| {
                rmcp::ErrorData::invalid_params("analysis_type is not an enabled user task", None)
            })?;
        let scope_kind = tracked_scope_kind(&self.pool, scope_type, scope_id)
            .await
            .map_err(db_error)?;
        if scope_kind.as_deref() != Some(task.target_kind.as_str()) {
            return Err(rmcp::ErrorData::invalid_params(
                "analysis scope is not tracked or does not match the task target type",
                None,
            ));
        }
        let id: String = sqlx::query_scalar("SELECT lower(hex(randomblob(16)))")
            .fetch_one(&self.pool)
            .await
            .map_err(db_error)?;
        sqlx::query("INSERT INTO analysis_run (id,scope_type,scope_id,analysis_type,status,model_provider,model_name) VALUES (?,?,?,?,'running',?,?)")
            .bind(&id).bind(scope_type).bind(scope_id).bind(analysis_type).bind(args.model_provider.as_deref()).bind(args.model_name.as_deref())
            .execute(&self.pool).await.map_err(db_error)?;
        Ok(serde_json::json!({"analysisRunId":id,"scopeType":scope_type,"scopeId":scope_id,"analysisType":analysis_type,"status":"running"}).to_string())
    }

    #[tool(
        description = "Finish a running analysis run as completed, failed, or cancelled. Failure details are bounded and retained locally."
    )]
    async fn finish_customer_analysis_run(
        &self,
        Parameters(args): Parameters<FinishCustomerAnalysisRunArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        if !matches!(args.status.as_str(), "completed" | "failed" | "cancelled") {
            return Err(rmcp::ErrorData::invalid_params(
                "status must be completed, failed, or cancelled",
                None,
            ));
        }
        if args
            .error_summary
            .as_deref()
            .map(|v| v.chars().count() > 1000)
            .unwrap_or(false)
        {
            return Err(rmcp::ErrorData::invalid_params(
                "error_summary must be at most 1000 characters",
                None,
            ));
        }
        let result=sqlx::query("UPDATE analysis_run SET status=?,completed_at=CURRENT_TIMESTAMP,error_summary=? WHERE id=? AND status='running'")
            .bind(&args.status).bind(args.error_summary.as_deref()).bind(args.analysis_run_id.trim()).execute(&self.pool).await.map_err(db_error)?;
        if result.rows_affected() != 1 {
            return Err(rmcp::ErrorData::invalid_params(
                "analysis run was not found or is no longer running",
                None,
            ));
        }
        Ok(serde_json::json!({"analysisRunId":args.analysis_run_id,"status":args.status,"finished":true}).to_string())
    }

    #[tool(
        description = "Return a local customer workspace view with identity, facts, events, follow-up tasks and recent related conversations."
    )]
    async fn get_customer_context(
        &self,
        Parameters(args): Parameters<ContactIdArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        let contact = sqlx::query_as::<
            _,
            (
                String,
                String,
                String,
                String,
                Option<String>,
                String,
                Option<String>,
            ),
        >(
            "SELECT c.id,c.account_id,c.source_contact_id,c.display_name,c.remark,c.contact_type,
                    (SELECT NULLIF(TRIM(json_extract(o.metadata_json,'$.alias')),'')
                       FROM contact_source_observation o WHERE o.contact_id=c.id
                      ORDER BY o.observed_at DESC,o.id DESC LIMIT 1)
               FROM contact c WHERE c.id=?",
        )
        .bind(&args.contact_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?
        .ok_or_else(|| rmcp::ErrorData::invalid_params("contact_id was not found", None))?;
        ensure_individual_contact_type(&contact.5)?;
        let facts=sqlx::query_as::<_,(String,String,String,String,f64,String,String)>("SELECT id,fact_key,fact_value,evidence_kind,confidence,review_state,lifecycle_state FROM customer_fact WHERE contact_id=? ORDER BY updated_at DESC")
            .bind(&args.contact_id).fetch_all(&self.pool).await.map_err(db_error)?;
        let mut fact_items = Vec::new();
        for (id, key, value, kind, confidence, review, lifecycle) in facts {
            let evidence=sqlx::query_as::<_,(String,String,Option<String>,Option<String>,Option<String>,Option<String>)>(
                "SELECT e.message_id,e.evidence_role,e.excerpt,m.source_created_at,e.message_observation_id,m.content_text
                 FROM customer_fact_evidence e
                 JOIN message m ON m.id=e.message_id
                 JOIN conversation v ON v.id=m.conversation_id
                 WHERE e.fact_id=? AND v.account_id=? AND m.sender_contact_id=?
                 ORDER BY m.source_created_at,e.message_id"
            ).bind(&id).bind(&contact.1).bind(&args.contact_id).fetch_all(&self.pool).await.map_err(db_error)?;
            fact_items.push(serde_json::json!({
                "id":id,"factKey":key,"factValue":value,"evidenceKind":kind,
                "confidence":confidence,"reviewState":review,"lifecycleState":lifecycle,
                "evidence":evidence.into_iter().map(|(message_id,role,excerpt,created_at,observation_id,content)|serde_json::json!({
                    "messageId":message_id,"messageObservationId":observation_id,
                    "evidenceRole":role,"excerpt":excerpt,"sourceContent":content,
                    "sourceCreatedAt":created_at
                })).collect::<Vec<_>>()
            }));
        }
        let events=sqlx::query_as::<_,(String,String,String,String,String)>("SELECT id,event_type,description,occurred_at,status FROM customer_event WHERE contact_id=? ORDER BY occurred_at DESC LIMIT 100")
            .bind(&args.contact_id).fetch_all(&self.pool).await.map_err(db_error)?;
        let mut event_items = Vec::new();
        for (id, kind, description, occurred, status) in events {
            let evidence=sqlx::query_as::<_,(String,Option<String>,Option<String>,Option<String>,Option<String>)>(
                "SELECT e.message_id,e.excerpt,m.source_created_at,e.message_observation_id,m.content_text
                 FROM customer_event_evidence e
                 JOIN message m ON m.id=e.message_id
                 JOIN conversation v ON v.id=m.conversation_id
                 WHERE e.event_id=? AND v.account_id=? AND m.sender_contact_id=?
                 ORDER BY m.source_created_at,e.message_id"
            ).bind(&id).bind(&contact.1).bind(&args.contact_id).fetch_all(&self.pool).await.map_err(db_error)?;
            event_items.push(serde_json::json!({
                "id":id,"eventType":kind,"description":description,"occurredAt":occurred,"status":status,
                "evidence":evidence.into_iter().map(|(message_id,excerpt,created_at,observation_id,content)|serde_json::json!({
                    "messageId":message_id,"messageObservationId":observation_id,
                    "excerpt":excerpt,"sourceContent":content,"sourceCreatedAt":created_at
                })).collect::<Vec<_>>()
            }));
        }
        let candidates=sqlx::query_as::<_,(String,Option<String>,String,String,f64,String,String,Option<String>)>(
            "SELECT id,conversation_id,candidate_type,description,confidence,review_status,created_at,reviewed_at FROM customer_insight_candidate WHERE contact_id=? ORDER BY created_at DESC,id DESC LIMIT 100"
        ).bind(&args.contact_id).fetch_all(&self.pool).await.map_err(db_error)?;
        let mut candidate_items = Vec::new();
        for (id, conversation_id, kind, description, confidence, status, created, reviewed) in
            candidates
        {
            let evidence=sqlx::query_as::<_,(String,String,Option<String>,Option<String>,Option<String>,Option<String>)>(
                "SELECT e.message_id,e.evidence_role,e.excerpt,e.message_observation_id,m.content_text,m.source_created_at FROM customer_insight_candidate_evidence e JOIN message m ON m.id=e.message_id JOIN conversation v ON v.id=m.conversation_id WHERE e.candidate_id=? AND v.account_id=? ORDER BY m.source_created_at,e.message_id"
            ).bind(&id).bind(&contact.1).fetch_all(&self.pool).await.map_err(db_error)?;
            candidate_items.push(serde_json::json!({"id":id,"conversationId":conversation_id,"candidateType":kind,"description":description,"confidence":confidence,"reviewStatus":status,"createdAt":created,"reviewedAt":reviewed,"evidence":evidence.into_iter().map(|(message_id,role,excerpt,observation,content,source_created_at)|serde_json::json!({"messageId":message_id,"evidenceRole":role,"excerpt":excerpt,"messageObservationId":observation,"sourceContent":content,"sourceCreatedAt":source_created_at})).collect::<Vec<_>>()}));
        }
        let tasks=sqlx::query_as::<_,(String,String,String,Option<String>,String)>("SELECT id,title,rationale,due_at,status FROM followup_task WHERE contact_id=? ORDER BY due_at LIMIT 100")
            .bind(&args.contact_id).fetch_all(&self.pool).await.map_err(db_error)?;
        let conversations=sqlx::query_as::<_,(String,String,Option<String>,Option<String>)>("SELECT c.id,c.conversation_type,c.title,c.last_message_at FROM conversation c JOIN message m ON m.conversation_id=c.id WHERE c.account_id=? AND (m.sender_contact_id=? OR c.source_conversation_id=(SELECT source_contact_id FROM contact WHERE id=?)) GROUP BY c.id ORDER BY c.last_message_at DESC LIMIT 50")
            .bind(&contact.1).bind(&args.contact_id).bind(&args.contact_id).fetch_all(&self.pool).await.map_err(db_error)?;
        serde_json::to_string(&serde_json::json!({
            "contact":{"id":contact.0,"accountId":contact.1,"sourceContactId":contact.2,
                "wechatId":contact.6,"displayName":contact.3,"remark":contact.4,"contactType":contact.5},
            "facts":fact_items,
            "events":event_items,
            "insightCandidates":candidate_items,
            "followupTasks":tasks.into_iter().map(|(id,title,rationale,due,status)|serde_json::json!({"id":id,"title":title,"rationale":rationale,"dueAt":due,"status":status})).collect::<Vec<_>>(),
            "conversations":conversations.into_iter().map(|(id,kind,title,last)|serde_json::json!({"id":id,"conversationType":kind,"title":title,"lastMessageAt":last})).collect::<Vec<_>>()
        })).map_err(json_error)
    }

    #[tool(
        description = "List the full audit history for one customer fact, including prior/current values, review state, lifecycle state, action, note and change time."
    )]
    async fn list_customer_fact_history(
        &self,
        Parameters(args): Parameters<FactIdArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        ensure_individual_fact_contact(&self.pool, &args.fact_id).await?;
        let rows=sqlx::query_as::<_,(String,String,Option<String>,Option<String>,Option<String>,Option<String>,Option<String>,Option<String>,Option<String>,String)>(
            "SELECT id,action,previous_fact_value,new_fact_value,previous_review_state,new_review_state,previous_lifecycle_state,new_lifecycle_state,note,changed_at FROM customer_fact_history WHERE fact_id=? ORDER BY changed_at"
        ).bind(&args.fact_id).fetch_all(&self.pool).await.map_err(db_error)?;
        let items:Vec<serde_json::Value>=rows.into_iter().map(|(id,action,old_value,new_value,old_review,new_review,old_lifecycle,new_lifecycle,note,changed_at)|serde_json::json!({
            "id":id,"action":action,"previousFactValue":old_value,"newFactValue":new_value,
            "previousReviewState":old_review,"newReviewState":new_review,
            "previousLifecycleState":old_lifecycle,"newLifecycleState":new_lifecycle,"note":note,"changedAt":changed_at
        })).collect();
        serde_json::to_string(&items).map_err(json_error)
    }

    #[tool(
        description = "List the append-only status history for a customer event, including its creation and every status transition."
    )]
    async fn list_customer_event_history(
        &self,
        Parameters(args): Parameters<EventIdArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        ensure_individual_event(&self.pool, &args.event_id).await?;
        let rows = sqlx::query_as::<
            _,
            (
                String,
                String,
                Option<String>,
                String,
                Option<String>,
                String,
            ),
        >(
            "SELECT id,action,previous_status,new_status,note,changed_at
             FROM customer_event_history WHERE event_id=? ORDER BY changed_at,id",
        )
        .bind(&args.event_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        let items:Vec<serde_json::Value>=rows.into_iter().map(|(id,action,previous,new,note,changed)|serde_json::json!({
            "id":id,"action":action,"previousStatus":previous,"newStatus":new,"note":note,"changedAt":changed
        })).collect();
        serde_json::to_string(&items).map_err(json_error)
    }

    #[tool(
        description = "List the append-only history of a follow-up task, including status and due-date changes."
    )]
    async fn list_followup_task_history(
        &self,
        Parameters(args): Parameters<TaskIdArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        ensure_individual_task(&self.pool, &args.task_id).await?;
        let rows = sqlx::query_as::<
            _,
            (
                String,
                String,
                Option<String>,
                String,
                Option<String>,
                Option<String>,
                Option<String>,
                String,
            ),
        >(
            "SELECT id,action,previous_status,new_status,previous_due_at,new_due_at,note,changed_at
             FROM followup_task_history WHERE task_id=? ORDER BY changed_at,id",
        )
        .bind(&args.task_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        let items:Vec<serde_json::Value>=rows.into_iter().map(|(id,action,previous_status,new_status,previous_due,new_due,note,changed)|serde_json::json!({
            "id":id,"action":action,"previousStatus":previous_status,"newStatus":new_status,
            "previousDueAt":previous_due,"newDueAt":new_due,"note":note,"changedAt":changed
        })).collect();
        serde_json::to_string(&items).map_err(json_error)
    }

    #[tool(
        description = "Change a customer event status to open, resolved or cancelled. The event and its evidence remain stored."
    )]
    async fn update_customer_event(
        &self,
        Parameters(args): Parameters<UpdateCustomerEventArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        CustomerStore::new(self.pool.clone())
            .update_event_status(&args.event_id, &args.status)
            .await
            .map_err(|e| rmcp::ErrorData::invalid_params(e.to_string(), None))?;
        Ok(
            serde_json::json!({"eventId":args.event_id,"status":args.status,"updated":true})
                .to_string(),
        )
    }
}

async fn ensure_individual_event(pool: &SqlitePool, event_id: &str) -> Result<(), rmcp::ErrorData> {
    let contact_type: Option<String> = sqlx::query_scalar(
        "SELECT c.contact_type FROM customer_event e JOIN contact c ON c.id=e.contact_id WHERE e.id=?"
    ).bind(event_id.trim()).fetch_optional(pool).await.map_err(db_error)?;
    let contact_type = contact_type
        .ok_or_else(|| rmcp::ErrorData::invalid_params("event_id was not found", None))?;
    ensure_individual_contact_type(&contact_type)
}

async fn tracked_scope_kind(
    pool: &SqlitePool,
    scope_type: &str,
    scope_id: &str,
) -> Result<Option<String>, sqlx::Error> {
    if scope_type == "contact" {
        sqlx::query_scalar(
            "SELECT v.conversation_type
               FROM contact c
               JOIN conversation v ON v.account_id=c.account_id AND v.source_conversation_id=c.source_contact_id
               JOIN tracked_conversation t ON t.conversation_id=v.id AND t.enabled=1
              WHERE c.id=? AND c.contact_type='individual' AND v.conversation_type='direct'
              ORDER BY v.last_message_at DESC,v.id LIMIT 1",
        )
        .bind(scope_id)
        .fetch_optional(pool)
        .await
    } else if scope_type == "conversation" {
        sqlx::query_scalar(
            "SELECT v.conversation_type FROM conversation v
               JOIN tracked_conversation t ON t.conversation_id=v.id AND t.enabled=1
              WHERE v.id=? AND v.conversation_type IN ('direct','group')",
        )
        .bind(scope_id)
        .fetch_optional(pool)
        .await
    } else {
        Ok(None)
    }
}

async fn ensure_analysis_run_output(
    pool: &SqlitePool,
    app_data_dir: &std::path::Path,
    run_id: &str,
    output: &str,
    contact_id: Option<&str>,
    conversation_id: Option<&str>,
) -> Result<(), rmcp::ErrorData> {
    let task =
        ensure_analysis_run_target(pool, app_data_dir, run_id, contact_id, conversation_id).await?;
    if !task.outputs.iter().any(|allowed| allowed == output) {
        return Err(rmcp::ErrorData::invalid_params(
            format!("analysis task does not allow {output}"),
            None,
        ));
    }
    Ok(())
}

async fn ensure_analysis_run_target(
    pool: &SqlitePool,
    app_data_dir: &std::path::Path,
    run_id: &str,
    contact_id: Option<&str>,
    conversation_id: Option<&str>,
) -> Result<wxflow_core::analysis_config::UserAnalysisTask, rmcp::ErrorData> {
    let run = sqlx::query_as::<_, (String, String, String, String)>(
        "SELECT scope_type,scope_id,analysis_type,status FROM analysis_run WHERE id=?",
    )
    .bind(run_id.trim())
    .fetch_optional(pool)
    .await
    .map_err(db_error)?
    .ok_or_else(|| rmcp::ErrorData::invalid_params("analysis_run_id was not found", None))?;
    if run.3 != "running" {
        return Err(rmcp::ErrorData::invalid_params(
            "analysis_run_id is no longer running",
            None,
        ));
    }
    let settings = wxflow_core::analysis_config::load_settings(app_data_dir)
        .map_err(|error| rmcp::ErrorData::internal_error(error, None))?;
    let task = settings
        .tasks
        .iter()
        .find(|task| task.enabled && task.id == run.2)
        .cloned()
        .ok_or_else(|| {
            rmcp::ErrorData::invalid_params("analysis task is disabled or missing", None)
        })?;
    let current_kind = tracked_scope_kind(pool, &run.0, &run.1)
        .await
        .map_err(db_error)?;
    if current_kind.as_deref() != Some(task.target_kind.as_str()) {
        return Err(rmcp::ErrorData::invalid_params(
            "analysis target is no longer tracked or no longer matches the task",
            None,
        ));
    }
    let same_target = match run.0.as_str() {
        "contact" => contact_id.is_some_and(|value| value.trim() == run.1),
        "conversation" => conversation_id.is_some_and(|value| value.trim() == run.1),
        _ => false,
    };
    if !same_target {
        return Err(rmcp::ErrorData::invalid_params(
            "analysis output target does not match analysis_run_id",
            None,
        ));
    }
    Ok(task)
}

async fn ensure_individual_task(pool: &SqlitePool, task_id: &str) -> Result<(), rmcp::ErrorData> {
    let contact_type: Option<String> = sqlx::query_scalar(
        "SELECT c.contact_type FROM followup_task t JOIN contact c ON c.id=t.contact_id WHERE t.id=?"
    ).bind(task_id.trim()).fetch_optional(pool).await.map_err(db_error)?;
    let contact_type = contact_type
        .ok_or_else(|| rmcp::ErrorData::invalid_params("task_id was not found", None))?;
    ensure_individual_contact_type(&contact_type)
}

async fn ensure_individual_contact(
    pool: &SqlitePool,
    contact_id: &str,
) -> Result<(), rmcp::ErrorData> {
    let contact_type: Option<String> =
        sqlx::query_scalar("SELECT contact_type FROM contact WHERE id = ?")
            .bind(contact_id.trim())
            .fetch_optional(pool)
            .await
            .map_err(db_error)?;
    let contact_type = contact_type
        .ok_or_else(|| rmcp::ErrorData::invalid_params("contact_id was not found", None))?;
    ensure_individual_contact_type(&contact_type)
}

async fn ensure_individual_fact_contact(
    pool: &SqlitePool,
    fact_id: &str,
) -> Result<(), rmcp::ErrorData> {
    let contact_type: Option<String> = sqlx::query_scalar(
        "SELECT c.contact_type FROM customer_fact f JOIN contact c ON c.id=f.contact_id WHERE f.id=?"
    ).bind(fact_id.trim()).fetch_optional(pool).await.map_err(db_error)?;
    let contact_type = contact_type
        .ok_or_else(|| rmcp::ErrorData::invalid_params("fact_id was not found", None))?;
    ensure_individual_contact_type(&contact_type)
}

fn ensure_individual_contact_type(contact_type: &str) -> Result<(), rmcp::ErrorData> {
    let normalized = contact_type.trim().to_ascii_lowercase();
    if matches!(
        normalized.as_str(),
        "group"
            | "chatroom"
            | "group_chat"
            | "official"
            | "official_account"
            | "service_account"
            | "subscription_account"
    ) {
        return Err(rmcp::ErrorData::invalid_params(
            "group chats and official accounts cannot be managed as individual customers",
            None,
        ));
    }
    Ok(())
}

async fn health() -> &'static str {
    "ok"
}

async fn require_token(
    State(expected): State<Arc<str>>,
    request: Request<axum::body::Body>,
    next: Next,
) -> Response {
    let supplied = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));

    let authorized = supplied
        .map(|value| expected.as_bytes().ct_eq(value.as_bytes()).into())
        .unwrap_or(false);

    if !authorized {
        return StatusCode::UNAUTHORIZED.into_response();
    }

    next.run(request).await
}

/// Starts a loopback-only MCP Streamable HTTP endpoint on an OS-assigned port.
/// The caller owns the returned shutdown sender and should signal it on app exit.
pub async fn start(
    pool: SqlitePool,
    sync_store: SyncStore,
    token: String,
    app_data_dir: PathBuf,
) -> Result<(SocketAddr, oneshot::Sender<()>), Box<dyn std::error::Error + Send + Sync>> {
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true);

    let service = StreamableHttpService::new(
        move || {
            Ok(WxflowMcp::new(
                pool.clone(),
                sync_store.clone(),
                app_data_dir.clone(),
            ))
        },
        LocalSessionManager::default().into(),
        config,
    );

    let token: Arc<str> = Arc::from(token);
    let mcp_routes = Router::new()
        .route_service("/mcp", service)
        .route_layer(middleware::from_fn_with_state(token, require_token));

    let app = Router::new()
        .route("/health", get(health))
        .merge(mcp_routes);

    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let address = listener.local_addr()?;
    let (shutdown_tx, shutdown_rx) = oneshot::channel();

    tokio::spawn(async move {
        let result = axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = shutdown_rx.await;
            })
            .await;
        if let Err(error) = result {
            eprintln!("wxflow local MCP server stopped: {error}");
        }
    });

    Ok((address, shutdown_tx))
}

fn db_error(error: sqlx::Error) -> rmcp::ErrorData {
    rmcp::ErrorData::internal_error(format!("local database query failed: {error}"), None)
}

fn json_error(error: serde_json::Error) -> rmcp::ErrorData {
    rmcp::ErrorData::internal_error(format!("failed to serialize local result: {error}"), None)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn seed_analysis_scope(pool: &SqlitePool) {
        sqlx::query("INSERT INTO source_instance (id,source_type,display_name,platform) VALUES ('source-1','wechat-native','本机微信','any')")
            .execute(pool).await.unwrap();
        sqlx::query("INSERT INTO source_account (id,source_type,source_instance_id,source_account_id,display_name) VALUES ('account-1','wechat-native','source-1','wxid-self','测试账号')")
            .execute(pool).await.unwrap();
        sqlx::query("INSERT INTO contact (id,account_id,source_contact_id,display_name,contact_type) VALUES ('contact-1','account-1','wxid-customer-1','客户甲','individual'),('contact-2','account-1','wxid-customer-2','客户乙','individual')")
            .execute(pool).await.unwrap();
        sqlx::query("INSERT INTO contact_source_observation (id,contact_id,source_type,metadata_json) VALUES ('contact-observation-1','contact-1','wechat-native','{\"alias\":\"customer_one\"}'),('contact-observation-2','contact-2','wechat-native','{\"alias\":\"customer_two\"}')")
            .execute(pool).await.unwrap();
        sqlx::query("INSERT INTO conversation (id,account_id,source_conversation_id,conversation_type,title) VALUES ('conversation-1','account-1','wxid-customer-1','direct','客户甲'),('conversation-2','account-1','wxid-customer-2','direct','客户乙'),('group-1','account-1','family@chatroom','group','客户交流群')")
            .execute(pool).await.unwrap();
        sqlx::query("INSERT INTO tracked_conversation (conversation_id,tracking_kind,enabled) VALUES ('conversation-1','direct',1),('group-1','group',1)")
            .execute(pool).await.unwrap();
        sqlx::query("INSERT INTO message (id,conversation_id,source_message_id,sender_contact_id,direction,message_type,content_text,source_created_at) VALUES ('message-1','conversation-1','msg-1','contact-1','inbound','text','下周给我报价','2026-12-20T09:00:00+08:00'),('message-2','conversation-2','msg-2','contact-2','inbound','text','另一个客户的消息','2026-12-20T10:00:00+08:00'),('group-message-1','group-1','msg-3',NULL,'inbound','text','群里有人跟进吗','2026-12-20T11:00:00+08:00')")
            .execute(pool).await.unwrap();
    }

    #[tokio::test]
    async fn analysis_task_config_exposes_diagnosis_and_assignment_without_running_a_model() {
        let app_data_dir =
            std::env::temp_dir().join(format!("wxflow-analysis-config-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&app_data_dir).unwrap();
        let database = wxflow_core::LocalDatabase::connect(app_data_dir.join("wxflow.sqlite3"))
            .await
            .unwrap();
        let pool = database.pool();
        let sync_store = SyncStore::new(pool.clone());
        let settings = wxflow_core::analysis_config::AnalysisTaskSettings {
            tasks: wxflow_core::analysis_config::default_analysis_tasks()
                .into_iter()
                .map(|mut task| {
                    task.enabled = task.id == "customer_followup";
                    task.analysis_window = "last_24_hours".to_owned();
                    task.preferred_local_time = Some("08:30".to_owned());
                    task
                })
                .collect(),
            enabled_task_ids: vec!["customer_followup".to_owned()],
            analysis_window: "last_24_hours".to_owned(),
            preferred_run_time: "08:30".to_owned(),
            enabled_rule_ids: vec!["humanizer-zh".to_owned()],
            custom_rules: Vec::new(),
        };
        wxflow_core::analysis_config::save_settings(&app_data_dir, settings).unwrap();

        let server = WxflowMcp::new(pool, sync_store, app_data_dir.clone());
        let text = server
            .get_analysis_task_config(Parameters(AnalysisTaskConfigArgs { account_id: None }))
            .await
            .unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();

        assert_eq!(value["executionOwner"], "external_ai_client");
        assert_eq!(value["wxflowRunsModel"], false);
        assert_eq!(value["enabledDiagnoses"][0]["id"], "customer_followup");
        assert_eq!(value["messageWindow"]["id"], "last_24_hours");
        assert_eq!(
            value["writingRules"]["appliesOnlyTo"],
            "reply_and_engagement_drafts"
        );
        assert_eq!(value["writingRules"]["mustNotInfluenceDiagnosis"], true);
        assert!(value["taskAssignment"]["customerFollowup"]
            .as_str()
            .unwrap()
            .contains("follow-up task"));

        drop(server);
        drop(database);
        let _ = std::fs::remove_dir_all(app_data_dir);
    }

    #[tokio::test]
    async fn analysis_workflow_enforces_tracking_outputs_evidence_and_deduplication() {
        let app_data_dir =
            std::env::temp_dir().join(format!("wxflow-analysis-scope-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&app_data_dir).unwrap();
        let database = wxflow_core::LocalDatabase::connect(app_data_dir.join("wxflow.sqlite3"))
            .await
            .unwrap();
        let pool = database.pool();
        seed_analysis_scope(&pool).await;
        wxflow_core::analysis_config::save_settings(
            &app_data_dir,
            wxflow_core::analysis_config::AnalysisTaskSettings::default(),
        )
        .unwrap();
        let server = WxflowMcp::new(
            pool.clone(),
            SyncStore::new(pool.clone()),
            app_data_dir.clone(),
        );

        let work_plan = server
            .get_analysis_work_plan(Parameters(AnalysisTaskConfigArgs {
                account_id: Some("account-1".to_owned()),
            }))
            .await
            .unwrap();
        let work_plan: serde_json::Value = serde_json::from_str(&work_plan).unwrap();
        let profile_job = work_plan["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|job| job["task"]["id"] == "customer_profile")
            .unwrap();
        assert_eq!(profile_job["targets"].as_array().unwrap().len(), 1);
        assert_eq!(
            profile_job["targets"][0]["conversationId"],
            "conversation-1"
        );
        assert_eq!(
            profile_job["executionContract"]["aiMayOperateWechat"],
            false
        );

        let wrong_type = server
            .start_customer_analysis_run(Parameters(StartCustomerAnalysisRunArgs {
                scope_type: "contact".to_owned(),
                scope_id: "contact-1".to_owned(),
                analysis_type: "group_tracking".to_owned(),
                model_provider: None,
                model_name: None,
            }))
            .await;
        assert!(
            wrong_type.is_err(),
            "group tasks must not start on a customer"
        );

        let profile_run = server
            .start_customer_analysis_run(Parameters(StartCustomerAnalysisRunArgs {
                scope_type: "contact".to_owned(),
                scope_id: "contact-1".to_owned(),
                analysis_type: "customer_profile".to_owned(),
                model_provider: None,
                model_name: None,
            }))
            .await
            .unwrap();
        let profile_run: serde_json::Value = serde_json::from_str(&profile_run).unwrap();
        let unauthorized = server
            .create_followup_task(Parameters(CreateFollowupTaskArgs {
                analysis_run_id: profile_run["analysisRunId"].as_str().unwrap().to_owned(),
                contact_id: "contact-1".to_owned(),
                related_conversation_id: Some("conversation-1".to_owned()),
                related_event_id: None,
                title: "发送报价".to_owned(),
                rationale: "客户要求报价".to_owned(),
                suggested_action: "准备报价".to_owned(),
                due_at: None,
                evidence_message_ids: vec!["message-1".to_owned()],
            }))
            .await;
        assert!(
            unauthorized.is_err(),
            "profile-only runs must not create tasks"
        );

        let followup_run = server
            .start_customer_analysis_run(Parameters(StartCustomerAnalysisRunArgs {
                scope_type: "contact".to_owned(),
                scope_id: "contact-1".to_owned(),
                analysis_type: "customer_followup".to_owned(),
                model_provider: None,
                model_name: None,
            }))
            .await
            .unwrap();
        let followup_run: serde_json::Value = serde_json::from_str(&followup_run).unwrap();
        let followup_run_id = followup_run["analysisRunId"].as_str().unwrap().to_owned();
        let cross_customer = server
            .create_followup_task(Parameters(CreateFollowupTaskArgs {
                analysis_run_id: followup_run_id.clone(),
                contact_id: "contact-1".to_owned(),
                related_conversation_id: Some("conversation-1".to_owned()),
                related_event_id: None,
                title: "发送报价".to_owned(),
                rationale: "客户要求报价".to_owned(),
                suggested_action: "准备报价".to_owned(),
                due_at: None,
                evidence_message_ids: vec!["message-2".to_owned()],
            }))
            .await;
        assert!(
            cross_customer.is_err(),
            "evidence from another customer must fail"
        );

        let create_args = || CreateFollowupTaskArgs {
            analysis_run_id: followup_run_id.clone(),
            contact_id: "contact-1".to_owned(),
            related_conversation_id: Some("conversation-1".to_owned()),
            related_event_id: None,
            title: "发送报价".to_owned(),
            rationale: "客户要求报价".to_owned(),
            suggested_action: "准备报价".to_owned(),
            due_at: None,
            evidence_message_ids: vec!["message-1".to_owned()],
        };
        let created = server
            .create_followup_task(Parameters(create_args()))
            .await
            .unwrap();
        let created: serde_json::Value = serde_json::from_str(&created).unwrap();
        assert_eq!(created["status"], "suggested");
        let stored_run: String =
            sqlx::query_scalar("SELECT analysis_run_id FROM followup_task WHERE id=?")
                .bind(created["id"].as_str().unwrap())
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(stored_run, followup_run_id);
        let duplicate = server
            .create_followup_task(Parameters(create_args()))
            .await
            .unwrap();
        let duplicate: serde_json::Value = serde_json::from_str(&duplicate).unwrap();
        assert_eq!(duplicate["duplicate"], true);

        sqlx::query(
            "UPDATE tracked_conversation SET enabled=0 WHERE conversation_id='conversation-1'",
        )
        .execute(&pool)
        .await
        .unwrap();
        let stale_context = server
            .get_customer_analysis_context(Parameters(CustomerAnalysisContextArgs {
                analysis_run_id: followup_run_id.clone(),
                contact_id: "contact-1".to_owned(),
                conversation_id: Some("conversation-1".to_owned()),
                message_limit: Some(20),
            }))
            .await;
        assert!(
            stale_context.is_err(),
            "untracked customers must reject stale runs"
        );

        drop(server);
        drop(database);
        let _ = std::fs::remove_dir_all(app_data_dir);
    }
}
