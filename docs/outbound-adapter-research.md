# WeChat outbound adapter research

## Reference implementation findings

The public `wxauto-mcp` wrapper delegates desktop control to `wxautox4`. Its text-send path is:

1. Call `ChatWith(who, exact)` to select a conversation.
2. Read `ChatInfo()` and compare the reported `chat_name` with the requested display name.
3. Call `SendMsg(msg, who, exact)`.
4. Treat a non-error return as success.

The wrapper also retries send operations twice. Its wrapper-level result does not contain a provider message ID or an independently verified delivery receipt. A timeout after the UI has submitted a message could therefore be retried and duplicated. It is useful as a behavioral reference, but wxflow must not depend on this project or its `wxautox4` runtime.

Reference source: https://github.com/cluic/wxauto-mcp/blob/main/src/wxauto_mcp/wxauto_mcp/core/wechat_wrapper.py

## wxflow adapter contract

The core `OutboundMessageTransport` is the stable boundary. A concrete adapter must:

- Bind a send operation to one configured local WeChat account; verify that account immediately before submission.
- Resolve a recipient by stable source identity (wxid/source contact ID), not display name alone.
- Open/select the exact direct conversation and independently verify its identity before typing.
- Never send to a group or a different conversation as a fallback.
- Serialize UI operations per WeChat process/account so concurrent plans cannot steal focus.
- Pass the persisted idempotency key through the adapter. Do not retry an unknown submission outcome.
- Return a provider-side message identifier or a receipt derived from a verified outgoing message in the selected conversation. A successful keystroke or cleared editor is not a receipt.
- If the active account, selected conversation, accessibility tree, or outgoing receipt cannot be verified, stop and return a definite failure or an unknown outcome; do not guess.

## Platform implementations

The transport is separate from the read-only database adapter:

- Windows x64: implement native UI Automation against the user's logged-in WeChat desktop process.
- macOS Intel and Apple Silicon: implement Accessibility API automation against the user's logged-in WeChat desktop process. Require the user to grant Accessibility permission; do not disable SIP, inject into WeChat, patch/sign the WeChat app, or write its databases.

The implementations may share the core request/receipt types, queue policy and audit events, but platform-specific selectors and process discovery remain isolated. The Windows implementation must not become a dependency of macOS, and vice versa.

## Delivery semantics

- `sent` is reserved for a verified provider receipt.
- `failed` means the adapter can prove the message was not submitted.
- `outcome_unknown` means submission may have occurred; the item is quarantined for reconciliation and must not be retried automatically.
- The queue worker must enforce plan status, scheduled time, account-wide rate limits, quiet hours in the user's configured timezone, lease ownership and idempotency at execution time.
- Human pause/cancel must be rechecked immediately before submission. A plan approval is not permission to bypass these runtime guards.

No concrete Windows or macOS WeChat transport is registered yet. The application intentionally reports sending as unavailable until one meets this contract.
