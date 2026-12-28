CREATE INDEX media_kind_time_idx ON media_assets(
    owner_id, asset_kind, COALESCE(capture_time, created_at) DESC, id DESC
);
CREATE INDEX media_time_idx ON media_assets(
    owner_id, COALESCE(capture_time, created_at) DESC, id DESC
);
CREATE INDEX media_motion_lookup_idx ON media_assets(owner_id, motion_file_id)
    WHERE subtype IN ('live_photo', 'motion_photo');
CREATE INDEX nodes_visible_file_idx ON nodes(file_id, owner_id, created_at, id)
    WHERE space = 'default' AND in_trash = 0 AND kind = 'file';
CREATE INDEX nodes_hidden_root_idx ON nodes(name, space) WHERE parent_id IS NULL;
CREATE INDEX nodes_hidden_children_idx ON nodes(parent_id, id);
UPDATE schema_meta SET value = '17' WHERE key = 'schema_version';
