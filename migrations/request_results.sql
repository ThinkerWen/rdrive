CREATE TABLE request_results (
    device_id TEXT REFERENCES devices(id) ON DELETE CASCADE,
    owner_id TEXT REFERENCES users(id) ON DELETE CASCADE,
    request_id TEXT NOT NULL,
    request_hash TEXT,
    result_json TEXT NOT NULL,
    created_at TEXT NOT NULL,
    expires_at TEXT,
    CHECK (
        (
            device_id IS NOT NULL
            AND owner_id IS NULL
            AND expires_at IS NULL
        )
        OR (
            device_id IS NULL
            AND owner_id IS NOT NULL
            AND expires_at IS NOT NULL
            AND request_hash IS NOT NULL
        )
    ),
    UNIQUE(device_id, request_id),
    UNIQUE(owner_id, request_id)
);
CREATE INDEX request_expiry ON request_results(expires_at) WHERE expires_at IS NOT NULL;
CREATE INDEX mutation_age ON request_results(created_at) WHERE device_id IS NOT NULL;
