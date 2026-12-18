//! Version-neutral parsing and database binding for key candidates.
//!
//! Platform-specific key acquisition is intentionally separate. A candidate
//! is never accepted account-wide: its embedded database salt must match the
//! first 16 bytes of the exact database file before it can be used.

use std::{
    fmt,
    fs::File,
    io::Read,
    path::Path,
};

use crate::wechat_db::DatabaseKey;
use zeroize::Zeroize;

pub struct DatabaseKeyCandidate {
    key: DatabaseKey,
    salt: Option<[u8; 16]>,
}

impl fmt::Debug for DatabaseKeyCandidate {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("DatabaseKeyCandidate([REDACTED])")
    }
}

impl DatabaseKeyCandidate {
    /// Parse either a 32-byte raw WeChat database passphrase (64 hex chars),
    /// or an observed in-memory token containing that key plus a 16-byte
    /// database salt (96 hex chars, optionally wrapped as x'...').
    ///
    /// The 64-char form is the normal key db output: SQLCipher derives the
    /// page-encryption and HMAC keys from it using the salt in each DB header.
    pub fn parse(token: &str) -> Result<Self, String> {
        let token = token.trim();
        let token = if (token.starts_with("x'") || token.starts_with("X'"))
            && token.ends_with('\'')
        {
            &token[2..token.len() - 1]
        } else {
            token
        };
        if !token.is_ascii() || !matches!(token.len(), 64 | 96) {
            return Err("密钥候选格式无效：预期 64 位原始密钥或 96 位密钥加数据库盐值".to_owned());
        }

        let mut decoded = Vec::with_capacity(token.len() / 2);
        for index in (0..token.len()).step_by(2) {
            match u8::from_str_radix(&token[index..index + 2], 16) {
                Ok(byte) => decoded.push(byte),
                Err(_) => {
                    decoded.zeroize();
                    return Err("密钥候选包含非十六进制字符".to_owned());
                }
            }
        }

        let mut key = [0u8; 32];
        key.copy_from_slice(&decoded[..32]);
        let salt = if decoded.len() == 48 {
            let mut value = [0u8; 16];
            value.copy_from_slice(&decoded[32..]);
            Some(value)
        } else {
            None
        };
        decoded.zeroize();
        let database_key = DatabaseKey::from_bytes(key);
        key.zeroize();

        Ok(Self { key: database_key, salt })
    }

    pub fn matches_database(&self, database_path: &Path) -> Result<bool, String> {
        let Some(expected_salt) = self.salt else {
            // A raw passphrase is valid input for each DB; SQLCipher still
            // authenticates each database independently when opening it.
            return Ok(true);
        };
        let mut file = File::open(database_path)
            .map_err(|error| format!("读取数据库头失败: {error}"))?;
        let mut database_salt = [0u8; 16];
        file.read_exact(&mut database_salt)
            .map_err(|error| format!("数据库头不完整: {error}"))?;
        Ok(database_salt == expected_salt)
    }

    pub fn into_database_key(self) -> DatabaseKey {
        self.key
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn parses_and_binds_candidate_to_exact_database_salt() {
        let token = format!("x'{}{}'", "11".repeat(32), "a5".repeat(16));
        let candidate = DatabaseKeyCandidate::parse(&token).unwrap();
        let path = std::env::temp_dir().join(format!("wxflow-key-{}.db", uuid::Uuid::new_v4()));
        fs::write(&path, [vec![0xA5u8; 16], vec![0u8; 64]].concat()).unwrap();
        assert!(candidate.matches_database(&path).unwrap());
        let key = candidate.into_database_key();
        assert_eq!(format!("{key:?}"), "DatabaseKey([REDACTED])");
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn parses_raw_64_hex_passphrase_without_salt_binding() {
        let candidate = DatabaseKeyCandidate::parse(&"11".repeat(32)).unwrap();
        let path = std::env::temp_dir().join(format!("wxflow-raw-key-{}.db", uuid::Uuid::new_v4()));
        fs::write(&path, [vec![0xA5u8; 16], vec![0u8; 64]].concat()).unwrap();
        assert!(candidate.matches_database(&path).unwrap());
        let _key = candidate.into_database_key();
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn rejects_malformed_and_wrong_database_candidates() {
        assert!(DatabaseKeyCandidate::parse("not-a-key").is_err());
        assert!(DatabaseKeyCandidate::parse(&"zz".repeat(48)).is_err());
        let candidate = DatabaseKeyCandidate::parse(&format!("{}{}", "00".repeat(32), "11".repeat(16))).unwrap();
        let path = std::env::temp_dir().join(format!("wxflow-key-mismatch-{}.db", uuid::Uuid::new_v4()));
        fs::write(&path, [vec![0x22u8; 16], vec![0u8; 64]].concat()).unwrap();
        assert!(!candidate.matches_database(&path).unwrap());
        fs::remove_file(path).unwrap();
    }
}
