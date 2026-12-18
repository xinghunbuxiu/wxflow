//! Read-only SQLite / SQLCipher access for wxflow's native WeChat reader.
//!
//! Keys are supplied by the platform-specific key acquisition layer and are
//! never persisted here. This module validates the key by reading the schema
//! and permanently enables SQLite query_only mode before returning a handle.

use rusqlite::{Connection, OpenFlags};
use std::{
    fmt,
    fs::File,
    io::Read,
    path::Path,
};
use zeroize::{Zeroize, ZeroizeOnDrop};

const SQLITE_HEADER: &[u8; 16] = b"SQLite format 3\0";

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

/// Open a WeChat database without write permissions. SQLCipher 4 is used for
/// encrypted files; an absent or incorrect key fails during schema validation.
pub fn open_readonly_database(
    path: &Path,
    key: Option<&DatabaseKey>,
) -> Result<Connection, String> {
    let format = detect_format(path)?;
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ).map_err(|error| format!("只读打开数据库失败: {error}"))?;

    if format == DatabaseFormat::EncryptedOrUnknown {
        let key = key.ok_or_else(|| "该数据库需要独立密钥，当前尚未提供密钥".to_owned())?;
        let pragma = format!(
            "PRAGMA key = \"x'{}'\"; PRAGMA cipher_compatibility = 4;",
            key.hex()
        );
        connection.execute_batch(&pragma)
            .map_err(|error| format!("设置 SQLCipher 密钥失败: {error}"))?;
    }

    connection.execute_batch("PRAGMA query_only = ON; PRAGMA trusted_schema = OFF;")
        .map_err(|error| format!("启用数据库只读保护失败: {error}"))?;

    connection.query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get::<_, i64>(0))
        .map_err(|error| format!("数据库格式或密钥校验失败: {error}"))?;
    Ok(connection)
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

    fn temp_db() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("wxflow-sqlcipher-{}.db", uuid::Uuid::new_v4()))
    }

    #[test]
    fn plaintext_database_opens_query_only_and_schema_is_inspectable() {
        let path = temp_db();
        {
            let connection = Connection::open(&path).unwrap();
            connection.execute_batch("CREATE TABLE Contact(id INTEGER PRIMARY KEY, username TEXT NOT NULL);").unwrap();
        }
        let connection = open_readonly_database(&path, None).unwrap();
        let schema = inspect_schema(&connection).unwrap();
        assert_eq!(schema.len(), 1);
        assert_eq!(schema[0].name, "Contact");
        assert_eq!(schema[0].columns[1].name, "username");
        assert!(connection.execute("INSERT INTO Contact(username) VALUES ('x')", []).is_err());
        drop(connection);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn encrypted_database_requires_a_valid_per_database_key() {
        let path = temp_db();
        let bytes = [0x42u8; 32];
        let key = DatabaseKey::from_bytes(bytes);
        {
            let connection = Connection::open(&path).unwrap();
            connection.execute_batch(&format!(
                "PRAGMA key = \"x'{}'\"; PRAGMA cipher_compatibility = 4; CREATE TABLE Message(id INTEGER PRIMARY KEY, content TEXT);",
                key.hex()
            )).unwrap();
        }
        assert!(open_readonly_database(&path, None).is_err());
        let connection = open_readonly_database(&path, Some(&key)).unwrap();
        assert_eq!(inspect_schema(&connection).unwrap()[0].name, "Message");
        drop(connection);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn wrong_encryption_key_is_rejected() {
        let path = temp_db();
        let key = DatabaseKey::from_bytes([0x11u8; 32]);
        let wrong = DatabaseKey::from_bytes([0x22u8; 32]);
        {
            let connection = Connection::open(&path).unwrap();
            connection.execute_batch(&format!(
                "PRAGMA key = \"x'{}'\"; PRAGMA cipher_compatibility = 4; CREATE TABLE Secret(value TEXT);",
                key.hex()
            )).unwrap();
        }
        assert!(open_readonly_database(&path, Some(&wrong)).is_err());
        fs::remove_file(path).unwrap();
    }
}
