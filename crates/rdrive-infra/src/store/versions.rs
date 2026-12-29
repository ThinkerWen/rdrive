use super::*;
use rdrive_application::{NodeVersionView, VersionFileInfo};

impl SqliteStore {
    pub(crate) async fn list_node_versions(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
    ) -> Result<Vec<NodeVersionView>, AppError> {
        let rows = sqlx::query(
            "SELECT v.id, v.node_id, v.version, v.size_bytes, v.mime_type, v.created_at,
                    CASE WHEN n.current_version_id = v.id THEN 1 ELSE 0 END AS current,
                    CASE WHEN EXISTS (
                        SELECT 1 FROM image_publications p
                        WHERE p.node_id = v.node_id AND p.node_version_id = v.id
                    ) THEN 1 ELSE 0 END AS published
             FROM node_versions v
             JOIN nodes n ON n.id = v.node_id
             WHERE n.id = ? AND n.owner_id = ? AND n.space = ?
               AND n.kind = 'file' AND n.in_trash = 0
             ORDER BY v.version DESC, v.id DESC",
        )
        .bind(node_id)
        .bind(owner_id)
        .bind(space.as_str())
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        rows.iter()
            .map(version_from_row)
            .collect::<Result<Vec<_>, _>>()
            .map_err(database_error)
    }

    pub(crate) async fn get_node_version(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        version_id: &str,
    ) -> Result<Option<VersionFileInfo>, AppError> {
        let row = sqlx::query(
            "SELECT n.*,
                    b.id AS b_id, b.storage_id AS b_storage_id,
                    b.storage_key AS b_storage_key, b.size_bytes AS b_size_bytes,
                    b.checksum_sha256 AS b_checksum_sha256, b.ref_count AS b_ref_count,
                    b.state AS b_state,
                    v.id AS version_id, v.version AS version_number,
                    v.size_bytes AS version_size_bytes,
                    v.mime_type AS version_mime_type,
                    v.created_at AS version_created_at,
                    CASE WHEN n.current_version_id = v.id THEN 1 ELSE 0 END AS current,
                    CASE WHEN EXISTS (
                        SELECT 1 FROM image_publications p
                        WHERE p.node_id = v.node_id AND p.node_version_id = v.id
                    ) THEN 1 ELSE 0 END AS published
             FROM nodes n
             JOIN node_versions v ON v.node_id = n.id
             JOIN blobs b ON b.id = v.blob_id
             WHERE n.id = ? AND n.owner_id = ? AND n.space = ?
               AND n.kind = 'file' AND n.in_trash = 0 AND v.id = ?",
        )
        .bind(node_id)
        .bind(owner_id)
        .bind(space.as_str())
        .bind(version_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let mut node = row_to_node(&row).map_err(database_error)?;
        let version = NodeVersionView {
            id: row.get("version_id"),
            node_id: node.id.clone(),
            version: row.get("version_number"),
            size_bytes: row.get("version_size_bytes"),
            mime_type: row.get("version_mime_type"),
            created_at: row.get("version_created_at"),
            current: row.get::<i64, _>("current") != 0,
            published: row.get::<i64, _>("published") != 0,
        };
        node.current_version_id = Some(version.id.clone());
        node.version = version.version;
        node.size_bytes = version.size_bytes;
        node.mime_type = version.mime_type.clone();
        let blob = Blob {
            id: row.get("b_id"),
            storage_id: row.get("b_storage_id"),
            storage_key: row.get("b_storage_key"),
            size_bytes: row.get("b_size_bytes"),
            checksum_sha256: row.get("b_checksum_sha256"),
            ref_count: row.get("b_ref_count"),
            state: row.get("b_state"),
        };
        Ok(Some(VersionFileInfo {
            version,
            file: FileInfo { node, blob },
        }))
    }

    pub(crate) async fn restore_node_version(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        version_id: &str,
        now: DateTime<Utc>,
    ) -> Result<Node, AppError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(database_error)?;
        let node = node_in_tx(&mut tx, owner_id, node_id, false)
            .await?
            .filter(|node| node.space == space && node.kind == NodeKind::File)
            .ok_or_else(|| AppError::NotFound("文件不存在".to_string()))?;
        if node.current_version_id.as_deref() == Some(version_id) {
            return Err(AppError::Conflict("当前版本无需恢复".to_string()));
        }
        let source: Option<(String, i64, String)> = sqlx::query_as(
            "SELECT blob_id, size_bytes, mime_type FROM node_versions
             WHERE id = ? AND node_id = ?",
        )
        .bind(version_id)
        .bind(node_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?;
        let (blob_id, size_bytes, mime_type) =
            source.ok_or_else(|| AppError::NotFound("历史版本不存在".to_string()))?;
        sqlx::query("UPDATE blobs SET ref_count = ref_count + 1 WHERE id = ?")
            .bind(&blob_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        let (file_id, _) = ensure_file_for_blob(
            &mut tx, owner_id, space, &blob_id, size_bytes, &mime_type, &node.name, now,
        )
        .await?;
        let new_version_id = uuid::Uuid::now_v7().to_string();
        let next_version = node.version + 1;
        sqlx::query(
            "INSERT INTO node_versions(
                id, node_id, version, blob_id, size_bytes, mime_type, created_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&new_version_id)
        .bind(node_id)
        .bind(next_version)
        .bind(&blob_id)
        .bind(size_bytes)
        .bind(&mime_type)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        let seq = next_seq(&mut tx, owner_id, now).await?;
        sqlx::query(
            "UPDATE nodes
             SET file_id = ?, current_version_id = ?, size_bytes = ?, mime_type = ?,
                 version = ?, change_seq = ?, updated_at = ?
             WHERE id = ? AND owner_id = ?",
        )
        .bind(&file_id)
        .bind(&new_version_id)
        .bind(size_bytes)
        .bind(&mime_type)
        .bind(next_version)
        .bind(seq)
        .bind(now)
        .bind(node_id)
        .bind(owner_id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        prune_node_history(&mut tx, owner_id, node_id, now).await?;
        let restored = node_in_tx(&mut tx, owner_id, node_id, false)
            .await?
            .ok_or_else(|| AppError::NotFound("文件不存在".to_string()))?;
        refresh_live_photo_pair_candidates(&mut tx, owner_id, &restored, now).await?;
        cleanup_orphan_files(&mut tx, owner_id, now).await?;
        recompute_used_bytes(&mut tx, owner_id).await?;
        let over_quota: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM users
             WHERE id = ? AND used_bytes + reserved_bytes > quota_bytes",
        )
        .bind(owner_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?;
        if over_quota.is_some() {
            tx.rollback().await.map_err(database_error)?;
            return Err(AppError::QuotaExceeded("存储配额不足".to_string()));
        }
        record_change(
            &mut tx,
            owner_id,
            seq,
            node_entity_type(space),
            node_id,
            "update",
            restored.version,
            Some(&restored),
            now,
        )
        .await?;
        tx.commit().await.map_err(database_error)?;
        Ok(restored)
    }

    pub(crate) async fn delete_node_version(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        version_id: &str,
        _now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(database_error)?;
        let version: Option<(String, i64, i64)> = sqlx::query_as(
            "SELECT v.blob_id,
                    CASE WHEN n.current_version_id = v.id THEN 1 ELSE 0 END,
                    CASE WHEN EXISTS (
                        SELECT 1 FROM image_publications p
                        WHERE p.node_id = v.node_id AND p.node_version_id = v.id
                    ) THEN 1 ELSE 0 END
             FROM node_versions v
             JOIN nodes n ON n.id = v.node_id
             WHERE v.id = ? AND n.id = ? AND n.owner_id = ? AND n.space = ?
               AND n.kind = 'file' AND n.in_trash = 0",
        )
        .bind(version_id)
        .bind(node_id)
        .bind(owner_id)
        .bind(space.as_str())
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?;
        let (blob_id, current, published) =
            version.ok_or_else(|| AppError::NotFound("历史版本不存在".to_string()))?;
        if current != 0 {
            return Err(AppError::Conflict("当前版本不能删除".to_string()));
        }
        if published != 0 {
            return Err(AppError::Conflict(
                "该版本仍被图床短链引用，不能删除".to_string(),
            ));
        }
        sqlx::query("DELETE FROM node_versions WHERE id = ? AND node_id = ?")
            .bind(version_id)
            .bind(node_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        sqlx::query("UPDATE blobs SET ref_count = MAX(ref_count - 1, 0) WHERE id = ?")
            .bind(blob_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        tx.commit().await.map_err(database_error)
    }

    pub(crate) async fn prune_file_history(&self, now: DateTime<Utc>) -> Result<u64, AppError> {
        let cutoff = now - chrono::Duration::days(7);
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(database_error)?;
        let node_ids: Vec<String> = sqlx::query_scalar(
            r#"WITH ranked AS (
                   SELECT v.node_id, v.created_at,
                          ROW_NUMBER() OVER (
                              PARTITION BY v.node_id
                              ORDER BY v.version DESC, v.created_at DESC, v.id DESC
                          ) AS history_rank
                   FROM node_versions v
                   JOIN nodes n ON n.id = v.node_id
                   WHERE v.id <> n.current_version_id
                     AND NOT EXISTS (
                         SELECT 1 FROM image_publications p
                         WHERE p.node_version_id = v.id
                     )
               )
               SELECT DISTINCT node_id
               FROM ranked
               WHERE history_rank > 7 OR created_at <= ?
               LIMIT 500"#,
        )
        .bind(cutoff)
        .fetch_all(&mut *tx)
        .await
        .map_err(database_error)?;
        let mut removed = 0_u64;
        for node_id in node_ids {
            let owner_id: Option<String> =
                sqlx::query_scalar("SELECT owner_id FROM nodes WHERE id = ?")
                    .bind(&node_id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(database_error)?;
            if let Some(owner_id) = owner_id {
                removed += prune_node_history(&mut tx, &owner_id, &node_id, now).await?;
            }
        }
        tx.commit().await.map_err(database_error)?;
        Ok(removed)
    }
}

fn version_from_row(row: &sqlx::sqlite::SqliteRow) -> Result<NodeVersionView, sqlx::Error> {
    Ok(NodeVersionView {
        id: row.try_get("id")?,
        node_id: row.try_get("node_id")?,
        version: row.try_get("version")?,
        size_bytes: row.try_get("size_bytes")?,
        mime_type: row.try_get("mime_type")?,
        created_at: row.try_get("created_at")?,
        current: row.try_get::<i64, _>("current")? != 0,
        published: row.try_get::<i64, _>("published")? != 0,
    })
}
