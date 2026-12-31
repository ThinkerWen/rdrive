CREATE TABLE upload_parts (
    session_id TEXT NOT NULL REFERENCES upload_sessions(id) ON DELETE CASCADE,
    part_no INTEGER NOT NULL,
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    checksum_sha256 TEXT NOT NULL,
    received_at TEXT NOT NULL,
    PRIMARY KEY(session_id, part_no)
);
