use std::{net::SocketAddr, sync::Arc};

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

#[derive(Clone)]
struct WxflowMcp {
    pool: SqlitePool,
}

impl WxflowMcp {
    fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct AccountListArgs {
    /// Maximum number of accounts to return (1-100).
    limit: Option<i64>,
}


#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct ScopedListArgs {
    /// Optional local wxflow account ID. Omit to list across local accounts.
    account_id: Option<String>,
    /// Maximum number of records to return (1-200).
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
struct MessageSearchArgs {
    /// Text to search for in locally stored message bodies.
    query: String,
    /// Optional local wxflow account ID. Omit to search across all accounts.
    account_id: Option<String>,
    /// Maximum number of matches to return (1-100).
    limit: Option<i64>,
}


#[derive(Debug, schemars::JsonSchema, serde::Deserialize)]
struct ContactProfileArgs { /// Stable local wxflow contact ID.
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

#[tool_router(server_handler)]
impl WxflowMcp {
    #[tool(description = "Return the local wxflow service status. No conversation content is returned.")]
    async fn get_service_status(&self) -> String {
        "wxflow local runtime is online; data remains on this device".to_string()
    }

    #[tool(description = "List configured local source provider instances and their lifecycle states. Never returns provider configuration or credentials. Does not start or stop providers.")]
    async fn list_provider_instances(&self) -> Result<String, rmcp::ErrorData> {
        let rows = sqlx::query_as::<_, (String, String, String, String, i64, Option<String>, String, String, Option<String>)>(
            "SELECT id, source_type, display_name, platform, enabled, last_error, lifecycle_state, created_at, updated_at FROM source_instance ORDER BY created_at DESC"
        )
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;

        let items: Vec<serde_json::Value> = rows.into_iter().map(
            |(id, source_type, display_name, platform, enabled, last_error, lifecycle_state, created_at, updated_at)| {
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
            }
        ).collect();

        serde_json::to_string(&items).map_err(json_error)
    }

    #[tool(description = "List locally configured WeChat source accounts. Returns an empty list until a source adapter is connected.")]
    async fn list_accounts(
        &self,
        Parameters(args): Parameters<AccountListArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        let limit = args.limit.unwrap_or(50).clamp(1, 100);
        let rows = sqlx::query_as::<_, (String, String, String, String, Option<String>, String, String, Option<String>, Option<String>)>(
            "SELECT id, source_type, source_instance_id, source_account_id, display_name, status, sync_state, last_sync_at, last_sync_error FROM source_account ORDER BY created_at DESC LIMIT ?",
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
            .map(|(id, source_type, source_instance_id, source_account_id, display_name, status, sync_state, last_sync_at, last_sync_error)| {
                serde_json::json!({
                    "id": id,
                    "sourceType": source_type,
                    "sourceInstanceId": source_instance_id,
                    "sourceAccountId": source_account_id,
                    "displayName": display_name,
                    "status": status,
                    "syncState": sync_state,
                    "lastSyncAt": last_sync_at,
                    "lastSyncError": last_sync_error
                })
            })
            .collect();

        serde_json::to_string(&accounts).map_err(|error| {
            rmcp::ErrorData::internal_error(
                format!("failed to serialize account list: {error}"),
                None,
            )
        })
    }

    #[tool(description = "List contacts already stored in the local wxflow database. Does not access the network.")]
    async fn list_contacts(&self, Parameters(args): Parameters<ScopedListArgs>) -> Result<String, rmcp::ErrorData> {
        let limit=args.limit.unwrap_or(100).clamp(1,200);
        let rows=sqlx::query_as::<_,(String,String,String,Option<String>,String)>(
            "SELECT id,account_id,display_name,remark,contact_type FROM contact WHERE (? IS NULL OR account_id=?) ORDER BY account_id,display_name COLLATE NOCASE LIMIT ?")
            .bind(&args.account_id).bind(&args.account_id).bind(limit).fetch_all(&self.pool).await.map_err(db_error)?;
        let items:Vec<serde_json::Value>=rows.into_iter().map(|(id,account_id,display_name,remark,contact_type)|serde_json::json!({
            "id":id,"accountId":account_id,"displayName":display_name,"remark":remark,"contactType":contact_type
        })).collect();
        serde_json::to_string(&items).map_err(json_error)
    }

    #[tool(description = "List conversations already stored in the local wxflow database. Does not access the network.")]
    async fn list_conversations(&self, Parameters(args): Parameters<ScopedListArgs>) -> Result<String, rmcp::ErrorData> {
        let limit=args.limit.unwrap_or(100).clamp(1,200);
        let rows=sqlx::query_as::<_,(String,String,Option<String>,String,Option<String>)>(
            "SELECT id,account_id,title,conversation_type,last_message_at FROM conversation WHERE (? IS NULL OR account_id=?) ORDER BY account_id,last_message_at DESC LIMIT ?")
            .bind(&args.account_id).bind(&args.account_id).bind(limit).fetch_all(&self.pool).await.map_err(db_error)?;
        let items:Vec<serde_json::Value>=rows.into_iter().map(|(id,account_id,title,conversation_type,last_message_at)|serde_json::json!({
            "id":id,"accountId":account_id,"title":title,"conversationType":conversation_type,"lastMessageAt":last_message_at
        })).collect();
        serde_json::to_string(&items).map_err(json_error)
    }

    #[tool(description = "List messages from one locally stored conversation, newest first. Does not send messages or access the network.")]
    async fn list_messages(&self, Parameters(args): Parameters<MessageListArgs>) -> Result<String, rmcp::ErrorData> {
        let limit=args.limit.unwrap_or(100).clamp(1,200);
        let rows=sqlx::query_as::<_,(String,String,String,String,Option<String>,String)>(
            "SELECT m.id,c.account_id,m.direction,m.message_type,m.content_text,m.source_created_at FROM message m JOIN conversation c ON c.id=m.conversation_id WHERE m.conversation_id=? ORDER BY m.source_created_at DESC LIMIT ?")
            .bind(&args.conversation_id).bind(limit).fetch_all(&self.pool).await.map_err(db_error)?;
        let items:Vec<serde_json::Value>=rows.into_iter().map(|(id,account_id,direction,message_type,content_text,created_at)|serde_json::json!({
            "id":id,"accountId":account_id,"direction":direction,"messageType":message_type,"contentText":content_text,"createdAt":created_at
        })).collect();
        serde_json::to_string(&items).map_err(json_error)
    }

    #[tool(description = "Search message text already stored in the local wxflow database. Search is local and read-only.")]
    async fn search_messages(&self, Parameters(args): Parameters<MessageSearchArgs>) -> Result<String, rmcp::ErrorData> {
        let query=args.query.trim();
        if query.is_empty() { return Err(rmcp::ErrorData::invalid_params("query must not be empty",None)); }
        let limit=args.limit.unwrap_or(50).clamp(1,100);
        let pattern=format!("%{query}%");
        let rows=sqlx::query_as::<_,(String,String,String,Option<String>,Option<String>,String)>(
            "SELECT m.id,c.account_id,m.conversation_id,c.title,m.content_text,m.source_created_at FROM message m JOIN conversation c ON c.id=m.conversation_id WHERE m.content_text LIKE ? COLLATE NOCASE AND (? IS NULL OR c.account_id=?) ORDER BY m.source_created_at DESC LIMIT ?")
            .bind(pattern).bind(&args.account_id).bind(&args.account_id).bind(limit).fetch_all(&self.pool).await.map_err(db_error)?;
        let items:Vec<serde_json::Value>=rows.into_iter().map(|(id,account_id,conversation_id,title,content_text,created_at)|serde_json::json!({
            "id":id,"accountId":account_id,"conversationId":conversation_id,"conversationTitle":title,"contentText":content_text,"createdAt":created_at
        })).collect();
        serde_json::to_string(&items).map_err(json_error)
    }

    #[tool(description = "Read a contact's evidence-backed local customer profile with fact kind, confidence, review state and source message references. Does not generate inferences.")]
    async fn get_contact_profile(&self, Parameters(args): Parameters<ContactProfileArgs>) -> Result<String, rmcp::ErrorData> {
        let contact = sqlx::query_as::<_, (String, String, String, Option<String>, String, Option<String>, String)>(
            "SELECT c.id,c.account_id,c.display_name,c.remark,c.contact_type,a.display_name,a.source_type FROM contact c JOIN source_account a ON a.id=c.account_id WHERE c.id=?"
        ).bind(args.contact_id.trim()).fetch_optional(&self.pool).await.map_err(db_error)?
            .ok_or_else(|| rmcp::ErrorData::invalid_params("contact_id was not found", None))?;
        let rows = sqlx::query_as::<_, (String,String,String,String,f64,String,String,String,Option<String>)>(
            "SELECT id,fact_key,fact_value,evidence_kind,confidence,review_state,lifecycle_state,first_observed_at,last_confirmed_at FROM customer_fact WHERE contact_id=? ORDER BY updated_at DESC"
        ).bind(&args.contact_id).fetch_all(&self.pool).await.map_err(db_error)?;
        let mut facts=Vec::new();
        for (id,key,value,kind,confidence,review,lifecycle,first_seen,last_confirmed) in rows {
            let evidence=sqlx::query_as::<_,(String,String,Option<String>,String)>(
                "SELECT e.message_id,e.evidence_role,e.excerpt,m.source_created_at FROM customer_fact_evidence e JOIN message m ON m.id=e.message_id WHERE e.fact_id=? ORDER BY m.source_created_at"
            ).bind(&id).fetch_all(&self.pool).await.map_err(db_error)?;
            facts.push(serde_json::json!({"id":id,"factKey":key,"factValue":value,"evidenceKind":kind,"confidence":confidence,"reviewState":review,"lifecycleState":lifecycle,"firstObservedAt":first_seen,"lastConfirmedAt":last_confirmed,"evidence":evidence.into_iter().map(|(message_id,role,excerpt,created_at)|serde_json::json!({"messageId":message_id,"role":role,"excerpt":excerpt,"sourceCreatedAt":created_at})).collect::<Vec<_>>()}));
        }
        serde_json::to_string(&serde_json::json!({"contact":{"id":contact.0,"accountId":contact.1,"displayName":contact.2,"remark":contact.3,"contactType":contact.4,"accountDisplayName":contact.5,"sourceType":contact.6},"facts":facts})).map_err(json_error)
    }

    #[tool(description = "Record a proposed customer fact in wxflow's local database only. Evidence messages must belong to the same local account as the contact. New facts are unreviewed and preserve explicit/observed/inferred classification; WeChat is never modified.")]
    async fn record_customer_fact(&self, Parameters(args): Parameters<RecordCustomerFactArgs>) -> Result<String, rmcp::ErrorData> {
        let key=args.fact_key.trim(); let value=args.fact_value.trim();
        if key.is_empty() || value.is_empty() { return Err(rmcp::ErrorData::invalid_params("fact_key and fact_value must not be empty",None)); }
        if !matches!(args.evidence_kind.as_str(),"explicit"|"observed"|"inferred") { return Err(rmcp::ErrorData::invalid_params("evidence_kind must be explicit, observed, or inferred",None)); }
        if !args.confidence.is_finite() || !(0.0..=1.0).contains(&args.confidence) { return Err(rmcp::ErrorData::invalid_params("confidence must be between 0 and 1",None)); }
        if args.evidence_message_ids.is_empty() { return Err(rmcp::ErrorData::invalid_params("at least one evidence message is required",None)); }
        let mut unique=std::collections::HashSet::new();
        if args.evidence_message_ids.iter().any(|id|id.trim().is_empty()||!unique.insert(id.trim().to_owned())) { return Err(rmcp::ErrorData::invalid_params("evidence message IDs must be non-empty and unique",None)); }
        let account_id:String=sqlx::query_scalar("SELECT account_id FROM contact WHERE id=?").bind(args.contact_id.trim()).fetch_optional(&self.pool).await.map_err(db_error)?
            .ok_or_else(||rmcp::ErrorData::invalid_params("contact_id was not found",None))?;
        let mut tx=self.pool.begin().await.map_err(db_error)?;
        for mid in &args.evidence_message_ids {
            let exists:Option<i64>=sqlx::query_scalar("SELECT 1 FROM message m JOIN conversation c ON c.id=m.conversation_id WHERE m.id=? AND c.account_id=?")
                .bind(mid.trim()).bind(&account_id).fetch_optional(&mut *tx).await.map_err(db_error)?;
            if exists.is_none() { return Err(rmcp::ErrorData::invalid_params(format!("evidence message '{mid}' is outside the contact's account"),None)); }
        }
        let id=uuid::Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO customer_fact (id,contact_id,fact_key,fact_value,evidence_kind,confidence,review_state,lifecycle_state,first_observed_at) VALUES (?,?,?,?,?,?,'unreviewed','current',CURRENT_TIMESTAMP)")
            .bind(&id).bind(args.contact_id.trim()).bind(key).bind(value).bind(&args.evidence_kind).bind(args.confidence).execute(&mut *tx).await.map_err(db_error)?;
        for mid in &args.evidence_message_ids {
            sqlx::query("INSERT INTO customer_fact_evidence (fact_id,message_id,evidence_role) VALUES (?,?,'supports')")
                .bind(&id).bind(mid.trim()).execute(&mut *tx).await.map_err(db_error)?;
        }
        tx.commit().await.map_err(db_error)?;
        serde_json::to_string(&serde_json::json!({"id":id,"contactId":args.contact_id,"factKey":key,"factValue":value,"evidenceKind":args.evidence_kind,"confidence":args.confidence,"reviewState":"unreviewed","lifecycleState":"current","evidenceMessageIds":args.evidence_message_ids})).map_err(json_error)
    }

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
    token: String,
) -> Result<(SocketAddr, oneshot::Sender<()>), Box<dyn std::error::Error + Send + Sync>> {
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true);

    let service = StreamableHttpService::new(
        move || Ok(WxflowMcp::new(pool.clone())),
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
    rmcp::ErrorData::internal_error(
        format!("local database query failed: {error}"),
        None,
    )
}

fn json_error(error: serde_json::Error) -> rmcp::ErrorData {
    rmcp::ErrorData::internal_error(
        format!("failed to serialize local result: {error}"),
        None,
    )
}
