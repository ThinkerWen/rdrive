CREATE TABLE storage_migration_items (
    job_id TEXT NOT NULL REFERENCES storage_migration_jobs(id) ON DELETE CASCADE,
    object_kind TEXT NOT NULL,
    object_id TEXT NOT NULL,
    storage_id TEXT NOT NULL,
    storage_key TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    checksum_sha256 TEXT,
    state TEXT NOT NULL DEFAULT 'pending'
        CHECK (state IN ('pending', 'migrated', 'skipped', 'failed')),
    message TEXT,
    updated_at TEXT NOT NULL,
    PRIMARY KEY(job_id, object_kind, object_id)
);
CREATE INDEX storage_migration_items_pending_idx
    ON storage_migration_items(job_id, state);
