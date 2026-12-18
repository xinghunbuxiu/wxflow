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
    MacosArm64,
    Any,
}

impl ProviderPlatform {
    fn as_str(&self) -> &'static str {
        match self {
            Self::WindowsX64 => "windows-x64",
            Self::MacosIntel => "macos-intel",
            Self::MacosArm64 => "macos-arm64",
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
        validate_config_secrets(&config)?;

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
        let current = self.get(source_type, id).await?;
        if !enabled && matches!(current.lifecycle_state.as_str(), "starting" | "ready" | "degraded") {
            return Err(ProviderInstanceError::MustStopBeforeDisabling(
                current.lifecycle_state,
            ));
        }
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
        if next_state == "starting" && !current.enabled {
            return Err(ProviderInstanceError::DisabledCannotStart);
        }
        let result = sqlx::query(
            "UPDATE source_instance SET lifecycle_state = ?, last_error = ?, last_started_at = CASE WHEN ? = 'starting' THEN CURRENT_TIMESTAMP ELSE last_started_at END, updated_at = CURRENT_TIMESTAMP WHERE source_type = ? AND id = ? AND lifecycle_state = ?",
        ).bind(next_state).bind(error).bind(next_state).bind(source_type).bind(id)
            .bind(&current.lifecycle_state).execute(&self.pool).await?;
        if result.rows_affected() != 1 {
            return Err(ProviderInstanceError::ConcurrentTransition);
        }
        self.get(source_type, id).await
    }
}

/// Provider configuration is persisted in SQLite and must never contain credentials.
/// Secrets belong in the operating-system credential store and are referenced by ID.
fn validate_config_secrets(value: &serde_json::Value) -> Result<(), ProviderInstanceError> {
    const FORBIDDEN_KEY_PARTS: &[&str] = &[
        "token", "password", "passwd", "secret", "apikey", "cookie",
        "authorization", "authheader", "privatekey", "credential",
    ];

    match value {
        serde_json::Value::Object(object) => {
            for (key, child) in object {
                let normalized: String = key
                    .chars()
                    .filter(|character| character.is_ascii_alphanumeric())
                    .flat_map(char::to_lowercase)
                    .collect();
                if FORBIDDEN_KEY_PARTS.iter().any(|part| normalized.contains(part)) {
                    return Err(ProviderInstanceError::InvalidInput(format!(
                        "config_json contains a sensitive field name '{key}'; store secrets in the OS credential store and reference them by ID"
                    )));
                }
                validate_config_secrets(child)?;
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                validate_config_secrets(item)?;
            }
        }
        _ => {}
    }
    Ok(())
}

type InstanceRow = (String, String, String, String, String, i64, String, Option<String>, String, String, Option<String>);

fn map_row(row: InstanceRow) -> Result<ProviderInstance, ProviderInstanceError> {
    let (id, source_type, display_name, platform, lifecycle_state, enabled, config_json, last_error, created_at, updated_at, last_started_at) = row;
    let platform = match platform.as_str() {
        "windows-x64" => ProviderPlatform::WindowsX64,
        "macos-intel" => ProviderPlatform::MacosIntel,
        "macos-arm64" => ProviderPlatform::MacosArm64,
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
    MustStopBeforeDisabling(String),
    DisabledCannotStart,
    ConcurrentTransition,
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
            Self::MustStopBeforeDisabling(state) => write!(f, "provider must leave '{state}' before it can be disabled"),
            Self::DisabledCannotStart => write!(f, "disabled provider cannot enter starting state"),
            Self::ConcurrentTransition => write!(f, "provider lifecycle changed concurrently; reload the instance"),
        }
    }
}

impl std::error::Error for ProviderInstanceError {}


#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    async fn store() -> ProviderInstanceStore {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::query(
            "CREATE TABLE source_instance (
                id TEXT NOT NULL,
                source_type TEXT NOT NULL,
                display_name TEXT NOT NULL,
                platform TEXT NOT NULL,
                lifecycle_state TEXT NOT NULL DEFAULT 'configured',
                enabled INTEGER NOT NULL DEFAULT 1,
                config_json TEXT NOT NULL DEFAULT '{}',
                last_error TEXT,
                created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
                updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
                last_started_at TEXT,
                PRIMARY KEY (source_type, id)
            )"
        ).execute(&pool).await.unwrap();
        ProviderInstanceStore::new(pool)
    }

    #[tokio::test]
    async fn config_rejects_sensitive_fields_recursively() {
        let store = store().await;
        for config in [
            r#"{"access_token":"secret"}"#,
            r#"{"nested":{"api-key":"secret"}}"#,
            r#"{"items":[{"sessionCookie":"secret"}]}"#,
            r#"{"AUTHORIZATION":"Bearer secret"}"#,
        ] {
            let result = store.create("wxauto", "Unsafe config", ProviderPlatform::Any, config).await;
            assert!(matches!(result, Err(ProviderInstanceError::InvalidInput(_))));
        }
    }

    #[tokio::test]
    async fn config_accepts_non_secret_settings_and_rejects_non_objects() {
        let store = store().await;
        let instance = store.create(
            "wxauto", "Safe config", ProviderPlatform::Any,
            r#"{"pollIntervalMs":1500,"windowTitle":"WeChat","options":{"readHistory":true}}"#,
        ).await.unwrap();
        assert_eq!(instance.lifecycle_state, "configured");
        assert!(matches!(
            store.create("wxauto", "Array config", ProviderPlatform::Any, "[]").await,
            Err(ProviderInstanceError::InvalidInput(_))
        ));
    }

    #[tokio::test]
    async fn lifecycle_rejects_invalid_transitions_and_disabled_start() {
        let store = store().await;
        let instance = store.create("wxauto", "Work account", ProviderPlatform::WindowsX64, "{}").await.unwrap();

        let invalid = store.transition("wxauto", &instance.id, "ready", None).await.unwrap_err();
        assert!(matches!(invalid, ProviderInstanceError::InvalidTransition { .. }));

        store.set_enabled("wxauto", &instance.id, false).await.unwrap();
        let disabled_start = store.transition("wxauto", &instance.id, "starting", None).await.unwrap_err();
        assert!(matches!(disabled_start, ProviderInstanceError::DisabledCannotStart));
    }

    #[tokio::test]
    async fn active_provider_must_stop_before_disable() {
        let store = store().await;
        let instance = store.create("wxauto", "Work account", ProviderPlatform::WindowsX64, "{}").await.unwrap();
        store.transition("wxauto", &instance.id, "starting", None).await.unwrap();
        store.transition("wxauto", &instance.id, "ready", None).await.unwrap();

        let error = store.set_enabled("wxauto", &instance.id, false).await.unwrap_err();
        assert!(matches!(error, ProviderInstanceError::MustStopBeforeDisabling(_)));

        store.transition("wxauto", &instance.id, "disconnected", None).await.unwrap();
        let disabled = store.set_enabled("wxauto", &instance.id, false).await.unwrap();
        assert!(!disabled.enabled);
    }

    #[tokio::test]
    async fn lifecycle_transition_records_start_and_clears_old_error() {
        let store = store().await;
        let instance = store.create("wxauto", "Work account", ProviderPlatform::WindowsX64, "{}").await.unwrap();
        store.transition("wxauto", &instance.id, "starting", None).await.unwrap();
        let ready = store.transition("wxauto", &instance.id, "ready", None).await.unwrap();
        assert!(ready.last_started_at.is_some());
        assert_eq!(ready.lifecycle_state, "ready");
        assert_eq!(ready.last_error, None);
    }
}
