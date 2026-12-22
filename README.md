# wxflow

wxflow is a local-first desktop assistant for WeChat conversations. The desktop application owns the local runtime and exposes a loopback-only MCP service so a local AI client can organize, explain, search, and analyze conversation history.

The first milestone is a single-user, local installation. It does not require registration, a cloud account, subscription, or remote license validation. Message sending is intentionally out of scope.

## Product goals

- Start the local runtime with the desktop application.
- Connect to a supported WeChat data source through an isolated adapter.
- Expose conversation, contact, message, and analysis capabilities through local MCP.
- Maintain durable, source-traceable customer profiles that evolve as new messages arrive.
- Identify customer needs, preferences, intent, commitments, and follow-up opportunities.
- Help prepare contextual, personalized follow-up messages. Sending is a later, separately designed capability.

## Initial scope

1. Tauri 2 desktop host with React, TypeScript, and Vite.
2. Rust application core and local service lifecycle.
3. SQLite storage with versioned migrations.
4. WeChat data-source adapter boundary and incremental synchronization.
5. Local MCP interface, bound to `127.0.0.1` by default.
6. Conversation summaries and evidence-backed customer memory.
7. Follow-up task suggestions and draft generation.

## Local-first policy

- No registration or login is required for the initial release.
- No cloud account, remote authorization server, or subscription check is required.
- Conversation data, customer memory, and task data are stored on the user's device by default.
- The local MCP endpoint is not exposed to the LAN by default.
- Backups and exports remain under the user's control.
- Any future remote sync or network access must be explicit and opt-in.

## Non-goals for the first milestone

- Sending messages or modifying WeChat conversations in this milestone. The outbound plan/queue schema, dispatcher worker and a fail-closed macOS transport are wired up, but sending stays gated until a verified outgoing-receipt path exists; queued items are never reported as sent.
- Writing directly to WeChat's internal databases.
- Cloud-hosted storage or mandatory telemetry.
- Registration, licensing, subscriptions, or online activation.
- Unverified real-time event or notification assumptions.
- Treating model-generated inferences as confirmed customer facts.
- Inferring contact deletion or blocking from a missing provider snapshot. Relationship signals require positive evidence.

## Technology direction

- Desktop shell: Tauri 2
- UI: React + TypeScript + Vite
- Core runtime: Rust
- Local database: SQLite, accessed through SQLx
- Async runtime: Tokio
- Diagnostics: tracing
- MCP: local transport, with loopback-only Streamable HTTP as the initial desktop-service direction

Architecture targets are Windows 10/11 x64, macOS Intel x86_64, and macOS Apple Silicon. macOS Apple Silicon is the current development and hands-on acceptance platform. Windows x64 and macOS Intel keep the same feature surface and build compatibility; their on-device acceptance is pending access to those machines, not a reason to omit or stub functionality. Platform-specific differences are isolated behind capability interfaces and reported explicitly when unsupported.

## Design principles

- Local-first and offline-capable after installation.
- Read/write separation: source ingestion is separate from wxflow's own derived data.
- Provenance: every extracted fact or event links back to source messages and timestamps.
- Incremental learning: new conversations update existing customer memory without erasing history.
- Human control: follow-up suggestions and message drafts do not send themselves.
- Adapter isolation: the product must not depend on one undocumented WeChat implementation.

## Future commercial options

Licensing, registration, subscriptions, cloud sync, and multi-device features are deliberately deferred. If commercial distribution becomes necessary, these can be added as optional product layers without making the local data engine dependent on a remote service.

## Project status

The end-to-end read-and-analyze workflow is implemented:

1. **Organize**: wxflow-owned, read-only WeChat data engine — account/database discovery, WAL snapshots, bundled SQLCipher 4 read-only access, schema fingerprinting, bounded plain/Zstandard message decoding, media/resource indexes, and JSON Bundle v1 import. Multi-account SQLite isolation with independent sync state and errors (30 versioned migrations).
2. **Select tracking targets**: per-account tracked customers and tracked groups, managed from the desktop workspace.
3. **Define analysis tasks**: user-defined custom analysis tasks (target type, allowed outputs, time window, schedule) exposed through `get_analysis_work_plan` as a machine-readable execution contract.
4. **Analyze with an external local AI**: wxflow stores the data and enforces the contract; it does not host or schedule a model itself. Analysis runs produce evidence-bound customer insight candidates, group insight candidates, summaries, and follow-up tasks. A daily report draft is assembled from completed runs.
5. **Review and publish**: the user confirms the daily report as one immutable unit. Publication freezes the approved snapshot and moves engagement tasks into the local outbound queue.

Outbound scope today: engagement plans and drafts are supported for **direct conversations only** (`engagement_plan_supported` is false for groups). On macOS, the calibrated selector profile, runtime PID binding, per-process UI lock, fail-closed `MacosWeChatTransport`, and the dispatcher background worker are wired up; `preflight_wechat_send` and selector calibration commands are exposed to the desktop. Sending via the AX selector path still fails closed: on the tested WeChat 4.2.2 macOS build the main window's accessibility tree exposes only the standard close/full-screen/minimize buttons, so none of the seven required stable controls can be calibrated and no verifiable outgoing-receipt path exists. The transport therefore declares receipt/identity verification unavailable, `automaticSendReady` stays false, and the worker never claims a queued item. Group messaging is not implemented.

### OCR execution layer and guided greetings (macOS)

Because WeChat 4.x does not expose its input controls through Accessibility, an **on-device OCR execution layer** was added as an alternative path for low-volume, one-to-one greetings:

- `src-tauri/helpers/wechat_ocr.swift` (compiled to `wechat_ocr`): a local-only driver built on Apple Vision (`zh-Hans`+`en`) plus `screencapture` and CoreGraphics input synthesis. It exposes `inspect`, `capture`, `locate`, `activate`, `click`, `type` and `key`, and returns word boxes in logical-point coordinates (Retina scale is normalized). No cloud OCR, no network.
- `wechat_ocr_driver.rs`: wraps the helper, requires exact/unique text matches before any click, and classifies post-send system notices into `delivered` / `removed` / `blocked` / `unknown`. The "friend verification" and "message rejected" notices are recorded as relationship signals — this is how contact removal/blocking detection is implemented, derived only from an actual observed send outcome.
- `wechat_greeting.rs`: `greet_once` performs one guided greeting with a strict chain (activate → OCR-locate and click the top-left 搜索 box → type the exact WeChat ID → unique result → header verification → composer verification → single Return → receipt classification). It never relies on a Cmd+F shortcut because WeChat 4.x does not reliably expose one; the search box must be a unique "搜索" label in the top-left screen region. Any ambiguity aborts with no send. `dry_run=true` stops before submission. Default call path is dry-run; a real send requires an explicit opt-in plus a UI confirmation.
- `human_pacing.rs` (core): hard-clamped guards — 30/day default (50 hard cap), 8/hour default (12 cap), 5–30s random gaps, active hours only, per-contact cooldown. It is a decision guard, never a scheduler.
- `customer_engagement.rs` + migration 0031: read-only silence ranking (days since last outgoing message, derived from `message.source_created_at`), an explicit user "want to interact" intent flag, a greeting-attempt audit table, and per-contact cooldown lookups. AI never marks intent; only the user does.

The desktop "策略审核" page exposes a silence-analysis panel (refresh ranked customers, set intent, preview/send a greeting) and an OCR execution probe. This path is **deliberately limited to human-paced greetings to a small set of explicitly marked contacts** — it is not a bulk-message engine. All greetings still require a pre-approved text and a human-paced decision; uncertain receipts are quarantined for manual reconciliation and never auto-retried.

Packaging note: `tauri.conf.json` bundles `helpers/*` as resources, but the release-time helper path resolution and the exact WeChat 4.x search shortcut still need on-device acceptance before enabling real sends in a distributed build. Development on macOS Apple Silicon resolves the helper from the source tree.

The desktop shell is Tauri 2 + React/Vite, with a loopback-only MCP Streamable HTTP endpoint and a per-install bearer token stored in the application data directory. wxflow requires no WeFlow CLI or third-party bridge at runtime. Native CI workflows build desktop bundles for macOS Apple Silicon, macOS Intel x86_64, and Windows x64.

### Platform validation status

| Platform | Data/key acquisition | Validation |
|---|---|---|
| macOS Apple Silicon (arm64) | Implemented: temporary clone with `get-task-allow`, software breakpoint capture of the pre-KDF passphrase, per-database key verification; original WeChat.app and SIP untouched. Outbound selector/dispatcher chain wired up but send gated (see below) | Current development and hands-on acceptance platform; WeChat 4.2.2 AX tree measured 2026-12-22 |
| Windows x64 | Implemented: read-only WCDB config candidate scan from the logged-in official WeChat process, validated against local encrypted databases | Feature-complete in code and CI-built; on-device acceptance pending a Windows machine |
| macOS Intel (x86_64) | Not implemented: DTrace/CommonCrypto key-acquisition backend is pending; core engine and import path remain available | Architecture-compatibility and CI-build target; live key capture pending |

## Development

Prerequisites: Rust stable, Node.js 22+, and the platform prerequisites documented by Tauri 2.

```bash
npm install
npm run tauri dev
```

The app creates its data directory using the operating system's application-data location. It stores `wxflow.sqlite3` and `mcp.token` there. The MCP server binds to an OS-assigned port on `127.0.0.1`; the desktop UI displays its endpoint and token. The token file is restricted to owner read/write permissions on Unix systems.
