CREATE TABLE media_assets (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    file_id TEXT NOT NULL UNIQUE REFERENCES files(id) ON DELETE CASCADE,
    asset_kind TEXT NOT NULL,
    capture_time TEXT,
    created_at TEXT NOT NULL,
    subtype TEXT,
    motion_file_id TEXT REFERENCES files(id) ON DELETE SET NULL,
    motion_source TEXT,
    width INTEGER,
    height INTEGER,
    motion_duration_ms INTEGER,
    processing_status TEXT NOT NULL DEFAULT 'pending',
    processing_error TEXT,
    processing_attempts INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT,
    favorite INTEGER NOT NULL DEFAULT 0,
    archived INTEGER NOT NULL DEFAULT 0,
    capture_time_manual INTEGER NOT NULL DEFAULT 0,
    metadata_id TEXT,
    metadata_status TEXT CHECK (metadata_status IN ('pending', 'ready', 'failed', 'unsupported')),
    metadata_error TEXT,
    metadata_json TEXT,
    extracted_at TEXT,
    metadata_created_at TEXT,
    metadata_updated_at TEXT
);
CREATE INDEX media_owner_kind_idx ON media_assets(owner_id, asset_kind, created_at);
CREATE INDEX media_capture_page ON media_assets(owner_id, asset_kind, capture_time, id);
CREATE INDEX media_kind_time_idx
    ON media_assets(owner_id, asset_kind, COALESCE(capture_time, created_at) DESC, id DESC);
CREATE INDEX media_time_idx
    ON media_assets(owner_id, COALESCE(capture_time, created_at) DESC, id DESC);
CREATE INDEX media_motion_lookup_idx
    ON media_assets(owner_id, motion_file_id)
    WHERE subtype IN ('live_photo', 'motion_photo');
CREATE INDEX media_owner_archived_idx
    ON media_assets(
        owner_id, archived, asset_kind, COALESCE(capture_time, created_at) DESC, id DESC
    );
CREATE INDEX media_owner_favorite_idx
    ON media_assets(
        owner_id, favorite, COALESCE(capture_time, created_at) DESC, id DESC
    );
CREATE UNIQUE INDEX media_metadata_id
    ON media_assets(metadata_id)
    WHERE metadata_id IS NOT NULL;
CREATE VIEW media_metadata AS
SELECT
    metadata_id AS id,
    owner_id,
    id AS asset_id,
    metadata_status AS status,
    metadata_error AS error,
    metadata_json,
    extracted_at,
    metadata_created_at AS created_at,
    metadata_updated_at AS updated_at
FROM media_assets
WHERE metadata_id IS NOT NULL;
CREATE TRIGGER outbox_media_assets_insert AFTER INSERT ON media_assets BEGIN
    INSERT INTO outbox_events(
        id, owner_id, kind, aggregate_id, payload, state, attempts, available_at, created_at
    ) VALUES (
        'evt-' || lower(hex(randomblob(16))),
        NEW.owner_id,
        'media_asset',
        NEW.id,
        json_object(
            'op', 'insert',
            'asset_kind', NEW.asset_kind,
            'processing_status', NEW.processing_status
        ),
        'pending',
        0,
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    );
END;
CREATE TRIGGER outbox_media_assets_update
AFTER UPDATE OF owner_id, file_id, asset_kind, capture_time, created_at, subtype,
    motion_file_id, motion_source, width, height, motion_duration_ms, processing_status,
    processing_error, processing_attempts, updated_at, favorite, archived, capture_time_manual
ON media_assets BEGIN
    INSERT INTO outbox_events(
        id, owner_id, kind, aggregate_id, payload, state, attempts, available_at, created_at
    ) VALUES (
        'evt-' || lower(hex(randomblob(16))),
        NEW.owner_id,
        'media_asset',
        NEW.id,
        json_object(
            'op', 'update',
            'asset_kind', NEW.asset_kind,
            'processing_status', NEW.processing_status
        ),
        'pending',
        0,
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    );
END;
CREATE TRIGGER outbox_media_assets_delete AFTER DELETE ON media_assets BEGIN
    INSERT INTO outbox_events(
        id, owner_id, kind, aggregate_id, payload, state, attempts, available_at, created_at
    ) VALUES (
        'evt-' || lower(hex(randomblob(16))),
        OLD.owner_id,
        'media_asset',
        OLD.id,
        json_object('op', 'delete', 'asset_kind', OLD.asset_kind),
        'pending',
        0,
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    );
END;
