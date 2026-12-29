CREATE TABLE storage_gc_queue (
    storage_id TEXT NOT NULL,
    storage_key TEXT NOT NULL,
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    available_at TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY(storage_id, storage_key)
);

CREATE INDEX storage_gc_available_idx
    ON storage_gc_queue(available_at);

UPDATE schema_meta SET value = '23' WHERE key = 'schema_version';
