CREATE TABLE storage_migration_jobs (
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
CREATE INDEX storage_migration_jobs_state_idx
    ON storage_migration_jobs(state, created_at);
