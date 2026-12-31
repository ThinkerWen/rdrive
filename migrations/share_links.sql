CREATE TABLE share_links (
    id TEXT PRIMARY KEY,
    token TEXT NOT NULL UNIQUE,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    target_node_id TEXT REFERENCES nodes(id) ON DELETE CASCADE,
    target_name TEXT NOT NULL,
    capabilities TEXT NOT NULL,
    password_hash TEXT,
    expires_at TEXT,
    max_views INTEGER,
    max_downloads INTEGER,
    view_count INTEGER NOT NULL DEFAULT 0,
    download_count INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL DEFAULT 'active',
    created_at TEXT NOT NULL,
    last_accessed_at TEXT,
    kind TEXT NOT NULL DEFAULT 'file',
    collection_id TEXT REFERENCES collections(id) ON DELETE CASCADE,
    upload_max_files INTEGER,
    upload_max_file_size INTEGER,
    upload_max_total_size INTEGER,
    upload_allowed_extensions TEXT,
    upload_count INTEGER NOT NULL DEFAULT 0,
    upload_bytes INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX share_links_owner_idx ON share_links(owner_id, created_at);
CREATE TRIGGER outbox_share_links_insert AFTER INSERT ON share_links BEGIN
    INSERT INTO outbox_events(
        id, owner_id, kind, aggregate_id, payload, state, attempts, available_at, created_at
    ) VALUES (
        'evt-' || lower(hex(randomblob(16))),
        NEW.owner_id,
        'share',
        NEW.id,
        json_object('op', 'insert', 'status', NEW.status),
        'pending',
        0,
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    );
END;
CREATE TRIGGER outbox_share_links_update AFTER UPDATE ON share_links BEGIN
    INSERT INTO outbox_events(
        id, owner_id, kind, aggregate_id, payload, state, attempts, available_at, created_at
    ) VALUES (
        'evt-' || lower(hex(randomblob(16))),
        NEW.owner_id,
        'share',
        NEW.id,
        json_object('op', 'update', 'status', NEW.status),
        'pending',
        0,
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    );
END;
CREATE TRIGGER outbox_share_links_delete AFTER DELETE ON share_links BEGIN
    INSERT INTO outbox_events(
        id, owner_id, kind, aggregate_id, payload, state, attempts, available_at, created_at
    ) VALUES (
        'evt-' || lower(hex(randomblob(16))),
        OLD.owner_id,
        'share',
        OLD.id,
        json_object('op', 'delete'),
        'pending',
        0,
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    );
END;
