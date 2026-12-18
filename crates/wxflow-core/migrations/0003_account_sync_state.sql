ALTER TABLE source_account
ADD COLUMN sync_state TEXT NOT NULL DEFAULT 'never';

ALTER TABLE source_account
ADD COLUMN last_sync_at TEXT;

ALTER TABLE source_account
ADD COLUMN last_sync_error TEXT;
