ALTER TABLE nodes
    ADD COLUMN space TEXT NOT NULL DEFAULT 'default'
    CHECK (space IN ('default', 'private'));

DROP INDEX IF EXISTS nodes_active_name;
CREATE UNIQUE INDEX nodes_active_name
    ON nodes(owner_id, space, COALESCE(parent_id, ''), name_key)
    WHERE in_trash = 0;
CREATE INDEX IF NOT EXISTS nodes_space_parent_idx
    ON nodes(owner_id, space, parent_id, in_trash, kind);
CREATE INDEX IF NOT EXISTS nodes_space_trash_idx
    ON nodes(owner_id, space, in_trash, trash_root_id);

ALTER TABLE upload_sessions
    ADD COLUMN space TEXT NOT NULL DEFAULT 'default'
    CHECK (space IN ('default', 'private'));

CREATE TABLE IF NOT EXISTS vault_settings (
    owner_id TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    password_hash TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS vault_grants (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    token_hash TEXT NOT NULL UNIQUE,
    expires_at TEXT NOT NULL,
    created_at TEXT NOT NULL,
    revoked_at TEXT
);
CREATE INDEX IF NOT EXISTS vault_grants_owner_idx
    ON vault_grants(owner_id, revoked_at, expires_at);

UPDATE schema_meta SET value = '2' WHERE key = 'schema_version';
