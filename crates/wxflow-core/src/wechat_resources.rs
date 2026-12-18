//! Opaque, bounded extraction of WeChat message-resource index rows.
//!
//! Resource payloads are deliberately not decoded here. Their packed format
//! varies by client version; preserving the raw bytes and message ID avoids
//! inventing a DAT filename/hash relationship.

use rusqlite::{types::ValueRef, Connection};
use serde::Serialize;

use crate::wechat_db::TableSchema;

const MAX_RESOURCE_ROWS: usize = 5_000;
const MAX_PACKED_INFO_BYTES: usize = 4 * 1024 * 1024;
const MAX_TOTAL_PACKED_INFO_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeMessageResourceRecord {
    pub table_name: String,
    pub message_id: String,
    /// Opaque packed_info bytes; caller must not interpret as a path or digest.
    pub packed_info: Vec<u8>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeMessageResourceDetail {
    pub table_name: String,
    pub resource_id: String,
    pub data_index: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeMessageResourceRead {
    pub resources: Vec<NativeMessageResourceRecord>,
    pub details: Vec<NativeMessageResourceDetail>,
    pub skipped_oversized_rows: usize,
    pub total_packed_info_bytes: usize,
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
    const MAX_INDEX_FIELD_BYTES: usize = 4096;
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

/// Read recognized resource index/detail tables without assuming packed_info's
/// internal protobuf layout or inferring any cache-file path.
pub fn read_message_resource_rows(
    connection: &Connection,
    schemas: &[TableSchema],
    row_limit: usize,
) -> Result<NativeMessageResourceRead, String> {
    if row_limit == 0 || row_limit > MAX_RESOURCE_ROWS {
        return Err(format!("资源行数限制必须在 1..={MAX_RESOURCE_ROWS}"));
    }

    let mut result = NativeMessageResourceRead {
        resources: Vec::new(),
        details: Vec::new(),
        skipped_oversized_rows: 0,
        total_packed_info_bytes: 0,
    };

    for schema in schemas {
        let table_lower = schema.name.to_ascii_lowercase();
        if table_lower == "messageresourceinfo" {
            let Some(message_id_col) = column(schema, &["message_id", "msg_id", "local_id"]) else { continue };
            let Some(packed_info_col) = column(schema, &["packed_info", "packedinfo", "resource_info"]) else { continue };
            let sql = format!(
                "SELECT {}, {} FROM {} LIMIT ?1",
                quote_identifier(message_id_col),
                quote_identifier(packed_info_col),
                quote_identifier(&schema.name),
            );
            let mut statement = connection.prepare(&sql).map_err(|e| format!("准备消息资源索引查询失败: {e}"))?;
            let rows = statement.query_map([row_limit as i64], |row| {
                let message_id = value_as_string(row.get_ref(0)?).unwrap_or_default();
                let packed = match row.get_ref(1)? {
                    ValueRef::Blob(v) if v.len() <= MAX_PACKED_INFO_BYTES => Some(v.to_vec()),
                    ValueRef::Text(v) if v.len() <= MAX_PACKED_INFO_BYTES => Some(v.to_vec()),
                    ValueRef::Null => Some(Vec::new()),
                    ValueRef::Integer(v) => Some(v.to_le_bytes().to_vec()),
                    ValueRef::Real(v) => Some(v.to_le_bytes().to_vec()),
                    ValueRef::Blob(_) | ValueRef::Text(_) => None,
                };
                Ok((message_id, packed))
            }).map_err(|e| format!("查询消息资源索引失败: {e}"))?;

            for row in rows {
                let (message_id, packed_info) = row.map_err(|e| format!("读取消息资源索引失败: {e}"))?;
                let Some(packed_info) = packed_info else {
                    result.skipped_oversized_rows += 1;
                    continue;
                };
                if result.total_packed_info_bytes.saturating_add(packed_info.len()) > MAX_TOTAL_PACKED_INFO_BYTES {
                    result.skipped_oversized_rows += 1;
                    continue;
                }
                result.total_packed_info_bytes += packed_info.len();
                result.resources.push(NativeMessageResourceRecord {
                    table_name: schema.name.clone(),
                    message_id,
                    packed_info,
                });
            }
        } else if table_lower == "messageresourcedetail" {
            let Some(resource_id_col) = column(schema, &["resource_id", "resourceid", "id"]) else { continue };
            let Some(data_index_col) = column(schema, &["data_index", "dataindex", "index"]) else { continue };
            let sql = format!(
                "SELECT {}, {} FROM {} LIMIT ?1",
                quote_identifier(resource_id_col),
                quote_identifier(data_index_col),
                quote_identifier(&schema.name),
            );
            let mut statement = connection.prepare(&sql).map_err(|e| format!("准备资源明细查询失败: {e}"))?;
            let rows = statement.query_map([row_limit as i64], |row| {
                let resource_id = value_as_string(row.get_ref(0)?).unwrap_or_default();
                let data_index = value_as_string(row.get_ref(1)?).unwrap_or_default();
                Ok((resource_id, data_index))
            }).map_err(|e| format!("查询资源明细失败: {e}"))?;
            for row in rows {
                let (resource_id, data_index) = row.map_err(|e| format!("读取资源明细失败: {e}"))?;
                result.details.push(NativeMessageResourceDetail {
                    table_name: schema.name.clone(),
                    resource_id,
                    data_index,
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

    #[test]
    fn reads_opaque_message_resource_and_detail_rows() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE MessageResourceInfo(message_id INTEGER, packed_info BLOB);
             INSERT INTO MessageResourceInfo VALUES(42, X'01020304');
             CREATE TABLE MessageResourceDetail(resource_id INTEGER, data_index TEXT);
             INSERT INTO MessageResourceDetail VALUES(7, 'img_7.dat');"
        ).unwrap();
        let report = read_message_resource_rows(
            &db,
            &[
                schema("MessageResourceInfo", &["message_id", "packed_info"]),
                schema("MessageResourceDetail", &["resource_id", "data_index"]),
            ],
            20,
        ).unwrap();
        assert_eq!(report.resources.len(), 1);
        assert_eq!(report.resources[0].message_id, "42");
        assert_eq!(report.resources[0].packed_info, vec![1, 2, 3, 4]);
        assert_eq!(report.details[0].resource_id, "7");
        assert_eq!(report.details[0].data_index, "img_7.dat");
    }

    #[test]
    fn rejects_unbounded_row_limits() {
        let db = Connection::open_in_memory().unwrap();
        assert!(read_message_resource_rows(&db, &[], 0).is_err());
        assert!(read_message_resource_rows(&db, &[], MAX_RESOURCE_ROWS + 1).is_err());
    }

    #[test]
    fn enforces_total_packed_info_budget() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE MessageResourceInfo(message_id INTEGER, packed_info BLOB);"
        ).unwrap();
        let payload = vec![7u8; MAX_PACKED_INFO_BYTES];
        db.execute(
            "INSERT INTO MessageResourceInfo VALUES(1, ?1)",
            [&payload],
        ).unwrap();
        db.execute(
            "INSERT INTO MessageResourceInfo VALUES(2, ?1)",
            [&payload],
        ).unwrap();
        let report = read_message_resource_rows(
            &db,
            &[schema("MessageResourceInfo", &["message_id", "packed_info"])],
            10,
        ).unwrap();
        assert_eq!(report.resources.len(), 1);
        assert_eq!(report.skipped_oversized_rows, 1);
        assert_eq!(report.total_packed_info_bytes, MAX_PACKED_INFO_BYTES);
    }
}
