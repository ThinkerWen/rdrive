use super::*;

impl SqliteStore {
    pub(crate) async fn set_favorite(
        &self,
        owner_id: &str,
        node_id: &str,
        now: DateTime<Utc>,
        favorite: bool,
    ) -> Result<(), AppError> {
        if favorite {
            sqlx::query(
                "INSERT INTO node_favorites(owner_id, node_id, created_at) VALUES (?, ?, ?)
                 ON CONFLICT(owner_id, node_id) DO UPDATE SET created_at = excluded.created_at",
            )
            .bind(owner_id)
            .bind(node_id)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(database_error)?;
        } else {
            sqlx::query("DELETE FROM node_favorites WHERE owner_id = ? AND node_id = ?")
                .bind(owner_id)
                .bind(node_id)
                .execute(&self.pool)
                .await
                .map_err(database_error)?;
        }
        Ok(())
    }

    pub(crate) async fn is_favorite(
        &self,
        owner_id: &str,
        node_id: &str,
    ) -> Result<bool, AppError> {
        let found: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM node_favorites WHERE owner_id = ? AND node_id = ? LIMIT 1",
        )
        .bind(owner_id)
        .bind(node_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(found.is_some())
    }

    pub(crate) async fn list_favorite_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        limit: i64,
    ) -> Result<Vec<Node>, AppError> {
        let rows = sqlx::query(
            "SELECT n.* FROM node_favorites f
             JOIN nodes n ON n.id = f.node_id AND n.owner_id = f.owner_id
             WHERE f.owner_id = ? AND n.space = ? AND n.in_trash = 0
 AND NOT EXISTS (
              WITH RECURSIVE ancestors(id, parent_id, name) AS (
                  SELECT a0.id, a0.parent_id, a0.name FROM nodes a0 WHERE a0.id = n.id
                  UNION ALL
                  SELECT p.id, p.parent_id, p.name FROM nodes p
                  JOIN ancestors a ON p.id = a.parent_id
              )
              SELECT 1 FROM ancestors WHERE id <> n.id AND substr(name, 1, 1) = '.'
            )
             ORDER BY f.created_at DESC, n.id
             LIMIT ?",
        )
        .bind(owner_id)
        .bind(space.as_str())
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        rows.iter()
            .map(row_to_node)
            .collect::<Result<_, _>>()
            .map_err(database_error)
    }

    pub(crate) async fn touch_recent_access(
        &self,
        owner_id: &str,
        node_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        sqlx::query(
            "INSERT INTO node_recent_access(owner_id, node_id, accessed_at) VALUES (?, ?, ?)
             ON CONFLICT(owner_id, node_id) DO UPDATE SET accessed_at = excluded.accessed_at",
        )
        .bind(owner_id)
        .bind(node_id)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(())
    }

    pub(crate) async fn list_recent_accessed_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        limit: i64,
    ) -> Result<Vec<Node>, AppError> {
        let rows = sqlx::query(
            "SELECT n.* FROM node_recent_access r
             JOIN nodes n ON n.id = r.node_id AND n.owner_id = r.owner_id
             WHERE r.owner_id = ? AND n.space = ? AND n.in_trash = 0
 AND NOT EXISTS (
              WITH RECURSIVE ancestors(id, parent_id, name) AS (
                  SELECT a0.id, a0.parent_id, a0.name FROM nodes a0 WHERE a0.id = n.id
                  UNION ALL
                  SELECT p.id, p.parent_id, p.name FROM nodes p
                  JOIN ancestors a ON p.id = a.parent_id
              )
              SELECT 1 FROM ancestors WHERE id <> n.id AND substr(name, 1, 1) = '.'
            )
             ORDER BY r.accessed_at DESC, n.id
             LIMIT ?",
        )
        .bind(owner_id)
        .bind(space.as_str())
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        rows.iter()
            .map(row_to_node)
            .collect::<Result<_, _>>()
            .map_err(database_error)
    }

    pub(crate) async fn list_recent_uploaded_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        limit: i64,
    ) -> Result<Vec<Node>, AppError> {
        let rows = sqlx::query(
            "SELECT * FROM nodes
             WHERE owner_id = ? AND space = ? AND in_trash = 0 AND kind = 'file'
               AND substr(name, 1, 1) <> '.'
 AND NOT EXISTS (
              WITH RECURSIVE ancestors(id, parent_id, name) AS (
                  SELECT a0.id, a0.parent_id, a0.name FROM nodes a0 WHERE a0.id = nodes.id
                  UNION ALL
                  SELECT p.id, p.parent_id, p.name FROM nodes p
                  JOIN ancestors a ON p.id = a.parent_id
              )
              SELECT 1 FROM ancestors WHERE id <> nodes.id AND substr(name, 1, 1) = '.'
            )
             ORDER BY julianday(created_at) DESC, id
             LIMIT ?",
        )
        .bind(owner_id)
        .bind(space.as_str())
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        rows.iter()
            .map(row_to_node)
            .collect::<Result<_, _>>()
            .map_err(database_error)
    }

    pub(crate) async fn search_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        query: &str,
        limit: i64,
    ) -> Result<Vec<Node>, AppError> {
        let escaped = query
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let contains = format!("%{}%", escaped.to_lowercase());
        let prefix = format!("{}%", escaped.to_lowercase());
        let rows = sqlx::query(
            "SELECT * FROM nodes
             WHERE owner_id = ? AND space = ? AND in_trash = 0
               AND substr(name, 1, 1) <> '.'
               AND name_key LIKE ? ESCAPE '\\'
 AND NOT EXISTS (
              WITH RECURSIVE ancestors(id, parent_id, name) AS (
                  SELECT a0.id, a0.parent_id, a0.name FROM nodes a0 WHERE a0.id = nodes.id
                  UNION ALL
                  SELECT p.id, p.parent_id, p.name FROM nodes p
                  JOIN ancestors a ON p.id = a.parent_id
              )
              SELECT 1 FROM ancestors WHERE id <> nodes.id AND substr(name, 1, 1) = '.'
            )
             ORDER BY CASE WHEN name_key = lower(?) THEN 0
                           WHEN name_key LIKE ? ESCAPE '\\' THEN 1 ELSE 2 END,
                      CASE kind WHEN 'folder' THEN 0 ELSE 1 END,
                      updated_at DESC, id
             LIMIT ?",
        )
        .bind(owner_id)
        .bind(space.as_str())
        .bind(contains)
        .bind(query)
        .bind(prefix)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        rows.iter()
            .map(row_to_node)
            .collect::<Result<_, _>>()
            .map_err(database_error)
    }

    pub(crate) async fn list_favorite_nodes_page(
        &self,
        owner_id: &str,
        space: NodeSpace,
        limit: i64,
        cursor: Option<&str>,
    ) -> Result<NodeCursorPage, AppError> {
        let (cursor_time, cursor_id) = match cursor {
            Some(cursor) => {
                let values = decode_node_cursor(cursor, 2)?;
                (Some(values[0].clone()), Some(values[1].clone()))
            }
            None => (None, None),
        };
        let rows = sqlx::query(
            "SELECT n.*, f.created_at AS cursor_sort
             FROM node_favorites f
             JOIN nodes n ON n.id = f.node_id AND n.owner_id = f.owner_id
             WHERE f.owner_id = ? AND n.space = ? AND n.in_trash = 0
               AND NOT EXISTS (
                   WITH RECURSIVE ancestors(id, parent_id, name) AS (
                       SELECT a0.id, a0.parent_id, a0.name FROM nodes a0 WHERE a0.id = n.id
                       UNION ALL
                       SELECT p.id, p.parent_id, p.name FROM nodes p
                       JOIN ancestors a ON p.id = a.parent_id
                   )
                   SELECT 1 FROM ancestors
                   WHERE id <> n.id AND substr(name, 1, 1) = '.'
               )
               AND (
                   ? IS NULL OR f.created_at < ?
                   OR (f.created_at = ? AND n.id > ?)
               )
             ORDER BY f.created_at DESC, n.id
             LIMIT ?",
        )
        .bind(owner_id)
        .bind(space.as_str())
        .bind(&cursor_time)
        .bind(&cursor_time)
        .bind(&cursor_time)
        .bind(&cursor_id)
        .bind(limit.saturating_add(1))
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        node_cursor_page(rows, limit, |row| {
            let sort = row.get::<String, _>("cursor_sort");
            let id = row.get::<String, _>("id");
            encode_node_cursor(&[sort, id])
        })
    }

    pub(crate) async fn list_recent_accessed_nodes_page(
        &self,
        owner_id: &str,
        space: NodeSpace,
        limit: i64,
        cursor: Option<&str>,
    ) -> Result<NodeCursorPage, AppError> {
        let (cursor_time, cursor_id) = match cursor {
            Some(cursor) => {
                let values = decode_node_cursor(cursor, 2)?;
                (Some(values[0].clone()), Some(values[1].clone()))
            }
            None => (None, None),
        };
        let rows = sqlx::query(
            "SELECT n.*, r.accessed_at AS cursor_sort
             FROM node_recent_access r
             JOIN nodes n ON n.id = r.node_id AND n.owner_id = r.owner_id
             WHERE r.owner_id = ? AND n.space = ? AND n.in_trash = 0
               AND NOT EXISTS (
                   WITH RECURSIVE ancestors(id, parent_id, name) AS (
                       SELECT a0.id, a0.parent_id, a0.name FROM nodes a0 WHERE a0.id = n.id
                       UNION ALL
                       SELECT p.id, p.parent_id, p.name FROM nodes p
                       JOIN ancestors a ON p.id = a.parent_id
                   )
                   SELECT 1 FROM ancestors
                   WHERE id <> n.id AND substr(name, 1, 1) = '.'
               )
               AND (
                   ? IS NULL OR r.accessed_at < ?
                   OR (r.accessed_at = ? AND n.id > ?)
               )
             ORDER BY r.accessed_at DESC, n.id
             LIMIT ?",
        )
        .bind(owner_id)
        .bind(space.as_str())
        .bind(&cursor_time)
        .bind(&cursor_time)
        .bind(&cursor_time)
        .bind(&cursor_id)
        .bind(limit.saturating_add(1))
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        node_cursor_page(rows, limit, |row| {
            let sort = row.get::<String, _>("cursor_sort");
            let id = row.get::<String, _>("id");
            encode_node_cursor(&[sort, id])
        })
    }

    pub(crate) async fn list_recent_uploaded_nodes_page(
        &self,
        owner_id: &str,
        space: NodeSpace,
        limit: i64,
        cursor: Option<&str>,
    ) -> Result<NodeCursorPage, AppError> {
        let (cursor_time, cursor_id) = match cursor {
            Some(cursor) => {
                let values = decode_node_cursor(cursor, 2)?;
                (Some(values[0].clone()), Some(values[1].clone()))
            }
            None => (None, None),
        };
        let rows = sqlx::query(
            "SELECT nodes.*, nodes.created_at AS cursor_sort
             FROM nodes
             WHERE owner_id = ? AND space = ? AND in_trash = 0 AND kind = 'file'
               AND substr(name, 1, 1) <> '.'
               AND NOT EXISTS (
                   WITH RECURSIVE ancestors(id, parent_id, name) AS (
                       SELECT a0.id, a0.parent_id, a0.name FROM nodes a0
                       WHERE a0.id = nodes.id
                       UNION ALL
                       SELECT p.id, p.parent_id, p.name FROM nodes p
                       JOIN ancestors a ON p.id = a.parent_id
                   )
                   SELECT 1 FROM ancestors
                   WHERE id <> nodes.id AND substr(name, 1, 1) = '.'
               )
               AND (
                   ? IS NULL OR created_at < ?
                   OR (created_at = ? AND id > ?)
               )
             ORDER BY created_at DESC, id
             LIMIT ?",
        )
        .bind(owner_id)
        .bind(space.as_str())
        .bind(&cursor_time)
        .bind(&cursor_time)
        .bind(&cursor_time)
        .bind(&cursor_id)
        .bind(limit.saturating_add(1))
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        node_cursor_page(rows, limit, |row| {
            let sort = row.get::<String, _>("cursor_sort");
            let id = row.get::<String, _>("id");
            encode_node_cursor(&[sort, id])
        })
    }

    pub(crate) async fn search_nodes_page(
        &self,
        owner_id: &str,
        space: NodeSpace,
        query: &str,
        limit: i64,
        cursor: Option<&str>,
    ) -> Result<NodeCursorPage, AppError> {
        let escaped = query
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let contains = format!("%{}%", escaped.to_lowercase());
        let prefix = format!("{}%", escaped.to_lowercase());
        let (cursor_rank, cursor_kind, cursor_updated, cursor_id) = match cursor {
            Some(cursor) => {
                let values = decode_node_cursor(cursor, 4)?;
                let rank = values[0]
                    .parse::<i64>()
                    .map_err(|_| AppError::BadRequest("搜索分页游标无效".to_string()))?;
                let kind = values[1]
                    .parse::<i64>()
                    .map_err(|_| AppError::BadRequest("搜索分页游标无效".to_string()))?;
                (
                    Some(rank),
                    Some(kind),
                    Some(values[2].clone()),
                    Some(values[3].clone()),
                )
            }
            None => (None, None, None, None),
        };
        let rows = sqlx::query(
            "SELECT * FROM (
                 SELECT nodes.*,
                        CASE WHEN name_key = lower(?) THEN 0
                             WHEN name_key LIKE ? ESCAPE '\\' THEN 1 ELSE 2 END AS search_rank,
                        CASE kind WHEN 'folder' THEN 0 ELSE 1 END AS kind_rank
                 FROM nodes
                 WHERE owner_id = ? AND space = ? AND in_trash = 0
                   AND substr(name, 1, 1) <> '.'
                   AND name_key LIKE ? ESCAPE '\\'
                   AND NOT EXISTS (
                       WITH RECURSIVE ancestors(id, parent_id, name) AS (
                           SELECT a0.id, a0.parent_id, a0.name FROM nodes a0
                           WHERE a0.id = nodes.id
                           UNION ALL
                           SELECT p.id, p.parent_id, p.name FROM nodes p
                           JOIN ancestors a ON p.id = a.parent_id
                       )
                       SELECT 1 FROM ancestors
                       WHERE id <> nodes.id AND substr(name, 1, 1) = '.'
                   )
             )
             WHERE ? IS NULL
                OR search_rank > ?
                OR (
                    search_rank = ? AND (
                        kind_rank > ?
                        OR (
                            kind_rank = ? AND (
                                updated_at < ?
                                OR (updated_at = ? AND id > ?)
                            )
                        )
                    )
                )
             ORDER BY search_rank, kind_rank, updated_at DESC, id
             LIMIT ?",
        )
        .bind(query)
        .bind(&prefix)
        .bind(owner_id)
        .bind(space.as_str())
        .bind(&contains)
        .bind(cursor_rank)
        .bind(cursor_rank)
        .bind(cursor_rank)
        .bind(cursor_kind)
        .bind(cursor_kind)
        .bind(&cursor_updated)
        .bind(&cursor_updated)
        .bind(&cursor_id)
        .bind(limit.saturating_add(1))
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        node_cursor_page(rows, limit, |row| {
            encode_node_cursor(&[
                row.get::<i64, _>("search_rank").to_string(),
                row.get::<i64, _>("kind_rank").to_string(),
                row.get::<String, _>("updated_at"),
                row.get::<String, _>("id"),
            ])
        })
    }

    pub(crate) async fn node_path(
        &self,
        owner_id: &str,
        node_id: &str,
        space: NodeSpace,
    ) -> Result<Option<String>, AppError> {
        let mut current = node_id.to_string();
        let mut parts = Vec::new();
        let mut visited = HashSet::new();
        loop {
            if !visited.insert(current.clone()) || visited.len() > 256 {
                return Ok(None);
            }
            let row: Option<(Option<String>, String, i64, String)> = sqlx::query_as(
                "SELECT parent_id, name, in_trash, space FROM nodes
                 WHERE id = ? AND owner_id = ?",
            )
            .bind(&current)
            .bind(owner_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(database_error)?;
            let Some((parent_id, name, in_trash, node_space)) = row else {
                return Ok(None);
            };
            if in_trash != 0 || node_space != space.as_str() || name.starts_with('.') {
                return Ok(None);
            }
            parts.push(name);
            match parent_id {
                Some(parent_id) => current = parent_id,
                None => break,
            }
        }
        parts.reverse();
        Ok(Some(parts.join(" / ")))
    }
}

fn encode_node_cursor(values: &[String]) -> String {
    let bytes = serde_json::to_vec(values).unwrap_or_default();
    hex::encode(bytes)
}

fn decode_node_cursor(cursor: &str, expected: usize) -> Result<Vec<String>, AppError> {
    let bytes =
        hex::decode(cursor).map_err(|_| AppError::BadRequest("分页游标无效".to_string()))?;
    let values: Vec<String> = serde_json::from_slice(&bytes)
        .map_err(|_| AppError::BadRequest("分页游标无效".to_string()))?;
    if values.len() != expected {
        return Err(AppError::BadRequest("分页游标无效".to_string()));
    }
    Ok(values)
}

fn node_cursor_page(
    rows: Vec<sqlx::sqlite::SqliteRow>,
    limit: i64,
    cursor_for: impl Fn(&sqlx::sqlite::SqliteRow) -> String,
) -> Result<NodeCursorPage, AppError> {
    let limit = usize::try_from(limit).unwrap_or(0);
    let has_more = rows.len() > limit;
    let mut items = Vec::with_capacity(rows.len().min(limit));
    let mut next_cursor = None;
    for (index, row) in rows.iter().take(limit).enumerate() {
        items.push(row_to_node(row).map_err(database_error)?);
        if has_more && index + 1 == limit {
            next_cursor = Some(cursor_for(row));
        }
    }
    Ok(NodeCursorPage { items, next_cursor })
}
