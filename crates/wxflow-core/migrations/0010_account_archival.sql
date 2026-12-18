-- Account archival is reversible and preserves all locally retained customer history.
ALTER TABLE source_account ADD COLUMN archived_at TEXT;

CREATE INDEX idx_source_account_archived
    ON source_account (archived_at, updated_at DESC);
