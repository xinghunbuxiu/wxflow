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


## Implemented queue execution boundary

The core now includes a single-item dispatcher. It atomically claims one approved, due item with a lease, resolves account/contact/conversation identities from the local graph, rejects non-direct conversations, rechecks approval immediately before calling the adapter, applies account-wide sent-message rate limits, and serializes UI sends with one active lock per WeChat account.

A plan with quiet hours is deferred until an explicit timezone is available; the dispatcher does not guess whether the host timezone matches the user's. Definite provider rejection is recorded as failed. A missing, mismatched or uncertain receipt is placed in `engagement_delivery_hold`, exposed separately in the desktop queue summary, and excluded from future automatic claims. If a process disappears while a send is in flight, the expired lease is also quarantined as unknown rather than retried.

The native preflight reports whether the WeChat process is present and whether the desktop accessibility API can be used. macOS uses the Accessibility trust check; Windows initializes UI Automation. These checks establish only that UI inspection may be possible, not that WeChat selectors or message receipts are validated. The desktop explicitly continues to report `readyForSending=false`.

The dispatcher is implemented but not yet started by a background worker, and no concrete WeChat transport is registered. The remaining work is the platform-specific WeChat control/receipt implementation, then worker lifecycle and reconciliation UI. Do not interpret a queued item or a successful accessibility preflight as a sent message.


## Manual reconciliation

When a transport times out, its receipt is mismatched, or the process exits during submission, the item is quarantined and shown in the desktop UI. The user must inspect the actual WeChat conversation and explicitly choose either “sent” or “not sent”. Choosing “not sent” does not resend automatically; a second explicit action is required to requeue it. Choosing “sent” records a human reconciliation event and moves the queue item to sent. The audit stream records the original uncertain outcome and the later operator decision separately.

The app's local notification poller surfaces new strategy and delivery notifications while wxflow is running. The native OS notification plugin is used; this is not a cloud push service and does not promise notifications while the desktop process is closed.

## Current implementation boundary

The desktop runtime now starts a background dispatch loop and registers a fail-closed macOS `MacosWeChatTransport`, but `readyForSending`/`automaticSendReady` remain false because the transport declares account, recipient and receipt verification unavailable until a real outgoing-receipt path is validated. The dispatcher therefore returns `Deferred` without claiming queue items. The next implementation stage is to ground the seven required selectors and the outgoing-receipt check in a WeChat build that actually exposes them. UI inspection preflight alone is not a send implementation.

macOS accessibility implementation reference: [axuielement crate](https://docs.rs/axuielement/latest/axuielement/). Windows implementation reference: [uiautomation crate](https://docs.rs/uiautomation/latest/uiautomation/).


## Read-only UI tree inspection

A platform diagnostic command now exposes the official WeChat window's accessibility tree without sending input or reading control values/message bodies. It returns bounded control metadata only (roles, titles, descriptions, identifiers, names and classes), with a depth and node budget. macOS uses the AXUIElement API after the user grants Accessibility permission; Windows uses the native UI Automation control view. The desktop presents this tree for inspection so stable WeChat-specific recipient, composer and outgoing-message selectors can be grounded in the actual installed client rather than guessed from another version.

This diagnostic is a prerequisite for implementing selectors, not a send feature. No keyboard action, click, text entry or message submission is exposed by this inspection command.


## Accessibility diagnostics hardening

The UI-tree diagnostic now matches top-level windows by the actual WeChat process ID rather than by a loose window-title substring. It reports Windows UI Automation control type, automation ID, class, process ID, runtime ID, focusability, enabled/off-screen state and bounded hierarchy. On macOS it supports both `WeChat` and `Weixin` process names, inspects every matching process (for multi-instance setups), and reports AX roles, subroles, identifiers, enabled and focused state.

Privacy rule: text-bearing UI controls are redacted. macOS static-text labels and unknown-role titles/descriptions are not emitted; Windows Text and ListItem names are not emitted. AXValue, UIA Value, message body and composer contents are never read. The tree is still a local diagnostic and may contain control labels such as button names or window titles, so users should review it before sharing.

The diagnostic uses the public `axuielement` 0.10 API on macOS and `uiautomation` 0.26 on Windows. This remains read-only; it does not click, type, paste, or submit.


## IANA timezone-aware quiet hours

Engagement plans now persist `quiet_hours_timezone`. The MCP plan-creation contract requires a valid IANA timezone whenever quiet-hour start/end values are supplied; a timezone without a quiet-hour window is rejected. The dispatcher evaluates the current local wall-clock time in that timezone, including windows that cross midnight, and defers only while the current time is inside the half-open interval. Existing plans that have quiet-hour values but no timezone remain fail-closed and are deferred until migrated/recreated with an explicit timezone; the dispatcher never assumes the host timezone.


## Stable direct-conversation identity

The queue now resolves and carries the provider-side `source_conversation_id` separately from wxflow's local conversation row ID. Before claiming a send, the source conversation ID must exactly match the target contact's stable source ID and the conversation must be direct and belong to the same account. The adapter receives both local and provider identifiers. A successful receipt must echo the exact verified source account, contact and conversation IDs; any mismatch is quarantined as an unknown outcome. Nickname-only targeting is not sufficient.

## wxauto-mcp / wxauto send-path teardown

The inspected public source is pinned to the wxauto-mcp repository implementation, not inferred from its README:

- MCP entry point: `api_messages.send_message(msg, who, at, exact)` rejects an empty body, gets the wrapper, parses the optional @ list, then delegates to `wrapper.send_message(...)`.
- Wrapper: `WeChatWrapper.send_message` requires `is_online()`, takes a process-wide re-entrant lock, and calls `self.wx.SendMsg(msg=msg, who=who, clear=clear, at=at, exact=exact)`.
- Recipient selection: `chat_with` calls `self.wx.ChatWith(who, exact)`, then reads `ChatInfo()` and compares `chat_name == who`.
- Dependency: the wrapper imports `wxautox4.WeChat`, `authenticate` and `check_license`. It refuses initialization when wxautox4 is unavailable and requires an activation/license state. wxauto-mcp is therefore not a self-contained native send implementation.

Reference files:
- https://github.com/cluic/wxauto-mcp/blob/main/src/wxauto_mcp/wxauto_mcp/api_messages.py
- https://github.com/cluic/wxauto-mcp/blob/main/src/wxauto_mcp/wxauto_mcp/core/wechat_wrapper.py

The older public `cluic/wxauto` source exposes the underlying Windows UI Automation technique more directly. Its `ChatWnd.SendMsg` sequence is: show/raise the target chat window; focus the edit control; paste message text through the clipboard; wait until the edit control reports a non-empty value; then send Enter. Its chat switching path uses a search control and verifies the resulting chat name. The implementation uses Windows-specific window handles, UIA controls and clipboard helpers; it is not a macOS implementation.

Reference source:
- https://github.com/cluic/wxauto/blob/main/wxauto/elements.py

### What wxflow will reuse conceptually

1. Use the official desktop client's own UI Automation / Accessibility tree, not database writes or protocol injection.
2. Bring the exact target WeChat process/window to the foreground.
3. Resolve the conversation before touching the composer.
4. Focus the composer, insert text, and submit only after all preflight checks pass.
5. Serialize UI actions per process/account.

### What wxflow must improve rather than copy

- Display-name equality is not a stable recipient identity. wxflow must resolve the local contact's source ID and reject ambiguous display names; a UI title match alone is not enough to claim a verified recipient.
- wxauto-mcp's wrapper retries `SendMsg` twice. wxflow must not repeat a submission after timeout or uncertain UI state because the first Enter may already have sent the message.
- wxauto-mcp treats a successful wrapper response as success, but it does not return a provider message ID or independently prove that the outgoing message appeared in the intended conversation. wxflow must keep the item unknown/quarantined until a verifiable outgoing receipt is observed.
- The UIA clipboard/paste technique is Windows-only. macOS requires a separate AXUIElement implementation and explicit Accessibility permission; do not share Windows selectors or assume identical UI structure.
- The wxauto-mcp wrapper depends on wxautox4 activation/licensing. wxflow will not bundle or call wxauto-mcp/wxautox4 at runtime.

### Implementation gate

The reference establishes that desktop UI automation can submit messages, so a native transport is technically feasible. It does not establish safe recipient/account verification or delivery receipts for every supported WeChat version. wxflow must implement platform drivers against the actual installed-client control tree and only enable sending after the account/contact/conversation checks and outgoing-receipt path are grounded and verified. Until then, `dispatchEnabled=false` remains intentional, not a product limitation or a reason to abandon the send feature.



## Per-process UI serialization primitive

The desktop runtime now owns a process-scoped lock registry for outbound UI work. A caller must supply the exact WeChat PID selected during account/window resolution. The registry verifies that the PID belongs to an exact-name `WeChat` / `Weixin` process before waiting, serializes access for that PID, then verifies the process is still present after acquiring the lock. Stale process entries are pruned when the registry is used.

This is intentionally not a send implementation: the lock does not focus windows, select recipients, read composer values, paste text, press Enter, or claim a receipt. The platform driver must hold the guard across its complete select/verify/compose/submit/receipt-observation sequence. Different WeChat PIDs have independent locks; operations targeting the same PID cannot interleave.

The remaining hard dependency is still real-client selector calibration. Until a supported client version exposes controls that can be selected and verified without reading message bodies, the adapter must fail closed and sending remains disabled.


## Calibrated selector profiles (fail-closed)

A versioned selector-profile model is now part of the desktop runtime. A profile is scoped to one exact WeChat PID, platform and client version. It requires four independently calibrated controls: main window, conversation header, composer and outgoing-message list. Every selector must use a stable accessibility identifier, UI Automation ID or control class together with its role; visible nickname or message text is not an accepted selector key.

Before a driver can use a profile, its metadata-only inspection must resolve each required selector exactly once. Missing controls and duplicate matches both fail closed; the implementation must not pick the first match or fall back to a visible label. Profiles are platform- and client-version-specific and must be recalibrated after client UI changes.

This commit adds the profile schema and validation rules only. It deliberately does not invent WeChat selectors or execute UI actions. The currently inspected tree does not yet provide a verified outgoing-message identity/receipt, so the transport remains unavailable. The next step is to capture a local metadata-only tree from the target Mac/Windows WeChat build, calibrate the seven required selectors, and implement native element operations against those observed controls.

The selector profile now also requires the search trigger, search input and search-result container. The shared workflow exposed through MCP fixes direct-chat lookup to the complete public WeChat ID and group lookup to the complete group name. Each approved direct-plan item freezes its exact WeChat ID in the immutable preview. A missing ID, zero/multiple result matches, recipient-type mismatch or uncertain receipt fails closed; nickname and remark are display fields only and are never automatic-send fallbacks.

## Measured macOS selector availability (2026-12-22)

On the development Mac (Apple Silicon, WeChat **4.2.2**, PID live, Accessibility permission granted), `inspect_tree()` returned 198 nodes with 702 of the 900-node budget unused. The entire `AXWindow` subtree contained only three standard window buttons (`AXCloseButton`, `AXFullScreenButton`, `AXMinimizeButton`); the remaining nodes were Qt menu bar items (`qt_itemFired:`). No `AXTextField`, `AXTextArea`, `AXTable`, search control, conversation header or outgoing-message list was exposed, and non-menu controls carried no stable `AXIdentifier`.

Consequence: none of the seven required selectors can be calibrated against this client build. The selector-profile chain (metadata-only tree matching, 0600 profile persistence, runtime PID binding, per-process UI lock), the fail-closed `MacosWeChatTransport`, the dispatcher worker, and the `get_wechat_selector_profile_status` / `save_wechat_selector_profile` / `clear_wechat_selector_profile` / `preflight_wechat_send` commands are wired up, but sending stays disabled. Do not replace this gate with guessed coordinates or OCR unless the user explicitly accepts the loss of stable recipient verification and trustworthy receipts.
