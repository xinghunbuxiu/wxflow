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
