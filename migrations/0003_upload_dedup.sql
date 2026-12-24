ALTER TABLE blobs ADD COLUMN owner_id TEXT REFERENCES users(id) ON DELETE CASCADE;
ALTER TABLE blobs
    ADD COLUMN space TEXT NOT NULL DEFAULT 'default'
    CHECK (space IN ('default', 'private'));

UPDATE blobs
SET owner_id = (
    SELECT n.owner_id
    FROM node_versions v
    JOIN nodes n ON n.id = v.node_id
    WHERE v.blob_id = blobs.id
    ORDER BY v.created_at, v.id
    LIMIT 1
)
WHERE owner_id IS NULL;

UPDATE blobs
SET space = COALESCE((
    SELECT n.space
    FROM node_versions v
    JOIN nodes n ON n.id = v.node_id
    WHERE v.blob_id = blobs.id
    ORDER BY v.created_at, v.id
    LIMIT 1
), 'default')
WHERE owner_id IS NOT NULL;

ALTER TABLE upload_sessions ADD COLUMN checksum_sha256 TEXT;

CREATE INDEX IF NOT EXISTS blobs_owner_space_content_idx
    ON blobs(owner_id, space, checksum_sha256, size_bytes, state);

UPDATE schema_meta SET value = '3' WHERE key = 'schema_version';
