//! Bounded, read-only extraction of native WeChat contact rows.
//!
//! Only verified username keys are imported. Display fields are retained as
//! source observations; this reader does not infer identity from nicknames.

use rusqlite::{types::ValueRef, Connection};
use serde::Serialize;

use crate::wechat_db::TableSchema;

const MAX_CONTACT_ROWS: usize = 50_000;
const MAX_CONTACT_FIELD_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeWeChatContact {
    pub username: String,
    pub nickname: Option<String>,
    pub remark: Option<String>,
    pub alias: Option<String>,
    pub mobile: Option<String>,
    pub signature: Option<String>,
    pub avatar_url: Option<String>,
    pub contact_type: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeWeChatContactRead {
    pub contacts: Vec<NativeWeChatContact>,
    pub skipped_invalid_rows: usize,
    pub skipped_oversized_fields: usize,
}

fn quote_identifier(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}

fn column<'a>(schema: &'a TableSchema, aliases: &[&str]) -> Option<&'a str> {
    schema.columns.iter()
        .find(|col| aliases.iter().any(|alias| col.name.eq_ignore_ascii_case(alias)))
        .map(|col| col.name.as_str())
}

fn read_text(value: ValueRef<'_>) -> Result<Option<String>, ()> {
    let value = match value {
        ValueRef::Null => return Ok(None),
        ValueRef::Text(bytes) if bytes.len() <= MAX_CONTACT_FIELD_BYTES => {
            String::from_utf8_lossy(bytes).into_owned()
        }
        ValueRef::Integer(number) => number.to_string(),
        ValueRef::Real(number) if number.is_finite() => number.to_string(),
        ValueRef::Blob(bytes) if bytes.len() <= MAX_CONTACT_FIELD_BYTES => {
            String::from_utf8_lossy(bytes).into_owned()
        }
        ValueRef::Text(_) | ValueRef::Blob(_) | ValueRef::Real(_) => return Err(()),
    };
    let value = value.trim().to_owned();
    if value.is_empty() { Ok(None) } else { Ok(Some(value)) }
}

fn read_optional(row: &rusqlite::Row<'_>, index: Option<usize>) -> rusqlite::Result<Result<Option<String>, ()>> {
    match index {
        Some(index) => Ok(read_text(row.get_ref(index)?)),
        None => Ok(Ok(None)),
    }
}

pub fn read_contact_rows(
    connection: &Connection,
    schemas: &[TableSchema],
    row_limit: usize,
) -> Result<NativeWeChatContactRead, String> {
    if row_limit == 0 || row_limit > MAX_CONTACT_ROWS {
        return Err(format!("联系人读取上限必须在 1..={MAX_CONTACT_ROWS}"));
    }

    let mut result = NativeWeChatContactRead {
        contacts: Vec::new(),
        skipped_invalid_rows: 0,
        skipped_oversized_fields: 0,
    };

    for schema in schemas.iter().filter(|schema| schema.name.eq_ignore_ascii_case("contact")) {
        let username = column(schema, &["username", "user_name", "userName"]);
        let Some(username) = username else { continue };
        let nickname = column(schema, &["nickname", "nick_name", "nickName"]);
        let remark = column(schema, &["remark", "remark_name", "remarkName"]);
        let alias = column(schema, &["alias", "wechat_alias", "alias_name"]);
        let mobile = column(schema, &["mobile", "mobile_phone", "phone", "telephone"]);
        let signature = column(schema, &["signature", "sign"]);
        let avatar = column(schema, &[
            "avatar_url", "avatarUrl", "big_head_url", "bigHeadUrl", "big_head_img_url", "bigHeadImgUrl",
            "head_url", "headUrl", "small_head_url", "smallHeadUrl", "small_head_img_url", "smallHeadImgUrl",
        ]);
        let contact_type = column(schema, &["type", "contact_type", "verify_flag"]);
        let selected = [Some(username), nickname, remark, alias, mobile, signature, avatar, contact_type];
        let sql = format!(
            "SELECT {} FROM {} LIMIT ?1",
            selected.iter().map(|name| name.map(quote_identifier).unwrap_or_else(|| "NULL".to_owned())).collect::<Vec<_>>().join(", "),
            quote_identifier(&schema.name),
        );
        let mut statement = connection.prepare(&sql)
            .map_err(|error| format!("准备联系人表 {} 查询失败: {error}", schema.name))?;
        let rows = statement.query_map([row_limit as i64], |row| {
            let username = read_text(row.get_ref(0)?);
            let values = [
                read_optional(row, nickname.map(|_| 1))?,
                read_optional(row, remark.map(|_| 2))?,
                read_optional(row, alias.map(|_| 3))?,
                read_optional(row, mobile.map(|_| 4))?,
                read_optional(row, signature.map(|_| 5))?,
                read_optional(row, avatar.map(|_| 6))?,
                read_optional(row, contact_type.map(|_| 7))?,
            ];
            Ok((username, values))
        }).map_err(|error| format!("查询联系人表 {} 失败: {error}", schema.name))?;

        for row in rows {
            let (username, values) = row.map_err(|error| format!("读取联系人表 {} 失败: {error}", schema.name))?;
            let username = match username {
                Ok(Some(value)) if value.len() <= MAX_CONTACT_FIELD_BYTES => value,
                Ok(_) => { result.skipped_invalid_rows += 1; continue; }
                Err(()) => { result.skipped_oversized_fields += 1; continue; }
            };
            let mut parsed = Vec::with_capacity(values.len());
            let mut oversized = false;
            for value in values {
                match value {
                    Ok(value) => parsed.push(value),
                    Err(()) => { oversized = true; parsed.push(None); }
                }
            }
            if oversized { result.skipped_oversized_fields += 1; }
            result.contacts.push(NativeWeChatContact {
                username,
                nickname: parsed[0].take(),
                remark: parsed[1].take(),
                alias: parsed[2].take(),
                mobile: parsed[3].take(),
                signature: parsed[4].take(),
                avatar_url: parsed[5].take(),
                contact_type: parsed[6].take(),
            });
            if result.contacts.len() >= row_limit { break; }
        }
    }

    result.contacts.sort_by(|left, right| left.username.cmp(&right.username));
    result.contacts.dedup_by(|left, right| left.username == right.username);
    Ok(result)
}

pub fn read_contacts_from_database_file(
    account_root: &std::path::Path,
    relative_path: &str,
    cache_root: &std::path::Path,
    key_candidate: Option<&str>,
    row_limit: usize,
) -> Result<NativeWeChatContactRead, String> {
    let opened = crate::wechat_schema::open_database_file(account_root, relative_path, cache_root, key_candidate)?;
    let schemas = crate::wechat_db::inspect_schema(opened.connection())?;
    read_contact_rows(opened.connection(), &schemas, row_limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_native_contact_fields_by_column_signature() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(
            "CREATE TABLE contact(UserName TEXT, NickName TEXT, Remark TEXT, Alias TEXT, Mobile TEXT, Signature TEXT, AvatarUrl TEXT);
             INSERT INTO contact VALUES ('wxid_a', 'Alice', 'VIP Alice', 'alice123', '13800000000', 'buyer', 'https://example.com/alice.jpg');"
        ).unwrap();
        let schemas = crate::wechat_db::inspect_schema(&connection).unwrap();
        let result = read_contact_rows(&connection, &schemas, 10).unwrap();
        assert_eq!(result.contacts.len(), 1);
        assert_eq!(result.contacts[0].username, "wxid_a");
        assert_eq!(result.contacts[0].nickname.as_deref(), Some("Alice"));
        assert_eq!(result.contacts[0].remark.as_deref(), Some("VIP Alice"));
        assert_eq!(result.contacts[0].alias.as_deref(), Some("alice123"));
        assert_eq!(result.contacts[0].avatar_url.as_deref(), Some("https://example.com/alice.jpg"));
    }

    #[test]
    fn rejects_contact_read_limits_outside_the_safety_budget() {
        let connection = Connection::open_in_memory().unwrap();
        assert!(read_contact_rows(&connection, &[], 0).is_err());
        assert!(read_contact_rows(&connection, &[], MAX_CONTACT_ROWS + 1).is_err());
    }
}
