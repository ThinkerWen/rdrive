CREATE TABLE jobs (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    payload TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'queued',
    attempts INTEGER NOT NULL DEFAULT 0,
    run_after TEXT NOT NULL,
    locked_at TEXT,
    last_error TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    dedupe_key TEXT,
    lease_token TEXT,
    lease_expires_at TEXT,
    locked_by TEXT,
    progress INTEGER NOT NULL DEFAULT 0,
    input_version TEXT,
    max_attempts INTEGER NOT NULL DEFAULT 5,
    finished_at TEXT
);
CREATE INDEX jobs_claim_idx ON jobs(state, run_after);
CREATE UNIQUE INDEX jobs_dedupe_active_idx
    ON jobs(kind, dedupe_key)
    WHERE dedupe_key IS NOT NULL
      AND state IN ('queued', 'running', 'retry_wait');
CREATE INDEX jobs_claim_ready_idx ON jobs(kind, state, run_after);
CREATE INDEX jobs_lease_expiry_idx ON jobs(state, lease_expires_at);
