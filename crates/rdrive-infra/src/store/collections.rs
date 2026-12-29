use super::*;

impl SqliteStore {
    pub(crate) async fn get_collection(
        &self,
        owner_id: &str,
        collection_id: &str,
    ) -> Result<Collection, AppError> {
        let sql = format!(
            "SELECT {COLLECTION_COLUMNS} FROM collections c WHERE c.id = ? AND c.owner_id = ?"
        );
        let row = sqlx::query(&sql)
            .bind(collection_id)
            .bind(owner_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(database_error)?
            .ok_or_else(|| AppError::NotFound("集合不存在".to_string()))?;
        row_to_collection(&row).map_err(database_error)
    }

    pub(crate) async fn list_collections(
        &self,
        owner_id: &str,
    ) -> Result<Vec<Collection>, AppError> {
        let sql = format!(
            "SELECT {COLLECTION_COLUMNS} FROM collections c
             WHERE c.owner_id = ? ORDER BY c.updated_at DESC, c.id"
        );
        let rows = sqlx::query(&sql)
            .bind(owner_id)
            .fetch_all(&self.pool)
            .await
            .map_err(database_error)?;
        rows.iter()
            .map(row_to_collection)
            .collect::<Result<_, _>>()
            .map_err(database_error)
    }

    pub(crate) async fn create_collection(
        &self,
        owner_id: &str,
        collection_id: &str,
        name: &str,
        description: &str,
        now: DateTime<Utc>,
    ) -> Result<Collection, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        sqlx::query(
            "INSERT INTO collections(id, owner_id, name, description, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(collection_id)
        .bind(owner_id)
        .bind(clean_name(name))
        .bind(description)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|error| map_write_error(error, "已存在同名集合"))?;
        let seq = next_seq(&mut tx, owner_id, now).await?;
        let collection = Collection {
            id: collection_id.to_string(),
            owner_id: owner_id.to_string(),
            name: clean_name(name),
            description: description.to_string(),
            item_count: 0,
            cover_asset_id: None,
            cover_node_id: None,
            created_at: now,
            updated_at: now,
        };
        record_change(
            &mut tx,
            owner_id,
            seq,
            "collection",
            collection_id,
            "create",
            seq,
            Some(&collection),
            now,
        )
        .await?;
        tx.commit().await.map_err(database_error)?;
        Ok(collection)
    }

    pub(crate) async fn asset_references(
        &self,
        owner_id: &str,
        asset_id: &str,
    ) -> Result<AssetReferences, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        asset_references(&mut tx, owner_id, asset_id).await
    }

    pub(crate) async fn trash_asset(
        &self,
        owner_id: &str,
        request: &AssetTrash,
        now: DateTime<Utc>,
    ) -> Result<Vec<Node>, AppError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(database_error)?;
        let current = asset_references(&mut tx, owner_id, &request.asset_id).await?;
        if current.revision != request.revision {
            return Err(AppError::Conflict("引用位置已变化，请重新确认".into()));
        }
        if request.node_ids.is_empty()
            || request
                .node_ids
                .iter()
                .any(|id| !current.references.iter().any(|item| &item.node_id == id))
        {
            return Err(AppError::BadRequest("请选择有效的文件位置".into()));
        }
        let roots = trash_in_tx(
            &mut tx,
            owner_id,
            NodeSpace::Default,
            &request.node_ids,
            now,
        )
        .await?;
        tx.commit().await.map_err(database_error)?;
        Ok(roots)
    }

    pub(crate) async fn collection_asset(
        &self,
        owner_id: &str,
        collection_id: &str,
        asset_id: &str,
        add: bool,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(database_error)?;
        ensure_collection(&mut tx, owner_id, collection_id).await?;
        if add {
            asset_references(&mut tx, owner_id, asset_id).await?;
        }
        change_membership(&mut tx, owner_id, collection_id, asset_id, add, now).await?;
        tx.commit().await.map_err(database_error)
    }

    pub(crate) async fn add_collection_item(
        &self,
        owner_id: &str,
        collection_id: &str,
        node_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        ensure_collection(&mut tx, owner_id, collection_id).await?;
        let asset_id: Option<String> = sqlx::query_scalar(
            "SELECT m.id FROM ordinary_nodes n
             JOIN media_assets m ON m.file_id = n.file_id AND m.owner_id = n.owner_id
             WHERE n.owner_id = ? AND n.id = ?
               AND n.space = 'default' AND n.in_trash = 0",
        )
        .bind(owner_id)
        .bind(node_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?;
        let Some(asset_id) = asset_id else {
            return Err(AppError::BadRequest("只有媒体文件可以加入集合".to_string()));
        };
        change_membership(&mut tx, owner_id, collection_id, &asset_id, true, now).await?;
        tx.commit().await.map_err(database_error)?;
        Ok(())
    }

    pub(crate) async fn remove_collection_item(
        &self,
        owner_id: &str,
        collection_id: &str,
        node_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        ensure_collection(&mut tx, owner_id, collection_id).await?;
        let asset_id:Option<String>=sqlx::query_scalar("SELECT m.id FROM media_assets m JOIN nodes n ON n.file_id=m.file_id AND n.owner_id=m.owner_id
                 WHERE n.id=? AND n.owner_id=? AND n.space='default'").bind(node_id).bind(owner_id).fetch_optional(&mut *tx).await.map_err(database_error)?;
        if let Some(asset_id) = asset_id {
            change_membership(&mut tx, owner_id, collection_id, &asset_id, false, now).await?;
        }
        tx.commit().await.map_err(database_error)?;
        Ok(())
    }

    pub(crate) async fn list_collection_items(
        &self,
        owner_id: &str,
        collection_id: &str,
    ) -> Result<Vec<MediaAsset>, AppError> {
        let exists: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM collections WHERE id = ? AND owner_id = ?")
                .bind(collection_id)
                .bind(owner_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(database_error)?;
        if exists.is_none() {
            return Err(AppError::NotFound("集合不存在".to_string()));
        }
        let rows = sqlx::query(
            "SELECT m.id, m.owner_id, n.id AS primary_file_id, m.asset_kind, m.capture_time,
                    m.created_at, n.name, n.size_bytes, n.mime_type,
                    m.subtype,
                    (
                        SELECT mn.id FROM ordinary_nodes mn
                        WHERE mn.file_id = m.motion_file_id AND mn.owner_id = m.owner_id
                          AND mn.in_trash = 0
                        ORDER BY mn.created_at, mn.id
                        LIMIT 1
                    ) AS motion_node_id,
                    m.width, m.height, m.motion_duration_ms,
                    m.processing_status, m.processing_error,
                    CASE
                        WHEN m.processing_status IN ('pending', 'processing') THEN 'pending'
                        ELSE COALESCE(md.status, CASE m.processing_status
                            WHEN 'failed' THEN 'failed'
                            ELSE 'unsupported'
                        END)
                    END AS metadata_status,
                    md.metadata_json AS metadata_json,
                    m.favorite, m.archived, m.capture_time_manual,
                    COALESCE((
                        SELECT GROUP_CONCAT(d.profile)
                        FROM media_derivatives d
                        WHERE d.asset_id = m.id AND d.status = 'ready'
                          AND (
                              d.profile NOT IN ('motion_preview', 'motion_poster')
                              OR m.motion_source = 'embedded'
                              OR EXISTS (
                                  SELECT 1 FROM ordinary_nodes mn
                                  WHERE mn.file_id = m.motion_file_id AND mn.in_trash = 0
                              )
                          )
                    ), '') AS available_profiles
             FROM media_assets m
             JOIN files f ON f.id = m.file_id AND f.space = 'default'
             JOIN nodes n ON n.id = (
                 SELECT n2.id FROM ordinary_nodes n2
                 WHERE n2.file_id = m.file_id AND n2.owner_id = m.owner_id
                   AND n2.space = 'default' AND n2.in_trash = 0 AND n2.kind = 'file'
                 ORDER BY n2.created_at, n2.id
                 LIMIT 1
             )
             LEFT JOIN media_metadata md ON md.asset_id = m.id
             WHERE EXISTS (
                 SELECT 1 FROM collection_assets ci
                 WHERE ci.collection_id = ? AND ci.asset_id=m.id
             )
             ORDER BY (
                 SELECT ci.added_at FROM collection_assets ci
                 WHERE ci.collection_id = ? AND ci.asset_id=m.id
             ) DESC, m.id",
        )
        .bind(collection_id)
        .bind(collection_id)
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        rows.iter()
            .map(row_to_media)
            .collect::<Result<_, _>>()
            .map_err(database_error)
    }

    pub(crate) async fn update_collection(
        &self,
        owner_id: &str,
        collection_id: &str,
        name: Option<&str>,
        description: Option<&str>,
        cover_asset_id: Option<Option<&str>>,
        now: DateTime<Utc>,
    ) -> Result<Collection, AppError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(database_error)?;
        ensure_collection(&mut tx, owner_id, collection_id).await?;
        if let Some(Some(asset_id)) = cover_asset_id {
            let visible: Option<i64> = sqlx::query_scalar(
                "SELECT 1 FROM visible_collection_assets
                 WHERE collection_id = ? AND asset_id = ?",
            )
            .bind(collection_id)
            .bind(asset_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(database_error)?;
            if visible.is_none() {
                return Err(AppError::BadRequest(
                    "封面必须是集合中的可见媒体".to_string(),
                ));
            }
        }
        let current: (String, String, Option<String>) = sqlx::query_as(
            "SELECT name, description, cover_asset_id FROM collections
             WHERE id = ? AND owner_id = ?",
        )
        .bind(collection_id)
        .bind(owner_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(database_error)?;
        let next_name = name.map(clean_name).unwrap_or(current.0);
        let next_description = description.unwrap_or(&current.1).to_string();
        let next_cover = match cover_asset_id {
            Some(value) => value.map(ToOwned::to_owned),
            None => current.2,
        };
        sqlx::query(
            "UPDATE collections
             SET name = ?, description = ?, cover_asset_id = ?, updated_at = ?
             WHERE id = ? AND owner_id = ?",
        )
        .bind(&next_name)
        .bind(&next_description)
        .bind(&next_cover)
        .bind(now)
        .bind(collection_id)
        .bind(owner_id)
        .execute(&mut *tx)
        .await
        .map_err(|error| map_write_error(error, "已存在同名集合"))?;
        let seq = next_seq(&mut tx, owner_id, now).await?;
        let collection = collection_in_tx(&mut tx, owner_id, collection_id).await?;
        record_change(
            &mut tx,
            owner_id,
            seq,
            "collection",
            collection_id,
            "update",
            seq,
            Some(&collection),
            now,
        )
        .await?;
        tx.commit().await.map_err(database_error)?;
        Ok(collection)
    }

    pub(crate) async fn delete_collection(
        &self,
        owner_id: &str,
        collection_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(database_error)?;
        ensure_collection(&mut tx, owner_id, collection_id).await?;
        sqlx::query("DELETE FROM collections WHERE id = ? AND owner_id = ?")
            .bind(collection_id)
            .bind(owner_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        let seq = next_seq(&mut tx, owner_id, now).await?;
        record_change(
            &mut tx,
            owner_id,
            seq,
            "collection",
            collection_id,
            "delete",
            seq,
            None::<&Collection>,
            now,
        )
        .await?;
        tx.commit().await.map_err(database_error)?;
        Ok(())
    }
}
