//! Strict selector-profile validation for calibrated WeChat UI drivers.
//!
//! Profiles are data-only. They cannot execute actions, contain message text,
//! or fall back to nickname/visible-label matching. A driver may only proceed
//! when every required selector resolves uniquely inside the intended PID.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WeChatSelectorProfile {
    pub schema_version: u32,
    pub platform: String,
    pub client_version: String,
    pub process_id: u32,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileValidationError {
    UnsupportedSchema,
    UnsupportedPlatform,
    MissingClientVersion,
    InvalidProcessId,
    MissingRequiredSelector(&'static str),
    EmptySelector,
    AmbiguousSelector(String),
    SelectorNotFound(String),
}

impl std::fmt::Display for ProfileValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedSchema => write!(f, "unsupported selector profile schema"),
            Self::UnsupportedPlatform => write!(f, "selector profile platform does not match this build"),
            Self::MissingClientVersion => write!(f, "WeChat client version is required for selector calibration"),
            Self::InvalidProcessId => write!(f, "selector profile requires a non-zero WeChat process ID"),
            Self::MissingRequiredSelector(name) => write!(f, "required selector is missing: {name}"),
            Self::EmptySelector => write!(f, "selector must include a stable identifier, automation ID, or class name"),
            Self::AmbiguousSelector(name) => write!(f, "selector is ambiguous: {name}"),
            Self::SelectorNotFound(name) => write!(f, "selector did not match the inspected client: {name}"),
        }
    }
}

impl std::error::Error for ProfileValidationError {}

impl WeChatSelectorProfile {
    pub fn validate_definition(&self, expected_platform: &str) -> Result<(), ProfileValidationError> {
        if self.schema_version != 1 { return Err(ProfileValidationError::UnsupportedSchema); }
        if self.platform != expected_platform { return Err(ProfileValidationError::UnsupportedPlatform); }
        if self.client_version.trim().is_empty() { return Err(ProfileValidationError::MissingClientVersion); }
        if self.process_id == 0 { return Err(ProfileValidationError::InvalidProcessId); }

        for required in ["mainWindow", "conversationHeader", "composer", "outgoingMessageList"] {
            let selector = self.selectors.get(required)
                .ok_or(ProfileValidationError::MissingRequiredSelector(required))?;
            if selector.role.trim().is_empty()
                || !selector.identifier.as_deref().is_some_and(|v| !v.trim().is_empty())
                    && !selector.automation_id.as_deref().is_some_and(|v| !v.trim().is_empty())
                    && !selector.class_name.as_deref().is_some_and(|v| !v.trim().is_empty())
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
        for name in ["mainWindow", "conversationHeader", "composer", "outgoingMessageList"] {
            match counts.get(name).copied().unwrap_or(0) {
                0 => return Err(ProfileValidationError::SelectorNotFound(name.to_owned())),
                1 => {}
                _ => return Err(ProfileValidationError::AmbiguousSelector(name.to_owned())),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_profile() -> WeChatSelectorProfile {
        let selector = |role: &str, id: &str| StableSelector {
            role: role.to_owned(), identifier: Some(id.to_owned()),
            automation_id: None, class_name: None,
        };
        WeChatSelectorProfile {
            schema_version: 1,
            platform: "macos".to_owned(),
            client_version: "calibrate-me".to_owned(),
            process_id: 1234,
            selectors: HashMap::from([
                ("mainWindow".to_owned(), selector("AXWindow", "main")),
                ("conversationHeader".to_owned(), selector("AXStaticText", "header")),
                ("composer".to_owned(), selector("AXTextArea", "composer")),
                ("outgoingMessageList".to_owned(), selector("AXTable", "messages")),
            ]),
        }
    }

    #[test]
    fn selector_profile_requires_exactly_one_match_per_control() {
        let profile = valid_profile();
        let counts = HashMap::from([
            ("mainWindow".to_owned(), 1),
            ("conversationHeader".to_owned(), 1),
            ("composer".to_owned(), 1),
            ("outgoingMessageList".to_owned(), 1),
        ]);
        assert!(profile.validate_definition("macos").is_ok());
        assert!(profile.validate_match_counts(&counts).is_ok());
    }

    #[test]
    fn duplicate_composer_controls_fail_closed() {
        let profile = valid_profile();
        let counts = HashMap::from([
            ("mainWindow".to_owned(), 1),
            ("conversationHeader".to_owned(), 1),
            ("composer".to_owned(), 2),
            ("outgoingMessageList".to_owned(), 1),
        ]);
        assert_eq!(
            profile.validate_match_counts(&counts),
            Err(ProfileValidationError::AmbiguousSelector("composer".to_owned()))
        );
    }
}
