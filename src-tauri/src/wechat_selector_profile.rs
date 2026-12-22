//! Strict selector-profile validation for calibrated WeChat UI drivers.
//!
//! Profiles are durable, versioned selector definitions. Process IDs are kept
//! separately in an in-memory runtime binding because they change whenever
//! WeChat restarts. A driver may only proceed when the profile matches this
//! build, every required selector resolves uniquely, and the PID belongs to a
//! currently running official WeChat process.

use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

pub const SELECTOR_PROFILE_FILE: &str = "wechat-selector-profile.json";

const REQUIRED_SELECTORS: [&str; 7] = [
    "mainWindow",
    "searchTrigger",
    "searchInput",
    "searchResults",
    "conversationHeader",
    "composer",
    "outgoingMessageList",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WeChatSelectorProfile {
    pub profile_id: String,
    pub schema_version: u32,
    pub platform: String,
    pub architecture: String,
    pub client_version: String,
    pub locale: String,
    pub theme: String,
    pub display_scale: String,
    pub selectors: HashMap<String, StableSelector>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StableSelector {
    pub role: String,
    #[serde(default)]
    pub identifier: Option<String>,
    #[serde(default)]
    pub automation_id: Option<String>,
    #[serde(default)]
    pub class_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WeChatRuntimeBinding {
    pub profile_id: String,
    pub process_id: u32,
    pub bound_at_unix_ms: u64,
}

#[derive(Debug, Default)]
pub struct WeChatSelectorBindingRegistry {
    bindings: Mutex<HashMap<u32, WeChatRuntimeBinding>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileValidationError {
    UnsupportedSchema,
    UnsupportedPlatform,
    UnsupportedArchitecture,
    MissingClientVersion,
    MissingMetadata(&'static str),
    InvalidMetadata(&'static str),
    UnsupportedTheme,
    InvalidProfileId,
    InvalidProcessId,
    ProcessNotActive(u32),
    MissingRequiredSelector(&'static str),
    EmptySelector,
    AmbiguousSelector(String),
    SelectorNotFound(String),
    BindingRegistryUnavailable,
    SystemClockUnavailable,
}

impl std::fmt::Display for ProfileValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedSchema => write!(f, "unsupported selector profile schema"),
            Self::UnsupportedPlatform => {
                write!(f, "selector profile platform does not match this build")
            }
            Self::UnsupportedArchitecture => {
                write!(f, "selector profile architecture does not match this build")
            }
            Self::MissingClientVersion => {
                write!(
                    f,
                    "WeChat client version is required for selector calibration"
                )
            }
            Self::MissingMetadata(name) => {
                write!(f, "selector profile metadata is missing: {name}")
            }
            Self::InvalidMetadata(name) => {
                write!(f, "selector profile metadata is invalid: {name}")
            }
            Self::UnsupportedTheme => write!(f, "selector profile theme must be light or dark"),
            Self::InvalidProfileId => write!(f, "selector profile ID is not canonical"),
            Self::InvalidProcessId => {
                write!(f, "runtime binding requires a non-zero WeChat process ID")
            }
            Self::ProcessNotActive(pid) => {
                write!(f, "process {pid} is not an active official WeChat process")
            }
            Self::MissingRequiredSelector(name) => {
                write!(f, "required selector is missing: {name}")
            }
            Self::EmptySelector => {
                write!(
                    f,
                    "selector must include a stable identifier, automation ID, or class name"
                )
            }
            Self::AmbiguousSelector(name) => write!(f, "selector is ambiguous: {name}"),
            Self::SelectorNotFound(name) => {
                write!(f, "selector did not match the inspected client: {name}")
            }
            Self::BindingRegistryUnavailable => {
                write!(f, "selector binding registry is unavailable")
            }
            Self::SystemClockUnavailable => write!(f, "system clock is unavailable"),
        }
    }
}

impl std::error::Error for ProfileValidationError {}

impl WeChatSelectorProfile {
    pub fn canonical_profile_id(&self) -> Result<String, ProfileValidationError> {
        validate_metadata_segment("clientVersion", &self.client_version)?;
        validate_metadata_segment("locale", &self.locale)?;
        validate_metadata_segment("displayScale", &self.display_scale)?;
        if !matches!(self.theme.as_str(), "light" | "dark") {
            return Err(ProfileValidationError::UnsupportedTheme);
        }

        let target = profile_target_segment(&self.platform, &self.architecture)?;
        Ok(format!(
            "wechat.{target}.{}.{}.{}.{}.v{}",
            self.client_version, self.locale, self.theme, self.display_scale, self.schema_version
        ))
    }

    pub fn validate_definition(&self) -> Result<(), ProfileValidationError> {
        if self.schema_version != 1 {
            return Err(ProfileValidationError::UnsupportedSchema);
        }
        if self.platform != current_platform() {
            return Err(ProfileValidationError::UnsupportedPlatform);
        }
        if self.architecture != current_architecture() {
            return Err(ProfileValidationError::UnsupportedArchitecture);
        }
        if self.client_version.trim().is_empty() {
            return Err(ProfileValidationError::MissingClientVersion);
        }
        if self.locale.trim().is_empty() {
            return Err(ProfileValidationError::MissingMetadata("locale"));
        }
        if self.display_scale.trim().is_empty() {
            return Err(ProfileValidationError::MissingMetadata("displayScale"));
        }
        if self.profile_id != self.canonical_profile_id()? {
            return Err(ProfileValidationError::InvalidProfileId);
        }

        for required in REQUIRED_SELECTORS {
            let selector = self
                .selectors
                .get(required)
                .ok_or(ProfileValidationError::MissingRequiredSelector(required))?;
            if selector.role.trim().is_empty()
                || !selector
                    .identifier
                    .as_deref()
                    .is_some_and(|value| !value.trim().is_empty())
                    && !selector
                        .automation_id
                        .as_deref()
                        .is_some_and(|value| !value.trim().is_empty())
                    && !selector
                        .class_name
                        .as_deref()
                        .is_some_and(|value| !value.trim().is_empty())
            {
                return Err(ProfileValidationError::EmptySelector);
            }
        }
        Ok(())
    }

    /// Validate observed match counts gathered from metadata-only UI inspection.
    /// A count other than exactly one fails closed; zero and multiple matches
    /// must never be resolved by choosing the first control.
    pub fn validate_match_counts(
        &self,
        counts: &HashMap<String, usize>,
    ) -> Result<(), ProfileValidationError> {
        for name in REQUIRED_SELECTORS {
            match counts.get(name).copied().unwrap_or(0) {
                0 => return Err(ProfileValidationError::SelectorNotFound(name.to_owned())),
                1 => {}
                _ => return Err(ProfileValidationError::AmbiguousSelector(name.to_owned())),
            }
        }
        Ok(())
    }

    /// Count matches for each required selector in a metadata-only
    /// accessibility tree. Only AXRole plus stable identifier / automationId /
    /// className are compared; labels, titles and text values are never read.
    pub fn match_observed_tree(
        &self,
        tree: &serde_json::Value,
    ) -> Result<HashMap<String, usize>, ProfileValidationError> {
        let mut counts: HashMap<String, usize> = REQUIRED_SELECTORS
            .iter()
            .map(|name| ((*name).to_owned(), 0))
            .collect();
        visit_selector_tree(tree, &self.selectors, &mut counts);
        Ok(counts)
    }

    pub fn profile_path(app_data_dir: &Path) -> PathBuf {
        app_data_dir.join(SELECTOR_PROFILE_FILE)
    }

    pub fn load_from_dir(app_data_dir: &Path) -> Result<Option<Self>, String> {
        let path = Self::profile_path(app_data_dir);
        if !path.exists() {
            return Ok(None);
        }
        let raw = fs::read_to_string(&path)
            .map_err(|error| format!("读取微信控件校准配置失败：{error}"))?;
        let profile: Self = serde_json::from_str(&raw)
            .map_err(|error| format!("微信控件校准配置格式无效：{error}"))?;
        profile
            .validate_definition()
            .map_err(|error| format!("已保存的控件校准配置与当前构建不匹配：{error}"))?;
        Ok(Some(profile))
    }

    /// Persist a definition that already passed `validate_definition`.
    pub fn save_to_dir(&self, app_data_dir: &Path) -> Result<(), String> {
        self.validate_definition()
            .map_err(|error| format!("控件校准配置未通过校验：{error}"))?;
        let path = Self::profile_path(app_data_dir);
        let json = serde_json::to_string_pretty(self)
            .map_err(|error| format!("序列化控件校准配置失败：{error}"))?;
        fs::write(&path, json)
            .map_err(|error| format!("保存控件校准配置失败：{error}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
                .map_err(|error| format!("限制控件校准配置权限失败：{error}"))?;
        }
        Ok(())
    }

    pub fn clear_from_dir(app_data_dir: &Path) -> Result<(), String> {
        let path = Self::profile_path(app_data_dir);
        if path.exists() {
            fs::remove_file(&path)
                .map_err(|error| format!("清除控件校准配置失败：{error}"))?;
        }
        Ok(())
    }
}

fn visit_selector_tree(
    node: &serde_json::Value,
    selectors: &HashMap<String, StableSelector>,
    counts: &mut HashMap<String, usize>,
) {
    let Some(role) = node.get("role").and_then(|value| value.as_str()) else {
        return;
    };
    let identifier = node.get("identifier").and_then(|value| value.as_str());
    let automation_id = node.get("automationId").and_then(|value| value.as_str());
    let class_name = node.get("className").and_then(|value| value.as_str());
    for (name, selector) in selectors {
        if !selector.role.eq_ignore_ascii_case(role) {
            continue;
        }
        let matched = selector
            .identifier
            .as_deref()
            .is_some_and(|value| identifier == Some(value))
            || selector
                .automation_id
                .as_deref()
                .is_some_and(|value| automation_id == Some(value))
            || selector
                .class_name
                .as_deref()
                .is_some_and(|value| class_name == Some(value));
        if matched {
            *counts.entry(name.clone()).or_insert(0) += 1;
        }
    }
    if let Some(children) = node.get("children").and_then(|value| value.as_array()) {
        for child in children {
            visit_selector_tree(child, selectors, counts);
        }
    }
}

impl WeChatSelectorBindingRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn bind(
        &self,
        profile: &WeChatSelectorProfile,
        process_id: u32,
        match_counts: &HashMap<String, usize>,
    ) -> Result<WeChatRuntimeBinding, ProfileValidationError> {
        let active_process_ids = crate::wechat_accessibility::wechat_process_ids()
            .map_err(|_| ProfileValidationError::BindingRegistryUnavailable)?;
        self.bind_with_active_process_ids(profile, process_id, match_counts, &active_process_ids)
    }

    fn bind_with_active_process_ids(
        &self,
        profile: &WeChatSelectorProfile,
        process_id: u32,
        match_counts: &HashMap<String, usize>,
        active_process_ids: &[u32],
    ) -> Result<WeChatRuntimeBinding, ProfileValidationError> {
        profile.validate_definition()?;
        profile.validate_match_counts(match_counts)?;
        if process_id == 0 {
            return Err(ProfileValidationError::InvalidProcessId);
        }
        if !active_process_ids.contains(&process_id) {
            return Err(ProfileValidationError::ProcessNotActive(process_id));
        }

        let bound_at_unix_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| ProfileValidationError::SystemClockUnavailable)?
            .as_millis()
            .try_into()
            .map_err(|_| ProfileValidationError::SystemClockUnavailable)?;
        let binding = WeChatRuntimeBinding {
            profile_id: profile.profile_id.clone(),
            process_id,
            bound_at_unix_ms,
        };
        self.bindings
            .lock()
            .map_err(|_| ProfileValidationError::BindingRegistryUnavailable)?
            .insert(process_id, binding.clone());
        Ok(binding)
    }

    pub fn get(&self, process_id: u32) -> Option<WeChatRuntimeBinding> {
        self.bindings.lock().ok()?.get(&process_id).cloned()
    }

    pub fn remove(&self, process_id: u32) -> Option<WeChatRuntimeBinding> {
        self.bindings.lock().ok()?.remove(&process_id)
    }
}

fn validate_metadata_segment(
    name: &'static str,
    value: &str,
) -> Result<(), ProfileValidationError> {
    if value.trim().is_empty() {
        return Err(ProfileValidationError::MissingMetadata(name));
    }
    if !value
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return Err(ProfileValidationError::InvalidMetadata(name));
    }
    Ok(())
}

fn profile_target_segment(
    platform: &str,
    architecture: &str,
) -> Result<&'static str, ProfileValidationError> {
    match (platform, architecture) {
        ("macos", "arm64") => Ok("macos-arm64"),
        ("macos", "x64") => Ok("macos-x64"),
        ("windows_x64", "x64") => Ok("windows-x64"),
        _ => Err(ProfileValidationError::UnsupportedPlatform),
    }
}

const fn current_platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows_x64"
    } else {
        "unsupported"
    }
}

const fn current_architecture() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "arm64"
    } else if cfg!(target_arch = "x86_64") {
        "x64"
    } else {
        "unsupported"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_profile() -> WeChatSelectorProfile {
        let selector = |role: &str, id: &str| StableSelector {
            role: role.to_owned(),
            identifier: Some(id.to_owned()),
            automation_id: None,
            class_name: None,
        };
        let mut profile = WeChatSelectorProfile {
            profile_id: String::new(),
            schema_version: 1,
            platform: current_platform().to_owned(),
            architecture: current_architecture().to_owned(),
            client_version: "4.1.5.81".to_owned(),
            locale: "zh-CN".to_owned(),
            theme: "light".to_owned(),
            display_scale: "2x".to_owned(),
            selectors: HashMap::from([
                ("mainWindow".to_owned(), selector("AXWindow", "main")),
                (
                    "searchTrigger".to_owned(),
                    selector("AXButton", "search-button"),
                ),
                (
                    "searchInput".to_owned(),
                    selector("AXTextField", "search-input"),
                ),
                (
                    "searchResults".to_owned(),
                    selector("AXList", "search-results"),
                ),
                (
                    "conversationHeader".to_owned(),
                    selector("AXStaticText", "header"),
                ),
                ("composer".to_owned(), selector("AXTextArea", "composer")),
                (
                    "outgoingMessageList".to_owned(),
                    selector("AXTable", "messages"),
                ),
            ]),
        };
        profile.profile_id = profile.canonical_profile_id().unwrap();
        profile
    }

    fn unique_match_counts() -> HashMap<String, usize> {
        REQUIRED_SELECTORS
            .into_iter()
            .map(|name| (name.to_owned(), 1))
            .collect()
    }

    #[test]
    fn profile_id_captures_every_compatibility_dimension() {
        let profile = valid_profile();
        assert_eq!(
            profile.profile_id,
            format!(
                "wechat.{}.4.1.5.81.zh-CN.light.2x.v1",
                profile_target_segment(current_platform(), current_architecture()).unwrap()
            )
        );
    }

    #[test]
    fn serialized_profile_never_contains_a_process_id() {
        let serialized = serde_json::to_value(valid_profile()).unwrap();
        assert!(serialized.get("processId").is_none());
    }

    #[test]
    fn selector_profile_requires_exactly_one_match_per_control() {
        let profile = valid_profile();
        assert!(profile.validate_definition().is_ok());
        assert!(profile
            .validate_match_counts(&unique_match_counts())
            .is_ok());
    }

    #[test]
    fn duplicate_composer_controls_fail_closed() {
        let profile = valid_profile();
        let mut counts = unique_match_counts();
        counts.insert("composer".to_owned(), 2);
        assert_eq!(
            profile.validate_match_counts(&counts),
            Err(ProfileValidationError::AmbiguousSelector(
                "composer".to_owned()
            ))
        );
    }

    #[test]
    fn mismatched_profile_id_is_rejected() {
        let mut profile = valid_profile();
        profile.profile_id.push_str("-wrong");
        assert_eq!(
            profile.validate_definition(),
            Err(ProfileValidationError::InvalidProfileId)
        );
    }

    #[test]
    fn mismatched_platform_and_architecture_are_rejected() {
        let mut wrong_platform = valid_profile();
        wrong_platform.platform = "other".to_owned();
        assert_eq!(
            wrong_platform.validate_definition(),
            Err(ProfileValidationError::UnsupportedPlatform)
        );

        let mut wrong_architecture = valid_profile();
        wrong_architecture.architecture = "other".to_owned();
        assert_eq!(
            wrong_architecture.validate_definition(),
            Err(ProfileValidationError::UnsupportedArchitecture)
        );
    }

    #[test]
    fn unsafe_profile_metadata_and_unknown_theme_are_rejected() {
        let mut unsafe_locale = valid_profile();
        unsafe_locale.locale = "../../zh-CN".to_owned();
        assert_eq!(
            unsafe_locale.canonical_profile_id(),
            Err(ProfileValidationError::InvalidMetadata("locale"))
        );

        let mut unknown_theme = valid_profile();
        unknown_theme.theme = "system".to_owned();
        assert_eq!(
            unknown_theme.canonical_profile_id(),
            Err(ProfileValidationError::UnsupportedTheme)
        );
    }

    #[test]
    fn runtime_binding_accepts_only_an_active_wechat_pid() {
        let registry = WeChatSelectorBindingRegistry::new();
        let profile = valid_profile();
        let counts = unique_match_counts();
        assert_eq!(
            registry.bind_with_active_process_ids(&profile, 0, &counts, &[42]),
            Err(ProfileValidationError::InvalidProcessId)
        );
        assert_eq!(
            registry.bind_with_active_process_ids(&profile, 41, &counts, &[42]),
            Err(ProfileValidationError::ProcessNotActive(41))
        );

        let binding = registry
            .bind_with_active_process_ids(&profile, 42, &counts, &[42])
            .unwrap();
        assert_eq!(binding.profile_id, profile.profile_id);
        assert_eq!(binding.process_id, 42);
        assert_eq!(registry.get(42), Some(binding));
    }

    fn synthetic_tree() -> serde_json::Value {
        let mut controls: Vec<serde_json::Value> = REQUIRED_SELECTORS
            .iter()
            .map(|name| {
                serde_json::json!({
                    "role": "AXGroup",
                    "identifier": format!("stable-{name}"),
                    "title": "ignored visible label",
                    "children": []
                })
            })
            .collect();
        controls.push(serde_json::json!({
            "role": "AXStaticText",
            "identifier": "message-body",
            "title": "private message content",
            "children": []
        }));
        serde_json::json!({
            "role": "AXApplication",
            "children": [{"role": "AXWindow", "children": controls}]
        })
    }

    fn profile_for_synthetic_tree() -> WeChatSelectorProfile {
        let mut profile = valid_profile();
        for name in REQUIRED_SELECTORS {
            profile.selectors.insert(
                name.to_owned(),
                StableSelector {
                    role: "AXGroup".to_owned(),
                    identifier: Some(format!("stable-{name}")),
                    automation_id: None,
                    class_name: None,
                },
            );
        }
        profile
    }

    #[test]
    fn observed_tree_matching_uses_only_stable_identity_and_requires_uniqueness() {
        let profile = profile_for_synthetic_tree();
        let tree = synthetic_tree();
        let counts = profile.match_observed_tree(&tree).unwrap();
        assert!(profile.validate_match_counts(&counts).is_ok());

        // Text labels are never treated as selector keys.
        let mut ambiguous = tree;
        ambiguous["children"][0]["children"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "role": "AXGroup",
                "identifier": "stable-composer",
                "title": "another visible label",
                "children": []
            }));
        let counts = profile.match_observed_tree(&ambiguous).unwrap();
        assert_eq!(
            profile.validate_match_counts(&counts),
            Err(ProfileValidationError::AmbiguousSelector(
                "composer".to_owned()
            ))
        );
    }
}
