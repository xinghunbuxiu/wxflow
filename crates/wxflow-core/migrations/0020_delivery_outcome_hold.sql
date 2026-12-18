-- Quarantine uncertain submissions so no worker can blindly retry them.
CREATE TABLE engagement_delivery_hold (
 item_id TEXT PRIMARY KEY NOT NULL REFERENCES engagement_plan_item(id) ON DELETE RESTRICT,
 resolution TEXT NOT NULL CHECK(resolution IN ('pending','reconciled_sent','reconciled_not_sent')),
 reason TEXT NOT NULL,
 created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
 updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX idx_engagement_delivery_hold_resolution ON engagement_delivery_hold(resolution,updated_at);
