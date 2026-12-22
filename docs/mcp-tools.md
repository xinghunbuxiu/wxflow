# wxflow MCP tool contract

MCP is the local AI-facing interface. Tool names and schemas should remain stable even if the underlying source adapter changes.

## General rules
- Read tools are safe and side-effect free.
- Write tools may only modify wxflow-owned derived data, never the upstream WeChat database.
- List/search tools support pagination with bounded page sizes.
- Message results include stable wxflow IDs and source IDs where available.
- Time filters use ISO 8601 timestamps with timezone offsets.
- Tool errors use stable error codes and actionable messages.
- Bind to `127.0.0.1` only by default; do not listen on LAN interfaces.
- Require a per-install local credential (or an equivalent OS-protected authorization mechanism) for MCP requests; loopback binding alone is not authorization.
- Do not require registration, a cloud account, online activation, or a license server.
- LAN access is deferred and, if ever added, requires explicit opt-in, authentication, and a clear security warning.

## Implemented baseline tools

- `get_service_status()`
- `get_analysis_task_config(account_id?)`
- `get_analysis_work_plan(account_id?)`
- `list_accounts(limit?)`

`get_analysis_work_plan` is the entry point for scheduled or user-requested analysis. It returns every enabled user-defined task, only the currently tracked customers or groups matching that task, the allowed outputs and a machine-readable execution contract. The contract requires message evidence and open-task deduplication, reserves report publication for the user, reserves WeChat execution for wxflow's local transport, and explicitly forbids the AI from approving or sending. `get_analysis_task_config` remains available for older clients and writing-rule discovery. Writing rules apply only to reply and engagement drafts; they cannot influence profile or group diagnoses. wxflow stores this configuration but does not run or schedule a model itself.

The current local read surface also exposes `list_contacts(account_id?, limit?)`, `list_conversations(account_id?, limit?)`, `list_messages(conversation_id, limit?)`, `list_message_resources(message_id, limit?)`, `search_messages(query, account_id?, limit?)`, and `get_contact_profile(contact_id)`. `list_message_resources` returns immutable attachment provenance and match status; it does not expose arbitrary file reads or open local paths. Analysis workflow tools include `get_customer_analysis_context`, `start_customer_analysis_run`, and `finish_customer_analysis_run`. The context tool returns a bounded chronological message window with pinned observation IDs, current customer facts, open candidates, and explicit evidence-only output rules; it does not call an AI model or persist conclusions. Start a run before analysis, attach its ID to every derived output, and finish it as completed/failed/cancelled. Customer-insight tools include `propose_customer_insight` and `propose_customer_insights` (1-30 candidates per call; all items are validated and committed in one transaction, so any invalid item rolls back the whole batch), `list_customer_insight_candidates`, `add_customer_insight_evidence` (append-only; pending/deferred only; 1-50 messages per call), and `list_customer_insight_candidate_history`. Candidate and group-insight review tools are intentionally not exposed through MCP; acceptance happens only when the user publishes the daily report. `get_customer_context` also returns the latest insight candidates with their source evidence. Every candidate requires at least one supporting message ID from the target contact's direct conversation in the same account; optional evidence can be marked `contradicting` or `context`, and all roles retain pinned message-observation evidence. Exact case-insensitive description/type matches in pending or deferred state are returned as duplicates instead of creating another candidate. Additional evidence can be appended without rewriting prior evidence; repeated candidate/message/role tuples are ignored; an existing message cannot be reclassified under another role, preserving immutable evidence semantics. Customer-memory tools include `get_customer_context`, `record_customer_fact`, `add_customer_fact_evidence`, `review_customer_fact`, `supersede_customer_fact`, `list_customer_fact_history`, `list_customer_event_history`, `list_followup_task_history`, `create_customer_event`, `update_customer_event`, `list_customer_events`, `create_followup_task`, `list_followup_tasks`, `update_followup_task`, `save_conversation_summary`, and `list_conversation_summaries`. Facts/events require messages authored by the target contact in the same account. Fact changes are audited, corrected values are retained, and superseded facts link to replacements; summaries are versioned; tasks never send messages. Providers that support incremental synchronization may persist a terminal opaque message high-watermark. Omitting account_id from list/search operations intentionally queries across all local accounts; every contact, conversation, message, and search result includes its local accountId so the caller can preserve account boundaries. `list_accounts` returns sourceType, sourceAccountId, syncState, lastSyncAt, and lastSyncError alongside the stable local account id. Message listing is newest-first and returns a unified timeline with sender display name, direction, message type, body, source timestamp, and persisted image/video/file/voice attachment associations, match status and provenance metadata. Attachment metadata does not open local files. Search is a bounded substring match.

`get_wechat_execution_workflow(account_id?, conversation_id?, tracked_only?, limit?)` returns the deterministic local page workflow plus exact targets for the connected AI. Direct targets use the imported public WeChat ID (`alias`) with `exact_wechat_id`; group targets use the complete conversation title with `exact_group_name`. Fuzzy fallback and automatic retry after an uncertain submission are forbidden. The AI may use this result when preparing an approval plan, but it cannot operate the WeChat UI or approve its own plan. `list_contacts` now exposes `sourceContactId` and `wechatId`; `list_conversations` exposes `sourceConversationId`, `wechatId`, and tracking state. An engagement-plan preview freezes the exact WeChat ID used for UI search so a later contact-profile change cannot silently retarget an approved item. Group targets are resolved for analysis and future execution, but the current engagement-plan schema remains direct-customer only.

## Planned initial tools

### Service and source
- `get_service_status()`
- `list_accounts()`
- `list_contacts(account_id, query?, cursor?, limit?)`
- `list_conversations(account_id, contact_id?, query?, since?, until?, cursor?, limit?)`

### Messages
- `get_messages(conversation_id, before?, after?, cursor?, limit?)`
- `search_messages(account_id, query, contact_id?, conversation_id?, since?, until?, cursor?, limit?)`

### Conversation understanding
- `summarize_conversation(conversation_id, since?, until?, refresh=false)`
- `analyze_conversation(conversation_id, focus?)`

Analysis separates explicit statements, events and commitments, unresolved questions, possible interpretations, confidence, and evidence references.

### External AI analysis workflow

1. Call `get_analysis_work_plan(account_id)` and iterate only its `jobs[].targets`. Never fall back to all contacts or conversations when a task has no targets.
2. For every task/target pair, call `start_customer_analysis_run(scope_type, scope_id, analysis_type, model_provider?, model_name?)`. Use the user task ID as `analysis_type`; direct-customer jobs use the returned `contactId`, while group jobs use `conversationId`.
3. Read context with that run ID: `get_customer_analysis_context(analysis_run_id, contact_id, conversation_id?, message_limit?)` or `get_group_analysis_context(analysis_run_id, conversation_id, message_limit?)`. Context reads re-check that the task is enabled and the target is still tracked.
4. Create only `allowedOutputs`. `propose_customer_insight(s)`, `propose_group_insights`, `create_followup_task`, every `create_engagement_plan.items[]`, and `save_conversation_summary` carry `analysis_run_id`. Insight, follow-up and engagement outputs also cite exact message IDs from the same target. Equivalent unfinished tasks are returned as existing instead of being inserted again.
5. Call `finish_customer_analysis_run` with `completed`, `failed`, or `cancelled`. A completed run is required before its results can enter a daily report.
6. After all jobs finish, call `save_daily_analysis_report` once with the complete report body and exact result IDs. The AI may replace its own draft before the user edits it, but cannot publish it, approve its own output, queue messages or send WeChat messages.
7. The user reviews and publishes the report as one unit in the desktop app. Only engagement tasks inside that immutable report snapshot enter `queued`; publication re-checks that every target is still tracked.

### Customer memory
- `list_customer_facts(contact_id, lifecycle_state?, evidence_kind?)`
- `review_customer_fact(fact_id, decision, corrected_value?)`

The AI client may propose facts. The tool validates referenced message IDs and records provenance. An inference must not be silently upgraded to an explicit statement.

### Follow-up
- `list_followup_tasks(contact_id?, status?, due_before?, cursor?, limit?)`
- `create_followup_task(contact_id, title, rationale, suggested_action, related_message_ids?, due_at?)`
- `update_followup_task(task_id, status?, due_at?, note?)`
- `draft_followup_message(contact_id, objective, tone?, context_message_ids?)`

Drafting returns text only. It does not send.

## Deferred tools

Do not expose these in the initial release:
- `send_message`
- `send_file`
- `delete_source_message`
- `modify_source_contact`

Any future sending capability must use a separately validated transport adapter with explicit recipient confirmation, preview, permission checks, idempotency, result verification, and an audit trail.


## Provider instance inventory

- `list_provider_instances`: lists local provider identity, platform, enabled
  flag, lifecycle state, timestamps, and sanitized last error. It deliberately
  omits `config_json`, credentials, and process details. This tool is
  informational only and cannot start, stop, enable, or disable providers.


Customer event and follow-up task changes are append-only: use `list_customer_event_history(event_id)` and `list_followup_task_history(task_id)` to inspect creation and subsequent status/scheduling changes.


## Desktop customer timeline

The desktop workspace exposes `list_local_conversations(account_id, limit?)` and `read_local_conversation_timeline(conversation_id, limit?)` through Tauri. The timeline is account-scoped and includes normalized message body, direction, sender, source timestamp, and immutable attachment metadata. Image attachments can be decoded into the app cache using the existing DAT decoder after the user discovers candidate UIN/account-name parameters; the source account media tree remains read-only. Voice resources remain visibly unresolved until a verified decoder is implemented. A user-triggered `open_local_wechat_attachment(account_root, relative_path)` canonicalizes the target under the selected account root, rejects traversal and symlink escapes, and delegates only a verified regular file to the operating system's default opener. It does not accept arbitrary absolute paths.


### Customer context evidence payload

`get_customer_context(contact_id)` includes the evidence attached to every returned customer fact and event. Each evidence item carries the local message ID, the pinned provider observation ID when available, evidence role (for facts), excerpt, source message content and source timestamp. A missing observation ID remains null; wxflow does not fabricate provenance for historical rows that could not be pinned exactly.


## Report-approved engagement plans

The workflow is plan-based, not one-confirmation-per-message:

1. The local AI client creates an engagement plan with one personalized draft per direct conversation, rationale and source-message evidence. One plan supports up to 5,000 recipients, with one draft per conversation.
2. The plan is persisted as pending approval and is included in the daily report snapshot. No message is sent and no item enters the outbound queue before the report is published.
3. The user reviews the daily report as one unit. Publishing it approves only the plans and recipients frozen in that snapshot; targets are checked again before anything is queued.
4. Daily/hourly limits and quiet hours are persisted with the approval. When quiet hours are set, `quiet_hours_timezone` is required and must be a valid IANA timezone such as `Asia/Shanghai` or `Asia/Tokyo`. The queue dispatcher enforces them at execution time; the background worker is not yet enabled.
5. Every item has a unique idempotency key and immutable evidence links. Delivery attempts and provider receipts must be audited; timeouts must be reconciled before retry.
6. list_engagement_plans, list_engagement_notifications and mark_engagement_notification_read expose state.

MCP tools include `create_engagement_plan`, `get_engagement_plan_preview`, `list_engagement_plans`, `list_engagement_notifications` and `mark_engagement_notification_read`. Approval and publication are deliberately absent from the AI-facing MCP client. Recipient identity, draft text, schedule, analysis-run provenance and evidence are immutable after creation. The desktop app can notify the user when the complete daily report is ready for review.

Important boundary: these changes add durable plans, batch approval, in-app notifications and an outbound queue model. They do not claim that a WeChat provider can send messages yet. Delivery remains disabled until a separately validated, platform-compatible adapter can send through the user's logged-in client and return a verifiable provider receipt. An approved queue must never be reported as sent.


## Outbound transport and delivery guarantees

The core now defines an explicit `OutboundMessageTransport` contract and registry. A transport is eligible for automatic sending only when it declares current-platform support, verifies the active account and exact recipient immediately before submission, supports idempotency, and returns a provider-verifiable receipt. The registry has no default transport; an unregistered or incomplete adapter fails closed.

The delivery schema now has recoverable worker lease fields and an append-only `engagement_delivery_event` audit log. Delivery events distinguish a verified receipt from a definite failure and an unknown outcome. Unknown outcomes require reconciliation and must not be blindly retried. These are execution foundations only: no WeChat platform transport is registered yet, so approved queue items are not sent.


Desktop engagement controls now expose plan pause, resume and cancel operations. A plan can be paused while retaining its queued items, resumed only from paused state, or cancelled while all not-yet-started items are moved to cancelled. Every operation is transactional, recorded in plan history, and emits a local notification.

The desktop preview supports pagination (20 items per page) and recipient-name/remark filtering. Each page includes aggregate counts for the full filtered result set: pending approval, queued, sent, scheduled and evidence coverage. Approval remains plan-wide and applies to the immutable full plan, not merely the visible page. The preview can therefore be reviewed by strategy and aggregate risk first, with individual recipients searchable when needed.
