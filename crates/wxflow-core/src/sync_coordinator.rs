use std::{collections::HashSet, io::{Error as IoError, ErrorKind}, sync::Arc};

use crate::{
    source::{AdapterResult, SourceAdapter},
    source_registry::{RegistryError, SourceRegistry},
    sync::SyncStore,
};

const PAGE_SIZE: u32 = 200;
const MAX_PAGES_PER_COLLECTION: usize = 100_000;

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncReport {
    pub source_type: String,
    pub accounts_seen: u64,
    pub accounts_succeeded: u64,
    pub accounts_failed: u64,
    pub contacts_seen: u64,
    pub conversations_seen: u64,
    pub messages_seen: u64,
    pub account_results: Vec<AccountSyncResult>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountSyncResult {
    pub source_account_id: String,
    pub local_account_id: Option<String>,
    pub display_name: Option<String>,
    pub status: String,
    pub error: Option<String>,
}

/// Coordinates provider reads and local persistence. It never performs source
/// UI automation itself; providers own that boundary and SyncStore owns writes.
#[derive(Clone)]
pub struct SyncCoordinator {
    store: SyncStore,
}

impl SyncCoordinator {
    pub fn new(store: SyncStore) -> Self { Self { store } }

    pub async fn sync_source(
        &self,
        registry: &SourceRegistry,
        source_type: &str,
        source_instance_id: &str,
    ) -> AdapterResult<SyncReport> {
        let adapter = registry.get_for_current_platform(source_type, source_instance_id)
            .map_err(registry_error)?;
        self.sync_adapter(adapter).await
    }

    pub async fn sync_adapter(
        &self,
        adapter: Arc<dyn SourceAdapter>,
    ) -> AdapterResult<SyncReport> {
        let capabilities = adapter.capabilities();
        if !capabilities.supports_accounts
            || !capabilities.supports_contacts
            || !capabilities.supports_conversations
            || !capabilities.supports_messages
        {
            return Err(invalid(format!(
                "source '{}' does not provide all required account/contact/conversation/message capabilities",
                adapter.source_type()
            )));
        }

        let mut report = SyncReport {
            source_type: adapter.source_type().to_owned(),
            ..SyncReport::default()
        };

        let accounts = adapter.list_accounts().await?;
        report.accounts_seen = accounts.len() as u64;

        for account in accounts {
            let local_account_id = match self.store
                .upsert_account(adapter.source_type(), adapter.source_instance_id(), &account).await
            {
                Ok(id) => id,
                Err(error) => {
                    report.accounts_failed += 1;
                    report.account_results.push(AccountSyncResult {
                        source_account_id: account.source_account_id,
                        local_account_id: None,
                        display_name: account.display_name,
                        status: "failed".to_owned(),
                        error: Some(error.to_string()),
                    });
                    continue;
                }
            };

            let _account_guard = self.store.account_sync_lock(&local_account_id).await;
            if let Err(error) = self.store.begin_account_sync(&local_account_id).await {
                report.accounts_failed += 1;
                report.account_results.push(AccountSyncResult {
                    source_account_id: account.source_account_id,
                    local_account_id: Some(local_account_id),
                    display_name: account.display_name,
                    status: "failed".to_owned(),
                    error: Some(error.to_string()),
                });
                continue;
            }
            match sync_one_account(adapter.as_ref(), &self.store, &local_account_id, &account, capabilities.supports_incremental_sync).await {
                Ok((contacts, conversations, messages)) => {
                    self.store.record_account_sync(&local_account_id, true, None).await?;
                    report.accounts_succeeded += 1;
                    report.contacts_seen += contacts;
                    report.conversations_seen += conversations;
                    report.messages_seen += messages;
                    report.account_results.push(AccountSyncResult {
                        source_account_id: account.source_account_id,
                        local_account_id: Some(local_account_id),
                        display_name: account.display_name,
                        status: "completed".to_owned(),
                        error: None,
                    });
                }
                Err(error) => {
                    let message = error.to_string();
                    self.store.record_account_sync(&local_account_id, false, Some(&message)).await?;
                    report.accounts_failed += 1;
                    report.account_results.push(AccountSyncResult {
                        source_account_id: account.source_account_id,
                        local_account_id: Some(local_account_id),
                        display_name: account.display_name,
                        status: "failed".to_owned(),
                        error: Some(message),
                    });
                }
            }
        }

        Ok(report)
    }
}

async fn sync_one_account(
    adapter: &dyn SourceAdapter,
    store: &SyncStore,
    local_account_id: &str,
    account: &crate::source::SourceAccount,
    supports_incremental_sync: bool,
) -> AdapterResult<(u64, u64, u64)> {
    store.record_sync_stage(local_account_id, "contacts").await?;
    let contacts = match collect_contacts(adapter, &account.source_account_id).await {
        Ok(items) => items,
        Err(error) => {
            store.record_checkpoint_error(local_account_id, "contacts", "__account__", &error.to_string()).await?;
            return Err(error);
        }
    };
    if let Err(error) = store.upsert_contacts(local_account_id, &contacts).await {
        store.record_checkpoint_error(
            local_account_id, "contacts", "__account__", &error.to_string()
        ).await?;
        return Err(Box::new(error));
    }
    store.clear_checkpoint_error(local_account_id, "contacts", "__account__").await?;

    store.record_sync_stage(local_account_id, "conversations").await?;
    let conversations = match collect_conversations(adapter, &account.source_account_id).await {
        Ok(items) => items,
        Err(error) => {
            store.record_checkpoint_error(local_account_id, "conversations", "__account__", &error.to_string()).await?;
            return Err(error);
        }
    };
    if let Err(error) = store.upsert_conversations(local_account_id, &conversations).await {
        store.record_checkpoint_error(
            local_account_id, "conversations", "__account__", &error.to_string()
        ).await?;
        return Err(Box::new(error));
    }
    store.clear_checkpoint_error(local_account_id, "conversations", "__account__").await?;

    store.record_sync_stage(local_account_id, "messages").await?;
    let mut messages_seen = 0_u64;
    for conversation in &conversations {
        let mut cursor: Option<String> = if supports_incremental_sync {
            match store.get_checkpoint_cursor(
                local_account_id, "messages", &conversation.source_conversation_id
            ).await {
                Ok(cursor) => cursor,
                Err(error) => {
                    store.record_checkpoint_error(
                        local_account_id, "messages", &conversation.source_conversation_id,
                        &error.to_string()
                    ).await?;
                    return Err(Box::new(error));
                }
            }
        } else {
            None
        };
        let mut seen_cursors = HashSet::new();
        if let Some(initial) = cursor.as_ref() { seen_cursors.insert(initial.clone()); }
        // Providers may return overlapping message windows. Persist every page
        // for metadata enrichment, but count each source message only once.
        let mut seen_message_ids = HashSet::new();
        let mut page_count = 0_usize;

        loop {
            page_count += 1;
            if page_count > MAX_PAGES_PER_COLLECTION {
                let error = invalid("message pagination exceeded safety limit");
                store.record_checkpoint_error(local_account_id, "messages", &conversation.source_conversation_id, &error.to_string()).await?;
                return Err(error);
            }
            let page = match adapter.list_messages(
                &account.source_account_id,
                &conversation.source_conversation_id,
                cursor.as_deref(),
                PAGE_SIZE,
            ).await {
                Ok(page) => page,
                Err(error) => {
                    store.record_checkpoint_error(local_account_id, "messages", &conversation.source_conversation_id, &error.to_string()).await?;
                    return Err(error);
                }
            };

            if let Err(error) = validate_unique_source_ids(
                page.items.iter().map(|item| item.source_message_id.as_str()),
                "message",
            ) {
                store.record_checkpoint_error(
                    local_account_id, "messages", &conversation.source_conversation_id,
                    &error.to_string()
                ).await?;
                return Err(error);
            }

            let has_more = page.has_more;
            let next_cursor = page.next_cursor.clone();
            if let Err(error) = validate_message_page_cursor(
                supports_incremental_sync,
                has_more,
                next_cursor.as_deref(),
            ) {
                store.record_checkpoint_error(
                    local_account_id, "messages", &conversation.source_conversation_id,
                    &error.to_string()
                ).await?;
                return Err(error);
            }
            if has_more {
                let next = next_cursor.as_deref().expect("validated continuation cursor");
                if !seen_cursors.insert(next.to_owned()) {
                    let error = invalid("provider repeated a message pagination cursor");
                    store.record_checkpoint_error(local_account_id, "messages", &conversation.source_conversation_id, &error.to_string()).await?;
                    return Err(error);
                }
            }

            let newly_seen = page.items.iter()
                .filter(|item| seen_message_ids.insert(item.source_message_id.clone()))
                .count() as u64;
            if let Err(error) = store.persist_message_page(
                local_account_id,
                &conversation.source_conversation_id,
                &page,
            ).await {
                store.record_checkpoint_error(
                    local_account_id, "messages", &conversation.source_conversation_id,
                    &error.to_string()
                ).await?;
                return Err(Box::new(error));
            }
            messages_seen += newly_seen;

            if !has_more { break; }
            cursor = next_cursor;
        }
    }

    Ok((contacts.len() as u64, conversations.len() as u64, messages_seen))
}

/// Provider identifiers are stable database keys. Empty or duplicate IDs
/// make a provider page ambiguous and can cause conflicting upserts.
fn validate_unique_source_ids<'a>(
    ids: impl IntoIterator<Item = &'a str>,
    entity: &str,
) -> AdapterResult<()> {
    let mut seen = HashSet::new();
    for id in ids {
        if id.trim().is_empty() {
            return Err(invalid(format!("provider returned {entity} with an empty source id")));
        }
        if !seen.insert(id) {
            return Err(invalid(format!("provider returned duplicate {entity} source id")));
        }
    }
    Ok(())
}

/// Validate continuation cursors for collection pagination. Empty or
/// unchanged cursors can otherwise cause providers to repeat the first page
/// indefinitely or silently skip forward with an invalid token.
fn validate_collection_page_cursor(
    current_cursor: Option<&str>,
    has_more: bool,
    next_cursor: Option<&str>,
    seen_cursors: &HashSet<String>,
    collection: &str,
) -> AdapterResult<()> {
    if !has_more {
        return Ok(());
    }
    let next = next_cursor.filter(|value| !value.is_empty()).ok_or_else(|| {
        invalid(format!("provider returned has_more=true without a non-empty {collection} cursor"))
    })?;
    if current_cursor == Some(next) || seen_cursors.contains(next) {
        return Err(invalid(format!("provider repeated a {collection} pagination cursor")));
    }
    Ok(())
}

fn validate_message_page_cursor(
    supports_incremental_sync: bool,
    has_more: bool,
    next_cursor: Option<&str>,
) -> AdapterResult<()> {
    let has_nonempty_cursor = next_cursor.is_some_and(|cursor| !cursor.is_empty());
    if has_more && !has_nonempty_cursor {
        return Err(invalid("provider returned has_more=true without a non-empty next_cursor"));
    }
    if supports_incremental_sync && !has_more && !has_nonempty_cursor {
        return Err(invalid("incremental provider returned a terminal message page without a durable high-watermark cursor"));
    }
    Ok(())
}

async fn collect_contacts(
    adapter: &dyn SourceAdapter,
    account_id: &str,
) -> AdapterResult<Vec<crate::source::SourceContact>> {
    let mut items = Vec::new();
    let mut cursor: Option<String> = None;
    let mut seen = HashSet::new();
    let mut pages = 0_usize;
    loop {
        pages += 1;
        if pages > MAX_PAGES_PER_COLLECTION { return Err(invalid("contact pagination exceeded safety limit")); }
        let page = adapter.list_contacts(account_id, cursor.as_deref(), PAGE_SIZE).await?;
        validate_collection_page_cursor(
            cursor.as_deref(), page.has_more, page.next_cursor.as_deref(), &seen, "contact"
        )?;
        items.extend(page.items);
        if !page.has_more { break; }
        let next = page.next_cursor.expect("validated contact continuation cursor");
        seen.insert(next.clone());
        cursor = Some(next);
    }
    validate_unique_source_ids(items.iter().map(|item| item.source_contact_id.as_str()), "contact")?;
    Ok(items)
}

async fn collect_conversations(
    adapter: &dyn SourceAdapter,
    account_id: &str,
) -> AdapterResult<Vec<crate::source::SourceConversation>> {
    let mut items = Vec::new();
    let mut cursor: Option<String> = None;
    let mut seen = HashSet::new();
    let mut pages = 0_usize;
    loop {
        pages += 1;
        if pages > MAX_PAGES_PER_COLLECTION { return Err(invalid("conversation pagination exceeded safety limit")); }
        let page = adapter.list_conversations(account_id, cursor.as_deref(), PAGE_SIZE).await?;
        validate_collection_page_cursor(
            cursor.as_deref(), page.has_more, page.next_cursor.as_deref(), &seen, "conversation"
        )?;
        items.extend(page.items);
        if !page.has_more { break; }
        let next = page.next_cursor.expect("validated conversation continuation cursor");
        seen.insert(next.clone());
        cursor = Some(next);
    }
    validate_unique_source_ids(items.iter().map(|item| item.source_conversation_id.as_str()), "conversation")?;
    Ok(items)
}

fn registry_error(error: RegistryError) -> Box<dyn std::error::Error + Send + Sync> {
    Box::new(error)
}

fn invalid(message: impl Into<String>) -> Box<dyn std::error::Error + Send + Sync> {
    Box::new(IoError::new(ErrorKind::InvalidData, message.into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        import_bundle::{ImportAccount, ImportBundleAdapter, ImportBundleV1, ImportContact,
            ImportConversation, ImportMessage},
        source::{MessageDirection, SourcePlatform},
        sync::SyncStore,
        LocalDatabase,
    };
    use serde_json::json;
    use std::{fs, sync::Arc};
    use uuid::Uuid;

    fn test_bundle() -> ImportBundleV1 {
        ImportBundleV1 {
            schema_version: 1,
            source_type: "wx_export".into(),
            source_instance_id: "test-import-instance".into(),
            exported_at: "2026-12-18T12:00:00+08:00".into(),
            accounts: vec![ImportAccount {
                source_account_id: "self".into(),
                display_name: Some("My WeChat".into()),
                status: "imported".into(),
                contacts: vec![ImportContact {
                    source_contact_id: "alice".into(),
                    display_name: "Alice".into(),
                    remark: Some("Customer".into()),
                    contact_type: "friend".into(),
                }],
                conversations: vec![ImportConversation {
                    source_conversation_id: "chat-alice".into(),
                    conversation_type: "direct".into(),
                    title: Some("Alice".into()),
                    last_message_at: Some("2026-12-18T11:00:00+08:00".into()),
                    messages: vec![ImportMessage {
                        source_message_id: "m-1".into(),
                        sender_source_contact_id: Some("alice".into()),
                        direction: MessageDirection::Incoming,
                        message_type: "text".into(),
                        content_text: Some("Need a quotation".into()),
                        source_created_at: "2026-12-18T11:00:00+08:00".into(),
                        raw_metadata: Some(json!({"origin":"test"})),
                    }],
                }],
            }],
        }
    }

    #[test]
    fn overlapping_message_pages_count_each_source_id_once() {
        let mut seen = HashSet::new();
        let first = ["m-1", "m-2"];
        let second = ["m-2", "m-3"];
        let first_count = first.iter().filter(|id| seen.insert((**id).to_owned())).count();
        let second_count = second.iter().filter(|id| seen.insert((**id).to_owned())).count();
        assert_eq!(first_count, 2);
        assert_eq!(second_count, 1);
        assert_eq!(seen.len(), 3);
    }

    #[test]
    fn provider_records_require_nonempty_unique_source_ids() {
        assert!(validate_unique_source_ids(["contact-1", "contact-2"], "contact").is_ok());
        assert!(validate_unique_source_ids(["contact-1", ""], "contact").is_err());
        assert!(validate_unique_source_ids(["contact-1", "contact-1"], "contact").is_err());
        assert!(validate_unique_source_ids(["  "], "message").is_err());
    }

    #[test]
    fn collection_pagination_rejects_empty_and_repeated_cursors() {
        let seen = HashSet::new();
        assert!(validate_collection_page_cursor(None, true, None, &seen, "contact").is_err());
        assert!(validate_collection_page_cursor(None, true, Some(""), &seen, "contact").is_err());
        assert!(validate_collection_page_cursor(Some("page-1"), true, Some("page-1"), &seen, "conversation").is_err());
        assert!(validate_collection_page_cursor(None, true, Some("page-1"), &seen, "contact").is_ok());

        let seen = HashSet::from(["page-2".to_owned()]);
        assert!(validate_collection_page_cursor(Some("page-1"), true, Some("page-2"), &seen, "contact").is_err());
        assert!(validate_collection_page_cursor(Some("page-1"), false, None, &seen, "contact").is_ok());
    }

    #[test]
    fn incremental_terminal_page_requires_durable_high_watermark() {
        assert!(validate_message_page_cursor(true, false, None).is_err());
        assert!(validate_message_page_cursor(true, false, Some("")).is_err());
        assert!(validate_message_page_cursor(true, false, Some("opaque-watermark")).is_ok());
        assert!(validate_message_page_cursor(false, false, None).is_ok());
        assert!(validate_message_page_cursor(true, true, Some("next-page")).is_ok());
        assert!(validate_message_page_cursor(true, true, None).is_err());
    }

    #[tokio::test]
    async fn cloned_coordinators_serialize_sync_for_the_same_local_account() {
        let path = std::env::temp_dir().join(format!("wxflow-sync-lock-{}.sqlite", Uuid::new_v4()));
        let db = LocalDatabase::connect(&path).await.unwrap();
        let coordinator = SyncCoordinator::new(SyncStore::new(db.pool()));
        let clone = coordinator.clone();

        let first_guard = coordinator.store.account_sync_lock("account-one").await;
        let waiter = tokio::spawn(async move {
            let _guard = clone.store.account_sync_lock("account-one").await;
            true
        });
        tokio::task::yield_now().await;
        assert!(!waiter.is_finished(), "same-account sync lock must block a concurrent run");
        drop(first_guard);
        assert!(waiter.await.unwrap());

        drop(coordinator);
        drop(db);
        let _ = fs::remove_file(path);
    }

    #[tokio::test]
    async fn coordinator_imports_bundle_idempotently_into_local_store() {
        let path = std::env::temp_dir().join(format!("wxflow-sync-{}.sqlite", Uuid::new_v4()));
        let db = LocalDatabase::connect(&path).await.unwrap();
        let adapter = Arc::new(ImportBundleAdapter::new(test_bundle()).unwrap());
        let mut registry = SourceRegistry::new();
        registry.register(adapter).unwrap();

        let coordinator = SyncCoordinator::new(SyncStore::new(db.pool()));
        let first = coordinator.sync_source(&registry, "wx_export", "test-import-instance").await.unwrap();
        let local_account_id = first.account_results[0].local_account_id.as_deref().unwrap();
        coordinator.store.record_checkpoint_error(
            local_account_id, "contacts", "__account__", "stale contact error"
        ).await.unwrap();
        coordinator.store.record_checkpoint_error(
            local_account_id, "conversations", "__account__", "stale conversation error"
        ).await.unwrap();
        coordinator.store.record_checkpoint_error(
            local_account_id, "messages", "chat-alice", "stale message error"
        ).await.unwrap();

        let second = coordinator.sync_source(&registry, "wx_export", "test-import-instance").await.unwrap();

        assert_eq!(first.accounts_seen, 1);
        assert_eq!(first.accounts_succeeded, 1);
        assert_eq!(first.accounts_failed, 0);
        assert_eq!(first.account_results[0].status, "completed");
        assert_eq!(first.contacts_seen, 1);
        assert_eq!(first.conversations_seen, 1);
        assert_eq!(first.messages_seen, 1);
        assert_eq!(second.messages_seen, 1);

        let remaining_errors: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sync_checkpoint WHERE account_id=? AND last_error IS NOT NULL"
        ).bind(local_account_id).fetch_one(&db.pool()).await.unwrap();
        assert_eq!(remaining_errors, 0, "successful retry must clear recovered scope errors");

        let pool = db.pool();
        let counts: (i64, i64, i64, i64) = sqlx::query_as(
            "SELECT
                (SELECT COUNT(*) FROM source_account),
                (SELECT COUNT(*) FROM contact),
                (SELECT COUNT(*) FROM conversation),
                (SELECT COUNT(*) FROM message)"
        ).fetch_one(&pool).await.unwrap();
        assert_eq!(counts, (1, 1, 1, 1));

        let sync_state: (String, Option<String>) = sqlx::query_as(
            "SELECT sync_state, last_sync_error FROM source_account WHERE source_account_id = 'self'"
        ).fetch_one(&pool).await.unwrap();
        assert_eq!(sync_state, ("completed".to_owned(), None));

        drop(coordinator);
        drop(pool);
        drop(db);
        let _ = fs::remove_file(path);
    }

    struct OneAccountFailsAdapter;

    #[async_trait::async_trait]
    impl SourceAdapter for OneAccountFailsAdapter {
        fn source_type(&self) -> &str { "multi_test" }

        fn capabilities(&self) -> crate::source::SourceCapabilities {
            crate::source::SourceCapabilities {
                supported_platforms: vec![SourcePlatform::Any],
                supports_accounts: true,
                supports_contacts: true,
                supports_conversations: true,
                supports_messages: true,
                supports_search: true,
                supports_import: false,
                supports_incremental_sync: false,
                supports_live_events: false,
            }
        }

        async fn list_accounts(&self) -> crate::source::AdapterResult<Vec<crate::source::SourceAccount>> {
            Ok(vec![
                crate::source::SourceAccount {
                    source_account_id: "broken".into(),
                    display_name: Some("Broken account".into()),
                    status: "ready".into(),
                },
                crate::source::SourceAccount {
                    source_account_id: "healthy".into(),
                    display_name: Some("Healthy account".into()),
                    status: "ready".into(),
                },
            ])
        }

        async fn list_contacts(
            &self, account_id: &str, _cursor: Option<&str>, _limit: u32,
        ) -> crate::source::AdapterResult<crate::source::SourcePage<crate::source::SourceContact>> {
            if account_id == "broken" {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::Other, "simulated account read failure"
                )));
            }
            Ok(crate::source::SourcePage { items: vec![], next_cursor: None, has_more: false })
        }

        async fn list_conversations(
            &self, _account_id: &str, _cursor: Option<&str>, _limit: u32,
        ) -> crate::source::AdapterResult<crate::source::SourcePage<crate::source::SourceConversation>> {
            Ok(crate::source::SourcePage { items: vec![], next_cursor: None, has_more: false })
        }

        async fn list_messages(
            &self, _account_id: &str, _conversation_id: &str, _cursor: Option<&str>, _limit: u32,
        ) -> crate::source::AdapterResult<crate::source::SourcePage<crate::source::SourceMessage>> {
            Ok(crate::source::SourcePage { items: vec![], next_cursor: None, has_more: false })
        }

        async fn search_messages(
            &self, _account_id: &str, _query: &str, _cursor: Option<&str>, _limit: u32,
        ) -> crate::source::AdapterResult<crate::source::SourcePage<crate::source::SourceMessage>> {
            Ok(crate::source::SourcePage { items: vec![], next_cursor: None, has_more: false })
        }
    }

    #[tokio::test]
    async fn one_account_failure_does_not_block_other_accounts() {
        let path = std::env::temp_dir().join(format!("wxflow-multi-sync-{}.sqlite", Uuid::new_v4()));
        let db = LocalDatabase::connect(&path).await.unwrap();
        let coordinator = SyncCoordinator::new(SyncStore::new(db.pool()));
        let report = coordinator.sync_adapter(Arc::new(OneAccountFailsAdapter)).await.unwrap();

        assert_eq!(report.accounts_seen, 2);
        assert_eq!(report.accounts_succeeded, 1);
        assert_eq!(report.accounts_failed, 1);
        assert_eq!(report.account_results[0].status, "failed");
        assert_eq!(report.account_results[1].status, "completed");

        let states: Vec<(String, String)> = sqlx::query_as(
            "SELECT source_account_id, sync_state FROM source_account ORDER BY source_account_id"
        ).fetch_all(&db.pool()).await.unwrap();
        assert_eq!(states, vec![
            ("broken".to_owned(), "failed".to_owned()),
            ("healthy".to_owned(), "completed".to_owned()),
        ]);

        let failure: (String, Option<String>) = sqlx::query_as(
            "SELECT scope_type, last_error FROM sync_checkpoint WHERE account_id=(SELECT id FROM source_account WHERE source_account_id='broken') AND source_scope_id='__account__'"
        ).fetch_one(&db.pool()).await.unwrap();
        assert_eq!(failure.0, "contacts");
        assert_eq!(failure.1.as_deref(), Some("simulated account read failure"));

        drop(coordinator);
        drop(db);
        let _ = fs::remove_file(path);
    }


    #[test]
    fn registry_can_hold_multiple_instances_of_the_same_provider_type() {
        let mut first = test_bundle();
        first.source_instance_id = "import-one".into();
        let mut second = test_bundle();
        second.source_instance_id = "import-two".into();

        let mut registry = SourceRegistry::new();
        registry.register(Arc::new(ImportBundleAdapter::new(first).unwrap())).unwrap();
        registry.register(Arc::new(ImportBundleAdapter::new(second).unwrap())).unwrap();

        assert_eq!(registry.available().len(), 2);
        assert_eq!(registry.get("wx_export", "import-one").unwrap().source_type(), "wx_export");
        assert_eq!(registry.get("wx_export", "import-two").unwrap().source_type(), "wx_export");
    }

    #[test]
    fn import_provider_is_platform_neutral_and_non_live() {
        let caps = ImportBundleAdapter::declared_capabilities();
        assert_eq!(caps.supported_platforms, vec![SourcePlatform::Any]);
        assert!(!caps.supports_incremental_sync);
        assert!(!caps.supports_live_events);
    }
}
