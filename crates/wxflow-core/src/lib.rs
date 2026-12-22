pub mod analysis_config;
pub mod customer;
pub mod customer_engagement;
pub mod human_pacing;
pub mod import_bundle;
pub mod outbound;
pub mod outbound_dispatch;
pub mod provider_instance;
pub mod provider_runtime;
pub mod source;
pub mod source_registry;
pub mod status;
pub mod sync;
pub mod sync_coordinator;
pub mod wechat;
pub mod wechat_contacts;
pub mod wechat_db;
pub mod wechat_doctor;
pub mod wechat_execution;
pub mod wechat_import;
pub mod wechat_key_acquisition;
pub mod wechat_keys;
pub mod wechat_macos_capture;
pub mod wechat_macos_clone;
pub mod wechat_media;
pub mod wechat_media_index;
pub mod wechat_message_link;
pub mod wechat_messages;
pub mod wechat_resources;
pub mod wechat_schema;
pub mod wechat_windows_capture;

use std::path::Path;

use sqlx::{
    migrate::Migrator,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
    SqlitePool,
};

static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

#[derive(Debug, Clone)]
pub struct LocalDatabase {
    pool: SqlitePool,
}

impl LocalDatabase {
    pub async fn connect(
        path: impl AsRef<Path>,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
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

#[cfg(test)]
mod migration_tests;
