# wxflow architecture

## 1. Runtime shape

```text
Tauri 2 desktop host
  ├─ React + TypeScript UI
  └─ Rust application runtime
       ├─ Domain/core services
       ├─ SQLite repository
       ├─ Source adapter
       ├─ Ingestion and analysis jobs
       └─ Local MCP endpoint (127.0.0.1)
                    |
             Local AI client
```

The desktop application owns the lifecycle of local services. Launching the application starts the runtime. Hiding or closing the main window may leave the application running in tray mode; explicitly quitting the application shuts down its services cleanly.

The first implementation uses a single local application process wherever practical. MCP transport must not share protocol stdout with desktop logs. If a separate stdio MCP process is added later, it must be a dedicated process with clean stdio and an explicit lifecycle contract.

## 2. Technology and boundaries

### Desktop host
- Tauri 2 manages windows, tray integration, startup, shutdown, and platform integration. Required desktop targets are Windows x86_64 and macOS Intel x86_64; Apple Silicon-only binaries or APIs are not acceptable.
- React + TypeScript + Vite provides the UI.
- Rust owns application services and access to local data.
- UI code calls narrowly scoped Tauri commands; it does not access source databases directly.

### Required desktop platform matrix

| Platform | Required target | Validation |
|---|---|---|
| Windows 10/11 x64 | `x86_64-pc-windows-msvc` | Native Windows CI build and runtime smoke test |
| macOS Intel | `x86_64-apple-darwin` | Native Intel macOS CI build and runtime smoke test |

All Rust dependencies must support both targets. Platform-specific behavior belongs behind explicit capability interfaces; the normalized core and MCP contract remain platform-neutral. Do not assume that a Mac development machine means Apple Silicon. Release artifacts must be built for each target independently.

### Core
- Domain types and business rules are independent of Tauri UI code.
- Repositories isolate SQLite persistence.
- Tokio coordinates asynchronous synchronization and background jobs.
- SQLx and versioned migrations manage the local database.
- tracing provides diagnostics; message bodies and sensitive customer details are excluded from logs by default.

### Source adapter
- Abstracts the upstream WeChat data provider.
- Normalizes accounts, contacts, conversations, messages, timestamps, and attachments.
- Exposes capabilities explicitly; unsupported operations must not be advertised.
- Tracks source cursor/checkpoint for incremental synchronization.
- Records distinct provider observations when an existing message representation changes; exact page replays remain idempotent.
- Does not infer contact deletion from absence in a snapshot. Contact and message identities remain stable so profile evidence and historical sender links cannot silently disappear.
- Does not write to the upstream WeChat database.
- Every shipped adapter must declare and pass Windows x64 and macOS Intel x86_64 compatibility checks. If an upstream provider is unavailable on one platform, the adapter must report that platform as unsupported without breaking the desktop app or other adapters.
- The current upstream WeFlow README explicitly targets Windows 10/11 x64 and its license is CC BY-NC-SA 4.0. It is therefore an optional Windows-side provider only; wxflow must not make it a required runtime dependency or reuse its code without separate permission.
- macOS Intel requires an independent source route. A user-selected export/import provider can provide a bounded initial capability, but must be labelled import-only until live incremental sync is independently validated.

### Local MCP service
- Provides the interface between wxflow and local AI clients.
- Initial desktop-service direction: Streamable HTTP bound only to `127.0.0.1`.
- Use a per-install random local credential or equivalent request authorization; do not treat loopback binding alone as sufficient authorization.
- Do not expose the endpoint to LAN or public networks by default.
- Keep MCP protocol traffic separate from application logs.
- The exact MCP SDK and transport implementation will be selected when the service skeleton is implemented and tested.

## 3. Core modules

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

## 4. Customer lifecycle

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

## 5. Proactive engagement

Proactive engagement in the first release means proactive assistance to the operator, not autonomous messaging to the customer.

Examples:
- A customer asked for a quotation and no answer was recorded.
- A customer said they would decide after a specific date.
- A promised document or callback is still outstanding.
- A customer has raised the same concern more than once.
- A customer has returned after a long gap and the previous context should be recalled.

The system should provide the reason, supporting messages, suggested timing, and a draft. Sending is a later capability requiring a separately validated transport adapter, explicit permissions, a clear recipient preview, and an auditable send result.

## 6. Local data, security, and privacy

- The initial product is a single-user local application. No registration, cloud account, subscription, or online activation is required.
- Store source data and derived data locally by default.
- Make data directories and retention settings visible.
- Provide export, backup, restore, and retention controls. Hard deletion must be an explicit account-level retention operation that first accounts for linked messages, sender identities, and customer evidence; ordinary contact/message sync must never delete history.
- Bind MCP to loopback by default and authorize requests with a local credential.
- LAN access requires a deliberate opt-in, authentication, and a clear security warning.
- Do not expose message contents in logs by default.
- Do not send conversation data to a remote model provider unless the user explicitly configures and invokes that provider.
- Never infer unsupported capabilities from the existence of a database or UI feature.

## 7. Future commercial layer

Registration, license keys, subscriptions, cloud sync, and multi-device accounts are not part of the initial architecture or runtime dependency graph. If needed later, implement them as optional distribution/account services. Local data access and core features must not become unusable merely because a remote authorization service is unavailable.

## 8. Current implementation baseline

The repository currently has:
- a Tauri 2 host and React/Vite UI;
- a Rust workspace with `wxflow-core` and `wxflow-mcp`;
- SQLite initialization and a first migration for local metadata, source accounts, contacts, conversations, messages, sync checkpoints, customer facts/evidence, and follow-up tasks;
- a Streamable HTTP MCP endpoint bound to loopback on an OS-assigned port;
- a per-install bearer token stored in the application data directory;
- local SQLite synchronization primitives for accounts, contacts, conversations, and transactional message pages;
- read-only MCP tools for accounts, contacts, conversations, messages, and local message search.

The source-specific WeChat adapter, automatic synchronization orchestration, customer analysis, and evidence-backed profile tools are not implemented yet. Cross-platform CI is configured for Windows x64 and macOS Intel; passing both native jobs remains a release gate.

## 9. Implementation sequence

1. Establish Tauri 2 + React/Vite desktop shell and Rust core workspace.
2. Implement local configuration, service status, and SQLite migrations.
3. Confirm runtime/platform and source-adapter capability matrix.
4. Implement source adapter and incremental ingestion.
5. Implement local MCP discovery and read-only conversation tools.
6. Implement evidence-backed customer memory.
7. Implement follow-up tasks and message drafting.
8. Validate desktop packaging, startup, shutdown, backup, and recovery.
9. Research sending separately; do not couple it to ingestion or customer memory.
