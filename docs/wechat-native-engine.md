# wxflow native WeChat data engine

## Runtime boundary

The data engine is implemented and maintained inside wxflow. WeFlow CLI, wxauto-mcp, and other third-party bridges are research references only; none is required at runtime. The initial implementation target is macOS Apple Silicon. Windows x64 and macOS Intel remain architecture-compatibility targets for the same core abstractions.

The source WeChat installation is strictly read-only. wxflow writes only to its own SQLite database and cache directories. It does not send messages, change contacts, modify WeChat databases, or patch the WeChat application.

## Current implementation

### 1. Account and database discovery

`wxflow_core::wechat` discovers standard account roots, finds account directories containing `db_storage`, and inventories `.db` files. It records relative path, category, byte size, modification time, and a conservative file-header classification. A non-SQLite header is reported as `encrypted_or_unknown`, not automatically asserted to be a valid encrypted database.

Discovery skips symlinks, bounds recursion depth and file count, and does not inspect database contents.

### 2. Read-only SQLCipher access

`wxflow_core::wechat_db` builds a bundled SQLCipher-enabled SQLite implementation. It opens source databases with `READ_ONLY`, accepts one 32-byte key per database in memory, configures SQLCipher 4 compatibility, enables `query_only`, validates the schema, and exposes table/column inspection. The key type redacts debug output and zeroizes its backing bytes on drop.

The database reader does not acquire keys itself. The observed desktop format uses a distinct raw key per database, with the database salt embedded in the file header; a candidate must be matched to that exact file rather than reused account-wide. A parser for the observed 96-hex key-plus-salt candidate format is implemented in `wechat_keys`, but the platform-specific acquisition provider is not yet implemented. No key is written to wxflow's SQLite database or configuration files.

Before SQLCipher access, `DatabaseSnapshot` copies the database and its `-wal` sidecar into a wxflow-owned private cache directory and checks source file metadata for stability. SQLite may create its `-shm` file only inside that cache. This is necessary because current message data can remain in WAL pages; reading only the main database can silently omit recent messages. Snapshot acquisition retries when the source changes during copying. The CI suite covers plain SQLite and SQLCipher snapshots, wrong-key rejection, query-only enforcement, schema inspection, multi-account discovery, and symlink rejection; a real logged-in WeChat database remains a separate hands-on acceptance test.

### 3. Next implementation stages

1. macOS Apple Silicon: discover the running WeChat process and implement an explicit, permission-aware, versioned key-acquisition provider. Do not silently re-sign, patch, or modify the WeChat application; do not request root as an automatic prerequisite.
2. Validate candidate key material against each database independently; never assume one account-wide or global key.
3. Read the database schema and map contacts, sessions, message shards and media indexes using observed table/column signatures. A message shard may contain a separate message table for each conversation; discover these by schema signature rather than assuming one fixed table name.
4. Decode message content while preserving raw values and explicit unsupported-format gaps.
5. Add WAL-aware snapshot consistency and incremental change detection.
6. Add Windows x64 and macOS Intel key-acquisition providers against the same core interfaces.

## Format research notes

WeChat's public WCDB project describes a database framework based on SQLite and SQLCipher. Recent WeChat 4.x desktop research describes account-scoped `db_storage` directories, multiple database files, and per-database key material. The parser must therefore treat each database independently and must not assume one key opens every file. Schema details vary by app version; table/column signature inspection and explicit decode gaps are preferred over hard-coded assumptions.

Useful public technical references:

- Tencent WCDB: https://github.com/Tencent/wcdb
- WeChat 4.x database layout research: https://dev.to/liusheng22/wechat-4x-on-desktop-the-local-database-format-explained-28g3
- Database schema compatibility notes: https://github.com/bojieli/greenbubbles/blob/main/docs/WECHAT_DATABASE_FORMAT.md
- rusqlite SQLCipher build features: https://github.com/rusqlite/rusqlite

These references are for format and interoperability research only. wxflow's implementation is maintained independently; incompatible third-party source code and binaries are not copied into the project.
