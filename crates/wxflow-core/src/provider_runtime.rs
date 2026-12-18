use std::{collections::HashMap, sync::Arc};

use async_trait::async_trait;
use tokio::sync::{Mutex, OwnedMutexGuard};

use crate::provider_instance::{ProviderInstance, ProviderInstanceError, ProviderInstanceStore};

/// A provider-specific runtime owns transport/process details. Implementations
/// must not report success until the upstream handshake has actually passed.
#[async_trait]
pub trait ProviderRuntime: Send + Sync {
    async fn start(&self, instance: &ProviderInstance) -> Result<(), String>;
    async fn health_check(&self, instance: &ProviderInstance) -> Result<(), String>;
    async fn stop(&self, instance: &ProviderInstance) -> Result<(), String>;
}

#[derive(Clone, Default)]
pub struct ProviderRuntimeManager {
    store: Option<ProviderInstanceStore>,
    runtimes: Arc<Mutex<HashMap<String, Arc<dyn ProviderRuntime>>>>,
    locks: Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>,
}

impl ProviderRuntimeManager {
    pub fn new(store: ProviderInstanceStore) -> Self {
        Self { store: Some(store), ..Self::default() }
    }

    pub async fn register(
        &self,
        source_type: impl Into<String>,
        runtime: Arc<dyn ProviderRuntime>,
    ) {
        self.runtimes.lock().await.insert(source_type.into(), runtime);
    }

    pub async fn start(
        &self,
        source_type: &str,
        instance_id: &str,
    ) -> Result<ProviderInstance, ProviderRuntimeError> {
        let _guard = self.instance_lock(source_type, instance_id).await;
        let store = self.store()?;
        let instance = store.get(source_type, instance_id).await?;
        if !instance.enabled {
            return Err(ProviderRuntimeError::Disabled);
        }
        let runtime = self.runtime(source_type).await?;
        store.transition(source_type, instance_id, "starting", None).await?;

        let result = async {
            runtime.start(&instance).await.map_err(ProviderRuntimeError::Runtime)?;
            runtime.health_check(&instance).await.map_err(ProviderRuntimeError::Runtime)?;
            store.transition(source_type, instance_id, "ready", None).await
                .map_err(ProviderRuntimeError::Store)
        }.await;

        match result {
            Ok(instance) => Ok(instance),
            Err(error) => {
                // A failed handshake must not leave an orphaned sidecar running.
                let _ = runtime.stop(&instance).await;
                let message = error.to_string();
                let _ = store.transition(source_type, instance_id, "failed", Some(&message)).await;
                Err(error)
            }
        }
    }

    pub async fn stop(
        &self,
        source_type: &str,
        instance_id: &str,
    ) -> Result<ProviderInstance, ProviderRuntimeError> {
        let _guard = self.instance_lock(source_type, instance_id).await;
        let store = self.store()?;
        let instance = store.get(source_type, instance_id).await?;
        if !matches!(instance.lifecycle_state.as_str(), "starting" | "ready" | "degraded") {
            return Ok(instance);
        }
        let runtime = self.runtime(source_type).await?;
        runtime.stop(&instance).await.map_err(ProviderRuntimeError::Runtime)?;
        store.transition(source_type, instance_id, "disconnected", None).await
            .map_err(ProviderRuntimeError::Store)
    }

    fn store(&self) -> Result<&ProviderInstanceStore, ProviderRuntimeError> {
        self.store.as_ref().ok_or(ProviderRuntimeError::NotConfigured)
    }

    async fn runtime(&self, source_type: &str) -> Result<Arc<dyn ProviderRuntime>, ProviderRuntimeError> {
        self.runtimes.lock().await.get(source_type).cloned()
            .ok_or_else(|| ProviderRuntimeError::RuntimeNotRegistered(source_type.to_owned()))
    }

    async fn instance_lock(&self, source_type: &str, instance_id: &str) -> OwnedMutexGuard<()> {
        let key = format!("{source_type}/{instance_id}");
        let lock = {
            let mut locks = self.locks.lock().await;
            locks.entry(key).or_insert_with(|| Arc::new(Mutex::new(()))).clone()
        };
        lock.lock_owned().await
    }
}

#[derive(Debug)]
pub enum ProviderRuntimeError {
    NotConfigured,
    Disabled,
    RuntimeNotRegistered(String),
    Runtime(String),
    Store(ProviderInstanceError),
}

impl std::fmt::Display for ProviderRuntimeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotConfigured => write!(f, "provider runtime manager has no instance store"),
            Self::Disabled => write!(f, "disabled provider instance cannot be started"),
            Self::RuntimeNotRegistered(source_type) => write!(f, "no runtime registered for provider type '{source_type}'"),
            Self::Runtime(message) => write!(f, "provider runtime failed: {message}"),
            Self::Store(error) => write!(f, "provider state update failed: {error}"),
        }
    }
}

impl From<ProviderInstanceError> for ProviderRuntimeError {
    fn from(error: ProviderInstanceError) -> Self {
        Self::Store(error)
    }
}

impl std::error::Error for ProviderRuntimeError {}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider_instance::ProviderPlatform;
    use sqlx::sqlite::SqlitePoolOptions;
    use std::sync::atomic::{AtomicBool, Ordering};

    struct FakeRuntime {
        healthy: bool,
        running: AtomicBool,
    }

    #[async_trait]
    impl ProviderRuntime for FakeRuntime {
        async fn start(&self, _instance: &ProviderInstance) -> Result<(), String> {
            self.running.store(true, Ordering::SeqCst);
            Ok(())
        }
        async fn health_check(&self, _instance: &ProviderInstance) -> Result<(), String> {
            if self.healthy { Ok(()) } else { Err("handshake rejected".into()) }
        }
        async fn stop(&self, _instance: &ProviderInstance) -> Result<(), String> {
            self.running.store(false, Ordering::SeqCst);
            Ok(())
        }
    }

    async fn manager() -> (ProviderRuntimeManager, ProviderInstance) {
        let pool = SqlitePoolOptions::new().max_connections(1)
            .connect("sqlite::memory:").await.unwrap();
        sqlx::query(
            "CREATE TABLE source_instance (
                id TEXT NOT NULL, source_type TEXT NOT NULL, display_name TEXT NOT NULL,
                platform TEXT NOT NULL, lifecycle_state TEXT NOT NULL DEFAULT 'configured',
                enabled INTEGER NOT NULL DEFAULT 1, config_json TEXT NOT NULL DEFAULT '{}',
                last_error TEXT, created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
                updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP, last_started_at TEXT,
                PRIMARY KEY (source_type, id)
            )"
        ).execute(&pool).await.unwrap();
        let store = ProviderInstanceStore::new(pool);
        let instance = store.create("test", "Test provider", ProviderPlatform::Any, "{}").await.unwrap();
        (ProviderRuntimeManager::new(store), instance)
    }

    #[tokio::test]
    async fn start_requires_successful_health_check_and_stop_disconnects() {
        let (manager, instance) = manager().await;
        let runtime = Arc::new(FakeRuntime { healthy: true, running: AtomicBool::new(false) });
        manager.register("test", runtime.clone()).await;

        let ready = manager.start("test", &instance.id).await.unwrap();
        assert_eq!(ready.lifecycle_state, "ready");
        assert!(runtime.running.load(Ordering::SeqCst));

        let stopped = manager.stop("test", &instance.id).await.unwrap();
        assert_eq!(stopped.lifecycle_state, "disconnected");
        assert!(!runtime.running.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn failed_health_check_cleans_up_runtime_and_marks_failed() {
        let (manager, instance) = manager().await;
        let runtime = Arc::new(FakeRuntime { healthy: false, running: AtomicBool::new(false) });
        manager.register("test", runtime.clone()).await;

        let error = manager.start("test", &instance.id).await.unwrap_err();
        assert!(error.to_string().contains("handshake rejected"));
        assert!(!runtime.running.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn disabled_provider_cannot_start() {
        let (manager, instance) = manager().await;
        let runtime = Arc::new(FakeRuntime { healthy: true, running: AtomicBool::new(false) });
        manager.register("test", runtime.clone()).await;
        manager.store().unwrap().set_enabled("test", &instance.id, false).await.unwrap();

        assert!(matches!(manager.start("test", &instance.id).await, Err(ProviderRuntimeError::Disabled)));
        assert!(!runtime.running.load(Ordering::SeqCst));
    }
}
