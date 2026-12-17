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
    /// Opaque provider cursor. wxflow stores and returns it without decoding.
    pub next_cursor: Option<String>,
    pub has_more: bool,
}

#[async_trait::async_trait]
pub trait SourceAdapter: Send + Sync {
    fn source_type(&self) -> &'static str;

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
