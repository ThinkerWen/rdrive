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
