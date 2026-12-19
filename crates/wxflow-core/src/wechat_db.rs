//! Read-only SQLite / SQLCipher access for wxflow's native WeChat reader.
//!
//! Source files are first copied with their WAL sidecar into a wxflow-owned
//! snapshot directory. SQLite may create/update its -shm file only inside that
//! cache. The original WeChat directory is never opened by this module.

use rusqlite::{Connection, OpenFlags};
use std::{
    fmt,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    time::SystemTime,
};
use zeroize::{Zeroize, ZeroizeOnDrop};

const SQLITE_HEADER: &[u8; 16] = b"SQLite format 3\0";
const SNAPSHOT_ATTEMPTS: usize = 4;
/// SQLCipher 4 compatibility profile KDF iterations used by WeChat 4.x.
pub const SQLCIPHER_KDF_ROUNDS: u32 = 256_000;

#[derive(Zeroize, ZeroizeOnDrop)]
pub struct DatabaseKey([u8; 32]);

impl DatabaseKey {
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    fn hex(&self) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut output = String::with_capacity(64);
        for byte in self.0 {
            output.push(HEX[(byte >> 4) as usize] as char);
            output.push(HEX[(byte & 0x0f) as usize] as char);
        }
        output
    }

    fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

/// PBKDF2-HMAC-SHA512 as used by SQLCipher 4 (and WeChat 4.x) to turn the
/// 32-byte account passphrase plus a database's 16-byte header salt into the
/// per-database raw encryption key.
fn pbkdf2_hmac_sha512(password: &[u8], salt: &[u8], rounds: u32, output: &mut [u8]) {
    use hmac::{Hmac, Mac};
    use sha2::Sha512;

    const HASH_LEN: usize = 64;
    if rounds == 0 {
        return;
    }
    let mut block_index: u32 = 1;
    let mut offset = 0usize;
    while offset < output.len() {
        let mut mac = <Hmac<Sha512> as Mac>::new_from_slice(password)
            .expect("HMAC-SHA512 accepts keys of any length");
        mac.update(salt);
        mac.update(&block_index.to_be_bytes());
        let mut u = mac.finalize().into_bytes();
        let mut accumulator = u;
        for _ in 1..rounds {
            let mut mac = <Hmac<Sha512> as Mac>::new_from_slice(password)
                .expect("HMAC-SHA512 accepts keys of any length");
            mac.update(&u);
            u = mac.finalize().into_bytes();
            for (slot, byte) in accumulator.iter_mut().zip(u.iter()) {
                *slot ^= *byte;
            }
        }
        let take = (output.len() - offset).min(HASH_LEN);
        output[offset..offset + take].copy_from_slice(&accumulator[..take]);
        offset += take;
        block_index = block_index.wrapping_add(1);
    }
}

/// Derive the per-database raw SQLCipher key from the account passphrase and
/// the 16-byte salt stored at the head of the encrypted database file.
pub fn derive_database_key(passphrase: &DatabaseKey, salt: &[u8; 16]) -> DatabaseKey {
    derive_database_key_with_rounds(passphrase, salt, SQLCIPHER_KDF_ROUNDS)
}

pub fn derive_database_key_with_rounds(
    passphrase: &DatabaseKey,
    salt: &[u8; 16],
    rounds: u32,
) -> DatabaseKey {
    let mut derived = [0u8; 32];
    pbkdf2_hmac_sha512(passphrase.as_bytes(), salt, rounds, &mut derived);
    DatabaseKey::from_bytes(derived)
}

fn read_database_salt(path: &Path) -> Result<[u8; 16], String> {
    let mut salt = [0u8; 16];
    let mut file = File::open(path).map_err(|error| format!("无法打开数据库文件: {error}"))?;
    file.read_exact(&mut salt)
        .map_err(|error| format!("数据库文件头不完整: {error}"))?;
    Ok(salt)
}

impl fmt::Debug for DatabaseKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("DatabaseKey([REDACTED])")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatabaseFormat {
    PlainSqlite,
    EncryptedOrUnknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableColumn {
    pub name: String,
    pub declared_type: String,
    pub not_null: bool,
    pub primary_key_position: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableSchema {
    pub name: String,
    pub columns: Vec<TableColumn>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileStamp {
    length: u64,
    modified: Option<SystemTime>,
    created: Option<SystemTime>,
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
}

fn file_stamp(path: &Path) -> Result<Option<FileStamp>, String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            Err("拒绝快照符号链接数据库或 WAL 文件".to_owned())
        }
        Ok(metadata) if !metadata.is_file() => {
            Err("数据库或 WAL 路径不是普通文件".to_owned())
        }
        Ok(metadata) => {
            #[cfg(unix)]
            use std::os::unix::fs::MetadataExt;
            Ok(Some(FileStamp {
                length: metadata.len(),
                modified: metadata.modified().ok(),
                created: metadata.created().ok(),
                #[cfg(unix)]
                device: metadata.dev(),
                #[cfg(unix)]
                inode: metadata.ino(),
            }))
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("读取数据库文件状态失败: {error}")),
    }
}

fn wal_path(database_path: &Path) -> PathBuf {
    let mut value = database_path.as_os_str().to_os_string();
    value.push("-wal");
    PathBuf::from(value)
}

/// A stable best-effort copy of a database and its WAL. The temporary
/// directory is private to wxflow and is deleted when the snapshot is dropped.
pub struct DatabaseSnapshot {
    path: PathBuf,
    directory: PathBuf,
}

impl DatabaseSnapshot {
    pub fn capture(source_path: &Path, cache_root: &Path) -> Result<Self, String> {
        let source_meta = fs::symlink_metadata(source_path)
            .map_err(|error| format!("读取微信数据库文件失败: {error}"))?;
        if source_meta.file_type().is_symlink() || !source_meta.is_file() {
            return Err("拒绝快照非普通数据库文件或符号链接".to_owned());
        }
        let source = source_path.canonicalize()
            .map_err(|error| format!("解析微信数据库路径失败: {error}"))?;
        fs::create_dir_all(cache_root)
            .map_err(|error| format!("创建 wxflow 数据快照目录失败: {error}"))?;
        let cache_meta = fs::symlink_metadata(cache_root)
            .map_err(|error| format!("读取 wxflow 快照目录状态失败: {error}"))?;
        if cache_meta.file_type().is_symlink() || !cache_meta.is_dir() {
            return Err("快照缓存根目录必须是普通目录，不能是符号链接".to_owned());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(cache_root, fs::Permissions::from_mode(0o700))
                .map_err(|error| format!("设置快照缓存根目录权限失败: {error}"))?;
        }
        let cache_root = cache_root.canonicalize()
            .map_err(|error| format!("解析 wxflow 数据快照目录失败: {error}"))?;
        if source.starts_with(&cache_root) {
            return Err("数据库快照源不能位于 wxflow 快照目录内".to_owned());
        }

        let source_wal = wal_path(&source);
        let file_name = source.file_name()
            .ok_or_else(|| "数据库文件缺少文件名".to_owned())?;
        for _ in 0..SNAPSHOT_ATTEMPTS {
            let database_before = file_stamp(&source)?
                .ok_or_else(|| "微信数据库文件已不存在".to_owned())?;
            let wal_before = file_stamp(&source_wal)?;
            let directory = cache_root.join(format!("snapshot-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&directory)
                .map_err(|error| format!("创建数据库快照目录失败: {error}"))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))
                    .map_err(|error| format!("设置数据库快照目录权限失败: {error}"))?;
            }
            let snapshot_path = directory.join(file_name);
            let copy_result = (|| -> Result<(), String> {
                fs::copy(&source, &snapshot_path)
                    .map_err(|error| format!("复制微信数据库失败: {error}"))?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&snapshot_path, fs::Permissions::from_mode(0o600))
                        .map_err(|error| format!("限制数据库快照文件权限失败: {error}"))?;
                }
                if wal_before.is_some() {
                    let snapshot_wal = wal_path(&snapshot_path);
                    fs::copy(&source_wal, &snapshot_wal)
                        .map_err(|error| format!("复制微信数据库 WAL 失败: {error}"))?;
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        fs::set_permissions(&snapshot_wal, fs::Permissions::from_mode(0o600))
                            .map_err(|error| format!("限制 WAL 快照文件权限失败: {error}"))?;
                    }
                }
                Ok(())
            })();
            if let Err(error) = copy_result {
                let _ = fs::remove_dir_all(&directory);
                // A disappearing/replaced WAL during copy is a normal concurrent-write
                // race. Retry only when the source stamps actually changed.
                let database_now = file_stamp(&source)?;
                let wal_now = file_stamp(&source_wal)?;
                if database_now.as_ref() != Some(&database_before) || wal_now != wal_before {
                    continue;
                }
                return Err(error);
            }

            let database_after = match file_stamp(&source) {
                Ok(stamp) => stamp,
                Err(error) => {
                    let _ = fs::remove_dir_all(&directory);
                    return Err(error);
                }
            };
            let wal_after = match file_stamp(&source_wal) {
                Ok(stamp) => stamp,
                Err(error) => {
                    let _ = fs::remove_dir_all(&directory);
                    return Err(error);
                }
            };
            if database_after.as_ref() == Some(&database_before)
                && wal_after == wal_before
            {
                return Ok(Self { path: snapshot_path, directory });
            }
            let _ = fs::remove_dir_all(&directory);
        }

        Err("微信数据库仍在变化，连续快照未能取得稳定副本；请稍后重试".to_owned())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for DatabaseSnapshot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

pub struct OpenedDatabase {
    connection: Connection,
    _snapshot: DatabaseSnapshot,
}

impl OpenedDatabase {
    pub fn connection(&self) -> &Connection {
        &self.connection
    }
}

pub fn detect_format(path: &Path) -> Result<DatabaseFormat, String> {
    let mut header = [0u8; 16];
    let mut file = File::open(path).map_err(|error| format!("无法打开数据库文件: {error}"))?;
    file.read_exact(&mut header).map_err(|error| format!("数据库文件头不完整: {error}"))?;
    Ok(if &header == SQLITE_HEADER {
        DatabaseFormat::PlainSqlite
    } else {
        DatabaseFormat::EncryptedOrUnknown
    })
}

/// Open only a wxflow-owned snapshot, never the live WeChat database path.
///
/// The snapshot itself is writable so SQLite can create and maintain its
/// private -shm sidecar for WAL reads. PRAGMA query_only=ON is applied before
/// any application query, so callers cannot mutate even the wxflow snapshot.
fn apply_sqlcipher_key(connection: &Connection, key: &DatabaseKey) -> Result<(), String> {
    let mut key_hex = key.hex();
    let mut pragma = format!(
        "PRAGMA key = \"x'{}'\"; PRAGMA cipher_compatibility = 4;",
        key_hex
    );
    key_hex.zeroize();
    let pragma_result = connection.execute_batch(&pragma);
    pragma.zeroize();
    pragma_result.map_err(|error| format!("设置 SQLCipher 密钥失败: {error}"))?;
    connection
        .execute_batch("PRAGMA query_only = ON; PRAGMA trusted_schema = OFF;")
        .map_err(|error| format!("启用数据库只读保护失败: {error}"))?;
    connection
        .query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get::<_, i64>(0))
        .map_err(|error| format!("数据库格式或密钥校验失败: {error}"))?;
    Ok(())
}

fn open_snapshot_connection(path: &Path) -> Result<Connection, String> {
    Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|error| format!("只读打开数据库快照失败: {error}"))
}

pub fn open_snapshot_readonly(
    snapshot: DatabaseSnapshot,
    key: Option<&DatabaseKey>,
) -> Result<OpenedDatabase, String> {
    open_snapshot_with_rounds(snapshot, key, SQLCIPHER_KDF_ROUNDS)
}

fn open_snapshot_with_rounds(
    snapshot: DatabaseSnapshot,
    key: Option<&DatabaseKey>,
    kdf_rounds: u32,
) -> Result<OpenedDatabase, String> {
    let format = detect_format(snapshot.path())?;

    if format == DatabaseFormat::EncryptedOrUnknown {
        let passphrase = key.ok_or_else(|| "该数据库需要独立密钥，当前尚未提供密钥".to_owned())?;
        let salt = read_database_salt(snapshot.path())?;
        // WeChat 4.x keeps a 32-byte account passphrase and lets each
        // database derive its own raw SQLCipher key from its header salt.
        // Also accept an already-derived raw per-database key so keys from
        // other tooling keep working.
        let derived = derive_database_key_with_rounds(passphrase, &salt, kdf_rounds);
        let mut last_error = None;
        for candidate in [&derived, passphrase] {
            let connection = open_snapshot_connection(snapshot.path())?;
            match apply_sqlcipher_key(&connection, candidate) {
                Ok(()) => {
                    return Ok(OpenedDatabase {
                        connection,
                        _snapshot: snapshot,
                    });
                }
                Err(error) => last_error = Some(error),
            }
        }
        return Err(last_error.unwrap_or_else(|| "无法使用密钥打开数据库".to_owned()));
    }

    let connection = open_snapshot_connection(snapshot.path())?;
    connection
        .execute_batch("PRAGMA query_only = ON; PRAGMA trusted_schema = OFF;")
        .map_err(|error| format!("启用数据库只读保护失败: {error}"))?;
    connection
        .query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get::<_, i64>(0))
        .map_err(|error| format!("数据库格式或密钥校验失败: {error}"))?;
    Ok(OpenedDatabase { connection, _snapshot: snapshot })
}

/// Inspect table and column names without reading message contents.
pub fn inspect_schema(connection: &Connection) -> Result<Vec<TableSchema>, String> {
    let mut statement = connection.prepare(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name"
    ).map_err(|error| format!("读取数据库表目录失败: {error}"))?;
    let names = statement.query_map([], |row| row.get::<_, String>(0))
        .map_err(|error| format!("查询数据库表目录失败: {error}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("解析数据库表目录失败: {error}"))?;

    let mut schemas = Vec::with_capacity(names.len());
    for name in names {
        let escaped = name.replace('"', "\"\"");
        let sql = format!("PRAGMA table_info(\"{escaped}\")");
        let mut columns_statement = connection.prepare(&sql)
            .map_err(|error| format!("读取表 {name} 的字段失败: {error}"))?;
        let columns = columns_statement.query_map([], |row| {
            Ok(TableColumn {
                name: row.get(1)?,
                declared_type: row.get(2)?,
                not_null: row.get::<_, i64>(3)? != 0,
                primary_key_position: row.get(5)?,
            })
        }).map_err(|error| format!("查询表 {name} 的字段失败: {error}"))?
          .collect::<Result<Vec<_>, _>>()
          .map_err(|error| format!("解析表 {name} 的字段失败: {error}"))?;
        schemas.push(TableSchema { name, columns });
    }
    Ok(schemas)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_root() -> PathBuf {
        let path = std::env::temp_dir().join(format!("wxflow-sqlcipher-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn plaintext_snapshot_opens_query_only_and_inspects_schema() {
        let root = temp_root();
        let source = root.join("source.db");
        let cache = root.join("cache");
        let source_connection = Connection::open(&source).unwrap();
        source_connection.execute_batch(
            "PRAGMA journal_mode=WAL; CREATE TABLE Contact(id INTEGER PRIMARY KEY, username TEXT NOT NULL); INSERT INTO Contact(username) VALUES ('alice');"
        ).unwrap();
        assert!(wal_path(&source).exists());
        let snapshot = DatabaseSnapshot::capture(&source, &cache).unwrap();
        assert_ne!(snapshot.path(), source.as_path());
        let opened = open_snapshot_readonly(snapshot, None).unwrap();
        let schema = inspect_schema(opened.connection()).unwrap();
        assert_eq!(schema.len(), 1);
        assert_eq!(schema[0].name, "Contact");
        assert_eq!(schema[0].columns[1].name, "username");
        let count: i64 = opened.connection().query_row("SELECT count(*) FROM Contact", [], |row| row.get(0)).unwrap();
        assert_eq!(count, 1);
        assert!(opened.connection().execute("INSERT INTO Contact(username) VALUES ('x')", []).is_err());
        drop(opened);
        drop(source_connection);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn encrypted_snapshot_requires_a_valid_per_database_key() {
        let root = temp_root();
        let source = root.join("message_0.db");
        let cache = root.join("cache");
        let key = DatabaseKey::from_bytes([0x42u8; 32]);
        {
            let connection = Connection::open(&source).unwrap();
            connection.execute_batch(&format!(
                "PRAGMA key = \"x'{}'\"; PRAGMA cipher_compatibility = 4; CREATE TABLE Message(id INTEGER PRIMARY KEY, content TEXT);",
                key.hex()
            )).unwrap();
        }
        let snapshot = DatabaseSnapshot::capture(&source, &cache).unwrap();
        assert!(open_snapshot_readonly(snapshot, None).is_err());
        let snapshot = DatabaseSnapshot::capture(&source, &cache).unwrap();
        let opened = open_snapshot_readonly(snapshot, Some(&key)).unwrap();
        assert_eq!(inspect_schema(opened.connection()).unwrap()[0].name, "Message");
        drop(opened);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn wrong_encryption_key_is_rejected() {
        let root = temp_root();
        let source = root.join("message_0.db");
        let cache = root.join("cache");
        let key = DatabaseKey::from_bytes([0x11u8; 32]);
        let wrong = DatabaseKey::from_bytes([0x22u8; 32]);
        {
            let connection = Connection::open(&source).unwrap();
            connection.execute_batch(&format!(
                "PRAGMA key = \"x'{}'\"; PRAGMA cipher_compatibility = 4; CREATE TABLE Secret(value TEXT);",
                key.hex()
            )).unwrap();
        }
        let snapshot = DatabaseSnapshot::capture(&source, &cache).unwrap();
        assert!(open_snapshot_readonly(snapshot, Some(&wrong)).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn pbkdf2_hmac_sha512_matches_rfc_vectors() {
        let mut output = [0u8; 64];
        pbkdf2_hmac_sha512(b"password", b"salt", 1, &mut output);
        let expected = "867f70cf1ade02cff3752599a3a53dc4af34c7a669815ae5d513554e1c8cf252\
                        c02d470a285a0501bad999bfe943c08f050235d7d68b1da55e63f73b60a57fce";
        assert_eq!(hex(&output), expected);
        let mut short = [0u8; 32];
        pbkdf2_hmac_sha512(b"password", b"salt", 2, &mut short);
        assert_eq!(
            hex(&short),
            "e1d9c16aa681708a45f5c7c4e215ceb66e011a2e9f0040713f18aefdb866d53c"
        );
    }

    #[test]
    fn opens_database_with_account_passphrase_derived_per_salt() {
        let root = temp_root();
        let source = root.join("message_0.db");
        let cache = root.join("cache");
        let passphrase = DatabaseKey::from_bytes([0x33u8; 32]);
        let salt = [0x11u8; 16];
        let rounds = 2u32;
        let derived = derive_database_key_with_rounds(&passphrase, &salt, rounds);
        {
            let connection = Connection::open(&source).unwrap();
            connection
                .execute_batch(&format!(
                    "PRAGMA key = \"x'{}{}'\"; PRAGMA cipher_compatibility = 4; CREATE TABLE Message(id INTEGER PRIMARY KEY, content TEXT);",
                    derived.hex(),
                    hex(&salt)
                ))
                .unwrap();
        }
        assert_eq!(fs::read(&source).unwrap()[..16], salt);
        let snapshot = DatabaseSnapshot::capture(&source, &cache).unwrap();
        let opened = open_snapshot_with_rounds(snapshot, Some(&passphrase), rounds).unwrap();
        assert_eq!(inspect_schema(opened.connection()).unwrap()[0].name, "Message");
        drop(opened);
        fs::remove_dir_all(root).unwrap();
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn snapshot_rejects_symlink_wal_sidecars() {
        let root = temp_root();
        let source = root.join("message.db");
        fs::write(&source, SQLITE_HEADER).unwrap();
        #[cfg(unix)]
        {
            let target = root.join("real-wal");
            fs::write(&target, b"wal").unwrap();
            let wal = wal_path(&source);
            std::os::unix::fs::symlink(&target, &wal).unwrap();
            assert!(DatabaseSnapshot::capture(&source, &root.join("cache")).is_err());
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn snapshot_rejects_symlink_cache_root() {
        let root = temp_root();
        let source = root.join("message.db");
        let actual_cache = root.join("actual-cache");
        let cache_link = root.join("cache-link");
        fs::write(&source, SQLITE_HEADER).unwrap();
        fs::create_dir(&actual_cache).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&actual_cache, &cache_link).unwrap();
            assert!(DatabaseSnapshot::capture(&source, &cache_link).is_err());
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn snapshot_rejects_symlink_sources() {
        let root = temp_root();
        let source = root.join("real.db");
        fs::write(&source, SQLITE_HEADER).unwrap();
        #[cfg(unix)]
        {
            let link = root.join("link.db");
            std::os::unix::fs::symlink(&source, &link).unwrap();
            assert!(DatabaseSnapshot::capture(&link, &root.join("cache")).is_err());
        }
        fs::remove_dir_all(root).unwrap();
    }
}
