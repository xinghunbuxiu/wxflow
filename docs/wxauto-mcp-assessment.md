# wxauto-mcp provider assessment

## Decision

Reuse the MIT-licensed wxauto-mcp wrapper as a technical reference, not as the
wxflow MCP server and not as a mandatory desktop dependency. Keep the provider
optional and isolated from wxflow-core.

The wrapper's own MIT license does not grant rights to its separate wxautox4
dependency. wxautox4 activation, redistribution, commercial-use, and runtime
terms must be verified independently before bundling or distributing it. The
current wxauto-mcp dependency declaration is Windows-only.

## Responsibility mapping

| wxauto-mcp responsibility | wxflow boundary |
| --- | --- |
| WeChat initialization and status | Optional Windows provider health check |
| Account identity | SourceAccount |
| Contact enumeration | SourceContact pages |
| Session enumeration | SourceConversation pages |
| Current/history message reads | SourceMessage pages |
| New-message listener callback | Provider event queue, later consumed by SyncCoordinator |
| Keyword search | SourceAdapter::search_messages when supported |
| File transfer and message sending | Out of initial scope; do not expose |

Do not copy wxauto-mcp's MCP registration, RPC schema inference, or direct
tool-to-WeChat call path. wxflow MCP tools read the normalized SQLite store;
they must not operate the WeChat window themselves.

## Windows bridge contract

A future Windows provider may run as an optional sidecar process. Prefer a
private stdin/stdout request-response protocol over opening a new LAN or local
TCP listener. The desktop host owns the child process lifecycle.

- One serialized command worker owns all wxautox4/WeChat UI operations. Never
  issue concurrent UI automation calls against the same WeChat process.
- The bridge reports its provider version, dependency version, activation
  state, and supported operations before wxflow offers synchronization.
- Requests and responses use versioned JSON envelopes with request IDs.
- Message callbacks enter a bounded internal event queue. The sync coordinator
  persists them through SyncStore; callback delivery is not treated as durable.
- Reconnect and history reconciliation must recover missed events. Event
  callbacks are hints for faster refresh, not proof of complete history.
- Logs may include operation names and error codes, but never message bodies,
  cookies, credentials, or customer content.
- A provider startup or activation failure must leave the desktop app, SQLite,
  and local MCP available.

## macOS Intel path

Do not port Windows-only wxautox4 assumptions into the macOS build. Use the
platform-neutral ImportBundleAdapter for user-selected export/import files.
It advertises import and search, but not incremental synchronization or live
events. A native macOS provider is a separate future implementation requiring
its own validated data-access method.

## Release gate

Before enabling or bundling a Windows wxauto provider:

1. Verify wxautox4's current license and redistribution/commercial terms.
2. Verify its activation requirements and whether activation is compatible
   with wxflow's local-first, no-product-account design.
3. Test on supported Windows 10/11 x64 and pinned WeChat versions.
4. Validate message identity, timestamp fidelity, pagination, reconnect, and
   duplicate delivery behavior.
5. Keep the adapter disabled when any prerequisite is not satisfied.

No send-message, bulk-send, friend-add, or conversation-modification operation
is part of this integration.
