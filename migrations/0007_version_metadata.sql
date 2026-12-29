ALTER TABLE node_versions ADD COLUMN size_bytes INTEGER NOT NULL DEFAULT 0;
ALTER TABLE node_versions ADD COLUMN mime_type TEXT NOT NULL DEFAULT 'application/octet-stream';
UPDATE node_versions
SET size_bytes = COALESCE((SELECT size_bytes FROM blobs WHERE blobs.id = node_versions.blob_id), 0);
UPDATE node_versions
SET mime_type = COALESCE(
    (SELECT mime_type FROM nodes WHERE nodes.id = node_versions.node_id),
    'application/octet-stream'
);
UPDATE schema_meta SET value = '19' WHERE key = 'schema_version';
