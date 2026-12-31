CREATE TABLE blobs (
    id TEXT PRIMARY KEY,
    storage_key TEXT NOT NULL UNIQUE,
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    checksum_sha256 TEXT NOT NULL,
    ref_count INTEGER NOT NULL DEFAULT 0 CHECK (ref_count >= 0),
    state TEXT NOT NULL DEFAULT 'active',
    created_at TEXT NOT NULL,
    owner_id TEXT REFERENCES users(id) ON DELETE CASCADE,
    space TEXT NOT NULL DEFAULT 'default' CHECK (space IN ('default', 'private')),
    storage_id TEXT NOT NULL DEFAULT 'local'
);
CREATE INDEX blobs_zero_ref_idx ON blobs(ref_count, created_at);
CREATE INDEX blobs_owner_space_content_idx
    ON blobs(owner_id, space, checksum_sha256, size_bytes, state);
CREATE INDEX blobs_storage_idx ON blobs(storage_id, storage_key);
CREATE INDEX blobs_owner_space_storage_content_idx
    ON blobs(owner_id, space, storage_id, checksum_sha256, size_bytes, state);
