CREATE TABLE IF NOT EXISTS media_metadata (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    asset_id TEXT NOT NULL REFERENCES media_assets(id) ON DELETE CASCADE,
    node_id TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    node_version_id TEXT NOT NULL UNIQUE REFERENCES node_versions(id) ON DELETE CASCADE,
    status TEXT NOT NULL CHECK (status IN ('pending', 'ready', 'failed', 'unsupported')),
    error TEXT,
    metadata_json TEXT NOT NULL DEFAULT '{}',
    extracted_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS media_metadata_asset_idx
    ON media_metadata(asset_id, status);
CREATE INDEX IF NOT EXISTS media_metadata_owner_node_idx
    ON media_metadata(owner_id, node_id);

UPDATE media_assets
SET capture_time = NULL,
    processing_status = 'pending',
    processing_error = NULL,
    processing_attempts = 0,
    updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now');

UPDATE schema_meta SET value = '5' WHERE key = 'schema_version';
