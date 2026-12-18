-- Retain the complete native contact snapshot separately from normalized display fields.
CREATE TABLE contact_source_observation (
    id TEXT PRIMARY KEY NOT NULL,
    contact_id TEXT NOT NULL REFERENCES contact(id) ON DELETE RESTRICT,
    source_type TEXT NOT NULL,
    observed_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    metadata_json TEXT NOT NULL CHECK (json_valid(metadata_json))
);

CREATE INDEX idx_contact_source_observation_contact_time
    ON contact_source_observation (contact_id, observed_at DESC);

CREATE TRIGGER prevent_contact_source_observation_update
BEFORE UPDATE ON contact_source_observation
BEGIN
    SELECT RAISE(ABORT, 'native contact source observations are immutable');
END;

CREATE TRIGGER prevent_contact_source_observation_delete
BEFORE DELETE ON contact_source_observation
BEGIN
    SELECT RAISE(ABORT, 'native contact source observations are retained as provenance');
END;
