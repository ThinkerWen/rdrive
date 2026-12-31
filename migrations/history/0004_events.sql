CREATE INDEX outbox_owner_created_idx ON outbox_events(owner_id, created_at);

CREATE TRIGGER outbox_nodes_insert AFTER INSERT ON nodes BEGIN
    INSERT INTO outbox_events(
        id, owner_id, kind, aggregate_id, payload, state, attempts, available_at, created_at
    ) VALUES (
        'evt-' || lower(hex(randomblob(16))),
        NEW.owner_id,
        'node',
        NEW.id,
        json_object(
            'op', 'insert',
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

CREATE TRIGGER outbox_nodes_update AFTER UPDATE ON nodes BEGIN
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

CREATE TRIGGER outbox_nodes_delete AFTER DELETE ON nodes BEGIN
    INSERT INTO outbox_events(
        id, owner_id, kind, aggregate_id, payload, state, attempts, available_at, created_at
    ) VALUES (
        'evt-' || lower(hex(randomblob(16))),
        OLD.owner_id,
        'node',
        OLD.id,
        json_object(
            'op', 'delete',
            'space', OLD.space,
            'kind', OLD.kind,
            'parent_id', OLD.parent_id
        ),
        'pending',
        0,
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    );
END;

CREATE TRIGGER outbox_media_assets_insert AFTER INSERT ON media_assets BEGIN
    INSERT INTO outbox_events(
        id, owner_id, kind, aggregate_id, payload, state, attempts, available_at, created_at
    ) VALUES (
        'evt-' || lower(hex(randomblob(16))),
        NEW.owner_id,
        'media_asset',
        NEW.id,
        json_object(
            'op', 'insert',
            'asset_kind', NEW.asset_kind,
            'processing_status', NEW.processing_status
        ),
        'pending',
        0,
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    );
END;

CREATE TRIGGER outbox_media_assets_update AFTER UPDATE ON media_assets BEGIN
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

CREATE TRIGGER outbox_media_assets_delete AFTER DELETE ON media_assets BEGIN
    INSERT INTO outbox_events(
        id, owner_id, kind, aggregate_id, payload, state, attempts, available_at, created_at
    ) VALUES (
        'evt-' || lower(hex(randomblob(16))),
        OLD.owner_id,
        'media_asset',
        OLD.id,
        json_object('op', 'delete', 'asset_kind', OLD.asset_kind),
        'pending',
        0,
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    );
END;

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

CREATE TRIGGER outbox_collection_assets_insert AFTER INSERT ON collection_assets BEGIN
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

CREATE TRIGGER outbox_collection_assets_delete AFTER DELETE ON collection_assets BEGIN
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

CREATE TRIGGER outbox_access_links_insert AFTER INSERT ON access_links BEGIN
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

CREATE TRIGGER outbox_access_links_update AFTER UPDATE ON access_links BEGIN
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

CREATE TRIGGER outbox_access_links_delete AFTER DELETE ON access_links BEGIN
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

UPDATE schema_meta SET value = '16' WHERE key = 'schema_version';
