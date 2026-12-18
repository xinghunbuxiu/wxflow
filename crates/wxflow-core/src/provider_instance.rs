use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use uuid::Uuid;

const ALLOWED_TRANSITIONS: &[(&str, &str)] = &[
    ("configured", "starting"),
    ("starting", "ready"),
    ("starting", "degraded"),
    ("starting", "failed"),
    ("starting", "disconnected"),
    ("ready", "degraded"),
    ("ready", "disconnected"),
    ("ready", "failed"),
    ("degraded", "ready"),
    ("degraded", "starting"),
    ("degraded", "disconnected"),
    ("degraded", "failed"),
    ("disconnected", "starting"),
    ("failed", "starting"),
    ("failed", "disconnected"),
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ProviderPlatform {
    WindowsX64,
    MacosIntel,
    Any,
}

impl ProviderPlatform {
    fn as_str(&self) -> &'static str {
        match self {
            Self::WindowsX64 => "windows-x64",
            Self::MacosIntel => "macos-intel",
            Self::Any => "any",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInstance {
    pub id: String,
    pub source_type: String,
    pub display_name: String,
    pub platform: ProviderPlatform,
    pub lifecycle_state: String,
    pub enabled: bool,
    pub config_json: String,
    pub last_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub last_started_at: Option<String>,
}

#[derive(Clone)]
pub struct ProviderInstanceStore {
    pool: SqlitePool,
}

impl ProviderInstanceStore {
    pub fn new(pool: SqlitePool) -> Self { Self { pool } }

    pub async fn create(
        &self,
        source_type: &str,
        display_name: &str,
        platform: ProviderPlatform,
        config_json: &str,
    ) -> Result<ProviderInstance, ProviderInstanceError> {
        if source_type.trim().is_empty() || display_name.trim().is_empty() {
            return Err(ProviderInstanceError::InvalidInput(
                "source_type and display_name are required".to_owned(),
            ));
        }
        let config: serde_json::Value = serde_json::from_str(config_json)
            .map_err(|error| ProviderInstanceError::InvalidInput(format!("config_json must be valid JSON: {error}")))?;
        if !config.is_object() {
            return Err(ProviderInstanceError::InvalidInput(
                "config_json must be a JSON object".to_owned(),
            ));
        }

        let id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO source_instance (id, source_type, display_name, platform, config_json) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(source_type.trim())
        .bind(display_name.trim())
        .bind(platform.as_str())
        .bind(config.to_string())
        .execute(&self.pool)
        .await?;
        self.get(source_type, &id).await
    }

    pub async fn list(&self) -> Result<Vec<ProviderInstance>, ProviderInstanceError> {
        let rows = sqlx::query_as::<_, (String, String, String, String, String, i64, String, Option<String>, String, String, Option<String>)>(
            "SELECT id, source_type, display_name, platform, lifecycle_state, enabled, config_json, last_error, created_at, updated_at, last_started_at FROM source_instance ORDER BY created_at DESC",
        ).fetch_all(&self.pool).await?;
        rows.into_iter().map(map_row).collect()
    }

    pub async fn get(&self, source_type: &str, id: &str) -> Result<ProviderInstance, ProviderInstanceError> {
        let row = sqlx::query_as::<_, (String, String, String, String, String, i64, String, Option<String>, String, String, Option<String>)>(
            "SELECT id, source_type, display_name, platform, lifecycle_state, enabled, config_json, last_error, created_at, updated_at, last_started_at FROM source_instance WHERE source_type = ? AND id = ?",
        ).bind(source_type).bind(id).fetch_optional(&self.pool).await?
            .ok_or_else(|| ProviderInstanceError::NotFound(format!("{source_type}/{id}")))?;
        map_row(row)
    }

    /// Enable/disable is configuration only. A runtime manager must stop a
    /// running provider before disabling it; this store never kills processes.
    pub async fn set_enabled(
        &self,
        source_type: &str,
        id: &str,
        enabled: bool,
    ) -> Result<ProviderInstance, ProviderInstanceError> {
        sqlx::query(
            "UPDATE source_instance SET enabled = ?, updated_at = CURRENT_TIMESTAMP WHERE source_type = ? AND id = ?",
        ).bind(enabled as i64).bind(source_type).bind(id).execute(&self.pool).await?;
        self.get(source_type, id).await
    }

    pub async fn transition(
        &self,
        source_type: &str,
        id: &str,
        next_state: &str,
        error: Option<&str>,
    ) -> Result<ProviderInstance, ProviderInstanceError> {
        let current = self.get(source_type, id).await?;
        if !ALLOWED_TRANSITIONS.contains(&(current.lifecycle_state.as_str(), next_state)) {
            return Err(ProviderInstanceError::InvalidTransition {
                from: current.lifecycle_state,
                to: next_state.to_owned(),
            });
        }
        sqlx::query(
            "UPDATE source_instance SET lifecycle_state = ?, last_error = ?, last_started_at = CASE WHEN ? = 'starting' THEN CURRENT_TIMESTAMP ELSE last_started_at END, updated_at = CURRENT_TIMESTAMP WHERE source_type = ? AND id = ?",
        ).bind(next_state).bind(error).bind(next_state).bind(source_type).bind(id).execute(&self.pool).await?;
        self.get(source_type, id).await
    }
}

type InstanceRow = (String, String, String, String, String, i64, String, Option<String>, String, String, Option<String>);

fn map_row(row: InstanceRow) -> Result<ProviderInstance, ProviderInstanceError> {
    let (id, source_type, display_name, platform, lifecycle_state, enabled, config_json, last_error, created_at, updated_at, last_started_at) = row;
    let platform = match platform.as_str() {
        "windows-x64" => ProviderPlatform::WindowsX64,
        "macos-intel" => ProviderPlatform::MacosIntel,
        "any" => ProviderPlatform::Any,
        other => return Err(ProviderInstanceError::InvalidInput(format!("unknown provider platform '{other}'"))),
    };
    Ok(ProviderInstance {
        id, source_type, display_name, platform, lifecycle_state, enabled: enabled != 0,
        config_json, last_error, created_at, updated_at, last_started_at,
    })
}

#[derive(Debug)]
pub enum ProviderInstanceError {
    Sql(sqlx::Error),
    NotFound(String),
    InvalidInput(String),
    InvalidTransition { from: String, to: String },
}

impl From<sqlx::Error> for ProviderInstanceError {
    fn from(error: sqlx::Error) -> Self { Self::Sql(error) }
}

impl std::fmt::Display for ProviderInstanceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sql(error) => write!(f, "provider instance database error: {error}"),
            Self::NotFound(id) => write!(f, "provider instance '{id}' was not found"),
            Self::InvalidInput(message) => write!(f, "{message}"),
            Self::InvalidTransition { from, to } => write!(f, "invalid provider lifecycle transition: {from} -> {to}"),
        }
    }
}

impl std::error::Error for ProviderInstanceError {}
