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

The desktop shell can be cross-platform, but each WeChat source adapter has its own verified platform support. A cross-platform shell does not imply that every upstream WeChat integration works on every operating system.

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

The repository contains initial product and architecture contracts plus the desktop/core project skeleton. The skeleton is not yet a complete WeChat integration or a production-ready MCP implementation. Build and platform validation must be performed in a development environment.
