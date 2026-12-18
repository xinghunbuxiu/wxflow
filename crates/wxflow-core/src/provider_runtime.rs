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

        if let Err(error) = result {
            let message = error.to_string();
            let _ = store.transition(source_type, instance_id, "failed", Some(&message)).await;
            return Err(error);
        }
        result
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

impl std::error::Error for ProviderRuntimeError {}
