//! Version-tolerant schema fingerprinting for WeChat 4.x databases.
//!
//! This module classifies structure only. It never reads message or contact
//! payloads, and unknown tables remain unknown instead of being guessed.

use serde::Serialize;

use crate::wechat_db::TableSchema;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DatabaseRole {
    ContactStore,
    SessionStore,
    MessageShard,
    MessageResourceStore,
    MediaStore,
    AuxiliaryStore,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TableRole {
    Message,
    Contact,
    ChatRoom,
    ChatRoomMember,
    Session,
    NameToIdMap,
    MessageResource,
    MessageResourceDetail,
    VoiceResource,
    Auxiliary,
    Unknown,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableClassification {
    pub table_name: String,
    pub role: TableRole,
    pub matched_columns: Vec<String>,
    pub missing_required_columns: Vec<String>,
    pub confidence: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseSchemaReport {
    pub relative_path: String,
    pub database_role: DatabaseRole,
    pub schema_fingerprint: String,
    pub tables: Vec<TableClassification>,
    pub unknown_table_count: usize,
}

fn normalized_columns(schema: &TableSchema) -> Vec<String> {
    schema.columns.iter().map(|column| column.name.to_ascii_lowercase()).collect()
}

fn has_all(columns: &[String], required: &[&str]) -> bool {
    required.iter().all(|name| columns.iter().any(|column| column.as_str() == *name))
}

fn has_any(columns: &[String], candidates: &[&str]) -> bool {
    candidates.iter().any(|name| columns.iter().any(|column| column.as_str() == *name))
}

fn classify_table(schema: &TableSchema) -> TableClassification {
    let name = schema.name.to_ascii_lowercase();
    let columns = normalized_columns(schema);
    let mut matched = Vec::new();
    let mut missing = Vec::new();

    let (role, confidence, required): (TableRole, &str, &[&str]) =
        if (name.starts_with("msg_") || name.starts_with("bizmsg_"))
            && has_all(&columns, &["local_id", "create_time"])
            && has_any(&columns, &["message_content", "compress_content"])
            && has_any(&columns, &["local_type", "type"])
        {
            (TableRole::Message, "strong_signature", &["local_id", "create_time"])
        } else if name.starts_with("chat_")
            && has_all(&columns, &["meslocalid", "createtime", "message"])
            && has_any(&columns, &["type", "des"])
        {
            (TableRole::Message, "legacy_signature", &["meslocalid", "createtime", "message"])
        } else if name == "contact"
            && has_any(&columns, &["username", "user_name"])
            && has_any(&columns, &["nickname", "remark", "alias"])
        {
            (TableRole::Contact, "strong_signature", &["username"])
        } else if name == "chat_room"
            && has_any(&columns, &["chatroomname", "username", "user_name"])
        {
            (TableRole::ChatRoom, "strong_signature", &[])
        } else if name == "chatroom_member"
            && has_any(&columns, &["chatroomname", "room_id"])
            && has_any(&columns, &["memberlist", "username", "member_id"])
        {
            (TableRole::ChatRoomMember, "strong_signature", &[])
        } else if name == "sessiontable"
            && has_any(&columns, &["username", "user_name", "session_id"])
            && has_any(&columns, &["last_timestamp", "last_msg_time", "sort_seq", "unread_count"])
        {
            (TableRole::Session, "strong_signature", &[])
        } else if matches!(name.as_str(), "name2id" | "chatname2id" | "sendername2id")
            && has_any(&columns, &["user_name", "username"])
        {
            (TableRole::NameToIdMap, "strong_signature", &[])
        } else if name == "messageresourceinfo"
            && has_all(&columns, &["message_id", "packed_info"])
        {
            (TableRole::MessageResource, "strong_signature", &["message_id", "packed_info"])
        } else if name == "messageresourcedetail"
            && has_all(&columns, &["resource_id", "data_index"])
        {
            (TableRole::MessageResourceDetail, "strong_signature", &["resource_id", "data_index"])
        } else if name == "voiceinfo"
            && has_any(&columns, &["voice_data", "data_index"])
        {
            (TableRole::VoiceResource, "strong_signature", &[])
        } else if is_fts_shadow_table(&name) {
            (TableRole::Auxiliary, "fts_support_table", &[])
        } else {
            (TableRole::Unknown, "unknown", &[])
        };

    for required_column in required {
        if columns.iter().any(|column| column.as_str() == *required_column) {
            matched.push((*required_column).to_owned());
        } else {
            missing.push((*required_column).to_owned());
        }
    }

    if required.is_empty() {
        matched = columns.iter().filter(|column| match role {
            TableRole::ChatRoom => ["chatroomname", "username", "user_name"].contains(&column.as_str()),
            TableRole::ChatRoomMember => ["chatroomname", "room_id", "memberlist", "username", "member_id"].contains(&column.as_str()),
            TableRole::Session => ["username", "user_name", "session_id", "last_timestamp", "last_msg_time", "sort_seq", "unread_count"].contains(&column.as_str()),
            TableRole::NameToIdMap => ["user_name", "username"].contains(&column.as_str()),
            TableRole::VoiceResource => ["voice_data", "data_index"].contains(&column.as_str()),
            _ => false,
        }).cloned().collect();
    }

    TableClassification {
        table_name: schema.name.clone(),
        role,
        matched_columns: matched,
        missing_required_columns: missing,
        confidence: confidence.to_owned(),
    }
}

fn is_fts_shadow_table(name: &str) -> bool {
    name.ends_with("_data")
        || name.ends_with("_idx")
        || name.ends_with("_content")
        || name.ends_with("_config")
        || name.ends_with("_docsize")
        || name.ends_with("_segdir")
        || name.ends_with("_segments")
}

fn classify_database(relative_path: &str, tables: &[TableClassification]) -> DatabaseRole {
    let path = relative_path.replace('\\', "/").to_ascii_lowercase();
    let has_role = |role| tables.iter().any(|table| table.role == role);

    if path.contains("/contact/") && has_role(TableRole::Contact) {
        DatabaseRole::ContactStore
    } else if path.contains("/session/") && has_role(TableRole::Session) {
        DatabaseRole::SessionStore
    } else if path.contains("/message/") && has_role(TableRole::Message) {
        DatabaseRole::MessageShard
    } else if path.contains("/message/") && has_role(TableRole::MessageResource) {
        DatabaseRole::MessageResourceStore
    } else if path.contains("/message/") && has_role(TableRole::VoiceResource) {
        DatabaseRole::MediaStore
    } else if path.contains("/message/") || path.contains("/contact/") || path.contains("/session/") {
        DatabaseRole::AuxiliaryStore
    } else {
        DatabaseRole::Unknown
    }
}

pub fn fingerprint_database(
    relative_path: impl Into<String>,
    schemas: &[TableSchema],
) -> DatabaseSchemaReport {
    let relative_path = relative_path.into();
    let mut tables: Vec<_> = schemas.iter().map(classify_table).collect();
    tables.sort_by(|left, right| left.table_name.cmp(&right.table_name));

    let database_role = classify_database(&relative_path, &tables);
    let signature = tables.iter()
        .map(|table| format!("{}:{:?}", table.table_name, table.role))
        .collect::<Vec<_>>()
        .join("|");
    let schema_fingerprint = format!("{:?}:{}", database_role, signature);
    let unknown_table_count = tables.iter().filter(|table| table.role == TableRole::Unknown).count();

    DatabaseSchemaReport {
        relative_path,
        database_role,
        schema_fingerprint,
        tables,
        unknown_table_count,
    }
}


/// Open one discovered database through a wxflow-owned snapshot, validate an
/// optional per-database key candidate, and return a structural-only report.
pub fn open_database_file(
    account_root: &std::path::Path,
    relative_path: &str,
    cache_root: &std::path::Path,
    key_candidate: Option<&str>,
) -> Result<crate::wechat_db::OpenedDatabase, String> {
    use std::path::Component;

    let account_root = account_root.canonicalize()
        .map_err(|error| format!("无法解析微信账号目录: {error}"))?;
    let relative = std::path::Path::new(relative_path);
    if relative.as_os_str().is_empty()
        || relative.components().any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err("数据库相对路径无效".to_owned());
    }

    let db_storage = account_root.join("db_storage").canonicalize()
        .map_err(|error| format!("无法解析微信数据库目录: {error}"))?;
    if !db_storage.starts_with(&account_root) {
        return Err("微信数据库目录越过账号目录边界".to_owned());
    }

    let mut unchecked_path = account_root.clone();
    for component in relative.components() {
        let Component::Normal(part) = component else {
            return Err("数据库相对路径包含不安全的路径段".to_owned());
        };
        unchecked_path.push(part);
        let metadata = std::fs::symlink_metadata(&unchecked_path)
            .map_err(|error| format!("检查数据库路径失败: {error}"))?;
        if metadata.file_type().is_symlink() {
            return Err("拒绝通过符号链接访问微信数据库".to_owned());
        }
    }
    if !unchecked_path.is_file() {
        return Err("指定路径不是普通数据库文件".to_owned());
    }
    let source_path = unchecked_path.canonicalize()
        .map_err(|error| format!("无法解析数据库文件: {error}"))?;
    if !source_path.starts_with(&db_storage) {
        return Err("数据库文件不在账号 db_storage 目录内".to_owned());
    }

    let snapshot = crate::wechat_db::DatabaseSnapshot::capture(&source_path, cache_root)?;
    let format = crate::wechat_db::detect_format(snapshot.path())?;
    let key = match (format, key_candidate) {
        (crate::wechat_db::DatabaseFormat::PlainSqlite, None) => None,
        (crate::wechat_db::DatabaseFormat::PlainSqlite, Some(_)) => {
            return Err("该文件已经是普通 SQLite，不应传入加密数据库密钥".to_owned());
        }
        (crate::wechat_db::DatabaseFormat::EncryptedOrUnknown, None) => {
            return Err("该数据库已加密或格式未知；需要匹配此数据库的密钥候选".to_owned());
        }
        (crate::wechat_db::DatabaseFormat::EncryptedOrUnknown, Some(candidate)) => {
            let candidate = crate::wechat_keys::DatabaseKeyCandidate::parse(candidate)?;
            if !candidate.matches_database(snapshot.path())? {
                return Err("密钥候选的数据库盐值与此文件不匹配".to_owned());
            }
            Some(candidate.into_database_key())
        }
    };

    crate::wechat_db::open_snapshot_readonly(snapshot, key.as_ref())
}

pub fn inspect_database_file(
    account_root: &std::path::Path,
    relative_path: &str,
    cache_root: &std::path::Path,
    key_candidate: Option<&str>,
) -> Result<DatabaseSchemaReport, String> {
    let opened = open_database_file(account_root, relative_path, cache_root, key_candidate)?;
    let schemas = crate::wechat_db::inspect_schema(opened.connection())?;
    Ok(fingerprint_database(relative_path.to_owned(), &schemas))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wechat_db::TableColumn;

    fn table(name: &str, columns: &[&str]) -> TableSchema {
        TableSchema {
            name: name.to_owned(),
            columns: columns.iter().map(|column| TableColumn {
                name: (*column).to_owned(),
                declared_type: "TEXT".to_owned(),
                not_null: false,
                primary_key_position: 0,
            }).collect(),
        }
    }

    #[test]
    fn fingerprints_message_shards_by_column_signature_not_fixed_table_name() {
        let report = fingerprint_database(
            "wxid_example/db_storage/message/message_0.db",
            &[
                table("Msg_abc123", &["local_id", "server_id", "local_type", "create_time", "message_content", "sort_seq"]),
                table("Msg_def456", &["local_id", "create_time", "message_content", "local_type"]),
                table("FtsIndex_data", &["id", "block"]),
                table("unrecognized_table", &["x", "y"]),
            ],
        );
        assert_eq!(report.database_role, DatabaseRole::MessageShard);
        assert_eq!(report.tables.iter().filter(|table| table.role == TableRole::Message).count(), 2);
        assert_eq!(report.unknown_table_count, 1);
        assert!(report.tables.iter().any(|table| table.role == TableRole::Auxiliary));
    }

    #[test]
    fn identifies_contact_and_session_stores_with_case_insensitive_columns() {
        let contact = fingerprint_database(
            "wxid_example/db_storage/contact/contact.db",
            &[table("contact", &["UserName", "NickName", "Remark"])],
        );
        assert_eq!(contact.database_role, DatabaseRole::ContactStore);

        let session = fingerprint_database(
            "wxid_example/db_storage/session/session.db",
            &[table("SessionTable", &["username", "last_timestamp", "unread_count"])],
        );
        assert_eq!(session.database_role, DatabaseRole::SessionStore);
    }

    #[test]
    fn does_not_misclassify_partial_message_table() {
        let report = fingerprint_database(
            "wxid_example/db_storage/message/message_0.db",
            &[table("Msg_not_ready", &["local_id", "create_time", "content"])],
        );
        assert_eq!(report.database_role, DatabaseRole::AuxiliaryStore);
        assert_eq!(report.tables[0].role, TableRole::Unknown);
    }

    #[test]
    fn legacy_chat_table_is_recognized_separately() {
        let report = fingerprint_database(
            "wxid_example/db_storage/message/message_0.db",
            &[table("Chat_abc", &["MesLocalID", "CreateTime", "Message", "Type", "Des"])],
        );
        assert_eq!(report.database_role, DatabaseRole::MessageShard);
        assert_eq!(report.tables[0].role, TableRole::Message);
        assert_eq!(report.tables[0].confidence, "legacy_signature");
    }

    #[test]
    fn inspects_plain_database_only_inside_account_storage() {
        let root = std::env::temp_dir().join(format!("wxflow-schema-{}", uuid::Uuid::new_v4()));
        let account = root.join("wxid_test");
        let database_dir = account.join("db_storage/contact");
        std::fs::create_dir_all(&database_dir).unwrap();
        let database_path = database_dir.join("contact.db");
        let connection = rusqlite::Connection::open(&database_path).unwrap();
        connection.execute_batch(
            "CREATE TABLE contact(UserName TEXT, NickName TEXT, Remark TEXT);"
        ).unwrap();
        drop(connection);

        let report = inspect_database_file(
            &account,
            "db_storage/contact/contact.db",
            &root.join("cache"),
            None,
        ).unwrap();
        assert_eq!(report.database_role, DatabaseRole::ContactStore);
        assert_eq!(report.tables[0].role, TableRole::Contact);
        assert!(inspect_database_file(
            &account,
            "../outside.db",
            &root.join("cache"),
            None,
        ).is_err());

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn opens_encrypted_database_with_raw_64_hex_passphrase() {
        let root = std::env::temp_dir().join(format!("wxflow-schema-raw-key-{}", uuid::Uuid::new_v4()));
        let account = root.join("wxid_test");
        let database_dir = account.join("db_storage/contact");
        std::fs::create_dir_all(&database_dir).unwrap();
        let database_path = database_dir.join("contact.db");
        let raw_key = "11".repeat(32);
        {
            let connection = rusqlite::Connection::open(&database_path).unwrap();
            connection.execute_batch(&format!(
                "PRAGMA key = \"x'{}'\"; PRAGMA cipher_compatibility = 4; CREATE TABLE contact(UserName TEXT, NickName TEXT, Remark TEXT);",
                raw_key
            )).unwrap();
        }

        let report = inspect_database_file(
            &account,
            "db_storage/contact/contact.db",
            &root.join("cache"),
            Some(&raw_key),
        ).unwrap();
        assert_eq!(report.database_role, DatabaseRole::ContactStore);

        let wrong_key = "22".repeat(32);
        assert!(inspect_database_file(
            &account,
            "db_storage/contact/contact.db",
            &root.join("cache"),
            Some(&wrong_key),
        ).is_err());

        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn database_inspection_rejects_symlinked_files() {
        let root = std::env::temp_dir().join(format!("wxflow-schema-link-{}", uuid::Uuid::new_v4()));
        let account = root.join("wxid_test");
        let database_dir = account.join("db_storage/contact");
        std::fs::create_dir_all(&database_dir).unwrap();
        let outside = root.join("outside.db");
        let connection = rusqlite::Connection::open(&outside).unwrap();
        connection.execute_batch("CREATE TABLE contact(UserName TEXT, NickName TEXT);").unwrap();
        drop(connection);
        std::os::unix::fs::symlink(&outside, database_dir.join("contact.db")).unwrap();

        assert!(inspect_database_file(
            &account,
            "db_storage/contact/contact.db",
            &root.join("cache"),
            None,
        ).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

}
