CREATE TABLE upload_sessions (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    parent_id TEXT,
    name TEXT NOT NULL,
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    mime_type TEXT NOT NULL,
    chunk_size INTEGER NOT NULL CHECK (chunk_size > 0),
    part_count INTEGER NOT NULL CHECK (part_count > 0),
    state TEXT NOT NULL,
    reserved_bytes INTEGER NOT NULL DEFAULT 0 CHECK (reserved_bytes >= 0),
    result_node_id TEXT,
    expires_at TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    space TEXT NOT NULL DEFAULT 'default' CHECK (space IN ('default', 'private')),
    checksum_sha256 TEXT,
    storage_id TEXT NOT NULL DEFAULT 'local'
);
CREATE INDEX uploads_owner_idx ON upload_sessions(owner_id, state);
CREATE INDEX uploads_expiry_idx ON upload_sessions(state, expires_at);
