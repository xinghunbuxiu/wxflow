//! Single-attempt outbound queue dispatcher.
//!
//! The dispatcher claims one approved item with a durable lease, rechecks the
//! plan and direct-conversation identity immediately before submission, and
//! never retries an unknown outcome. A concrete platform transport must be
//! registered before this module can send anything.

use sqlx::SqlitePool;
use uuid::Uuid;

use crate::outbound::{OutboundMessage, OutboundSendError, OutboundTransportRegistry};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DispatchOutcome {
    NoWork,
    Deferred(String),
    Sent {
        item_id: String,
        provider_message_id: String,
    },
    Failed {
        item_id: String,
        reason: String,
    },
    OutcomeUnknown {
        item_id: String,
        reason: String,
    },
}

#[derive(sqlx::FromRow)]
struct ClaimedItem {
    id: String,
    account_id: String,
    source_account_id: String,
    contact_id: String,
    source_contact_id: String,
    conversation_id: String,
    source_conversation_id: String,
    conversation_type: String,
    target_kind: String,
    target_search_mode: Option<String>,
    target_search_value: Option<String>,
    message_text: String,
    idempotency_key: String,
    attempt_no: i64,
    max_per_day: i64,
    max_per_hour: i64,
    quiet_hours_start: Option<String>,
    quiet_hours_end: Option<String>,
    quiet_hours_timezone: Option<String>,
}

/// Validate an IANA timezone identifier before it is persisted with an engagement plan.
pub fn is_valid_iana_timezone(value: &str) -> bool {
    value.parse::<chrono_tz::Tz>().is_ok()
}

fn quiet_hours_active(start: &str, end: &str, timezone: &str) -> Result<bool, String> {
    use chrono::Timelike;
    let parse_clock = |value: &str| -> Option<u32> {
        let (hours, minutes) = value.split_once(':')?;
        let hours = hours.parse::<u32>().ok()?;
        let minutes = minutes.parse::<u32>().ok()?;
        if hours > 23 || minutes > 59 {
            return None;
        }
        Some(hours * 60 + minutes)
    };
    let start = parse_clock(start).ok_or_else(|| "quiet_hours_start must use HH:MM".to_owned())?;
    let end = parse_clock(end).ok_or_else(|| "quiet_hours_end must use HH:MM".to_owned())?;
    let timezone = timezone
        .parse::<chrono_tz::Tz>()
        .map_err(|_| format!("unknown IANA timezone: {timezone}"))?;
    let local_now = chrono::Utc::now().with_timezone(&timezone);
    let now = local_now.hour() * 60 + local_now.minute();
    Ok(minute_is_quiet(now, start, end))
}

fn minute_is_quiet(now: u32, start: u32, end: u32) -> bool {
    if start <= end {
        now >= start && now < end
    } else {
        now >= start || now < end
    }
}

#[cfg(test)]
mod quiet_hours_tests {
    use super::{is_valid_iana_timezone, minute_is_quiet};

    #[test]
    fn accepts_iana_timezone_names_and_rejects_unknown_values() {
        assert!(is_valid_iana_timezone("Asia/Shanghai"));
        assert!(is_valid_iana_timezone("Asia/Tokyo"));
        assert!(!is_valid_iana_timezone("Mars/Olympus"));
        assert!(!is_valid_iana_timezone("UTC+8"));
    }

    #[test]
    fn handles_daytime_and_overnight_quiet_windows_with_exclusive_end() {
        assert!(minute_is_quiet(22 * 60, 22 * 60, 7 * 60));
        assert!(minute_is_quiet(23 * 60 + 59, 22 * 60, 7 * 60));
        assert!(minute_is_quiet(0, 22 * 60, 7 * 60));
        assert!(!minute_is_quiet(7 * 60, 22 * 60, 7 * 60));
        assert!(!minute_is_quiet(12 * 60, 22 * 60, 7 * 60));
        assert!(minute_is_quiet(12 * 60, 9 * 60, 17 * 60));
        assert!(!minute_is_quiet(17 * 60, 9 * 60, 17 * 60));
    }
}

/// Claim and execute at most one message. The claim is atomic across workers.
/// This function intentionally has no retry loop.
pub async fn dispatch_one(
    pool: &SqlitePool,
    transports: &OutboundTransportRegistry,
) -> Result<DispatchOutcome, String> {
    let transport = match transports.get_for_current_platform("wechat", "default") {
        Ok(value) => value,
        Err(error) => return Ok(DispatchOutcome::Deferred(error)),
    };

    let lease = Uuid::new_v4().to_string();
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| format!("begin queue claim: {e}"))?;
    sqlx::query("DELETE FROM engagement_account_dispatch_lock WHERE datetime(lease_expires_at)<=datetime('now')")
        .execute(&mut *tx).await.map_err(|e| format!("clear expired account send locks: {e}"))?;
    sqlx::query(
        "INSERT OR IGNORE INTO engagement_delivery_hold (item_id,resolution,reason)
         SELECT id,'pending','Worker lease expired during submission; delivery outcome must be reconciled'
         FROM engagement_plan_item WHERE status='sending' AND lease_expires_at IS NOT NULL
           AND datetime(lease_expires_at)<=datetime('now')"
    ).execute(&mut *tx).await.map_err(|e| format!("quarantine expired outbound leases: {e}"))?;
    sqlx::query(
        "INSERT INTO engagement_delivery_event (id,item_id,attempt_no,event_type,provider_type,detail_code,detail_summary)
         SELECT lower(hex(randomblob(16))),id,attempt_count,'outcome_unknown','wechat',
                'worker_lease_expired','Worker lease expired while submission outcome was unknown'
         FROM engagement_plan_item WHERE status='sending' AND lease_expires_at IS NOT NULL
           AND datetime(lease_expires_at)<=datetime('now')
           AND NOT EXISTS(SELECT 1 FROM engagement_delivery_event e
             WHERE e.item_id=engagement_plan_item.id AND e.attempt_no=engagement_plan_item.attempt_count
               AND e.event_type='outcome_unknown')"
    ).execute(&mut *tx).await.map_err(|e| format!("audit expired outbound leases: {e}"))?;
    sqlx::query(
        "UPDATE engagement_plan_item SET status='failed',
         last_error='OUTCOME_UNKNOWN: worker lease expired during submission',
         lease_token=NULL,lease_expires_at=NULL,updated_at=CURRENT_TIMESTAMP
         WHERE status='sending' AND lease_expires_at IS NOT NULL
           AND datetime(lease_expires_at)<=datetime('now')",
    )
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("close expired outbound leases: {e}"))?;

    let claimed_id: Option<String> = sqlx::query_scalar(
        "UPDATE engagement_plan_item
         SET status='sending',attempt_count=attempt_count+1,
             lease_token=?,lease_expires_at=datetime('now','+90 seconds'),
             last_attempt_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP
         WHERE id=(
             SELECT i.id FROM engagement_plan_item i
             JOIN engagement_plan p ON p.id=i.plan_id
             WHERE i.status='queued' AND p.status='approved'
               AND (i.scheduled_at IS NULL OR datetime(i.scheduled_at)<=datetime('now'))
               AND (i.lease_expires_at IS NULL OR datetime(i.lease_expires_at)<=datetime('now'))
               AND NOT EXISTS(SELECT 1 FROM engagement_delivery_hold h WHERE h.item_id=i.id AND h.resolution='pending')
               AND NOT EXISTS(SELECT 1 FROM engagement_account_dispatch_lock l WHERE l.account_id=p.account_id)
             ORDER BY COALESCE(i.scheduled_at,i.created_at),i.created_at,i.id
             LIMIT 1
         ) AND status='queued'
         RETURNING id"
    ).bind(&lease).fetch_optional(&mut *tx).await.map_err(|e| format!("claim outbound item: {e}"))?;

    let Some(item_id) = claimed_id else {
        tx.commit()
            .await
            .map_err(|e| format!("commit empty queue claim: {e}"))?;
        return Ok(DispatchOutcome::NoWork);
    };

    let row = sqlx::query_as::<_,ClaimedItem>(
        "SELECT i.id,p.account_id,a.source_account_id,c.id AS contact_id,c.source_contact_id,
                v.id AS conversation_id,v.source_conversation_id,v.conversation_type,
                i.target_kind,i.target_search_mode,i.target_search_value,i.message_text,i.idempotency_key,
                i.attempt_count AS attempt_no,p.max_per_day,p.max_per_hour,
                p.quiet_hours_start,p.quiet_hours_end,p.quiet_hours_timezone
         FROM engagement_plan_item i
         JOIN engagement_plan p ON p.id=i.plan_id
         JOIN source_account a ON a.id=p.account_id
         JOIN contact c ON c.id=i.contact_id AND c.account_id=p.account_id AND c.contact_type='individual'
         JOIN conversation v ON v.id=i.conversation_id AND v.account_id=p.account_id AND v.source_conversation_id=c.source_contact_id
         WHERE i.id=? AND i.lease_token=?"
    ).bind(&item_id).bind(&lease).fetch_optional(&mut *tx).await
      .map_err(|e| format!("load claimed outbound item: {e}"))?;

    let Some(row) = row else {
        sqlx::query("UPDATE engagement_plan_item SET status='failed',last_error='claimed item identity could not be resolved',lease_token=NULL,lease_expires_at=NULL,updated_at=CURRENT_TIMESTAMP WHERE id=? AND lease_token=?")
            .bind(&item_id).bind(&lease).execute(&mut *tx).await
            .map_err(|e| format!("fail unresolved outbound item: {e}"))?;
        tx.commit()
            .await
            .map_err(|e| format!("commit unresolved outbound item: {e}"))?;
        return Ok(DispatchOutcome::Failed {
            item_id,
            reason: "account, contact or conversation identity could not be resolved".to_owned(),
        });
    };

    sqlx::query("INSERT INTO engagement_account_dispatch_lock (account_id,item_id,lease_token,lease_expires_at) VALUES (?,?,?,datetime('now','+90 seconds'))")
        .bind(&row.account_id).bind(&item_id).bind(&lease).execute(&mut *tx).await
        .map_err(|e| format!("acquire account send lock: {e}"))?;

    let item = row;

    if item.conversation_type != "direct" {
        mark_failed(
            &mut tx,
            &item,
            &lease,
            "not_direct_conversation",
            "Outbound delivery is restricted to verified direct conversations",
        )
        .await?;
        tx.commit()
            .await
            .map_err(|e| format!("commit non-direct rejection: {e}"))?;
        return Ok(DispatchOutcome::Failed {
            item_id,
            reason: "only direct conversations can receive automated messages".to_owned(),
        });
    }

    if item.target_kind != "direct"
        || item.target_search_mode.as_deref() != Some("exact_wechat_id")
        || item
            .target_search_value
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .is_none()
    {
        release_claim(
            &mut tx,
            &item,
            &lease,
            "exact_target_missing",
            "The approved item has no frozen public WeChat ID for exact targeting",
        )
        .await?;
        tx.commit()
            .await
            .map_err(|e| format!("commit exact-target deferral: {e}"))?;
        return Ok(DispatchOutcome::Deferred(
            "该客户缺少已审核的完整微信号，任务已保留在队列。".to_owned(),
        ));
    }

    if let (Some(start), Some(end)) = (
        item.quiet_hours_start.as_deref(),
        item.quiet_hours_end.as_deref(),
    ) {
        let active = match item.quiet_hours_timezone.as_deref() {
            Some(timezone) => quiet_hours_active(start, end, timezone),
            None => Err("quiet hours require an explicit IANA timezone".to_owned()),
        };
        match active {
            Ok(true) => {
                release_claim(
                    &mut tx,
                    &item,
                    &lease,
                    "quiet_hours_active",
                    "Current local time is inside the configured quiet-hour window",
                )
                .await?;
                tx.commit()
                    .await
                    .map_err(|e| format!("commit quiet-hour deferral: {e}"))?;
                return Ok(DispatchOutcome::Deferred(
                    "当前处于该账号配置的免打扰时段，任务已保留在队列。".to_owned(),
                ));
            }
            Ok(false) => {}
            Err(reason) => {
                release_claim(
                    &mut tx,
                    &item,
                    &lease,
                    "quiet_hours_timezone_invalid",
                    &reason,
                )
                .await?;
                tx.commit()
                    .await
                    .map_err(|e| format!("commit invalid timezone deferral: {e}"))?;
                return Ok(DispatchOutcome::Deferred(format!(
                    "免打扰时区配置无效，任务已暂缓：{reason}"
                )));
            }
        }
    }

    let limits = sqlx::query_as::<_, (i64, i64)>(
        "SELECT
          (SELECT COUNT(*) FROM engagement_plan_item sent
           JOIN engagement_plan sp ON sp.id=sent.plan_id
           WHERE sp.account_id=? AND sent.status='sent'
             AND datetime(sent.sent_at)>=datetime('now','-1 day')),
          (SELECT COUNT(*) FROM engagement_plan_item sent
           JOIN engagement_plan sp ON sp.id=sent.plan_id
           WHERE sp.account_id=? AND sent.status='sent'
             AND datetime(sent.sent_at)>=datetime('now','-1 hour'))",
    )
    .bind(&item.account_id)
    .bind(&item.account_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| format!("read account delivery limits: {e}"))?;
    if limits.0 >= item.max_per_day || limits.1 >= item.max_per_hour {
        release_claim(
            &mut tx,
            &item,
            &lease,
            "rate_limit",
            "Account delivery rate limit reached; item remains queued",
        )
        .await?;
        tx.commit()
            .await
            .map_err(|e| format!("commit rate-limit deferral: {e}"))?;
        return Ok(DispatchOutcome::Deferred(
            "账号发送频率已达到当前策略上限，任务保留在队列。".to_owned(),
        ));
    }

    sqlx::query("INSERT INTO engagement_delivery_event (id,item_id,attempt_no,event_type,provider_type,detail_code,detail_summary) VALUES (lower(hex(randomblob(16))),?,?, 'claimed','wechat','lease_acquired','Queue item claimed by one dispatcher')")
        .bind(&item.id).bind(item.attempt_no).execute(&mut *tx).await
        .map_err(|e| format!("record outbound claim: {e}"))?;
    sqlx::query("INSERT INTO engagement_delivery_event (id,item_id,attempt_no,event_type,provider_type,detail_code,detail_summary) VALUES (lower(hex(randomblob(16))),?,?, 'submission_started','wechat','preflight_passed','Account, contact and direct conversation resolved')")
        .bind(&item.id).bind(item.attempt_no).execute(&mut *tx).await
        .map_err(|e| format!("record submission start: {e}"))?;
    tx.commit()
        .await
        .map_err(|e| format!("commit outbound preflight: {e}"))?;

    // Last-moment recheck closes the approval/pause race between claim and send.
    let still_approved: Option<i64> = sqlx::query_scalar(
        "SELECT 1 FROM engagement_plan p JOIN engagement_plan_item i ON i.plan_id=p.id
         JOIN conversation c ON c.id=i.conversation_id AND c.account_id=p.account_id
         JOIN contact ct ON ct.id=i.contact_id AND ct.account_id=p.account_id AND ct.contact_type='individual'
         WHERE i.id=? AND i.lease_token=? AND i.status='sending'
           AND p.status='approved' AND c.conversation_type='direct'
           AND ct.source_contact_id=? AND c.source_conversation_id=?"
    ).bind(&item.id).bind(&lease).bind(&item.source_contact_id).bind(&item.source_conversation_id)
      .fetch_optional(pool).await.map_err(|e| format!("recheck outbound authorization: {e}"))?;
    if still_approved.is_none() {
        let mut tx = pool
            .begin()
            .await
            .map_err(|e| format!("begin authorization release: {e}"))?;
        release_claim(
            &mut tx,
            &item,
            &lease,
            "authorization_changed",
            "Plan or conversation authorization changed before submission",
        )
        .await?;
        tx.commit()
            .await
            .map_err(|e| format!("commit authorization release: {e}"))?;
        return Ok(DispatchOutcome::Deferred(
            "发送前复核发现策略或会话状态已变化，任务已退回队列。".to_owned(),
        ));
    }

    let request = OutboundMessage {
        account_id: item.account_id.clone(),
        source_account_id: item.source_account_id.clone(),
        contact_id: item.contact_id.clone(),
        source_contact_id: item.source_contact_id.clone(),
        conversation_id: item.conversation_id.clone(),
        source_conversation_id: item.source_conversation_id.clone(),
        target_kind: item.target_kind.clone(),
        target_search_mode: item.target_search_mode.clone().unwrap_or_default(),
        target_search_value: item.target_search_value.clone().unwrap_or_default(),
        message_text: item.message_text.clone(),
        idempotency_key: item.idempotency_key.clone(),
    };

    let send_result = tokio::time::timeout(
        std::time::Duration::from_secs(60),
        transport.send_text(request),
    )
    .await;
    match send_result {
        Ok(Ok(receipt)) => {
            if receipt.provider_message_id.trim().is_empty()
                || receipt.provider_message_id.chars().count() > 256
                || chrono::DateTime::parse_from_rfc3339(&receipt.accepted_at).is_err()
                || receipt.verified_source_account_id != item.source_account_id
                || receipt.verified_source_contact_id != item.source_contact_id
                || receipt.verified_source_conversation_id != item.source_conversation_id
            {
                let reason =
                    "transport receipt is empty or account/recipient identity does not match"
                        .to_owned();
                record_unknown(pool, &item, &lease, "receipt_identity_mismatch", &reason).await?;
                return Ok(DispatchOutcome::OutcomeUnknown { item_id, reason });
            }
            let mut tx = pool
                .begin()
                .await
                .map_err(|e| format!("begin receipt commit: {e}"))?;
            let updated = sqlx::query(
                "UPDATE engagement_plan_item SET status='sent',external_message_id=?,sent_at=?,
                 last_error=NULL,lease_token=NULL,lease_expires_at=NULL,updated_at=CURRENT_TIMESTAMP
                 WHERE id=? AND lease_token=? AND status='sending'",
            )
            .bind(&receipt.provider_message_id)
            .bind(&receipt.accepted_at)
            .bind(&item.id)
            .bind(&lease)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("persist verified delivery receipt: {e}"))?
            .rows_affected();
            if updated != 1 {
                return Err(
                    "delivery lease was lost after provider receipt; reconcile manually".to_owned(),
                );
            }
            sqlx::query(
                "DELETE FROM engagement_account_dispatch_lock WHERE item_id=? AND lease_token=?",
            )
            .bind(&item.id)
            .bind(&lease)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("release account send lock: {e}"))?;
            sqlx::query("INSERT INTO engagement_delivery_event (id,item_id,attempt_no,event_type,provider_type,provider_message_id,detail_code,detail_summary,occurred_at) VALUES (lower(hex(randomblob(16))),?,?, 'receipt_verified','wechat',?,'provider_receipt','Provider receipt and verified identities persisted',?)")
                .bind(&item.id).bind(item.attempt_no).bind(&receipt.provider_message_id).bind(&receipt.accepted_at)
                .execute(&mut *tx).await.map_err(|e| format!("audit verified delivery receipt: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit verified delivery receipt: {e}"))?;
            Ok(DispatchOutcome::Sent {
                item_id,
                provider_message_id: receipt.provider_message_id,
            })
        }
        Ok(Err(OutboundSendError::NotReady(reason))) => {
            let mut tx = pool
                .begin()
                .await
                .map_err(|e| format!("begin transport deferral: {e}"))?;
            release_claim(&mut tx, &item, &lease, "transport_not_ready", &reason).await?;
            tx.commit()
                .await
                .map_err(|e| format!("commit transport deferral: {e}"))?;
            Ok(DispatchOutcome::Deferred(reason))
        }
        Ok(Err(OutboundSendError::DefiniteFailure(reason))) => {
            let mut tx = pool
                .begin()
                .await
                .map_err(|e| format!("begin definite failure: {e}"))?;
            mark_failed(&mut tx, &item, &lease, "provider_rejected", &reason).await?;
            tx.commit()
                .await
                .map_err(|e| format!("commit definite failure: {e}"))?;
            Ok(DispatchOutcome::Failed { item_id, reason })
        }
        Ok(Err(OutboundSendError::AccountMismatch)) => {
            let reason = "active WeChat account does not match the approved account".to_owned();
            mark_unknown(pool, &item, &lease, "account_mismatch", &reason).await?;
            Ok(DispatchOutcome::OutcomeUnknown { item_id, reason })
        }
        Ok(Err(OutboundSendError::RecipientMismatch)) => {
            let reason =
                "active WeChat conversation does not match the approved recipient".to_owned();
            mark_unknown(pool, &item, &lease, "recipient_mismatch", &reason).await?;
            Ok(DispatchOutcome::OutcomeUnknown { item_id, reason })
        }
        Ok(Err(OutboundSendError::OutcomeUnknown(reason))) => {
            mark_unknown(pool, &item, &lease, "provider_outcome_unknown", &reason).await?;
            Ok(DispatchOutcome::OutcomeUnknown { item_id, reason })
        }
        Err(_) => {
            let reason =
                "transport did not return within 60 seconds; submission outcome is unknown"
                    .to_owned();
            mark_unknown(pool, &item, &lease, "transport_timeout", &reason).await?;
            Ok(DispatchOutcome::OutcomeUnknown { item_id, reason })
        }
    }
}

async fn mark_failed(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    item: &ClaimedItem,
    lease: &str,
    code: &str,
    reason: &str,
) -> Result<(), String> {
    sqlx::query("UPDATE engagement_plan_item SET status='failed',last_error=?,lease_token=NULL,lease_expires_at=NULL,updated_at=CURRENT_TIMESTAMP WHERE id=? AND lease_token=?")
        .bind(reason).bind(&item.id).bind(lease).execute(&mut **tx).await.map_err(|e|format!("mark outbound failed: {e}"))?;
    sqlx::query("DELETE FROM engagement_account_dispatch_lock WHERE item_id=? AND lease_token=?")
        .bind(&item.id)
        .bind(lease)
        .execute(&mut **tx)
        .await
        .map_err(|e| format!("release account send lock: {e}"))?;
    sqlx::query("INSERT INTO engagement_delivery_event (id,item_id,attempt_no,event_type,provider_type,detail_code,detail_summary) VALUES (lower(hex(randomblob(16))),?,?, 'definite_failure','wechat',?,?)")
        .bind(&item.id).bind(item.attempt_no).bind(code).bind(reason).execute(&mut **tx).await.map_err(|e|format!("audit outbound failure: {e}"))?;
    Ok(())
}

async fn release_claim(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    item: &ClaimedItem,
    lease: &str,
    code: &str,
    reason: &str,
) -> Result<(), String> {
    sqlx::query("UPDATE engagement_plan_item SET status='queued',last_error=?,lease_token=NULL,lease_expires_at=NULL,updated_at=CURRENT_TIMESTAMP WHERE id=? AND lease_token=?")
        .bind(reason).bind(&item.id).bind(lease).execute(&mut **tx).await.map_err(|e|format!("release outbound claim: {e}"))?;
    sqlx::query("DELETE FROM engagement_account_dispatch_lock WHERE item_id=? AND lease_token=?")
        .bind(&item.id)
        .bind(lease)
        .execute(&mut **tx)
        .await
        .map_err(|e| format!("release account send lock: {e}"))?;
    sqlx::query("INSERT INTO engagement_delivery_event (id,item_id,attempt_no,event_type,provider_type,detail_code,detail_summary) VALUES (lower(hex(randomblob(16))),?,?, 'deferred','wechat',?,?)")
        .bind(&item.id).bind(item.attempt_no).bind(code).bind(reason).execute(&mut **tx).await.map_err(|e|format!("audit outbound deferral: {e}"))?;
    Ok(())
}

async fn mark_unknown(
    pool: &SqlitePool,
    item: &ClaimedItem,
    lease: &str,
    code: &str,
    reason: &str,
) -> Result<(), String> {
    record_unknown(pool, item, lease, code, reason).await
}

async fn record_unknown(
    pool: &SqlitePool,
    item: &ClaimedItem,
    lease: &str,
    code: &str,
    reason: &str,
) -> Result<(), String> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| format!("begin unknown outcome record: {e}"))?;
    sqlx::query("UPDATE engagement_plan_item SET status='failed',last_error=?,lease_token=NULL,lease_expires_at=NULL,updated_at=CURRENT_TIMESTAMP WHERE id=? AND lease_token=?")
        .bind(format!("OUTCOME_UNKNOWN: {reason}")).bind(&item.id).bind(lease)
        .execute(&mut *tx).await.map_err(|e|format!("quarantine unknown outbound item: {e}"))?;
    sqlx::query("DELETE FROM engagement_account_dispatch_lock WHERE item_id=? AND lease_token=?")
        .bind(&item.id)
        .bind(lease)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("release account send lock: {e}"))?;
    sqlx::query("INSERT INTO engagement_delivery_hold (item_id,resolution,reason) VALUES (?,'pending',?) ON CONFLICT(item_id) DO UPDATE SET resolution='pending',reason=excluded.reason,updated_at=CURRENT_TIMESTAMP")
        .bind(&item.id).bind(reason).execute(&mut *tx).await.map_err(|e|format!("create unknown delivery hold: {e}"))?;
    sqlx::query("INSERT INTO engagement_delivery_event (id,item_id,attempt_no,event_type,provider_type,detail_code,detail_summary) VALUES (lower(hex(randomblob(16))),?,?, 'outcome_unknown','wechat',?,?)")
        .bind(&item.id).bind(item.attempt_no).bind(code).bind(reason).execute(&mut *tx).await.map_err(|e|format!("audit unknown outbound outcome: {e}"))?;
    tx.commit()
        .await
        .map_err(|e| format!("commit unknown outcome record: {e}"))
}
