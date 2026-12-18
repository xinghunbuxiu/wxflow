-- Expose the current account-level sync phase for recovery and diagnostics.
ALTER TABLE source_account ADD COLUMN sync_stage TEXT;
