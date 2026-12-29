CREATE TABLE node_favorites (
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    node_id TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    created_at TEXT NOT NULL,
    PRIMARY KEY(owner_id, node_id)
);
CREATE INDEX node_favorites_order_idx
    ON node_favorites(owner_id, created_at DESC, node_id);

CREATE TABLE node_recent_access (
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    node_id TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    accessed_at TEXT NOT NULL,
    PRIMARY KEY(owner_id, node_id)
);
CREATE INDEX node_recent_access_order_idx
    ON node_recent_access(owner_id, accessed_at DESC, node_id);

UPDATE schema_meta SET value = '18' WHERE key = 'schema_version';
