ALTER TABLE media_assets ADD COLUMN subtype TEXT;
ALTER TABLE media_assets ADD COLUMN motion_node_id TEXT REFERENCES nodes(id) ON DELETE SET NULL;
ALTER TABLE media_assets ADD COLUMN motion_source TEXT;
ALTER TABLE media_assets ADD COLUMN width INTEGER;
ALTER TABLE media_assets ADD COLUMN height INTEGER;
ALTER TABLE media_assets ADD COLUMN motion_duration_ms INTEGER;
ALTER TABLE media_assets ADD COLUMN processing_status TEXT NOT NULL DEFAULT 'pending';
ALTER TABLE media_assets ADD COLUMN processing_error TEXT;
ALTER TABLE media_assets ADD COLUMN processing_attempts INTEGER NOT NULL DEFAULT 0;
ALTER TABLE media_assets ADD COLUMN updated_at TEXT;

CREATE TABLE IF NOT EXISTS media_derivatives (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    asset_id TEXT NOT NULL REFERENCES media_assets(id) ON DELETE CASCADE,
    node_id TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    node_version_id TEXT NOT NULL REFERENCES node_versions(id) ON DELETE CASCADE,
    profile TEXT NOT NULL,
    storage_key TEXT NOT NULL UNIQUE,
    mime_type TEXT NOT NULL,
    width INTEGER,
    height INTEGER,
    duration_ms INTEGER,
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    status TEXT NOT NULL DEFAULT 'ready',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE(node_version_id, profile)
);
CREATE INDEX IF NOT EXISTS media_derivatives_asset_idx
    ON media_derivatives(asset_id, status);
CREATE INDEX IF NOT EXISTS media_derivatives_node_idx
    ON media_derivatives(node_id, node_version_id);

UPDATE schema_meta SET value = '4' WHERE key = 'schema_version';
