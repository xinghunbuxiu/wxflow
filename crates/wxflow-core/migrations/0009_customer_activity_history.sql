-- Preserve the full status and scheduling history of customer events and follow-up tasks.
CREATE TABLE customer_event_history (
    id TEXT PRIMARY KEY NOT NULL,
    event_id TEXT NOT NULL REFERENCES customer_event(id) ON DELETE CASCADE,
    action TEXT NOT NULL CHECK (action IN ('created', 'status_changed')),
    previous_status TEXT CHECK (previous_status IS NULL OR previous_status IN ('open', 'resolved', 'cancelled')),
    new_status TEXT NOT NULL CHECK (new_status IN ('open', 'resolved', 'cancelled')),
    note TEXT,
    changed_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX idx_customer_event_history_event
    ON customer_event_history (event_id, changed_at DESC);

CREATE TABLE followup_task_history (
    id TEXT PRIMARY KEY NOT NULL,
    task_id TEXT NOT NULL REFERENCES followup_task(id) ON DELETE CASCADE,
    action TEXT NOT NULL CHECK (action IN ('created', 'updated')),
    previous_status TEXT CHECK (previous_status IS NULL OR previous_status IN ('suggested', 'planned', 'snoozed', 'completed', 'dismissed')),
    new_status TEXT NOT NULL CHECK (new_status IN ('suggested', 'planned', 'snoozed', 'completed', 'dismissed')),
    previous_due_at TEXT,
    new_due_at TEXT,
    note TEXT,
    changed_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX idx_followup_task_history_task
    ON followup_task_history (task_id, changed_at DESC);

-- Seed a baseline record for rows that predate this migration.
INSERT INTO customer_event_history
    (id,event_id,action,previous_status,new_status,note,changed_at)
SELECT lower(hex(randomblob(16))),id,'created',NULL,status,'Baseline captured during history migration',created_at
FROM customer_event;

INSERT INTO followup_task_history
    (id,task_id,action,previous_status,new_status,previous_due_at,new_due_at,note,changed_at)
SELECT lower(hex(randomblob(16))),id,'created',NULL,status,NULL,due_at,
       'Baseline captured during history migration',created_at
FROM followup_task;
