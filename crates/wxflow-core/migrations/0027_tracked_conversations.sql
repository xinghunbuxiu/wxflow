-- Explicit user scope for ongoing analysis. Tracking never authorizes sending messages.
CREATE TABLE tracked_conversation (
    conversation_id TEXT PRIMARY KEY NOT NULL REFERENCES conversation(id) ON DELETE RESTRICT,
    tracking_kind TEXT NOT NULL CHECK (tracking_kind IN ('direct','group')),
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0,1)),
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX idx_tracked_conversation_enabled_kind
    ON tracked_conversation(enabled, tracking_kind, updated_at DESC);
