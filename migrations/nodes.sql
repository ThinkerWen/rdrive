CREATE TABLE nodes (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    parent_id TEXT REFERENCES nodes(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    name_key TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('folder', 'file')),
    size_bytes INTEGER NOT NULL DEFAULT 0 CHECK (size_bytes >= 0),
    mime_type TEXT NOT NULL DEFAULT 'application/octet-stream',
    current_version_id TEXT,
    version INTEGER NOT NULL DEFAULT 1,
    change_seq INTEGER NOT NULL DEFAULT 0,
    in_trash INTEGER NOT NULL DEFAULT 0 CHECK (in_trash IN (0, 1)),
    trashed_at TEXT,
    trash_root_id TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    space TEXT NOT NULL DEFAULT 'default' CHECK (space IN ('default', 'private')),
    file_id TEXT REFERENCES files(id),
    favorited_at TEXT,
    accessed_at TEXT
);
CREATE UNIQUE INDEX nodes_active_name
    ON nodes(owner_id, space, COALESCE(parent_id, ''), name_key)
    WHERE in_trash = 0;
CREATE INDEX nodes_owner_parent_idx
    ON nodes(owner_id, parent_id, in_trash, kind);
CREATE INDEX nodes_trash_idx
    ON nodes(owner_id, in_trash, trash_root_id);
CREATE INDEX nodes_space_parent_idx
    ON nodes(owner_id, space, parent_id, in_trash, kind);
CREATE INDEX nodes_space_trash_idx
    ON nodes(owner_id, space, in_trash, trash_root_id);
CREATE INDEX nodes_file_idx ON nodes(file_id);
CREATE INDEX nodes_owner_file_idx ON nodes(owner_id, file_id);
CREATE INDEX nodes_folder_page
    ON nodes(owner_id, space, parent_id, kind DESC, name_key, id)
    WHERE in_trash = 0;
CREATE INDEX nodes_visible_file_idx
    ON nodes(file_id, owner_id, created_at, id)
    WHERE space = 'default' AND in_trash = 0 AND kind = 'file';
CREATE INDEX nodes_hidden_root_idx ON nodes(name, space) WHERE parent_id IS NULL;
CREATE INDEX nodes_hidden_children_idx ON nodes(parent_id, id);
CREATE INDEX nodes_favorites
    ON nodes(owner_id, space, favorited_at DESC, id)
    WHERE favorited_at IS NOT NULL AND in_trash = 0;
CREATE INDEX nodes_recent
    ON nodes(owner_id, space, accessed_at DESC, id)
    WHERE accessed_at IS NOT NULL AND in_trash = 0;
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
CREATE TRIGGER outbox_nodes_update
AFTER UPDATE OF owner_id, parent_id, name, name_key, kind, size_bytes, mime_type,
    current_version_id, version, change_seq, in_trash, trashed_at, trash_root_id,
    created_at, updated_at, space, file_id
ON nodes BEGIN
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
