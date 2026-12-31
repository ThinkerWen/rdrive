-- Keep migration evidence separate from editable application settings.
ALTER TABLE schema_meta ADD COLUMN version INTEGER;
ALTER TABLE schema_meta ADD COLUMN updated_at TEXT;
INSERT INTO schema_meta(key,value,updated_at) SELECT 'setting/' || key,value,updated_at FROM app_settings;
DROP TABLE app_settings;
CREATE VIEW app_settings AS SELECT substr(key,9) AS key,value,updated_at FROM schema_meta WHERE key GLOB 'setting/*';
ALTER TABLE schema_meta ADD COLUMN applied_at TEXT;
CREATE UNIQUE INDEX schema_version_idx ON schema_meta(version);
INSERT INTO schema_meta(key, value, version, applied_at)
SELECT 'migration/' || version, checksum, version, applied_at FROM schema_history;
INSERT INTO schema_meta(key, value)
SELECT 'legacy/album/' || hex(collection_id) || '/' || hex(node_id),
       json_object('collection_id', collection_id, 'node_id', node_id, 'added_at', added_at)
FROM collection_items;
INSERT INTO schema_meta(key, value)
SELECT 'issue/album/' || hex(collection_id) || '/' || hex(node_id),
       json_object('collection_id', collection_id, 'node_id', node_id, 'added_at', added_at)
FROM migration_issues;
DROP TABLE schema_history;
DROP TABLE collection_items;
DROP TABLE migration_issues;

ALTER TABLE users ADD COLUMN current_seq INTEGER NOT NULL DEFAULT 0;
ALTER TABLE users ADD COLUMN min_retained_seq INTEGER NOT NULL DEFAULT 0;
ALTER TABLE users ADD COLUMN vault_hash TEXT;
ALTER TABLE users ADD COLUMN vault_created_at TEXT;
ALTER TABLE users ADD COLUMN vault_updated_at TEXT;
ALTER TABLE users ADD COLUMN avatar_storage_id TEXT;
ALTER TABLE users ADD COLUMN avatar_key TEXT;
ALTER TABLE users ADD COLUMN avatar_mime_type TEXT;
ALTER TABLE users ADD COLUMN avatar_size INTEGER CHECK(avatar_size >= 0);
ALTER TABLE users ADD COLUMN avatar_updated_at TEXT;
CREATE UNIQUE INDEX users_avatar_key ON users(avatar_key) WHERE avatar_key IS NOT NULL;
UPDATE users SET (current_seq, min_retained_seq) = (
    SELECT current_seq, min_retained_seq FROM sync_sequences WHERE owner_id = users.id
) WHERE id IN (SELECT owner_id FROM sync_sequences);
UPDATE users SET (vault_hash, vault_created_at, vault_updated_at) = (
    SELECT password_hash, created_at, updated_at FROM vault_settings WHERE owner_id = users.id
) WHERE id IN (SELECT owner_id FROM vault_settings);
UPDATE users SET (avatar_storage_id, avatar_key, avatar_mime_type, avatar_size, avatar_updated_at) = (
    SELECT storage_id, storage_key, mime_type, size_bytes, updated_at FROM user_avatars WHERE owner_id = users.id
) WHERE id IN (SELECT owner_id FROM user_avatars);
DROP TABLE sync_sequences;
DROP TABLE vault_settings;
DROP TABLE user_avatars;
CREATE VIEW user_avatars AS
SELECT id AS owner_id, avatar_storage_id AS storage_id, avatar_key AS storage_key,
       avatar_mime_type AS mime_type, avatar_size AS size_bytes, avatar_updated_at AS updated_at
FROM users WHERE avatar_key IS NOT NULL;

-- Avoid emitting changes for the metadata backfill and for read-only activity.
DROP TRIGGER outbox_nodes_update;
ALTER TABLE nodes ADD COLUMN favorited_at TEXT;
ALTER TABLE nodes ADD COLUMN accessed_at TEXT;
CREATE TEMP TABLE owner_check(valid INTEGER CHECK(valid=1));
INSERT INTO owner_check SELECT 0 FROM media_metadata md JOIN media_assets m ON md.asset_id=m.id
WHERE m.owner_id<>md.owner_id LIMIT 1;
INSERT INTO owner_check SELECT 0 FROM node_favorites f JOIN nodes n ON n.id=f.node_id WHERE n.owner_id<>f.owner_id LIMIT 1;
INSERT INTO owner_check SELECT 0 FROM node_recent_access r JOIN nodes n ON n.id=r.node_id WHERE n.owner_id<>r.owner_id LIMIT 1;
DROP TABLE owner_check;
UPDATE nodes SET favorited_at = (SELECT created_at FROM node_favorites WHERE node_id=nodes.id)
WHERE id IN (SELECT node_id FROM node_favorites);
UPDATE nodes SET accessed_at = (SELECT accessed_at FROM node_recent_access WHERE node_id=nodes.id)
WHERE id IN (SELECT node_id FROM node_recent_access);
CREATE INDEX nodes_favorites ON nodes(owner_id,space,favorited_at DESC,id)
    WHERE favorited_at IS NOT NULL AND in_trash=0;
CREATE INDEX nodes_recent ON nodes(owner_id,space,accessed_at DESC,id)
    WHERE accessed_at IS NOT NULL AND in_trash=0;
DROP TABLE node_favorites;
DROP TABLE node_recent_access;

DROP TRIGGER outbox_media_assets_update;
ALTER TABLE media_assets ADD COLUMN metadata_id TEXT;
ALTER TABLE media_assets ADD COLUMN metadata_status TEXT CHECK(metadata_status IN ('pending','ready','failed','unsupported'));
ALTER TABLE media_assets ADD COLUMN metadata_error TEXT;
ALTER TABLE media_assets ADD COLUMN metadata_json TEXT;
ALTER TABLE media_assets ADD COLUMN extracted_at TEXT;
ALTER TABLE media_assets ADD COLUMN metadata_created_at TEXT;
ALTER TABLE media_assets ADD COLUMN metadata_updated_at TEXT;
CREATE UNIQUE INDEX media_metadata_id ON media_assets(metadata_id) WHERE metadata_id IS NOT NULL;
UPDATE media_assets SET (metadata_id, metadata_status, metadata_error,
    metadata_json, extracted_at, metadata_created_at, metadata_updated_at) = (
    SELECT id, status, error, metadata_json, extracted_at, created_at, updated_at
    FROM media_metadata WHERE asset_id=media_assets.id
) WHERE id IN (SELECT asset_id FROM media_metadata);
DROP TABLE media_metadata;
CREATE VIEW media_metadata AS
SELECT metadata_id AS id,owner_id,id AS asset_id,metadata_status AS status,
       metadata_error AS error,metadata_json,extracted_at,metadata_created_at AS created_at,
       metadata_updated_at AS updated_at
FROM media_assets WHERE metadata_id IS NOT NULL;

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
    CHECK ((collection_id IS NOT NULL AND asset_id IS NOT NULL AND link_id IS NULL AND node_id IS NULL
            AND owner_id IS NULL AND image_node_id IS NULL AND motion_node_id IS NULL AND updated_at IS NULL)
        OR (collection_id IS NULL AND asset_id IS NULL AND link_id IS NOT NULL AND node_id IS NOT NULL
            AND owner_id IS NULL AND image_node_id IS NULL AND motion_node_id IS NULL AND updated_at IS NULL)
        OR (collection_id IS NULL AND asset_id IS NULL AND link_id IS NULL AND node_id IS NULL
            AND owner_id IS NOT NULL AND image_node_id IS NOT NULL AND motion_node_id IS NOT NULL AND updated_at IS NOT NULL))
);
CREATE UNIQUE INDEX album_members ON resource_links(collection_id,asset_id) WHERE collection_id IS NOT NULL;
CREATE INDEX album_reverse ON resource_links(asset_id) WHERE asset_id IS NOT NULL;
CREATE UNIQUE INDEX share_members ON resource_links(link_id,node_id) WHERE link_id IS NOT NULL;
CREATE INDEX share_reverse ON resource_links(node_id) WHERE node_id IS NOT NULL;
CREATE UNIQUE INDEX live_pairs ON resource_links(owner_id,image_node_id,motion_node_id) WHERE image_node_id IS NOT NULL;
CREATE INDEX live_image_node ON resource_links(image_node_id) WHERE image_node_id IS NOT NULL;
CREATE INDEX live_motion_node ON resource_links(motion_node_id) WHERE motion_node_id IS NOT NULL;
CREATE INDEX live_reverse ON resource_links(owner_id,motion_node_id) WHERE motion_node_id IS NOT NULL;
INSERT INTO resource_links(collection_id,asset_id,added_at)
SELECT collection_id,asset_id,added_at FROM collection_assets;
INSERT INTO resource_links(link_id,node_id,added_at) SELECT link_id,node_id,added_at FROM share_link_targets;
INSERT INTO resource_links(owner_id,image_node_id,motion_node_id,added_at,updated_at) SELECT owner_id,image_node_id,motion_node_id,created_at,updated_at FROM live_photo_groups;
DROP VIEW visible_collection_assets;
DROP TRIGGER outbox_collection_assets_insert;
DROP TRIGGER outbox_collection_assets_delete;
DROP TABLE collection_assets;
DROP TABLE share_link_targets;
DROP TABLE live_photo_groups;
CREATE VIEW collection_assets AS SELECT collection_id,asset_id,added_at FROM resource_links WHERE collection_id IS NOT NULL;
CREATE VIEW share_link_targets AS SELECT link_id,node_id,added_at FROM resource_links WHERE link_id IS NOT NULL;
CREATE VIEW live_photo_groups AS SELECT owner_id,image_node_id,motion_node_id,added_at AS created_at,updated_at
    FROM resource_links WHERE image_node_id IS NOT NULL;
CREATE VIEW visible_collection_assets AS
SELECT ca.* FROM collection_assets ca JOIN media_assets m ON m.id = ca.asset_id
WHERE EXISTS (SELECT 1 FROM ordinary_nodes n WHERE n.owner_id = m.owner_id AND n.file_id = m.file_id);

CREATE TABLE request_results (
    device_id TEXT REFERENCES devices(id) ON DELETE CASCADE,
    owner_id TEXT REFERENCES users(id) ON DELETE CASCADE,
    request_id TEXT NOT NULL,
    request_hash TEXT,
    result_json TEXT NOT NULL,
    created_at TEXT NOT NULL,
    expires_at TEXT,
    CHECK ((device_id IS NOT NULL AND owner_id IS NULL AND expires_at IS NULL)
        OR (device_id IS NULL AND owner_id IS NOT NULL AND expires_at IS NOT NULL AND request_hash IS NOT NULL)),
    UNIQUE(device_id, request_id),
    UNIQUE(owner_id, request_id)
);
CREATE INDEX request_expiry ON request_results(expires_at) WHERE expires_at IS NOT NULL;
CREATE INDEX mutation_age ON request_results(created_at) WHERE device_id IS NOT NULL;
INSERT INTO request_results(device_id, request_id, request_hash, result_json, created_at)
SELECT device_id, mutation_id, request_hash, result_json, created_at FROM sync_mutations;
INSERT INTO request_results(owner_id, request_id, request_hash, result_json, created_at, expires_at)
SELECT owner_id, idempotency_key, checksum_sha256, response_json, created_at, expires_at FROM imagebed_requests;
DROP TABLE sync_mutations;
DROP TABLE imagebed_requests;

-- A header at position -1 owns its paginated rows, including empty snapshots.
CREATE TABLE snapshot_rows (
    row_id INTEGER PRIMARY KEY,
    id TEXT UNIQUE,
    device_id TEXT REFERENCES devices(id) ON DELETE CASCADE,
    high_water INTEGER,
    expires_at TEXT,
    snapshot_id TEXT,
    position INTEGER NOT NULL DEFAULT -1,
    parent_position INTEGER GENERATED ALWAYS AS (CASE WHEN snapshot_id IS NOT NULL THEN -1 END) VIRTUAL,
    kind TEXT,
    payload TEXT,
    CHECK ((id IS NOT NULL AND device_id IS NOT NULL AND high_water IS NOT NULL AND expires_at IS NOT NULL
            AND position=-1 AND snapshot_id IS NULL AND kind IS NULL AND payload IS NULL)
        OR (id IS NULL AND device_id IS NULL AND high_water IS NULL AND expires_at IS NULL
            AND position>=0 AND snapshot_id IS NOT NULL AND kind IS NOT NULL AND payload IS NOT NULL)),
    UNIQUE(id,position),
    FOREIGN KEY(snapshot_id,parent_position) REFERENCES snapshot_rows(id,position) ON DELETE CASCADE,
    UNIQUE(snapshot_id,position)
);
CREATE INDEX snapshot_device ON snapshot_rows(device_id,high_water DESC,id DESC) WHERE device_id IS NOT NULL;
CREATE INDEX snapshot_expiry ON snapshot_rows(expires_at) WHERE expires_at IS NOT NULL;
INSERT INTO snapshot_rows(id,device_id,high_water,expires_at) SELECT id,device_id,high_water,expires_at FROM sync_snapshots;
INSERT INTO snapshot_rows(snapshot_id,position,kind,payload) SELECT snapshot_id,position,kind,payload FROM sync_snapshot_items;
DROP TABLE sync_snapshot_items;
DROP TABLE sync_snapshots;
ALTER TABLE snapshot_rows RENAME TO sync_snapshots;

ALTER TABLE devices ADD COLUMN profiles TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(profiles) AND json_type(profiles)='array');
CREATE TEMP TABLE profile_check(valid INTEGER CHECK(valid=1));
INSERT INTO profile_check SELECT 0 FROM sync_profiles p JOIN devices d ON p.device_id=d.id
WHERE p.owner_id<>d.owner_id LIMIT 1;
DROP TABLE profile_check;
UPDATE devices SET profiles = (
    SELECT json_group_array(json_object('id',p.id,'owner_id',p.owner_id,'name',p.name,
        'scope_type',p.scope_type,'scope_id',p.scope_id,'direction',p.direction,
        'delete_policy',p.delete_policy,'conflict_policy',p.conflict_policy,
        'enabled',p.enabled,'created_at',p.created_at))
    FROM sync_profiles p WHERE p.device_id=devices.id
);
DROP TABLE sync_profiles;
CREATE VIEW sync_profiles AS
SELECT j.value ->> '$.id' AS id,d.id AS device_id,j.value ->> '$.owner_id' AS owner_id,
       j.value ->> '$.name' AS name,j.value ->> '$.scope_type' AS scope_type,j.value ->> '$.scope_id' AS scope_id,
       j.value ->> '$.direction' AS direction,j.value ->> '$.delete_policy' AS delete_policy,
       j.value ->> '$.conflict_policy' AS conflict_policy,j.value ->> '$.enabled' AS enabled,
       j.value ->> '$.created_at' AS created_at
FROM devices d, json_each(d.profiles) j;
CREATE TRIGGER unique_profile BEFORE UPDATE OF profiles,owner_id ON devices
WHEN EXISTS (SELECT 1 FROM json_each(NEW.profiles) j
    WHERE j.value ->> '$.owner_id' IS NOT NEW.owner_id OR j.value ->> '$.id' IS NULL)
 OR EXISTS (SELECT 1 FROM json_each(NEW.profiles) GROUP BY value ->> '$.id' HAVING COUNT(*)>1)
 OR EXISTS (SELECT id FROM sync_profiles WHERE device_id <> NEW.id AND id IN
    (SELECT value ->> '$.id' FROM json_each(NEW.profiles)))
BEGIN
    SELECT RAISE(ABORT,'invalid sync profile');
END;
CREATE TRIGGER outbox_nodes_update AFTER UPDATE OF owner_id,parent_id,name,name_key,kind,size_bytes,mime_type,current_version_id,version,change_seq,in_trash,trashed_at,trash_root_id,created_at,updated_at,space,file_id ON nodes BEGIN
    INSERT INTO outbox_events(
        id, owner_id, kind, aggregate_id, payload, state, attempts, available_at, created_at
    ) VALUES (
        'evt-' || lower(hex(randomblob(16))),
        NEW.owner_id,
        'node',
        NEW.id,
        json_object(
            'op', 'update',
            'change_seq', NEW.change_seq,
            'space', NEW.space,
            'version', NEW.version,
            'in_trash', NEW.in_trash,
            'kind', NEW.kind,
            'parent_id', NEW.parent_id
        ),
        'pending',
        0,
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    );
END;

CREATE TRIGGER outbox_media_assets_update AFTER UPDATE OF owner_id,file_id,asset_kind,capture_time,created_at,subtype,motion_file_id,motion_source,width,height,motion_duration_ms,processing_status,processing_error,processing_attempts,updated_at,favorite,archived,capture_time_manual ON media_assets BEGIN
    INSERT INTO outbox_events(
        id, owner_id, kind, aggregate_id, payload, state, attempts, available_at, created_at
    ) VALUES (
        'evt-' || lower(hex(randomblob(16))),
        NEW.owner_id,
        'media_asset',
        NEW.id,
        json_object(
            'op', 'update',
            'asset_kind', NEW.asset_kind,
            'processing_status', NEW.processing_status
        ),
        'pending',
        0,
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    );
END;

CREATE TRIGGER outbox_collection_assets_insert AFTER INSERT ON resource_links WHEN NEW.collection_id IS NOT NULL BEGIN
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

CREATE TRIGGER outbox_collection_assets_delete AFTER DELETE ON resource_links WHEN OLD.collection_id IS NOT NULL BEGIN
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

-- Some pre-v24 installations also have the retired media_asset_files relation.
CREATE TABLE IF NOT EXISTS media_asset_files (
    asset_id TEXT NOT NULL REFERENCES media_assets(id) ON DELETE CASCADE,
    node_id TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    role TEXT NOT NULL DEFAULT 'primary',
    PRIMARY KEY(asset_id, node_id)
);
INSERT INTO schema_meta(key,value)
SELECT 'legacy/media/' || hex(asset_id) || '/' || hex(node_id),
       json_object('asset_id',asset_id,'node_id',node_id,'role',role)
FROM media_asset_files;
DROP TABLE media_asset_files;
UPDATE schema_meta SET value='25' WHERE key='schema_version';
