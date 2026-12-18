-- Human-approved engagement plans and a durable outbound queue.
CREATE TABLE engagement_plan (
 id TEXT PRIMARY KEY NOT NULL,
 account_id TEXT NOT NULL REFERENCES source_account(id) ON DELETE RESTRICT,
 title TEXT NOT NULL CHECK(length(trim(title)) BETWEEN 1 AND 160),
 objective TEXT NOT NULL CHECK(length(trim(objective)) BETWEEN 1 AND 1000),
 rationale TEXT NOT NULL CHECK(length(trim(rationale)) BETWEEN 1 AND 2000),
 status TEXT NOT NULL CHECK(status IN ('pending_approval','approved','paused','rejected','completed','cancelled')),
 action_count INTEGER NOT NULL CHECK(action_count BETWEEN 1 AND 5000),
 max_per_day INTEGER NOT NULL CHECK(max_per_day BETWEEN 1 AND 500),
 max_per_hour INTEGER NOT NULL CHECK(max_per_hour BETWEEN 1 AND 100 AND max_per_hour<=max_per_day),
 quiet_hours_start TEXT,
 quiet_hours_end TEXT,
 created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
 approved_at TEXT,
 completed_at TEXT,
 updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
 CHECK((quiet_hours_start IS NULL AND quiet_hours_end IS NULL) OR (length(quiet_hours_start)=5 AND length(quiet_hours_end)=5))
);
CREATE INDEX idx_engagement_plan_account_status ON engagement_plan(account_id,status,created_at DESC);
CREATE TABLE engagement_plan_item (
 id TEXT PRIMARY KEY NOT NULL,
 plan_id TEXT NOT NULL REFERENCES engagement_plan(id) ON DELETE RESTRICT,
 contact_id TEXT NOT NULL REFERENCES contact(id) ON DELETE RESTRICT,
 conversation_id TEXT NOT NULL REFERENCES conversation(id) ON DELETE RESTRICT,
 message_text TEXT NOT NULL CHECK(length(trim(message_text)) BETWEEN 1 AND 4000),
 rationale TEXT NOT NULL CHECK(length(trim(rationale)) BETWEEN 1 AND 1000),
 scheduled_at TEXT,
 status TEXT NOT NULL CHECK(status IN ('awaiting_approval','queued','sending','sent','failed','cancelled')),
 idempotency_key TEXT NOT NULL UNIQUE,
 attempt_count INTEGER NOT NULL DEFAULT 0 CHECK(attempt_count>=0),
 external_message_id TEXT,
 last_error TEXT,
 sent_at TEXT,
 created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
 updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
 UNIQUE(plan_id,conversation_id)
);
CREATE INDEX idx_engagement_item_queue ON engagement_plan_item(status,scheduled_at,created_at);
CREATE INDEX idx_engagement_item_plan_status ON engagement_plan_item(plan_id,status);
CREATE TABLE engagement_plan_item_evidence (
 item_id TEXT NOT NULL REFERENCES engagement_plan_item(id) ON DELETE RESTRICT,
 message_id TEXT NOT NULL REFERENCES message(id) ON DELETE RESTRICT,
 PRIMARY KEY(item_id,message_id)
);
CREATE INDEX idx_engagement_item_evidence_message ON engagement_plan_item_evidence(message_id);
CREATE TABLE engagement_plan_history (
 id TEXT PRIMARY KEY NOT NULL,
 plan_id TEXT NOT NULL REFERENCES engagement_plan(id) ON DELETE RESTRICT,
 action TEXT NOT NULL CHECK(action IN ('created','reviewed','paused','resumed','completed','cancelled')),
 previous_status TEXT,
 new_status TEXT NOT NULL,
 note TEXT,
 changed_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX idx_engagement_plan_history ON engagement_plan_history(plan_id,changed_at,id);
CREATE TABLE app_notification (
 id TEXT PRIMARY KEY NOT NULL,
 kind TEXT NOT NULL,
 title TEXT NOT NULL,
 body TEXT NOT NULL,
 resource_type TEXT,
 resource_id TEXT,
 read_at TEXT,
 created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX idx_app_notification_unread ON app_notification(read_at,created_at DESC);
CREATE TRIGGER prevent_engagement_item_evidence_update BEFORE UPDATE ON engagement_plan_item_evidence
BEGIN SELECT RAISE(ABORT,'engagement evidence is immutable'); END;
CREATE TRIGGER prevent_engagement_item_evidence_delete BEFORE DELETE ON engagement_plan_item_evidence
BEGIN SELECT RAISE(ABORT,'engagement evidence is retained'); END;
CREATE TRIGGER prevent_engagement_plan_history_update BEFORE UPDATE ON engagement_plan_history
BEGIN SELECT RAISE(ABORT,'engagement plan history is immutable'); END;
CREATE TRIGGER prevent_engagement_plan_history_delete BEFORE DELETE ON engagement_plan_history
BEGIN SELECT RAISE(ABORT,'engagement plan history is retained'); END;
