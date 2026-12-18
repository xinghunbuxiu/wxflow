-- Durable, append-only outbound delivery audit and recoverable worker leases.
ALTER TABLE engagement_plan_item ADD COLUMN lease_token TEXT;
ALTER TABLE engagement_plan_item ADD COLUMN lease_expires_at TEXT;
ALTER TABLE engagement_plan_item ADD COLUMN last_attempt_at TEXT;
CREATE INDEX idx_engagement_item_lease ON engagement_plan_item(status,lease_expires_at,scheduled_at,created_at);
CREATE TABLE engagement_delivery_event (
 id TEXT PRIMARY KEY NOT NULL,
 item_id TEXT NOT NULL REFERENCES engagement_plan_item(id) ON DELETE RESTRICT,
 attempt_no INTEGER NOT NULL CHECK(attempt_no>=0),
 event_type TEXT NOT NULL CHECK(event_type IN (
  'claimed','submission_started','receipt_verified','definite_failure',
  'outcome_unknown','reconciled_sent','reconciled_not_sent','lease_expired',
  'cancelled','paused'
 )),
 provider_type TEXT,
 provider_message_id TEXT,
 detail_code TEXT,
 detail_summary TEXT,
 occurred_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
 UNIQUE(item_id,attempt_no,event_type)
);
CREATE INDEX idx_engagement_delivery_event_item ON engagement_delivery_event(item_id,occurred_at,id);
CREATE TRIGGER prevent_engagement_delivery_event_update BEFORE UPDATE ON engagement_delivery_event
BEGIN SELECT RAISE(ABORT,'delivery audit events are immutable'); END;
CREATE TRIGGER prevent_engagement_delivery_event_delete BEFORE DELETE ON engagement_delivery_event
BEGIN SELECT RAISE(ABORT,'delivery audit events are retained'); END;
