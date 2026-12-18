use sqlx::{sqlite::SqlitePoolOptions, Row};

#[tokio::test]
async fn source_instance_migration_preserves_existing_graph_and_foreign_keys() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("in-memory database should connect");

    sqlx::raw_sql(include_str!("../migrations/0001_initial.sql"))
        .execute(&pool).await.unwrap();
    sqlx::raw_sql(include_str!("../migrations/0002_message_direction.sql"))
        .execute(&pool).await.unwrap();
    sqlx::raw_sql(include_str!("../migrations/0003_account_sync_state.sql"))
        .execute(&pool).await.unwrap();

    sqlx::query("INSERT INTO source_account (id, source_type, source_account_id, display_name) VALUES ('account-old', 'wxauto', 'wxid-self', 'Old account')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO contact (id, account_id, source_contact_id, display_name) VALUES ('contact-old', 'account-old', 'wxid-customer', 'Customer')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO conversation (id, account_id, source_conversation_id, conversation_type, title) VALUES ('conversation-old', 'account-old', 'wxid-customer', 'direct', 'Customer')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO message (id, conversation_id, source_message_id, sender_contact_id, message_type, content_text, source_created_at) VALUES ('message-old', 'conversation-old', 'msg-1', 'contact-old', 'text', 'Need a quote', '2026-12-18T10:00:00+08:00')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO sync_checkpoint (id, account_id, scope_type, source_scope_id, cursor) VALUES ('checkpoint-old', 'account-old', 'messages', 'wxid-customer', 'cursor-1')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO customer_fact (id, contact_id, fact_key, fact_value, evidence_kind, confidence, first_observed_at) VALUES ('fact-old', 'contact-old', 'need', 'quotation', 'explicit', 0.95, '2026-12-18T10:00:00+08:00')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO customer_fact_evidence (fact_id, message_id, evidence_role, excerpt) VALUES ('fact-old', 'message-old', 'supports', 'Need a quote')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO followup_task (id, contact_id, related_conversation_id, title, rationale, suggested_action) VALUES ('task-old', 'contact-old', 'conversation-old', 'Send quotation', 'Customer asked for a quote', 'Prepare a quotation')")
        .execute(&pool).await.unwrap();

    // SQLx 0.8.6 opens a transaction around each SQLite migration.
    sqlx::query("BEGIN").execute(&pool).await.unwrap();
    sqlx::raw_sql(include_str!("../migrations/0004_source_instance_identity.sql"))
        .execute(&pool).await.unwrap();
    sqlx::query("COMMIT").execute(&pool).await.unwrap();

    sqlx::raw_sql(include_str!("../migrations/0005_provider_instance.sql"))
        .execute(&pool).await.unwrap();
    sqlx::raw_sql(include_str!("../migrations/0006_macos_arm64.sql"))
        .execute(&pool).await.unwrap();
    sqlx::raw_sql(include_str!("../migrations/0007_customer_memory.sql"))
        .execute(&pool).await.unwrap();
    sqlx::raw_sql(include_str!("../migrations/0008_customer_event_evidence_excerpt.sql"))
        .execute(&pool).await.unwrap();
    sqlx::raw_sql(include_str!("../migrations/0012_message_observation_retention.sql"))
        .execute(&pool).await.unwrap();

    let contact_delete = sqlx::query("DELETE FROM contact WHERE id='contact-old'")
        .execute(&pool).await;
    assert!(contact_delete.is_err(), "historical contacts must not be hard-deleted");
    let retained_sender: Option<String> = sqlx::query_scalar(
        "SELECT sender_contact_id FROM message WHERE id='message-old'"
    ).fetch_one(&pool).await.unwrap();
    assert_eq!(retained_sender.as_deref(), Some("contact-old"));
    let retained_evidence: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM customer_fact_evidence WHERE fact_id='fact-old' AND message_id='message-old'"
    ).fetch_one(&pool).await.unwrap();
    assert_eq!(retained_evidence, 1);


    let seeded_instances: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM source_instance WHERE source_type = 'wxauto' AND id = 'legacy-default'"
    ).fetch_one(&pool).await.unwrap();
    assert_eq!(seeded_instances, 1);

    let instance_id: String = sqlx::query_scalar(
        "SELECT source_instance_id FROM source_account WHERE id = 'account-old'"
    ).fetch_one(&pool).await.unwrap();
    assert_eq!(instance_id, "legacy-default");

    for (table, expected) in [
        ("source_account", 1_i64),
        ("contact", 1),
        ("conversation", 1),
        ("message", 1),
        ("sync_checkpoint", 1),
        ("customer_fact", 1),
        ("customer_fact_evidence", 1),
        ("followup_task", 1),
        ("customer_fact_history", 0),
        ("customer_event", 0),
        ("customer_event_evidence", 0),
        ("conversation_summary", 0),
        ("analysis_run", 0),
    ] {
        let count: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
            .fetch_one(&pool).await.unwrap();
        assert_eq!(count, expected, "unexpected row count in {table}");
    }

    let fk_violations = sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(&pool).await.unwrap();
    assert!(fk_violations.is_empty(), "foreign_key_check returned {} violation(s)", fk_violations.len());

    sqlx::query("INSERT INTO source_account (id, source_type, source_instance_id, source_account_id) VALUES ('account-new-instance', 'wxauto', 'instance-2', 'wxid-self')")
        .execute(&pool).await.unwrap();
    let same_upstream_id_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM source_account WHERE source_type = 'wxauto' AND source_account_id = 'wxid-self'"
    ).fetch_one(&pool).await.unwrap();
    assert_eq!(same_upstream_id_count, 2);

    let fk_status: i64 = sqlx::query("PRAGMA foreign_keys")
        .fetch_one(&pool).await.unwrap().get(0);
    assert_eq!(fk_status, 1);
}
