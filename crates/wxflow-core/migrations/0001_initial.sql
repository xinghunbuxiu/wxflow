CREATE TABLE IF NOT EXISTS app_meta (
    key TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

INSERT OR IGNORE INTO app_meta (key, value)
VALUES ('schema_version', '1');

CREATE TABLE IF NOT EXISTS source_account (
    id TEXT PRIMARY KEY NOT NULL,
    source_type TEXT NOT NULL,
    source_account_id TEXT NOT NULL,
    display_name TEXT,
    status TEXT NOT NULL DEFAULT 'unknown',
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    UNIQUE (source_type, source_account_id)
);

CREATE TABLE IF NOT EXISTS contact (
    id TEXT PRIMARY KEY NOT NULL,
    account_id TEXT NOT NULL REFERENCES source_account(id) ON DELETE CASCADE,
    source_contact_id TEXT NOT NULL,
    display_name TEXT NOT NULL,
    remark TEXT,
    contact_type TEXT NOT NULL DEFAULT 'unknown',
    first_seen_at TEXT,
    last_seen_at TEXT,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    UNIQUE (account_id, source_contact_id)
);

CREATE TABLE IF NOT EXISTS conversation (
    id TEXT PRIMARY KEY NOT NULL,
    account_id TEXT NOT NULL REFERENCES source_account(id) ON DELETE CASCADE,
    source_conversation_id TEXT NOT NULL,
    conversation_type TEXT NOT NULL,
    title TEXT,
    last_message_at TEXT,
    sync_state TEXT NOT NULL DEFAULT 'pending',
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    UNIQUE (account_id, source_conversation_id)
);

CREATE TABLE IF NOT EXISTS message (
    id TEXT PRIMARY KEY NOT NULL,
    conversation_id TEXT NOT NULL REFERENCES conversation(id) ON DELETE CASCADE,
    source_message_id TEXT NOT NULL,
    sender_contact_id TEXT REFERENCES contact(id) ON DELETE SET NULL,
    message_type TEXT NOT NULL,
    content_text TEXT,
    source_created_at TEXT NOT NULL,
    raw_metadata_json TEXT,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    UNIQUE (conversation_id, source_message_id)
);

CREATE INDEX IF NOT EXISTS idx_message_conversation_time
ON message (conversation_id, source_created_at);

CREATE TABLE IF NOT EXISTS sync_checkpoint (
    id TEXT PRIMARY KEY NOT NULL,
    account_id TEXT NOT NULL REFERENCES source_account(id) ON DELETE CASCADE,
    scope_type TEXT NOT NULL,
    source_scope_id TEXT NOT NULL,
    cursor TEXT,
    last_success_at TEXT,
    last_error TEXT,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    UNIQUE (account_id, scope_type, source_scope_id)
);

CREATE TABLE IF NOT EXISTS customer_fact (
    id TEXT PRIMARY KEY NOT NULL,
    contact_id TEXT NOT NULL REFERENCES contact(id) ON DELETE CASCADE,
    fact_key TEXT NOT NULL,
    fact_value TEXT NOT NULL,
    evidence_kind TEXT NOT NULL CHECK (evidence_kind IN ('explicit', 'observed', 'inferred')),
    confidence REAL NOT NULL CHECK (confidence >= 0 AND confidence <= 1),
    review_state TEXT NOT NULL DEFAULT 'unreviewed',
    lifecycle_state TEXT NOT NULL DEFAULT 'current',
    first_observed_at TEXT NOT NULL,
    last_confirmed_at TEXT,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS customer_fact_evidence (
    fact_id TEXT NOT NULL REFERENCES customer_fact(id) ON DELETE CASCADE,
    message_id TEXT NOT NULL REFERENCES message(id) ON DELETE CASCADE,
    evidence_role TEXT NOT NULL CHECK (evidence_role IN ('supports', 'contradicts', 'supersedes')),
    excerpt TEXT,
    PRIMARY KEY (fact_id, message_id, evidence_role)
);

CREATE TABLE IF NOT EXISTS followup_task (
    id TEXT PRIMARY KEY NOT NULL,
    contact_id TEXT NOT NULL REFERENCES contact(id) ON DELETE CASCADE,
    related_conversation_id TEXT REFERENCES conversation(id) ON DELETE SET NULL,
    title TEXT NOT NULL,
    rationale TEXT NOT NULL,
    suggested_action TEXT NOT NULL,
    due_at TEXT,
    status TEXT NOT NULL DEFAULT 'suggested',
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
