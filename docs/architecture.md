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
- Tauri 2 manages windows, tray integration, startup, shutdown, and platform integration. macOS Apple Silicon is the current development and hands-on acceptance platform; Windows x86_64 and macOS Intel x86_64 keep the same feature surface and independent build artifacts.
- React + TypeScript + Vite provides the UI.
- Rust owns application services and access to local data.
- UI code calls narrowly scoped Tauri commands; it does not access source databases directly.

### Desktop platform matrix

| Platform | Target | Feature status | Validation |
|---|---|---|---|
| macOS Apple Silicon | `aarch64-apple-darwin` | Native key capture implemented | Current development and hands-on acceptance platform |
| Windows 10/11 x64 | `x86_64-pc-windows-msvc` | Native key capture implemented; full core and outbound contract preserved | CI build passing; on-device acceptance pending a Windows machine |
| macOS Intel | `x86_64-apple-darwin` | Core, import path, and UI available; DTrace key-capture backend pending | CI build target; on-device acceptance pending |

All Rust dependencies must support the target matrix. Platform-specific behavior belongs behind explicit capability interfaces; the normalized core and MCP contract remain platform-neutral. Lack of on-device acceptance on Windows or macOS Intel is never a reason to stub or remove functionality from those builds. Release artifacts must be built for each target independently.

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
- a Tauri 2 host and React/Vite UI, with a Rust workspace (`wxflow-core`, `wxflow-mcp`, `wxflow-desktop`) and 30 versioned SQLite migrations;
- a wxflow-owned, read-only WeChat data engine: account/database discovery, WAL snapshots, bundled SQLCipher 4 read-only access, schema fingerprinting, bounded plain/Zstandard message decoding, media/resource indexes, and native key acquisition for macOS Apple Silicon and Windows x64;
- multi-account isolation, JSON Bundle v1 import, sync coordinator, and tracked customers/groups;
- user-defined custom analysis tasks exposed via `get_analysis_work_plan`, evidence-bound customer insight candidates, group insight candidates, summaries, follow-up tasks, and an immutable daily-report publication flow;
- an outbound plan/queue model supporting direct conversations only; on macOS, the selector-profile calibration/persistence, runtime PID binding, per-process UI lock, fail-closed `MacosWeChatTransport`, and dispatcher background worker are wired up, while sending itself remains gated on a verified outgoing-receipt path;
- a Streamable HTTP MCP endpoint bound to loopback on an OS-assigned port with a per-install bearer token;
- native CI workflows building desktop bundles for macOS Apple Silicon, macOS Intel, and Windows x64.

An on-device OCR execution layer now complements the inaccessible AX path: `wechat_ocr.swift` (Apple Vision + screencapture + CoreGraphics input), `wechat_ocr_driver.rs` (unique-match gating + receipt classification), `wechat_greeting.rs` (single guided greeting, dry-run by default), `human_pacing.rs` (hard-clamped daily/hourly/gap/cooldown guards), and `customer_engagement.rs` + migration 0031 (silence ranking, explicit user intent, greeting audit). Contact removal/blocking signals are derived from observed send notices ("friend verification" / "message rejected") and written to the greeting audit — there is no silent local-database inference.

Not implemented yet: a verified **automatic** outgoing-receipt path for the AX-based queue transport (that queue still stays fail-closed), group engagement plans, bulk messaging, and the macOS Intel DTrace key-acquisition backend. The OCR greeting path is intentionally limited to human-paced, explicitly-marked one-to-one greetings with pre-approved text. See `README.md` for the platform validation matrix and `docs/outbound-adapter-research.md` for the measured WeChat 4.2.2 macOS accessibility finding.

## 9. Implementation sequence

1. Establish Tauri 2 + React/Vite desktop shell and Rust core workspace.
2. Implement local configuration, service status, and SQLite migrations.
3. Confirm runtime/platform and source-adapter capability matrix.
4. Implement source adapter and incremental ingestion.
5. Implement local MCP discovery and read-only conversation tools.
6. Implement evidence-backed customer memory.
7. Implement follow-up tasks and message drafting.
8. Validate desktop packaging, startup, shutdown, backup, and recovery.
9. Deliver the platform-specific WeChat send transport with verifiable receipts, then enable the background worker and group targets only after on-device validation; keep sending decoupled from ingestion and customer memory.
