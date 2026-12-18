# Source adapter contract

wxflow owns the normalized data model and persistence. A source adapter is an
edge component: it reads from an upstream client and translates provider data
into the types in `wxflow_core::source`.

## Boundary

- The core must not import WeFlow types, database layouts, private IPC structs,
  or provider-specific identifiers.
- Every source record keeps its original provider ID. wxflow assigns its own
  stable local ID when persisting it.
- Provider cursors are opaque. Store them in `sync_checkpoint`; do not infer
  cursor meaning or manufacture a cursor from timestamps.
- Preserve provider timestamps as supplied, including timezone and precision.
- Preserve message direction and type. Unknown or unsupported message types
  remain represented as unknown/raw metadata rather than being silently
  converted to plain text.
- Adapter errors should identify the operation and provider, but must not log
  message bodies, access tokens, cookies, or database keys.

## Platform compatibility requirements

The wxflow desktop product must run on Windows x64 and macOS Intel x86_64. A source adapter is eligible for the default distribution only when its transport and runtime dependencies work on both targets. If a provider client is platform-limited, keep it as an optional adapter and expose an explicit unsupported-platform capability result; do not make the core app depend on it. Avoid private OS-specific database paths in the core contract. Any platform-specific process, file, or IPC access belongs in the adapter implementation and must have native tests on both systems.

## Required operations

The initial `SourceAdapter` contract covers:

1. List source accounts.
2. Page through contacts.
3. Page through conversations.
4. Page through messages in a conversation.
5. Search messages.

All paginated operations return `items`, an opaque `next_cursor`, and
`has_more`. wxflow controls page limits and checkpoint persistence.

Every adapter must return an explicit `SourceCapabilities` declaration:
validated target platforms, available read operations, import support,
incremental-sync support, and live-event support. An import-only adapter must
set incremental sync and live events to false. The application must check this
declaration before offering an operation; unsupported capabilities must be
reported as unavailable rather than failing at runtime.

## Synchronization rules

- A local account is identified by (source_type, source_instance_id,
  source_account_id); display names are labels only and must never be used as
  identity keys.
- Upsert contacts and conversations by provider identity within the local
  account. The same provider IDs in two different accounts are distinct records.
- Message uniqueness is scoped to a conversation and provider message ID.
- Customer facts and follow-up tasks remain attached to the local contact ID;
  never merge contacts across accounts based only on matching names or remarks.
- Account sync state, last attempt time, and last error are tracked independently
  for each local account. A failed account must not block the remaining accounts.
- A message page is committed together with its next cursor in one database
  transaction. Do not advance a checkpoint before its page is durable.
- Local account, contact, and conversation IDs are independent of provider IDs.
  Sender references are resolved through the local account mapping; unknown
  senders remain nullable rather than being guessed.
- Message direction is stored independently from message type. Re-reading a
  page updates the existing provider message record without creating a duplicate.
- Re-reading a page must be idempotent.
- Preserve source timestamps and raw metadata for later reprocessing.
- A missing record in a later provider response is not proof that it should be
  deleted locally.

## WeFlow integration and platform split

The upstream WeFlow repository currently describes its desktop application as
Windows 10/11 x64 only and distributes a Windows executable. It is licensed
CC BY-NC-SA 4.0. Therefore:

- Treat WeFlow as an optional Windows source provider, not a runtime dependency
  of wxflow and not the universal source adapter.
- Do not copy, vendor, adapt, or redistribute WeFlow implementation code as
  part of wxflow without separate permission appropriate to the intended use.
- Keep the normalized adapter contract platform-neutral. The Windows provider
  may connect to WeFlow's documented local API when its exact API contract is
  verified against the selected release.
- macOS Intel must use an independent provider path. The first safe fallback
  is a user-selected import/export ingestion adapter; it must not claim live
  synchronization. A native macOS live adapter is a separate capability that
  must be validated before it is advertised.
- If a provider is unavailable on one platform, the desktop app, SQLite,
  customer memory, and MCP remain usable. Report provider capability and
  limitations explicitly instead of failing application startup.

No WeFlow implementation code or private data structures belong in
`wxflow-core`. The upstream README and license must be rechecked before each
integration/release because platform support and licensing may change.

Live event streaming is not assumed. Initial synchronization uses pagination
and explicit refresh; event-driven updates can be added only after the source
client's delivery and reconnect semantics have been verified.

## Operational constraints

- The MCP endpoint remains loopback-only by default.
- Source access remains local; no conversation content is sent to a cloud
  service by wxflow itself.
- Do not implement message sending in this initial adapter.
- Verify the source client's platform compatibility and licensing before selecting or distributing a concrete adapter. The product's required targets are Windows x64 and macOS Intel x86_64.


## Runtime source registry

The core exposes a SourceRegistry for optional providers:

- Providers register under a stable source_type; duplicate registration is an error.
- The registry exposes only providers whose declared platform list includes the
  current native target or the explicitly platform-neutral Any target.
- A platform mismatch is reported as an adapter capability error. It does not
  prevent wxflow from opening its database or starting MCP.
- Registry availability is not proof that a provider is connected or licensed.
  Provider initialization must perform its own dependency, activation, and
  connection checks before synchronization is offered.

The registry is transport-neutral. A Windows-only Python bridge may be one
optional provider implementation, but it must not become a runtime dependency
of the Tauri host or the macOS Intel build.


## Portable import provider

The core includes a read-only ImportBundleAdapter for wxflow's versioned JSON
interchange format. It is platform-neutral and can serve as the first ingestion
path on both Windows x64 and macOS Intel.

- Schema version 1 stores accounts, contacts, conversations, and messages in
  one portable document.
- Original provider IDs, direction, timestamps, and raw metadata are retained.
- Validation rejects duplicate IDs within their identity scope and messages
  without source timestamps before any records are persisted.
- Pagination uses an opaque adapter-owned cursor. It does not claim incremental
  synchronization or live events.
- Importing the same bundle repeatedly relies on SyncStore's provider-identity
  upserts and idempotent message persistence.

The adapter is an ingestion source, not a live connection to WeChat. A future
Windows wxauto bridge can provide live reads independently without changing
this portable fallback.


## Sync coordinator

SyncCoordinator now connects the runtime registry to SyncStore. It resolves a
provider for the current native platform, validates its required read
capabilities, fetches accounts and all contact/conversation/message pages, and
persists normalized records. Message pages and their continuation cursor are
stored transactionally through SyncStore.

The first coordinator deliberately performs a full idempotent scan. It does
not claim incremental synchronization merely because a provider returns a
cursor; durable resume/checkpoint policy for contacts and conversations is a
separate step. Pagination is guarded against missing/repeated cursors and
unbounded loops. A failure while listing the provider's account collection
fails the run; after accounts are enumerated, each account is synchronized
independently. A failed account is marked with its own error and later accounts
continue. Already committed pages remain safe to replay. The report includes
per-account outcomes as well as aggregate counts.

ImportBundleAdapter can therefore populate the same local database on Windows
x64 and macOS Intel. It remains an explicit import source, not a live WeChat
connection.


The desktop app accepts the documented [wxflow JSON Bundle v1](import-bundle-v1.md)
format through its local import panel. This is an interchange contract; an
external provider/export converter must map source data into this format.


## Provider instances

See [Provider instance lifecycle](provider-instance-lifecycle.md) for the implemented three-level identity model, durable instance registry, runtime orchestration boundary, platform split, and acceptance tests. Migration `0004_source_instance_identity.sql` adds durable `source_instance_id` to account identity; migration `0005_provider_instance.sql` creates the provider-instance registry. `SourceRegistry` and `SyncCoordinator` resolve adapters by `(source_type, source_instance_id)`. The runtime manager currently has fake-runtime tests only; live sidecar supervision and platform provider implementations remain unimplemented. The Windows process protocol is specified in [Sidecar protocol](sidecar-protocol.md).


## Stable instance identity

Every adapter exposes a stable `source_instance_id` in addition to `source_type`. The default `legacy-default` is reserved for pre-instance adapters and older import bundles. New adapters must assign a persistent instance ID per configured connection and pass it through every sync. The database account identity is `(source_type, source_instance_id, source_account_id)`; a reconnect reuses the same instance ID.


## Incremental message cursors

The adapter owns cursor semantics. SourcePage.next_cursor is a continuation cursor while has_more is true. On the terminal page (has_more false), an adapter that advertises supports_incremental_sync may return a durable high-watermark for the next sync; wxflow stores that value and passes it back on the next sync. An adapter that does not advertise incremental sync is always called from an empty cursor. Cursors are opaque, account- and conversation-scoped, and must not be shared between provider instances. The adapter must make replay safe because a crash can cause the last page to be requested again.


## Account archival and retained history

- Archiving a local source account is reversible and sets `source_account.archived_at`.
- Archived accounts are not eligible for contact, conversation or message synchronization until restored.
- Archival does not delete contacts, conversations, messages, customer facts, events, follow-up tasks, evidence, summaries or audit history.
- The account list exposes the archive timestamp. MCP provides `archive_account(account_id)` and `restore_account(account_id)`.
- Account purge is deliberately not part of the normal account lifecycle. A future permanent-erasure workflow must be an explicit, separately confirmed operation with a defined retention/export policy.
