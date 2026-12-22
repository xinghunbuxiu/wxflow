use std::io::{Error as IoError, ErrorKind};

use sqlx::SqlitePool;
use uuid::Uuid;

pub type CustomerResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Debug, Clone)]
pub struct CustomerStore {
    pool: SqlitePool,
}

impl CustomerStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn record_fact(
        &self,
        contact_id: &str,
        fact_key: &str,
        fact_value: &str,
        evidence_kind: &str,
        confidence: f64,
        evidence_message_ids: &[String],
    ) -> CustomerResult<String> {
        let key = fact_key.trim();
        let value = fact_value.trim();
        if key.is_empty() || value.is_empty() {
            return Err(invalid("fact key and value are required"));
        }
        if !matches!(evidence_kind, "explicit" | "observed" | "inferred") {
            return Err(invalid("invalid evidence kind"));
        }
        if !confidence.is_finite() || !(0.0..=1.0).contains(&confidence) {
            return Err(invalid("confidence must be between 0 and 1"));
        }
        validate_unique_ids(evidence_message_ids)?;

        let mut tx = self.pool.begin().await?;
        let account_id: String = sqlx::query_scalar("SELECT account_id FROM contact WHERE id = ?")
            .bind(contact_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| invalid("contact was not found"))?;
        ensure_individual_customer(&mut tx, contact_id).await?;
        for message_id in evidence_message_ids {
            let valid: Option<i64> = sqlx::query_scalar(
                "SELECT 1 FROM message m JOIN conversation c ON c.id = m.conversation_id
                 WHERE m.id = ? AND c.account_id = ? AND m.sender_contact_id = ?",
            )
            .bind(message_id.trim())
            .bind(&account_id)
            .bind(contact_id)
            .fetch_optional(&mut *tx)
            .await?;
            if valid.is_none() {
                return Err(invalid(
                    "evidence must be a message sent by this contact in the same account",
                ));
            }
        }

        let id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO customer_fact (id, contact_id, fact_key, fact_value, evidence_kind, confidence,
             review_state, lifecycle_state, first_observed_at)
             VALUES (?, ?, ?, ?, ?, ?, 'unreviewed', 'current', CURRENT_TIMESTAMP)"
        ).bind(&id).bind(contact_id).bind(key).bind(value).bind(evidence_kind).bind(confidence)
            .execute(&mut *tx).await?;
        for message_id in evidence_message_ids {
            let source_text: String =
                sqlx::query_scalar("SELECT COALESCE(content_text, '') FROM message WHERE id = ?")
                    .bind(message_id.trim())
                    .fetch_one(&mut *tx)
                    .await?;
            let excerpt: String = source_text.chars().take(240).collect();
            sqlx::query(
                "INSERT INTO customer_fact_evidence (fact_id, message_id, evidence_role, excerpt, message_observation_id)
                 VALUES (?, ?, 'supports', ?,
                   (SELECT id FROM message_observation WHERE message_id=? ORDER BY observed_at DESC, id DESC LIMIT 1))"
            ).bind(&id).bind(message_id.trim()).bind(excerpt).bind(message_id.trim())
                .execute(&mut *tx).await?;
        }
        sqlx::query(
            "INSERT INTO customer_fact_history
             (id, fact_id, action, new_fact_value, new_review_state, new_lifecycle_state, note)
             VALUES (?, ?, 'created', ?, 'unreviewed', 'current', 'Created from evidence')",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(&id)
        .bind(value)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(id)
    }

    pub async fn add_fact_evidence(
        &self,
        fact_id: &str,
        message_id: &str,
        evidence_role: &str,
    ) -> CustomerResult<()> {
        if !matches!(evidence_role, "supports" | "contradicts") {
            return Err(invalid("evidence role must be supports or contradicts; use supersede_fact to replace a fact"));
        }
        let mut tx = self.pool.begin().await?;
        let fact: Option<(String, String)> =
            sqlx::query_as("SELECT contact_id, lifecycle_state FROM customer_fact WHERE id = ?")
                .bind(fact_id.trim())
                .fetch_optional(&mut *tx)
                .await?;
        let (contact_id, lifecycle_state) = fact.ok_or_else(|| invalid("fact was not found"))?;
        if lifecycle_state != "current" && lifecycle_state != "disputed" {
            return Err(invalid(
                "evidence can only be added to a current or disputed fact",
            ));
        }
        let account_id: String = sqlx::query_scalar("SELECT account_id FROM contact WHERE id = ?")
            .bind(&contact_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| invalid("contact was not found"))?;
        ensure_individual_customer(&mut tx, &contact_id).await?;
        let valid: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM message m JOIN conversation c ON c.id=m.conversation_id
             WHERE m.id=? AND c.account_id=? AND m.sender_contact_id=?",
        )
        .bind(message_id.trim())
        .bind(&account_id)
        .bind(&contact_id)
        .fetch_optional(&mut *tx)
        .await?;
        if valid.is_none() {
            return Err(invalid(
                "evidence must be a message sent by this contact in the same account",
            ));
        }
        let existing: Option<String> = sqlx::query_scalar(
            "SELECT evidence_role FROM customer_fact_evidence WHERE fact_id=? AND message_id=?",
        )
        .bind(fact_id.trim())
        .bind(message_id.trim())
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(existing_role) = existing {
            if existing_role == evidence_role {
                tx.commit().await?;
                return Ok(());
            }
            return Err(invalid(
                "this message is already linked to the fact with a different evidence role",
            ));
        }
        let source_text: String =
            sqlx::query_scalar("SELECT COALESCE(content_text, '') FROM message WHERE id = ?")
                .bind(message_id.trim())
                .fetch_one(&mut *tx)
                .await?;
        let excerpt: String = source_text.chars().take(240).collect();
        sqlx::query(
            "INSERT INTO customer_fact_evidence (fact_id, message_id, evidence_role, excerpt, message_observation_id)
             VALUES (?, ?, ?, ?,
               (SELECT id FROM message_observation WHERE message_id=? ORDER BY observed_at DESC, id DESC LIMIT 1))"
        ).bind(fact_id.trim()).bind(message_id.trim()).bind(evidence_role).bind(excerpt).bind(message_id.trim())
            .execute(&mut *tx).await?;

        if evidence_role == "contradicts" && lifecycle_state != "disputed" {
            let value: String =
                sqlx::query_scalar("SELECT fact_value FROM customer_fact WHERE id=?")
                    .bind(fact_id.trim())
                    .fetch_one(&mut *tx)
                    .await?;
            sqlx::query(
                "INSERT INTO customer_fact_history
                 (id, fact_id, action, previous_fact_value, new_fact_value,
                  previous_lifecycle_state, new_lifecycle_state, note)
                 VALUES (?, ?, 'disputed', ?, ?, 'current', 'disputed', ?)",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(fact_id.trim())
            .bind(&value)
            .bind(&value)
            .bind("Contradicting source message attached")
            .execute(&mut *tx)
            .await?;
            sqlx::query("UPDATE customer_fact SET lifecycle_state='disputed',updated_at=CURRENT_TIMESTAMP WHERE id=?")
                .bind(fact_id.trim()).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn review_fact(
        &self,
        fact_id: &str,
        review_state: &str,
        lifecycle_state: &str,
        corrected_value: Option<&str>,
        note: Option<&str>,
    ) -> CustomerResult<()> {
        if !matches!(
            review_state,
            "unreviewed" | "confirmed" | "corrected" | "rejected"
        ) {
            return Err(invalid("invalid review state"));
        }
        if !matches!(lifecycle_state, "current" | "disputed" | "withdrawn") {
            return Err(invalid("lifecycle state must be current, disputed or withdrawn; use supersede_fact to supersede a fact"));
        }
        if review_state == "corrected"
            && corrected_value
                .map(str::trim)
                .unwrap_or_default()
                .is_empty()
        {
            return Err(invalid(
                "corrected_value is required when review_state is corrected",
            ));
        }
        let new_value = corrected_value
            .map(str::trim)
            .filter(|value| !value.is_empty());
        if new_value.is_some() && review_state != "corrected" {
            return Err(invalid(
                "corrected_value can only be supplied when review_state is corrected",
            ));
        }
        let mut tx = self.pool.begin().await?;
        let old: Option<(String, String, String, String)> = sqlx::query_as(
            "SELECT contact_id, fact_value, review_state, lifecycle_state FROM customer_fact WHERE id = ?"
        ).bind(fact_id).fetch_optional(&mut *tx).await?;
        let (contact_id, old_value, old_review, old_lifecycle) =
            old.ok_or_else(|| invalid("fact was not found"))?;
        ensure_individual_customer(&mut tx, &contact_id).await?;
        if old_lifecycle == "superseded" {
            return Err(invalid(
                "a superseded fact is immutable; create a new fact and use supersede_fact",
            ));
        }
        let value_after = new_value.unwrap_or(&old_value);
        let action = match lifecycle_state {
            "disputed" => "disputed",
            "withdrawn" => "withdrawn",
            _ if review_state == "corrected" => "corrected",
            _ => "reviewed",
        };
        sqlx::query(
            "INSERT INTO customer_fact_history
             (id, fact_id, action, previous_fact_value, new_fact_value,
              previous_review_state, new_review_state, previous_lifecycle_state,
              new_lifecycle_state, note)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(fact_id)
        .bind(action)
        .bind(&old_value)
        .bind(value_after)
        .bind(&old_review)
        .bind(review_state)
        .bind(&old_lifecycle)
        .bind(lifecycle_state)
        .bind(note)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE customer_fact SET fact_value = ?, review_state = ?, lifecycle_state = ?,
             last_confirmed_at = CASE WHEN ? = 'confirmed' THEN CURRENT_TIMESTAMP ELSE last_confirmed_at END,
             updated_at = CURRENT_TIMESTAMP WHERE id = ?"
        ).bind(value_after).bind(review_state).bind(lifecycle_state).bind(review_state).bind(fact_id)
            .execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn supersede_fact(
        &self,
        old_fact_id: &str,
        new_fact_id: &str,
        note: Option<&str>,
    ) -> CustomerResult<()> {
        if old_fact_id == new_fact_id {
            return Err(invalid("a fact cannot supersede itself"));
        }
        let mut tx = self.pool.begin().await?;
        let old: Option<(String,String,String,String,String)> = sqlx::query_as(
            "SELECT contact_id,fact_key,fact_value,review_state,lifecycle_state FROM customer_fact WHERE id=?"
        ).bind(old_fact_id).fetch_optional(&mut *tx).await?;
        let new: Option<(String, String, String, String)> = sqlx::query_as(
            "SELECT contact_id,fact_key,fact_value,lifecycle_state FROM customer_fact WHERE id=?",
        )
        .bind(new_fact_id)
        .fetch_optional(&mut *tx)
        .await?;
        let (old_contact, old_key, old_value, old_review, old_lifecycle) =
            old.ok_or_else(|| invalid("old fact was not found"))?;
        let (new_contact, new_key, new_value, new_lifecycle) =
            new.ok_or_else(|| invalid("replacement fact was not found"))?;
        if old_contact != new_contact {
            return Err(invalid("facts must belong to the same contact"));
        }
        if old_key != new_key {
            return Err(invalid("replacement fact must use the same fact key"));
        }
        if old_lifecycle != "current" {
            return Err(invalid("only a current fact can be superseded"));
        }
        if new_lifecycle != "current" {
            return Err(invalid("replacement fact must be current"));
        }
        ensure_individual_customer(&mut tx, &old_contact).await?;
        let replacement_has_evidence: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM customer_fact_evidence WHERE fact_id=? LIMIT 1")
                .bind(new_fact_id)
                .fetch_optional(&mut *tx)
                .await?;
        if replacement_has_evidence.is_none() {
            return Err(invalid(
                "replacement fact must have at least one source evidence record",
            ));
        }
        sqlx::query("UPDATE customer_fact SET lifecycle_state='superseded',superseded_by_fact_id=?,updated_at=CURRENT_TIMESTAMP WHERE id=?")
            .bind(new_fact_id).bind(old_fact_id).execute(&mut *tx).await?;
        sqlx::query(
            "INSERT INTO customer_fact_history
             (id,fact_id,action,previous_fact_value,new_fact_value,previous_review_state,new_review_state,
              previous_lifecycle_state,new_lifecycle_state,note)
             VALUES (?,?, 'superseded', ?, ?, ?, ?, ?, 'superseded', ?)"
        ).bind(Uuid::new_v4().to_string()).bind(old_fact_id).bind(old_value).bind(new_value)
            .bind(old_review.clone()).bind(old_review).bind(old_lifecycle).bind(note)
            .execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn create_event(
        &self,
        contact_id: &str,
        event_type: &str,
        description: &str,
        occurred_at: &str,
        evidence_message_ids: &[String],
    ) -> CustomerResult<String> {
        if event_type.trim().is_empty()
            || description.trim().is_empty()
            || occurred_at.trim().is_empty()
        {
            return Err(invalid(
                "event type, description and occurred_at are required",
            ));
        }
        validate_unique_ids(evidence_message_ids)?;
        let mut tx = self.pool.begin().await?;
        let account_id: String = sqlx::query_scalar("SELECT account_id FROM contact WHERE id = ?")
            .bind(contact_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| invalid("contact was not found"))?;
        ensure_individual_customer(&mut tx, contact_id).await?;
        for message_id in evidence_message_ids {
            let valid: Option<i64> = sqlx::query_scalar(
                "SELECT 1 FROM message m JOIN conversation c ON c.id = m.conversation_id
                 WHERE m.id = ? AND c.account_id = ? AND m.sender_contact_id = ?",
            )
            .bind(message_id.trim())
            .bind(&account_id)
            .bind(contact_id)
            .fetch_optional(&mut *tx)
            .await?;
            if valid.is_none() {
                return Err(invalid(
                    "event evidence must be a message sent by this contact in the same account",
                ));
            }
        }
        let id = Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO customer_event (id, contact_id, event_type, description, occurred_at) VALUES (?, ?, ?, ?, ?)")
            .bind(&id).bind(contact_id).bind(event_type.trim()).bind(description.trim()).bind(occurred_at.trim())
            .execute(&mut *tx).await?;
        sqlx::query(
            "INSERT INTO customer_event_history (id,event_id,action,new_status,note)
             VALUES (?,?,'created','open','Event created')",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(&id)
        .execute(&mut *tx)
        .await?;
        for message_id in evidence_message_ids {
            let source_text: String =
                sqlx::query_scalar("SELECT COALESCE(content_text, '') FROM message WHERE id = ?")
                    .bind(message_id.trim())
                    .fetch_one(&mut *tx)
                    .await?;
            let excerpt: String = source_text.chars().take(240).collect();
            sqlx::query(
                "INSERT INTO customer_event_evidence (event_id, message_id, excerpt, message_observation_id)
                 VALUES (?, ?, ?,
                   (SELECT id FROM message_observation WHERE message_id=? ORDER BY observed_at DESC, id DESC LIMIT 1))"
            ).bind(&id).bind(message_id.trim()).bind(excerpt).bind(message_id.trim())
                .execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(id)
    }

    pub async fn update_event_status(&self, event_id: &str, status: &str) -> CustomerResult<()> {
        if !matches!(status, "open" | "resolved" | "cancelled") {
            return Err(invalid("invalid customer event status"));
        }
        let mut tx = self.pool.begin().await?;
        let old: Option<(String, String)> =
            sqlx::query_as("SELECT contact_id,status FROM customer_event WHERE id = ?")
                .bind(event_id.trim())
                .fetch_optional(&mut *tx)
                .await?;
        let (contact_id, old_status) =
            old.ok_or_else(|| invalid("customer event was not found"))?;
        ensure_individual_customer(&mut tx, &contact_id).await?;
        if old_status != status {
            sqlx::query(
                "UPDATE customer_event SET status=?,updated_at=CURRENT_TIMESTAMP WHERE id=?",
            )
            .bind(status)
            .bind(event_id.trim())
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "INSERT INTO customer_event_history
                 (id,event_id,action,previous_status,new_status,note)
                 VALUES (?,?,'status_changed',?,?,?)",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(event_id.trim())
            .bind(&old_status)
            .bind(status)
            .bind("Event status updated")
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn create_followup_task(
        &self,
        contact_id: &str,
        conversation_id: Option<&str>,
        event_id: Option<&str>,
        title: &str,
        rationale: &str,
        suggested_action: &str,
        due_at: Option<&str>,
    ) -> CustomerResult<String> {
        if title.trim().is_empty()
            || rationale.trim().is_empty()
            || suggested_action.trim().is_empty()
        {
            return Err(invalid(
                "task title, rationale and suggested action are required",
            ));
        }
        let mut tx = self.pool.begin().await?;
        ensure_individual_customer(&mut tx, contact_id).await?;
        if let Some(conversation_id) = conversation_id {
            let valid: Option<i64> = sqlx::query_scalar(
                "SELECT 1 FROM conversation v JOIN contact c ON c.id = ?
                 WHERE v.id = ? AND v.account_id = c.account_id
                   AND v.conversation_type = 'direct'
                   AND v.source_conversation_id = c.source_contact_id",
            )
            .bind(contact_id)
            .bind(conversation_id)
            .fetch_optional(&mut *tx)
            .await?;
            if valid.is_none() {
                return Err(invalid(
                    "related conversation must be the direct conversation with this contact",
                ));
            }
        }
        if let Some(event_id) = event_id {
            let valid: Option<i64> =
                sqlx::query_scalar("SELECT 1 FROM customer_event WHERE id = ? AND contact_id = ?")
                    .bind(event_id)
                    .bind(contact_id)
                    .fetch_optional(&mut *tx)
                    .await?;
            if valid.is_none() {
                return Err(invalid("related event does not belong to this contact"));
            }
        }
        let id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO followup_task
             (id, contact_id, related_conversation_id, related_event_id, title, rationale, suggested_action, due_at, status)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'suggested')"
        ).bind(&id).bind(contact_id).bind(conversation_id).bind(event_id)
            .bind(title.trim()).bind(rationale.trim()).bind(suggested_action.trim()).bind(due_at)
            .execute(&mut *tx).await?;
        sqlx::query(
            "INSERT INTO followup_task_history
             (id,task_id,action,new_status,new_due_at,note)
             VALUES (?,?,'created','suggested',?,'Task created')",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(&id)
        .bind(due_at)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(id)
    }

    pub async fn create_analysis_followup_task(
        &self,
        analysis_run_id: &str,
        contact_id: &str,
        conversation_id: Option<&str>,
        event_id: Option<&str>,
        title: &str,
        rationale: &str,
        suggested_action: &str,
        due_at: Option<&str>,
        evidence_message_ids: &[String],
    ) -> CustomerResult<String> {
        if analysis_run_id.trim().is_empty()
            || title.trim().is_empty()
            || rationale.trim().is_empty()
            || suggested_action.trim().is_empty()
        {
            return Err(invalid(
                "analysis run, task title, rationale and suggested action are required",
            ));
        }
        validate_unique_ids(evidence_message_ids)?;
        let mut tx = self.pool.begin().await?;
        ensure_individual_customer(&mut tx, contact_id).await?;
        let run_ok: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM analysis_run WHERE id=? AND status='running'")
                .bind(analysis_run_id.trim())
                .fetch_optional(&mut *tx)
                .await?;
        if run_ok.is_none() {
            return Err(invalid(
                "analysis run was not found or is no longer running",
            ));
        }
        if let Some(conversation_id) = conversation_id {
            let valid: Option<i64> = sqlx::query_scalar(
                "SELECT 1 FROM conversation v JOIN contact c ON c.id=?
                  WHERE v.id=? AND v.account_id=c.account_id
                    AND v.conversation_type='direct'
                    AND v.source_conversation_id=c.source_contact_id",
            )
            .bind(contact_id)
            .bind(conversation_id)
            .fetch_optional(&mut *tx)
            .await?;
            if valid.is_none() {
                return Err(invalid(
                    "related conversation must be the direct conversation with this contact",
                ));
            }
        }
        if let Some(event_id) = event_id {
            let valid: Option<i64> =
                sqlx::query_scalar("SELECT 1 FROM customer_event WHERE id=? AND contact_id=?")
                    .bind(event_id)
                    .bind(contact_id)
                    .fetch_optional(&mut *tx)
                    .await?;
            if valid.is_none() {
                return Err(invalid("related event does not belong to this contact"));
            }
        }
        for message_id in evidence_message_ids {
            let valid: Option<i64> = sqlx::query_scalar(
                "SELECT 1 FROM message m
                  JOIN conversation v ON v.id=m.conversation_id
                  JOIN contact c ON c.account_id=v.account_id
                                AND c.source_contact_id=v.source_conversation_id
                 WHERE m.id=? AND c.id=? AND v.conversation_type='direct'",
            )
            .bind(message_id.trim())
            .bind(contact_id)
            .fetch_optional(&mut *tx)
            .await?;
            if valid.is_none() {
                return Err(invalid(
                    "every evidence message must belong to the task customer",
                ));
            }
        }
        let id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO followup_task
             (id,contact_id,related_conversation_id,related_event_id,title,rationale,suggested_action,due_at,status,analysis_run_id)
             VALUES (?,?,?,?,?,?,?,?,'suggested',?)",
        )
        .bind(&id)
        .bind(contact_id)
        .bind(conversation_id)
        .bind(event_id)
        .bind(title.trim())
        .bind(rationale.trim())
        .bind(suggested_action.trim())
        .bind(due_at)
        .bind(analysis_run_id.trim())
        .execute(&mut *tx)
        .await?;
        for message_id in evidence_message_ids {
            sqlx::query("INSERT INTO followup_task_evidence (task_id,message_id) VALUES (?,?)")
                .bind(&id)
                .bind(message_id.trim())
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query(
            "INSERT INTO followup_task_history
             (id,task_id,action,new_status,new_due_at,note)
             VALUES (?,?,'created','suggested',?,'Task created from analysis run')",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(&id)
        .bind(due_at)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(id)
    }

    pub async fn update_followup_task(
        &self,
        task_id: &str,
        status: &str,
        due_at: Option<&str>,
    ) -> CustomerResult<()> {
        if !matches!(
            status,
            "suggested" | "planned" | "snoozed" | "completed" | "dismissed"
        ) {
            return Err(invalid("invalid follow-up task status"));
        }
        let mut tx = self.pool.begin().await?;
        let old: Option<(String, String, Option<String>)> =
            sqlx::query_as("SELECT contact_id,status,due_at FROM followup_task WHERE id = ?")
                .bind(task_id.trim())
                .fetch_optional(&mut *tx)
                .await?;
        let (contact_id, old_status, old_due_at) =
            old.ok_or_else(|| invalid("follow-up task was not found"))?;
        ensure_individual_customer(&mut tx, &contact_id).await?;
        let new_due_at = due_at.map(str::to_owned).or_else(|| old_due_at.clone());
        if old_status != status || old_due_at != new_due_at {
            sqlx::query("UPDATE followup_task SET status = ?, due_at = COALESCE(?, due_at), updated_at = CURRENT_TIMESTAMP WHERE id = ?")
                .bind(status).bind(due_at).bind(task_id.trim()).execute(&mut *tx).await?;
            sqlx::query(
                "INSERT INTO followup_task_history
                 (id,task_id,action,previous_status,new_status,previous_due_at,new_due_at,note)
                 VALUES (?,?,'updated',?,?,?,?,?)",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(task_id.trim())
            .bind(&old_status)
            .bind(status)
            .bind(&old_due_at)
            .bind(&new_due_at)
            .bind("Follow-up task updated")
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn save_conversation_summary(
        &self,
        conversation_id: &str,
        summary_text: &str,
        range_start: Option<&str>,
        range_end: Option<&str>,
        model_provider: Option<&str>,
        model_name: Option<&str>,
    ) -> CustomerResult<String> {
        if summary_text.trim().is_empty() {
            return Err(invalid("summary text cannot be empty"));
        }
        let mut tx = self.pool.begin().await?;
        let exists: Option<i64> = sqlx::query_scalar("SELECT 1 FROM conversation WHERE id = ?")
            .bind(conversation_id)
            .fetch_optional(&mut *tx)
            .await?;
        if exists.is_none() {
            return Err(invalid("conversation was not found"));
        }
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM message
             WHERE conversation_id = ?
               AND (? IS NULL OR source_created_at >= ?)
               AND (? IS NULL OR source_created_at <= ?)",
        )
        .bind(conversation_id)
        .bind(range_start)
        .bind(range_start)
        .bind(range_end)
        .bind(range_end)
        .fetch_one(&mut *tx)
        .await?;
        let run_id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO analysis_run (id, scope_type, scope_id, analysis_type, status, model_provider, model_name, completed_at)
             VALUES (?, 'conversation', ?, 'summary', 'completed', ?, ?, CURRENT_TIMESTAMP)"
        ).bind(&run_id).bind(conversation_id).bind(model_provider).bind(model_name)
            .execute(&mut *tx).await?;
        let summary_id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO conversation_summary
             (id, conversation_id, summary_text, time_range_start, time_range_end, source_message_count, analysis_run_id)
             VALUES (?, ?, ?, ?, ?, ?, ?)"
        ).bind(&summary_id).bind(conversation_id).bind(summary_text.trim())
            .bind(range_start).bind(range_end).bind(count).bind(run_id)
            .execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(summary_id)
    }
}

async fn ensure_individual_customer(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    contact_id: &str,
) -> CustomerResult<()> {
    let contact_type: String = sqlx::query_scalar("SELECT contact_type FROM contact WHERE id = ?")
        .bind(contact_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| invalid("contact was not found"))?;
    let normalized = contact_type.trim().to_ascii_lowercase();
    if matches!(
        normalized.as_str(),
        "group"
            | "chatroom"
            | "group_chat"
            | "official"
            | "official_account"
            | "service_account"
            | "subscription_account"
    ) {
        return Err(invalid(
            "group chats and official accounts cannot be managed as individual customers",
        ));
    }
    Ok(())
}

fn validate_unique_ids(ids: &[String]) -> CustomerResult<()> {
    if ids.is_empty() {
        return Err(invalid("at least one evidence message is required"));
    }
    let mut unique = std::collections::HashSet::new();
    if ids
        .iter()
        .any(|id| id.trim().is_empty() || !unique.insert(id.trim().to_owned()))
    {
        return Err(invalid("evidence message IDs must be non-empty and unique"));
    }
    Ok(())
}

fn invalid(message: impl Into<String>) -> Box<dyn std::error::Error + Send + Sync> {
    Box::new(IoError::new(ErrorKind::InvalidInput, message.into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LocalDatabase;
    use std::{fs, path::PathBuf};

    async fn fixture() -> (LocalDatabase, CustomerStore, PathBuf) {
        let path = std::env::temp_dir().join(format!("wxflow-customer-{}.sqlite", Uuid::new_v4()));
        let db = LocalDatabase::connect(&path).await.unwrap();
        let store = CustomerStore::new(db.pool());
        sqlx::query("INSERT INTO source_account (id, source_type, source_instance_id, source_account_id) VALUES ('a1','test','i1','self')")
            .execute(&db.pool()).await.unwrap();
        sqlx::query("INSERT INTO contact (id,account_id,source_contact_id,display_name) VALUES ('c1','a1','alice','Alice'),('c2','a1','bob','Bob')")
            .execute(&db.pool()).await.unwrap();
        sqlx::query("INSERT INTO conversation (id,account_id,source_conversation_id,conversation_type,title) VALUES ('v1','a1','alice','direct','Alice')")
            .execute(&db.pool()).await.unwrap();
        sqlx::query("INSERT INTO message (id,conversation_id,source_message_id,sender_contact_id,message_type,content_text,source_created_at,direction) VALUES ('m1','v1','m1','c1','text','Need a quotation','2026-12-18T10:00:00+08:00','incoming')")
            .execute(&db.pool()).await.unwrap();
        (db, store, path)
    }

    #[tokio::test]
    async fn fact_evidence_review_history_and_account_guardrails() {
        let (db, store, path) = fixture().await;
        let fact = store
            .record_fact("c1", "need", "quotation", "explicit", 0.98, &["m1".into()])
            .await
            .unwrap();
        store
            .review_fact(
                &fact,
                "confirmed",
                "current",
                None,
                Some("Verified by operator"),
            )
            .await
            .unwrap();
        let replacement = store
            .record_fact(
                "c1",
                "need",
                "quotation_and_delivery",
                "explicit",
                0.99,
                &["m1".into()],
            )
            .await
            .unwrap();
        store
            .review_fact(
                &fact,
                "corrected",
                "current",
                Some("quotation and delivery estimate"),
                Some("Corrected after re-reading evidence"),
            )
            .await
            .unwrap();
        store
            .supersede_fact(&fact, &replacement, Some("Replacement fact"))
            .await
            .unwrap();
        assert!(store
            .review_fact(
                &fact,
                "confirmed",
                "current",
                None,
                Some("must remain superseded")
            )
            .await
            .is_err());
        assert!(store
            .review_fact(
                &replacement,
                "confirmed",
                "superseded",
                None,
                Some("invalid transition")
            )
            .await
            .is_err());
        let history: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM customer_fact_history WHERE fact_id = ?")
                .bind(&fact)
                .fetch_one(&db.pool())
                .await
                .unwrap();
        assert_eq!(history, 4);
        assert!(store
            .record_fact("c2", "need", "quotation", "explicit", 0.9, &["m1".into()])
            .await
            .is_err());
        let state: (String,String,Option<String>) = sqlx::query_as("SELECT review_state,lifecycle_state,superseded_by_fact_id FROM customer_fact WHERE id=?")
            .bind(&fact).fetch_one(&db.pool()).await.unwrap();
        assert_eq!(
            state,
            ("corrected".into(), "superseded".into(), Some(replacement))
        );
        drop(store);
        drop(db);
        let _ = fs::remove_file(path);
    }

    #[tokio::test]
    async fn contradicting_fact_evidence_marks_fact_disputed_and_is_audited() {
        let (db, store, path) = fixture().await;
        sqlx::query("INSERT INTO message (id,conversation_id,source_message_id,sender_contact_id,message_type,content_text,source_created_at,direction) VALUES ('m2','v1','m2','c1','text','Actually, the delivery date changed','2026-12-18T11:00:00+08:00','incoming')")
            .execute(&db.pool()).await.unwrap();
        let fact = store
            .record_fact(
                "c1",
                "delivery_date",
                "Friday",
                "explicit",
                0.9,
                &["m1".into()],
            )
            .await
            .unwrap();
        store
            .add_fact_evidence(&fact, "m2", "contradicts")
            .await
            .unwrap();
        let state: String =
            sqlx::query_scalar("SELECT lifecycle_state FROM customer_fact WHERE id=?")
                .bind(&fact)
                .fetch_one(&db.pool())
                .await
                .unwrap();
        assert_eq!(state, "disputed");
        let evidence: (String,Option<String>) = sqlx::query_as(
            "SELECT evidence_role,excerpt FROM customer_fact_evidence WHERE fact_id=? AND message_id='m2'"
        ).bind(&fact).fetch_one(&db.pool()).await.unwrap();
        assert_eq!(evidence.0, "contradicts");
        assert_eq!(
            evidence.1.as_deref(),
            Some("Actually, the delivery date changed")
        );
        let history: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM customer_fact_history WHERE fact_id=? AND action='disputed'",
        )
        .bind(&fact)
        .fetch_one(&db.pool())
        .await
        .unwrap();
        assert_eq!(history, 1);
        drop(store);
        drop(db);
        let _ = fs::remove_file(path);
    }

    #[tokio::test]
    async fn review_fact_rejects_unlabelled_value_corrections() {
        let (db, store, path) = fixture().await;
        let fact = store
            .record_fact("c1", "need", "quotation", "explicit", 0.9, &["m1".into()])
            .await
            .unwrap();
        assert!(store
            .review_fact(&fact, "confirmed", "current", Some("different value"), None)
            .await
            .is_err());
        let value: String = sqlx::query_scalar("SELECT fact_value FROM customer_fact WHERE id=?")
            .bind(&fact)
            .fetch_one(&db.pool())
            .await
            .unwrap();
        assert_eq!(value, "quotation");
        drop(store);
        drop(db);
        let _ = fs::remove_file(path);
    }

    #[tokio::test]
    async fn supersession_requires_replacement_evidence() {
        let (db, store, path) = fixture().await;
        let old = store
            .record_fact("c1", "need", "quotation", "explicit", 0.9, &["m1".into()])
            .await
            .unwrap();
        let replacement = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO customer_fact (id,contact_id,fact_key,fact_value,evidence_kind,confidence,review_state,lifecycle_state,first_observed_at)
             VALUES (?, 'c1', 'need', 'quotation and delivery', 'inferred', 0.7, 'unreviewed', 'current', CURRENT_TIMESTAMP)"
        ).bind(&replacement).execute(&db.pool()).await.unwrap();
        assert!(store
            .supersede_fact(&old, &replacement, None)
            .await
            .is_err());
        let lifecycle: String =
            sqlx::query_scalar("SELECT lifecycle_state FROM customer_fact WHERE id=?")
                .bind(&old)
                .fetch_one(&db.pool())
                .await
                .unwrap();
        assert_eq!(lifecycle, "current");
        drop(store);
        drop(db);
        let _ = fs::remove_file(path);
    }

    #[tokio::test]
    async fn lifecycle_updates_reject_group_contacts_at_storage_boundary() {
        let (db, store, path) = fixture().await;
        let fact = store
            .record_fact("c1", "need", "quotation", "explicit", 0.9, &["m1".into()])
            .await
            .unwrap();
        let event = store
            .create_event(
                "c1",
                "quotation_requested",
                "Requested a quotation",
                "2026-12-18T10:00:00+08:00",
                &["m1".into()],
            )
            .await
            .unwrap();
        let task = store
            .create_followup_task(
                "c1",
                Some("v1"),
                Some(&event),
                "Prepare quote",
                "Customer requested a quote",
                "Prepare the quote",
                None,
            )
            .await
            .unwrap();

        sqlx::query("UPDATE contact SET contact_type='group' WHERE id='c1'")
            .execute(&db.pool())
            .await
            .unwrap();

        assert!(store
            .review_fact(&fact, "confirmed", "current", None, None)
            .await
            .is_err());
        assert!(store.update_event_status(&event, "resolved").await.is_err());
        assert!(store
            .update_followup_task(&task, "planned", None)
            .await
            .is_err());

        let states: (String, String, String) = sqlx::query_as(
            "SELECT
               (SELECT review_state FROM customer_fact WHERE id=?),
               (SELECT status FROM customer_event WHERE id=?),
               (SELECT status FROM followup_task WHERE id=?)",
        )
        .bind(&fact)
        .bind(&event)
        .bind(&task)
        .fetch_one(&db.pool())
        .await
        .unwrap();
        assert_eq!(
            states,
            ("unreviewed".into(), "open".into(), "suggested".into())
        );
        drop(store);
        drop(db);
        let _ = fs::remove_file(path);
    }

    #[tokio::test]
    async fn customer_evidence_and_related_conversations_cannot_cross_accounts() {
        let (db, store, path) = fixture().await;
        sqlx::query("INSERT INTO source_account (id, source_type, source_instance_id, source_account_id) VALUES ('a2','test','i2','self')")
            .execute(&db.pool()).await.unwrap();
        sqlx::query("INSERT INTO contact (id,account_id,source_contact_id,display_name) VALUES ('c3','a2','alice','Alice on second account')")
            .execute(&db.pool()).await.unwrap();
        sqlx::query("INSERT INTO conversation (id,account_id,source_conversation_id,conversation_type,title) VALUES ('v2','a2','alice','direct','Alice on second account')")
            .execute(&db.pool()).await.unwrap();
        sqlx::query("INSERT INTO message (id,conversation_id,source_message_id,sender_contact_id,message_type,content_text,source_created_at,direction) VALUES ('m2','v2','m1','c3','text','Second account evidence','2026-12-18T11:00:00+08:00','incoming')")
            .execute(&db.pool()).await.unwrap();

        let fact = store
            .record_fact("c1", "need", "quotation", "explicit", 0.9, &["m1".into()])
            .await
            .unwrap();
        assert!(store
            .add_fact_evidence(&fact, "m2", "supports")
            .await
            .is_err());
        assert!(store
            .record_fact("c1", "delivery", "Friday", "explicit", 0.9, &["m2".into()])
            .await
            .is_err());
        assert!(store
            .create_event(
                "c1",
                "delivery_changed",
                "Delivery date changed",
                "2026-12-18T11:00:00+08:00",
                &["m2".into()],
            )
            .await
            .is_err());
        assert!(store
            .create_followup_task(
                "c1",
                Some("v2"),
                None,
                "Follow up",
                "Cross-account conversation must be rejected",
                "Review the correct account",
                None,
            )
            .await
            .is_err());

        let evidence_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM customer_fact_evidence WHERE fact_id=?")
                .bind(&fact)
                .fetch_one(&db.pool())
                .await
                .unwrap();
        let event_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM customer_event")
            .fetch_one(&db.pool())
            .await
            .unwrap();
        let task_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM followup_task")
            .fetch_one(&db.pool())
            .await
            .unwrap();
        assert_eq!(evidence_count, 1);
        assert_eq!(event_count, 0);
        assert_eq!(task_count, 0);

        let summary = store
            .save_conversation_summary(
                "v1",
                "Summary for account one",
                None,
                None,
                Some("local-ai"),
                Some("test-model"),
            )
            .await
            .unwrap();
        let source_count: i64 =
            sqlx::query_scalar("SELECT source_message_count FROM conversation_summary WHERE id=?")
                .bind(&summary)
                .fetch_one(&db.pool())
                .await
                .unwrap();
        assert_eq!(source_count, 1);
        let summary_conversation: String =
            sqlx::query_scalar("SELECT conversation_id FROM conversation_summary WHERE id=?")
                .bind(&summary)
                .fetch_one(&db.pool())
                .await
                .unwrap();
        assert_eq!(summary_conversation, "v1");

        drop(store);
        drop(db);
        let _ = fs::remove_file(path);
    }

    #[tokio::test]
    async fn events_tasks_and_versioned_summaries_are_persisted() {
        let (db, store, path) = fixture().await;
        let event = store
            .create_event(
                "c1",
                "quotation_requested",
                "Customer requested a quotation",
                "2026-12-18T10:00:00+08:00",
                &["m1".into()],
            )
            .await
            .unwrap();
        store.update_event_status(&event, "resolved").await.unwrap();
        let task = store
            .create_followup_task(
                "c1",
                Some("v1"),
                Some(&event),
                "Prepare quote",
                "Customer requested a quote",
                "Prepare and review the quote",
                None,
            )
            .await
            .unwrap();
        store
            .update_followup_task(&task, "planned", Some("2026-12-19T10:00:00+08:00"))
            .await
            .unwrap();
        let summary = store
            .save_conversation_summary(
                "v1",
                "Customer asked for a quotation",
                None,
                None,
                Some("local-ai"),
                Some("configured-model"),
            )
            .await
            .unwrap();
        let counts: (i64,i64,i64,String) = sqlx::query_as("SELECT (SELECT COUNT(*) FROM customer_event),(SELECT COUNT(*) FROM followup_task WHERE status='planned'),(SELECT COUNT(*) FROM conversation_summary WHERE id=?),(SELECT status FROM customer_event WHERE id=?)")
            .bind(&summary).bind(&event).fetch_one(&db.pool()).await.unwrap();
        assert_eq!(counts, (1, 1, 1, "resolved".into()));
        let history_counts: (i64, i64) = sqlx::query_as(
            "SELECT
               (SELECT COUNT(*) FROM customer_event_history WHERE event_id=?),
               (SELECT COUNT(*) FROM followup_task_history WHERE task_id=?)",
        )
        .bind(&event)
        .bind(&task)
        .fetch_one(&db.pool())
        .await
        .unwrap();
        assert_eq!(history_counts, (2, 2));
        let task_history: (Option<String>, String, Option<String>, Option<String>) =
            sqlx::query_as(
                "SELECT previous_status,new_status,previous_due_at,new_due_at
             FROM followup_task_history WHERE task_id=? AND action='updated'",
            )
            .bind(&task)
            .fetch_one(&db.pool())
            .await
            .unwrap();
        assert_eq!(
            task_history,
            (
                Some("suggested".into()),
                "planned".into(),
                None,
                Some("2026-12-19T10:00:00+08:00".into())
            )
        );
        drop(store);
        drop(db);
        let _ = fs::remove_file(path);
    }
}
