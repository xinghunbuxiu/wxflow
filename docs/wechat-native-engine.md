# wxflow native WeChat data engine

## Runtime boundary

The data engine is implemented and maintained inside wxflow. WeFlow CLI, wxauto-mcp, Moect, and other third-party projects are research references only; none is required at runtime. The implemented native targets are macOS Apple Silicon and Windows x64. macOS Intel remains an architecture-compatibility target for the same core abstractions.

The source WeChat installation is strictly read-only. wxflow writes only to its own SQLite database and cache directories. It does not send messages, change contacts, modify WeChat databases, or patch the WeChat application.

## Current implementation

### 1. Account and database discovery

`wxflow_core::wechat` discovers standard account roots, finds account directories containing `db_storage`, and inventories `.db` files. It records relative path, category, byte size, modification time, and a conservative file-header classification. A non-SQLite header is reported as `encrypted_or_unknown`, not automatically asserted to be a valid encrypted database.

Discovery skips symlinks, bounds recursion depth and file count, and does not inspect database contents.

### 2. Read-only SQLCipher access

`wxflow_core::wechat_db` builds a bundled SQLCipher-enabled SQLite implementation. It opens source databases with `READ_ONLY`, accepts one 32-byte key per database in memory, configures SQLCipher 4 compatibility, enables `query_only`, validates the schema, and exposes table/column inspection. The key type redacts debug output and zeroizes its backing bytes on drop.

The database reader itself still accepts a key from the caller. A separate `wechat_key_acquisition` diagnostics module detects the host platform and primary WeChat process and reports the platform-specific capture strategy and prerequisites to the UI. On macOS it resolves the executable path through `proc_pidpath`, reads the app bundle version, and parses thin/fat Mach-O headers directly (ARM64, x86_64, or universal); this avoids relying on localized `file` command text. These checks only inspect process metadata and the executable on disk; they do not attach to the process or read memory. The macOS diagnostic also reads the target code signature's `com.apple.security.get-task-allow` entitlement and Hardened Runtime flag. `task_for_pid()` access to third-party hardened apps is not granted by the target's `get-task-allow` entitlement alone; wxflow does not re-sign, patch, or modify WeChat and does not disable SIP. See [Apple's Debugging Tool entitlement](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.security.cs.debugger) and [Hardened Runtime](https://developer.apple.com/documentation/security/hardened-runtime). `backend_implemented` is true on macOS Apple Silicon (`macos-arm64`) and Windows x64 (`windows-x64`); macOS Intel still reports false. The WeFlow CLI reference documents `key db` capturing a 32-byte `decrypt_key` from the WeChat process while the user logs in; SQLCipher then derives the per-database page-encryption and HMAC keys from that raw passphrase and the 16-byte salt in that database's header. The normal captured value is 64 hexadecimal characters. A separate observed in-memory representation is 96 hexadecimal characters (32-byte key + 16-byte salt). `wechat_keys` accepts both forms: the 96-character form is bound to its exact database salt, while the 64-character raw passphrase is authenticated independently by SQLCipher when each database is opened. Verified keys are saved only in wxflow's restricted local key store, never in its SQLite database.

On Windows x64 (`wxflow_core::wechat_windows_capture`), capture runs only after the user clicks the capture button. It opens an already-running official `Weixin.exe`/`WeChat.exe` read-only with `PROCESS_QUERY_INFORMATION | PROCESS_VM_READ`; it does not start another client, restart WeChat, log in, inject code, patch memory, or scan in the background. The scanner extracts bounded WCDB cipher candidates and a legacy literal fallback, then accepts and persists a candidate only after wxflow opens one of the account's encrypted database snapshots successfully. A saved key is loaded and revalidated first on later launches, so a valid key does not require another process scan or login.

On macOS Apple Silicon (`wxflow_core::wechat_macos_capture`), the capture backend attaches to the running WeChat main process only after an explicit user action in the desktop UI. The Tauri command `capture_wechat_database_key` launches the current application binary in a hidden `--wechat-key-helper --pid <pid> --timeout <seconds>` mode through `/usr/bin/osascript` with `with administrator privileges`; the user must enter an administrator password in the system authorization dialog. The helper returns exactly one JSON object on stdout (never a derived page key, never logs the key) and exits with status 0 for structured errors. The main app then validates the candidate against encrypted databases read-only, stores the verified account key in wxflow's local application-data directory with user-only permissions, and returns the result to the UI.

The native helper independently implements the observed capture protocol: it uses `task_for_pid`, `ptrace(PT_ATTACH)`, temporary software breakpoints (`0xd4200000`), `thread_get_state`/`thread_set_state`, and `mach_vm_read_overwrite`/`mach_vm_write`. It enumerates loaded images by walking `mach_vm_region` and resolving each region's backing file with `proc_regionfilename`, accepting only region starts whose first four bytes are a 64-bit Mach-O header (`TASK_DYLD_INFO` is not usable on arm64). It selects the arm64 WeChat code image (exceeding 100 MiB), first tries the legacy database-key sink pattern, and otherwise locates the `CCKeyDerivationPBKDF` import stub from the Mach-O symbol/indirect-symbol tables. To patch a code page it requests RWX and falls back to RW-only when the kernel's W^X policy rejects a writable executable page, then restores RX. At the breakpoint it accepts only a non-null `x1` pointer, `x2 == 32` and (for the PBKDF stub) `x6 == 256000`; non-matching calls are single-stepped and skipped. The captured 32 bytes are WeChat's account passphrase; each database's raw SQLCipher key is derived with PBKDF2-HMAC-SHA512 (256,000 rounds) from that passphrase and the 16-byte salt at the head of the database file (`wechat_db::derive_database_key`). The target's original instruction is restored and `ptrace(PT_DETACH)` is executed on every exit path, including timeout and process exit. The helper itself never writes the key to disk; only after the desktop process authenticates it against a database does the local key store persist it. Even when the helper runs as root, macOS may still return `KERN_FAILURE` from `task_for_pid` if WeChat is running with Hardened Runtime and without the `get-task-allow` entitlement; wxflow reports this as `permission_denied` and never disables SIP, re-signs, patches, or modifies WeChat.
 
On macOS 26.2 (arm64) with WeChat 4.2.1 it was verified that a temporary debug-signing copy works without disabling SIP or re-login: clone `/Applications/WeChat.app` to a separate `.app` bundle (same bundle identifier and container), ad-hoc re-sign only that clone with the original entitlements plus `com.apple.security.get-task-allow`, launch the clone, attach the helper while the clone is at the "进入微信" confirmation window, and let the user confirm entry. The clone shares the existing container, so the account session and encrypted databases remain usable; the official `/Applications/WeChat.app` is left untouched. Because the captured value is the account passphrase, one capture opens every encrypted database under that account on that Mac, and each database is still authenticated individually during validation.

This path is implemented as the product workflow in `wxflow_core::wechat_macos_clone` and exposed through the Tauri command `capture_wechat_database_key_via_clone` (the older `capture_wechat_database_key` administrator-authorization mode remains available). The workflow first verifies that `/Applications/WeChat.app` exists, that the Accessibility permission is granted, and that no primary WeChat process is running (the user must quit WeChat manually; wxflow never terminates or modifies the official app). It clears stale `run-*` directories under the cache folder `wechat-debug-clone`, creates a per-run APFS copy-on-write clone with `/bin/cp -cR` (falling back to `/bin/cp -R`), extracts the original signature entitlements with `codesign -d --entitlements :-`, adds `com.apple.security.get-task-allow` while preserving all other entitlements (sandbox and application groups included), and ad-hoc signs only the clone (`codesign --force --sign - --entitlements … --timestamp=none`). The clone is launched with `open -n`, its primary PID is resolved through `proc_pidpath`, and the “进入微信” button is located from the clone window's Accessibility tree. The helper is spawned directly (no administrator prompt) as `--wechat-key-helper --pid <clone-pid> --timeout <seconds> --ready-signal`; once the breakpoint is installed it prints `WXFLOW_HELPER_READY` on stderr, the workflow sets `AXFrontmost` on the clone and posts CoreGraphics mouse-moved/down/up events at the button center, then parses the helper's single JSON result. The captured passphrase is validated read-only against encrypted databases through the snapshot cache, and a drop guard on every exit path terminates all processes whose executable lies under the run directory, removes the temporary copy and entitlements file, and best-effort reopens the official WeChat. Progress is emitted to the UI as `wechat-key-clone-progress` events without key material.

The two reference projects have different responsibilities: WeFlow CLI contains database key acquisition, SQLCipher decryption, schema reading and export; `wxauto-mcp` is a Windows UI-automation MCP built on wxautox4 and reads what the WeChat UI exposes—it is not a database decryption implementation. Neither is a wxflow runtime dependency. WeFlow's documented macOS helper code is marked CC BY-NC-SA 4.0, so wxflow must not copy or bundle it; we can implement our own provider from independently understood platform APIs and validate it against the same file-format contract. The WeFlow repository was archived on 2026-12-12 and its README identifies v8.2.0 as the final release.

Do not confuse the database credential with the UIN-derived media-cache key. The database credential is the 32-byte raw passphrase captured during login; PBKDF2-HMAC-SHA512 (256,000 iterations) and the database's own 16-byte header salt derive the 32-byte encryption key, with the SQLCipher HMAC key derived separately. It must not be derived from `wxid` or UIN.

A separate media-cache scheme has been reported for WeChat 4.1.9 V2 image DAT files: `MD5(decimal_UIN + account_name).hexdigest()[:16]` as 16 ASCII bytes for AES-128, with `UIN & 0xff` as the XOR byte. The account name is not necessarily the full account-directory name when a suffix is present. Emoticon cache derivation is separate again and appends `EMOTICON`. This media scheme is version-specific research and is not a database unlock mechanism; it must be implemented as a separate media adapter and accepted only after full-file validation against the matching message/resource digest.

Before SQLCipher access, `DatabaseSnapshot` copies the database and its `-wal` sidecar into a wxflow-owned private cache directory and checks source file identity and metadata for stability (length, timestamps, and, on Unix, device/inode). Database and WAL paths must be ordinary files, not symlinks; the cache root must be an ordinary directory. The cache directory is restricted to `0700` and snapshot files to `0600` on Unix. SQLite may create its `-shm` file only inside that cache. This is necessary because current message data can remain in WAL pages; reading only the main database can silently omit recent messages. Snapshot acquisition retries when the source changes during copying.

### 3. Schema fingerprinting and message decoding

`wxflow_core::wechat_schema` identifies message shards from the `Msg_*` table prefix plus required column signatures, not from a fixed table name. It also recognizes the observed contact, chat-room, group-member, session, sender-map, message-resource, resource-detail, and voice-resource table signatures. FTS shadow tables are classified as auxiliary. Unknown tables are retained as unknown and counted; a partial or unfamiliar table is not treated as a message table.

`wxflow_core::wechat_messages` reads bounded pages from each recognized message table. It extracts local/server IDs, message type, sort sequence, timestamp, sender row ID, and content. The `Name2Id` sender map is read from the same database file only; row IDs are never reused across shards. The `Msg_<hash>` suffix remains an opaque conversation reference until a verified session mapping exists. `wxflow_core::wechat_resources` reads recognized `MessageResourceInfo` and `MessageResourceDetail` rows with strict row and byte budgets (5,000 rows per table, 4 MiB per packed record, 16 MiB total packed payload, 4 KiB for textual/index fields). It parses only the observed V4 protobuf shapes: `MessageResourceInfo.packed_info` outer field 2 → inner field 1 as a 32-character hexadecimal MD5; `MessageResourceDetail.packed_info` outer field 1 → inner field 1 as a filename and inner field 2 as a display name. Unknown fields are skipped by wire type; malformed wire data stays unresolved. The detail filename is exposed only as a basename after rejecting separators, traversal names and control bytes. `chat_id` is resolved through `ChatName2Id.rowid → user_name` when that dictionary exists. Raw packed bytes are retained only in the native process and are excluded from Tauri IPC serialization. The reader does not trust `type`, `status`, `size`, or `data_index` as proof of a file match; a candidate must be found under the selected account's media directory and matched by its exact basename/MD5. `wxflow_core::wechat_media_index` scans only `msg/attach`, `msg/video`, and `msg/file`, with a depth limit of 10 and a 200,000-file cap. It matches image DAT variants by MD5 stem, video files by exact MD5 basename, and ordinary files by exact filename plus size when available. It never follows symlinks. Repeated MD5 references are grouped by distinct conversation and reported as shared; they are not assigned to a single owner. Multiple same-name file candidates remain ambiguous. The Tauri command `read_wechat_database_resources` exposes the parsed index and local-file attribution to the desktop application. Raw protobuf payload bytes remain inside the native process and are not serialized over Tauri IPC.

Content decoding uses the `WCDB_CT_message_content` marker. Marker 0 or an unmarked UTF-8 value is treated as plain text; marker 4 or the Zstandard frame magic selects bounded Zstandard decompression. Output is capped at 16 MiB per message, 64 MiB of decoded content per read, and 5,000 messages across all shards. Unsupported markers, invalid UTF-8, oversized content, exhausted read budgets, and decompression errors are explicit statuses, not guessed text. Each table query has a configurable hard limit and results are sorted by timestamp/local ID.

The desktop UI exposes structural inspection and an explicit first-20-message preview. The data engine view provides a first-capture action with a seven-step progress panel (preflight, clone, sign, launch, capture, verify, cleanup) plus the legacy administrator-authorization action: the automated flow requires the user to quit WeChat first and grant macOS Accessibility permission, needs no administrator password, and auto-clicks “进入微信” on the temporary clone once the breakpoint is ready. The captured raw passphrase is validated against an encrypted database and atomically stored in `wechat-database-keys.json` under wxflow's application-data directory; the directory is mode `0700` and the file is mode `0600` on Unix. On later starts wxflow loads the saved account keys, validates each one read-only against the current encrypted databases, and fills only valid keys into component memory, so the clone/login flow is not repeated unless the saved key is missing or invalid. The key is not stored in wxflow's business SQLite database. The temporary clone is always removed and the official WeChat is reopened. The key-readiness panel reports the detected primary WeChat process and the platform capture backend status; process discovery must not be confused with successful key capture.

### 4. Next implementation stages

1. macOS Apple Silicon: the native ARM64 capture provider is implemented in `wechat_macos_capture` with a temporary breakpoint, strict 32-byte argument validation, bounded timeout and guaranteed instruction restoration/detach, and `wechat_macos_clone` wraps it in a temporary debug-copy workflow that never modifies `/Applications/WeChat.app` and never disables SIP.
2. Validate candidate key material against each database independently; never assume one account-wide or global key.
3. Read the database schema and map contacts, sessions, message shards and media indexes using observed table/column signatures. A message shard may contain a separate message table for each conversation; discover these by schema signature rather than assuming one fixed table name.
4. The resource-index reader parses the observed nested protobuf fields and resolves `chat_id` through the `ChatName2Id` rowid dictionary. The media matcher now scans the account's `msg/attach`, `msg/video`, and `msg/file` trees and compares the MD5 or filename metadata to actual files. Image variants are kept together; duplicate hashes referenced by multiple conversations are marked shared; duplicate filename matches remain ambiguous. No media file is opened or modified during attribution. The separate image-DAT V2 media adapter now discovers UIN candidates from `key_<decimal>_*.statistic` filenames, retains the exact account directory name plus a possible numeric-suffix-stripped candidate, derives the reported ASCII-hex MD5 AES key, parses the 15-byte header, and performs bounded AES-128-ECB/PKCS#7 plus XOR-tail decoding. It then checks PNG/JPEG/GIF/WebP/BMP signatures. This is format validation only; a matching message/resource index or digest is still required before attributing the image to a message. Add the separate emoticon path only with its own fixtures.
5. Expand message decoding for structured XML, group sender prefixes, rich-message protobuf metadata, and media references while preserving unsupported-format gaps.
6. Add stronger WAL-aware snapshot consistency and incremental change detection.
7. Add the remaining macOS Intel key-acquisition provider against the same core interfaces (Windows x64 key acquisition is implemented and awaiting on-device acceptance).


### Native message import into the customer store

The desktop command `import_native_wechat_messages` is now wired to the
native read-only shard reader. It opens each selected message database with
its own temporary key candidate, then imports extracted rows into the same
normalized SQLite tables used by MCP and customer-memory operations.

- Source account identity is `(wechat-native, account-directory-id)`; the
  local account ID is resolved through the normal SyncStore identity mapping.
- Verified username dictionary entries provide contact and conversation
  identities. Unresolved conversation table hashes remain opaque IDs and are
  never guessed from display names.
- Direct conversations and `@chatroom` group conversations are distinguished
  by the verified conversation username suffix. Sender direction is marked
  outgoing only when the sender matches the source account ID, incoming only
  when it matches the verified direct-chat peer, and unknown otherwise.
- Message IDs prefer the server/local composite identity; local-only IDs retain
  their message table scope. Rows without stable IDs or source timestamps are
  skipped and counted.
- Repeated source IDs across selected shards are replayed in separate bounded
  pages so changed provider representations can create immutable
  `message_observation` records rather than being silently discarded.
- Raw native table identity, IDs, sender mapping, payload kind, decode status,
  compression metadata and bounded XML metadata are retained as message
  metadata. Unsupported payloads remain explicit; this importer does not
  invent plaintext or media associations.
- Import is explicit and repeatable. It is not yet an incremental live provider;
  it does not claim complete contact snapshots, deletion events, or automatic
  key acquisition. Message direction remains unknown whenever identity cannot
  establish it safely.

The account inventory UI exposes the import action and reports skipped rows,
duplicate replays and per-shard failures. Original WeChat databases remain
read-only and are opened through private WAL-aware snapshots.

### Native contact import and provenance

The native contact reader recognizes the contact table by its schema signature and reads only bounded, explicitly selected contact databases. A username is required as the stable source identity; nickname, remark, alias, mobile, signature, avatar URL and native type fields are extracted when present. No contact is matched by nickname or phone number.

The desktop action `导入联系人资料` imports normalized nickname/remark fields into the account's contact records. The complete source row is also appended to `contact_source_observation` as immutable JSON provenance, so fields not yet promoted to normalized customer columns are not discarded. Re-imports create new source observations rather than rewriting old snapshots. The source contact observation table is append-only and retains the original source type and observation time. The reader is bounded to 50,000 rows per database and 16 selected contact databases per operation; malformed usernames and oversized fields are counted rather than guessed.

### Cross-database message/resource association

`wxflow_core::wechat_message_link` performs exact association between `MessageResourceInfo` rows and message rows read from message shards. It prefers the server message ID and, when both IDs exist, requires the server and local IDs to identify the same row. A local-ID-only fallback is accepted only when unique across every supplied shard. Duplicate candidates are returned as ambiguous; conflicting IDs are unmatched. The linker never uses timestamps, conversation names, filenames, or array order to guess a message.

The Tauri command `link_wechat_resources_to_messages` accepts one resource-index database and a bounded list of message database inputs. Each input carries its own optional key candidate. The command opens the resource database and each message shard independently, so a key candidate is never implicitly reused across database files. The desktop database inventory exposes a separate key-candidate field for every database. The cross-database association action passes the resource-store candidate and each message-shard candidate independently; empty candidates are allowed for plaintext SQLite files. Manually edited per-database values remain in frontend memory only; a captured and authenticated account key is persisted only through the dedicated local key store.

### Persistent message-to-media associations

The `message_resource_attachment` table stores verified resource-to-message associations in the local customer database. The desktop action “保存消息媒体关联到客户库” independently reopens the selected resource index and message shards, runs the exact server/local ID linker, scans account-local media trees, and writes only resources that resolve to one unique imported message. The message lookup uses the same native conversation identity and stable source-message ID used by the message importer.

Image/video references retain their resource MD5 and relative file path; document references retain the validated filename and relative path. Shared media remains marked `shared` rather than being forced into a one-to-one relationship. Ambiguous or unmatched resource rows are counted in the report but are not attached to an arbitrary message. Voice rows are retained as unresolved `voice` attachments only when their local message ID maps uniquely across all supplied shards; their media path is deliberately left empty until the voice payload format and path mapping are verified.

Attachment rows are append-only provenance: re-running the import is idempotent for the same message/resource/path tuple, and rows cannot be updated or deleted. Only relative paths inside the account's scanned media trees are persisted; source WeChat databases and media files are never modified. The image DAT decryption key remains separate from each SQLCipher database key.

## Format research notes

WeChat's public WCDB project describes a database framework based on SQLite and SQLCipher. Recent WeChat 4.x desktop research describes account-scoped `db_storage` directories, multiple database files, and per-database key material. The parser must therefore treat each database independently and must not assume one key opens every file. Schema details vary by app version; table/column signature inspection and explicit decode gaps are preferred over hard-coded assumptions.

Useful public technical references:

- Tencent WCDB: https://github.com/Tencent/wcdb
- WeChat 4.x database layout research: https://dev.to/liusheng22/wechat-4x-on-desktop-the-local-database-format-explained-28g3
- Database schema compatibility notes: https://github.com/bojieli/greenbubbles/blob/main/docs/WECHAT_DATABASE_FORMAT.md
- rusqlite SQLCipher build features: https://github.com/rusqlite/rusqlite

These references are for format and interoperability research only. wxflow's implementation is maintained independently; incompatible third-party source code and binaries are not copied into the project.


### Resource-index format evidence

The supported protobuf field paths are based on independent public WeChat 4.x reverse-engineering observations, not copied implementation code. One observed `MessageResourceInfo.packed_info` sample has outer field 2 containing inner field 1 with a 32-character MD5 hex string. The corresponding `MessageResourceDetail` observations describe filename/display-name metadata in its own packed blob. These are compatibility observations, not a guarantee for every WeChat build. Unknown or malformed encodings remain unresolved. File attribution is confirmed only after matching a candidate identifier to an actual file under the selected account root; duplicate MD5 values are many-to-many references and must be marked shared.

References:
- https://dev.to/liusheng22/no-chat-column-anywhere-mapping-wechat-media-files-back-to-their-conversations
- https://github.com/liusheng22/wxkit/blob/main/docs/media-mapping.md
- https://github.com/bojieli/greenbubbles/blob/main/docs/WECHAT_DATABASE_FORMAT.md


### Key acquisition diagnostics

`wechat_key_acquisition` provides platform identification and primary WeChat process discovery. On macOS it identifies the main WeChat process and excludes helper/crash processes; when the executable path is available, it also reads the app bundle's `CFBundleShortVersionString` and Mach-O architecture labels. On Windows it uses the native process listing utility. This metadata check does not read process memory, attach to WeChat, install hooks, or return key material. It helps distinguish an ARM64, Intel, or universal executable before a provider attempts compatibility checks.

The desktop UI reports the selected strategy, detected process ID, executable path, bundle version, binary architectures, and whether a capture backend is actually implemented. On macOS Apple Silicon the backend is implemented through `capture_wechat_database_key` and the elevated `--wechat-key-helper` mode: explicit user consent through the system authorization dialog, a bounded timeout, strict 32-byte argument validation, guaranteed breakpoint restoration/detach, and per-database SQLCipher verification. macOS Intel and Windows x64 remain "not implemented" diagnostics only, so a process listing or manually supplied key is never presented as automatic decryption.
