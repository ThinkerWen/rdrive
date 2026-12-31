CREATE TABLE device_assets (
    device_id TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
    library_id TEXT NOT NULL,
    local_asset_id TEXT NOT NULL,
    asset_id TEXT REFERENCES media_assets(id) ON DELETE SET NULL,
    motion_asset_id TEXT REFERENCES media_assets(id) ON DELETE SET NULL,
    source_album TEXT,
    original_name TEXT,
    source_modified_at TEXT,
    checksum_sha256 TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    state TEXT NOT NULL DEFAULT 'pending',
    backed_up_at TEXT,
    last_seen_at TEXT NOT NULL,
    PRIMARY KEY(device_id, library_id, local_asset_id)
);
CREATE INDEX device_assets_reverse ON device_assets(asset_id);
