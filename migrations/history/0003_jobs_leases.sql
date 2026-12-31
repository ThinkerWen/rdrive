ALTER TABLE jobs ADD COLUMN dedupe_key TEXT;
ALTER TABLE jobs ADD COLUMN lease_token TEXT;
ALTER TABLE jobs ADD COLUMN lease_expires_at TEXT;
ALTER TABLE jobs ADD COLUMN locked_by TEXT;
ALTER TABLE jobs ADD COLUMN progress INTEGER NOT NULL DEFAULT 0;
ALTER TABLE jobs ADD COLUMN input_version TEXT;
ALTER TABLE jobs ADD COLUMN max_attempts INTEGER NOT NULL DEFAULT 5;
ALTER TABLE jobs ADD COLUMN finished_at TEXT;

CREATE UNIQUE INDEX jobs_dedupe_active_idx
    ON jobs(kind, dedupe_key)
    WHERE dedupe_key IS NOT NULL
      AND state IN ('queued', 'running', 'retry_wait');
CREATE INDEX jobs_claim_ready_idx ON jobs(kind, state, run_after);
CREATE INDEX jobs_lease_expiry_idx ON jobs(state, lease_expires_at);

INSERT INTO jobs(
    id, kind, payload, state, attempts, run_after, locked_at, last_error,
    created_at, updated_at, dedupe_key, lease_token, lease_expires_at,
    progress, input_version, max_attempts, finished_at
)
SELECT
    'media-' || m.id,
    'media_process',
    json_object('asset_id', m.id),
    'queued',
    0,
    strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
    NULL,
    NULL,
    strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
    strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
    'media:' || m.id,
    NULL,
    NULL,
    0,
    (
        SELECT n.current_version_id
        FROM nodes n
        WHERE n.file_id = m.file_id
          AND n.owner_id = m.owner_id
          AND n.space = 'default'
          AND n.in_trash = 0
          AND n.kind = 'file'
          AND n.current_version_id IS NOT NULL
        ORDER BY n.created_at, n.id
        LIMIT 1
    ),
    5,
    NULL
FROM media_assets m
WHERE m.processing_status IN ('pending', 'processing')
  AND NOT EXISTS (
      SELECT 1 FROM jobs j
      WHERE j.kind = 'media_process'
        AND j.dedupe_key = 'media:' || m.id
        AND j.state IN ('queued', 'running', 'retry_wait')
  );

UPDATE schema_meta SET value = '15' WHERE key = 'schema_version';
