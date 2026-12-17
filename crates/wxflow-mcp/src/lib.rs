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
    schemars, tool, tool_router, ServiceExt,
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

#[tool_router(server_handler)]
impl WxflowMcp {
    #[tool(description = "Return the local wxflow service status. No conversation content is returned.")]
    async fn get_service_status(&self) -> String {
        "wxflow local runtime is online; data remains on this device".to_string()
    }

    #[tool(description = "List locally configured WeChat source accounts. Returns an empty list until a source adapter is connected.")]
    async fn list_accounts(
        &self,
        Parameters(args): Parameters<AccountListArgs>,
    ) -> Result<String, rmcp::ErrorData> {
        let limit = args.limit.unwrap_or(50).clamp(1, 100);
        let rows = sqlx::query_as::<_, (String, Option<String>, String)>(
            "SELECT id, display_name, status FROM source_account ORDER BY created_at DESC LIMIT ?",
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
            .map(|(id, display_name, status)| {
                serde_json::json!({
                    "id": id,
                    "displayName": display_name,
                    "status": status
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
