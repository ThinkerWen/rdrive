UPDATE nodes
SET name = '.图床',
    name_key = '.图床',
    updated_at = strftime('%Y-%m-%dT%H:%M:%f+00:00', 'now')
WHERE kind = 'folder'
  AND parent_id IS NULL
  AND space = 'default'
  AND in_trash = 0
  AND name = '图床'
  AND NOT EXISTS (
      SELECT 1 FROM nodes existing
      WHERE existing.owner_id = nodes.owner_id
        AND existing.parent_id IS NULL
        AND existing.space = 'default'
        AND existing.in_trash = 0
        AND existing.name_key = '.图床'
  )
  AND NOT EXISTS (
      SELECT 1 FROM nodes child
      WHERE child.parent_id = nodes.id
        AND child.in_trash = 0
        AND NOT EXISTS (
            SELECT 1 FROM image_publications p
            WHERE p.node_id = child.id AND p.owner_id = nodes.owner_id
        )
  );

UPDATE schema_meta SET value = '11' WHERE key = 'schema_version';
