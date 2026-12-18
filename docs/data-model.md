# wxflow local data model

The implementation target is local SQLite, managed through SQLx and versioned migrations. Keep the first schema small and migration-driven; do not introduce a remote database dependency.

## Source records

### source_account
Represents an account exposed by a connected data source.
- id: internal stable ID
- source_type: adapter identifier
- source_account_id: upstream account identifier
- display_name
- status
- created_at, updated_at

Unique key: (source_type, source_account_id).

### contact
Represents a person or group identity in the source.
- id
- account_id
- source_contact_id
- display_name
- alias / remark where available
- contact_type
- first_seen_at, last_seen_at
- created_at, updated_at

Unique key: (account_id, source_contact_id).

### conversation
Represents a source conversation.
- id
- account_id
- source_conversation_id
- conversation_type
- title
- last_message_at
- sync_state
- created_at, updated_at

Unique key: (account_id, source_conversation_id).

### conversation_participant
Maps contacts to conversations.
- conversation_id
- contact_id
- participant_role

Unique key: (conversation_id, contact_id).

### message
Stores normalized source messages.
- id
- conversation_id
- source_message_id
- sender_contact_id (nullable for system/unknown senders)
- message_type
- content_text (nullable)
- source_created_at
- content_hash (for integrity/dedup diagnostics, not sole identity)
- raw_metadata_json (only normalized, non-secret source metadata)
- created_at

Unique key: (conversation_id, source_message_id).

Message content should preserve source text. Any cleaned/transcribed/OCR representation belongs in a separate derived artifact linked to the message, never overwriting the source value.

### message_observation
Append-only record of each distinct provider representation observed for a stable message.
- message_id
- observed_at (local observation time)
- source_created_at (provider timestamp, retained as supplied)
- sender_source_contact_id (provider identity, even if the contact snapshot is currently absent)
- content_text
- raw_metadata_json

Exact replays are idempotent. A changed body or source metadata creates another observation; the normalized message row remains the current view. A source timestamp change does not rewrite the original message timestamp.

Contacts missing from a provider snapshot are not deleted: snapshot completeness and explicit deletion semantics must be declared before absence can mean removal. Hard deletion of contacts and messages is blocked because sender attribution and customer evidence depend on their stable identities. Archive the source account to pause synchronization while retaining its history.

## Derived understanding

### analysis_run
Tracks an analysis job and its model/configuration.
- id
- scope_type (conversation, contact, account)
- scope_id
- analysis_type
- status
- model_provider / model_name (nullable)
- started_at, completed_at
- error_summary (redacted)

### conversation_summary
Stores versioned summaries.
- id
- conversation_id
- summary_text
- time_range_start, time_range_end
- source_message_count
- analysis_run_id
- created_at

A summary is a derived view. Recompute or supersede it when new messages arrive; retain prior versions for audit/debugging.

### customer_fact
Stores a single claim or preference about a contact.
- id
- contact_id
- fact_key
- fact_value
- evidence_kind (explicit, observed, inferred)
- confidence
- review_state (unreviewed, confirmed, corrected, rejected)
- lifecycle_state (current, superseded, disputed, withdrawn)
- first_observed_at, last_confirmed_at
- created_at, updated_at

### customer_fact_evidence
Links a fact to the exact source messages that support or contradict it.
- fact_id
- message_id
- evidence_role (supports, contradicts, supersedes); contradicting evidence moves a current fact to disputed and appends fact history
- excerpt (optional, bounded)
- message_observation_id (nullable FK to the exact provider representation used when the evidence was recorded)

Unique key: (fact_id, message_id, evidence_role). Evidence is immutable and cannot be updated or deleted. New contradictory or supporting material is appended as a separate evidence record. When an observation exists, evidence pins that exact observation; legacy rows without an unambiguous matching observation remain unpinned rather than guessing.

### customer_insight_candidate
Stores a reviewable hypothesis extracted from one or more source messages. Candidate types are need, purchase_intent, budget, objection, commitment, and followup. A candidate is not a customer fact, event, or task; acceptance records a human review decision only.
- id, contact_id, optional conversation_id and analysis_run_id
- candidate_type, description, confidence
- review_status (pending, accepted, rejected, deferred)
- created_at, reviewed_at

### customer_insight_candidate_evidence
Pins each candidate to source messages and, when available, the exact provider observation. Evidence is append-only and records supporting, contradicting, or contextual role.

### customer_insight_candidate_history
Append-only creation and review-decision history, including prior/new status and optional reviewer note.

### customer_event
Stores dated relationship events and commitments, for example requested a quote, asked for a callback, objection raised, or purchase completed.
- id
- contact_id
- event_type
- description
- occurred_at
- status
- analysis_run_id
- created_at

### customer_event_evidence
Links events to supporting source messages and, when available, the exact provider observation used.
- event_id
- message_id
- message_observation_id (nullable FK)
- excerpt

Customer facts and events are retained as history: withdraw/supersede facts or change event status instead of hard-deleting them. Fact/event evidence and their history tables are append-only.

### followup_task
Tracks an action for the operator.
- id
- contact_id
- related_conversation_id (nullable)
- related_event_id (nullable)
- title
- rationale
- suggested_action
- due_at (nullable)
- status (suggested, planned, snoozed, completed, dismissed)
- created_at, updated_at

## Sync control

### sync_checkpoint
Stores incremental synchronization progress per source scope.
- id
- account_id
- scope_type
- source_scope_id
- cursor (nullable)
- last_success_at
- last_error (redacted)
- updated_at

### source_sync_job
Tracks backfill and incremental sync jobs.
- id
- account_id
- job_type
- status
- started_at, completed_at
- records_read, records_written
- error_summary (redacted)

## Important invariants

1. Source message identity is scoped to its source conversation/account.
2. Re-importing the same source message must be idempotent.
3. Derived summaries, facts, events, tasks, and insight candidates must retain provenance. Candidates are hypotheses and never auto-promote to facts/events/tasks.
4. A fact update must not erase previous evidence or prior values; evidence pins the source observation when available.
5. Inferred facts remain distinguishable from explicit statements.
6. Customer lifecycle status is derived from events and tasks, not a destructive field on the contact row.
7. Group conversations must not accidentally become individual customer profiles.


### Customer activity history
- `customer_event_history` records event creation and each status transition.
- `followup_task_history` records task creation and each status or due-date change.
- Both histories are append-only through the customer storage API and retain timestamps and prior/new values.


### Source account retention
- `source_account.archived_at` marks a reversible archive state.
- Archiving pauses synchronization but retains all local account-scoped records and customer history.
- Restore clears the archive marker and allows synchronization to resume.
