-- One active UI send operation per WeChat account prevents focus/session races.
CREATE TABLE engagement_account_dispatch_lock (
 account_id TEXT PRIMARY KEY NOT NULL REFERENCES source_account(id) ON DELETE RESTRICT,
 item_id TEXT NOT NULL UNIQUE REFERENCES engagement_plan_item(id) ON DELETE RESTRICT,
 lease_token TEXT NOT NULL UNIQUE,
 lease_expires_at TEXT NOT NULL,
 created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX idx_engagement_account_dispatch_lock_expiry ON engagement_account_dispatch_lock(lease_expires_at);
