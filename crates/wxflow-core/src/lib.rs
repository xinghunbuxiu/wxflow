use std::path::Path;

use serde::Serialize;
use sqlx::{migrate::Migrator, sqlite::{SqliteConnectOptions, SqlitePoolOptions}, SqlitePool};

static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

#[derive(Debug, Clone)]
pub struct LocalDatabase {
    pool: SqlitePool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceStatus {
    pub state: &'static str,
    pub mode: &'static str,
    pub database: &'static str,
    pub mcp: &'static str,
}

impl LocalDatabase {
    pub async fn connect(path: impl AsRef<Path>) -> Result<Self, sqlx::Error> {
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .foreign_keys(true);

        let pool = SqlitePoolOptions::new()
            .max_connections(5)
            .connect_with(options)
            .await?;

        MIGRATOR.run(&pool).await?;
        Ok(Self { pool })
    }

    pub fn pool(&self) -> SqlitePool {
        self.pool.clone()
    }

    pub async fn ping(&self) -> Result<(), sqlx::Error> {
        sqlx::query("SELECT 1").execute(&self.pool).await?;
        Ok(())
    }
}

pub fn service_status(database_ready: bool, mcp_ready: bool) -> ServiceStatus {
    ServiceStatus {
        state: if database_ready && mcp_ready { "running" } else { "degraded" },
        mode: "local-only",
        database: if database_ready { "ready" } else { "unavailable" },
        mcp: if mcp_ready { "ready" } else { "unavailable" },
    }
}
