-- One human review gate for the complete daily analysis output.
CREATE TABLE daily_analysis_report (
    id TEXT PRIMARY KEY NOT NULL,
    account_id TEXT NOT NULL REFERENCES source_account(id) ON DELETE RESTRICT,
    report_date TEXT NOT NULL CHECK (length(report_date) = 10),
    title TEXT NOT NULL CHECK (length(trim(title)) BETWEEN 1 AND 160),
    content_markdown TEXT NOT NULL CHECK (length(trim(content_markdown)) BETWEEN 1 AND 100000),
    status TEXT NOT NULL DEFAULT 'draft' CHECK (status IN ('draft','published')),
    editor_kind TEXT NOT NULL DEFAULT 'external_ai' CHECK (editor_kind IN ('external_ai','user')),
    published_at TEXT,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    UNIQUE (account_id, report_date)
);
CREATE INDEX idx_daily_analysis_report_account_status
    ON daily_analysis_report(account_id, status, report_date DESC);

-- The snapshot fixes exactly which conclusions and strategies a publication accepts.
CREATE TABLE daily_analysis_report_item (
    report_id TEXT NOT NULL REFERENCES daily_analysis_report(id) ON DELETE RESTRICT,
    item_type TEXT NOT NULL CHECK (item_type IN ('customer_insight','group_insight','engagement_plan')),
    item_id TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    PRIMARY KEY (report_id, item_type, item_id)
);
CREATE INDEX idx_daily_analysis_report_item_target
    ON daily_analysis_report_item(item_type, item_id);

-- Remote notifications are explicitly opt-in and scoped per WeChat account.
CREATE TABLE report_notification_setting (
    account_id TEXT PRIMARY KEY NOT NULL REFERENCES source_account(id) ON DELETE RESTRICT,
    enabled INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0,1)),
    channel TEXT NOT NULL DEFAULT 'generic' CHECK (channel IN ('generic','feishu','dingtalk','wecom')),
    webhook_url TEXT NOT NULL DEFAULT '',
    include_content INTEGER NOT NULL DEFAULT 0 CHECK (include_content IN (0,1)),
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE report_notification_delivery (
    id TEXT PRIMARY KEY NOT NULL,
    report_id TEXT NOT NULL REFERENCES daily_analysis_report(id) ON DELETE RESTRICT,
    event_type TEXT NOT NULL CHECK (event_type IN ('ready_for_review','published','test')),
    status TEXT NOT NULL CHECK (status IN ('pending','sent','failed')),
    attempt_count INTEGER NOT NULL DEFAULT 0 CHECK (attempt_count >= 0),
    last_error TEXT,
    sent_at TEXT,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX idx_report_notification_delivery_status
    ON report_notification_delivery(status, created_at);

CREATE TRIGGER prevent_published_daily_report_update
BEFORE UPDATE OF title, content_markdown, editor_kind ON daily_analysis_report
WHEN OLD.status = 'published'
BEGIN SELECT RAISE(ABORT, 'published daily reports are immutable'); END;

CREATE TRIGGER prevent_published_daily_report_item_insert
BEFORE INSERT ON daily_analysis_report_item
WHEN (SELECT status FROM daily_analysis_report WHERE id=NEW.report_id) = 'published'
BEGIN SELECT RAISE(ABORT, 'published daily report membership is immutable'); END;

CREATE TRIGGER prevent_daily_report_item_delete
BEFORE DELETE ON daily_analysis_report_item
WHEN (SELECT status FROM daily_analysis_report WHERE id=OLD.report_id) = 'published'
BEGIN SELECT RAISE(ABORT, 'published daily report membership is retained'); END;
