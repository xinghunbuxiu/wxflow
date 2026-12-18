# WeFlow CLI provider

wxflow can read a locally running WeFlow CLI HTTP API through the native Rust adapter in wxflow-core. wxflow does not copy WeFlow's database-key extraction implementation; the WeFlow CLI remains a separately installed local provider.

## Local setup

1. Install a WeFlow CLI release that supports the current WeChat desktop version and the host architecture.
2. Configure one WeFlow profile for one WeChat account and verify it with the WeFlow database test command.
3. Start its command API on loopback only, for example:

   `weflow serve --api-only --no-browser --host 127.0.0.1 --port 18108 --api-token <local-token>`

4. Configure wxflow with the matching loopback endpoint, API token, provider instance ID and wxid.
5. Run a sync. Contacts and sessions are read as snapshots; message history is paginated and subsequent syncs use the opaque WeFlow message cursor.

For multiple WeChat accounts, use one WeFlow profile/server endpoint per account. Do not point two accounts at one active WeFlow profile. Keep each API bound to 127.0.0.1 or ::1; wxflow rejects non-loopback endpoints.

## Data handling

- wxflow uses read-only WeFlow API routes for accounts, contacts, sessions, messages and search.
- It does not call WeFlow export, key extraction, backup restore, or any write-capable route.
- wxflow never sends messages, adds contacts, deletes data or changes WeChat state.
- WeFlow message cursors remain opaque and are stored per local account and conversation.
- Message order is normalized to oldest-first for storage; the original WeFlow row fields and cursor are retained in raw metadata.

## Licensing and future distribution

WeFlow CLI is a separate upstream project. Its repository declares the CLI workspace under Unlicense but identifies its macOS key-helper code as derived from WeFlow desktop under CC BY-NC-SA 4.0. That means the current self-use integration must not be represented as commercially cleared. Before commercial distribution, obtain the required permissions or replace the restricted key-helper dependency with a separately licensed implementation. wxflow does not bundle or redistribute the WeFlow executable or its key-helper source.

Upstream: https://github.com/aboelf/WeFlow-cli
