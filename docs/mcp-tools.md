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
- `list_accounts(limit?)`

The current local read surface also exposes `list_contacts(account_id?, limit?)`, `list_conversations(account_id?, limit?)`, `list_messages(conversation_id, limit?)`, `list_message_resources(message_id, limit?)`, `search_messages(query, account_id?, limit?)`, and `get_contact_profile(contact_id)`. `list_message_resources` returns immutable attachment provenance and match status; it does not expose arbitrary file reads or open local paths. Analysis workflow tools include `get_customer_analysis_context`, `start_customer_analysis_run`, and `finish_customer_analysis_run`. The context tool returns a bounded chronological message window with pinned observation IDs, current customer facts, open candidates, and explicit evidence-only output rules; it does not call an AI model or persist conclusions. Start a run before analysis, attach its ID to proposed candidates, and finish it as completed/failed/cancelled. Customer-insight tools include `propose_customer_insight` and `propose_customer_insights` (1-30 candidates per call; all items are validated and committed in one transaction, so any invalid item rolls back the whole batch), `list_customer_insight_candidates`, `review_customer_insight_candidate`, `add_customer_insight_evidence` (append-only; pending/deferred only; 1-50 messages per call), and `list_customer_insight_candidate_history`. `get_customer_context` also returns the latest insight candidates with their source evidence. Every candidate requires at least one supporting message ID from the target contact's direct conversation in the same account; optional evidence can be marked `contradicting` or `context`, and all roles retain pinned message-observation evidence. Exact case-insensitive description/type matches in pending or deferred state are returned as duplicates instead of creating another candidate. Additional evidence can be appended without rewriting prior evidence; repeated candidate/message/role tuples are ignored; an existing message cannot be reclassified under another role, preserving immutable evidence semantics. Candidates remain separate from confirmed facts/events/tasks even after acceptance. Candidate review decisions are audited. Customer-memory tools include `get_customer_context`, `record_customer_fact`, `add_customer_fact_evidence`, `review_customer_fact`, `supersede_customer_fact`, `list_customer_fact_history`, `list_customer_event_history`, `list_followup_task_history`, `create_customer_event`, `update_customer_event`, `list_customer_events`, `create_followup_task`, `list_followup_tasks`, `update_followup_task`, `save_conversation_summary`, and `list_conversation_summaries`. Facts/events require messages authored by the target contact in the same account. Fact changes are audited, corrected values are retained, and superseded facts link to replacements; summaries are versioned; tasks never send messages. Providers that support incremental synchronization may persist a terminal opaque message high-watermark. Omitting account_id from list/search operations intentionally queries across all local accounts; every contact, conversation, message, and search result includes its local accountId so the caller can preserve account boundaries. `list_accounts` returns sourceType, sourceAccountId, syncState, lastSyncAt, and lastSyncError alongside the stable local account id. Message listing is newest-first and returns a unified timeline with sender display name, direction, message type, body, source timestamp, and persisted image/video/file/voice attachment associations, match status and provenance metadata. Attachment metadata does not open local files. Search is a bounded substring match. All tools are read-only and query only records already persisted in local SQLite.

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

### Customer understanding workflow

1. Call `get_customer_analysis_context(contact_id, conversation_id?, message_limit?)` to retrieve up to 200 recent messages from the contact's direct conversation in chronological order. Each message includes its stable ID and latest pinned observation ID.
2. Call `start_customer_analysis_run(scope_type, scope_id, analysis_type, model_provider?, model_name?)` and retain the returned `analysis_run_id`.
3. The local AI client analyzes only the supplied messages. Each insight must cite exact message IDs; uncertain conclusions remain candidates, not facts.
4. Call `propose_customer_insights` with 1-30 supported candidates per request (or `propose_customer_insight` for one), passing the run ID, supporting `evidence_message_ids`, and optional `contradicting_evidence_message_ids` / `context_evidence_message_ids`. Keep evidence roles distinct: contradicting evidence qualifies or challenges the hypothesis; context evidence is relevant but not direct support. Exact pending/deferred duplicates are not inserted again. For later discoveries, append evidence with `add_customer_insight_evidence`; do not rewrite or delete the original evidence chain. Then call `finish_customer_analysis_run` with the terminal status.
5. A human reviews candidates separately. Acceptance does not automatically create facts, events, or follow-up tasks.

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


## Human-approved engagement plans

The workflow is plan-based, not one-confirmation-per-message:

1. The local AI client creates an engagement plan with one personalized draft per direct conversation, rationale and source-message evidence. One plan supports up to 5,000 recipients, with one draft per conversation.
2. The plan is persisted as pending approval and creates an in-app notification. No message is sent and no item enters the outbound queue before approval.
3. The user reviews the exact recipient/draft preview, objective, evidence, rate limits and quiet hours. A single approval applies only to that exact plan. Rejection cancels all items.
4. Daily/hourly limits and quiet hours are persisted with the approval. When quiet hours are set, `quiet_hours_timezone` is required and must be a valid IANA timezone such as `Asia/Shanghai` or `Asia/Tokyo`. The queue dispatcher enforces them at execution time; the background worker is not yet enabled.
5. Every item has a unique idempotency key and immutable evidence links. Delivery attempts and provider receipts must be audited; timeouts must be reconciled before retry.
6. list_engagement_plans, list_engagement_notifications and mark_engagement_notification_read expose state.

MCP tools added: create_engagement_plan, get_engagement_plan_preview, list_engagement_plans, list_engagement_notifications and mark_engagement_notification_read. Batch approval is deliberately exposed only through the desktop UI, not to the AI-facing MCP client, so an AI cannot approve its own sending plan. The complete preview is available through MCP before approval; the desktop approval panel shows 20 recipients per page, with pagination and recipient search across the complete batch. Recipient identity, draft text, schedule and evidence are immutable after plan creation. The desktop app polls for new alerts and can raise native OS notifications after notification permission is granted; unread alerts remain in the local inbox.

Important boundary: these changes add durable plans, batch approval, in-app notifications and an outbound queue model. They do not claim that a WeChat provider can send messages yet. Delivery remains disabled until a separately validated, platform-compatible adapter can send through the user's logged-in client and return a verifiable provider receipt. An approved queue must never be reported as sent.


## Outbound transport and delivery guarantees

The core now defines an explicit `OutboundMessageTransport` contract and registry. A transport is eligible for automatic sending only when it declares current-platform support, verifies the active account and exact recipient immediately before submission, supports idempotency, and returns a provider-verifiable receipt. The registry has no default transport; an unregistered or incomplete adapter fails closed.

The delivery schema now has recoverable worker lease fields and an append-only `engagement_delivery_event` audit log. Delivery events distinguish a verified receipt from a definite failure and an unknown outcome. Unknown outcomes require reconciliation and must not be blindly retried. These are execution foundations only: no WeChat platform transport is registered yet, so approved queue items are not sent.


Desktop engagement controls now expose plan pause, resume and cancel operations. A plan can be paused while retaining its queued items, resumed only from paused state, or cancelled while all not-yet-started items are moved to cancelled. Every operation is transactional, recorded in plan history, and emits a local notification.

The desktop preview supports pagination (20 items per page) and recipient-name/remark filtering. Each page includes aggregate counts for the full filtered result set: pending approval, queued, sent, scheduled and evidence coverage. Approval remains plan-wide and applies to the immutable full plan, not merely the visible page. The preview can therefore be reviewed by strategy and aggregate risk first, with individual recipients searchable when needed.
