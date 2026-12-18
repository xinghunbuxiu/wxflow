use std::{collections::HashMap, sync::Arc};

use crate::source::{SourceAdapter, SourceCapabilities, SourcePlatform};

/// Owns configured source instances. Multiple instances may share one provider type. Providers are optional: an unavailable
/// provider must never prevent the local database or MCP service from starting.
#[derive(Clone, Default)]
pub struct SourceRegistry {
    adapters: HashMap<(String, String), Arc<dyn SourceAdapter>>,
}

impl SourceRegistry {
    pub fn new() -> Self { Self::default() }

    /// Register one configured provider instance under its stable instance ID.
    /// Duplicate registrations are rejected instead of silently replacing one.
    pub fn register(&mut self, adapter: Arc<dyn SourceAdapter>) -> Result<(), RegistryError> {
        let key = (adapter.source_type().to_owned(), adapter.source_instance_id().to_owned());
        if self.adapters.contains_key(&key) {
            return Err(RegistryError::AlreadyRegistered(format!("{}/{}", key.0, key.1)));
        }
        self.adapters.insert(key, adapter);
        Ok(())
    }

    pub fn get(&self, source_type: &str, source_instance_id: &str) -> Result<Arc<dyn SourceAdapter>, RegistryError> {
        let key = (source_type.to_owned(), source_instance_id.to_owned());
        self.adapters.get(&key).cloned()
            .ok_or_else(|| RegistryError::NotRegistered(format!("{source_type}/{source_instance_id}")))
    }

    /// Returns only adapters that explicitly declare support for this build target.
    pub fn available(&self) -> Vec<(String, String, SourceCapabilities)> {
        self.adapters.iter().filter_map(|((source_type, instance_id), adapter)| {
            let capabilities = adapter.capabilities();
            supports_current_platform(&capabilities.supported_platforms)
                .then_some((source_type.clone(), instance_id.clone(), capabilities))
        }).collect()
    }

    pub fn get_for_current_platform(
        &self,
        source_type: &str,
        source_instance_id: &str,
    ) -> Result<Arc<dyn SourceAdapter>, RegistryError> {
        let adapter = self.get(source_type, source_instance_id)?;
        let capabilities = adapter.capabilities();
        if !supports_current_platform(&capabilities.supported_platforms) {
            return Err(RegistryError::UnsupportedPlatform {
                source_type: adapter.source_type().to_owned(),
                current: current_platform_name(),
            });
        }
        Ok(adapter)
    }
}

pub fn supports_current_platform(supported: &[SourcePlatform]) -> bool {
    if supported.contains(&SourcePlatform::Any) { return true; }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    { supported.contains(&SourcePlatform::WindowsX64) }

    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    { supported.contains(&SourcePlatform::MacosIntel) }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    { supported.contains(&SourcePlatform::MacosArm64) }

    #[cfg(not(any(
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64")
    )))]
    { false }
}

fn current_platform_name() -> &'static str {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    { "windows_x64" }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    { "macos_intel" }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    { "macos_arm64" }
    #[cfg(not(any(
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64")
    )))]
    { "unsupported_build_target" }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryError {
    AlreadyRegistered(String),
    NotRegistered(String),
    UnsupportedPlatform { source_type: String, current: &'static str },
}

impl std::fmt::Display for RegistryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AlreadyRegistered(source_type) =>
                write!(f, "source instance '{source_type}' is already registered"),
            Self::NotRegistered(source_type) =>
                write!(f, "source instance '{source_type}' is not registered"),
            Self::UnsupportedPlatform { source_type, current } =>
                write!(f, "source adapter '{source_type}' does not support current platform '{current}'"),
        }
    }
}
impl std::error::Error for RegistryError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_neutral_adapter_is_available_on_current_build() {
        assert!(supports_current_platform(&[SourcePlatform::Any]));
    }

    #[test]
    fn platform_limited_adapter_is_not_assumed_available() {
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        assert!(!supports_current_platform(&[SourcePlatform::MacosIntel]));
        #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
        assert!(!supports_current_platform(&[SourcePlatform::WindowsX64]));
    }
}
