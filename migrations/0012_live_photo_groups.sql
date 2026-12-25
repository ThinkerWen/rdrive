CREATE TABLE IF NOT EXISTS live_photo_groups (
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    image_node_id TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    motion_node_id TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (owner_id, image_node_id, motion_node_id)
);

CREATE INDEX IF NOT EXISTS live_photo_groups_image_idx
    ON live_photo_groups(owner_id, image_node_id);

CREATE INDEX IF NOT EXISTS live_photo_groups_motion_idx
    ON live_photo_groups(owner_id, motion_node_id);

INSERT INTO schema_meta(key, value)
VALUES ('schema_version', '12')
ON CONFLICT(key) DO UPDATE SET value = excluded.value;
