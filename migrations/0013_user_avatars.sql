CREATE TABLE IF NOT EXISTS user_avatars (
    owner_id TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    storage_id TEXT NOT NULL,
    storage_key TEXT NOT NULL UNIQUE,
    mime_type TEXT NOT NULL,
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    updated_at TEXT NOT NULL
);

INSERT INTO schema_meta(key, value)
VALUES ('schema_version', '13')
ON CONFLICT(key) DO UPDATE SET value = excluded.value;
