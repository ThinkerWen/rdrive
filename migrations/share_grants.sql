CREATE TABLE share_grants (
    id TEXT PRIMARY KEY,
    link_id TEXT NOT NULL REFERENCES share_links(id) ON DELETE CASCADE,
    token_hash TEXT NOT NULL UNIQUE,
    expires_at TEXT NOT NULL,
    created_at TEXT NOT NULL,
    revoked_at TEXT
);
CREATE INDEX share_grants_link_idx ON share_grants(link_id, expires_at);
