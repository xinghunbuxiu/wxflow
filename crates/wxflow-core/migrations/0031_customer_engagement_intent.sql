-- User-controlled intent: which customers should be considered for greetings.
-- This is an explicit user decision, never inferred by AI, and never itself
-- authorizes sending. The send transport still requires a separate approved
-- plan plus a verifiable receipt.
CREATE TABLE customer_engagement_intent (
    contact_id TEXT PRIMARY KEY NOT NULL REFERENCES contact(id) ON DELETE CASCADE,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0,1)),
    note TEXT,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX idx_customer_engagement_intent_enabled
    ON customer_engagement_intent(enabled, updated_at DESC);

-- Greeting/rate-limit audit: one row per human-paced send attempt.
CREATE TABLE customer_greeting_attempt (
    id TEXT PRIMARY KEY NOT NULL,
    contact_id TEXT NOT NULL REFERENCES contact(id) ON DELETE CASCADE,
    account_id TEXT NOT NULL REFERENCES source_account(id) ON DELETE CASCADE,
    message_text TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('planned','sent','removed','blocked','unknown','skipped')),
    receipt_signal TEXT,
    reason TEXT,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX idx_customer_greeting_attempt_contact_time
    ON customer_greeting_attempt(contact_id, created_at DESC);

CREATE INDEX idx_customer_greeting_attempt_account_time
    ON customer_greeting_attempt(account_id, created_at DESC);
