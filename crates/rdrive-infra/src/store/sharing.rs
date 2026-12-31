use super::*;

fn share_items_query(columns: &str, source: &str) -> String {
    format!(
        "SELECT n.id, n.name, n.kind, n.size_bytes, n.mime_type, {columns} AS asset_id,
         EXISTS (SELECT 1 FROM media_assets a JOIN media_derivatives d ON d.asset_id = a.id
           WHERE a.file_id = n.file_id AND a.owner_id = n.owner_id
             AND d.profile = 'motion_preview' AND d.status = 'ready'
             AND (a.motion_source = 'embedded' OR EXISTS (
               SELECT 1 FROM ordinary_nodes clip WHERE clip.file_id = a.motion_file_id
                 AND clip.owner_id = n.owner_id AND clip.in_trash = 0
             ))) AS has_motion {source}"
    )
}

fn share_item_from_row(row: &sqlx::sqlite::SqliteRow) -> Result<PublicShareItem, sqlx::Error> {
    Ok(PublicShareItem {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        kind: row.try_get("kind")?,
        size_bytes: row.try_get("size_bytes")?,
        mime_type: row.try_get("mime_type")?,
        asset_id: row.try_get("asset_id").ok(),
        has_motion: row.try_get("has_motion")?,
    })
}

impl SqliteStore {
    pub(crate) async fn insert_access_link(
        &self,
        link: &AccessLink,
    ) -> Result<AccessLink, AppError> {
        sqlx::query(
            "INSERT INTO share_links(
                id, token, owner_id, target_node_id, target_name, capabilities, password_hash,
                expires_at, max_views, max_downloads, view_count, download_count, status,
                created_at, last_accessed_at, kind, collection_id,
                upload_max_files, upload_max_file_size, upload_max_total_size,
                upload_allowed_extensions, upload_count, upload_bytes
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&link.id)
        .bind(&link.token)
        .bind(&link.owner_id)
        .bind(&link.target_node_id)
        .bind(&link.target_name)
        .bind(&link.capabilities)
        .bind(&link.password_hash)
        .bind(link.expires_at)
        .bind(link.max_views)
        .bind(link.max_downloads)
        .bind(link.view_count)
        .bind(link.download_count)
        .bind(&link.status)
        .bind(link.created_at)
        .bind(link.last_accessed_at)
        .bind(&link.kind)
        .bind(&link.collection_id)
        .bind(link.upload_max_files)
        .bind(link.upload_max_file_size)
        .bind(link.upload_max_total_size)
        .bind(&link.upload_allowed_extensions)
        .bind(link.upload_count)
        .bind(link.upload_bytes)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(link.clone())
    }

    pub(crate) async fn insert_access_link_targets(
        &self,
        link_id: &str,
        node_ids: &[String],
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        for node_id in node_ids {
            sqlx::query(
                "INSERT OR IGNORE INTO share_link_targets(link_id, node_id, added_at)
                 VALUES (?, ?, ?)",
            )
            .bind(link_id)
            .bind(node_id)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        }
        tx.commit().await.map_err(database_error)
    }

    pub(crate) async fn share_link_targets(
        &self,
        link_id: &str,
    ) -> Result<Vec<PublicShareItem>, AppError> {
        let rows = sqlx::query(&share_items_query(
            "NULL",
            "FROM share_link_targets t
             JOIN ordinary_nodes n ON n.id = t.node_id
             WHERE t.link_id = ?
             ORDER BY t.added_at, LOWER(n.name), n.id",
        ))
        .bind(link_id)
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        rows.iter()
            .map(share_item_from_row)
            .collect::<Result<_, _>>()
            .map_err(database_error)
    }

    pub(crate) async fn share_link_target_count(&self, link_id: &str) -> Result<i64, AppError> {
        sqlx::query_scalar(
            "SELECT COUNT(*)
             FROM share_link_targets t
             JOIN ordinary_nodes n ON n.id = t.node_id
             WHERE t.link_id = ?",
        )
        .bind(link_id)
        .fetch_one(&self.pool)
        .await
        .map_err(database_error)
    }

    pub(crate) async fn public_folder_items(
        &self,
        owner_id: &str,
        folder_id: &str,
    ) -> Result<Vec<PublicShareItem>, AppError> {
        let rows = sqlx::query(&share_items_query(
            "NULL",
            "FROM ordinary_nodes n
             WHERE owner_id = ? AND parent_id = ? AND kind IN ('file', 'folder')
             ORDER BY CASE kind WHEN 'folder' THEN 0 ELSE 1 END, LOWER(name), id",
        ))
        .bind(owner_id)
        .bind(folder_id)
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        rows.iter()
            .map(share_item_from_row)
            .collect::<Result<_, _>>()
            .map_err(database_error)
    }

    pub(crate) async fn public_collection_items(
        &self,
        owner_id: &str,
        collection_id: &str,
    ) -> Result<Vec<PublicShareItem>, AppError> {
        let rows = sqlx::query(&share_items_query(
            "m.id",
            "FROM visible_collection_assets ci
             JOIN media_assets m ON m.id = ci.asset_id AND m.owner_id = ?
             JOIN ordinary_nodes n ON n.file_id = m.file_id AND n.owner_id = m.owner_id
             WHERE ci.collection_id = ? AND n.kind = 'file'
               AND n.id = (
                   SELECT n2.id FROM ordinary_nodes n2
                   WHERE n2.file_id = m.file_id AND n2.owner_id = m.owner_id
                     AND n2.kind = 'file'
                   ORDER BY n2.created_at, n2.id LIMIT 1
               )
             ORDER BY ci.added_at DESC, m.id",
        ))
        .bind(owner_id)
        .bind(collection_id)
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        rows.iter()
            .map(share_item_from_row)
            .collect::<Result<_, _>>()
            .map_err(database_error)
    }

    pub(crate) async fn node_in_shared_folder(
        &self,
        owner_id: &str,
        node_id: &str,
        folder_id: &str,
        include_root: bool,
    ) -> Result<bool, AppError> {
        let found: i64 = if include_root {
            sqlx::query_scalar(
                "WITH RECURSIVE ancestors(id, parent_id) AS (
                    SELECT id, parent_id FROM nodes WHERE id = ? AND owner_id = ?
                    UNION ALL
                    SELECT n.id, n.parent_id FROM nodes n
                    JOIN ancestors a ON n.id = a.parent_id
                    WHERE n.owner_id = ?
                 )
                 SELECT EXISTS(SELECT 1 FROM ancestors WHERE id = ?)",
            )
            .bind(node_id)
            .bind(owner_id)
            .bind(owner_id)
            .bind(folder_id)
            .fetch_one(&self.pool)
            .await
            .map_err(database_error)?
        } else {
            sqlx::query_scalar(
                "WITH RECURSIVE ancestors(id, parent_id) AS (
                    SELECT id, parent_id FROM nodes WHERE id = ? AND owner_id = ?
                    UNION ALL
                    SELECT n.id, n.parent_id FROM nodes n
                    JOIN ancestors a ON n.id = a.parent_id
                    WHERE n.owner_id = ?
                 )
                 SELECT EXISTS(SELECT 1 FROM ancestors WHERE id = ? AND ? != ?)",
            )
            .bind(node_id)
            .bind(owner_id)
            .bind(owner_id)
            .bind(folder_id)
            .bind(folder_id)
            .bind(node_id)
            .fetch_one(&self.pool)
            .await
            .map_err(database_error)?
        };
        Ok(found == 1)
    }

    pub(crate) async fn node_visible(
        &self,
        owner_id: &str,
        node_id: &str,
    ) -> Result<bool, AppError> {
        let found: i64 = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM ordinary_nodes WHERE id = ? AND owner_id = ?)",
        )
        .bind(node_id)
        .bind(owner_id)
        .fetch_one(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(found == 1)
    }

    pub(crate) async fn node_visible_in_collection(
        &self,
        owner_id: &str,
        collection_id: &str,
        node_id: &str,
    ) -> Result<bool, AppError> {
        let found: i64 = sqlx::query_scalar(
            "SELECT EXISTS(
                SELECT 1 FROM visible_collection_assets ci
                JOIN media_assets m ON m.id = ci.asset_id AND m.owner_id = ?
                JOIN ordinary_nodes n ON n.file_id = m.file_id AND n.owner_id = m.owner_id
                WHERE ci.collection_id = ? AND n.id = ? AND n.kind = 'file'
             )",
        )
        .bind(owner_id)
        .bind(collection_id)
        .bind(node_id)
        .fetch_one(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(found == 1)
    }

    pub(crate) async fn reserve_link_upload(
        &self,
        link_id: &str,
        size_bytes: i64,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        let result = sqlx::query(
            "UPDATE share_links
             SET upload_count = upload_count + 1,
                 upload_bytes = upload_bytes + ?,
                 last_accessed_at = ?
             WHERE id = ? AND status = 'active'
               AND (upload_max_files IS NULL OR upload_count < upload_max_files)
               AND (upload_max_total_size IS NULL OR upload_bytes + ? <= upload_max_total_size)",
        )
        .bind(size_bytes)
        .bind(now)
        .bind(link_id)
        .bind(size_bytes)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(result.rows_affected() == 1)
    }

    pub(crate) async fn release_link_upload(
        &self,
        link_id: &str,
        size_bytes: i64,
    ) -> Result<(), AppError> {
        sqlx::query(
            "UPDATE share_links
             SET upload_count = MAX(upload_count - 1, 0),
                 upload_bytes = MAX(upload_bytes - ?, 0)
             WHERE id = ?",
        )
        .bind(size_bytes)
        .bind(link_id)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(())
    }

    pub(crate) async fn list_access_links(
        &self,
        owner_id: &str,
    ) -> Result<Vec<AccessLink>, AppError> {
        let rows = sqlx::query(
            "SELECT * FROM share_links WHERE owner_id = ? ORDER BY created_at DESC, id",
        )
        .bind(owner_id)
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        rows.iter()
            .map(row_to_link)
            .collect::<Result<_, _>>()
            .map_err(database_error)
    }

    pub(crate) async fn access_link(&self, token: &str) -> Result<Option<AccessLink>, AppError> {
        let row = sqlx::query("SELECT * FROM share_links WHERE token = ?")
            .bind(token)
            .fetch_optional(&self.pool)
            .await
            .map_err(database_error)?;
        row.as_ref()
            .map(row_to_link)
            .transpose()
            .map_err(database_error)
    }

    pub(crate) async fn revoke_access_link(
        &self,
        owner_id: &str,
        link_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let result = sqlx::query(
            "UPDATE share_links
             SET status = 'revoked', last_accessed_at = COALESCE(last_accessed_at, ?)
             WHERE id = ? AND owner_id = ?",
        )
        .bind(now)
        .bind(link_id)
        .bind(owner_id)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound("访问链接不存在".to_string()));
        }
        Ok(())
    }

    pub(crate) async fn update_access_link_password(
        &self,
        owner_id: &str,
        link_id: &str,
        password_hash: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<AccessLink, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let row = sqlx::query(
            "UPDATE share_links SET password_hash = ?
             WHERE id = ? AND owner_id = ? AND status = 'active'
               AND (expires_at IS NULL OR expires_at > ?)
             RETURNING *",
        )
        .bind(password_hash)
        .bind(link_id)
        .bind(owner_id)
        .bind(now)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?
        .ok_or_else(|| AppError::NotFound("访问链接不存在或已失效".to_string()))?;
        sqlx::query(
            "UPDATE share_grants SET revoked_at = ?
             WHERE link_id = ? AND revoked_at IS NULL",
        )
        .bind(now)
        .bind(link_id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        let link = row_to_link(&row).map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok(link)
    }

    pub(crate) async fn increment_link_view(
        &self,
        link_id: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        let result = sqlx::query(
            "UPDATE share_links
             SET view_count = view_count + 1, last_accessed_at = ?
             WHERE id = ? AND status = 'active'
               AND (max_views IS NULL OR view_count < max_views)",
        )
        .bind(now)
        .bind(link_id)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(result.rows_affected() == 1)
    }

    pub(crate) async fn increment_link_download(
        &self,
        link_id: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        let result = sqlx::query(
            "UPDATE share_links
             SET download_count = download_count + 1, last_accessed_at = ?
             WHERE id = ? AND status = 'active'
               AND (max_downloads IS NULL OR download_count < max_downloads)",
        )
        .bind(now)
        .bind(link_id)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(result.rows_affected() == 1)
    }

    pub(crate) async fn create_access_grant(
        &self,
        grant_id: &str,
        link_id: &str,
        token_hash: &str,
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        sqlx::query(
            "INSERT INTO share_grants(id, link_id, token_hash, expires_at, created_at)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(grant_id)
        .bind(link_id)
        .bind(token_hash)
        .bind(expires_at)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(())
    }

    pub(crate) async fn validate_access_grant(
        &self,
        link_id: &str,
        token_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        let found: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM share_grants
             WHERE link_id = ? AND token_hash = ? AND revoked_at IS NULL AND expires_at > ?",
        )
        .bind(link_id)
        .bind(token_hash)
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(found.is_some())
    }
}
