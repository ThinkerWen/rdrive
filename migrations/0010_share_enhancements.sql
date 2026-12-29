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
CREATE INDEX IF NOT EXISTS share_links_owner_idx ON share_links(owner_id, created_at);

INSERT INTO share_links(
    id, token, owner_id, target_node_id, target_name, capabilities, password_hash,
    expires_at, max_views, max_downloads, view_count, download_count, status,
    created_at, last_accessed_at, kind
)
SELECT
    id, token, owner_id, target_node_id, target_name, capabilities, password_hash,
    expires_at, max_views, max_downloads, view_count, download_count, status,
    created_at, last_accessed_at, 'file'
FROM access_links;

CREATE TABLE share_grants (
    id TEXT PRIMARY KEY,
    link_id TEXT NOT NULL REFERENCES share_links(id) ON DELETE CASCADE,
    token_hash TEXT NOT NULL UNIQUE,
    expires_at TEXT NOT NULL,
    created_at TEXT NOT NULL,
    revoked_at TEXT
);
CREATE INDEX IF NOT EXISTS share_grants_link_idx ON share_grants(link_id, expires_at);

INSERT INTO share_grants(id, link_id, token_hash, expires_at, created_at, revoked_at)
SELECT id, link_id, token_hash, expires_at, created_at, revoked_at FROM access_grants;

DROP TABLE access_grants;
DROP TABLE access_links;

CREATE TABLE share_link_targets (
    link_id TEXT NOT NULL REFERENCES share_links(id) ON DELETE CASCADE,
    node_id TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    added_at TEXT NOT NULL,
    PRIMARY KEY(link_id, node_id)
);
CREATE INDEX IF NOT EXISTS share_link_targets_node_idx ON share_link_targets(node_id);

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

UPDATE schema_meta SET value = '22' WHERE key = 'schema_version';
