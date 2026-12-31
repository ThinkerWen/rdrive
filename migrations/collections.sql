CREATE TABLE collections (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    cover_asset_id TEXT REFERENCES media_assets(id) ON DELETE SET NULL
);
CREATE UNIQUE INDEX collections_owner_name ON collections(owner_id, lower(name));
CREATE TRIGGER outbox_collections_insert AFTER INSERT ON collections BEGIN
    INSERT INTO outbox_events(
        id, owner_id, kind, aggregate_id, payload, state, attempts, available_at, created_at
    ) VALUES (
        'evt-' || lower(hex(randomblob(16))),
        NEW.owner_id,
        'collection',
        NEW.id,
        json_object('op', 'insert'),
        'pending',
        0,
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    );
END;
CREATE TRIGGER outbox_collections_update AFTER UPDATE ON collections BEGIN
    INSERT INTO outbox_events(
        id, owner_id, kind, aggregate_id, payload, state, attempts, available_at, created_at
    ) VALUES (
        'evt-' || lower(hex(randomblob(16))),
        NEW.owner_id,
        'collection',
        NEW.id,
        json_object('op', 'update'),
        'pending',
        0,
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    );
END;
CREATE TRIGGER outbox_collections_delete AFTER DELETE ON collections BEGIN
    INSERT INTO outbox_events(
        id, owner_id, kind, aggregate_id, payload, state, attempts, available_at, created_at
    ) VALUES (
        'evt-' || lower(hex(randomblob(16))),
        OLD.owner_id,
        'collection',
        OLD.id,
        json_object('op', 'delete'),
        'pending',
        0,
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    );
END;
