-- Add explicit operator-authorized retry to the immutable delivery audit vocabulary.
DROP INDEX IF EXISTS idx_engagement_delivery_event_item;
DROP TRIGGER IF EXISTS prevent_engagement_delivery_event_update;
DROP TRIGGER IF EXISTS prevent_engagement_delivery_event_delete;
ALTER TABLE engagement_delivery_event RENAME TO engagement_delivery_event_v21;
CREATE TABLE engagement_delivery_event (
 id TEXT PRIMARY KEY NOT NULL,
 item_id TEXT NOT NULL REFERENCES engagement_plan_item(id) ON DELETE RESTRICT,
 attempt_no INTEGER NOT NULL CHECK(attempt_no>=0),
 event_type TEXT NOT NULL CHECK(event_type IN (
  'claimed','submission_started','receipt_verified','definite_failure',
  'outcome_unknown','reconciled_sent','reconciled_not_sent','lease_expired',
  'deferred','cancelled','paused','retry_authorized'
 )),
 provider_type TEXT,
 provider_message_id TEXT,
 detail_code TEXT,
 detail_summary TEXT,
 occurred_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
 UNIQUE(item_id,attempt_no,event_type)
);
INSERT INTO engagement_delivery_event
 SELECT id,item_id,attempt_no,event_type,provider_type,provider_message_id,detail_code,detail_summary,occurred_at
 FROM engagement_delivery_event_v21;
DROP TABLE engagement_delivery_event_v21;
CREATE INDEX idx_engagement_delivery_event_item ON engagement_delivery_event(item_id,occurred_at,id);
CREATE TRIGGER prevent_engagement_delivery_event_update BEFORE UPDATE ON engagement_delivery_event
BEGIN SELECT RAISE(ABORT,'delivery audit events are immutable'); END;
CREATE TRIGGER prevent_engagement_delivery_event_delete BEFORE DELETE ON engagement_delivery_event
BEGIN SELECT RAISE(ABORT,'delivery audit events are retained'); END;
