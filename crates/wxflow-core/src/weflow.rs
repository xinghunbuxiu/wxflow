
use std::{net::IpAddr, sync::Arc};

use chrono::{DateTime, SecondsFormat, Utc};
use reqwest::{Client, Url};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};

use crate::source::{
    AdapterResult, MessageDirection, SourceAccount, SourceAdapter, SourceCapabilities,
    SourceContact, SourceConversation, SourceMessage, SourcePage, SourcePlatform,
};

const MAX_PAGE_SIZE: u32 = 2_000;

#[derive(Clone)]
pub struct WeFlowHttpAdapter {
    client: Client,
    base_url: Url,
    token: Arc<str>,
    instance_id: Arc<str>,
    account_id: Arc<str>,
}

impl WeFlowHttpAdapter {
    /// Connects to a separately installed WeFlow CLI HTTP API. Only loopback
    /// URLs are accepted: chat content and the API token must stay on-device.
    pub fn new(
        base_url: &str,
        token: impl Into<String>,
        instance_id: impl Into<String>,
        account_id: impl Into<String>,
    ) -> Result<Self, String> {
        let mut url = Url::parse(base_url.trim())
            .map_err(|_| "WeFlow API URL is invalid".to_owned())?;
        if url.scheme() != "http" || url.username() != "" || url.password().is_some()
            || url.query().is_some() || url.fragment().is_some()
        {
            return Err("WeFlow API must be a plain HTTP loopback URL without user info, query or fragment".into());
        }
        let host = url.host_str().ok_or("WeFlow API URL has no host")?;
        let loopback = host.eq_ignore_ascii_case("localhost")
            || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
        if !loopback {
            return Err("WeFlow API must listen on localhost or a loopback IP address".into());
        }
        let token = token.into();
        if token.trim().len() < 16 {
            return Err("WeFlow API token is missing or too short".into());
        }
        let instance_id = instance_id.into();
        let account_id = account_id.into();
        if instance_id.trim().is_empty() || account_id.trim().is_empty() {
            return Err("WeFlow instance ID and account ID are required".into());
        }
        if !url.path().is_empty() && url.path() != "/" {
            return Err("WeFlow API URL must point to the server root".into());
        }
        url.set_path("");
        let client = Client::builder()
            .connect_timeout(std::time::Duration::from_secs(5))
            .timeout(std::time::Duration::from_secs(45))
            .build()
            .map_err(|error| format!("cannot create WeFlow HTTP client: {error}"))?;
        Ok(Self {
            client,
            base_url: url,
            token: Arc::from(token),
            instance_id: Arc::from(instance_id),
            account_id: Arc::from(account_id),
        })
    }

    pub async fn health_check(&self) -> AdapterResult<()> {
        let _: Value = self.get("/api/db/test", &[]).await?;
        Ok(())
    }

    async fn get<T: DeserializeOwned>(&self, path: &str, params: &[(&str, String)]) -> AdapterResult<T> {
        let url = self.base_url.join(path.trim_start_matches('/'))?;
        let response = self.client.get(url)
            .bearer_auth(self.token.as_ref())
            .query(params)
            .send().await?;
        let status = response.status();
        if !status.is_success() {
            return Err(io_error(format!("WeFlow API returned HTTP {}", status.as_u16())));
        }
        let envelope: ApiEnvelope = response.json().await?;
        if !envelope.success {
            return Err(io_error("WeFlow API rejected the read request"));
        }
        let data = envelope.data.ok_or_else(|| io_error("WeFlow API response has no data"))?;
        serde_json::from_value(data).map_err(|error| Box::new(error) as Box<dyn std::error::Error + Send + Sync>)
    }

    async fn parsed_messages(
        &self,
        session_id: &str,
        limit: u32,
        cursor_name: Option<&str>,
        cursor_value: Option<&str>,
    ) -> AdapterResult<Vec<WeFlowMessage>> {
        let mut params = vec![
            ("session_id", session_id.to_owned()),
            ("limit", limit.to_string()),
            ("parsed", "true".to_owned()),
        ];
        if let (Some(name), Some(value)) = (cursor_name, cursor_value) {
            params.push((name, value.to_owned()));
        }
        self.get("/api/chat/messages", &params).await
    }

    fn ensure_account(&self, source_account_id: &str) -> AdapterResult<()> {
        if source_account_id == self.account_id.as_ref() { Ok(()) }
        else { Err(io_error("requested account does not match this WeFlow provider instance")) }
    }
}

#[async_trait::async_trait]
impl SourceAdapter for WeFlowHttpAdapter {
    fn source_type(&self) -> &str { "weflow-cli" }
    fn source_instance_id(&self) -> &str { &self.instance_id }

    fn capabilities(&self) -> SourceCapabilities {
        SourceCapabilities {
            supported_platforms: vec![SourcePlatform::MacosArm64, SourcePlatform::MacosIntel, SourcePlatform::WindowsX64],
            supports_accounts: true,
            supports_contacts: true,
            supports_conversations: true,
            supports_messages: true,
            supports_search: true,
            supports_import: false,
            supports_incremental_sync: true,
            supports_live_events: false,
        }
    }

    async fn list_accounts(&self) -> AdapterResult<Vec<SourceAccount>> {
        let _: Value = self.get("/api/db/test", &[]).await?;
        let accounts: DbAccounts = self.get("/api/db/wxid", &[]).await?;
        let account = accounts.accounts.into_iter()
            .find(|account| account.wxid == self.account_id.as_ref())
            .ok_or_else(|| io_error("configured WeChat account is not present in the active WeFlow profile"))?;
        Ok(vec![SourceAccount {
            source_account_id: account.wxid,
            display_name: Some(account.path.file_name().unwrap_or_default().to_string_lossy().into_owned()),
            status: "ready".to_owned(),
        }])
    }

    async fn list_contacts(
        &self, source_account_id: &str, cursor: Option<&str>, _limit: u32,
    ) -> AdapterResult<SourcePage<SourceContact>> {
        self.ensure_account(source_account_id)?;
        if cursor.is_some() { return Err(io_error("WeFlow contacts are returned as one complete snapshot")); }
        let contacts: Vec<WeFlowContact> = self.get("/api/chat/contacts", &[("parsed", "true".into())]).await?;
        let items = contacts.into_iter().map(|contact| SourceContact {
            source_contact_id: contact.username,
            display_name: contact.display_name,
            remark: contact.remark,
            contact_type: contact.kind,
        }).collect();
        Ok(SourcePage { items, next_cursor: None, has_more: false })
    }

    async fn list_conversations(
        &self, source_account_id: &str, cursor: Option<&str>, _limit: u32,
    ) -> AdapterResult<SourcePage<SourceConversation>> {
        self.ensure_account(source_account_id)?;
        if cursor.is_some() { return Err(io_error("WeFlow sessions are returned as one complete snapshot")); }
        let sessions: Vec<WeFlowSession> = self.get("/api/chat/sessions", &[("limit", "0".into())]).await?;
        let items = sessions.into_iter().map(|session| {
            let conversation_type = if session.username.ends_with("@chatroom") {
                "group"
            } else if session.username.starts_with("gh_") {
                "official"
            } else {
                "direct"
            };
            SourceConversation {
                source_conversation_id: session.username,
                conversation_type: conversation_type.to_owned(),
                title: Some(session.display_name),
                last_message_at: timestamp(session.last_timestamp),
            }
        }).collect();
        Ok(SourcePage { items, next_cursor: None, has_more: false })
    }

    async fn list_messages(
        &self, source_account_id: &str, source_conversation_id: &str,
        cursor: Option<&str>, limit: u32,
    ) -> AdapterResult<SourcePage<SourceMessage>> {
        self.ensure_account(source_account_id)?;
        let page_size = limit.clamp(1, MAX_PAGE_SIZE);
        let state = cursor.map(decode_cursor).transpose()?;
        match state {
            Some(CursorState::After { after }) => {
                // The after endpoint returns all new messages newest-first.
                let messages = self.parsed_messages(source_conversation_id, 0, Some("after"), Some(&after)).await?;
                let newest = messages.first().map(|message| message.cursor.clone()).unwrap_or(after);
                let items = messages.into_iter().rev()
                    .map(|message| map_message(message, source_conversation_id)).collect();
                Ok(SourcePage {
                    items,
                    next_cursor: Some(encode_cursor(&CursorState::After { after: newest })),
                    has_more: false,
                })
            }
            Some(CursorState::Before { before, watermark }) => {
                let messages = self.parsed_messages(source_conversation_id, page_size, Some("before"), Some(&before)).await?;
                let has_more = messages.len() as u32 == page_size;
                let next_cursor = if has_more {
                    let oldest = messages.last().map(|message| message.cursor.clone()).unwrap_or(before);
                    CursorState::Before { before: oldest, watermark }
                } else {
                    CursorState::After { after: watermark }
                };
                Ok(SourcePage {
                    items: messages.into_iter().rev()
                        .map(|message| map_message(message, source_conversation_id)).collect(),
                    next_cursor: Some(encode_cursor(&next_cursor)),
                    has_more,
                })
            }
            None => {
                let messages = self.parsed_messages(source_conversation_id, page_size, None, None).await?;
                if messages.is_empty() {
                    return Ok(SourcePage { items: Vec::new(), next_cursor: None, has_more: false });
                }
                let watermark = messages[0].cursor.clone();
                let has_more = messages.len() as u32 == page_size;
                let next_cursor = if has_more {
                    CursorState::Before {
                        before: messages.last().map(|message| message.cursor.clone()).unwrap_or_else(|| watermark.clone()),
                        watermark,
                    }
                } else {
                    CursorState::After { after: watermark }
                };
                Ok(SourcePage {
                    items: messages.into_iter().rev()
                        .map(|message| map_message(message, source_conversation_id)).collect(),
                    next_cursor: Some(encode_cursor(&next_cursor)),
                    has_more,
                })
            }
        }
    }

    async fn search_messages(
        &self, source_account_id: &str, query: &str, cursor: Option<&str>, limit: u32,
    ) -> AdapterResult<SourcePage<SourceMessage>> {
        self.ensure_account(source_account_id)?;
        let offset = cursor.unwrap_or("0").parse::<u32>()
            .map_err(|_| io_error("invalid WeFlow search cursor"))?;
        let limit = limit.clamp(1, MAX_PAGE_SIZE);
        let params = vec![
            ("keyword", query.to_owned()),
            ("limit", limit.to_string()),
            ("offset", offset.to_string()),
            ("parsed", "true".to_owned()),
        ];
        let messages: Vec<WeFlowSearchMessage> = self.get("/api/chat/search", &params).await?;
        let has_more = messages.len() as u32 == limit;
        let next_cursor = has_more.then(|| (offset + limit).to_string());
        let items = messages.into_iter().map(|message| map_message(message.message, &message.session_id)).collect();
        Ok(SourcePage { items, next_cursor, has_more })
    }
}

#[derive(Deserialize)]
struct ApiEnvelope { success: bool, data: Option<Value> }
#[derive(Deserialize)]
struct DbAccounts { accounts: Vec<DbAccount> }
#[derive(Deserialize)]
struct DbAccount { wxid: String, path: std::path::PathBuf }
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WeFlowContact { username: String, display_name: String, remark: Option<String>, #[serde(rename = "type")] kind: String }
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WeFlowSession { username: String, last_timestamp: i64, display_name: String }
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WeFlowMessage {
    local_id: i64, server_id: String, local_type: i64, create_time: i64,
    is_send: i64, sender_username: Option<String>, parsed_content: String,
    raw_content: String, message_key: String, #[serde(rename = "_cursor")] cursor: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WeFlowSearchMessage {
    #[serde(flatten)] message: WeFlowMessage,
    #[serde(rename = "_session_id")] session_id: String,
}
#[derive(Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
enum CursorState { Before { before: String, watermark: String }, After { after: String } }

fn encode_cursor(cursor: &CursorState) -> String { serde_json::to_string(cursor).unwrap_or_default() }
fn decode_cursor(cursor: &str) -> AdapterResult<CursorState> {
    serde_json::from_str(cursor).map_err(|_| io_error("invalid WeFlow message cursor"))
}

fn map_message(message: WeFlowMessage, session_id: &str) -> SourceMessage {
    let direction = if message.local_type == 10_000 { MessageDirection::System }
        else if message.is_send != 0 { MessageDirection::Outgoing }
        else { MessageDirection::Incoming };
    let sender = if message.is_send == 0 && message.local_type != 10_000 { message.sender_username.clone() } else { None };
    let source_message_id = if !message.message_key.is_empty() { message.message_key.clone() }
        else if message.server_id != "0" && !message.server_id.is_empty() { format!("server:{}:{}", message.server_id, message.create_time) }
        else { format!("local:{}:{}", message.local_id, message.create_time) };
    let message_type = match message.local_type {
        1 => "text", 3 => "image", 34 => "voice", 43 => "video", 47 => "emoji",
        49 => "app", 10_000 => "system", _ => "other",
    };
    SourceMessage {
        source_message_id,
        source_conversation_id: session_id.to_owned(),
        sender_source_contact_id: sender,
        direction,
        message_type: if message_type == "other" { format!("wechat:{}", message.local_type) } else { message_type.to_owned() },
        content_text: if message.parsed_content.is_empty() { None } else { Some(message.parsed_content.clone()) },
        source_created_at: timestamp(message.create_time).unwrap_or_else(|| message.create_time.to_string()),
        raw_metadata: Some(json!({
            "localId":message.local_id,"serverId":message.server_id,"localType":message.local_type,
            "rawContent":message.raw_content,"parsedContent":message.parsed_content,
            "messageKey":message.message_key,"cursor":message.cursor
        })),
    }
}

fn timestamp(unix_seconds: i64) -> Option<String> {
    DateTime::<Utc>::from_timestamp(unix_seconds, 0)
        .map(|date| date.to_rfc3339_opts(SecondsFormat::Secs, true))
}
fn io_error(message: impl Into<String>) -> Box<dyn std::error::Error + Send + Sync> {
    Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, message.into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_loopback_http_endpoints_are_accepted() {
        assert!(WeFlowHttpAdapter::new("http://127.0.0.1:18108", "1234567890123456", "m1", "wxid_a").is_ok());
        assert!(WeFlowHttpAdapter::new("http://localhost:18108", "1234567890123456", "m1", "wxid_a").is_ok());
        assert!(WeFlowHttpAdapter::new("https://example.com", "1234567890123456", "m1", "wxid_a").is_err());
        assert!(WeFlowHttpAdapter::new("http://192.168.1.20:18108", "1234567890123456", "m1", "wxid_a").is_err());
    }
    #[test]
    fn cursor_round_trips_full_scan_and_incremental_modes() {
        let before = CursorState::Before { before: "older".into(), watermark: "newest".into() };
        let decoded = decode_cursor(&encode_cursor(&before)).unwrap();
        assert!(matches!(decoded, CursorState::Before { before, watermark } if before == "older" && watermark == "newest"));
        let after = CursorState::After { after: "newest".into() };
        let decoded = decode_cursor(&encode_cursor(&after)).unwrap();
        assert!(matches!(decoded, CursorState::After { after } if after == "newest"));
    }
}
