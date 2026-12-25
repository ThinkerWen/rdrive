UPDATE media_assets
SET processing_status = 'pending',
    processing_error = NULL,
    processing_attempts = 0,
    updated_at = strftime('%Y-%m-%dT%H:%M:%f+00:00', 'now')
WHERE asset_kind = 'video'
  AND processing_status = 'ready'
  AND NOT EXISTS (
      SELECT 1 FROM media_derivatives d
      WHERE d.asset_id = media_assets.id AND d.status = 'ready'
  );

UPDATE schema_meta SET value = '9' WHERE key = 'schema_version';
