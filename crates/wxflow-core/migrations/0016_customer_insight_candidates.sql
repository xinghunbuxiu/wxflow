-- Candidate insights are reviewable hypotheses, never confirmed customer facts.
CREATE TABLE customer_insight_candidate (
    id TEXT PRIMARY KEY NOT NULL,
    contact_id TEXT NOT NULL REFERENCES contact(id) ON DELETE RESTRICT,
    conversation_id TEXT REFERENCES conversation(id) ON DELETE RESTRICT,
    analysis_run_id TEXT REFERENCES analysis_run(id) ON DELETE SET NULL,
    candidate_type TEXT NOT NULL CHECK (candidate_type IN ('need','purchase_intent','budget','objection','commitment','followup')),
    description TEXT NOT NULL CHECK (length(trim(description)) BETWEEN 1 AND 2000),
    confidence REAL NOT NULL CHECK (confidence >= 0.0 AND confidence <= 1.0),
    review_status TEXT NOT NULL DEFAULT 'pending' CHECK (review_status IN ('pending','accepted','rejected','deferred')),
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    reviewed_at TEXT
);
CREATE INDEX idx_customer_insight_candidate_contact_status
    ON customer_insight_candidate(contact_id, review_status, created_at DESC);

CREATE TABLE customer_insight_candidate_evidence (
    candidate_id TEXT NOT NULL REFERENCES customer_insight_candidate(id) ON DELETE RESTRICT,
    message_id TEXT NOT NULL REFERENCES message(id) ON DELETE RESTRICT,
    message_observation_id TEXT REFERENCES message_observation(id) ON DELETE RESTRICT,
    evidence_role TEXT NOT NULL CHECK (evidence_role IN ('supporting','contradicting','context')),
    excerpt TEXT,
    PRIMARY KEY (candidate_id, message_id, evidence_role)
);
CREATE INDEX idx_customer_insight_candidate_evidence_message
    ON customer_insight_candidate_evidence(message_id);

CREATE TABLE customer_insight_candidate_history (
    id TEXT PRIMARY KEY NOT NULL,
    candidate_id TEXT NOT NULL REFERENCES customer_insight_candidate(id) ON DELETE RESTRICT,
    action TEXT NOT NULL CHECK (action IN ('created','reviewed')),
    previous_status TEXT,
    new_status TEXT NOT NULL CHECK (new_status IN ('pending','accepted','rejected','deferred')),
    note TEXT,
    changed_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX idx_customer_insight_candidate_history_candidate
    ON customer_insight_candidate_history(candidate_id, changed_at, id);

CREATE TRIGGER prevent_customer_insight_candidate_delete
BEFORE DELETE ON customer_insight_candidate
BEGIN SELECT RAISE(ABORT, 'customer insight candidates are retained'); END;
CREATE TRIGGER prevent_customer_insight_candidate_evidence_update
BEFORE UPDATE ON customer_insight_candidate_evidence
BEGIN SELECT RAISE(ABORT, 'customer insight candidate evidence is immutable'); END;
CREATE TRIGGER prevent_customer_insight_candidate_evidence_delete
BEFORE DELETE ON customer_insight_candidate_evidence
BEGIN SELECT RAISE(ABORT, 'customer insight candidate evidence is retained'); END;
CREATE TRIGGER prevent_customer_insight_candidate_history_update
BEFORE UPDATE ON customer_insight_candidate_history
BEGIN SELECT RAISE(ABORT, 'customer insight candidate history is immutable'); END;
CREATE TRIGGER prevent_customer_insight_candidate_history_delete
BEFORE DELETE ON customer_insight_candidate_history
BEGIN SELECT RAISE(ABORT, 'customer insight candidate history is retained'); END;
