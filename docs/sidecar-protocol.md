# Windows provider sidecar protocol (design contract)

## Scope and non-goals

This document defines the host/sidecar boundary for a future Windows x64 read-only provider. It does not claim that a sidecar, wxauto integration, multi-process WeChat discovery, or live synchronization has been implemented. The macOS Intel provider is a separate adapter and must not depend on this Windows protocol or its binaries.

The first sidecar release is read-only. Sending messages, adding contacts, deleting data, changing upstream state, and arbitrary shell execution are out of scope.

## Process ownership and launch

- The Tauri host is the sole owner of the child process handle and lifecycle.
- Resolve the executable only from a signed/bundled application resource selected by the platform adapter. Do not accept an arbitrary executable path from config_json or the UI.
- Launch with a fixed executable and structured argument list. Never construct a shell command string or invoke cmd.exe/PowerShell as an intermediary.
- Pass only the minimum instance configuration needed by the adapter. Never pass the MCP bearer token, OS credential values, or unrelated environment.
- One configured wxflow instance maps to one supervised child process unless a future, explicitly versioned provider contract proves safe multiplexing.
- Keep stdout for protocol frames and stderr for diagnostics. Drain both continuously; cap retained diagnostic output and redact known sensitive values before logging.

## Framing and envelope

Protocol version 1 uses UTF-8 JSON Lines: one JSON object per line, terminated by newline. Maximum inbound or outbound frame size is 1 MiB. A malformed frame, oversized frame, invalid UTF-8 sequence, or mismatched request identity is a protocol error and causes the host to fail that instance safely.

Every host request has this envelope:

```json
{
  "protocolVersion": 1,
  "requestId": "uuid",
  "instanceId": "wxflow-instance-uuid",
  "operation": "health.check",
  "payload": {}
}
```

Every sidecar response echoes protocolVersion, requestId, and instanceId, and contains exactly one of result or error:

```json
{
  "protocolVersion": 1,
  "requestId": "uuid",
  "instanceId": "wxflow-instance-uuid",
  "result": {}
}
```

The host must reject unknown protocol major versions, mismatched instance IDs, duplicate in-flight request IDs, unsolicited responses, and responses that do not match a pending request. Requests are serialized per instance initially.

## Startup handshake

The host starts the child and sends provider.hello. The sidecar must respond with protocolVersion and providerType; the exact instanceId supplied at launch; its process ID; provider build/version; supported operation names; capability flags for accounts, contacts, conversations, messages, search, incremental sync, and live events; and supported upstream process/session identities if discovery is available.

The host validates protocol version, provider type, instance ID, and required read capabilities before the runtime can become ready. A process that merely starts but fails the handshake is not connected. An import-only adapter must not advertise incremental sync or live events.

## Multi-account and multi-process identity

Never use a display name, WeChat nickname, window title, list position, or process enumeration order as a durable account identity.

A discovered upstream session must expose an opaque, stable session key scoped to the provider. The adapter must also report the OS process identity needed to attach to that session and revalidate it before each operation. The host stores the upstream session key as provider identity, not as wxflow's instance ID.

Before claiming multi-account support, prove on supported Windows builds that the provider can enumerate all eligible WeChat processes/sessions; map each session to a stable upstream account identifier; read from session A without accidentally reading session B; stop or restart the wxflow adapter for A without affecting B; and detect when a process exits and when a PID is reused for another process.

If the upstream library exposes only a process-global singleton or cannot prove session isolation, advertise one-session-only capability. Do not fake independent instances by launching multiple wrappers around the same global session.

## Timeouts, health, and shutdown

Initial policy defaults (configurable in code, not user-provided arbitrary commands): process startup and hello handshake 15 seconds; ordinary read request 30 seconds; health check 5 seconds; graceful shutdown acknowledgement 5 seconds; forced process termination after graceful shutdown timeout.

Timeouts are per instance. A timeout cancels that request, marks the instance degraded or failed according to whether the process remains healthy, and must not block operations for other instances. Do not automatically restart in an unbounded loop. Any retry policy must use bounded attempts, backoff, and per-instance cancellation.

On shutdown, send provider.shutdown, wait for acknowledgement, then close stdin and wait for process exit. If the process does not exit within the grace period, terminate only the child owned by that instance. Never kill processes by image name or broad PID matching.

The host monitors child exit independently of requests. Unexpected exit invalidates the session, records a sanitized error, updates only that instance, and releases pipes, locks, and process resources.

## Security and data handling

- Sidecar IPC is private to the owning desktop process; do not expose a TCP listener by default.
- No credential values are written to protocol frames, config_json, stdout, stderr, crash reports, or MCP results.
- Resolve credential references through the host's OS credential-store layer; do not let the sidecar query arbitrary keychain entries.
- All upstream operations are read-only in this phase.
- Validate every frame and bound all buffers, queues, pages, and retained logs.
- Preserve upstream timestamps, message direction/type, and raw metadata. Do not log message bodies during normal operation.

## Acceptance gates

The Windows provider cannot be marked ready for general use until tests prove handshake/version mismatch and malformed/oversized frame rejection; startup, request, health-check, and shutdown timeout behavior; child crash isolation across two instances; stable session identity and PID-reuse detection; no cross-session reads between two simultaneously logged-in accounts; bounded stdout/stderr handling and secret redaction; read-only behavior; and native Windows x64 tests on the minimum supported Windows version.

The macOS Intel build must compile and run without this sidecar, Python wxauto, or Windows-only dependencies.
