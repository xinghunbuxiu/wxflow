//! Bridge the native, read-only WeChat shard reader into wxflow's normalized store.
//!
//! This is an explicit import operation, not a live provider: database files are
//! independently snapshotted/opened and all records retain their native IDs in
//! raw metadata. Unknown direction and unresolved conversation identity remain
//! explicit instead of being guessed.

use std::collections::{BTreeMap, HashSet};

use serde::Serialize;
use serde_json::json;
use sqlx::SqlitePool;

use crate::{
    source::{MessageDirection, SourceAccount, SourceContact, SourceConversation, SourceMessage, SourcePage},
    sync::SyncStore,
    wechat_messages::NativeWeChatMessage,
};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeImportReport {
    pub local_account_id: String,
    pub source_messages_read: usize,
    pub source_messages_imported: usize,
    pub contacts_imported: usize,
    pub conversations_imported: usize,
    pub messages_without_stable_id: usize,
    pub messages_without_timestamp: usize,
    pub duplicate_messages_replayed: usize,
}

/// Import messages extracted from selected native WeChat message shards.
/// Contacts/conversations are derived only from verified username mappings in
/// the message reader. Unresolved table hashes are kept as opaque conversation IDs.
pub async fn import_native_messages(
    pool: SqlitePool,
    store: SyncStore,
    source_account_id: &str,
    display_name: Option<&str>,
    messages: Vec<NativeWeChatMessage>,
) -> Result<NativeImportReport, String> {
    if source_account_id.trim().is_empty() {
        return Err("微信来源账号标识不能为空".to_owned());
    }
    if messages.len() > 100_000 {
        return Err("单次原生消息导入超过 100000 条安全上限".to_owned());
    }

    let account = SourceAccount {
        source_account_id: source_account_id.to_owned(),
        display_name: display_name.map(str::to_owned),
        status: "active".to_owned(),
    };
    let local_account_id = store.upsert_account("wechat-native", source_account_id, &account)
        .await.map_err(|error| format!("创建本地微信账号映射失败: {error}"))?;
    let _account_guard = store.account_sync_lock(&local_account_id).await;

    let mut contacts = BTreeMap::<String, SourceContact>::new();
    let mut conversations = BTreeMap::<String, SourceConversation>::new();
    let mut grouped = BTreeMap::<String, Vec<SourceMessage>>::new();
    let mut without_id = 0usize;
    let mut without_timestamp = 0usize;
    let mut duplicate_messages_replayed = 0usize;
    let mut seen_message_ids = HashSet::<(String, String)>::new();

    for message in &messages {
        if let Some(username) = message.sender_username.as_deref()
            .filter(|value| !value.trim().is_empty() && *value != source_account_id)
        {
            contacts.entry(username.to_owned()).or_insert_with(|| SourceContact {
                source_contact_id: username.to_owned(),
                display_name: username.to_owned(),
                remark: None,
                contact_type: "unknown".to_owned(),
            });
        }
        let verified_conversation_username = message.conversation_username.as_deref()
            .filter(|value| !value.trim().is_empty());
        if let Some(username) = verified_conversation_username
            .filter(|value| !value.ends_with("@chatroom"))
        {
            contacts.entry(username.to_owned()).or_insert_with(|| SourceContact {
                source_contact_id: username.to_owned(),
                display_name: username.to_owned(),
                remark: None,
                contact_type: "individual".to_owned(),
            });
        }
        let conversation_id = verified_conversation_username
            .map(str::to_owned)
            .unwrap_or_else(|| format!("native-table:{}", message.conversation_ref));
        let title = verified_conversation_username.map(str::to_owned);
        let timestamp_text = match message.create_time {
            Some(timestamp) => Some(sqlx::query_scalar::<_, String>(
                "SELECT strftime('%Y-%m-%dT%H:%M:%SZ', ?, 'unixepoch')"
            )
            .bind(timestamp)
            .fetch_one(&pool).await
            .map_err(|error| format!("转换微信消息时间失败: {error}"))?),
            None => {
                without_timestamp += 1;
                None
            }
        };
        conversations.entry(conversation_id.clone())
            .and_modify(|conversation| {
                if let Some(incoming) = timestamp_text.as_ref() {
                    let should_update = conversation.last_message_at.as_ref()
                        .is_none_or(|current| incoming > current);
                    if should_update {
                        conversation.last_message_at = Some(incoming.clone());
                    }
                }
            })
            .or_insert_with(|| SourceConversation {
                source_conversation_id: conversation_id.clone(),
                conversation_type: if verified_conversation_username.is_some_and(|value| value.ends_with("@chatroom")) { "group".to_owned() } else if verified_conversation_username.is_some() { "direct".to_owned() } else { "unknown".to_owned() },
                title,
                last_message_at: timestamp_text.clone(),
            });

        let stable_id = match (message.server_id, message.local_id) {
            (Some(server), Some(local)) => format!("server:{server}:local:{local}"),
            (Some(server), None) => format!("server:{server}"),
            (None, Some(local)) => format!("{}:local:{local}", message.table_name),
            (None, None) => { without_id += 1; continue; }
        };
        let Some(timestamp_text) = timestamp_text else {
            continue;
        };
        if !seen_message_ids.insert((conversation_id.clone(), stable_id.clone())) {
            duplicate_messages_replayed += 1;
        }
        let source_message = SourceMessage {
            source_message_id: stable_id,
            source_conversation_id: conversation_id.clone(),
            sender_source_contact_id: message.sender_username.clone()
                .filter(|value| !value.trim().is_empty()),
            direction: match (message.sender_username.as_deref(), verified_conversation_username) {
                (Some(sender), _) if sender == source_account_id => MessageDirection::Outgoing,
                (Some(sender), Some(conversation)) if sender == conversation => MessageDirection::Incoming,
                _ => MessageDirection::Unknown,
            },
            message_type: message.local_type.map(|value| format!("wechat:{value}"))
                .unwrap_or_else(|| "unknown".to_owned()),
            content_text: message.content.clone(),
            source_created_at: timestamp_text,
            raw_metadata: Some(json!({
                "origin": "wechat_native_reader",
                "tableName": message.table_name,
                "conversationRef": message.conversation_ref,
                "conversationUsername": message.conversation_username,
                "localId": message.local_id,
                "serverId": message.server_id,
                "localType": message.local_type,
                "sortSeq": message.sort_seq,
                "realSenderId": message.real_sender_id,
                "senderUsername": message.sender_username,
                "payloadKind": message.payload_kind,
                "contentStatus": message.content_status,
                "compressionType": message.compression_type,
                "xmlMetadata": message.xml_metadata,
            })),
        };
        grouped.entry(conversation_id).or_default().push(source_message);
    }

    let contact_rows: Vec<_> = contacts.into_values().collect();
    let conversation_rows: Vec<_> = conversations.into_values().collect();
    let contacts_imported = store.upsert_contacts(&local_account_id, &contact_rows).await
        .map_err(|error| format!("导入微信联系人映射失败: {error}"))? as usize;
    let conversations_imported = store.upsert_conversations(&local_account_id, &conversation_rows).await
        .map_err(|error| format!("导入微信会话映射失败: {error}"))? as usize;

    let source_messages_imported = grouped.values().map(Vec::len).sum();
    for (conversation_id, items) in grouped {
        // A provider page may not contain duplicate source IDs. Split before a
        // repeated ID so changed representations are replayed in a later
        // transaction and become distinct immutable message observations.
        let mut page_items = Vec::with_capacity(500);
        let mut page_ids = HashSet::new();
        for item in items {
            if page_items.len() >= 500 || page_ids.contains(&item.source_message_id) {
                let page = SourcePage {
                    items: std::mem::take(&mut page_items),
                    next_cursor: None,
                    has_more: false,
                };
                store.persist_message_page(&local_account_id, &conversation_id, &page).await
                    .map_err(|error| format!("持久化微信会话 {conversation_id} 的消息失败: {error}"))?;
                page_ids.clear();
            }
            page_ids.insert(item.source_message_id.clone());
            page_items.push(item);
        }
        if !page_items.is_empty() {
            let page = SourcePage { items: page_items, next_cursor: None, has_more: false };
            store.persist_message_page(&local_account_id, &conversation_id, &page).await
                .map_err(|error| format!("持久化微信会话 {conversation_id} 的消息失败: {error}"))?;
        }
    }

    Ok(NativeImportReport {
        local_account_id,
        source_messages_read: messages.len(),
        source_messages_imported,
        contacts_imported,
        conversations_imported,
        messages_without_stable_id: without_id,
        messages_without_timestamp: without_timestamp,
        duplicate_messages_replayed,
    })
}
