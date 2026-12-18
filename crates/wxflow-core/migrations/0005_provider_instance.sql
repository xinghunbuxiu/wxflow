CREATE TABLE source_instance (
    id TEXT NOT NULL,
    source_type TEXT NOT NULL,
    display_name TEXT NOT NULL,
    platform TEXT NOT NULL CHECK (platform IN ('windows-x64', 'macos-intel', 'any')),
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

CREATE INDEX idx_source_instance_state
    ON source_instance (enabled, lifecycle_state, updated_at);

-- Preserve one durable instance record for every provider identity already
-- represented by imported accounts. The migration-era legacy ID may repeat
-- across different provider types, hence the composite primary key.
INSERT INTO source_instance (
    id, source_type, display_name, platform, lifecycle_state, enabled
)
SELECT
    source_instance_id,
    source_type,
    source_type || ' · ' || source_instance_id,
    'any',
    'configured',
    1
FROM source_account
GROUP BY source_type, source_instance_id;
