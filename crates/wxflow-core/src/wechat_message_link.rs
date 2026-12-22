//! Exact, conservative linking between resource-index rows and message rows.
//!
//! Resource indexes and message shards may live in different databases. This
//! module deliberately performs no fuzzy matching: server IDs take priority,
//! and local-ID fallback is accepted only when it is unique across the supplied
//! message rows. A conflicting composite identity is never silently repaired.

use std::collections::HashMap;

use serde::Serialize;

use crate::{
    wechat_messages::NativeWeChatMessage,
    wechat_resources::NativeMessageResourceRecord,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceMessageLinkStatus {
    Matched,
    Ambiguous,
    Unmatched,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkedMessageIdentity {
    pub table_name: String,
    pub conversation_ref: String,
    pub conversation_username: Option<String>,
    pub local_id: Option<i64>,
    pub server_id: Option<i64>,
    pub create_time: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceMessageLink {
    pub resource_message_id: String,
    pub resource_message_local_id: Option<String>,
    pub resource_message_server_id: Option<String>,
    pub chat_username: Option<String>,
    pub status: ResourceMessageLinkStatus,
    pub candidate_count: usize,
    pub message: Option<LinkedMessageIdentity>,
}

fn identity(message: &NativeWeChatMessage) -> LinkedMessageIdentity {
    LinkedMessageIdentity {
        table_name: message.table_name.clone(),
        conversation_ref: message.conversation_ref.clone(),
        conversation_username: message.conversation_username.clone(),
        local_id: message.local_id,
        server_id: message.server_id,
        create_time: message.create_time,
    }
}

/// Link every resource row to a message row using stable message identifiers.
///
/// Rules:
/// - If the resource row has a server ID, it must match that ID. If it also has
///   a local ID, both IDs must match the same row.
/// - If it has no server ID, local-ID fallback is allowed only for a unique
///   candidate across all supplied shards.
/// - Duplicate candidates are reported as ambiguous, never selected by order.
pub fn link_resource_messages(
    resources: &[NativeMessageResourceRecord],
    messages: &[NativeWeChatMessage],
) -> Vec<ResourceMessageLink> {
    let mut by_server = HashMap::<i64, Vec<&NativeWeChatMessage>>::new();
    let mut by_local = HashMap::<i64, Vec<&NativeWeChatMessage>>::new();

    for message in messages {
        if let Some(server_id) = message.server_id {
            by_server.entry(server_id).or_default().push(message);
        }
        if let Some(local_id) = message.local_id {
            by_local.entry(local_id).or_default().push(message);
        }
    }

    resources.iter().map(|resource| {
        let raw_server_id = resource.message_svr_id.as_deref().filter(|value| !value.is_empty());
        let server_id = raw_server_id.and_then(|value| value.parse::<i64>().ok());
        let raw_local_id = resource.message_local_id.as_deref().filter(|value| !value.is_empty());
        let local_id = raw_local_id.and_then(|value| value.parse::<i64>().ok());

        let candidates: Vec<&NativeWeChatMessage> = if raw_server_id.is_some() {
            // A present but malformed server ID is not permission to fall back
            // to a weaker local identifier.
            match server_id {
                Some(server_id) => by_server.get(&server_id).into_iter().flatten()
                    .copied()
                    .filter(|message| {
                        raw_local_id.is_none() || local_id.map(|id| message.local_id == Some(id)).unwrap_or(false)
                    })
                    .collect(),
                None => Vec::new(),
            }
        } else if raw_local_id.is_some() {
            match local_id {
                Some(local_id) => by_local.get(&local_id).cloned().unwrap_or_default(),
                None => Vec::new(),
            }
        } else {
            Vec::new()
        };

        let (status, message) = match candidates.as_slice() {
            [single] => (ResourceMessageLinkStatus::Matched, Some(identity(single))),
            [] => (ResourceMessageLinkStatus::Unmatched, None),
            _ => (ResourceMessageLinkStatus::Ambiguous, None),
        };

        ResourceMessageLink {
            resource_message_id: resource.message_id.clone(),
            resource_message_local_id: resource.message_local_id.clone(),
            resource_message_server_id: resource.message_svr_id.clone(),
            chat_username: resource.chat_username.clone(),
            status,
            candidate_count: candidates.len(),
            message,
        }
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        wechat_messages::MessageContentStatus,
        wechat_resources::NativeMessageResourceRecord,
    };

    fn message(table: &str, local_id: i64, server_id: i64) -> NativeWeChatMessage {
        NativeWeChatMessage {
            table_name: table.to_owned(),
            conversation_ref: table.trim_start_matches("Msg_").to_owned(),
            conversation_username: None,
            local_id: Some(local_id),
            server_id: Some(server_id),
            local_type: Some(1),
            raw_local_type: Some(1),
            sort_seq: Some(local_id),
            create_time: Some(1_700_000_000),
            real_sender_id: None,
            sender_username: None,
            content: None,
            payload_kind: crate::wechat_messages::MessagePayloadKind::BinaryOrUnavailable,
            xml_metadata: None,
            content_status: MessageContentStatus::Missing,
            compression_type: None,
        }
    }

    fn resource(message_id: &str, local_id: Option<&str>, server_id: Option<&str>) -> NativeMessageResourceRecord {
        NativeMessageResourceRecord {
            table_name: "MessageResourceInfo".to_owned(),
            message_id: message_id.to_owned(),
            chat_id: None,
            chat_username: Some("wxid_contact".to_owned()),
            message_local_id: local_id.map(str::to_owned),
            message_svr_id: server_id.map(str::to_owned),
            resource_md5: None,
            packed_info: Vec::new(),
        }
    }

    #[test]
    fn links_by_composite_server_and_local_identity() {
        let resources = vec![resource("r1", Some("12"), Some("9002"))];
        let messages = vec![message("Msg_a", 11, 9001), message("Msg_b", 12, 9002)];
        let links = link_resource_messages(&resources, &messages);
        assert_eq!(links[0].status, ResourceMessageLinkStatus::Matched);
        assert_eq!(links[0].message.as_ref().unwrap().table_name, "Msg_b");
    }

    #[test]
    fn refuses_to_fallback_when_server_and_local_ids_conflict() {
        let resources = vec![resource("r1", Some("99"), Some("9002"))];
        let messages = vec![message("Msg_a", 12, 9002), message("Msg_b", 99, 9003)];
        let links = link_resource_messages(&resources, &messages);
        assert_eq!(links[0].status, ResourceMessageLinkStatus::Unmatched);
    }

    #[test]
    fn local_id_fallback_requires_global_uniqueness() {
        let resources = vec![resource("r1", Some("12"), None)];
        let unique = link_resource_messages(&resources, &[message("Msg_a", 12, 9001)]);
        assert_eq!(unique[0].status, ResourceMessageLinkStatus::Matched);

        let ambiguous = link_resource_messages(
            &resources,
            &[message("Msg_a", 12, 9001), message("Msg_b", 12, 9002)],
        );
        assert_eq!(ambiguous[0].status, ResourceMessageLinkStatus::Ambiguous);
        assert_eq!(ambiguous[0].candidate_count, 2);
        assert!(ambiguous[0].message.is_none());
    }

    #[test]
    fn malformed_present_server_id_does_not_fall_back_to_local_id() {
        let resources = vec![resource("r1", Some("12"), Some("not-a-number"))];
        let messages = vec![message("Msg_a", 12, 9001)];
        let links = link_resource_messages(&resources, &messages);
        assert_eq!(links[0].status, ResourceMessageLinkStatus::Unmatched);
    }

    #[test]
    fn duplicate_server_ids_are_reported_as_ambiguous() {
        let resources = vec![resource("r1", None, Some("9001"))];
        let messages = vec![message("Msg_a", 1, 9001), message("Msg_b", 2, 9001)];
        let links = link_resource_messages(&resources, &messages);
        assert_eq!(links[0].status, ResourceMessageLinkStatus::Ambiguous);
    }
}
