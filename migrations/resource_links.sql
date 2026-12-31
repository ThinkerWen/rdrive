CREATE TABLE resource_links (
    collection_id TEXT REFERENCES collections(id) ON DELETE CASCADE,
    asset_id TEXT REFERENCES media_assets(id) ON DELETE CASCADE,
    link_id TEXT REFERENCES share_links(id) ON DELETE CASCADE,
    node_id TEXT REFERENCES nodes(id) ON DELETE CASCADE,
    owner_id TEXT REFERENCES users(id) ON DELETE CASCADE,
    image_node_id TEXT REFERENCES nodes(id) ON DELETE CASCADE,
    motion_node_id TEXT REFERENCES nodes(id) ON DELETE CASCADE,
    added_at TEXT NOT NULL,
    updated_at TEXT,
    CHECK (
        (
            collection_id IS NOT NULL
            AND asset_id IS NOT NULL
            AND link_id IS NULL
            AND node_id IS NULL
            AND owner_id IS NULL
            AND image_node_id IS NULL
            AND motion_node_id IS NULL
            AND updated_at IS NULL
        )
        OR (
            collection_id IS NULL
            AND asset_id IS NULL
            AND link_id IS NOT NULL
            AND node_id IS NOT NULL
            AND owner_id IS NULL
            AND image_node_id IS NULL
            AND motion_node_id IS NULL
            AND updated_at IS NULL
        )
        OR (
            collection_id IS NULL
            AND asset_id IS NULL
            AND link_id IS NULL
            AND node_id IS NULL
            AND owner_id IS NOT NULL
            AND image_node_id IS NOT NULL
            AND motion_node_id IS NOT NULL
            AND updated_at IS NOT NULL
        )
    )
);
CREATE UNIQUE INDEX album_members
    ON resource_links(collection_id, asset_id)
    WHERE collection_id IS NOT NULL;
CREATE INDEX album_reverse ON resource_links(asset_id) WHERE asset_id IS NOT NULL;
CREATE UNIQUE INDEX share_members
    ON resource_links(link_id, node_id)
    WHERE link_id IS NOT NULL;
CREATE INDEX share_reverse ON resource_links(node_id) WHERE node_id IS NOT NULL;
CREATE UNIQUE INDEX live_pairs
    ON resource_links(owner_id, image_node_id, motion_node_id)
    WHERE image_node_id IS NOT NULL;
CREATE INDEX live_image_node
    ON resource_links(image_node_id)
    WHERE image_node_id IS NOT NULL;
CREATE INDEX live_motion_node
    ON resource_links(motion_node_id)
    WHERE motion_node_id IS NOT NULL;
CREATE INDEX live_reverse
    ON resource_links(owner_id, motion_node_id)
    WHERE motion_node_id IS NOT NULL;
CREATE VIEW collection_assets AS
SELECT collection_id, asset_id, added_at
FROM resource_links
WHERE collection_id IS NOT NULL;
CREATE VIEW share_link_targets AS
SELECT link_id, node_id, added_at
FROM resource_links
WHERE link_id IS NOT NULL;
CREATE VIEW live_photo_groups AS
SELECT
    owner_id,
    image_node_id,
    motion_node_id,
    added_at AS created_at,
    updated_at
FROM resource_links
WHERE image_node_id IS NOT NULL;
CREATE VIEW visible_collection_assets AS
SELECT ca.*
FROM collection_assets ca
JOIN media_assets m ON m.id = ca.asset_id
WHERE EXISTS (
    SELECT 1
    FROM ordinary_nodes n
    WHERE n.owner_id = m.owner_id AND n.file_id = m.file_id
);
CREATE TRIGGER outbox_collection_assets_insert
AFTER INSERT ON resource_links
WHEN NEW.collection_id IS NOT NULL
BEGIN
    INSERT INTO outbox_events(
        id, owner_id, kind, aggregate_id, payload, state, attempts, available_at, created_at
    ) VALUES (
        'evt-' || lower(hex(randomblob(16))),
        COALESCE(
            (SELECT owner_id FROM collections WHERE id = NEW.collection_id),
            (SELECT owner_id FROM media_assets WHERE id = NEW.asset_id)
        ),
        'collection_asset',
        NEW.asset_id,
        json_object('op', 'insert', 'collection_id', NEW.collection_id),
        'pending',
        0,
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    );
END;
CREATE TRIGGER outbox_collection_assets_delete
AFTER DELETE ON resource_links
WHEN OLD.collection_id IS NOT NULL
BEGIN
    INSERT INTO outbox_events(
        id, owner_id, kind, aggregate_id, payload, state, attempts, available_at, created_at
    ) VALUES (
        'evt-' || lower(hex(randomblob(16))),
        COALESCE(
            (SELECT owner_id FROM collections WHERE id = OLD.collection_id),
            (SELECT owner_id FROM media_assets WHERE id = OLD.asset_id)
        ),
        'collection_asset',
        OLD.asset_id,
        json_object('op', 'delete', 'collection_id', OLD.collection_id),
        'pending',
        0,
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    );
END;
