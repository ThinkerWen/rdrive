CREATE TABLE collection_assets (
    collection_id TEXT NOT NULL REFERENCES collections(id) ON DELETE CASCADE,
    asset_id TEXT NOT NULL REFERENCES media_assets(id) ON DELETE CASCADE,
    added_at TEXT NOT NULL,
    PRIMARY KEY(collection_id, asset_id)
);
CREATE INDEX collection_assets_reverse ON collection_assets(asset_id);
CREATE VIEW ordinary_nodes AS
WITH RECURSIVE hidden(id) AS (
    SELECT id FROM nodes
    WHERE parent_id IS NULL AND space = 'default' AND name = '.图床'
    UNION
    SELECT n.id FROM nodes n JOIN hidden h ON n.parent_id = h.id
)
SELECT n.* FROM nodes n WHERE n.space = 'default' AND n.in_trash = 0
    AND NOT EXISTS (SELECT 1 FROM image_publications p WHERE p.node_id = n.id)
    AND n.id NOT IN (SELECT id FROM hidden);

CREATE VIEW visible_collection_assets AS
SELECT ca.* FROM collection_assets ca JOIN media_assets m ON m.id = ca.asset_id
WHERE EXISTS (SELECT 1 FROM ordinary_nodes n WHERE n.owner_id = m.owner_id AND n.file_id = m.file_id);

INSERT INTO collection_assets(collection_id,asset_id,added_at)
SELECT ci.collection_id,m.id,MIN(ci.added_at)
FROM collection_items ci
JOIN collections c ON c.id = ci.collection_id
JOIN nodes n ON n.id = ci.node_id AND n.owner_id = c.owner_id AND n.space = 'default'
JOIN media_assets m ON m.file_id = n.file_id AND m.owner_id = n.owner_id
WHERE NOT EXISTS (SELECT 1 FROM image_publications p WHERE p.node_id = n.id)
GROUP BY ci.collection_id,m.id;

CREATE TABLE migration_issues (
    collection_id TEXT NOT NULL, node_id TEXT NOT NULL, added_at TEXT NOT NULL,
    PRIMARY KEY(collection_id,node_id)
);
INSERT INTO migration_issues
SELECT ci.* FROM collection_items ci WHERE NOT EXISTS (
    SELECT 1 FROM nodes n JOIN media_assets m ON m.file_id = n.file_id AND m.owner_id=n.owner_id
    JOIN collections c ON c.owner_id=n.owner_id AND c.id=ci.collection_id
    WHERE n.id=ci.node_id AND n.space='default'
    AND NOT EXISTS (SELECT 1 FROM image_publications p WHERE p.node_id=n.id)
);

ALTER TABLE sync_mutations ADD COLUMN request_hash TEXT;
CREATE TABLE device_assets (
    device_id TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
    library_id TEXT NOT NULL, local_asset_id TEXT NOT NULL,
    asset_id TEXT REFERENCES media_assets(id) ON DELETE SET NULL,
    motion_asset_id TEXT REFERENCES media_assets(id) ON DELETE SET NULL,
    source_album TEXT, original_name TEXT, source_modified_at TEXT,
    checksum_sha256 TEXT NOT NULL, size_bytes INTEGER NOT NULL,
    state TEXT NOT NULL DEFAULT 'pending',
    backed_up_at TEXT, last_seen_at TEXT NOT NULL,
    PRIMARY KEY(device_id,library_id,local_asset_id)
);
CREATE INDEX device_assets_reverse ON device_assets(asset_id);
CREATE TABLE sync_snapshots (
    id TEXT PRIMARY KEY, device_id TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
    high_water INTEGER NOT NULL, expires_at TEXT NOT NULL
);
CREATE TABLE sync_snapshot_items (
    snapshot_id TEXT NOT NULL REFERENCES sync_snapshots(id) ON DELETE CASCADE,
    position INTEGER NOT NULL, kind TEXT NOT NULL, payload TEXT NOT NULL,
    PRIMARY KEY(snapshot_id,position)
);
CREATE INDEX nodes_folder_page ON nodes(owner_id,space,parent_id,kind DESC,name_key,id) WHERE in_trash=0;
CREATE INDEX media_capture_page ON media_assets(owner_id,asset_kind,capture_time,id);
CREATE TABLE schema_history (
    version INTEGER PRIMARY KEY, checksum TEXT NOT NULL, applied_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
UPDATE schema_meta SET value='14' WHERE key='schema_version';
