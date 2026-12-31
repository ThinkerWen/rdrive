CREATE TABLE IF NOT EXISTS backup_object_pins (
    backup_id TEXT NOT NULL,
    storage_id TEXT NOT NULL,
    storage_key TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (backup_id, storage_id, storage_key)
);
CREATE INDEX IF NOT EXISTS backup_object_pins_expiry_idx
    ON backup_object_pins(expires_at);

CREATE TABLE IF NOT EXISTS storage_migration_jobs (
    id TEXT PRIMARY KEY,
    target_storage_id TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('queued', 'running', 'completed', 'failed', 'cancelled')),
    total_objects INTEGER NOT NULL DEFAULT 0,
    processed_objects INTEGER NOT NULL DEFAULT 0,
    migrated_objects INTEGER NOT NULL DEFAULT 0,
    migrated_bytes INTEGER NOT NULL DEFAULT 0,
    skipped_objects INTEGER NOT NULL DEFAULT 0,
    failed_objects INTEGER NOT NULL DEFAULT 0,
    cancel_requested INTEGER NOT NULL DEFAULT 0,
    last_error TEXT,
    created_at TEXT NOT NULL,
    started_at TEXT,
    finished_at TEXT,
    heartbeat_at TEXT,
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS storage_migration_jobs_state_idx
    ON storage_migration_jobs(state, created_at);

CREATE TABLE IF NOT EXISTS storage_migration_items (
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
    PRIMARY KEY (job_id, object_kind, object_id)
);
CREATE INDEX IF NOT EXISTS storage_migration_items_pending_idx
    ON storage_migration_items(job_id, state);

UPDATE schema_meta SET value = '24' WHERE key = 'schema_version';
