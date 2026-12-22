use sqlx::{sqlite::SqlitePoolOptions, Row};

#[tokio::test]
async fn source_instance_migration_preserves_existing_graph_and_foreign_keys() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("in-memory database should connect");

    sqlx::raw_sql(include_str!("../migrations/0001_initial.sql"))
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!("../migrations/0002_message_direction.sql"))
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!("../migrations/0003_account_sync_state.sql"))
        .execute(&pool)
        .await
        .unwrap();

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
    sqlx::raw_sql(include_str!(
        "../migrations/0004_source_instance_identity.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("COMMIT").execute(&pool).await.unwrap();

    sqlx::raw_sql(include_str!("../migrations/0005_provider_instance.sql"))
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!("../migrations/0006_macos_arm64.sql"))
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!("../migrations/0007_customer_memory.sql"))
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!(
        "../migrations/0008_customer_event_evidence_excerpt.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();
    sqlx::raw_sql(include_str!(
        "../migrations/0009_customer_activity_history.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();
    sqlx::raw_sql(include_str!("../migrations/0010_account_archival.sql"))
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!("../migrations/0011_sync_observability.sql"))
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!(
        "../migrations/0012_message_observation_retention.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query("INSERT INTO message_observation (id,message_id,source_created_at,content_text) VALUES ('observation-old','message-old','2026-12-18T10:00:00+08:00','Need a quote')")
        .execute(&pool).await.unwrap();
    sqlx::raw_sql(include_str!(
        "../migrations/0013_customer_evidence_observation.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();

    sqlx::raw_sql(include_str!(
        "../migrations/0014_contact_source_observation.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();

    sqlx::raw_sql(include_str!(
        "../migrations/0015_message_resource_attachment.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();

    sqlx::raw_sql(include_str!(
        "../migrations/0016_customer_insight_candidates.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO message_resource_attachment (id, message_id, source_type, source_resource_id, resource_kind, match_status, relative_path, resource_identifier, file_size_bytes, metadata_json) VALUES ('attachment-old', 'message-old', 'wechat-native', 'resource:10:abc', 'image', 'matched', 'msg/attach/a/Img/abc.dat', 'abc', 123, '{\"resourceMessageId\":\"10\"}')")
        .execute(&pool).await.unwrap();
    let attachment_update = sqlx::query(
        "UPDATE message_resource_attachment SET match_status='missing' WHERE id='attachment-old'",
    )
    .execute(&pool)
    .await;
    assert!(
        attachment_update.is_err(),
        "message resource attachments must be immutable"
    );
    let attachment_delete =
        sqlx::query("DELETE FROM message_resource_attachment WHERE id='attachment-old'")
            .execute(&pool)
            .await;
    assert!(
        attachment_delete.is_err(),
        "message resource attachments must be retained"
    );
    sqlx::query("INSERT INTO analysis_run (id,scope_type,scope_id,analysis_type,status,model_provider,model_name) VALUES ('analysis-run-old','contact','contact-old','customer_insights','completed','local','test-model')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO customer_insight_candidate (id,contact_id,analysis_run_id,candidate_type,description,confidence) VALUES ('candidate-old','contact-old','analysis-run-old','purchase_intent','May be evaluating a purchase',0.72)")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO customer_insight_candidate_evidence (candidate_id,message_id,message_observation_id,evidence_role,excerpt) VALUES ('candidate-old','message-old','observation-old','supporting','Need a quote')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO customer_insight_candidate_history (id,candidate_id,action,new_status,note) VALUES ('candidate-history-old','candidate-old','created','pending','seed')")
        .execute(&pool).await.unwrap();
    let candidate_evidence_update=sqlx::query("UPDATE customer_insight_candidate_evidence SET excerpt='rewritten' WHERE candidate_id='candidate-old'").execute(&pool).await;
    assert!(
        candidate_evidence_update.is_err(),
        "candidate evidence must be immutable"
    );
    let candidate_history_delete = sqlx::query(
        "DELETE FROM customer_insight_candidate_history WHERE candidate_id='candidate-old'",
    )
    .execute(&pool)
    .await;
    assert!(
        candidate_history_delete.is_err(),
        "candidate review history must be retained"
    );
    let candidate_delete =
        sqlx::query("DELETE FROM customer_insight_candidate WHERE id='candidate-old'")
            .execute(&pool)
            .await;
    assert!(
        candidate_delete.is_err(),
        "candidate records must be retained"
    );

    sqlx::query("INSERT INTO contact_source_observation (id, contact_id, source_type, metadata_json) VALUES ('contact-observation-old', 'contact-old', 'wechat-native', '{\"username\":\"wxid-customer\",\"alias\":\"customer_alias\"}')")
        .execute(&pool).await.unwrap();
    let contact_observation_update = sqlx::query("UPDATE contact_source_observation SET metadata_json='{}' WHERE id='contact-observation-old'")
        .execute(&pool).await;
    assert!(
        contact_observation_update.is_err(),
        "native contact source observations must be immutable"
    );
    let contact_observation_delete =
        sqlx::query("DELETE FROM contact_source_observation WHERE id='contact-observation-old'")
            .execute(&pool)
            .await;
    assert!(
        contact_observation_delete.is_err(),
        "native contact source observations must be retained"
    );

    let pinned_observation: Option<String> = sqlx::query_scalar(
        "SELECT message_observation_id FROM customer_fact_evidence WHERE fact_id='fact-old' AND message_id='message-old'"
    ).fetch_one(&pool).await.unwrap();
    assert_eq!(pinned_observation.as_deref(), Some("observation-old"));
    let observation_update = sqlx::query(
        "UPDATE message_observation SET content_text='rewritten' WHERE id='observation-old'",
    )
    .execute(&pool)
    .await;
    assert!(
        observation_update.is_err(),
        "source observations must be immutable"
    );
    let observation_delete =
        sqlx::query("DELETE FROM message_observation WHERE id='observation-old'")
            .execute(&pool)
            .await;
    assert!(
        observation_delete.is_err(),
        "source observations referenced by evidence must be retained"
    );

    let fact_delete = sqlx::query("DELETE FROM customer_fact WHERE id='fact-old'")
        .execute(&pool)
        .await;
    assert!(
        fact_delete.is_err(),
        "customer facts must be withdrawn or superseded, not hard-deleted"
    );
    let evidence_update = sqlx::query(
        "UPDATE customer_fact_evidence SET excerpt='rewritten' WHERE fact_id='fact-old'",
    )
    .execute(&pool)
    .await;
    assert!(
        evidence_update.is_err(),
        "evidence records must be immutable"
    );

    sqlx::query("INSERT INTO customer_event (id,contact_id,event_type,description,occurred_at) VALUES ('event-old','contact-old','quote','Requested quote','2026-12-18T10:00:00+08:00')")
        .execute(&pool).await.unwrap();
    let event_delete = sqlx::query("DELETE FROM customer_event WHERE id='event-old'")
        .execute(&pool)
        .await;
    assert!(
        event_delete.is_err(),
        "customer events must be retained as history"
    );

    let contact_delete = sqlx::query("DELETE FROM contact WHERE id='contact-old'")
        .execute(&pool)
        .await;
    assert!(
        contact_delete.is_err(),
        "historical contacts must not be hard-deleted"
    );
    let retained_sender: Option<String> =
        sqlx::query_scalar("SELECT sender_contact_id FROM message WHERE id='message-old'")
            .fetch_one(&pool)
            .await
            .unwrap();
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
        "SELECT source_instance_id FROM source_account WHERE id = 'account-old'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(instance_id, "legacy-default");

    for (table, expected) in [
        ("source_account", 1_i64),
        ("contact", 1),
        ("contact_source_observation", 1),
        ("message_resource_attachment", 1),
        ("conversation", 1),
        ("message", 1),
        ("sync_checkpoint", 1),
        ("customer_fact", 1),
        ("customer_fact_evidence", 1),
        ("followup_task", 1),
        ("followup_task_history", 1),
        ("customer_fact_history", 0),
        ("customer_event", 1),
        ("customer_event_history", 0),
        ("customer_event_evidence", 0),
        ("conversation_summary", 0),
        ("analysis_run", 1),
        ("customer_insight_candidate", 1),
        ("customer_insight_candidate_evidence", 1),
        ("customer_insight_candidate_history", 1),
    ] {
        let count: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(count, expected, "unexpected row count in {table}");
    }

    let fk_violations = sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert!(
        fk_violations.is_empty(),
        "foreign_key_check returned {} violation(s)",
        fk_violations.len()
    );

    sqlx::query("INSERT INTO source_account (id, source_type, source_instance_id, source_account_id) VALUES ('account-new-instance', 'wxauto', 'instance-2', 'wxid-self')")
        .execute(&pool).await.unwrap();
    let same_upstream_id_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM source_account WHERE source_type = 'wxauto' AND source_account_id = 'wxid-self'"
    ).fetch_one(&pool).await.unwrap();
    assert_eq!(same_upstream_id_count, 2);

    let fk_status: i64 = sqlx::query("PRAGMA foreign_keys")
        .fetch_one(&pool)
        .await
        .unwrap()
        .get(0);
    assert_eq!(fk_status, 1);
}

#[tokio::test]
async fn outbound_delivery_migrations_create_safe_dispatch_state() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    super::MIGRATOR.run(&pool).await.unwrap();

    for table in [
        "engagement_delivery_event",
        "engagement_delivery_hold",
        "engagement_account_dispatch_lock",
    ] {
        let exists: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?")
                .bind(table)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(exists, 1, "missing outbound delivery table {table}");
    }

    let audit_index:i64=sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='idx_engagement_delivery_event_item'")
        .fetch_one(&pool).await.unwrap();
    assert_eq!(
        audit_index, 1,
        "delivery audit index must survive table rebuild migrations"
    );

    let timezone_column:i64=sqlx::query_scalar("SELECT COUNT(*) FROM pragma_table_info('engagement_plan') WHERE name='quiet_hours_timezone'")
        .fetch_one(&pool).await.unwrap();
    assert_eq!(
        timezone_column, 1,
        "engagement plans must persist their IANA quiet-hour timezone"
    );

    sqlx::query("INSERT INTO source_account (id,source_type,source_instance_id,source_account_id) VALUES ('dispatch-account','wxauto','legacy-default','wxid-self')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO contact (id,account_id,source_contact_id,display_name,contact_type) VALUES ('dispatch-contact','dispatch-account','wxid-customer','Customer','individual')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO conversation (id,account_id,source_conversation_id,conversation_type,title) VALUES ('dispatch-conversation','dispatch-account','wxid-customer','direct','Customer')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO engagement_plan (id,account_id,title,objective,rationale,status,action_count,max_per_day,max_per_hour) VALUES ('dispatch-plan','dispatch-account','Plan','Objective','Rationale','approved',1,10,2)")
        .execute(&pool).await.unwrap();
    sqlx::query("UPDATE engagement_plan SET quiet_hours_start='22:00',quiet_hours_end='07:00',quiet_hours_timezone='Asia/Tokyo' WHERE id='dispatch-plan'")
        .execute(&pool).await.unwrap();
    let timezone: String = sqlx::query_scalar(
        "SELECT quiet_hours_timezone FROM engagement_plan WHERE id='dispatch-plan'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(timezone, "Asia/Tokyo");

    sqlx::query("INSERT INTO engagement_plan_item (id,plan_id,contact_id,conversation_id,message_text,rationale,status,idempotency_key) VALUES ('dispatch-item','dispatch-plan','dispatch-contact','dispatch-conversation','Hello','Approved draft','queued','dispatch-key')")
        .execute(&pool).await.unwrap();

    let target_columns:i64=sqlx::query_scalar("SELECT COUNT(*) FROM pragma_table_info('engagement_plan_item') WHERE name IN ('target_kind','target_search_mode','target_search_value')")
        .fetch_one(&pool).await.unwrap();
    assert_eq!(
        target_columns, 3,
        "engagement items must freeze the exact UI target approved by the user"
    );

    sqlx::query("INSERT INTO engagement_delivery_event (id,item_id,attempt_no,event_type) VALUES ('event-deferred','dispatch-item',0,'deferred')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO engagement_delivery_event (id,item_id,attempt_no,event_type) VALUES ('event-retry','dispatch-item',0,'retry_authorized')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO engagement_delivery_hold (item_id,resolution,reason) VALUES ('dispatch-item','pending','uncertain result')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO engagement_account_dispatch_lock (account_id,item_id,lease_token,lease_expires_at) VALUES ('dispatch-account','dispatch-item','lease-1',datetime('now','+1 minute'))")
        .execute(&pool).await.unwrap();

    let audit_update = sqlx::query(
        "UPDATE engagement_delivery_event SET detail_summary='rewritten' WHERE id='event-deferred'",
    )
    .execute(&pool)
    .await;
    assert!(
        audit_update.is_err(),
        "delivery audit events must be immutable"
    );
    let hold_delete =
        sqlx::query("DELETE FROM engagement_delivery_hold WHERE item_id='dispatch-item'")
            .execute(&pool)
            .await;
    assert!(hold_delete.is_err(), "delivery holds must be retained");
}

#[tokio::test]
async fn group_insight_migration_keeps_group_tracking_out_of_customer_memory() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    super::MIGRATOR.run(&pool).await.unwrap();
    sqlx::query("INSERT INTO source_instance (id,source_type,display_name,platform) VALUES ('group-source','wechat-native','本机微信','any')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO source_account (id,source_type,source_instance_id,source_account_id) VALUES ('group-account','wechat-native','group-source','wxid-self')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO conversation (id,account_id,source_conversation_id,conversation_type,title) VALUES ('group-conversation','group-account','room-1','group','客户交流群')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO message (id,conversation_id,source_message_id,message_type,content_text,source_created_at) VALUES ('group-message','group-conversation','msg-1','text','这个问题有人跟进吗？','2026-12-20T10:00:00+08:00')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO analysis_run (id,scope_type,scope_id,analysis_type,status) VALUES ('group-run','conversation','group-conversation','group_tracking','completed')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO group_insight_candidate (id,conversation_id,analysis_run_id,candidate_type,description,confidence) VALUES ('group-candidate','group-conversation','group-run','unanswered_question','群内有一个尚未回复的问题',0.9)")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO group_insight_candidate_evidence (candidate_id,message_id,evidence_role,excerpt) VALUES ('group-candidate','group-message','supporting','这个问题有人跟进吗？')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO group_insight_candidate_history (id,candidate_id,action,new_status) VALUES ('group-history','group-candidate','created','pending')")
        .execute(&pool).await.unwrap();

    let customer_fact_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM customer_fact")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        customer_fact_count, 0,
        "group tracking must not create personal customer facts"
    );
    assert!(
        sqlx::query("DELETE FROM group_insight_candidate WHERE id='group-candidate'")
            .execute(&pool)
            .await
            .is_err()
    );
    assert!(sqlx::query("UPDATE group_insight_candidate_evidence SET excerpt='rewritten' WHERE candidate_id='group-candidate'").execute(&pool).await.is_err());
}

#[tokio::test]
async fn daily_report_migration_creates_one_publish_gate_and_notification_settings() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    super::MIGRATOR.run(&pool).await.unwrap();
    for table in [
        "daily_analysis_report",
        "daily_analysis_report_item",
        "report_notification_setting",
        "report_notification_delivery",
    ] {
        let exists: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?")
                .bind(table)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(exists, 1, "missing daily-report table {table}");
    }
    sqlx::query("INSERT INTO source_instance (id,source_type,display_name,platform) VALUES ('report-source','wechat-native','本机微信','any')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO source_account (id,source_type,source_instance_id,source_account_id) VALUES ('report-account','wechat-native','report-source','wxid-self')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO daily_analysis_report (id,account_id,report_date,title,content_markdown) VALUES ('report-1','report-account','2026-12-20','今日报告','# 正文')")
        .execute(&pool).await.unwrap();
    sqlx::query("UPDATE daily_analysis_report SET status='published',published_at=CURRENT_TIMESTAMP WHERE id='report-1'")
        .execute(&pool).await.unwrap();
    let rewrite = sqlx::query(
        "UPDATE daily_analysis_report SET content_markdown='# 改写' WHERE id='report-1'",
    )
    .execute(&pool)
    .await;
    assert!(
        rewrite.is_err(),
        "published report content must be immutable"
    );
    sqlx::query("INSERT INTO report_notification_setting (account_id,enabled,channel,webhook_url) VALUES ('report-account',1,'feishu','https://example.invalid/hook')")
        .execute(&pool).await.unwrap();
    let enabled: i64 = sqlx::query_scalar(
        "SELECT enabled FROM report_notification_setting WHERE account_id='report-account'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(enabled, 1);
}

#[tokio::test]
async fn tracked_conversation_migration_persists_explicit_customer_and_group_scope() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    super::MIGRATOR.run(&pool).await.unwrap();
    sqlx::query("INSERT INTO source_instance (id,source_type,display_name,platform) VALUES ('tracking-source','wechat-native','本机微信','any')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO source_account (id,source_type,source_instance_id,source_account_id) VALUES ('tracking-account','wechat-native','tracking-source','wxid-self')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO conversation (id,account_id,source_conversation_id,conversation_type,title) VALUES ('tracking-direct','tracking-account','wxid-customer','direct','客户甲'),('tracking-group','tracking-account','room-1','group','客户群')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO tracked_conversation (conversation_id,tracking_kind,enabled) VALUES ('tracking-direct','direct',1),('tracking-group','group',1)")
        .execute(&pool).await.unwrap();

    let rows:Vec<(String,String,i64)>=sqlx::query_as("SELECT conversation_id,tracking_kind,enabled FROM tracked_conversation ORDER BY conversation_id")
        .fetch_all(&pool).await.unwrap();
    assert_eq!(
        rows,
        vec![
            ("tracking-direct".to_owned(), "direct".to_owned(), 1),
            ("tracking-group".to_owned(), "group".to_owned(), 1)
        ]
    );
    assert!(sqlx::query("INSERT INTO tracked_conversation (conversation_id,tracking_kind,enabled) VALUES ('missing','direct',1)").execute(&pool).await.is_err());
    assert!(sqlx::query("UPDATE tracked_conversation SET tracking_kind='official' WHERE conversation_id='tracking-direct'").execute(&pool).await.is_err());
}
