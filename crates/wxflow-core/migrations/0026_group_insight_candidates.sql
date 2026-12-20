-- Group tracking is conversation-scoped. It must never create or mutate personal customer facts.
CREATE TABLE group_insight_candidate (
    id TEXT PRIMARY KEY NOT NULL,
    conversation_id TEXT NOT NULL REFERENCES conversation(id) ON DELETE RESTRICT,
    analysis_run_id TEXT REFERENCES analysis_run(id) ON DELETE SET NULL,
    candidate_type TEXT NOT NULL CHECK (candidate_type IN (
        'active_member','topic','unanswered_question','opportunity','risk','reply_suggestion'
    )),
    description TEXT NOT NULL CHECK (length(trim(description)) BETWEEN 1 AND 2000),
    confidence REAL NOT NULL CHECK (confidence >= 0.0 AND confidence <= 1.0),
    review_status TEXT NOT NULL DEFAULT 'pending' CHECK (review_status IN ('pending','accepted','rejected','deferred')),
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    reviewed_at TEXT
);
CREATE INDEX idx_group_insight_candidate_conversation_status
    ON group_insight_candidate(conversation_id, review_status, created_at DESC);

CREATE TABLE group_insight_candidate_evidence (
    candidate_id TEXT NOT NULL REFERENCES group_insight_candidate(id) ON DELETE RESTRICT,
    message_id TEXT NOT NULL REFERENCES message(id) ON DELETE RESTRICT,
    message_observation_id TEXT REFERENCES message_observation(id) ON DELETE RESTRICT,
    evidence_role TEXT NOT NULL CHECK (evidence_role IN ('supporting','contradicting','context')),
    excerpt TEXT,
    PRIMARY KEY (candidate_id, message_id, evidence_role)
);
CREATE INDEX idx_group_insight_candidate_evidence_message
    ON group_insight_candidate_evidence(message_id);

CREATE TABLE group_insight_candidate_history (
    id TEXT PRIMARY KEY NOT NULL,
    candidate_id TEXT NOT NULL REFERENCES group_insight_candidate(id) ON DELETE RESTRICT,
    action TEXT NOT NULL CHECK (action IN ('created','reviewed')),
    previous_status TEXT,
    new_status TEXT NOT NULL CHECK (new_status IN ('pending','accepted','rejected','deferred')),
    note TEXT,
    changed_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX idx_group_insight_candidate_history_candidate
    ON group_insight_candidate_history(candidate_id, changed_at, id);

CREATE TRIGGER prevent_group_insight_candidate_delete
BEFORE DELETE ON group_insight_candidate
BEGIN SELECT RAISE(ABORT, 'group insight candidates are retained'); END;
CREATE TRIGGER prevent_group_insight_candidate_evidence_update
BEFORE UPDATE ON group_insight_candidate_evidence
BEGIN SELECT RAISE(ABORT, 'group insight candidate evidence is immutable'); END;
CREATE TRIGGER prevent_group_insight_candidate_evidence_delete
BEFORE DELETE ON group_insight_candidate_evidence
BEGIN SELECT RAISE(ABORT, 'group insight candidate evidence is retained'); END;
CREATE TRIGGER prevent_group_insight_candidate_history_update
BEFORE UPDATE ON group_insight_candidate_history
BEGIN SELECT RAISE(ABORT, 'group insight candidate history is immutable'); END;
CREATE TRIGGER prevent_group_insight_candidate_history_delete
BEFORE DELETE ON group_insight_candidate_history
BEGIN SELECT RAISE(ABORT, 'group insight candidate history is retained'); END;
