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
    salt: [u8; 16],
}

impl fmt::Debug for DatabaseKeyCandidate {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("DatabaseKeyCandidate([REDACTED])")
    }
}

impl DatabaseKeyCandidate {
    /// Parse the observed WeChat raw-key token: 64 hex chars of key followed
    /// by 32 hex chars of database salt, optionally wrapped as x'...'.
    pub fn parse(token: &str) -> Result<Self, String> {
        let token = token.trim();
        let token = if (token.starts_with("x'") || token.starts_with("X'"))
            && token.ends_with('\'')
        {
            &token[2..token.len() - 1]
        } else {
            token
        };
        if token.len() != 96 || !token.is_ascii() {
            return Err("密钥候选格式无效：预期 96 位十六进制数据".to_owned());
        }

        let mut decoded = [0u8; 48];
        for (index, byte) in decoded.iter_mut().enumerate() {
            let offset = index * 2;
            let pair = &token[offset..offset + 2];
            *byte = u8::from_str_radix(pair, 16)
                .map_err(|_| "密钥候选包含非十六进制字符".to_owned())?;
        }

        let mut key = [0u8; 32];
        key.copy_from_slice(&decoded[..32]);
        let mut salt = [0u8; 16];
        salt.copy_from_slice(&decoded[32..]);
        decoded.fill(0);
        let database_key = DatabaseKey::from_bytes(key);
        key.zeroize();

        Ok(Self {
            key: database_key,
            salt,
        })
    }

    pub fn matches_database(&self, database_path: &Path) -> Result<bool, String> {
        let mut file = File::open(database_path)
            .map_err(|error| format!("读取数据库头失败: {error}"))?;
        let mut database_salt = [0u8; 16];
        file.read_exact(&mut database_salt)
            .map_err(|error| format!("数据库头不完整: {error}"))?;
        Ok(database_salt == self.salt)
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
