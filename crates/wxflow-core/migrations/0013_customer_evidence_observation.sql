-- Pin customer facts and events to the exact provider observation used as evidence.
ALTER TABLE customer_fact_evidence
    ADD COLUMN message_observation_id TEXT REFERENCES message_observation(id) ON DELETE RESTRICT;

ALTER TABLE customer_event_evidence
    ADD COLUMN message_observation_id TEXT REFERENCES message_observation(id) ON DELETE RESTRICT;

-- Existing evidence is pinned only when an observation exactly matches the
-- normalized message body. Ambiguous or unavailable historical versions stay NULL.
UPDATE customer_fact_evidence
SET message_observation_id = (
    SELECT o.id
    FROM message_observation o
    JOIN message m ON m.id = o.message_id
    WHERE o.message_id = customer_fact_evidence.message_id
      AND o.content_text IS m.content_text
    ORDER BY o.observed_at DESC, o.id DESC
    LIMIT 1
);

UPDATE customer_event_evidence
SET message_observation_id = (
    SELECT o.id
    FROM message_observation o
    JOIN message m ON m.id = o.message_id
    WHERE o.message_id = customer_event_evidence.message_id
      AND o.content_text IS m.content_text
    ORDER BY o.observed_at DESC, o.id DESC
    LIMIT 1
);

CREATE INDEX idx_customer_fact_evidence_observation
    ON customer_fact_evidence (message_observation_id);

CREATE INDEX idx_customer_event_evidence_observation
    ON customer_event_evidence (message_observation_id);

-- Customer facts/events and their provenance are append-only historical records.
CREATE TRIGGER prevent_customer_fact_hard_delete
BEFORE DELETE ON customer_fact
BEGIN
    SELECT RAISE(ABORT, 'customer facts are retained as historical records; withdraw or supersede instead');
END;

CREATE TRIGGER prevent_customer_event_hard_delete
BEFORE DELETE ON customer_event
BEGIN
    SELECT RAISE(ABORT, 'customer events are retained as historical records; change status instead');
END;

CREATE TRIGGER prevent_customer_fact_evidence_update
BEFORE UPDATE ON customer_fact_evidence
BEGIN
    SELECT RAISE(ABORT, 'customer fact evidence is immutable; append a new evidence record');
END;

CREATE TRIGGER prevent_customer_fact_evidence_delete
BEFORE DELETE ON customer_fact_evidence
BEGIN
    SELECT RAISE(ABORT, 'customer fact evidence is retained as provenance');
END;

CREATE TRIGGER prevent_customer_event_evidence_update
BEFORE UPDATE ON customer_event_evidence
BEGIN
    SELECT RAISE(ABORT, 'customer event evidence is immutable; append a new evidence record');
END;

CREATE TRIGGER prevent_customer_event_evidence_delete
BEFORE DELETE ON customer_event_evidence
BEGIN
    SELECT RAISE(ABORT, 'customer event evidence is retained as provenance');
END;

CREATE TRIGGER prevent_customer_fact_history_update
BEFORE UPDATE ON customer_fact_history
BEGIN
    SELECT RAISE(ABORT, 'customer fact history is append-only');
END;

CREATE TRIGGER prevent_customer_fact_history_delete
BEFORE DELETE ON customer_fact_history
BEGIN
    SELECT RAISE(ABORT, 'customer fact history is retained');
END;

CREATE TRIGGER prevent_customer_event_history_update
BEFORE UPDATE ON customer_event_history
BEGIN
    SELECT RAISE(ABORT, 'customer event history is append-only');
END;

CREATE TRIGGER prevent_customer_event_history_delete
BEFORE DELETE ON customer_event_history
BEGIN
    SELECT RAISE(ABORT, 'customer event history is retained');
END;

CREATE TRIGGER prevent_message_observation_update
BEFORE UPDATE ON message_observation
BEGIN
    SELECT RAISE(ABORT, 'provider message observations are immutable');
END;

CREATE TRIGGER prevent_message_observation_delete
BEFORE DELETE ON message_observation
BEGIN
    SELECT RAISE(ABORT, 'provider message observations are retained as provenance');
END;
