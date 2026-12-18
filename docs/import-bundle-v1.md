# wxflow JSON Bundle v1

This file defines the portable, read-only import format accepted by the desktop
application. It is intended for user-selected local files; wxflow does not
upload the bundle or modify the source application.

## Example

```json
{
  "schema_version": 1,
  "source_type": "wxauto",
  "source_instance_id": "wxauto-local-install-1",
  "exported_at": "2026-12-18T12:00:00+08:00",
  "accounts": [
    {
      "source_account_id": "wxid_self",
      "display_name": "My WeChat",
      "status": "imported",
      "contacts": [
        {
          "source_contact_id": "wxid_alice",
          "display_name": "Alice",
          "remark": "Customer",
          "contact_type": "friend"
        }
      ],
      "conversations": [
        {
          "source_conversation_id": "wxid_alice",
          "conversation_type": "direct",
          "title": "Alice",
          "last_message_at": "2026-12-18T11:00:00+08:00",
          "messages": [
            {
              "source_message_id": "msg-0001",
              "sender_source_contact_id": "wxid_alice",
              "direction": "incoming",
              "message_type": "text",
              "content_text": "Need a quotation",
              "source_created_at": "2026-12-18T11:00:00+08:00",
              "raw_metadata": {
                "original_type": "text"
              }
            }
          ]
        }
      ]
    }
  ]
}
```

## Field rules

- `schema_version` must be `1`.
- `source_type` identifies the original provider (for example `wxauto` or
  `wechat_export`).
- `source_instance_id` identifies one configured source instance and must
  remain stable across repeated imports/reconnects from that instance. It is
  optional for older v1 bundles; omitted values map to `legacy-default`.
- The durable account identity is `(source_type, source_instance_id,
  source_account_id)`. Separate instances may contain the same upstream
  account ID without merging their local histories.
- `exported_at` and each message's `source_created_at` are required strings.
  Preserve the source timestamp and timezone exactly; wxflow does not guess
  timezone conversions.
- Account, contact, conversation, and message IDs are source IDs, not wxflow
  local database IDs.
- `direction` accepts `incoming`, `outgoing`, `system`, or `unknown`.
- `raw_metadata` is optional JSON data for source-specific fields not yet
  represented in the normalized model.
- `status`, `contacts`, `conversations`, and conversation `messages` may
  be omitted where defaults are documented by the parser. Use explicit empty
  arrays when the source confirms there are no records.
- Duplicate account IDs, contact IDs within an account, conversation IDs
  within an account, or message IDs within a conversation are rejected.
- Message timestamps and source IDs are required before any records are
  persisted. A validation failure rejects the entire bundle before sync starts.

## Import behavior

The desktop import command accepts JSON files up to 100 MiB. It validates the
complete bundle, registers a platform-neutral import adapter, then runs the
normal sync coordinator into local SQLite. Re-importing the same source IDs is
idempotent. The import provider advertises import/search but does not advertise
incremental synchronization or live events.

The format is an interchange contract, not a promise that wxauto-mcp currently
exports this exact structure. A converter from any external export format must
map its records into this schema while retaining original IDs, timestamps,
message direction, and source metadata.
