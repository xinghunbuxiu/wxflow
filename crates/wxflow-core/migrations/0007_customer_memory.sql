-- Durable customer understanding artifacts and audit history.
CREATE TABLE analysis_run (
    id TEXT PRIMARY KEY NOT NULL,
    scope_type TEXT NOT NULL CHECK (scope_type IN ('contact', 'conversation', 'account')),
    scope_id TEXT NOT NULL,
    analysis_type TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('running', 'completed', 'failed', 'cancelled')),
    model_provider TEXT,
    model_name TEXT,
    started_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    completed_at TEXT,
    error_summary TEXT
);

CREATE TABLE conversation_summary (
    id TEXT PRIMARY KEY NOT NULL,
    conversation_id TEXT NOT NULL REFERENCES conversation(id) ON DELETE CASCADE,
    summary_text TEXT NOT NULL,
    time_range_start TEXT,
    time_range_end TEXT,
    source_message_count INTEGER NOT NULL DEFAULT 0 CHECK (source_message_count >= 0),
    analysis_run_id TEXT REFERENCES analysis_run(id) ON DELETE SET NULL,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX idx_conversation_summary_version
    ON conversation_summary (conversation_id, created_at DESC);

ALTER TABLE customer_fact ADD COLUMN superseded_by_fact_id TEXT REFERENCES customer_fact(id) ON DELETE SET NULL;

CREATE TABLE customer_fact_history (
    id TEXT PRIMARY KEY NOT NULL,
    fact_id TEXT NOT NULL REFERENCES customer_fact(id) ON DELETE CASCADE,
    action TEXT NOT NULL CHECK (action IN ('created', 'reviewed', 'corrected', 'superseded', 'disputed', 'withdrawn')),
    previous_fact_value TEXT,
    new_fact_value TEXT,
    previous_review_state TEXT,
    new_review_state TEXT,
    previous_lifecycle_state TEXT,
    new_lifecycle_state TEXT,
    note TEXT,
    changed_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX idx_customer_fact_history_fact
    ON customer_fact_history (fact_id, changed_at DESC);

CREATE TABLE customer_event (
    id TEXT PRIMARY KEY NOT NULL,
    contact_id TEXT NOT NULL REFERENCES contact(id) ON DELETE CASCADE,
    event_type TEXT NOT NULL,
    description TEXT NOT NULL,
    occurred_at TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'resolved', 'cancelled')),
    analysis_run_id TEXT REFERENCES analysis_run(id) ON DELETE SET NULL,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX idx_customer_event_contact_time
    ON customer_event (contact_id, occurred_at DESC);

CREATE TABLE customer_event_evidence (
    event_id TEXT NOT NULL REFERENCES customer_event(id) ON DELETE CASCADE,
    message_id TEXT NOT NULL REFERENCES message(id) ON DELETE CASCADE,
    PRIMARY KEY (event_id, message_id)
);

ALTER TABLE followup_task
    ADD COLUMN related_event_id TEXT REFERENCES customer_event(id) ON DELETE SET NULL;

CREATE INDEX idx_followup_task_contact_status_due
    ON followup_task (contact_id, status, due_at);

CREATE INDEX idx_message_sender_time
    ON message (sender_contact_id, source_created_at DESC);
