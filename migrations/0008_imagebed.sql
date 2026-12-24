CREATE TABLE IF NOT EXISTS api_tokens (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    purpose TEXT NOT NULL,
    key_id TEXT NOT NULL UNIQUE,
    token_hash TEXT NOT NULL UNIQUE,
    display_prefix TEXT NOT NULL,
    display_suffix TEXT NOT NULL,
    scopes TEXT NOT NULL,
    created_at TEXT NOT NULL,
    last_used_at TEXT,
    expires_at TEXT,
    revoked_at TEXT
);
CREATE INDEX IF NOT EXISTS api_tokens_owner_purpose_idx
    ON api_tokens(owner_id, purpose, revoked_at, created_at);

CREATE TABLE IF NOT EXISTS image_publications (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    node_id TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    node_version_id TEXT NOT NULL REFERENCES node_versions(id) ON DELETE CASCADE,
    slug TEXT NOT NULL UNIQUE,
    extension TEXT NOT NULL,
    representation TEXT NOT NULL DEFAULT 'original',
    mime_type TEXT NOT NULL,
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    checksum_sha256 TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'active',
    expires_at TEXT,
    revoked_at TEXT,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS image_publications_owner_idx
    ON image_publications(owner_id, created_at);
CREATE INDEX IF NOT EXISTS image_publications_node_idx
    ON image_publications(node_id);

CREATE TABLE IF NOT EXISTS imagebed_requests (
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    idempotency_key TEXT NOT NULL,
    checksum_sha256 TEXT NOT NULL,
    response_json TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY(owner_id, idempotency_key)
);
CREATE INDEX IF NOT EXISTS imagebed_requests_expiry_idx
    ON imagebed_requests(expires_at);

UPDATE schema_meta SET value = '8' WHERE key = 'schema_version';
