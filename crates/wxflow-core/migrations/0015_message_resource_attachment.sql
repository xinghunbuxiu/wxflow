CREATE TABLE message_resource_attachment (
    id TEXT PRIMARY KEY NOT NULL,
    message_id TEXT NOT NULL REFERENCES message(id) ON DELETE RESTRICT,
    source_type TEXT NOT NULL,
    source_resource_id TEXT NOT NULL,
    resource_kind TEXT NOT NULL CHECK (resource_kind IN ('image', 'video', 'file', 'voice', 'unknown')),
    match_status TEXT NOT NULL CHECK (match_status IN ('matched', 'shared', 'ambiguous', 'missing', 'unmatched')),
    relative_path TEXT,
    resource_identifier TEXT,
    file_size_bytes INTEGER CHECK (file_size_bytes IS NULL OR file_size_bytes >= 0),
    metadata_json TEXT NOT NULL CHECK (json_valid(metadata_json)),
    observed_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    UNIQUE (message_id, source_type, source_resource_id, relative_path)
);
CREATE INDEX idx_message_resource_attachment_message
    ON message_resource_attachment(message_id, observed_at DESC);
CREATE TRIGGER prevent_message_resource_attachment_update
BEFORE UPDATE ON message_resource_attachment
BEGIN SELECT RAISE(ABORT, 'message resource attachments are immutable'); END;
CREATE TRIGGER prevent_message_resource_attachment_delete
BEFORE DELETE ON message_resource_attachment
BEGIN SELECT RAISE(ABORT, 'message resource attachments are retained'); END;
