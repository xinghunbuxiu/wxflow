-- Keep every AI-created action tied to the analysis run and immutable message
-- evidence that authorized it. Existing user-created rows remain valid with a
-- NULL run id; MCP-created rows always provide one.
ALTER TABLE followup_task
ADD COLUMN analysis_run_id TEXT REFERENCES analysis_run(id) ON DELETE SET NULL;

CREATE INDEX idx_followup_task_analysis_run
ON followup_task(analysis_run_id);

CREATE TABLE followup_task_evidence (
    task_id TEXT NOT NULL REFERENCES followup_task(id) ON DELETE RESTRICT,
    message_id TEXT NOT NULL REFERENCES message(id) ON DELETE RESTRICT,
    PRIMARY KEY(task_id, message_id)
);

CREATE INDEX idx_followup_task_evidence_message
ON followup_task_evidence(message_id);

CREATE TRIGGER prevent_followup_task_evidence_update
BEFORE UPDATE ON followup_task_evidence
BEGIN SELECT RAISE(ABORT, 'follow-up task evidence is immutable'); END;

CREATE TRIGGER prevent_followup_task_evidence_delete
BEFORE DELETE ON followup_task_evidence
BEGIN SELECT RAISE(ABORT, 'follow-up task evidence is retained'); END;

ALTER TABLE engagement_plan_item
ADD COLUMN analysis_run_id TEXT REFERENCES analysis_run(id) ON DELETE SET NULL;

CREATE INDEX idx_engagement_item_analysis_run
ON engagement_plan_item(analysis_run_id);
