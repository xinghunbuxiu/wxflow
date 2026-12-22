//! Deterministic WeChat UI execution targets shared by MCP and desktop drivers.
//!
//! The connected AI may inspect these targets and create an approval plan, but
//! it never drives the WeChat window directly. A platform transport owns the
//! page workflow, exact-result verification and delivery reconciliation.

use serde::Serialize;
use sqlx::SqlitePool;

pub const WORKFLOW_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WeChatExecutionTarget {
    pub conversation_id: String,
    pub account_id: String,
    pub conversation_type: String,
    pub contact_id: Option<String>,
    pub source_identity: String,
    pub display_name: String,
    pub search_strategy: String,
    pub search_value: Option<String>,
    pub tracked: bool,
    pub target_ready: bool,
    pub engagement_plan_supported: bool,
    pub blocked_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WeChatWorkflowStep {
    pub id: &'static str,
    pub action: &'static str,
    pub required_result: &'static str,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WeChatWorkflowDefinition {
    pub schema_version: u32,
    pub execution_owner: &'static str,
    pub direct_search_strategy: &'static str,
    pub group_search_strategy: &'static str,
    pub allow_fuzzy_match: bool,
    pub allow_automatic_retry_after_submit: bool,
    pub steps: Vec<WeChatWorkflowStep>,
}

pub fn workflow_definition() -> WeChatWorkflowDefinition {
    WeChatWorkflowDefinition {
        schema_version: WORKFLOW_SCHEMA_VERSION,
        execution_owner: "wxflow_local_transport",
        direct_search_strategy: "exact_wechat_id",
        group_search_strategy: "exact_group_name",
        allow_fuzzy_match: false,
        allow_automatic_retry_after_submit: false,
        steps: vec![
            WeChatWorkflowStep {
                id: "open_wechat",
                action: "Open or activate the configured official WeChat process",
                required_result: "The expected account is logged in and the main page is uniquely identified",
            },
            WeChatWorkflowStep {
                id: "open_search",
                action: "Open the WeChat search control",
                required_result: "The calibrated search input is visible and focused",
            },
            WeChatWorkflowStep {
                id: "search_exact_target",
                action: "Search the complete WeChat ID or complete group name",
                required_result: "Exactly one result of the expected direct/group type matches the complete value",
            },
            WeChatWorkflowStep {
                id: "open_conversation",
                action: "Open the uniquely matched conversation",
                required_result: "The conversation header and recipient type match the approved target",
            },
            WeChatWorkflowStep {
                id: "compose",
                action: "Focus the calibrated composer and insert the approved text",
                required_result: "The intended composer contains the complete approved text before submission",
            },
            WeChatWorkflowStep {
                id: "submit_once",
                action: "Submit the approved text once",
                required_result: "No second submission is attempted when the result is uncertain",
            },
            WeChatWorkflowStep {
                id: "verify_receipt",
                action: "Reconcile the outgoing message with the intended local conversation",
                required_result: "A provider-verifiable outgoing message ID is observed, otherwise the result is quarantined",
            },
        ],
    }
}

pub async fn list_execution_targets(
    pool: &SqlitePool,
    account_id: Option<&str>,
    conversation_id: Option<&str>,
    tracked_only: bool,
    limit: i64,
) -> Result<Vec<WeChatExecutionTarget>, sqlx::Error> {
    let rows = sqlx::query_as::<_, (
        String,
        String,
        String,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        i64,
    )>(
        "SELECT v.id,v.account_id,v.source_conversation_id,v.conversation_type,
                v.title,c.id,
                COALESCE(NULLIF(TRIM(c.remark),''),NULLIF(TRIM(c.display_name),''),NULLIF(TRIM(v.title),'')),
                (SELECT NULLIF(TRIM(json_extract(o.metadata_json,'$.alias')),'')
                   FROM contact_source_observation o
                  WHERE o.contact_id=c.id
                  ORDER BY o.observed_at DESC,o.id DESC LIMIT 1),
                CASE WHEN t.enabled=1 THEN 1 ELSE 0 END
           FROM conversation v
           LEFT JOIN contact c ON c.account_id=v.account_id
                              AND c.source_contact_id=v.source_conversation_id
           LEFT JOIN tracked_conversation t ON t.conversation_id=v.id
          WHERE v.conversation_type IN ('direct','group')
            AND (? IS NULL OR v.account_id=?)
            AND (? IS NULL OR v.id=?)
            AND (?=0 OR t.enabled=1)
          ORDER BY CASE WHEN t.enabled=1 THEN 0 ELSE 1 END,
                   COALESCE(v.last_message_at,v.created_at) DESC,v.id
          LIMIT ?",
    )
    .bind(account_id)
    .bind(account_id)
    .bind(conversation_id)
    .bind(conversation_id)
    .bind(if tracked_only { 1 } else { 0 })
    .bind(limit.clamp(1, 500))
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(
            |(
                conversation_id,
                account_id,
                source_conversation_id,
                conversation_type,
                title,
                contact_id,
                contact_name,
                wechat_id,
                tracked,
            )| {
                let is_group = conversation_type == "group";
                let search_value = if is_group {
                    title.as_deref().map(str::trim).filter(|value| !value.is_empty()).map(str::to_owned)
                } else {
                    wechat_id.as_deref().map(str::trim).filter(|value| !value.is_empty()).map(str::to_owned)
                };
                let target_ready = search_value.is_some() && (is_group || contact_id.is_some());
                let blocked_reason = if target_ready {
                    None
                } else if is_group {
                    Some("group conversation has no complete group name".to_owned())
                } else if contact_id.is_none() {
                    Some("direct conversation is not linked to a local contact".to_owned())
                } else {
                    Some("contact has no imported public WeChat ID (alias)".to_owned())
                };
                WeChatExecutionTarget {
                    conversation_id,
                    account_id,
                    conversation_type: conversation_type.clone(),
                    contact_id,
                    source_identity: source_conversation_id.clone(),
                    display_name: contact_name.or(title).unwrap_or(source_conversation_id),
                    search_strategy: if is_group { "exact_group_name" } else { "exact_wechat_id" }.to_owned(),
                    search_value,
                    tracked: tracked != 0,
                    target_ready,
                    // The current approval-plan schema is deliberately direct-customer only.
                    engagement_plan_supported: target_ready && !is_group,
                    blocked_reason: if target_ready && is_group {
                        Some("group target is configured, but group engagement plans are not enabled yet".to_owned())
                    } else {
                        blocked_reason
                    },
                }
            },
        )
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::{SourceAccount, SourceContact, SourceConversation};
    use crate::{sync::SyncStore, LocalDatabase};

    #[test]
    fn workflow_never_allows_fuzzy_targeting_or_submit_retry() {
        let workflow = workflow_definition();
        assert_eq!(workflow.direct_search_strategy, "exact_wechat_id");
        assert_eq!(workflow.group_search_strategy, "exact_group_name");
        assert!(!workflow.allow_fuzzy_match);
        assert!(!workflow.allow_automatic_retry_after_submit);
    }

    #[tokio::test]
    async fn resolves_direct_wechat_id_and_group_name_for_tracked_conversations() {
        let path =
            std::env::temp_dir().join(format!("wxflow-execution-{}.sqlite", uuid::Uuid::new_v4()));
        let database = LocalDatabase::connect(&path).await.unwrap();
        let pool = database.pool();
        let store = SyncStore::new(pool.clone());
        let account_id = store
            .upsert_account(
                "wechat-native",
                "self",
                &SourceAccount {
                    source_account_id: "self".to_owned(),
                    display_name: Some("Self".to_owned()),
                    status: "active".to_owned(),
                },
            )
            .await
            .unwrap();
        store
            .upsert_contacts(
                &account_id,
                &[SourceContact {
                    source_contact_id: "wxid_friend".to_owned(),
                    display_name: "Friend".to_owned(),
                    remark: None,
                    contact_type: "individual".to_owned(),
                }],
            )
            .await
            .unwrap();
        store
            .upsert_conversations(
                &account_id,
                &[
                    SourceConversation {
                        source_conversation_id: "wxid_friend".to_owned(),
                        conversation_type: "direct".to_owned(),
                        title: Some("Friend".to_owned()),
                        last_message_at: None,
                    },
                    SourceConversation {
                        source_conversation_id: "family@chatroom".to_owned(),
                        conversation_type: "group".to_owned(),
                        title: Some("相亲相爱一家人".to_owned()),
                        last_message_at: None,
                    },
                ],
            )
            .await
            .unwrap();
        let contact_id: String = sqlx::query_scalar(
            "SELECT id FROM contact WHERE account_id=? AND source_contact_id='wxid_friend'",
        )
        .bind(&account_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO contact_source_observation(id,contact_id,source_type,metadata_json) VALUES ('obs',?,'wechat-native',json('{\"alias\":\"liujiquan_123456\"}'))")
            .bind(&contact_id).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO tracked_conversation(conversation_id,tracking_kind) SELECT id,conversation_type FROM conversation")
            .execute(&pool).await.unwrap();

        let targets = list_execution_targets(&pool, Some(&account_id), None, true, 10)
            .await
            .unwrap();
        assert_eq!(targets.len(), 2);
        let direct = targets
            .iter()
            .find(|target| target.conversation_type == "direct")
            .unwrap();
        assert_eq!(direct.search_value.as_deref(), Some("liujiquan_123456"));
        assert!(direct.engagement_plan_supported);
        let group = targets
            .iter()
            .find(|target| target.conversation_type == "group")
            .unwrap();
        assert_eq!(group.search_value.as_deref(), Some("相亲相爱一家人"));
        assert!(!group.engagement_plan_supported);

        drop(database);
        let _ = std::fs::remove_file(path);
    }
}
