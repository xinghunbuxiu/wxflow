-- Preserve distinct provider observations of a message without changing its stable identity.
CREATE TABLE message_observation (
    id TEXT PRIMARY KEY NOT NULL,
    message_id TEXT NOT NULL REFERENCES message(id) ON DELETE RESTRICT,
    observed_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    source_created_at TEXT NOT NULL,
    sender_source_contact_id TEXT,
    content_text TEXT,
    raw_metadata_json TEXT
);

CREATE INDEX idx_message_observation_message_time
    ON message_observation (message_id, observed_at);

-- Contacts and messages are historical source records. Archive accounts instead
-- of deleting their graph: customer evidence and sender attribution depend on it.
CREATE TRIGGER prevent_contact_hard_delete
BEFORE DELETE ON contact
BEGIN
    SELECT RAISE(ABORT, 'contacts are retained as historical source records; archive the account instead');
END;

CREATE TRIGGER prevent_message_hard_delete
BEFORE DELETE ON message
BEGIN
    SELECT RAISE(ABORT, 'messages are retained because customer evidence references them');
END;
