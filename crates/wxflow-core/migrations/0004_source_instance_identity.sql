-- SQLx 0.8.6 wraps SQLite migrations in a transaction and does not honor
-- -- no-transaction for SQLite. Temporarily close that transaction so SQLite
-- can change foreign_keys, then reopen one for SQLx's migration bookkeeping.
COMMIT;
PRAGMA foreign_keys = OFF;
BEGIN IMMEDIATE;

CREATE TABLE source_account_new (
    id TEXT PRIMARY KEY NOT NULL,
    source_type TEXT NOT NULL,
    source_instance_id TEXT NOT NULL,
    source_account_id TEXT NOT NULL,
    display_name TEXT,
    status TEXT NOT NULL DEFAULT 'unknown',
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    sync_state TEXT NOT NULL DEFAULT 'never',
    last_sync_at TEXT,
    last_sync_error TEXT,
    UNIQUE (source_type, source_instance_id, source_account_id)
);

INSERT INTO source_account_new (
    id, source_type, source_instance_id, source_account_id, display_name,
    status, created_at, updated_at, sync_state, last_sync_at, last_sync_error
)
SELECT
    id, source_type, 'legacy-default', source_account_id, display_name,
    status, created_at, updated_at, sync_state, last_sync_at, last_sync_error
FROM source_account;

DROP TABLE source_account;
ALTER TABLE source_account_new RENAME TO source_account;
CREATE INDEX idx_source_account_instance
    ON source_account (source_type, source_instance_id);

COMMIT;
PRAGMA foreign_keys = ON;
BEGIN;
