use std::io::{Error as IoError, ErrorKind};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::source::{
    AdapterResult, MessageDirection, SourceAccount, SourceAdapter, SourceCapabilities,
    SourceContact, SourceConversation, SourceMessage, SourcePage, SourcePlatform,
};

const PAGE_LIMIT_MAX: u32 = 500;

/// Versioned, portable interchange format. One bundle can contain multiple
/// source accounts; provider IDs and timestamps are preserved verbatim.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportBundleV1 {
    pub schema_version: u32,
    pub source_type: String,
    /// Stable identity of the import source instance. Older v1 bundles map to
    /// the migration-compatible legacy instance.
    #[serde(default = "default_instance_id")]
    pub source_instance_id: String,
    pub exported_at: String,
    pub accounts: Vec<ImportAccount>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportAccount {
    pub source_account_id: String,
    pub display_name: Option<String>,
    #[serde(default = "default_status")]
    pub status: String,
    #[serde(default)]
    pub contacts: Vec<ImportContact>,
    #[serde(default)]
    pub conversations: Vec<ImportConversation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportContact {
    pub source_contact_id: String,
    pub display_name: String,
    pub remark: Option<String>,
    pub contact_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportConversation {
    pub source_conversation_id: String,
    pub conversation_type: String,
    pub title: Option<String>,
    pub last_message_at: Option<String>,
    #[serde(default)]
    pub messages: Vec<ImportMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportMessage {
    pub source_message_id: String,
    pub sender_source_contact_id: Option<String>,
    pub direction: MessageDirection,
    pub message_type: String,
    pub content_text: Option<String>,
    pub source_created_at: String,
    pub raw_metadata: Option<Value>,
}

fn default_status() -> String { "imported".to_owned() }
fn default_instance_id() -> String { "legacy-default".to_owned() }

impl ImportBundleV1 {
    pub fn validate(&self) -> AdapterResult<()> {
        if self.schema_version != 1 {
            return Err(invalid(format!("unsupported import schema version {}", self.schema_version)));
        }
        if self.source_type.trim().is_empty() || self.source_instance_id.trim().is_empty() || self.exported_at.trim().is_empty() {
            return Err(invalid("source_type and exported_at are required"));
        }

        let mut account_ids = std::collections::HashSet::new();
        for account in &self.accounts {
            require_id(&account.source_account_id, "account")?;
            if !account_ids.insert(&account.source_account_id) {
                return Err(invalid(format!("duplicate account id '{}'", account.source_account_id)));
            }

            let mut contact_ids = std::collections::HashSet::new();
            for contact in &account.contacts {
                require_id(&contact.source_contact_id, "contact")?;
                if !contact_ids.insert(&contact.source_contact_id) {
                    return Err(invalid(format!("duplicate contact id '{}'", contact.source_contact_id)));
                }
            }

            let mut conversation_ids = std::collections::HashSet::new();
            for conversation in &account.conversations {
                require_id(&conversation.source_conversation_id, "conversation")?;
                if !conversation_ids.insert(&conversation.source_conversation_id) {
                    return Err(invalid(format!("duplicate conversation id '{}'", conversation.source_conversation_id)));
                }
                let mut message_ids = std::collections::HashSet::new();
                for message in &conversation.messages {
                    require_id(&message.source_message_id, "message")?;
                    if message.source_created_at.trim().is_empty() {
                        return Err(invalid(format!("message '{}' has no source timestamp", message.source_message_id)));
                    }
                    if !message_ids.insert(&message.source_message_id) {
                        return Err(invalid(format!("duplicate message id '{}' in conversation '{}'",
                            message.source_message_id, conversation.source_conversation_id)));
                    }
                }
            }
        }
        Ok(())
    }
}

/// Read-only provider for wxflow's portable import bundle. It works on both
/// required desktop targets and deliberately does not claim incremental/live
/// synchronization.
#[derive(Debug, Clone)]
pub struct ImportBundleAdapter {
    bundle: ImportBundleV1,
}

impl ImportBundleAdapter {
    pub fn new(bundle: ImportBundleV1) -> AdapterResult<Self> {
        bundle.validate()?;
        Ok(Self { bundle })
    }

    pub fn declared_capabilities() -> SourceCapabilities {
        SourceCapabilities {
            supported_platforms: vec![SourcePlatform::Any],
            supports_accounts: true,
            supports_contacts: true,
            supports_conversations: true,
            supports_messages: true,
            supports_search: true,
            supports_import: true,
            supports_incremental_sync: false,
            supports_live_events: false,
        }
    }

    fn account(&self, source_account_id: &str) -> AdapterResult<&ImportAccount> {
        self.bundle.accounts.iter()
            .find(|account| account.source_account_id == source_account_id)
            .ok_or_else(|| invalid(format!("account '{}' is not present in import bundle", source_account_id)))
    }
}

#[async_trait::async_trait]
impl SourceAdapter for ImportBundleAdapter {
    fn source_type(&self) -> &str { &self.bundle.source_type }

    fn source_instance_id(&self) -> &str { &self.bundle.source_instance_id }

    fn capabilities(&self) -> SourceCapabilities { Self::declared_capabilities() }

    async fn list_accounts(&self) -> AdapterResult<Vec<SourceAccount>> {
        Ok(self.bundle.accounts.iter().map(|account| SourceAccount {
            source_account_id: account.source_account_id.clone(),
            display_name: account.display_name.clone(),
            status: account.status.clone(),
        }).collect())
    }

    async fn list_contacts(
        &self, source_account_id: &str, cursor: Option<&str>, limit: u32,
    ) -> AdapterResult<SourcePage<SourceContact>> {
        let account = self.account(source_account_id)?;
        let items = account.contacts.iter().map(|contact| SourceContact {
            source_contact_id: contact.source_contact_id.clone(),
            display_name: contact.display_name.clone(),
            remark: contact.remark.clone(),
            contact_type: contact.contact_type.clone(),
        }).collect();
        Ok(page(items, cursor, limit)?)
    }

    async fn list_conversations(
        &self, source_account_id: &str, cursor: Option<&str>, limit: u32,
    ) -> AdapterResult<SourcePage<SourceConversation>> {
        let account = self.account(source_account_id)?;
        let items = account.conversations.iter().map(|conversation| SourceConversation {
            source_conversation_id: conversation.source_conversation_id.clone(),
            conversation_type: conversation.conversation_type.clone(),
            title: conversation.title.clone(),
            last_message_at: conversation.last_message_at.clone(),
        }).collect();
        Ok(page(items, cursor, limit)?)
    }

    async fn list_messages(
        &self, source_account_id: &str, source_conversation_id: &str,
        cursor: Option<&str>, limit: u32,
    ) -> AdapterResult<SourcePage<SourceMessage>> {
        let account = self.account(source_account_id)?;
        let conversation = account.conversations.iter()
            .find(|item| item.source_conversation_id == source_conversation_id)
            .ok_or_else(|| invalid(format!("conversation '{}' is not present in account '{}'",
                source_conversation_id, source_account_id)))?;
        Ok(page(conversation.messages.iter().map(|message| to_source_message(
            source_conversation_id, message
        )).collect(), cursor, limit)?)
    }

    async fn search_messages(
        &self, source_account_id: &str, query: &str,
        cursor: Option<&str>, limit: u32,
    ) -> AdapterResult<SourcePage<SourceMessage>> {
        let account = self.account(source_account_id)?;
        let needle = query.to_lowercase();
        let items = account.conversations.iter().flat_map(|conversation| {
            conversation.messages.iter().filter_map(|message| {
                let content = message.content_text.as_deref().unwrap_or_default();
                content.to_lowercase().contains(&needle).then(|| {
                    to_source_message(&conversation.source_conversation_id, message)
                })
            })
        }).collect();
        Ok(page(items, cursor, limit)?)
    }
}

fn to_source_message(conversation_id: &str, message: &ImportMessage) -> SourceMessage {
    SourceMessage {
        source_message_id: message.source_message_id.clone(),
        source_conversation_id: conversation_id.to_owned(),
        sender_source_contact_id: message.sender_source_contact_id.clone(),
        direction: message.direction.clone(),
        message_type: message.message_type.clone(),
        content_text: message.content_text.clone(),
        source_created_at: message.source_created_at.clone(),
        raw_metadata: message.raw_metadata.clone(),
    }
}

fn page<T>(items: Vec<T>, cursor: Option<&str>, limit: u32) -> AdapterResult<SourcePage<T>> {
    let offset = match cursor {
        None => 0,
        Some(value) => value.strip_prefix("import-v1:")
            .and_then(|raw| raw.parse::<usize>().ok())
            .ok_or_else(|| invalid("invalid import cursor"))?,
    };
    let limit = limit.clamp(1, PAGE_LIMIT_MAX) as usize;
    if offset > items.len() { return Err(invalid("import cursor is beyond the end of the collection")); }
    let end = offset.saturating_add(limit).min(items.len());
    let has_more = end < items.len();
    let next_cursor = has_more.then(|| format!("import-v1:{end}"));
    Ok(SourcePage { items: items.into_iter().skip(offset).take(end - offset).collect(), next_cursor, has_more })
}

fn require_id(value: &str, kind: &str) -> AdapterResult<()> {
    if value.trim().is_empty() { Err(invalid(format!("{kind} id cannot be empty"))) } else { Ok(()) }
}

fn invalid(message: impl Into<String>) -> Box<dyn std::error::Error + Send + Sync> {
    Box::new(IoError::new(ErrorKind::InvalidData, message.into()))
}

#[cfg(test)]
mod tests {
    use super::*;


    #[test]
    fn older_v1_bundle_defaults_to_legacy_instance() {
        let bundle: ImportBundleV1 = serde_json::from_str(
            r#"{"schema_version":1,"source_type":"wxauto","exported_at":"2026-12-18T12:00:00+08:00","accounts":[]}"#
        ).unwrap();
        assert_eq!(bundle.source_instance_id, "legacy-default");
        assert!(bundle.validate().is_ok());
    }

    #[test]
    fn rejects_duplicate_message_ids_within_a_conversation() {
        let bundle = ImportBundleV1 {
            schema_version: 1,
            source_type: "wxauto".into(),
            source_instance_id: "legacy-default".into(),
            exported_at: "2026-12-18T12:00:00+08:00".into(),
            accounts: vec![ImportAccount {
                source_account_id: "me".into(), display_name: None, status: "imported".into(),
                contacts: vec![],
                conversations: vec![ImportConversation {
                    source_conversation_id: "chat".into(), conversation_type: "direct".into(),
                    title: None, last_message_at: None,
                    messages: vec![
                        ImportMessage { source_message_id: "m1".into(), sender_source_contact_id: None,
                            direction: MessageDirection::Incoming, message_type: "text".into(),
                            content_text: Some("one".into()), source_created_at: "2026-12-18T10:00:00+08:00".into(), raw_metadata: None },
                        ImportMessage { source_message_id: "m1".into(), sender_source_contact_id: None,
                            direction: MessageDirection::Incoming, message_type: "text".into(),
                            content_text: Some("duplicate".into()), source_created_at: "2026-12-18T10:01:00+08:00".into(), raw_metadata: None },
                    ],
                }],
            }],
        };
        assert!(bundle.validate().is_err());
    }

    #[test]
    fn import_provider_does_not_claim_live_or_incremental_sync() {
        let capabilities = ImportBundleAdapter::declared_capabilities();
        assert!(capabilities.supports_import);
        assert!(!capabilities.supports_incremental_sync);
        assert!(!capabilities.supports_live_events);
        assert_eq!(capabilities.supported_platforms, vec![SourcePlatform::Any]);
    }

    #[test]
    fn cursor_paginates_without_dropping_records() {
        let first = page(vec![1, 2, 3], None, 2).unwrap();
        assert_eq!(first.items, vec![1, 2]);
        assert_eq!(first.next_cursor.as_deref(), Some("import-v1:2"));
        let second = page(vec![1, 2, 3], first.next_cursor.as_deref(), 2).unwrap();
        assert_eq!(second.items, vec![3]);
        assert!(!second.has_more);
    }
}
