//! wxflow-owned, read-only discovery of local WeChat data.
//!
//! This module deliberately does not depend on another WeChat bridge or CLI.
//! Discovery only inventories files; it never opens a database for writing,
//! reads process memory, or changes WeChat state.

use serde::Serialize;
use std::{
    env,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

const SQLITE_HEADER: &[u8; 16] = b"SQLite format 3\0";
const MAX_DATABASE_FILES: usize = 10_000;
const MAX_SCAN_DEPTH: usize = 5;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WeChatAccountDiscovery {
    pub account_id: String,
    pub account_path: String,
    pub db_storage_path: String,
    pub databases: Vec<WeChatDatabaseFile>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WeChatDatabaseFile {
    pub relative_path: String,
    pub category: String,
    pub size_bytes: u64,
    pub modified_unix_seconds: Option<u64>,
    pub format: DatabaseFileFormat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DatabaseFileFormat {
    PlainSqlite,
    EncryptedOrUnknown,
    Unreadable,
}

/// Discover account directories in the standard platform locations.
pub fn discover_accounts() -> Result<Vec<WeChatAccountDiscovery>, String> {
    discover_accounts_from_roots(&default_data_roots())
}

/// Exposed for deterministic tests and explicit future user-selected roots.
pub fn discover_accounts_from_roots(
    roots: &[PathBuf],
) -> Result<Vec<WeChatAccountDiscovery>, String> {
    let mut accounts = Vec::new();
    let mut seen = std::collections::HashSet::new();

    for root in roots {
        if !root.is_dir() {
            continue;
        }
        let entries = match fs::read_dir(root) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(_) => continue,
            };
            if !file_type.is_dir() || file_type.is_symlink() {
                continue;
            }
            let db_storage = path.join("db_storage");
            if !db_storage.is_dir() {
                continue;
            }
            let canonical = match path.canonicalize() {
                Ok(path) => path,
                Err(_) => continue,
            };
            if !seen.insert(canonical.clone()) {
                continue;
            }
            let account_id = path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let databases = inventory_databases(&canonical, &db_storage)?;
            accounts.push(WeChatAccountDiscovery {
                account_id,
                account_path: canonical.to_string_lossy().into_owned(),
                db_storage_path: db_storage.canonicalize()
                    .unwrap_or(db_storage)
                    .to_string_lossy().into_owned(),
                databases,
            });
        }
    }

    accounts.sort_by(|a, b| a.account_id.cmp(&b.account_id));
    Ok(accounts)
}

fn default_data_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(home) = home_dir() {
        #[cfg(target_os = "macos")]
        {
            roots.push(home.join(
                "Library/Containers/com.tencent.xinWeChat/Data/Documents/xwechat_files",
            ));
            roots.push(home.join("Documents/xwechat_files"));
        }
        #[cfg(target_os = "windows")]
        {
            roots.push(home.join("Documents/xwechat_files"));
            roots.push(home.join("Documents/WeChat Files"));
            roots.push(home.join("xwechat_files"));
            roots.push(home.join("WeChat Files"));
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            roots.push(home.join("Documents/xwechat_files"));
            roots.push(home.join("xwechat_files"));
        }
    }
    roots
}

fn home_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        env::var_os("USERPROFILE").map(PathBuf::from)
    }
    #[cfg(not(target_os = "windows"))]
    {
        env::var_os("HOME").map(PathBuf::from)
    }
}

fn inventory_databases(
    account_root: &Path,
    db_storage: &Path,
) -> Result<Vec<WeChatDatabaseFile>, String> {
    let canonical_storage = db_storage.canonicalize()
        .map_err(|error| format!("无法读取微信数据库目录: {error}"))?;
    let mut pending = vec![(canonical_storage.clone(), 0usize)];
    let mut files = Vec::new();

    while let Some((directory, depth)) = pending.pop() {
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(_) => continue,
            };
            if file_type.is_symlink() {
                continue;
            }
            if file_type.is_dir() && depth < MAX_SCAN_DEPTH {
                pending.push((path, depth + 1));
                continue;
            }
            if !file_type.is_file()
                || !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("db"))
            {
                continue;
            }
            if files.len() >= MAX_DATABASE_FILES {
                return Err("微信数据库文件数量超过安全扫描上限".to_owned());
            }
            let canonical_file = match path.canonicalize() {
                Ok(path) if path.starts_with(&canonical_storage) => path,
                _ => continue,
            };
            let metadata = match fs::metadata(&canonical_file) {
                Ok(metadata) => metadata,
                Err(_) => continue,
            };
            let relative_path = canonical_file.strip_prefix(account_root)
                .unwrap_or(&canonical_file)
                .to_string_lossy().replace('\\', "/");
            let modified_unix_seconds = metadata.modified().ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map(|duration| duration.as_secs());
            files.push(WeChatDatabaseFile {
                category: classify_database(&relative_path),
                relative_path,
                size_bytes: metadata.len(),
                modified_unix_seconds,
                format: inspect_header(&canonical_file),
            });
        }
    }

    files.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    Ok(files)
}

fn inspect_header(path: &Path) -> DatabaseFileFormat {
    let mut header = [0u8; 16];
    let Ok(mut file) = File::open(path) else {
        return DatabaseFileFormat::Unreadable;
    };
    if file.read_exact(&mut header).is_err() {
        return DatabaseFileFormat::Unreadable;
    }
    if &header == SQLITE_HEADER {
        DatabaseFileFormat::PlainSqlite
    } else {
        // A non-SQLite header is not proof of encryption. Key validation and
        // format identification happen in the database engine, not discovery.
        DatabaseFileFormat::EncryptedOrUnknown
    }
}

fn classify_database(relative_path: &str) -> String {
    let normalized = relative_path.to_ascii_lowercase();
    let file_name = Path::new(relative_path)
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let haystack = format!("{normalized}/{file_name}");
    for (needle, category) in [
        ("message", "message"),
        ("contact", "contact"),
        ("session", "session"),
        ("media", "media"),
        ("sns", "moments"),
        ("favorite", "favorite"),
        ("emoticon", "emoticon"),
        ("head_image", "avatar"),
        ("hardlink", "file_index"),
        ("bizchat", "business_chat"),
    ] {
        if haystack.contains(needle) {
            return category.to_owned();
        }
    }
    "other".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp_root() -> PathBuf {
        let path = env::temp_dir().join(format!("wxflow-discovery-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn discovers_multiple_accounts_and_classifies_database_headers() {
        let root = temp_root();
        for account in ["wxid_alpha", "wxid_beta"] {
            let db_dir = root.join(account).join("db_storage/message");
            fs::create_dir_all(&db_dir).unwrap();
            let mut plain = File::create(db_dir.join("message_0.db")).unwrap();
            plain.write_all(SQLITE_HEADER).unwrap();
            plain.write_all(&[0u8; 32]).unwrap();
            let mut encrypted = File::create(db_dir.join("message_1.db")).unwrap();
            encrypted.write_all(&[0xA5u8; 64]).unwrap();
        }

        let found = discover_accounts_from_roots(std::slice::from_ref(&root)).unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].account_id, "wxid_alpha");
        assert_eq!(found[0].databases.len(), 2);
        assert_eq!(found[0].databases[0].category, "message");
        assert_eq!(found[0].databases[0].format, DatabaseFileFormat::PlainSqlite);
        assert_eq!(found[0].databases[1].format, DatabaseFileFormat::EncryptedOrUnknown);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ignores_directories_without_db_storage_and_symlinked_accounts() {
        let root = temp_root();
        fs::create_dir_all(root.join("not-an-account")).unwrap();
        fs::create_dir_all(root.join("wxid_valid/db_storage")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("wxid_valid"), root.join("wxid_link")).unwrap();

        let found = discover_accounts_from_roots(std::slice::from_ref(&root)).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].account_id, "wxid_valid");
        fs::remove_dir_all(root).unwrap();
    }
}
