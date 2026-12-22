//! Read-only, bounded extraction of WeChat 4.x message-resource indexes.
//!
//! The protobuf fields below are supported only for the observed V4 layout:
//! MessageResourceInfo.packed_info = { 2: { 1: "<md5-hex>" } }
//! MessageResourceDetail.packed_info = { 1: { 1: "<filename>", 2: "<display>" } }
//! Unknown fields/wire types are skipped safely; unknown layouts remain opaque.

use std::collections::HashMap;

use rusqlite::{types::ValueRef, Connection};
use serde::Serialize;

use crate::wechat_db::TableSchema;

const MAX_RESOURCE_ROWS: usize = 5_000;
const MAX_PACKED_INFO_BYTES: usize = 4 * 1024 * 1024;
const MAX_TOTAL_PACKED_INFO_BYTES: usize = 16 * 1024 * 1024;
const MAX_INDEX_FIELD_BYTES: usize = 4096;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeMessageResourceRecord {
    pub table_name: String,
    pub message_id: String,
    pub chat_id: Option<String>,
    pub chat_username: Option<String>,
    pub message_local_id: Option<String>,
    pub message_svr_id: Option<String>,
    pub resource_md5: Option<String>,
    /// Original protobuf bytes retained internally for future version-specific decoding.
    #[serde(skip_serializing)]
    pub packed_info: Vec<u8>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeMessageResourceDetail {
    pub table_name: String,
    pub resource_id: Option<String>,
    pub message_id: Option<String>,
    pub resource_type: Option<String>,
    pub size: Option<String>,
    pub create_time: Option<String>,
    pub data_index: Option<String>,
    /// Only a validated basename is exposed here, never a filesystem path.
    pub filename: Option<String>,
    pub display_name: Option<String>,
    #[serde(skip_serializing)]
    pub packed_info: Vec<u8>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeVoiceResourceRecord {
    pub table_name: String,
    pub local_id: Option<String>,
    pub message_id: Option<String>,
    pub data_index: Option<String>,
    pub create_time: Option<String>,
    pub duration: Option<String>,
    pub voice_data_bytes: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeMessageResourceRead {
    pub resources: Vec<NativeMessageResourceRecord>,
    pub details: Vec<NativeMessageResourceDetail>,
    pub voice_resources: Vec<NativeVoiceResourceRecord>,
    pub skipped_oversized_rows: usize,
    pub skipped_invalid_rows: usize,
    pub total_packed_info_bytes: usize,
    pub chat_name_map_entries: usize,
}

fn quote_identifier(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}

fn column<'a>(schema: &'a TableSchema, aliases: &[&str]) -> Option<&'a str> {
    schema.columns.iter()
        .find(|col| aliases.iter().any(|alias| col.name.eq_ignore_ascii_case(alias)))
        .map(|col| col.name.as_str())
}

fn value_as_string(value: ValueRef<'_>) -> Option<String> {
    match value {
        ValueRef::Null => None,
        ValueRef::Integer(v) => Some(v.to_string()),
        ValueRef::Real(v) if v.is_finite() => Some(v.to_string()),
        ValueRef::Text(v) if v.len() <= MAX_INDEX_FIELD_BYTES =>
            Some(String::from_utf8_lossy(v).into_owned()),
        ValueRef::Blob(v) if v.len() <= MAX_INDEX_FIELD_BYTES =>
            Some(v.iter().map(|b| format!("{b:02x}")).collect()),
        ValueRef::Text(_) | ValueRef::Blob(_) | ValueRef::Real(_) => None,
    }
}

fn read_optional_string(row: &rusqlite::Row<'_>, index: Option<usize>) -> rusqlite::Result<Option<String>> {
    match index {
        Some(index) => Ok(value_as_string(row.get_ref(index)?)),
        None => Ok(None),
    }
}

fn read_bounded_blob(value: ValueRef<'_>) -> Option<Vec<u8>> {
    match value {
        ValueRef::Blob(v) if v.len() <= MAX_PACKED_INFO_BYTES => Some(v.to_vec()),
        ValueRef::Text(v) if v.len() <= MAX_PACKED_INFO_BYTES => Some(v.to_vec()),
        ValueRef::Null => Some(Vec::new()),
        ValueRef::Integer(v) => Some(v.to_le_bytes().to_vec()),
        ValueRef::Real(v) => Some(v.to_le_bytes().to_vec()),
        ValueRef::Blob(_) | ValueRef::Text(_) => None,
    }
}

fn read_varint(bytes: &[u8], offset: &mut usize) -> Option<u64> {
    let mut value = 0u64;
    for shift in (0..=63).step_by(7) {
        let byte = *bytes.get(*offset)?;
        *offset += 1;
        if shift == 63 && byte > 1 {
            return None;
        }
        value |= ((byte & 0x7f) as u64) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

fn protobuf_length_delimited_fields(bytes: &[u8], wanted: u32) -> Result<Vec<&[u8]>, ()> {
    let mut offset = 0usize;
    let mut matches = Vec::new();
    while offset < bytes.len() {
        let key = read_varint(bytes, &mut offset).ok_or(())?;
        let field_number = (key >> 3) as u32;
        let wire_type = (key & 7) as u8;
        if field_number == 0 {
            return Err(());
        }
        match wire_type {
            0 => { read_varint(bytes, &mut offset).ok_or(())?; }
            1 => { offset = offset.checked_add(8).filter(|v| *v <= bytes.len()).ok_or(())?; }
            2 => {
                let length = usize::try_from(read_varint(bytes, &mut offset).ok_or(())?).map_err(|_| ())?;
                let end = offset.checked_add(length).filter(|v| *v <= bytes.len()).ok_or(())?;
                if field_number == wanted {
                    matches.push(&bytes[offset..end]);
                }
                offset = end;
            }
            5 => { offset = offset.checked_add(4).filter(|v| *v <= bytes.len()).ok_or(())?; }
            // Deprecated protobuf groups are not used in the supported format.
            _ => return Err(()),
        }
    }
    Ok(matches)
}

fn nested_utf8_field(bytes: &[u8], outer_field: u32, inner_field: u32) -> Option<String> {
    let outer = protobuf_length_delimited_fields(bytes, outer_field).ok()?;
    if outer.len() != 1 {
        return None;
    }
    let inner = protobuf_length_delimited_fields(outer[0], inner_field).ok()?;
    if inner.len() != 1 || inner[0].len() > MAX_INDEX_FIELD_BYTES {
        return None;
    }
    std::str::from_utf8(inner[0]).ok().map(str::to_owned)
}

fn normalize_md5(value: Option<String>) -> Option<String> {
    let value = value?;
    if value.len() != 32 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(value.to_ascii_lowercase())
}

fn safe_basename(value: Option<String>) -> Option<String> {
    let value = value?;
    if value.is_empty()
        || value.len() > MAX_INDEX_FIELD_BYTES
        || value == "."
        || value == ".."
        || value.contains('/')
        || value.contains('\\')
        || value.bytes().any(|b| b == 0 || b.is_ascii_control())
    {
        return None;
    }
    Some(value)
}

fn load_chat_name_map(connection: &Connection, schemas: &[TableSchema]) -> HashMap<String, String> {
    let mut map = HashMap::new();
    // Merge all recognized dictionaries; client builds may split or rename them.
    for schema in schemas.iter().filter(|schema| {
        matches!(schema.name.to_ascii_lowercase().as_str(), "chatname2id" | "name2id" | "sendername2id")
    }) {
        let Some(username_col) = column(schema, &["user_name", "username", "user_name_string", "name"]) else { continue };
        let sql = format!(
            "SELECT rowid, {} FROM {} LIMIT 100000",
            quote_identifier(username_col),
            quote_identifier(&schema.name),
        );
        let Ok(mut statement) = connection.prepare(&sql) else { continue };
        let Ok(rows) = statement.query_map([], |row| {
            let id: i64 = row.get(0)?;
            let username = value_as_string(row.get_ref(1)?).unwrap_or_default();
            Ok((id.to_string(), username))
        }) else { continue };
        for (id, username) in rows.flatten() {
            if !username.is_empty() { map.insert(id, username); }
        }
    }
    map
}

/// Read recognized resource index/detail rows. The returned MD5 and filenames
/// are parsed metadata only; callers must still verify a candidate file exists
/// under the selected account's media root before attributing it to a message.
pub fn read_message_resource_rows(
    connection: &Connection,
    schemas: &[TableSchema],
    row_limit: usize,
) -> Result<NativeMessageResourceRead, String> {
    if row_limit == 0 || row_limit > MAX_RESOURCE_ROWS {
        return Err(format!("资源行数限制必须在 1..={MAX_RESOURCE_ROWS}"));
    }

    let chat_names = load_chat_name_map(connection, schemas);
    let mut result = NativeMessageResourceRead {
        resources: Vec::new(),
        details: Vec::new(),
        voice_resources: Vec::new(),
        skipped_oversized_rows: 0,
        skipped_invalid_rows: 0,
        total_packed_info_bytes: 0,
        chat_name_map_entries: chat_names.len(),
    };

    for schema in schemas {
        let table_lower = schema.name.to_ascii_lowercase();
        if table_lower == "messageresourceinfo" {
            let Some(message_id_col) = column(schema, &["message_id", "msg_id"]) else { continue };
            let Some(packed_info_col) = column(schema, &["packed_info", "packedinfo", "resource_info"]) else { continue };
            let chat_id_col = column(schema, &["chat_id", "chat_name_id"]);
            let local_id_col = column(schema, &["message_local_id", "local_id"]);
            let server_id_col = column(schema, &["message_svr_id", "server_id", "svr_id"]);
            let selected = [
                Some(message_id_col), chat_id_col, local_id_col, server_id_col, Some(packed_info_col)
            ];
            let sql = format!(
                "SELECT {} FROM {} LIMIT ?1",
                selected.iter().map(|v| v.map(quote_identifier).unwrap_or_else(|| "NULL".to_owned())).collect::<Vec<_>>().join(", "),
                quote_identifier(&schema.name),
            );
            let mut statement = connection.prepare(&sql).map_err(|e| format!("准备消息资源索引查询失败: {e}"))?;
            let rows = statement.query_map([row_limit as i64], |row| {
                let message_id = value_as_string(row.get_ref(0)?).unwrap_or_default();
                // SELECT keeps NULL placeholders, so column positions are stable
                // even when a particular client build omits an optional column.
                let chat_id = read_optional_string(row, chat_id_col.map(|_| 1))?;
                let local_id = read_optional_string(row, local_id_col.map(|_| 2))?;
                let server_id = read_optional_string(row, server_id_col.map(|_| 3))?;
                let packed = read_bounded_blob(row.get_ref(4)?);
                Ok((message_id, chat_id, local_id, server_id, packed))
            }).map_err(|e| format!("查询消息资源索引失败: {e}"))?;

            for row in rows {
                let (message_id, chat_id, local_id, server_id, packed_info) =
                    row.map_err(|e| format!("读取消息资源索引失败: {e}"))?;
                if message_id.is_empty() {
                    result.skipped_invalid_rows += 1;
                    continue;
                }
                let Some(packed_info) = packed_info else {
                    result.skipped_oversized_rows += 1;
                    continue;
                };
                if result.total_packed_info_bytes.saturating_add(packed_info.len()) > MAX_TOTAL_PACKED_INFO_BYTES {
                    result.skipped_oversized_rows += 1;
                    continue;
                }
                result.total_packed_info_bytes += packed_info.len();
                let resource_md5 = normalize_md5(nested_utf8_field(&packed_info, 2, 1));
                let chat_username = chat_id.as_ref().and_then(|id| chat_names.get(id)).cloned();
                result.resources.push(NativeMessageResourceRecord {
                    table_name: schema.name.clone(),
                    message_id,
                    chat_id,
                    chat_username,
                    message_local_id: local_id,
                    message_svr_id: server_id,
                    resource_md5,
                    packed_info,
                });
            }
        } else if table_lower == "voiceinfo" {
            // VoiceInfo may contain its own row primary key; never treat a generic
            // "id" column as a message local_id without a verified schema mapping.
            if result.voice_resources.len() >= row_limit { continue; }
            let local_id_col = column(schema, &["local_id", "message_local_id", "msg_local_id"]);
            let message_id_col = column(schema, &["message_id", "msg_id", "server_id", "message_svr_id"]);
            let data_index_col = column(schema, &["data_index", "dataindex", "index"]);
            let create_time_col = column(schema, &["create_time", "createtime", "timestamp"]);
            let duration_col = column(schema, &["duration", "voice_duration", "voice_length", "play_length"]);
            let voice_data_col = column(schema, &["voice_data", "voicedata", "data"]);
            if data_index_col.is_none() && voice_data_col.is_none() { continue; }
            let selected = [
                local_id_col.map(quote_identifier).unwrap_or_else(|| "NULL".to_owned()),
                message_id_col.map(quote_identifier).unwrap_or_else(|| "NULL".to_owned()),
                data_index_col.map(quote_identifier).unwrap_or_else(|| "NULL".to_owned()),
                create_time_col.map(quote_identifier).unwrap_or_else(|| "NULL".to_owned()),
                duration_col.map(quote_identifier).unwrap_or_else(|| "NULL".to_owned()),
                voice_data_col.map(|name| format!("length({})", quote_identifier(name))).unwrap_or_else(|| "NULL".to_owned()),
            ];
            let sql = format!("SELECT {} FROM {} LIMIT ?1", selected.join(", "), quote_identifier(&schema.name));
            let mut statement = connection.prepare(&sql)
                .map_err(|error| format!("准备语音资源查询失败: {error}"))?;
            let rows = statement.query_map([row_limit as i64], |row| {
                Ok(NativeVoiceResourceRecord {
                    table_name: schema.name.clone(),
                    local_id: read_optional_string(row, Some(0))?,
                    message_id: read_optional_string(row, Some(1))?,
                    data_index: read_optional_string(row, Some(2))?,
                    create_time: read_optional_string(row, Some(3))?,
                    duration: read_optional_string(row, Some(4))?,
                    voice_data_bytes: row.get::<_, Option<i64>>(5).ok().flatten(),
                })
            }).map_err(|error| format!("查询语音资源失败: {error}"))?;
            for row in rows {
                let record = row.map_err(|error| format!("读取语音资源失败: {error}"))?;
                if result.voice_resources.len() >= row_limit { break; }
                result.voice_resources.push(record);
            }
        } else if table_lower == "messageresourcedetail" {
            let resource_id_col = column(schema, &["resource_id", "resourceid", "id"]);
            let message_id_col = column(schema, &["message_id", "msg_id"]);
            let type_col = column(schema, &["type", "resource_type"]);
            let size_col = column(schema, &["size", "file_size"]);
            let create_time_col = column(schema, &["create_time", "createtime"]);
            let data_index_col = column(schema, &["data_index", "dataindex", "index"]);
            let packed_info_col = column(schema, &["packed_info", "packedinfo", "resource_info"]);
            if resource_id_col.is_none() && message_id_col.is_none() && packed_info_col.is_none() {
                continue;
            }
            let selected = [
                resource_id_col, message_id_col, type_col, size_col, create_time_col,
                data_index_col, packed_info_col,
            ];
            let sql = format!(
                "SELECT {} FROM {} LIMIT ?1",
                selected.iter().map(|v| v.map(quote_identifier).unwrap_or_else(|| "NULL".to_owned())).collect::<Vec<_>>().join(", "),
                quote_identifier(&schema.name),
            );
            let mut statement = connection.prepare(&sql).map_err(|e| format!("准备资源明细查询失败: {e}"))?;
            let rows = statement.query_map([row_limit as i64], |row| {
                let packed = if packed_info_col.is_some() { read_bounded_blob(row.get_ref(6)?) } else { Some(Vec::new()) };
                Ok((
                    read_optional_string(row, resource_id_col.map(|_| 0))?,
                    read_optional_string(row, message_id_col.map(|_| 1))?,
                    read_optional_string(row, type_col.map(|_| 2))?,
                    read_optional_string(row, size_col.map(|_| 3))?,
                    read_optional_string(row, create_time_col.map(|_| 4))?,
                    read_optional_string(row, data_index_col.map(|_| 5))?,
                    packed,
                ))
            }).map_err(|e| format!("查询资源明细失败: {e}"))?;
            for row in rows {
                let (resource_id, message_id, resource_type, size, create_time, data_index, packed_info) =
                    row.map_err(|e| format!("读取资源明细失败: {e}"))?;
                let Some(packed_info) = packed_info else {
                    result.skipped_oversized_rows += 1;
                    continue;
                };
                if result.total_packed_info_bytes.saturating_add(packed_info.len()) > MAX_TOTAL_PACKED_INFO_BYTES {
                    result.skipped_oversized_rows += 1;
                    continue;
                }
                result.total_packed_info_bytes += packed_info.len();
                let filename = safe_basename(nested_utf8_field(&packed_info, 1, 1));
                let display_name = nested_utf8_field(&packed_info, 1, 2);
                result.details.push(NativeMessageResourceDetail {
                    table_name: schema.name.clone(),
                    resource_id,
                    message_id,
                    resource_type,
                    size,
                    create_time,
                    data_index,
                    filename,
                    display_name,
                    packed_info,
                });
            }
        }
    }

    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wechat_db::TableColumn;

    fn schema(name: &str, columns: &[&str]) -> TableSchema {
        TableSchema {
            name: name.to_owned(),
            columns: columns.iter().map(|name| TableColumn {
                name: (*name).to_owned(),
                declared_type: "BLOB".to_owned(),
                not_null: false,
                primary_key_position: 0,
            }).collect(),
        }
    }

    fn pb_bytes(field: u8, value: &[u8]) -> Vec<u8> {
        let mut out = vec![(field << 3) | 2, value.len() as u8];
        out.extend_from_slice(value);
        out
    }

    #[test]
    fn parses_resource_md5_nested_protobuf() {
        let inner = pb_bytes(1, b"06cb609e818d6737028ca5bda4f3e250");
        let packed = pb_bytes(2, &inner);
        assert_eq!(
            normalize_md5(nested_utf8_field(&packed, 2, 1)),
            Some("06cb609e818d6737028ca5bda4f3e250".to_owned())
        );
    }

    #[test]
    fn parses_file_name_and_display_name_from_detail_protobuf() {
        let mut inner = pb_bytes(1, b"report.pdf");
        inner.extend(pb_bytes(2, "季度报告.pdf".as_bytes()));
        let packed = pb_bytes(1, &inner);
        assert_eq!(safe_basename(nested_utf8_field(&packed, 1, 1)), Some("report.pdf".to_owned()));
        assert_eq!(nested_utf8_field(&packed, 1, 2), Some("季度报告.pdf".to_owned()));
        let traversal = pb_bytes(1, &pb_bytes(1, b"../secret"));
        assert_eq!(safe_basename(nested_utf8_field(&traversal, 1, 1)), None);
    }

    #[test]
    fn reads_resource_rows_and_resolves_chat_id_through_rowid_dictionary() {
        let db = Connection::open_in_memory().unwrap();
        let md5_blob = pb_bytes(2, &pb_bytes(1, b"06cb609e818d6737028ca5bda4f3e250"));
        db.execute_batch(
            "CREATE TABLE ChatName2Id(user_name TEXT);
             INSERT INTO ChatName2Id(rowid, user_name) VALUES(9, 'wxid_contact');
             CREATE TABLE MessageResourceInfo(message_id INTEGER, chat_id INTEGER, message_local_id INTEGER, message_svr_id INTEGER, packed_info BLOB);
             CREATE TABLE MessageResourceDetail(resource_id INTEGER, message_id INTEGER, type INTEGER, size INTEGER, create_time INTEGER, data_index INTEGER, packed_info BLOB);"
        ).unwrap();
        db.execute(
            "INSERT INTO MessageResourceInfo VALUES(1001, 9, 88, 777, ?1)",
            [&md5_blob],
        ).unwrap();
        let file_blob = pb_bytes(1, &pb_bytes(1, b"clip.mp4"));
        db.execute(
            "INSERT INTO MessageResourceDetail VALUES(5, 1001, 131074, 2048, 1700000000, 3, ?1)",
            [&file_blob],
        ).unwrap();

        let report = read_message_resource_rows(
            &db,
            &[
                schema("ChatName2Id", &["user_name"]),
                schema("MessageResourceInfo", &["message_id", "chat_id", "message_local_id", "message_svr_id", "packed_info"]),
                schema("MessageResourceDetail", &["resource_id", "message_id", "type", "size", "create_time", "data_index", "packed_info"]),
            ],
            20,
        ).unwrap();
        assert_eq!(report.resources[0].chat_username.as_deref(), Some("wxid_contact"));
        assert_eq!(report.resources[0].message_local_id.as_deref(), Some("88"));
        assert_eq!(report.resources[0].resource_md5.as_deref(), Some("06cb609e818d6737028ca5bda4f3e250"));
        assert_eq!(report.details[0].message_id.as_deref(), Some("1001"));
        assert_eq!(report.details[0].filename.as_deref(), Some("clip.mp4"));
    }


    #[test]
    fn reads_voiceinfo_metadata_without_materializing_voice_blob() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE VoiceInfo(local_id INTEGER, message_id INTEGER, data_index INTEGER, create_time INTEGER, duration INTEGER, voice_data BLOB);
             INSERT INTO VoiceInfo VALUES(42, 99, 7, 1700000000, 12, X'0102030405');"
        ).unwrap();
        let report = read_message_resource_rows(
            &db,
            &[schema("VoiceInfo", &["local_id", "message_id", "data_index", "create_time", "duration", "voice_data"])],
            10,
        ).unwrap();
        assert_eq!(report.voice_resources.len(), 1);
        assert_eq!(report.voice_resources[0].local_id.as_deref(), Some("42"));
        assert_eq!(report.voice_resources[0].message_id.as_deref(), Some("99"));
        assert_eq!(report.voice_resources[0].data_index.as_deref(), Some("7"));
        assert_eq!(report.voice_resources[0].voice_data_bytes, Some(5));
    }

    #[test]
    fn voiceinfo_does_not_mistake_row_id_or_blob_length_for_message_metadata() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE VoiceInfo(id INTEGER PRIMARY KEY, data_index INTEGER, length INTEGER, voice_data BLOB);
             INSERT INTO VoiceInfo(data_index, length, voice_data) VALUES(3, 5, X'0102030405');"
        ).unwrap();
        let report = read_message_resource_rows(
            &db,
            &[schema("VoiceInfo", &["id", "data_index", "length", "voice_data"])],
            10,
        ).unwrap();
        assert_eq!(report.voice_resources.len(), 1);
        assert_eq!(report.voice_resources[0].local_id, None);
        assert_eq!(report.voice_resources[0].duration, None);
        assert_eq!(report.voice_resources[0].voice_data_bytes, Some(5));
    }

    #[test]
    fn handles_resource_info_schema_without_optional_identity_columns() {
        let db = Connection::open_in_memory().unwrap();
        let packed = pb_bytes(2, &pb_bytes(1, b"0123456789abcdef0123456789abcdef"));
        db.execute_batch("CREATE TABLE MessageResourceInfo(message_id INTEGER, packed_info BLOB);").unwrap();
        db.execute("INSERT INTO MessageResourceInfo VALUES(77, ?1)", [&packed]).unwrap();
        let report = read_message_resource_rows(
            &db,
            &[schema("MessageResourceInfo", &["message_id", "packed_info"])],
            10,
        ).unwrap();
        assert_eq!(report.resources.len(), 1);
        assert_eq!(report.resources[0].message_id, "77");
        assert_eq!(report.resources[0].resource_md5.as_deref(), Some("0123456789abcdef0123456789abcdef"));
        assert_eq!(report.resources[0].chat_id, None);
    }

    #[test]
    fn rejects_unbounded_row_limits_and_malformed_protobuf() {
        let db = Connection::open_in_memory().unwrap();
        assert!(read_message_resource_rows(&db, &[], 0).is_err());
        assert!(read_message_resource_rows(&db, &[], MAX_RESOURCE_ROWS + 1).is_err());
        assert!(nested_utf8_field(&[0x12, 0xff], 2, 1).is_none());
        assert!(normalize_md5(Some("../not-a-hash".to_owned())).is_none());
    }

    #[test]
    fn enforces_total_packed_info_budget() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE MessageResourceInfo(message_id INTEGER, packed_info BLOB);"
        ).unwrap();
        let payload = vec![7u8; MAX_PACKED_INFO_BYTES];
        for message_id in 1..=5 {
            db.execute(
                "INSERT INTO MessageResourceInfo VALUES(?1, ?2)",
                rusqlite::params![message_id, &payload],
            ).unwrap();
        }
        let report = read_message_resource_rows(
            &db,
            &[schema("MessageResourceInfo", &["message_id", "packed_info"])],
            10,
        ).unwrap();
        // Four 4 MiB rows fill the 16 MiB total budget; the fifth is skipped.
        assert_eq!(report.resources.len(), MAX_TOTAL_PACKED_INFO_BYTES / MAX_PACKED_INFO_BYTES);
        assert_eq!(report.skipped_oversized_rows, 1);
        assert_eq!(report.total_packed_info_bytes, MAX_TOTAL_PACKED_INFO_BYTES);
    }
}
