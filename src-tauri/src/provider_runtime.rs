use std::{collections::HashMap, sync::Arc};

use async_trait::async_trait;
use tauri::{AppHandle, Manager};
use tokio::sync::Mutex;
use wxflow_core::{
    provider_instance::ProviderInstance,
    provider_runtime::ProviderRuntime,
};

use crate::provider_process::SidecarProcess;

/// Windows wxauto sidecar runtime. The executable name is adapter-owned and
/// resolved only under Tauri's bundled resource directory.
pub struct WxautoSidecarRuntime {
    app: AppHandle,
    processes: Mutex<HashMap<String, Arc<SidecarProcess>>>,
}

impl WxautoSidecarRuntime {
    pub fn new(app: AppHandle) -> Self {
        Self { app, processes: Mutex::new(HashMap::new()) }
    }

    fn process_key(instance: &ProviderInstance) -> String {
        format!("{}/{}", instance.source_type, instance.id)
    }

    fn executable_path(&self) -> Result<std::path::PathBuf, String> {
        #[cfg(target_os = "windows")]
        let filename = "wxauto-sidecar.exe";
        #[cfg(not(target_os = "windows"))]
        let filename = "wxauto-sidecar";
        let resource_dir = self.app.path().resource_dir()
            .map_err(|error| format!("cannot resolve app resource directory: {error}"))?;
        Ok(resource_dir.join("providers").join(filename))
    }
}

#[async_trait]
impl ProviderRuntime for WxautoSidecarRuntime {
    async fn start(&self, instance: &ProviderInstance) -> Result<(), String> {
        if instance.source_type != "wxauto" {
            return Err("wxauto runtime cannot start another provider type".into());
        }
        let key = Self::process_key(instance);
        if self.processes.lock().await.contains_key(&key) {
            return Err("sidecar process already exists for this instance".into());
        }
        let executable = self.executable_path()?;
        if !executable.is_file() {
            return Err(format!("bundled wxauto sidecar is missing: {}", executable.display()));
        }
        let process = SidecarProcess::spawn(&executable, &[], "wxauto", &instance.id)
            .await.map_err(|error| error.to_string())?;
        self.processes.lock().await.insert(key, Arc::new(process));
        Ok(())
    }

    async fn health_check(&self, instance: &ProviderInstance) -> Result<(), String> {
        let key = Self::process_key(instance);
        let processes = self.processes.lock().await;
        let process = processes.get(&key).ok_or_else(|| "sidecar process is not running".to_owned())?;
        process.health_check().await.map(|_| ()).map_err(|error| error.to_string())
    }

    async fn stop(&self, instance: &ProviderInstance) -> Result<(), String> {
        let key = Self::process_key(instance);
        let process = self.processes.lock().await.remove(&key);
        if let Some(process) = process {
            process.shutdown().await.map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}
