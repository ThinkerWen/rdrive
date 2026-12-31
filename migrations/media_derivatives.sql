CREATE TABLE media_derivatives (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    asset_id TEXT NOT NULL REFERENCES media_assets(id) ON DELETE CASCADE,
    profile TEXT NOT NULL,
    storage_id TEXT NOT NULL DEFAULT 'local',
    storage_key TEXT NOT NULL UNIQUE,
    mime_type TEXT NOT NULL,
    width INTEGER,
    height INTEGER,
    duration_ms INTEGER,
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    status TEXT NOT NULL DEFAULT 'ready',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE(asset_id, profile)
);
CREATE INDEX media_derivatives_asset_idx ON media_derivatives(asset_id, status);
CREATE INDEX media_derivatives_storage_idx ON media_derivatives(storage_id, storage_key);
