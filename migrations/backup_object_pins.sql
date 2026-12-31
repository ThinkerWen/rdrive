CREATE TABLE backup_object_pins (
    backup_id TEXT NOT NULL,
    storage_id TEXT NOT NULL,
    storage_key TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY(backup_id, storage_id, storage_key)
);
CREATE INDEX backup_object_pins_expiry_idx ON backup_object_pins(expires_at);
