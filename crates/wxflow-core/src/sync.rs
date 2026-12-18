use std::{collections::HashMap, sync::Arc};

use serde_json::Value;
use tokio::sync::{Mutex, OwnedMutexGuard};
use sqlx::{sqlite::SqliteRow, Row, SqlitePool, Sqlite, Transaction};
use uuid::Uuid;

use crate::source::{
    MessageDirection, SourceAccount, SourceContact, SourceConversation, SourcePage, SourceMessage,
};

#[derive(Debug, Clone)]
pub struct NativeMessageResourceAttachment {
    pub source_conversation_id: String,
    pub source_message_id: String,
    pub source_resource_id: String,
    pub resource_kind: String,
    pub match_status: String,
    pub relative_path: Option<String>,
    pub resource_identifier: Option<String>,
    pub file_size_bytes: Option<u64>,
    pub metadata: Value,
}

#[derive(Debug, Clone)]
pub struct SyncStore {
    pool: SqlitePool,
    account_locks: Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>,
}

impl SyncStore {
    /// Shared by all clones of this store, so separately-created coordinators
    /// using the same application store serialize writes for one account.
    pub(crate) async fn account_sync_lock(&self, local_account_id: &str) -> OwnedMutexGuard<()> {
        let lock = {
            let mut locks = self.account_locks.lock().await;
            locks.entry(local_account_id.to_owned())
                .or_insert_with(|| Arc::new(Mutex::new(())))
                .clone()
        };
        lock.lock_owned().await
    }

    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            account_locks: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub async fn upsert_account(
        &self,
        source_type: &str,
        source_instance_id: &str,
        account: &SourceAccount,
    ) -> Result<String, sqlx::Error> {
        // Every discovered source identity gets a durable instance record.
        // This records configuration/identity only; it does not claim that a
        // provider process is running or connected.
        sqlx::query(
            "INSERT OR IGNORE INTO source_instance (id, source_type, display_name, platform, lifecycle_state, enabled) VALUES (?, ?, ?, 'any', 'configured', 1)",
        )
        .bind(source_instance_id)
        .bind(source_type)
        .bind(format!("{source_type} · {source_instance_id}"))
        .execute(&self.pool)
        .await?;

        let id = Uuid::new_v4().to_string();
        let row: SqliteRow = sqlx::query(
            "INSERT INTO source_account (id, source_type, source_instance_id, source_account_id, display_name, status)
             VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT (source_type, source_instance_id, source_account_id) DO UPDATE SET
               display_name = CASE
                 WHEN excluded.display_name IS NOT NULL AND trim(excluded.display_name) <> ''
                   THEN excluded.display_name
                 ELSE source_account.display_name
               END,
               status = CASE
                 WHEN trim(excluded.status) <> '' AND lower(trim(excluded.status)) <> 'unknown'
                   THEN excluded.status
                 ELSE source_account.status
               END,
               updated_at = CURRENT_TIMESTAMP
             RETURNING id",
        )
        .bind(id)
        .bind(source_type)
        .bind(source_instance_id)
        .bind(&account.source_account_id)
        .bind(&account.display_name)
        .bind(&account.status)
        .fetch_one(&self.pool)
        .await?;
        row.try_get("id")
    }

    pub async fn upsert_contacts(
        &self,
        local_account_id: &str,
        contacts: &[SourceContact],
    ) -> Result<u64, sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        ensure_account_active(&mut tx, local_account_id).await?;
        for contact in contacts {
            sqlx::query(
                "INSERT INTO contact
                   (id, account_id, source_contact_id, display_name, remark, contact_type,
                    first_seen_at, last_seen_at)
                 VALUES (?, ?, ?, ?, ?, ?, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
                 ON CONFLICT (account_id, source_contact_id) DO UPDATE SET
                   display_name = CASE
                     WHEN trim(excluded.display_name) <> '' THEN excluded.display_name
                     ELSE contact.display_name
                   END,
                   remark = CASE
                     WHEN excluded.remark IS NOT NULL AND trim(excluded.remark) <> '' THEN excluded.remark
                     ELSE contact.remark
                   END,
                   contact_type = CASE
                     WHEN trim(excluded.contact_type) <> '' AND lower(trim(excluded.contact_type)) <> 'unknown'
                       THEN excluded.contact_type
                     ELSE contact.contact_type
                   END,
                   last_seen_at = CURRENT_TIMESTAMP,
                   updated_at = CURRENT_TIMESTAMP",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(local_account_id)
            .bind(&contact.source_contact_id)
            .bind(&contact.display_name)
            .bind(&contact.remark)
            .bind(&contact.contact_type)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(contacts.len() as u64)
    }

    /// Persist verified native resource links without modifying source media.
    /// Missing local messages are skipped; ambiguous/unmatched resources remain
    /// unlinked in the caller's inspection report.
    pub async fn append_native_message_resource_attachments(
        &self,
        local_account_id: &str,
        attachments: &[NativeMessageResourceAttachment],
    ) -> Result<u64, sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        ensure_account_active(&mut tx, local_account_id).await?;
        let mut inserted = 0u64;
        for attachment in attachments {
            let message_id: Option<String> = sqlx::query_scalar(
                "SELECT m.id FROM message m
                 JOIN conversation c ON c.id=m.conversation_id
                 WHERE c.account_id=? AND c.source_conversation_id=?
                   AND m.source_message_id=?"
            )
            .bind(local_account_id)
            .bind(&attachment.source_conversation_id)
            .bind(&attachment.source_message_id)
            .fetch_optional(&mut *tx)
            .await?;
            let Some(message_id) = message_id else { continue };
            let metadata_json = serde_json::to_string(&attachment.metadata)
                .map_err(|error| sqlx::Error::Protocol(error.to_string()))?;
            let result = sqlx::query(
                "INSERT INTO message_resource_attachment
                   (id, message_id, source_type, source_resource_id, resource_kind,
                    match_status, relative_path, resource_identifier, file_size_bytes, metadata_json)
                 VALUES (?, ?, 'wechat-native', ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT(message_id, source_type, source_resource_id, relative_path) DO NOTHING"
            )
            .bind(Uuid::new_v4().to_string())
            .bind(message_id)
            .bind(&attachment.source_resource_id)
            .bind(&attachment.resource_kind)
            .bind(&attachment.match_status)
            .bind(&attachment.relative_path)
            .bind(&attachment.resource_identifier)
            .bind(attachment.file_size_bytes.map(|value| value.min(i64::MAX as u64) as i64))
            .bind(metadata_json)
            .execute(&mut *tx)
            .await?;
            inserted += result.rows_affected();
        }
        tx.commit().await?;
        Ok(inserted)
    }

    /// Append the full native provider contact row as immutable provenance.
    /// Normalized display fields remain in the contact table; version-specific fields
    /// such as alias, mobile, signature and avatar metadata stay source-scoped.
    pub async fn append_contact_source_observations(
        &self,
        local_account_id: &str,
        source_type: &str,
        observations: &[(String, Value)],
    ) -> Result<u64, sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        ensure_account_active(&mut tx, local_account_id).await?;
        for (source_contact_id, metadata) in observations {
            let contact_id: String = sqlx::query_scalar(
                "SELECT id FROM contact WHERE account_id=? AND source_contact_id=?"
            )
            .bind(local_account_id)
            .bind(source_contact_id)
            .fetch_one(&mut *tx)
            .await?;
            let metadata_json = serde_json::to_string(metadata)
                .map_err(|error| sqlx::Error::Protocol(error.to_string()))?;
            sqlx::query(
                "INSERT INTO contact_source_observation (id, contact_id, source_type, metadata_json)
                 VALUES (?, ?, ?, ?)"
            )
            .bind(Uuid::new_v4().to_string())
            .bind(contact_id)
            .bind(source_type)
            .bind(metadata_json)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(observations.len() as u64)
    }

    pub async fn upsert_conversations(
        &self,
        local_account_id: &str,
        conversations: &[SourceConversation],
    ) -> Result<u64, sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        ensure_account_active(&mut tx, local_account_id).await?;
        for conversation in conversations {
            sqlx::query(
                "INSERT INTO conversation
                   (id, account_id, source_conversation_id, conversation_type, title, last_message_at)
                 VALUES (?, ?, ?, ?, ?, ?)
                 ON CONFLICT (account_id, source_conversation_id) DO UPDATE SET
                   conversation_type = CASE
                     WHEN trim(excluded.conversation_type) <> ''
                       AND lower(trim(excluded.conversation_type)) <> 'unknown'
                       THEN excluded.conversation_type
                     ELSE conversation.conversation_type
                   END,
                   title = CASE
                     WHEN excluded.title IS NOT NULL AND trim(excluded.title) <> ''
                       THEN excluded.title
                     ELSE conversation.title
                   END,
                   last_message_at = CASE
                     WHEN excluded.last_message_at IS NULL OR trim(excluded.last_message_at) = ''
                       THEN conversation.last_message_at
                     WHEN conversation.last_message_at IS NULL OR trim(conversation.last_message_at) = ''
                       THEN excluded.last_message_at
                     WHEN julianday(excluded.last_message_at) >= julianday(conversation.last_message_at)
                       THEN excluded.last_message_at
                     ELSE conversation.last_message_at
                   END,
                   updated_at = CURRENT_TIMESTAMP",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(local_account_id)
            .bind(&conversation.source_conversation_id)
            .bind(&conversation.conversation_type)
            .bind(&conversation.title)
            .bind(&conversation.last_message_at)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(conversations.len() as u64)
    }

    /// Returns the provider-owned continuation/high-watermark cursor for one
    /// conversation. The adapter defines its meaning; wxflow never decodes it.
    pub async fn get_checkpoint_cursor(
        &self, local_account_id: &str, scope_type: &str, source_scope_id: &str,
    ) -> Result<Option<String>, sqlx::Error> {
        let cursor: Option<Option<String>> = sqlx::query_scalar(
            "SELECT cursor FROM sync_checkpoint WHERE account_id=? AND scope_type=? AND source_scope_id=?"
        ).bind(local_account_id).bind(scope_type).bind(source_scope_id)
            .fetch_optional(&self.pool).await?;
        Ok(cursor.flatten())
    }

    /// Persists one provider page and its cursor atomically. A failed message
    /// write rolls back the checkpoint as well, so the next sync can retry it.
    pub async fn persist_message_page(
        &self,
        local_account_id: &str,
        source_conversation_id: &str,
        page: &SourcePage<SourceMessage>,
    ) -> Result<u64, sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        ensure_account_active(&mut tx, local_account_id).await?;
        let conversation_id: String = sqlx::query_scalar(
            "SELECT id FROM conversation
             WHERE account_id = ? AND source_conversation_id = ?",
        )
        .bind(local_account_id)
        .bind(source_conversation_id)
        .fetch_one(&mut *tx)
        .await?;

        for message in &page.items {
            if message.source_conversation_id != source_conversation_id {
                return Err(sqlx::Error::Protocol(format!(
                    "message {} belongs to a different source conversation",
                    message.source_message_id
                )));
            }

            let sender_contact_id: Option<String> = match message.sender_source_contact_id.as_deref() {
                Some(source_id) => sqlx::query_scalar(
                    "SELECT id FROM contact WHERE account_id = ? AND source_contact_id = ?",
                )
                .bind(local_account_id)
                .bind(source_id)
                .fetch_optional(&mut *tx)
                .await?,
                None => None,
            };

            let existing: Option<(Option<String>, String)> = sqlx::query_as(
                "SELECT raw_metadata_json, source_created_at FROM message
                 WHERE conversation_id=? AND source_message_id=?"
            )
            .bind(&conversation_id)
            .bind(&message.source_message_id)
            .fetch_optional(&mut *tx)
            .await?;

            let incoming_timestamp = message.source_created_at.trim();
            if incoming_timestamp.is_empty() && existing.is_none() {
                return Err(sqlx::Error::Protocol(format!(
                    "new message {} has no source timestamp",
                    message.source_message_id
                )));
            }
            if !incoming_timestamp.is_empty() {
                let valid_timestamp: i64 = sqlx::query_scalar(
                    "SELECT CASE
                       WHEN julianday(?) IS NOT NULL
                        AND instr(?, 'T') > 0
                        AND (
                          upper(substr(trim(?), -1)) = 'Z'
                          OR (
                            substr(trim(?), -6, 1) IN ('+', '-')
                            AND substr(trim(?), -3, 1) = ':'
                          )
                        )
                       THEN 1 ELSE 0 END"
                )
                .bind(incoming_timestamp)
                .bind(incoming_timestamp)
                .bind(incoming_timestamp)
                .bind(incoming_timestamp)
                .bind(incoming_timestamp)
                .fetch_one(&mut *tx)
                .await?;
                if valid_timestamp == 0 {
                    return Err(sqlx::Error::Protocol(format!(
                        "message {} has an invalid ISO-8601 source timestamp or missing timezone",
                        message.source_message_id
                    )));
                }
            }

            let existing_metadata = existing.as_ref()
                .and_then(|(raw, _)| raw.as_deref())
                .and_then(|raw| serde_json::from_str::<Value>(raw).ok());
            let merged_metadata = merge_metadata(existing_metadata, message.raw_metadata.clone());
            let raw_metadata = merged_metadata.map(|value| value.to_string());

            sqlx::query(
                "INSERT INTO message
                   (id, conversation_id, source_message_id, sender_contact_id, message_type,
                    content_text, source_created_at, raw_metadata_json, direction)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT (conversation_id, source_message_id) DO UPDATE SET
                   sender_contact_id = COALESCE(excluded.sender_contact_id, message.sender_contact_id),
                   message_type = CASE
                     WHEN trim(excluded.message_type) <> '' AND lower(trim(excluded.message_type)) <> 'unknown'
                       THEN excluded.message_type
                     ELSE message.message_type
                   END,
                   content_text = CASE
                     WHEN excluded.content_text IS NOT NULL AND trim(excluded.content_text) <> ''
                       THEN excluded.content_text
                     ELSE message.content_text
                   END,
                   source_created_at = CASE
                     WHEN julianday(message.source_created_at) IS NULL
                       THEN excluded.source_created_at
                     ELSE message.source_created_at
                   END,
                   raw_metadata_json = COALESCE(excluded.raw_metadata_json, message.raw_metadata_json),
                   direction = CASE
                     WHEN excluded.direction <> 'unknown' THEN excluded.direction
                     ELSE message.direction
                   END",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(&conversation_id)
            .bind(&message.source_message_id)
            .bind(sender_contact_id)
            .bind(&message.message_type)
            .bind(&message.content_text)
            .bind(&message.source_created_at)
            .bind(raw_metadata)
            .bind(direction_name(&message.direction))
            .execute(&mut *tx)
            .await?;

            // Keep one observation for each distinct provider representation.
            // Replaying an overlapping page is idempotent; a changed body or
            // metadata remains auditable instead of erasing the earlier value.
            let observation_metadata = message.raw_metadata.as_ref()
                .map(serde_json::Value::to_string);
            sqlx::query(
                "INSERT INTO message_observation
                   (id, message_id, source_created_at, sender_source_contact_id,
                    content_text, raw_metadata_json)
                 SELECT ?, id, ?, ?, ?, ?
                 FROM message
                 WHERE conversation_id = ? AND source_message_id = ?
                   AND NOT EXISTS (
                     SELECT 1 FROM message_observation o
                     WHERE o.message_id = message.id
                       AND o.source_created_at = ?
                       AND o.sender_source_contact_id IS ?
                       AND o.content_text IS ?
                       AND o.raw_metadata_json IS ?
                   )"
            )
            .bind(Uuid::new_v4().to_string())
            .bind(&message.source_created_at)
            .bind(&message.sender_source_contact_id)
            .bind(&message.content_text)
            .bind(observation_metadata)
            .bind(&conversation_id)
            .bind(&message.source_message_id)
            .bind(&message.source_created_at)
            .bind(&message.sender_source_contact_id)
            .bind(&message.content_text)
            .bind(message.raw_metadata.as_ref().map(serde_json::Value::to_string))
            .execute(&mut *tx)
            .await?;
        }

        sqlx::query(
            "INSERT INTO sync_checkpoint
               (id, account_id, scope_type, source_scope_id, cursor, last_success_at, last_error)
             VALUES (?, ?, 'messages', ?, ?, CURRENT_TIMESTAMP, NULL)
             ON CONFLICT (account_id, scope_type, source_scope_id) DO UPDATE SET
               cursor = excluded.cursor,
               last_success_at = CURRENT_TIMESTAMP,
               last_error = NULL,
               updated_at = CURRENT_TIMESTAMP",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(local_account_id)
        .bind(source_conversation_id)
        .bind(&page.next_cursor)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        Ok(page.items.len() as u64)
    }

    /// Archive an account without deleting its conversations, messages, customer facts or audit history.
    pub async fn archive_account(&self, local_account_id: &str) -> Result<(), sqlx::Error> {
        let _account_guard = self.account_sync_lock(local_account_id).await;
        let result = sqlx::query(
            "UPDATE source_account SET archived_at=CURRENT_TIMESTAMP, updated_at=CURRENT_TIMESTAMP WHERE id=? AND archived_at IS NULL"
        ).bind(local_account_id).execute(&self.pool).await?;
        if result.rows_affected() == 0 {
            let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM source_account WHERE id=?")
                .bind(local_account_id).fetch_one(&self.pool).await?;
            if exists == 0 {
                return Err(sqlx::Error::RowNotFound);
            }
        }
        Ok(())
    }

    /// Restore an archived account without changing its retained local history.
    pub async fn restore_account(&self, local_account_id: &str) -> Result<(), sqlx::Error> {
        let _account_guard = self.account_sync_lock(local_account_id).await;
        let result = sqlx::query(
            "UPDATE source_account SET archived_at=NULL, updated_at=CURRENT_TIMESTAMP WHERE id=? AND archived_at IS NOT NULL"
        ).bind(local_account_id).execute(&self.pool).await?;
        if result.rows_affected() == 0 {
            let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM source_account WHERE id=?")
                .bind(local_account_id).fetch_one(&self.pool).await?;
            if exists == 0 {
                return Err(sqlx::Error::RowNotFound);
            }
        }
        Ok(())
    }

    /// Marks an account sync as active before provider reads begin. If a prior
    /// process was interrupted, the next run safely takes over from committed
    /// per-conversation checkpoints and replaces this stale running state.
    pub async fn begin_account_sync(&self, local_account_id: &str) -> Result<(), sqlx::Error> {
        let result = sqlx::query(
            "UPDATE source_account
             SET sync_state='running', sync_stage='contacts', last_sync_error=NULL, updated_at=CURRENT_TIMESTAMP
             WHERE id=? AND archived_at IS NULL",
        ).bind(local_account_id).execute(&self.pool).await?;
        if result.rows_affected() == 0 {
            let exists: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM source_account WHERE id=? AND archived_at IS NULL"
            ).bind(local_account_id).fetch_one(&self.pool).await?;
            if exists == 0 { return Err(sqlx::Error::RowNotFound); }
        }
        Ok(())
    }

    /// Records the active phase for diagnostics without exposing provider cursors.
    pub async fn record_sync_stage(
        &self,
        local_account_id: &str,
        stage: &str,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            "UPDATE source_account SET sync_stage=?, updated_at=CURRENT_TIMESTAMP WHERE id=? AND archived_at IS NULL",
        ).bind(stage).bind(local_account_id).execute(&self.pool).await?;
        Ok(())
    }

    /// Clears a previously recorded error only after the corresponding scope
    /// has completed successfully. Cursor and last-success metadata are retained.
    pub async fn clear_checkpoint_error(
        &self,
        local_account_id: &str,
        scope_type: &str,
        source_scope_id: &str,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            "UPDATE sync_checkpoint
             SET last_error=NULL, updated_at=CURRENT_TIMESTAMP
             WHERE account_id=? AND scope_type=? AND source_scope_id=? AND last_error IS NOT NULL",
        )
        .bind(local_account_id)
        .bind(scope_type)
        .bind(source_scope_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Records a failed conversation page while preserving its last committed cursor.
    pub async fn record_checkpoint_error(
        &self,
        local_account_id: &str,
        scope_type: &str,
        source_scope_id: &str,
        error: &str,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO sync_checkpoint (id, account_id, scope_type, source_scope_id, cursor, last_success_at, last_error)
             VALUES (?, ?, ?, ?, NULL, NULL, ?)
             ON CONFLICT (account_id, scope_type, source_scope_id) DO UPDATE SET
               last_error=excluded.last_error, updated_at=CURRENT_TIMESTAMP",
        ).bind(Uuid::new_v4().to_string()).bind(local_account_id)
          .bind(scope_type).bind(source_scope_id).bind(error).execute(&self.pool).await?;
        Ok(())
    }

    /// Records synchronization outcome independently for one local source account.
    pub async fn record_account_sync(
        &self,
        local_account_id: &str,
        succeeded: bool,
        error: Option<&str>,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            "UPDATE source_account
             SET sync_state = ?, sync_stage = CASE WHEN ? THEN NULL ELSE sync_stage END, last_sync_at = CURRENT_TIMESTAMP, last_sync_error = ?,
                 updated_at = CURRENT_TIMESTAMP
             WHERE id = ? AND archived_at IS NULL",
        )
        .bind(if succeeded { "completed" } else { "failed" })
        .bind(succeeded)
        .bind(error)
        .bind(local_account_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

async fn ensure_account_active(
    tx: &mut Transaction<'_, Sqlite>,
    local_account_id: &str,
) -> Result<(), sqlx::Error> {
    let archived: Option<Option<String>> = sqlx::query_scalar(
        "SELECT archived_at FROM source_account WHERE id=?"
    ).bind(local_account_id).fetch_optional(&mut **tx).await?;
    match archived {
        None => Err(sqlx::Error::RowNotFound),
        Some(Some(_)) => Err(sqlx::Error::Protocol(
            "source account is archived; restore it before synchronization".into()
        )),
        Some(None) => Ok(()),
    }
}

/// Merge provider metadata without allowing an empty or partial replay to
/// erase fields already captured. Nested objects are merged recursively.
fn merge_metadata(existing: Option<Value>, incoming: Option<Value>) -> Option<Value> {
    fn merge_values(existing: &mut Value, incoming: Value) {
        match (existing, incoming) {
            (Value::Object(existing), Value::Object(incoming)) => {
                for (key, value) in incoming {
                    match existing.get_mut(&key) {
                        Some(previous) => merge_values(previous, value),
                        None => { existing.insert(key, value); }
                    }
                }
            }
            (existing, incoming) => *existing = incoming,
        }
    }

    let incoming = incoming.filter(|value| !value.is_null());
    match (existing, incoming) {
        (Some(mut existing), Some(incoming)) => {
            merge_values(&mut existing, incoming);
            Some(existing)
        }
        (Some(existing), None) | (None, Some(existing)) => Some(existing),
        (None, None) => None,
    }
}

fn direction_name(direction: &MessageDirection) -> &'static str {
    match direction {
        MessageDirection::Incoming => "incoming",
        MessageDirection::Outgoing => "outgoing",
        MessageDirection::System => "system",
        MessageDirection::Unknown => "unknown",
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::{source::{MessageDirection, SourceAccount, SourceConversation, SourceMessage, SourcePage}, MIGRATOR};
    use sqlx::sqlite::SqlitePoolOptions;

    async fn setup() -> (SqlitePool, SyncStore, String) {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("in-memory database should connect");
        MIGRATOR.run(&pool).await.expect("migrations should apply");
        let store = SyncStore::new(pool.clone());
        let account_id = store.upsert_account(
            "test",
            "instance-one",
            &SourceAccount {
                source_account_id: "account-1".into(),
                display_name: Some("Test account".into()),
                status: "ready".into(),
            },
        ).await.expect("account should be stored");
        store.upsert_conversations(&account_id, &[SourceConversation {
            source_conversation_id: "conversation-1".into(),
            conversation_type: "direct".into(),
            title: Some("Alice".into()),
            last_message_at: None,
        }]).await.expect("conversation should be stored");
        (pool, store, account_id)
    }

    fn message(id: &str, conversation_id: &str, body: &str) -> SourceMessage {
        SourceMessage {
            source_message_id: id.into(),
            source_conversation_id: conversation_id.into(),
            sender_source_contact_id: None,
            direction: MessageDirection::Incoming,
            message_type: "text".into(),
            content_text: Some(body.into()),
            source_created_at: "2026-12-18T10:00:00+08:00".into(),
            raw_metadata: None,
        }
    }

    #[tokio::test]
    async fn clearing_checkpoint_error_is_limited_to_the_requested_scope() {
        let (pool, store, account_id) = setup().await;
        store.record_checkpoint_error(&account_id, "contacts", "__account__", "old contact error").await.unwrap();
        store.record_checkpoint_error(&account_id, "messages", "conversation-1", "old message error").await.unwrap();

        store.clear_checkpoint_error(&account_id, "contacts", "__account__").await.unwrap();

        let rows: Vec<(String, String, Option<String>)> = sqlx::query_as(
            "SELECT scope_type, source_scope_id, last_error FROM sync_checkpoint
             WHERE account_id=? ORDER BY scope_type",
        ).bind(&account_id).fetch_all(&pool).await.unwrap();
        assert_eq!(rows, vec![
            ("contacts".into(), "__account__".into(), None),
            ("messages".into(), "conversation-1".into(), Some("old message error".into())),
        ]);
    }

    #[tokio::test]
    async fn account_sync_does_not_erase_known_identity_with_unknown_values() {
        let (pool, store, account_id) = setup().await;
        let returned_id = store.upsert_account(
            "test",
            "instance-one",
            &SourceAccount {
                source_account_id: "account-1".into(),
                display_name: None,
                status: "unknown".into(),
            },
        ).await.unwrap();
        assert_eq!(returned_id, account_id);
        let row: (Option<String>, String) = sqlx::query_as(
            "SELECT display_name, status FROM source_account WHERE id=?"
        ).bind(&account_id).fetch_one(&pool).await.unwrap();
        assert_eq!(row.0.as_deref(), Some("Test account"));
        assert_eq!(row.1, "ready");
    }

    #[tokio::test]
    async fn contact_sync_preserves_known_profile_fields_when_source_is_incomplete() {
        let (pool, store, account_id) = setup().await;
        store.upsert_contacts(&account_id, &[SourceContact {
            source_contact_id: "alice".into(),
            display_name: "Alice Chen".into(),
            remark: Some("采购负责人".into()),
            contact_type: "friend".into(),
        }]).await.unwrap();

        store.upsert_contacts(&account_id, &[SourceContact {
            source_contact_id: "alice".into(),
            display_name: "   ".into(),
            remark: Some(" ".into()),
            contact_type: "unknown".into(),
        }]).await.unwrap();

        let row: (String, Option<String>, String) = sqlx::query_as(
            "SELECT display_name, remark, contact_type FROM contact WHERE account_id=? AND source_contact_id='alice'"
        ).bind(&account_id).fetch_one(&pool).await.unwrap();
        assert_eq!(row, ("Alice Chen".into(), Some("采购负责人".into()), "friend".into()));
    }

    #[tokio::test]
    async fn contact_sync_can_enrich_unknown_type_and_nonempty_fields() {
        let (pool, store, account_id) = setup().await;
        store.upsert_contacts(&account_id, &[SourceContact {
            source_contact_id: "alice".into(),
            display_name: "Alice".into(),
            remark: None,
            contact_type: "unknown".into(),
        }]).await.unwrap();
        store.upsert_contacts(&account_id, &[SourceContact {
            source_contact_id: "alice".into(),
            display_name: "Alice Chen".into(),
            remark: Some("VIP".into()),
            contact_type: "friend".into(),
        }]).await.unwrap();

        let row: (String, Option<String>, String) = sqlx::query_as(
            "SELECT display_name, remark, contact_type FROM contact WHERE account_id=? AND source_contact_id='alice'"
        ).bind(&account_id).fetch_one(&pool).await.unwrap();
        assert_eq!(row, ("Alice Chen".into(), Some("VIP".into()), "friend".into()));
    }

    #[tokio::test]
    async fn repeated_message_read_does_not_erase_complete_content_or_metadata() {
        let (pool, store, account_id) = setup().await;
        let mut complete = message("message-1", "conversation-1", "完整消息正文");
        complete.raw_metadata = Some(serde_json::json!({"source":"native","format":"text"}));
        store.persist_message_page(&account_id, "conversation-1", &SourcePage {
            items: vec![complete],
            next_cursor: Some("cursor-1".into()),
            has_more: false,
        }).await.unwrap();

        let mut incomplete = message("message-1", "conversation-1", "");
        incomplete.content_text = None;
        incomplete.sender_source_contact_id = None;
        incomplete.message_type = "unknown".into();
        incomplete.direction = MessageDirection::Unknown;
        incomplete.raw_metadata = None;
        incomplete.source_created_at = String::new();
        store.persist_message_page(&account_id, "conversation-1", &SourcePage {
            items: vec![incomplete],
            next_cursor: Some("cursor-2".into()),
            has_more: false,
        }).await.unwrap();

        let row: (String, String, Option<String>) = sqlx::query_as(
            "SELECT content_text, message_type, raw_metadata_json FROM message WHERE source_message_id='message-1'"
        ).fetch_one(&pool).await.unwrap();
        assert_eq!(row.0, "完整消息正文");
        assert_eq!(row.1, "text");
        assert_eq!(row.2.as_deref(), Some(r#"{"format":"text","source":"native"}"#));
        let cursor: Option<String> = sqlx::query_scalar(
            "SELECT cursor FROM sync_checkpoint WHERE account_id=? AND scope_type='messages' AND source_scope_id='conversation-1'"
        ).bind(&account_id).fetch_one(&pool).await.unwrap();
        assert_eq!(cursor.as_deref(), Some("cursor-2"));
    }

    #[tokio::test]
    async fn message_sender_link_is_enriched_when_contact_arrives_later() {
        let (pool, store, account_id) = setup().await;
        let mut first = message("sender-enrichment", "conversation-1", "hello");
        first.sender_source_contact_id = Some("alice".into());
        store.persist_message_page(&account_id, "conversation-1", &SourcePage {
            items: vec![first.clone()], next_cursor: None, has_more: false,
        }).await.unwrap();

        let before: Option<String> = sqlx::query_scalar(
            "SELECT sender_contact_id FROM message WHERE source_message_id='sender-enrichment'"
        ).fetch_one(&pool).await.unwrap();
        assert!(before.is_none());

        store.upsert_contacts(&account_id, &[SourceContact {
            source_contact_id: "alice".into(),
            display_name: "Alice".into(),
            remark: None,
            contact_type: "friend".into(),
        }]).await.unwrap();
        store.persist_message_page(&account_id, "conversation-1", &SourcePage {
            items: vec![first], next_cursor: None, has_more: false,
        }).await.unwrap();

        let linked: Option<String> = sqlx::query_scalar(
            "SELECT sender_contact_id FROM message WHERE source_message_id='sender-enrichment'"
        ).fetch_one(&pool).await.unwrap();
        let contact: String = sqlx::query_scalar(
            "SELECT id FROM contact WHERE account_id=? AND source_contact_id='alice'"
        ).bind(&account_id).fetch_one(&pool).await.unwrap();
        assert_eq!(linked.as_deref(), Some(contact.as_str()));
    }

    #[tokio::test]
    async fn replay_does_not_rewrite_a_valid_source_timestamp() {
        let (pool, store, account_id) = setup().await;
        let original = message("stable-time", "conversation-1", "hello");
        store.persist_message_page(&account_id, "conversation-1", &SourcePage {
            items: vec![original], next_cursor: None, has_more: false,
        }).await.unwrap();

        let mut replay = message("stable-time", "conversation-1", "hello updated");
        replay.source_created_at = "2026-12-19T10:00:00+08:00".into();
        store.persist_message_page(&account_id, "conversation-1", &SourcePage {
            items: vec![replay], next_cursor: None, has_more: false,
        }).await.unwrap();

        let row: (String, String) = sqlx::query_as(
            "SELECT content_text, source_created_at FROM message WHERE source_message_id='stable-time'"
        ).fetch_one(&pool).await.unwrap();
        assert_eq!(row.0, "hello updated");
        assert_eq!(row.1, "2026-12-18T10:00:00+08:00");
    }

    #[tokio::test]
    async fn invalid_nonempty_message_timestamp_rolls_back_page_and_checkpoint() {
        let (pool, store, account_id) = setup().await;
        let mut invalid = message("bad-time", "conversation-1", "must not persist");
        invalid.source_created_at = "yesterday sometime".into();
        let result = store.persist_message_page(&account_id, "conversation-1", &SourcePage {
            items: vec![invalid],
            next_cursor: Some("must-not-advance".into()),
            has_more: true,
        }).await;
        assert!(result.is_err());

        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM message")
            .fetch_one(&pool).await.unwrap();
        let checkpoint_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sync_checkpoint")
            .fetch_one(&pool).await.unwrap();
        assert_eq!(count, 0);
        assert_eq!(checkpoint_count, 0);
    }

    #[tokio::test]
    async fn message_metadata_replay_merges_fields_instead_of_replacing_them() {
        let (pool, store, account_id) = setup().await;
        let mut first = message("metadata-merge", "conversation-1", "body");
        first.raw_metadata = Some(serde_json::json!({
            "source": {"database": "message.db", "table": "Msg_1"},
            "format": "text"
        }));
        store.persist_message_page(&account_id, "conversation-1", &SourcePage {
            items: vec![first], next_cursor: None, has_more: false,
        }).await.unwrap();

        let mut replay = message("metadata-merge", "conversation-1", "body");
        replay.raw_metadata = Some(serde_json::json!({
            "source": {"row_id": 42}
        }));
        store.persist_message_page(&account_id, "conversation-1", &SourcePage {
            items: vec![replay], next_cursor: None, has_more: false,
        }).await.unwrap();

        let raw: String = sqlx::query_scalar(
            "SELECT raw_metadata_json FROM message WHERE source_message_id='metadata-merge'"
        ).fetch_one(&pool).await.unwrap();
        let value: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(value["source"]["database"], "message.db");
        assert_eq!(value["source"]["table"], "Msg_1");
        assert_eq!(value["source"]["row_id"], 42);
        assert_eq!(value["format"], "text");
    }

    #[tokio::test]
    async fn distinct_message_observations_are_retained_and_exact_replays_are_idempotent() {
        let (pool, store, account_id) = setup().await;
        let first = message("observed-history", "conversation-1", "original body");
        store.persist_message_page(&account_id, "conversation-1", &SourcePage {
            items: vec![first.clone()], next_cursor: None, has_more: false,
        }).await.unwrap();
        store.persist_message_page(&account_id, "conversation-1", &SourcePage {
            items: vec![first.clone()], next_cursor: None, has_more: false,
        }).await.unwrap();

        let mut changed = first;
        changed.content_text = Some("updated source body".into());
        changed.raw_metadata = Some(serde_json::json!({"revision": 2}));
        store.persist_message_page(&account_id, "conversation-1", &SourcePage {
            items: vec![changed], next_cursor: None, has_more: false,
        }).await.unwrap();

        let observations: Vec<Option<String>> = sqlx::query_scalar(
            "SELECT content_text FROM message_observation
             WHERE message_id=(SELECT id FROM message WHERE source_message_id='observed-history')
             ORDER BY rowid"
        ).fetch_all(&pool).await.unwrap();
        assert_eq!(observations, vec![
            Some("original body".into()),
            Some("updated source body".into()),
        ]);
        let current: String = sqlx::query_scalar(
            "SELECT content_text FROM message WHERE source_message_id='observed-history'"
        ).fetch_one(&pool).await.unwrap();
        assert_eq!(current, "updated source body");
    }

    #[test]
    fn metadata_merge_preserves_existing_values_and_accepts_new_fields() {
        let existing = serde_json::json!({"a":{"b":1},"stable":true});
        let incoming = serde_json::json!({"a":{"c":2}});
        let merged = merge_metadata(Some(existing), Some(incoming)).unwrap();
        assert_eq!(merged, serde_json::json!({"a":{"b":1,"c":2},"stable":true}));
        assert_eq!(merge_metadata(Some(serde_json::json!({"keep":1})), Some(serde_json::json!({}))),
            Some(serde_json::json!({"keep":1})));
        assert_eq!(merge_metadata(Some(serde_json::json!({"keep":1})), Some(Value::Null)),
            Some(serde_json::json!({"keep":1})));
    }

    #[tokio::test]
    async fn conversation_sync_preserves_known_fields_when_source_is_incomplete() {
        let (pool, store, account_id) = setup().await;
        store.upsert_conversations(&account_id, &[SourceConversation {
            source_conversation_id: "conversation-1".into(),
            conversation_type: "direct".into(),
            title: Some("Alice Chen".into()),
            last_message_at: Some("2026-12-18T12:00:00+08:00".into()),
        }]).await.unwrap();

        store.upsert_conversations(&account_id, &[SourceConversation {
            source_conversation_id: "conversation-1".into(),
            conversation_type: "unknown".into(),
            title: Some("  ".into()),
            last_message_at: None,
        }]).await.unwrap();

        let row: (String, Option<String>, Option<String>) = sqlx::query_as(
            "SELECT conversation_type, title, last_message_at FROM conversation WHERE account_id=? AND source_conversation_id='conversation-1'"
        ).bind(&account_id).fetch_one(&pool).await.unwrap();
        assert_eq!(row.0, "direct");
        assert_eq!(row.1.as_deref(), Some("Alice Chen"));
        assert_eq!(row.2.as_deref(), Some("2026-12-18T12:00:00+08:00"));
    }

    #[tokio::test]
    async fn conversation_sync_accepts_enrichment_without_regressing_last_message_time() {
        let (pool, store, account_id) = setup().await;
        store.upsert_conversations(&account_id, &[SourceConversation {
            source_conversation_id: "conversation-1".into(),
            conversation_type: "unknown".into(),
            title: None,
            last_message_at: Some("2026-12-18T12:00:00+08:00".into()),
        }]).await.unwrap();

        store.upsert_conversations(&account_id, &[SourceConversation {
            source_conversation_id: "conversation-1".into(),
            conversation_type: "group".into(),
            title: Some("Project Group".into()),
            last_message_at: Some("2026-12-18T11:00:00+08:00".into()),
        }]).await.unwrap();

        let row: (String, Option<String>, Option<String>) = sqlx::query_as(
            "SELECT conversation_type, title, last_message_at FROM conversation WHERE account_id=? AND source_conversation_id='conversation-1'"
        ).bind(&account_id).fetch_one(&pool).await.unwrap();
        assert_eq!(row.0, "group");
        assert_eq!(row.1.as_deref(), Some("Project Group"));
        assert_eq!(row.2.as_deref(), Some("2026-12-18T12:00:00+08:00"));
    }

    #[tokio::test]
    async fn failed_message_page_rolls_back_all_messages_and_checkpoint() {
        let (pool, store, account_id) = setup().await;
        store.persist_message_page(&account_id, "conversation-1", &SourcePage {
            items: vec![message("baseline", "conversation-1", "already committed")],
            next_cursor: Some("stable-cursor".into()),
            has_more: true,
        }).await.unwrap();

        let invalid_page = SourcePage {
            items: vec![
                message("new-valid", "conversation-1", "must roll back"),
                message("wrong-conversation", "another-conversation", "invalid page item"),
            ],
            next_cursor: Some("must-not-commit".into()),
            has_more: true,
        };
        assert!(store.persist_message_page(&account_id, "conversation-1", &invalid_page).await.is_err());

        let rows: Vec<String> = sqlx::query_scalar(
            "SELECT source_message_id FROM message ORDER BY source_message_id"
        ).fetch_all(&pool).await.unwrap();
        assert_eq!(rows, vec!["baseline".to_owned()]);

        let cursor: Option<String> = sqlx::query_scalar(
            "SELECT cursor FROM sync_checkpoint WHERE account_id=? AND scope_type='messages' AND source_scope_id='conversation-1'"
        ).bind(&account_id).fetch_one(&pool).await.unwrap();
        assert_eq!(cursor.as_deref(), Some("stable-cursor"));
    }

    #[tokio::test]
    async fn message_page_is_idempotent_and_updates_checkpoint() {
        let (pool, store, account_id) = setup().await;
        let page = SourcePage {
            items: vec![message("message-1", "conversation-1", "hello")],
            next_cursor: Some("cursor-2".into()),
            has_more: true,
        };

        store.persist_message_page(&account_id, "conversation-1", &page)
            .await.expect("first page should persist");
        store.persist_message_page(&account_id, "conversation-1", &page)
            .await.expect("replayed page should persist");

        let message_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM message")
            .fetch_one(&pool).await.unwrap();
        let cursor: Option<String> = sqlx::query_scalar(
            "SELECT cursor FROM sync_checkpoint WHERE account_id = ? AND scope_type = 'messages' AND source_scope_id = 'conversation-1'"
        ).bind(&account_id).fetch_one(&pool).await.unwrap();

        assert_eq!(message_count, 1);
        assert_eq!(cursor.as_deref(), Some("cursor-2"));
    }


    #[tokio::test]
    async fn terminal_incremental_cursor_is_persisted_and_read_opaquely() {
        let (_pool, store, account_id) = setup().await;
        let page = SourcePage { items: vec![], next_cursor: Some("opaque-high-watermark-7".into()), has_more: false };
        store.persist_message_page(&account_id,"conversation-1",&page).await.unwrap();
        let cursor=store.get_checkpoint_cursor(&account_id,"messages","conversation-1").await.unwrap();
        assert_eq!(cursor.as_deref(),Some("opaque-high-watermark-7"));
    }

    #[tokio::test]
    async fn identical_provider_ids_remain_isolated_between_accounts() {
        let (pool, store, first_account_id) = setup().await;
        let second_account_id = store.upsert_account(
            "test",
            "instance-two",
            &SourceAccount {
                source_account_id: "account-1".into(),
                display_name: Some("Same upstream account in second instance".into()),
                status: "ready".into(),
            },
        ).await.unwrap();
        assert_ne!(first_account_id, second_account_id);

        let same_contact = |name: &str| crate::source::SourceContact {
            source_contact_id: "same-contact-id".into(),
            display_name: name.into(),
            remark: None,
            contact_type: "friend".into(),
        };
        store.upsert_contacts(&first_account_id, &[same_contact("Alice on account 1")]).await.unwrap();
        store.upsert_contacts(&second_account_id, &[same_contact("Alice on account 2")]).await.unwrap();
        store.upsert_conversations(&second_account_id, &[SourceConversation {
            source_conversation_id: "conversation-1".into(),
            conversation_type: "direct".into(),
            title: Some("Alice on account 2".into()),
            last_message_at: None,
        }]).await.unwrap();

        let page = SourcePage {
            items: vec![message("message-1", "conversation-1", "account-specific message")],
            next_cursor: None,
            has_more: false,
        };
        store.persist_message_page(&first_account_id, "conversation-1", &page).await.unwrap();
        store.persist_message_page(&second_account_id, "conversation-1", &page).await.unwrap();

        let contact_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM contact WHERE source_contact_id = 'same-contact-id'"
        ).fetch_one(&pool).await.unwrap();
        let conversation_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM conversation WHERE source_conversation_id = 'conversation-1'"
        ).fetch_one(&pool).await.unwrap();
        let message_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM message WHERE source_message_id = 'message-1'"
        ).fetch_one(&pool).await.unwrap();
        let checkpoint_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sync_checkpoint WHERE scope_type = 'messages' AND source_scope_id = 'conversation-1'"
        ).fetch_one(&pool).await.unwrap();

        let account_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM source_account WHERE source_type = 'test' AND source_account_id = 'account-1'"
        ).fetch_one(&pool).await.unwrap();
        let instance_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(DISTINCT source_instance_id) FROM source_account WHERE source_type = 'test' AND source_account_id = 'account-1'"
        ).fetch_one(&pool).await.unwrap();

        assert_eq!(account_count, 2);
        assert_eq!(instance_count, 2);
        assert_eq!(contact_count, 2);
        assert_eq!(conversation_count, 2);
        assert_eq!(message_count, 2);
        assert_eq!(checkpoint_count, 2);
    }

    #[tokio::test]
    async fn archive_waits_for_inflight_account_sync_lock() {
        let (pool, store, account_id) = setup().await;
        let sync_guard = store.account_sync_lock(&account_id).await;
        let archive_store = store.clone();
        let archive_account_id = account_id.clone();
        let archive = tokio::spawn(async move {
            archive_store.archive_account(&archive_account_id).await.unwrap();
        });

        tokio::task::yield_now().await;
        assert!(!archive.is_finished(), "archive must wait until the active account sync releases its lock");
        drop(sync_guard);
        archive.await.unwrap();

        let archived_at: Option<String> = sqlx::query_scalar(
            "SELECT archived_at FROM source_account WHERE id=?"
        ).bind(&account_id).fetch_one(&pool).await.unwrap();
        assert!(archived_at.is_some());
    }

    #[tokio::test]
    async fn archived_account_preserves_history_and_blocks_sync_until_restored() {
        let (pool, store, account_id) = setup().await;
        store.upsert_contacts(&account_id, &[SourceContact {
            source_contact_id: "alice".into(),
            display_name: "Alice".into(),
            remark: Some("Important customer".into()),
            contact_type: "friend".into(),
        }]).await.unwrap();
        store.persist_message_page(&account_id, "conversation-1", &SourcePage {
            items: vec![message("message-1", "conversation-1", "original message")],
            next_cursor: Some("cursor-1".into()),
            has_more: false,
        }).await.unwrap();

        store.archive_account(&account_id).await.unwrap();
        let archived_at: Option<String> = sqlx::query_scalar(
            "SELECT archived_at FROM source_account WHERE id=?"
        ).bind(&account_id).fetch_one(&pool).await.unwrap();
        assert!(archived_at.is_some());

        let retained: (i64,i64,i64) = sqlx::query_as(
            "SELECT
               (SELECT COUNT(*) FROM contact WHERE account_id=?),
               (SELECT COUNT(*) FROM conversation WHERE account_id=?),
               (SELECT COUNT(*) FROM message m JOIN conversation c ON c.id=m.conversation_id WHERE c.account_id=?)"
        ).bind(&account_id).bind(&account_id).bind(&account_id).fetch_one(&pool).await.unwrap();
        assert_eq!(retained, (1,1,1));

        assert!(store.upsert_contacts(&account_id, &[]).await.is_err());
        assert!(store.persist_message_page(&account_id, "conversation-1", &SourcePage {
            items: vec![], next_cursor: Some("cursor-2".into()), has_more: false
        }).await.is_err());

        store.restore_account(&account_id).await.unwrap();
        store.persist_message_page(&account_id, "conversation-1", &SourcePage {
            items: vec![], next_cursor: Some("cursor-2".into()), has_more: false
        }).await.unwrap();
        let cursor = store.get_checkpoint_cursor(&account_id, "messages", "conversation-1").await.unwrap();
        assert_eq!(cursor.as_deref(), Some("cursor-2"));
    }

    #[tokio::test]
    async fn invalid_message_rolls_back_page_and_checkpoint() {
        let (pool, store, account_id) = setup().await;
        let page = SourcePage {
            items: vec![
                message("message-valid", "conversation-1", "valid"),
                message("message-invalid", "another-conversation", "invalid"),
            ],
            next_cursor: Some("must-not-advance".into()),
            has_more: true,
        };

        let result = store.persist_message_page(&account_id, "conversation-1", &page).await;
        assert!(result.is_err());

        let message_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM message")
            .fetch_one(&pool).await.unwrap();
        let checkpoint_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sync_checkpoint")
            .fetch_one(&pool).await.unwrap();

        assert_eq!(message_count, 0);
        assert_eq!(checkpoint_count, 0);
    }

    #[tokio::test]
    async fn interrupted_sync_can_be_taken_over_without_losing_committed_cursor() {
        let (pool, store, account_id) = setup().await;
        store.begin_account_sync(&account_id).await.unwrap();

        // Simulate a page committed before the process was terminated.
        store.persist_message_page(&account_id, "conversation-1", &SourcePage {
            items: vec![message("before-crash", "conversation-1", "durable page")],
            next_cursor: Some("durable-high-watermark".into()),
            has_more: false,
        }).await.unwrap();

        sqlx::query(
            "UPDATE source_account SET sync_state='running', sync_stage='messages',
             last_sync_error='stale process' WHERE id=?"
        ).bind(&account_id).execute(&pool).await.unwrap();

        // The next run takes over the stale running marker, but must resume
        // from the last transactionally committed conversation checkpoint.
        store.begin_account_sync(&account_id).await.unwrap();
        let resumed: (String, Option<String>) = sqlx::query_as(
            "SELECT sync_state, last_sync_error FROM source_account WHERE id=?"
        ).bind(&account_id).fetch_one(&pool).await.unwrap();
        assert_eq!(resumed, ("running".to_owned(), None));

        let cursor = store.get_checkpoint_cursor(&account_id, "messages", "conversation-1")
            .await.unwrap();
        assert_eq!(cursor.as_deref(), Some("durable-high-watermark"));

        let message_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM message WHERE source_message_id='before-crash'"
        ).fetch_one(&pool).await.unwrap();
        assert_eq!(message_count, 1);
    }


    #[tokio::test]
    async fn checkpoint_error_preserves_last_successful_cursor_and_records_failure() {
        let (pool, store, account_id) = setup().await;
        store.persist_message_page(&account_id, "conversation-1", &SourcePage {
            items: vec![message("message-1", "conversation-1", "committed")],
            next_cursor: Some("stable-cursor".into()),
            has_more: false,
        }).await.unwrap();

        store.record_checkpoint_error(&account_id, "messages", "conversation-1", "provider page read failed")
            .await.unwrap();

        let checkpoint: (Option<String>, Option<String>) = sqlx::query_as(
            "SELECT cursor, last_error FROM sync_checkpoint WHERE account_id=? AND scope_type='messages' AND source_scope_id='conversation-1'"
        ).bind(&account_id).fetch_one(&pool).await.unwrap();
        assert_eq!(checkpoint.0.as_deref(), Some("stable-cursor"));
        assert_eq!(checkpoint.1.as_deref(), Some("provider page read failed"));
    }

    #[tokio::test]
    async fn account_sync_stage_tracks_progress_and_clears_on_success() {
        let (pool, store, account_id) = setup().await;
        store.begin_account_sync(&account_id).await.unwrap();
        store.record_sync_stage(&account_id, "messages").await.unwrap();

        let stage: (String, Option<String>) = sqlx::query_as(
            "SELECT sync_state, sync_stage FROM source_account WHERE id=?"
        ).bind(&account_id).fetch_one(&pool).await.unwrap();
        assert_eq!(stage, ("running".into(), Some("messages".into())));

        store.record_account_sync(&account_id, true, None).await.unwrap();
        let completed: (String, Option<String>) = sqlx::query_as(
            "SELECT sync_state, sync_stage FROM source_account WHERE id=?"
        ).bind(&account_id).fetch_one(&pool).await.unwrap();
        assert_eq!(completed, ("completed".into(), None));
    }

}
