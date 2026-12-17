# wxflow architecture

## 1. Runtime shape

```text
WeChat desktop / supported data source
              |
       Source adapter
              |
      Ingestion pipeline
              |
      Local event store
        /           \
Conversation      Customer
   index           memory
        \           /
       Analysis and task engine
              |
          MCP server
              |
       Local AI client
```

The desktop application owns the lifecycle of the local services. Starting the application starts the local runtime; closing or quitting the application shuts it down cleanly, subject to an explicit background/tray mode.

## 2. Core modules

### Desktop host
- Application startup and shutdown.
- Tray/menu integration and service health.
- Local endpoint configuration and access control.
- Logs, diagnostics, and data-source connection status.

### Source adapter
- Abstracts the upstream WeChat data provider.
- Normalizes accounts, contacts, conversations, messages, timestamps, and attachments.
- Exposes capabilities explicitly; unsupported operations must not be advertised.
- Tracks source cursor/checkpoint for incremental synchronization.
- Does not write to the upstream WeChat database.

### Ingestion and normalization
- Converts source records into stable internal records.
- Deduplicates by source identity, not by message text alone.
- Preserves original identifiers, sender, conversation, timestamp, and source metadata.
- Supports backfill and incremental sync as separate jobs.

### Conversation engine
- Lists and searches conversations.
- Reads messages with pagination.
- Produces time-bounded summaries and topic/decision/event extraction.
- Maintains references from summaries to source messages.

### Customer memory
Customer memory is a continuously updated, evidence-backed profile, not a one-time generated paragraph.

Profile dimensions:
- Identity and relationship context (only what is explicitly available or confirmed).
- Needs, interests, and stated preferences.
- Product/service interest and purchase intent.
- Budget, timing, constraints, and decision factors.
- Communication preferences and interaction patterns.
- Questions, objections, promises, and pending commitments.
- Recent interaction state and relationship changes.

Each memory item should contain:
- subject/contact ID;
- normalized fact or event;
- evidence type: explicit statement, observed behavior, or model inference;
- confidence and review state;
- source message IDs and source timestamps;
- first observed and last confirmed timestamps;
- lifecycle state: current, superseded, disputed, or withdrawn.

A newer statement may supersede an older fact, but the old fact and its evidence remain auditable. Inferences must never be presented as direct customer statements.

### Follow-up engine
- Detects unanswered questions and outstanding promises.
- Suggests a next action and explains which conversation evidence supports it.
- Supports due dates, snooze, completion, and dismissal.
- Generates message drafts in the context of the relationship and recent conversation.
- Does not send messages in the initial milestone.

### MCP server
MCP is the contract between wxflow and local AI clients. Tools should be small, explicit, paginated, and auditable.

Initial tool groups:
- Discovery: `list_accounts`, `get_service_status`
- Contacts: `list_contacts`, `get_contact`, `get_contact_profile`
- Conversations: `list_conversations`, `get_messages`, `search_messages`
- Understanding: `summarize_conversation`, `analyze_conversation`
- Memory: `list_customer_facts`, `record_customer_fact`, `supersede_customer_fact`
- Follow-up: `list_followup_tasks`, `create_followup_task`, `complete_followup_task`
- Drafting: `draft_followup_message`

MCP tools that mutate wxflow's own memory or task store must identify the target contact and retain an audit record. No tool in the initial milestone sends a WeChat message.

## 3. Customer lifecycle

A customer lifecycle is not a rigid one-way funnel. A contact may move between states as new evidence appears.

Suggested operational states:
- New contact
- Conversation started
- Need identified
- Evaluating / considering
- Follow-up pending
- Active customer
- Existing customer / repeat opportunity
- Dormant
- At-risk
- Closed / no further contact

State transitions should be explainable from source events. The model may suggest a transition; the user can confirm or correct it.

## 4. Proactive engagement

Proactive engagement in the first release means proactive assistance to the operator, not autonomous messaging to the customer.

Examples:
- A customer asked for a quotation and no answer was recorded.
- A customer said they would decide after a specific date.
- A promised document or callback is still outstanding.
- A customer has raised the same concern more than once.
- A customer has returned after a long gap and the previous context should be recalled.

The system should provide the reason, supporting messages, suggested timing, and a draft. Sending is a later capability requiring a separately validated transport adapter, explicit permissions, a clear recipient preview, and an auditable send result.

## 5. Local data and privacy

- Store source data and derived data locally by default.
- Make data directories and retention settings visible.
- Provide export and deletion controls.
- Keep MCP bound to loopback by default; remote/LAN access requires explicit configuration and authentication.
- Do not expose message contents in logs by default.
- Never infer unsupported capabilities from the existence of a database or UI feature.

## 6. Implementation sequence

1. Confirm runtime/platform and source-adapter capability matrix.
2. Establish domain types and local database migrations.
3. Implement source adapter and incremental ingestion.
4. Implement MCP discovery and read-only conversation tools.
5. Implement evidence-backed customer memory.
6. Implement follow-up tasks and message drafting.
7. Validate desktop packaging, startup, shutdown, and recovery.
8. Research sending separately; do not couple it to ingestion or customer memory.
