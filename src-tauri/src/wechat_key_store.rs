use std::{io::Write, path::Path};

use serde::{Deserialize, Serialize};

const SCHEMA_VERSION: u32 = 1;
const MAX_SAVED_KEYS: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedWeChatDatabaseKey {
    pub account_id: String,
    pub key_candidate: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedKeyFile {
    schema_version: u32,
    keys: Vec<SavedWeChatDatabaseKey>,
}

pub fn load(path: &Path) -> Result<Vec<SavedWeChatDatabaseKey>, String> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let bytes =
        std::fs::read(path).map_err(|error| format!("无法读取本机微信数据库密钥：{error}"))?;
    if bytes.len() > 32 * 1024 {
        return Err("本机微信数据库密钥文件超过大小限制".to_owned());
    }
    let stored: SavedKeyFile = serde_json::from_slice(&bytes)
        .map_err(|error| format!("本机微信数据库密钥文件格式无效：{error}"))?;
    if stored.schema_version != SCHEMA_VERSION {
        return Err(format!(
            "不支持的本机微信数据库密钥格式版本：{}",
            stored.schema_version
        ));
    }
    if stored.keys.len() > MAX_SAVED_KEYS {
        return Err("本机微信数据库密钥数量超过限制".to_owned());
    }
    for key in &stored.keys {
        validate_entry(key)?;
    }
    Ok(stored.keys)
}

pub fn upsert(path: &Path, account_id: &str, key_candidate: &str) -> Result<(), String> {
    let entry = SavedWeChatDatabaseKey {
        account_id: account_id.trim().to_owned(),
        key_candidate: key_candidate.trim().to_owned(),
    };
    validate_entry(&entry)?;

    let mut keys = load(path)?;
    keys.retain(|saved| saved.account_id != entry.account_id);
    keys.push(entry);
    if keys.len() > MAX_SAVED_KEYS {
        return Err("本机微信数据库密钥数量超过限制".to_owned());
    }

    let parent = path
        .parent()
        .ok_or_else(|| "本机微信数据库密钥路径无效".to_owned())?;
    std::fs::create_dir_all(parent).map_err(|error| format!("无法创建本机密钥目录：{error}"))?;
    set_directory_permissions(parent)?;

    let stored = SavedKeyFile {
        schema_version: SCHEMA_VERSION,
        keys,
    };
    let bytes = serde_json::to_vec(&stored)
        .map_err(|error| format!("无法序列化本机微信数据库密钥：{error}"))?;
    let temporary = parent.join(format!(
        ".wechat-database-keys-{}.tmp",
        uuid::Uuid::new_v4().simple()
    ));
    let write_result = (|| {
        write_private_file(&temporary, &bytes)?;
        replace_file(&temporary, path)?;
        set_file_permissions(path)
    })();
    if write_result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    write_result
}

#[cfg(not(windows))]
fn replace_file(temporary: &Path, destination: &Path) -> Result<(), String> {
    std::fs::rename(temporary, destination)
        .map_err(|error| format!("无法原子更新本机微信数据库密钥：{error}"))
}

#[cfg(windows)]
fn replace_file(temporary: &Path, destination: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };

    let source: Vec<u16> = temporary
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let target: Vec<u16> = destination
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let moved = unsafe {
        MoveFileExW(
            source.as_ptr(),
            target.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if moved == 0 {
        Err(format!(
            "无法原子更新本机微信数据库密钥：{}",
            std::io::Error::last_os_error()
        ))
    } else {
        Ok(())
    }
}

fn write_private_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .map_err(|error| format!("无法创建本机微信数据库密钥文件：{error}"))?;
    file.write_all(bytes)
        .map_err(|error| format!("无法写入本机微信数据库密钥：{error}"))?;
    file.sync_all()
        .map_err(|error| format!("无法同步本机微信数据库密钥：{error}"))
}

fn validate_entry(entry: &SavedWeChatDatabaseKey) -> Result<(), String> {
    if entry.account_id.trim().is_empty() || entry.account_id.len() > 512 {
        return Err("本机微信数据库密钥缺少有效账号标识".to_owned());
    }
    wxflow_core::wechat_keys::DatabaseKeyCandidate::parse(entry.key_candidate.trim())?;
    Ok(())
}

#[cfg(unix)]
fn set_directory_permissions(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
        .map_err(|error| format!("无法限制本机密钥目录权限：{error}"))
}

#[cfg(not(unix))]
fn set_directory_permissions(_path: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(unix)]
fn set_file_permissions(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|error| format!("无法限制本机密钥文件权限：{error}"))
}

#[cfg(not(unix))]
fn set_file_permissions(_path: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temporary_path() -> std::path::PathBuf {
        std::env::temp_dir()
            .join(format!(
                "wxflow-key-store-{}",
                uuid::Uuid::new_v4().simple()
            ))
            .join("wechat-database-keys.json")
    }

    #[test]
    fn missing_store_is_empty() {
        let path = temporary_path();
        assert_eq!(load(&path).unwrap(), Vec::new());
    }

    #[test]
    fn upsert_replaces_one_account_without_exposing_other_accounts() {
        let path = temporary_path();
        let first = "11".repeat(32);
        let replacement = "22".repeat(32);
        let second = "33".repeat(32);
        upsert(&path, "account-a", &first).unwrap();
        upsert(&path, "account-b", &second).unwrap();
        upsert(&path, "account-a", &replacement).unwrap();

        let keys = load(&path).unwrap();
        assert_eq!(keys.len(), 2);
        assert!(keys
            .iter()
            .any(|key| { key.account_id == "account-a" && key.key_candidate == replacement }));
        assert!(keys
            .iter()
            .any(|key| key.account_id == "account-b" && key.key_candidate == second));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
