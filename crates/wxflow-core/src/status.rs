use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeStatus {
    pub state: String,
    pub mode: &'static str,
    pub database: &'static str,
    pub mcp: &'static str,
    pub mcp_endpoint: Option<String>,
}

impl RuntimeStatus {
    pub fn new(database_ready: bool, mcp_endpoint: Option<String>) -> Self {
        let mcp_ready = mcp_endpoint.is_some();
        Self {
            state: if database_ready && mcp_ready { "running" } else { "degraded" }.into(),
            mode: "local-only",
            database: if database_ready { "ready" } else { "unavailable" },
            mcp: if mcp_ready { "ready" } else { "unavailable" },
            mcp_endpoint,
        }
    }
}
