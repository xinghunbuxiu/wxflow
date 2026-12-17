use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceStatus {
    pub state: &'static str,
    pub mode: &'static str,
    pub database: &'static str,
    pub mcp: &'static str,
}

pub fn service_status() -> ServiceStatus {
    ServiceStatus {
        state: "starting",
        mode: "local-only",
        database: "not-initialized",
        mcp: "not-started",
    }
}
