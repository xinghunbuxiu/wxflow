use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Errors returned by a source adapter. Adapter errors must preserve enough
/// context for the UI/logs without exposing message bodies or credentials.
pub type AdapterResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceAccount {
    pub source_account_id: String,
    pub display_name: Option<String>,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceContact {
    pub source_contact_id: String,
    pub display_name: String,
    pub remark: Option<String>,
    pub contact_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceConversation {
    pub source_conversation_id: String,
    pub conversation_type: String,
    pub title: Option<String>,
    pub last_message_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageDirection {
    Incoming,
    Outgoing,
    System,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceMessage {
    pub source_message_id: String,
    pub source_conversation_id: String,
    pub sender_source_contact_id: Option<String>,
    pub direction: MessageDirection,
    pub message_type: String,
    pub content_text: Option<String>,
    /// Preserve source timestamp as supplied; adapters must not silently
    /// reinterpret timezone or precision.
    pub source_created_at: String,
    pub raw_metadata: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourcePage<T> {
    pub items: Vec<T>,
    /// Opaque provider cursor. During pagination it resumes the next page; on
    /// a terminal page an incremental-capable provider may return a durable
    /// high-watermark for the next sync. wxflow stores it without decoding.
    pub next_cursor: Option<String>,
    pub has_more: bool,
}

/// Runtime targets an adapter has explicitly validated. This is a
/// capability declaration, not a guess based on the host operating system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourcePlatform {
    WindowsX64,
    MacosIntel,
    MacosArm64,
    Any,
}

/// Features a provider can actually deliver. Import-only providers must not
/// advertise incremental sync or live events.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceCapabilities {
    pub supported_platforms: Vec<SourcePlatform>,
    pub supports_accounts: bool,
    pub supports_contacts: bool,
    pub supports_conversations: bool,
    pub supports_messages: bool,
    pub supports_search: bool,
    pub supports_import: bool,
    pub supports_incremental_sync: bool,
    pub supports_live_events: bool,
}

#[async_trait::async_trait]
pub trait SourceAdapter: Send + Sync {
    fn source_type(&self) -> &str;

    /// Stable identity for one configured provider instance. The default keeps
    /// legacy single-instance adapters isolated under a migration-safe ID.
    fn source_instance_id(&self) -> &str { "legacy-default" }

    fn capabilities(&self) -> SourceCapabilities;

    async fn list_accounts(&self) -> AdapterResult<Vec<SourceAccount>>;

    async fn list_contacts(
        &self,
        source_account_id: &str,
        cursor: Option<&str>,
        limit: u32,
    ) -> AdapterResult<SourcePage<SourceContact>>;

    async fn list_conversations(
        &self,
        source_account_id: &str,
        cursor: Option<&str>,
        limit: u32,
    ) -> AdapterResult<SourcePage<SourceConversation>>;

    async fn list_messages(
        &self,
        source_account_id: &str,
        source_conversation_id: &str,
        cursor: Option<&str>,
        limit: u32,
    ) -> AdapterResult<SourcePage<SourceMessage>>;

    async fn search_messages(
        &self,
        source_account_id: &str,
        query: &str,
        cursor: Option<&str>,
        limit: u32,
    ) -> AdapterResult<SourcePage<SourceMessage>>;
}


#[cfg(test)]
mod capability_tests {
    use super::*;

    #[test]
    fn import_only_provider_does_not_claim_live_sync() {
        let capabilities = SourceCapabilities {
            supported_platforms: vec![SourcePlatform::MacosIntel],
            supports_accounts: true,
            supports_contacts: true,
            supports_conversations: true,
            supports_messages: true,
            supports_search: false,
            supports_import: true,
            supports_incremental_sync: false,
            supports_live_events: false,
        };

        assert!(capabilities.supports_import);
        assert!(!capabilities.supports_incremental_sync);
        assert!(!capabilities.supports_live_events);
        assert_eq!(capabilities.supported_platforms, vec![SourcePlatform::MacosIntel]);
    }
}
