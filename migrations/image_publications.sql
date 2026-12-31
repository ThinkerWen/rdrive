CREATE TABLE image_publications (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    node_id TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    node_version_id TEXT NOT NULL REFERENCES node_versions(id) ON DELETE CASCADE,
    slug TEXT NOT NULL UNIQUE,
    extension TEXT NOT NULL,
    representation TEXT NOT NULL DEFAULT 'original',
    mime_type TEXT NOT NULL,
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    checksum_sha256 TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'active',
    expires_at TEXT,
    revoked_at TEXT,
    created_at TEXT NOT NULL
);
CREATE INDEX image_publications_owner_idx
    ON image_publications(owner_id, created_at);
CREATE INDEX image_publications_node_idx ON image_publications(node_id);
CREATE VIEW ordinary_nodes AS
WITH RECURSIVE hidden(id) AS (
    SELECT id
    FROM nodes
    WHERE parent_id IS NULL AND space = 'default' AND name = '.图床'
    UNION
    SELECT n.id
    FROM nodes n
    JOIN hidden h ON n.parent_id = h.id
)
SELECT n.*
FROM nodes n
WHERE n.space = 'default'
  AND n.in_trash = 0
  AND NOT EXISTS (
      SELECT 1 FROM image_publications p WHERE p.node_id = n.id
  )
  AND n.id NOT IN (SELECT id FROM hidden);
CREATE TRIGGER outbox_image_publications_insert AFTER INSERT ON image_publications BEGIN
    INSERT INTO outbox_events(
        id, owner_id, kind, aggregate_id, payload, state, attempts, available_at, created_at
    ) VALUES (
        'evt-' || lower(hex(randomblob(16))),
        NEW.owner_id,
        'imagebed',
        NEW.id,
        json_object('op', 'insert', 'status', NEW.status),
        'pending',
        0,
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    );
END;
CREATE TRIGGER outbox_image_publications_update AFTER UPDATE ON image_publications BEGIN
    INSERT INTO outbox_events(
        id, owner_id, kind, aggregate_id, payload, state, attempts, available_at, created_at
    ) VALUES (
        'evt-' || lower(hex(randomblob(16))),
        NEW.owner_id,
        'imagebed',
        NEW.id,
        json_object('op', 'update', 'status', NEW.status),
        'pending',
        0,
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    );
END;
CREATE TRIGGER outbox_image_publications_delete AFTER DELETE ON image_publications BEGIN
    INSERT INTO outbox_events(
        id, owner_id, kind, aggregate_id, payload, state, attempts, available_at, created_at
    ) VALUES (
        'evt-' || lower(hex(randomblob(16))),
        OLD.owner_id,
        'imagebed',
        OLD.id,
        json_object('op', 'delete'),
        'pending',
        0,
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    );
END;
