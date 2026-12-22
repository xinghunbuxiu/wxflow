//! Customer silence analysis and explicit engagement intent.
//!
//! Answers two questions for the analysis layer:
//!   1. How long since we last talked to each customer? (read-only, derived
//!      from the local message timeline, never stored as a mutable fact)
//!   2. Which customers did the user explicitly mark for greetings?
//!
//! Nothing here sends messages or grants send permission. It only produces
//! ranked candidates and records the user's intent plus send outcomes.

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

pub type EngagementResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SilenceCandidate {
    pub contact_id: String,
    pub account_id: String,
    pub display_name: String,
    pub remark: Option<String>,
    pub source_contact_id: String,
    pub conversation_id: Option<String>,
    /// Last message from either side in the direct conversation.
    pub last_any_message_at: Option<String>,
    /// Last message we sent (sender_contact_id IS NULL means local user).
    pub last_outgoing_at: Option<String>,
    /// Last message the contact sent us.
    pub last_incoming_at: Option<String>,
    /// Whole days since last outgoing message; None if never sent.
    pub silent_days: Option<i64>,
    /// Whether the user explicitly enabled greetings for this contact.
    pub intent_enabled: bool,
    pub intent_note: Option<String>,
    pub tracked: bool,
}

#[derive(Debug, Clone)]
pub struct CustomerEngagementStore {
    pool: SqlitePool,
}

impl CustomerEngagementStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Rank direct conversations by silence. `min_silent_days` filters to
    /// customers we have not spoken to in at least N days.
    pub async fn list_silence_candidates(
        &self,
        account_id: Option<&str>,
        min_silent_days: Option<i64>,
        intent_only: bool,
        limit: i64,
    ) -> EngagementResult<Vec<SilenceCandidate>> {
        let rows = sqlx::query_as::<_, (
            String, String, String, Option<String>, String, Option<String>,
            Option<String>, Option<String>, Option<String>, Option<i64>, i64, Option<String>, i64,
        )>(
            r#"
            SELECT
                c.id, c.account_id, c.display_name, c.remark, c.source_contact_id,
                conv.id,
                (
                  SELECT MAX(m.source_created_at) FROM message m
                  WHERE m.conversation_id = conv.id
                ) AS last_any,
                (
                  SELECT MAX(m.source_created_at) FROM message m
                  WHERE m.conversation_id = conv.id AND m.sender_contact_id IS NULL
                ) AS last_out,
                (
                  SELECT MAX(m.source_created_at) FROM message m
                  WHERE m.conversation_id = conv.id AND m.sender_contact_id = c.id
                ) AS last_in,
                CASE WHEN (
                  SELECT MAX(m.source_created_at) FROM message m
                  WHERE m.conversation_id = conv.id AND m.sender_contact_id IS NULL
                ) IS NULL THEN NULL ELSE CAST(julianday('now') - julianday((
                  SELECT MAX(m.source_created_at) FROM message m
                  WHERE m.conversation_id = conv.id AND m.sender_contact_id IS NULL
                )) AS INTEGER) END AS silent_days,
                CASE WHEN ei.enabled = 1 THEN 1 ELSE 0 END,
                ei.note,
                CASE WHEN t.enabled = 1 THEN 1 ELSE 0 END
            FROM contact c
            JOIN source_account sa ON sa.id = c.account_id
            LEFT JOIN conversation conv
              ON conv.account_id = c.account_id
             AND conv.conversation_type = 'direct'
             AND conv.source_conversation_id = c.source_contact_id
            LEFT JOIN customer_engagement_intent ei ON ei.contact_id = c.id
            LEFT JOIN tracked_conversation t ON t.conversation_id = conv.id
            WHERE c.contact_type = 'individual'
              AND (?1 IS NULL OR c.account_id = ?1)
              AND (?2 = 0 OR ei.enabled = 1)
              AND (
                ?3 IS NULL OR (
                  SELECT MAX(m.source_created_at) FROM message m
                  WHERE m.conversation_id = conv.id AND m.sender_contact_id IS NULL
                ) IS NULL OR julianday('now') - julianday((
                  SELECT MAX(m.source_created_at) FROM message m
                  WHERE m.conversation_id = conv.id AND m.sender_contact_id IS NULL
                )) >= ?3
              )
            ORDER BY silent_days DESC, last_any DESC, c.display_name ASC
            LIMIT ?4
            "#,
        )
        .bind(account_id)
        .bind(if intent_only { 1i64 } else { 0i64 })
        .bind(min_silent_days)
        .bind(limit.clamp(1, 1000))
        .fetch_all(&self.pool)
        .await?;

        Ok(rows.into_iter().map(|(
            contact_id, account_id, display_name, remark, source_contact_id, conversation_id,
            last_any, last_out, last_in, silent_days, intent_enabled, intent_note, tracked,
        )| SilenceCandidate {
            contact_id, account_id, display_name, remark, source_contact_id, conversation_id,
            last_any_message_at: last_any,
            last_outgoing_at: last_out,
            last_incoming_at: last_in,
            silent_days,
            intent_enabled: intent_enabled != 0,
            intent_note,
            tracked: tracked != 0,
        }).collect())
    }

    /// Explicitly enable or disable greetings for a contact.
    pub async fn set_intent(
        &self,
        contact_id: &str,
        enabled: bool,
        note: Option<&str>,
    ) -> EngagementResult<()> {
        let exists: Option<i64> = sqlx::query_scalar("SELECT 1 FROM contact WHERE id = ?")
            .bind(contact_id)
            .fetch_optional(&self.pool)
            .await?;
        if exists.is_none() {
            return Err("联系人不存在".into());
        }
        sqlx::query(
            r#"INSERT INTO customer_engagement_intent (contact_id, enabled, note)
               VALUES (?, ?, ?)
               ON CONFLICT(contact_id) DO UPDATE SET
                 enabled = excluded.enabled,
                 note = excluded.note,
                 updated_at = CURRENT_TIMESTAMP"#,
        )
        .bind(contact_id)
        .bind(if enabled { 1i64 } else { 0i64 })
        .bind(note)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Record a paced greeting attempt with its observed outcome.
    pub async fn record_attempt(
        &self,
        contact_id: &str,
        account_id: &str,
        message_text: &str,
        status: &str,
        receipt_signal: Option<&str>,
        reason: Option<&str>,
    ) -> EngagementResult<String> {
        if !matches!(status, "planned" | "sent" | "removed" | "blocked" | "unknown" | "skipped") {
            return Err("无效的尝试状态".into());
        }
        let id = uuid::Uuid::new_v4().to_string();
        sqlx::query(
            r#"INSERT INTO customer_greeting_attempt
               (id, contact_id, account_id, message_text, status, receipt_signal, reason)
               VALUES (?, ?, ?, ?, ?, ?, ?)"#,
        )
        .bind(&id)
        .bind(contact_id)
        .bind(account_id)
        .bind(message_text)
        .bind(status)
        .bind(receipt_signal)
        .bind(reason)
        .execute(&self.pool)
        .await?;
        Ok(id)
    }

    /// Count attempts today for the daily cap.
    pub async fn attempts_today(&self, account_id: &str) -> EngagementResult<i64> {
        let count: i64 = sqlx::query_scalar(
            r#"SELECT COUNT(*) FROM customer_greeting_attempt
               WHERE account_id = ? AND status IN ('sent','removed','blocked','unknown')
                 AND date(created_at) = date('now','localtime')"#,
        )
        .bind(account_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(count)
    }

    /// Last outgoing greeting time, used by the human-paced scheduler.
    pub async fn last_greeting_at(&self, contact_id: &str) -> EngagementResult<Option<String>> {
        let value: Option<String> = sqlx::query_scalar(
            r#"SELECT MAX(created_at) FROM customer_greeting_attempt
               WHERE contact_id = ? AND status IN ('sent','removed','blocked','unknown')"#,
        )
        .bind(contact_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::{SourceAccount, SourceContact, SourceConversation};
    use crate::{sync::SyncStore, LocalDatabase};

    #[tokio::test]
    async fn silence_candidates_skip_contacts_with_no_direct_conversation() {
        let path = std::env::temp_dir().join(format!("wxflow-silence-{}.sqlite", uuid::Uuid::new_v4()));
        let database = LocalDatabase::connect(&path).await.unwrap();
        let pool = database.pool();
        let store = CustomerEngagementStore::new(pool.clone());
        let sync = SyncStore::new(pool.clone());
        let account = sync.upsert_account("wechat-native", "self", &SourceAccount {
            source_account_id: "self".to_owned(),
            display_name: Some("Self".to_owned()),
            status: "active".to_owned(),
        }).await.unwrap();
        sync.upsert_contacts(&account, &[
            SourceContact {
                source_contact_id: "wxid_a".to_owned(), display_name: "A".to_owned(),
                remark: None, contact_type: "individual".to_owned(),
            },
            SourceContact {
                source_contact_id: "wxid_b".to_owned(), display_name: "B".to_owned(),
                remark: None, contact_type: "individual".to_owned(),
            },
        ]).await.unwrap();
        // Only A has an outgoing message; B has no conversation at all.
        sync.upsert_conversations(&account, &[SourceConversation {
            source_conversation_id: "wxid_a".to_owned(),
            conversation_type: "direct".to_owned(),
            title: Some("A".to_owned()),
            last_message_at: Some("2026-01-01T10:00:00+08:00".to_owned()),
        }]).await.unwrap();
        let conversation_id: String = sqlx::query_scalar(
            "SELECT id FROM conversation WHERE account_id=? AND source_conversation_id='wxid_a'",
        ).bind(&account).fetch_one(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO message (id,conversation_id,source_message_id,sender_contact_id,message_type,content_text,source_created_at) VALUES ('m1',?,'m1',NULL,'text','hi','2026-01-01T10:00:00+08:00')",
        ).bind(&conversation_id).execute(&pool).await.unwrap();

        let all = store.list_silence_candidates(Some(&account), None, false, 10).await.unwrap();
        assert_eq!(all.len(), 2);
        let a = all.iter().find(|item| item.display_name == "A").unwrap();
        assert!(a.last_outgoing_at.is_some());
        assert!(a.silent_days.is_some());
        let b = all.iter().find(|item| item.display_name == "B").unwrap();
        assert!(b.last_outgoing_at.is_none());
        assert!(b.silent_days.is_none());

        store.set_intent(&b.contact_id, true, Some("老朋友")).await.unwrap();
        let intended = store.list_silence_candidates(Some(&account), None, true, 10).await.unwrap();
        assert_eq!(intended.len(), 1);
        assert_eq!(intended[0].display_name, "B");

        drop(database);
        let _ = std::fs::remove_file(path);
    }
}
