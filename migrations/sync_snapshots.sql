CREATE TABLE sync_snapshots (
    row_id INTEGER PRIMARY KEY,
    id TEXT UNIQUE,
    device_id TEXT REFERENCES devices(id) ON DELETE CASCADE,
    high_water INTEGER,
    expires_at TEXT,
    snapshot_id TEXT,
    position INTEGER NOT NULL DEFAULT -1,
    parent_position INTEGER GENERATED ALWAYS AS (
        CASE WHEN snapshot_id IS NOT NULL THEN -1 END
    ) VIRTUAL,
    kind TEXT,
    payload TEXT,
    CHECK (
        (
            id IS NOT NULL
            AND device_id IS NOT NULL
            AND high_water IS NOT NULL
            AND expires_at IS NOT NULL
            AND position = -1
            AND snapshot_id IS NULL
            AND kind IS NULL
            AND payload IS NULL
        )
        OR (
            id IS NULL
            AND device_id IS NULL
            AND high_water IS NULL
            AND expires_at IS NULL
            AND position >= 0
            AND snapshot_id IS NOT NULL
            AND kind IS NOT NULL
            AND payload IS NOT NULL
        )
    ),
    UNIQUE(id, position),
    FOREIGN KEY(snapshot_id, parent_position)
        REFERENCES sync_snapshots(id, position) ON DELETE CASCADE,
    UNIQUE(snapshot_id, position)
);
CREATE INDEX snapshot_device
    ON sync_snapshots(device_id, high_water DESC, id DESC)
    WHERE device_id IS NOT NULL;
CREATE INDEX snapshot_expiry ON sync_snapshots(expires_at) WHERE expires_at IS NOT NULL;
