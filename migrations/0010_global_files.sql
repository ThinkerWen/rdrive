CREATE TABLE files (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    space TEXT NOT NULL DEFAULT 'default' CHECK (space IN ('default', 'private')),
    blob_id TEXT NOT NULL REFERENCES blobs(id),
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    mime_type TEXT NOT NULL DEFAULT 'application/octet-stream',
    name TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE(owner_id, space, blob_id)
);
CREATE INDEX files_owner_space_idx ON files(owner_id, space);
CREATE INDEX files_blob_idx ON files(blob_id);

INSERT INTO files (
    id, owner_id, space, blob_id, size_bytes, mime_type, name, created_at, updated_at
)
SELECT
    lower(hex(randomblob(16))),
    n.owner_id,
    n.space,
    v.blob_id,
    n.size_bytes,
    n.mime_type,
    MIN(n.name),
    MIN(n.created_at),
    MAX(n.updated_at)
FROM nodes n
JOIN node_versions v ON v.id = n.current_version_id
WHERE n.kind = 'file' AND n.current_version_id IS NOT NULL
GROUP BY n.owner_id, n.space, v.blob_id;

ALTER TABLE nodes ADD COLUMN file_id TEXT REFERENCES files(id);
UPDATE nodes
SET file_id = (
    SELECT f.id
    FROM files f
    JOIN node_versions v ON v.id = nodes.current_version_id
    WHERE f.owner_id = nodes.owner_id
      AND f.space = nodes.space
      AND f.blob_id = v.blob_id
    LIMIT 1
)
WHERE kind = 'file' AND current_version_id IS NOT NULL;
CREATE INDEX nodes_file_idx ON nodes(file_id);

CREATE TEMP TABLE media_asset_map AS
SELECT
    m.id AS old_id,
    (
        SELECT m2.id
        FROM media_assets m2
        JOIN nodes n2 ON n2.id = m2.primary_file_id
        WHERE n2.file_id = n.file_id
        ORDER BY
            CASE m2.processing_status
                WHEN 'ready' THEN 0
                WHEN 'processing' THEN 1
                WHEN 'pending' THEN 2
                ELSE 3
            END,
            m2.updated_at DESC,
            m2.id
        LIMIT 1
    ) AS keep_id,
    n.file_id AS file_id
FROM media_assets m
JOIN nodes n ON n.id = m.primary_file_id
WHERE n.file_id IS NOT NULL;

CREATE TABLE media_assets_new (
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
    updated_at TEXT
);

INSERT INTO media_assets_new (
    id, owner_id, file_id, asset_kind, capture_time, created_at, subtype,
    motion_file_id, motion_source, width, height, motion_duration_ms,
    processing_status, processing_error, processing_attempts, updated_at
)
SELECT
    m.id,
    m.owner_id,
    n.file_id,
    m.asset_kind,
    m.capture_time,
    m.created_at,
    COALESCE(
        m.subtype,
        (
            SELECT m3.subtype
            FROM media_assets m3
            JOIN nodes n3 ON n3.id = m3.primary_file_id
            WHERE n3.file_id = n.file_id AND m3.subtype IS NOT NULL
            ORDER BY m3.updated_at DESC, m3.id
            LIMIT 1
        )
    ),
    (
        SELECT n4.file_id
        FROM media_assets m4
        JOIN nodes n3 ON n3.id = m4.primary_file_id
        JOIN nodes n4 ON n4.id = m4.motion_node_id
        WHERE n3.file_id = n.file_id
          AND m4.motion_node_id IS NOT NULL
          AND n4.file_id IS NOT NULL
        ORDER BY m4.updated_at DESC, m4.id
        LIMIT 1
    ),
    m.motion_source,
    m.width,
    m.height,
    m.motion_duration_ms,
    m.processing_status,
    m.processing_error,
    m.processing_attempts,
    m.updated_at
FROM media_assets m
JOIN nodes n ON n.id = m.primary_file_id
JOIN media_asset_map map ON map.old_id = m.id AND map.keep_id = m.id
WHERE n.file_id IS NOT NULL;

CREATE TABLE media_derivatives_new (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    asset_id TEXT NOT NULL REFERENCES media_assets_new(id) ON DELETE CASCADE,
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

INSERT OR IGNORE INTO media_derivatives_new (
    id, owner_id, asset_id, profile, storage_id, storage_key, mime_type,
    width, height, duration_ms, size_bytes, status, created_at, updated_at
)
SELECT
    d.id,
    d.owner_id,
    map.keep_id,
    d.profile,
    d.storage_id,
    d.storage_key,
    d.mime_type,
    d.width,
    d.height,
    d.duration_ms,
    d.size_bytes,
    d.status,
    d.created_at,
    d.updated_at
FROM media_derivatives d
JOIN media_asset_map map ON map.old_id = d.asset_id
ORDER BY
    CASE WHEN d.status = 'ready' THEN 0 ELSE 1 END,
    d.updated_at DESC,
    d.id;

CREATE TABLE media_metadata_new (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    asset_id TEXT NOT NULL UNIQUE REFERENCES media_assets_new(id) ON DELETE CASCADE,
    status TEXT NOT NULL CHECK (status IN ('pending', 'ready', 'failed', 'unsupported')),
    error TEXT,
    metadata_json TEXT NOT NULL DEFAULT '{}',
    extracted_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

INSERT OR IGNORE INTO media_metadata_new (
    id, owner_id, asset_id, status, error, metadata_json,
    extracted_at, created_at, updated_at
)
SELECT
    md.id,
    md.owner_id,
    map.keep_id,
    md.status,
    md.error,
    md.metadata_json,
    md.extracted_at,
    md.created_at,
    md.updated_at
FROM media_metadata md
JOIN media_asset_map map ON map.old_id = md.asset_id
ORDER BY
    CASE WHEN md.status = 'ready' THEN 0 ELSE 1 END,
    md.updated_at DESC,
    md.id;

DROP TABLE media_asset_files;
DROP TABLE media_metadata;
DROP TABLE media_derivatives;
DROP TABLE media_assets;

ALTER TABLE media_assets_new RENAME TO media_assets;
ALTER TABLE media_derivatives_new RENAME TO media_derivatives;
ALTER TABLE media_metadata_new RENAME TO media_metadata;

CREATE INDEX media_owner_kind_idx ON media_assets(owner_id, asset_kind, created_at);
CREATE INDEX media_derivatives_asset_idx ON media_derivatives(asset_id, status);
CREATE INDEX media_derivatives_storage_idx ON media_derivatives(storage_id, storage_key);
CREATE INDEX media_metadata_asset_idx ON media_metadata(asset_id, status);
CREATE INDEX nodes_owner_file_idx ON nodes(owner_id, file_id);

DROP TABLE media_asset_map;

UPDATE schema_meta SET value = '10' WHERE key = 'schema_version';
