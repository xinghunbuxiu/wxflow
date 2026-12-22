//! Outbound message transport contracts.
//!
//! This module deliberately contains no default transport. A platform adapter
//! must prove the logged-in account and exact recipient before submitting text,
//! and must return a verifiable receipt. Unknown outcomes are never retried as
//! if they were definite failures.

use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

use async_trait::async_trait;

use crate::{source::SourcePlatform, source_registry::supports_current_platform};

#[derive(Debug, Clone)]
pub struct OutboundTransportCapabilities {
    pub supported_platforms: Vec<SourcePlatform>,
    pub supports_account_verification: bool,
    pub supports_recipient_verification: bool,
    pub supports_delivery_receipts: bool,
    pub supports_idempotency: bool,
}

impl OutboundTransportCapabilities {
    pub fn is_safe_for_automatic_send(&self) -> bool {
        self.supports_account_verification
            && self.supports_recipient_verification
            && self.supports_delivery_receipts
            && self.supports_idempotency
            && supports_current_platform(&self.supported_platforms)
    }
}

#[derive(Debug, Clone)]
pub struct OutboundMessage {
    pub account_id: String,
    pub source_account_id: String,
    pub contact_id: String,
    pub source_contact_id: String,
    pub conversation_id: String,
    /// Stable provider-side conversation identifier (for WeChat direct chats, the wxid).
    pub source_conversation_id: String,
    /// Frozen exact search rule approved with the plan preview.
    pub target_kind: String,
    pub target_search_mode: String,
    pub target_search_value: String,
    pub message_text: String,
    pub idempotency_key: String,
}

#[derive(Debug, Clone)]
pub struct OutboundReceipt {
    /// Provider-side message identifier, not a wxflow-generated ID.
    pub provider_message_id: String,
    /// Time at which the adapter verified provider acceptance.
    pub accepted_at: String,
    /// The account and recipient identity actually verified by the adapter.
    pub verified_source_account_id: String,
    pub verified_source_contact_id: String,
    pub verified_source_conversation_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutboundSendError {
    NotReady(String),
    RecipientMismatch,
    AccountMismatch,
    DefiniteFailure(String),
    /// The UI/provider may have accepted the message, but no reliable receipt
    /// was observed. The queue must reconcile before another attempt.
    OutcomeUnknown(String),
}

impl std::fmt::Display for OutboundSendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotReady(reason) => write!(f, "outbound transport is not ready: {reason}"),
            Self::RecipientMismatch => write!(
                f,
                "active conversation does not match the intended recipient"
            ),
            Self::AccountMismatch => write!(
                f,
                "active WeChat account does not match the intended account"
            ),
            Self::DefiniteFailure(reason) => write!(f, "message was not submitted: {reason}"),
            Self::OutcomeUnknown(reason) => write!(
                f,
                "message submission outcome is unknown and requires reconciliation: {reason}"
            ),
        }
    }
}
impl std::error::Error for OutboundSendError {}

#[async_trait]
pub trait OutboundMessageTransport: Send + Sync {
    fn transport_type(&self) -> &str;
    fn transport_instance_id(&self) -> &str {
        "default"
    }
    fn capabilities(&self) -> OutboundTransportCapabilities;

    /// Must re-check the active logged-in account and selected conversation
    /// immediately before typing/submitting. It must not send on identity drift.
    async fn send_text(
        &self,
        message: OutboundMessage,
    ) -> Result<OutboundReceipt, OutboundSendError>;
}

#[derive(Clone, Default)]
pub struct OutboundTransportRegistry {
    transports: Arc<RwLock<HashMap<(String, String), Arc<dyn OutboundMessageTransport>>>>,
}

impl OutboundTransportRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, transport: Arc<dyn OutboundMessageTransport>) -> Result<(), String> {
        let key = (
            transport.transport_type().to_owned(),
            transport.transport_instance_id().to_owned(),
        );
        let mut guard = self
            .transports
            .write()
            .map_err(|_| "outbound registry lock poisoned".to_owned())?;
        if guard.contains_key(&key) {
            return Err(format!(
                "outbound transport {}/{} is already registered",
                key.0, key.1
            ));
        }
        guard.insert(key, transport);
        Ok(())
    }

    pub fn get(
        &self,
        transport_type: &str,
        instance_id: &str,
    ) -> Result<Arc<dyn OutboundMessageTransport>, String> {
        self.transports
            .read()
            .map_err(|_| "outbound registry lock poisoned".to_owned())?
            .get(&(transport_type.to_owned(), instance_id.to_owned()))
            .cloned()
            .ok_or_else(|| {
                format!("outbound transport {transport_type}/{instance_id} is not registered")
            })
    }

    pub fn available(
        &self,
    ) -> Result<Vec<(String, String, OutboundTransportCapabilities)>, String> {
        let guard = self
            .transports
            .read()
            .map_err(|_| "outbound registry lock poisoned".to_owned())?;
        Ok(guard
            .iter()
            .map(|((kind, id), transport)| (kind.clone(), id.clone(), transport.capabilities()))
            .collect())
    }

    pub fn get_for_current_platform(
        &self,
        transport_type: &str,
        instance_id: &str,
    ) -> Result<Arc<dyn OutboundMessageTransport>, String> {
        let transport = self.get(transport_type, instance_id)?;
        let capabilities = transport.capabilities();
        if !capabilities.is_safe_for_automatic_send() {
            return Err(format!("outbound transport {transport_type}/{instance_id} has not passed account, recipient, receipt, idempotency and platform capability requirements"));
        }
        Ok(transport)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_send_requires_all_identity_and_receipt_guards() {
        let safe = OutboundTransportCapabilities {
            supported_platforms: vec![SourcePlatform::Any],
            supports_account_verification: true,
            supports_recipient_verification: true,
            supports_delivery_receipts: true,
            supports_idempotency: true,
        };
        assert!(safe.is_safe_for_automatic_send());
        let unsafe_caps = OutboundTransportCapabilities {
            supports_recipient_verification: false,
            ..safe.clone()
        };
        assert!(!unsafe_caps.is_safe_for_automatic_send());
    }

    #[test]
    fn unsupported_platform_is_not_accepted() {
        let caps = OutboundTransportCapabilities {
            supported_platforms: vec![SourcePlatform::WindowsX64],
            supports_account_verification: true,
            supports_recipient_verification: true,
            supports_delivery_receipts: true,
            supports_idempotency: true,
        };
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        assert!(!caps.is_safe_for_automatic_send());
    }
}
