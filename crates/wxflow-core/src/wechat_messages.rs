//! Read-only message extraction from WeChat 4.x message shards.
//!
//! The reader uses table/column signatures, preserves unknown message types,
//! and bounds decompression. It does not mutate the source database.

use std::{
    collections::HashMap,
    io::{Cursor, Read},
};

use md5::{Digest, Md5};
use rusqlite::{types::ValueRef, Connection};
use serde::Serialize;

use crate::wechat_db::TableSchema;

const MAX_MESSAGE_CONTENT_BYTES: usize = 16 * 1024 * 1024;
const MAX_TOTAL_CONTENT_BYTES: usize = 64 * 1024 * 1024;
const MAX_MESSAGES_PER_READ: usize = 5_000;
const ZSTD_MAGIC: &[u8; 4] = &[0x28, 0xb5, 0x2f, 0xfd];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageContentStatus {
    PlainText,
    ZstdDecoded,
    Missing,
    InvalidUtf8,
    UnsupportedCompression,
    DecompressionFailed,
    ContentTooLarge,
    ReadBudgetExceeded,
    BinaryContent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MessagePayloadKind {
    Text,
    Xml,
    Json,
    UnknownText,
    BinaryOrUnavailable,
}

fn classify_payload(content: Option<&str>, status: MessageContentStatus) -> MessagePayloadKind {
    let Some(value) = content else {
        return MessagePayloadKind::BinaryOrUnavailable;
    };
    let trimmed = value.trim_start();
    if trimmed.starts_with("<?xml")
        || trimmed.starts_with("<msg")
        || trimmed.starts_with("<appmsg")
        || trimmed.starts_with("<sysmsg")
        || trimmed.starts_with("<voip")
    {
        MessagePayloadKind::Xml
    } else if trimmed.starts_with('{') || trimmed.starts_with('[') {
        MessagePayloadKind::Json
    } else if status == MessageContentStatus::PlainText
        || status == MessageContentStatus::ZstdDecoded
    {
        MessagePayloadKind::Text
    } else {
        MessagePayloadKind::UnknownText
    }
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageXmlMetadata {
    pub app_type: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub url: Option<String>,
    pub file_extension: Option<String>,
}

fn xml_text_element(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)?.checked_add(open.len())?;
    let end = xml[start..].find(&close)?.checked_add(start)?;
    if end.saturating_sub(start) > 4096 {
        return None;
    }
    let mut value = xml[start..end].trim().to_owned();
    if value.starts_with("<![CDATA[") && value.ends_with("]]>") && value.len() >= 12 {
        value = value[9..value.len() - 3].to_owned();
    } else if value.contains('<') || value.contains('>') {
        return None;
    }
    for (entity, decoded) in [
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&apos;", "'"),
        ("&amp;", "&"),
    ] {
        value = value.replace(entity, decoded);
    }
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

/// Extract a small, bounded display index from recognized app-message XML.
/// The original XML remains untouched in the content field; no external entities,
/// DTDs, recursive expansion or arbitrary XML tree are processed.
fn extract_xml_metadata(
    content: Option<&str>,
    kind: MessagePayloadKind,
) -> Option<MessageXmlMetadata> {
    if kind != MessagePayloadKind::Xml {
        return None;
    }
    let xml = content?;
    if xml.len() > 1024 * 1024 {
        return None;
    }
    Some(MessageXmlMetadata {
        app_type: xml_text_element(xml, "type"),
        title: xml_text_element(xml, "title"),
        description: xml_text_element(xml, "des"),
        url: xml_text_element(xml, "url"),
        file_extension: xml_text_element(xml, "fileext"),
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeWeChatMessage {
    pub table_name: String,
    /// The Msg_<hash> suffix is retained as an opaque conversation reference.
    /// It is not converted to a username unless a verified mapping is found.
    pub conversation_ref: String,
    /// Resolved WeChat username for the conversation when its MD5 table name
    /// matches a verified username dictionary entry.
    pub conversation_username: Option<String>,
    pub local_id: Option<i64>,
    pub server_id: Option<i64>,
    /// Base type after removing WeChat 4.x's optional high 32-bit subtype.
    pub local_type: Option<i64>,
    /// Original value retained for diagnostics and future message decoders.
    pub raw_local_type: Option<i64>,
    pub sort_seq: Option<i64>,
    pub create_time: Option<i64>,
    pub real_sender_id: Option<i64>,
    pub sender_username: Option<String>,
    pub content: Option<String>,
    pub payload_kind: MessagePayloadKind,
    pub xml_metadata: Option<MessageXmlMetadata>,
    pub content_status: MessageContentStatus,
    pub compression_type: Option<i64>,
}

fn column_index(columns: &[String], aliases: &[&str]) -> Option<usize> {
    columns.iter().position(|column| {
        aliases
            .iter()
            .any(|alias| column.eq_ignore_ascii_case(alias))
    })
}

fn read_i64(row: &rusqlite::Row<'_>, index: Option<usize>) -> Option<i64> {
    index.and_then(|index| row.get::<_, Option<i64>>(index).ok().flatten())
}

fn read_content(
    row: &rusqlite::Row<'_>,
    content_index: Option<usize>,
    fallback_content_index: Option<usize>,
    compression_type: Option<i64>,
    remaining_content_budget: &mut usize,
) -> (Option<String>, MessageContentStatus) {
    let primary_is_zstd = content_is_zstd(row, content_index, compression_type);
    let fallback_is_zstd = content_is_zstd(row, fallback_content_index, None);
    let distinct_fallback = (fallback_content_index != content_index)
        .then_some(fallback_content_index)
        .flatten();
    let attempts = match (primary_is_zstd, fallback_is_zstd) {
        (true, _) => [(content_index, compression_type), (distinct_fallback, None)],
        (false, true) => [(distinct_fallback, None), (content_index, compression_type)],
        (false, false) => {
            // WeChat 4.x treats compress_content as the authoritative
            // plain-text fallback when both columns exist.
            [(distinct_fallback, None), (content_index, compression_type)]
        }
    };

    let mut first_empty = None;
    let mut first_failure = None;
    for (index, compression) in attempts {
        if index.is_none() {
            continue;
        }
        let mut candidate_budget = *remaining_content_budget;
        let result = read_one_content(row, index, compression, &mut candidate_budget);
        match result {
            (Some(text), status) if !text.trim().is_empty() => {
                *remaining_content_budget = candidate_budget;
                return (Some(text), status);
            }
            (Some(text), status) => {
                first_empty.get_or_insert((Some(text), status));
            }
            (
                None,
                status @ (MessageContentStatus::ReadBudgetExceeded
                | MessageContentStatus::ContentTooLarge),
            ) => {
                return (None, status);
            }
            failure => {
                first_failure.get_or_insert(failure);
            }
        }
    }
    first_empty
        .or(first_failure)
        .unwrap_or((None, MessageContentStatus::Missing))
}

fn content_is_zstd(
    row: &rusqlite::Row<'_>,
    index: Option<usize>,
    compression_type: Option<i64>,
) -> bool {
    let Some(index) = index else { return false };
    if compression_type == Some(4) {
        return true;
    }
    matches!(
        row.get_ref(index),
        Ok(ValueRef::Text(bytes) | ValueRef::Blob(bytes)) if bytes.starts_with(ZSTD_MAGIC)
    )
}

fn read_one_content(
    row: &rusqlite::Row<'_>,
    content_index: Option<usize>,
    compression_type: Option<i64>,
    remaining_content_budget: &mut usize,
) -> (Option<String>, MessageContentStatus) {
    let Some(index) = content_index else {
        return (None, MessageContentStatus::Missing);
    };
    let Ok(value) = row.get_ref(index) else {
        return (None, MessageContentStatus::Missing);
    };

    let bytes = match value {
        ValueRef::Null => return (None, MessageContentStatus::Missing),
        ValueRef::Text(text) => text,
        ValueRef::Blob(blob) => blob,
        ValueRef::Integer(_) | ValueRef::Real(_) => {
            return (None, MessageContentStatus::BinaryContent);
        }
    };

    if *remaining_content_budget == 0 {
        return (None, MessageContentStatus::ReadBudgetExceeded);
    }

    let content_limit = MAX_MESSAGE_CONTENT_BYTES.min(*remaining_content_budget);
    let compressed = compression_type == Some(4) || bytes.starts_with(ZSTD_MAGIC);
    if compressed {
        if compression_type.is_some_and(|kind| kind != 4) {
            return (None, MessageContentStatus::UnsupportedCompression);
        }
        let decoder = match zstd::stream::read::Decoder::new(Cursor::new(bytes)) {
            Ok(decoder) => decoder,
            Err(_) => return (None, MessageContentStatus::DecompressionFailed),
        };
        let mut bounded = decoder.take((content_limit + 1) as u64);
        let mut decoded = Vec::new();
        if bounded.read_to_end(&mut decoded).is_err() {
            return (None, MessageContentStatus::DecompressionFailed);
        }
        if decoded.len() > content_limit {
            return (
                None,
                if content_limit < MAX_MESSAGE_CONTENT_BYTES {
                    MessageContentStatus::ReadBudgetExceeded
                } else {
                    MessageContentStatus::ContentTooLarge
                },
            );
        }
        *remaining_content_budget -= decoded.len();
        return match String::from_utf8(decoded) {
            Ok(text) => (Some(text), MessageContentStatus::ZstdDecoded),
            Err(_) => (None, MessageContentStatus::InvalidUtf8),
        };
    }

    if compression_type.is_some_and(|kind| kind != 0) {
        return (None, MessageContentStatus::UnsupportedCompression);
    }
    if bytes.len() > content_limit {
        return (
            None,
            if content_limit < MAX_MESSAGE_CONTENT_BYTES {
                MessageContentStatus::ReadBudgetExceeded
            } else {
                MessageContentStatus::ContentTooLarge
            },
        );
    }
    *remaining_content_budget -= bytes.len();
    match std::str::from_utf8(bytes) {
        Ok(text) => (Some(text.to_owned()), MessageContentStatus::PlainText),
        Err(_) => (None, MessageContentStatus::InvalidUtf8),
    }
}

fn sender_map(connection: &Connection, schemas: &[TableSchema]) -> HashMap<i64, String> {
    let mut map = HashMap::new();
    // Numeric sender IDs belong to this database and one dictionary only.
    // If several numbered dictionaries compete without a canonical table,
    // resolving them would silently assign messages to the wrong contact.
    let Some(schema) = selected_name_dictionary(schemas) else {
        return map;
    };
    let Some(username_column) = dictionary_username_column(schema) else {
        return map;
    };
    let sql = format!(
        "SELECT rowid, {} FROM {} WHERE {} IS NOT NULL LIMIT 200000",
        quote_identifier(username_column),
        quote_identifier(&schema.name),
        quote_identifier(username_column),
    );
    let Ok(mut statement) = connection.prepare(&sql) else {
        return map;
    };
    let Ok(rows) = statement.query_map([], |row| {
        let id = row.get::<_, i64>(0)?;
        let username = match row.get_ref(1)? {
            ValueRef::Text(value) => String::from_utf8_lossy(value).into_owned(),
            ValueRef::Blob(value) if value.len() <= 1024 => {
                String::from_utf8(value.to_vec()).unwrap_or_default()
            }
            _ => String::new(),
        };
        Ok((id, username))
    }) else {
        return map;
    };
    for (id, username) in rows.flatten() {
        if !username.is_empty() {
            map.insert(id, username);
        }
    }
    map
}

fn dictionary_username_column(schema: &TableSchema) -> Option<&str> {
    schema
        .columns
        .iter()
        .find(|column| {
            matches!(
                column.name.to_ascii_lowercase().as_str(),
                "user_name" | "username" | "user_name_string" | "name"
            )
        })
        .map(|column| column.name.as_str())
}

fn selected_name_dictionary(schemas: &[TableSchema]) -> Option<&TableSchema> {
    for prefix in ["name2id", "sendername2id", "chatname2id"] {
        let matches: Vec<&TableSchema> = schemas
            .iter()
            .filter(|schema| {
                let lower = schema.name.to_ascii_lowercase();
                lower == prefix
                    || lower
                        .strip_prefix(&format!("{prefix}_"))
                        .is_some_and(|suffix| {
                            !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_digit())
                        })
            })
            .collect();
        if let Some(canonical) = matches
            .iter()
            .find(|schema| schema.name.eq_ignore_ascii_case(prefix))
        {
            return Some(*canonical);
        }
        match matches.as_slice() {
            [only] => return Some(*only),
            [] => continue,
            _ => return None,
        }
    }
    None
}

fn conversation_map(connection: &Connection, schemas: &[TableSchema]) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Some(schema) = selected_name_dictionary(schemas) else {
        return map;
    };
    let Some(username_column) = dictionary_username_column(schema) else {
        return map;
    };
    let sql = format!(
        "SELECT {} FROM {} WHERE {} IS NOT NULL LIMIT 200000",
        quote_identifier(username_column),
        quote_identifier(&schema.name),
        quote_identifier(username_column)
    );
    let Ok(mut statement) = connection.prepare(&sql) else {
        return map;
    };
    let Ok(rows) = statement.query_map([], |row| {
        let username = match row.get_ref(0)? {
            ValueRef::Text(value) => String::from_utf8_lossy(value).into_owned(),
            ValueRef::Blob(value) if value.len() <= 1024 => {
                String::from_utf8(value.to_vec()).unwrap_or_default()
            }
            _ => String::new(),
        };
        Ok(username)
    }) else {
        return map;
    };
    for username in rows.flatten().filter(|value| !value.is_empty()) {
        let digest = Md5::digest(username.as_bytes());
        let hash = digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        map.insert(format!("msg_{hash}"), username.clone());
        map.insert(format!("bizmsg_{hash}"), username);
    }
    map
}

/// Strip only a narrowly validated group sender prefix, and only when the
/// conversation was independently resolved as a group chat.
fn extract_group_sender_prefix(content: &mut Option<String>, is_group: bool) -> Option<String> {
    if !is_group {
        return None;
    }
    let text = content.as_mut()?;
    let newline = text.find('\n')?;
    if newline == 0 || newline > 128 {
        return None;
    }
    let prefix = text[..newline].strip_suffix(':')?;
    if !prefix.starts_with("wxid_")
        || !prefix
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    {
        return None;
    }
    let sender = prefix.to_owned();
    *text = text[newline + 1..].to_owned();
    Some(sender)
}

fn is_message_table(schema: &TableSchema) -> bool {
    let name = schema.name.to_ascii_lowercase();
    if !name.starts_with("msg_") && !name.starts_with("bizmsg_") {
        return false;
    }
    let columns: Vec<String> = schema
        .columns
        .iter()
        .map(|column| column.name.to_ascii_lowercase())
        .collect();
    ["local_id", "message_local_id", "msg_local_id", "meslocalid"]
        .iter()
        .any(|candidate| columns.iter().any(|column| column == candidate))
        && [
            "message_content",
            "msg_content",
            "content",
            "content_",
            "message_data",
            "msg_data",
            "message",
            "compress_content",
            "compressed_content",
        ]
        .iter()
        .any(|candidate| columns.iter().any(|column| column == candidate))
        && [
            "create_time",
            "createtime",
            "message_create_time",
            "msg_create_time",
            "create_timestamp",
            "timestamp",
            "timestamp_",
        ]
        .iter()
        .any(|candidate| columns.iter().any(|column| column == candidate))
        && [
            "local_type",
            "message_local_type",
            "msg_type",
            "message_type",
            "type",
            "type_",
        ]
        .iter()
        .any(|candidate| columns.iter().any(|column| column == candidate))
}

fn normalize_local_type(value: Option<i64>) -> Option<i64> {
    value.map(|raw| {
        if raw <= 0xffff {
            return raw;
        }
        let base = raw & 0xffff_ffff;
        if (1..100).contains(&base) || matches!(base, 10000 | 10002 | 2000 | 2001 | 2003) {
            base
        } else {
            base & 0xff
        }
    })
}

fn quote_identifier(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

/// Read at most one bounded page from every recognized Msg_* table.
/// A zero limit is rejected to avoid accidental unbounded memory usage.
pub fn read_message_rows(
    connection: &Connection,
    schemas: &[TableSchema],
    per_table_limit: usize,
) -> Result<Vec<NativeWeChatMessage>, String> {
    if per_table_limit == 0 || per_table_limit > 100_000 {
        return Err("每张消息表的读取上限必须在 1 到 100000 之间".to_owned());
    }

    let senders = sender_map(connection, schemas);
    let conversations = conversation_map(connection, schemas);
    let mut messages = Vec::new();
    let mut remaining_content_budget = MAX_TOTAL_CONTENT_BYTES;
    let bounded_per_table_limit = per_table_limit.min(MAX_MESSAGES_PER_READ);
    // Allocate the global row budget across shards before reading any one
    // shard, so alphabetically early Msg_* tables cannot starve later shards.
    let message_tables: Vec<&TableSchema> = schemas
        .iter()
        .filter(|schema| is_message_table(schema))
        .collect();
    let table_count = message_tables.len();
    let base_quota = if table_count == 0 {
        0
    } else {
        MAX_MESSAGES_PER_READ / table_count
    };
    let extra_quota = if table_count == 0 {
        0
    } else {
        MAX_MESSAGES_PER_READ % table_count
    };

    for (table_index, schema) in message_tables.into_iter().enumerate() {
        if messages.len() >= MAX_MESSAGES_PER_READ {
            break;
        }
        let columns: Vec<String> = schema
            .columns
            .iter()
            .map(|column| column.name.clone())
            .collect();
        let local_id = column_index(
            &columns,
            &["local_id", "message_local_id", "msg_local_id", "meslocalid"],
        );
        let server_id = column_index(
            &columns,
            &[
                "server_id",
                "serverid",
                "msg_svr_id",
                "svr_id",
                "message_svr_id",
                "msg_server_id",
                "messvrid",
                "svrid",
            ],
        );
        let local_type = column_index(
            &columns,
            &[
                "local_type",
                "message_local_type",
                "msg_type",
                "message_type",
                "type",
                "type_",
            ],
        );
        let sort_seq = column_index(
            &columns,
            &["sort_seq", "sortseq", "sort_sequence", "sequence"],
        );
        let create_time = column_index(
            &columns,
            &[
                "create_time",
                "createtime",
                "message_create_time",
                "msg_create_time",
                "create_timestamp",
                "timestamp",
                "timestamp_",
            ],
        );
        let real_sender_id = column_index(
            &columns,
            &[
                "real_sender_id",
                "sender_id",
                "real_sender",
                "from_id",
                "from_user_id",
            ],
        );
        let content = column_index(
            &columns,
            &[
                "message_content",
                "msg_content",
                "content",
                "content_",
                "message_data",
                "msg_data",
                "message",
            ],
        );
        let fallback_content = column_index(&columns, &["compress_content", "compressed_content"]);
        let compression = column_index(
            &columns,
            &[
                "WCDB_CT_message_content",
                "wcdb_ct_message_content",
                "wcdb_ct_message",
                "compression_type",
            ],
        );

        let order_column = sort_seq
            .map(|index| columns[index].as_str())
            .or_else(|| create_time.map(|index| columns[index].as_str()))
            .ok_or_else(|| format!("消息表 {} 缺少可排序时间字段", schema.name))?;
        let tie_breaker = local_id
            .map(|index| columns[index].as_str())
            .unwrap_or("rowid");
        let sql = format!(
            "SELECT * FROM {} ORDER BY {} ASC, {} ASC LIMIT ?1",
            quote_identifier(&schema.name),
            quote_identifier(order_column),
            quote_identifier(tie_breaker),
        );
        let mut statement = connection
            .prepare(&sql)
            .map_err(|error| format!("准备消息表 {} 失败: {error}", schema.name))?;
        let table_name = schema.name.clone();
        let fair_share = base_quota + usize::from(table_index < extra_quota);
        let table_limit = bounded_per_table_limit.min(fair_share);
        let rows = statement
            .query_map([table_limit as i64], |row| {
                let sender_id = read_i64(row, real_sender_id);
                let raw_local_type = read_i64(row, local_type);
                let compression_type = read_i64(row, compression);
                let (content, content_status) = read_content(
                    row,
                    content,
                    fallback_content,
                    compression_type,
                    &mut remaining_content_budget,
                );
                let conversation_username =
                    conversations.get(&table_name.to_ascii_lowercase()).cloned();
                let is_group = conversation_username
                    .as_deref()
                    .is_some_and(|name| name.ends_with("@chatroom"));
                let mut content = content;
                let prefix_sender = extract_group_sender_prefix(&mut content, is_group);
                let payload_kind = classify_payload(content.as_deref(), content_status);
                let xml_metadata = extract_xml_metadata(content.as_deref(), payload_kind);
                Ok(NativeWeChatMessage {
                    conversation_ref: table_name
                        .strip_prefix("Msg_")
                        .or_else(|| table_name.strip_prefix("BizMsg_"))
                        .or_else(|| table_name.strip_prefix("msg_"))
                        .or_else(|| table_name.strip_prefix("bizmsg_"))
                        .unwrap_or(&table_name)
                        .to_owned(),
                    conversation_username,
                    table_name: table_name.clone(),
                    local_id: read_i64(row, local_id),
                    server_id: read_i64(row, server_id),
                    local_type: normalize_local_type(raw_local_type),
                    raw_local_type,
                    sort_seq: read_i64(row, sort_seq),
                    create_time: read_i64(row, create_time),
                    real_sender_id: sender_id,
                    sender_username: prefix_sender
                        .or_else(|| sender_id.and_then(|id| senders.get(&id).cloned())),
                    content,
                    payload_kind,
                    xml_metadata,
                    content_status,
                    compression_type,
                })
            })
            .map_err(|error| format!("查询消息表 {} 失败: {error}", schema.name))?;

        for row in rows {
            if messages.len() >= MAX_MESSAGES_PER_READ {
                break;
            }
            messages
                .push(row.map_err(|error| format!("读取消息表 {} 失败: {error}", schema.name))?);
        }
    }

    messages.sort_by(|left, right| {
        left.create_time
            .cmp(&right.create_time)
            .then_with(|| left.local_id.cmp(&right.local_id))
            .then_with(|| left.table_name.cmp(&right.table_name))
    });
    Ok(messages)
}

/// Read one database file via the same path checks, WAL snapshot and
/// per-database key validation used by the schema inspector.
pub fn read_messages_from_database_file(
    account_root: &std::path::Path,
    relative_path: &str,
    cache_root: &std::path::Path,
    key_candidate: Option<&str>,
    per_table_limit: usize,
) -> Result<Vec<NativeWeChatMessage>, String> {
    let opened = crate::wechat_schema::open_database_file(
        account_root,
        relative_path,
        cache_root,
        key_candidate,
    )?;
    let schemas = crate::wechat_db::inspect_schema(opened.connection())?;
    read_message_rows(opened.connection(), &schemas, per_table_limit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    #[test]
    fn classifies_xml_and_json_without_rewriting_payload_text() {
        let xml = "<msg><appmsg><title>hello</title></appmsg></msg>";
        assert_eq!(
            classify_payload(Some(xml), MessageContentStatus::PlainText),
            MessagePayloadKind::Xml
        );
        assert_eq!(
            classify_payload(
                Some("{\"title\":\"hello\"}"),
                MessageContentStatus::PlainText
            ),
            MessagePayloadKind::Json
        );
        assert_eq!(
            classify_payload(Some("ordinary message"), MessageContentStatus::PlainText),
            MessagePayloadKind::Text
        );
        assert_eq!(
            classify_payload(None, MessageContentStatus::BinaryContent),
            MessagePayloadKind::BinaryOrUnavailable
        );
    }

    #[test]
    fn extracts_bounded_app_message_xml_metadata_and_keeps_cdata() {
        let xml = "<msg><appmsg><title><![CDATA[报价单]]></title><des>说明 &amp; 备注</des><type>6</type><url>https://example.invalid/a</url><appattach><fileext>pdf</fileext></appattach></appmsg></msg>";
        let metadata = extract_xml_metadata(Some(xml), MessagePayloadKind::Xml).unwrap();
        assert_eq!(metadata.title.as_deref(), Some("报价单"));
        assert_eq!(metadata.description.as_deref(), Some("说明 & 备注"));
        assert_eq!(metadata.app_type.as_deref(), Some("6"));
        assert_eq!(metadata.file_extension.as_deref(), Some("pdf"));
        assert!(
            extract_xml_metadata(Some(&"x".repeat(1024 * 1024 + 1)), MessagePayloadKind::Xml)
                .is_none()
        );
    }

    #[test]
    fn reads_plain_and_zstd_messages_and_resolves_sender_in_same_database() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE Name2Id(rowid INTEGER PRIMARY KEY, user_name TEXT);
             INSERT INTO Name2Id(rowid, user_name) VALUES (7, 'wxid_sender');
             CREATE TABLE Msg_a1(
               local_id INTEGER PRIMARY KEY, server_id INTEGER, local_type INTEGER,
               sort_seq INTEGER, real_sender_id INTEGER, create_time INTEGER,
               message_content BLOB, WCDB_CT_message_content INTEGER
             );",
            )
            .unwrap();

        let compressed =
            zstd::stream::encode_all(Cursor::new("compressed hello".as_bytes()), 1).unwrap();
        connection.execute(
            "INSERT INTO Msg_a1(local_id, server_id, local_type, sort_seq, real_sender_id, create_time, message_content, WCDB_CT_message_content) VALUES (2, 20, 1, 200, 7, 200, ?1, 4)",
            rusqlite::params![compressed],
        ).unwrap();
        connection.execute(
            "INSERT INTO Msg_a1(local_id, server_id, local_type, sort_seq, real_sender_id, create_time, message_content, WCDB_CT_message_content) VALUES (1, 10, 1, 100, 7, 100, 'plain hello', 0)",
            [],
        ).unwrap();

        let schemas = crate::wechat_db::inspect_schema(&connection).unwrap();
        let messages = read_message_rows(&connection, &schemas, 20).unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].content.as_deref(), Some("plain hello"));
        assert_eq!(messages[0].sender_username.as_deref(), Some("wxid_sender"));
        assert_eq!(messages[1].content.as_deref(), Some("compressed hello"));
        assert_eq!(
            messages[1].content_status,
            MessageContentStatus::ZstdDecoded
        );
    }

    #[test]
    fn resolves_group_chat_table_and_extracts_verified_sender_prefix() {
        let connection = Connection::open_in_memory().unwrap();
        let group = "123456@chatroom";
        let digest = Md5::digest(group.as_bytes());
        let hash = digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let table = format!("Msg_{hash}");
        connection
            .execute_batch(&format!(
                "CREATE TABLE ChatName2Id(rowid INTEGER PRIMARY KEY, user_name TEXT);
             INSERT INTO ChatName2Id(rowid,user_name) VALUES(9,'{group}');
             CREATE TABLE {table}(
               local_id INTEGER PRIMARY KEY, create_time INTEGER, local_type INTEGER,
               real_sender_id INTEGER, message_content TEXT, WCDB_CT_message_content INTEGER
             );"
            ))
            .unwrap();
        connection.execute(
            &format!("INSERT INTO {table} VALUES(1,100,1,777,'wxid_alice:' || char(10) || 'hello group',0)"),
            [],
        ).unwrap();
        let schemas = crate::wechat_db::inspect_schema(&connection).unwrap();
        let messages = read_message_rows(&connection, &schemas, 20).unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].conversation_username.as_deref(), Some(group));
        assert_eq!(messages[0].sender_username.as_deref(), Some("wxid_alice"));
        assert_eq!(messages[0].content.as_deref(), Some("hello group"));
    }

    #[test]
    fn reads_messages_from_alternate_versioned_column_aliases() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE Msg_alias(
               msg_local_id INTEGER PRIMARY KEY, message_svr_id INTEGER,
               message_type INTEGER, sequence INTEGER, timestamp INTEGER,
               content TEXT
             );
             INSERT INTO Msg_alias VALUES(3,303,1,900,901,'alias payload');",
            )
            .unwrap();
        let schemas = crate::wechat_db::inspect_schema(&connection).unwrap();
        let messages = read_message_rows(&connection, &schemas, 10).unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].local_id, Some(3));
        assert_eq!(messages[0].server_id, Some(303));
        assert_eq!(messages[0].local_type, Some(1));
        assert_eq!(messages[0].create_time, Some(901));
        assert_eq!(messages[0].content.as_deref(), Some("alias payload"));
    }

    #[test]
    fn reads_business_tables_numbered_dictionaries_and_compress_content() {
        let connection = Connection::open_in_memory().unwrap();
        let username = "wxid_business";
        let digest = Md5::digest(username.as_bytes());
        let hash = digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let table = format!("BizMsg_{hash}");
        connection
            .execute_batch(&format!(
                "CREATE TABLE Name2Id_2(rowid INTEGER PRIMARY KEY, user_name TEXT);
             INSERT INTO Name2Id_2(rowid,user_name) VALUES(7,'{username}');
             CREATE TABLE {table}(local_id INTEGER PRIMARY KEY, create_time INTEGER,
               local_type INTEGER, real_sender_id INTEGER, compress_content BLOB);"
            ))
            .unwrap();
        let compressed =
            zstd::stream::encode_all(Cursor::new("business payload".as_bytes()), 1).unwrap();
        let raw_type = (5_i64 << 32) | 49;
        connection
            .execute(
                &format!("INSERT INTO {table} VALUES(1,100,?1,7,?2)"),
                rusqlite::params![raw_type, compressed],
            )
            .unwrap();
        let schemas = crate::wechat_db::inspect_schema(&connection).unwrap();
        let messages = read_message_rows(&connection, &schemas, 20).unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].conversation_username.as_deref(), Some(username));
        assert_eq!(messages[0].sender_username.as_deref(), Some(username));
        assert_eq!(messages[0].content.as_deref(), Some("business payload"));
        assert_eq!(
            messages[0].content_status,
            MessageContentStatus::ZstdDecoded
        );
        assert_eq!(messages[0].local_type, Some(49));
        assert_eq!(messages[0].raw_local_type, Some(raw_type));
    }

    #[test]
    fn prefers_compress_content_when_both_plain_columns_are_present() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE Msg_dual(local_id INTEGER PRIMARY KEY, create_time INTEGER,
               local_type INTEGER, message_content TEXT, compress_content TEXT);
             INSERT INTO Msg_dual VALUES(1,100,1,'stale legacy value','current value');",
            )
            .unwrap();
        let schemas = crate::wechat_db::inspect_schema(&connection).unwrap();
        let messages = read_message_rows(&connection, &schemas, 20).unwrap();
        assert_eq!(messages[0].content.as_deref(), Some("current value"));
    }

    #[test]
    fn refuses_competing_numbered_name_maps_in_one_database() {
        let connection = Connection::open_in_memory().unwrap();
        let username = "wxid_expected";
        let hash = Md5::digest(username.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        connection
            .execute_batch(&format!(
                "CREATE TABLE Name2Id_1(rowid INTEGER PRIMARY KEY, user_name TEXT);
             CREATE TABLE Name2Id_2(rowid INTEGER PRIMARY KEY, user_name TEXT);
             INSERT INTO Name2Id_1 VALUES(7,'{username}');
             INSERT INTO Name2Id_2 VALUES(7,'wxid_wrong');
             CREATE TABLE Msg_{hash}(local_id INTEGER PRIMARY KEY, create_time INTEGER,
               local_type INTEGER, real_sender_id INTEGER, message_content TEXT);
             INSERT INTO Msg_{hash} VALUES(1,100,1,7,'hello');"
            ))
            .unwrap();
        let schemas = crate::wechat_db::inspect_schema(&connection).unwrap();
        let messages = read_message_rows(&connection, &schemas, 20).unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].conversation_username, None);
        assert_eq!(messages[0].sender_username, None);
    }

    #[test]
    fn does_not_strip_group_sender_prefix_from_unresolved_or_direct_conversations() {
        let mut content = Some("wxid_alice:\\nhello".to_owned());
        assert_eq!(extract_group_sender_prefix(&mut content, false), None);
        assert_eq!(content.as_deref(), Some("wxid_alice:\\nhello"));
        let mut invalid = Some("nickname: hello".to_owned());
        assert_eq!(extract_group_sender_prefix(&mut invalid, true), None);
    }

    #[test]
    fn enforces_the_shared_content_budget_before_copying_plain_text() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch("CREATE TABLE Msg_budget(local_id INTEGER, create_time INTEGER, message_content TEXT, local_type INTEGER);").unwrap();
        connection
            .execute("INSERT INTO Msg_budget VALUES (1, 1, '123456', 1)", [])
            .unwrap();
        let mut budget = 5;
        let (content, status) = {
            let mut statement = connection
                .prepare("SELECT message_content FROM Msg_budget")
                .unwrap();
            let mut rows = statement.query([]).unwrap();
            let row = rows.next().unwrap().unwrap();
            read_content(row, Some(0), None, Some(0), &mut budget)
        };
        assert_eq!(content, None);
        assert_eq!(status, MessageContentStatus::ReadBudgetExceeded);
        assert_eq!(budget, 5);
    }

    #[test]
    fn enforces_a_global_message_cap_across_shards() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(
            "CREATE TABLE Msg_a(local_id INTEGER PRIMARY KEY, create_time INTEGER, message_content TEXT, local_type INTEGER);
             CREATE TABLE Msg_b(local_id INTEGER PRIMARY KEY, create_time INTEGER, message_content TEXT, local_type INTEGER);
             WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < 2600)
             INSERT INTO Msg_a SELECT x, x, 'a', 1 FROM n;
             WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < 2600)
             INSERT INTO Msg_b SELECT x, x + 3000, 'b', 1 FROM n;"
        ).unwrap();
        let schemas = crate::wechat_db::inspect_schema(&connection).unwrap();
        let messages = read_message_rows(&connection, &schemas, 100_000).unwrap();
        assert_eq!(messages.len(), MAX_MESSAGES_PER_READ);
    }

    #[test]
    fn rejects_unbounded_or_zero_page_sizes() {
        let connection = Connection::open_in_memory().unwrap();
        assert!(read_message_rows(&connection, &[], 0).is_err());
        assert!(read_message_rows(&connection, &[], 100_001).is_err());
    }

    #[test]
    fn reads_a_message_database_from_a_confined_wal_snapshot() {
        let root =
            std::env::temp_dir().join(format!("wxflow-message-file-{}", uuid::Uuid::new_v4()));
        let account = root.join("wxid_test");
        let database_dir = account.join("db_storage/message");
        std::fs::create_dir_all(&database_dir).unwrap();
        let database_path = database_dir.join("message_0.db");
        let connection = Connection::open(&database_path).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE Name2Id(rowid INTEGER PRIMARY KEY, user_name TEXT);
             INSERT INTO Name2Id(rowid, user_name) VALUES (5, 'wxid_alice');
             CREATE TABLE Msg_abc(
               local_id INTEGER PRIMARY KEY, server_id INTEGER, local_type INTEGER,
               sort_seq INTEGER, real_sender_id INTEGER, create_time INTEGER,
               message_content TEXT, WCDB_CT_message_content INTEGER
             );
             INSERT INTO Msg_abc VALUES (1, 10, 1, 100, 5, 100, 'hello from local db', 0);",
            )
            .unwrap();
        drop(connection);

        let messages = read_messages_from_database_file(
            &account,
            "db_storage/message/message_0.db",
            &root.join("cache"),
            None,
            100,
        )
        .unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].content.as_deref(), Some("hello from local db"));
        assert_eq!(messages[0].sender_username.as_deref(), Some("wxid_alice"));
        std::fs::remove_dir_all(root).unwrap();
    }
}
