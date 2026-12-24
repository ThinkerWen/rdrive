ALTER TABLE blobs ADD COLUMN storage_id TEXT NOT NULL DEFAULT 'local';
ALTER TABLE media_derivatives ADD COLUMN storage_id TEXT NOT NULL DEFAULT 'local';
ALTER TABLE upload_sessions ADD COLUMN storage_id TEXT NOT NULL DEFAULT 'local';

CREATE INDEX IF NOT EXISTS blobs_storage_idx
    ON blobs(storage_id, storage_key);
CREATE INDEX IF NOT EXISTS blobs_owner_space_storage_content_idx
    ON blobs(owner_id, space, storage_id, checksum_sha256, size_bytes, state);
CREATE INDEX IF NOT EXISTS media_derivatives_storage_idx
    ON media_derivatives(storage_id, storage_key);

UPDATE schema_meta SET value = '6' WHERE key = 'schema_version';
