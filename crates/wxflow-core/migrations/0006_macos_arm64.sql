-- Add Apple Silicon as a first-class native target without changing
-- existing provider identities or lifecycle state.
CREATE TABLE source_instance_new (
    id TEXT NOT NULL,
    source_type TEXT NOT NULL,
    display_name TEXT NOT NULL,
    platform TEXT NOT NULL CHECK (platform IN ('windows-x64', 'macos-intel', 'macos-arm64', 'any')),
    lifecycle_state TEXT NOT NULL DEFAULT 'configured'
        CHECK (lifecycle_state IN ('configured', 'starting', 'ready', 'degraded', 'disconnected', 'failed')),
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    config_json TEXT NOT NULL DEFAULT '{}',
    last_error TEXT,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    last_started_at TEXT,
    PRIMARY KEY (source_type, id)
);

INSERT INTO source_instance_new (
    id, source_type, display_name, platform, lifecycle_state, enabled,
    config_json, last_error, created_at, updated_at, last_started_at
)
SELECT
    id, source_type, display_name, platform, lifecycle_state, enabled,
    config_json, last_error, created_at, updated_at, last_started_at
FROM source_instance;

DROP TABLE source_instance;
ALTER TABLE source_instance_new RENAME TO source_instance;

CREATE INDEX idx_source_instance_state
    ON source_instance (enabled, lifecycle_state, updated_at);
