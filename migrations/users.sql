CREATE TABLE users (
    id TEXT PRIMARY KEY,
    username TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    quota_bytes INTEGER NOT NULL CHECK (quota_bytes >= 0),
    used_bytes INTEGER NOT NULL DEFAULT 0 CHECK (used_bytes >= 0),
    reserved_bytes INTEGER NOT NULL DEFAULT 0 CHECK (reserved_bytes >= 0),
    created_at TEXT NOT NULL,
    current_seq INTEGER NOT NULL DEFAULT 0,
    min_retained_seq INTEGER NOT NULL DEFAULT 0,
    vault_hash TEXT,
    vault_created_at TEXT,
    vault_updated_at TEXT,
    avatar_storage_id TEXT,
    avatar_key TEXT,
    avatar_mime_type TEXT,
    avatar_size INTEGER CHECK (avatar_size >= 0),
    avatar_updated_at TEXT
);
CREATE UNIQUE INDEX users_avatar_key ON users(avatar_key) WHERE avatar_key IS NOT NULL;
CREATE VIEW user_avatars AS
SELECT
    id AS owner_id,
    avatar_storage_id AS storage_id,
    avatar_key AS storage_key,
    avatar_mime_type AS mime_type,
    avatar_size AS size_bytes,
    avatar_updated_at AS updated_at
FROM users
WHERE avatar_key IS NOT NULL;
