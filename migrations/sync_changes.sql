CREATE TABLE sync_changes (
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    operation TEXT NOT NULL,
    version INTEGER NOT NULL,
    snapshot TEXT,
    changed_at TEXT NOT NULL,
    PRIMARY KEY(owner_id, seq)
);
CREATE INDEX sync_changes_entity_idx
    ON sync_changes(owner_id, entity_type, entity_id, seq);
