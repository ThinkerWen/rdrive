ALTER TABLE collections ADD COLUMN cover_asset_id TEXT REFERENCES media_assets(id) ON DELETE SET NULL;

ALTER TABLE media_assets ADD COLUMN favorite INTEGER NOT NULL DEFAULT 0;
ALTER TABLE media_assets ADD COLUMN archived INTEGER NOT NULL DEFAULT 0;
ALTER TABLE media_assets ADD COLUMN capture_time_manual INTEGER NOT NULL DEFAULT 0;

CREATE INDEX IF NOT EXISTS media_owner_archived_idx ON media_assets(
    owner_id, archived, asset_kind, COALESCE(capture_time, created_at) DESC, id DESC
);
CREATE INDEX IF NOT EXISTS media_owner_favorite_idx ON media_assets(
    owner_id, favorite, COALESCE(capture_time, created_at) DESC, id DESC
);

UPDATE schema_meta SET value = '21' WHERE key = 'schema_version';
