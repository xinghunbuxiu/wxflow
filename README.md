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

- Sending messages or modifying WeChat conversations.
- Writing directly to WeChat's internal databases.
- Cloud-hosted storage or mandatory telemetry.
- Registration, licensing, subscriptions, or online activation.
- Unverified real-time event or notification assumptions.
- Treating model-generated inferences as confirmed customer facts.

## Technology direction

- Desktop shell: Tauri 2
- UI: React + TypeScript + Vite
- Core runtime: Rust
- Local database: SQLite, accessed through SQLx
- Async runtime: Tokio
- Diagnostics: tracing
- MCP: local transport, with loopback-only Streamable HTTP as the initial desktop-service direction

Architecture targets are Windows 10/11 x64, macOS Intel x86_64, and macOS Apple Silicon. Initial hands-on development and acceptance focus on macOS Apple Silicon; Windows x64 and macOS Intel remain design-time compatibility targets until their validation phase.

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

The repository now contains:
- a Tauri 2 + React/Vite desktop shell;
- a Rust core with SQLite initialization and the first migration;
- a local MCP Streamable HTTP service with a per-install bearer token;
- Multi-account SQLite isolation: provider account identity, independent sync state/errors, and account-scoped contacts, conversations, messages, and checkpoints;
- a platform-neutral JSON Bundle v1 import path, sync coordinator, and desktop import panel;
- a wxflow-owned, read-only WeChat data engine: account/database discovery, WAL snapshots, SQLCipher 4 read-only opening, per-database key candidate validation, schema fingerprinting, and bounded message-row decoding;
- customer memory core for evidence-bound facts, audited corrections/supersession, dated events, versioned summaries, and follow-up task lifecycle;
- MCP tools for customer context, fact review/history, event tracking, summaries, and follow-up task management;
- read-only MCP tools for local accounts, contacts, conversations, messages, and message search, with explicit account identity and optional account filtering;
- startup/shutdown wiring and a basic runtime status screen;
- native CI matrix for Windows x64, macOS Intel x86_64, and Ubuntu validation, including desktop bundle builds.

The native wxflow-owned WeChat reader is under active development. Account/database discovery, WAL snapshots, bundled SQLCipher 4 read-only access, schema fingerprinting, and bounded plain/Zstandard message decoding are implemented. Platform-specific key acquisition and live WeChat database validation remain in progress. The desktop UI can inspect plaintext databases and preview messages; encrypted files require a matching temporary key candidate, which is never persisted. wxflow does not require WeFlow CLI or any third-party bridge at runtime. The initial development/test target is macOS Apple Silicon; Windows x64 and macOS Intel remain architecture-compatibility targets until their acceptance phase.

## Development

Prerequisites: Rust stable, Node.js 22+, and the platform prerequisites documented by Tauri 2.

```bash
npm install
npm run tauri dev
```

The app creates its data directory using the operating system's application-data location. It stores `wxflow.sqlite3` and `mcp.token` there. The MCP server binds to an OS-assigned port on `127.0.0.1`; the desktop UI displays its endpoint and token. The token file is restricted to owner read/write permissions on Unix systems.
