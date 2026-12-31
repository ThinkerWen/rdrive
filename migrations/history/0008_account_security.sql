ALTER TABLE sessions ADD COLUMN client_name TEXT NOT NULL DEFAULT 'Unknown client';

CREATE TABLE IF NOT EXISTS security_events (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    client_name TEXT NOT NULL,
    metadata_json TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS security_events_owner_created_idx
    ON security_events(owner_id, created_at DESC, id DESC);

UPDATE schema_meta SET value = '20' WHERE key = 'schema_version';
