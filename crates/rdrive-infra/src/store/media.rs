use super::*;

impl SqliteStore {
    pub(crate) async fn list_media(
        &self,
        owner_id: &str,
        filter: &MediaSearchFilter,
    ) -> Result<Vec<MediaAsset>, AppError> {
        self.query_media(owner_id, filter, None, 0, -1)
            .await
            .map(|result| result.0)
    }

    pub(crate) async fn media_timeline(
        &self,
        owner_id: &str,
        kind: &str,
        timezone: &str,
        month: Option<&str>,
    ) -> Result<Vec<rdrive_application::TimelineBucket>, AppError> {
        self.timeline_buckets(owner_id, kind, timezone, month).await
    }

    pub(crate) async fn list_media_page(
        &self,
        owner_id: &str,
        filter: &MediaSearchFilter,
        offset: i64,
        after: Option<&str>,
        limit: i64,
    ) -> Result<(Vec<MediaAsset>, bool, Option<String>), AppError> {
        let (mut rows, cursor) = self
            .query_media(owner_id, filter, after, offset.max(0), limit + 1)
            .await?;
        let has_more = rows.len() as i64 > limit;
        rows.truncate(limit as usize);
        Ok((rows, has_more, cursor))
    }

    pub(crate) async fn list_duplicate_media_items(
        &self,
        owner_id: &str,
    ) -> Result<Vec<MediaDuplicateItem>, AppError> {
        let rows = sqlx::query(
            "SELECT f.id AS file_id, b.checksum_sha256, n.id AS node_id, n.parent_id,
                    n.name, n.size_bytes, n.mime_type, n.created_at
             FROM nodes n
             JOIN files f ON f.id = n.file_id AND f.space = 'default'
             JOIN blobs b ON b.id = f.blob_id
             WHERE n.owner_id = ? AND n.space = 'default'
               AND n.kind = 'file' AND n.in_trash = 0
               AND (n.mime_type LIKE 'image/%' OR n.mime_type LIKE 'video/%')
               AND NOT EXISTS (
                   SELECT 1 FROM image_publications p WHERE p.node_id = n.id
               )
               AND n.file_id IN (
                   SELECT n2.file_id
                   FROM ordinary_nodes n2
                   WHERE n2.owner_id = ? AND n2.space = 'default'
                     AND n2.kind = 'file' AND n2.in_trash = 0
                     AND n2.file_id IS NOT NULL
                     AND NOT EXISTS (
                         SELECT 1 FROM image_publications p2 WHERE p2.node_id = n2.id
                     )
                   GROUP BY n2.file_id
                   HAVING COUNT(*) > 1
               )
             ORDER BY f.id, n.created_at, n.id",
        )
        .bind(owner_id)
        .bind(owner_id)
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        rows.iter()
            .map(|row| {
                Ok(MediaDuplicateItem {
                    file_id: row.try_get("file_id")?,
                    checksum_sha256: row.try_get("checksum_sha256")?,
                    node_id: row.try_get("node_id")?,
                    parent_id: row.try_get("parent_id")?,
                    name: row.try_get("name")?,
                    size_bytes: row.try_get("size_bytes")?,
                    mime_type: row.try_get("mime_type")?,
                    created_at: row.try_get("created_at")?,
                })
            })
            .collect::<Result<Vec<_>, sqlx::Error>>()
            .map_err(database_error)
    }

    pub(crate) async fn media_node_statuses(
        &self,
        owner_id: &str,
        node_ids: &[String],
    ) -> Result<(Vec<String>, Vec<String>), AppError> {
        let mut active = Vec::new();
        let mut missing = Vec::new();
        for node_id in node_ids.iter().take(500) {
            let found: Option<i64> = sqlx::query_scalar(
                "SELECT 1 FROM nodes
                 WHERE id = ? AND owner_id = ? AND space = 'default'
                   AND in_trash = 0 AND kind = 'file'",
            )
            .bind(node_id)
            .bind(owner_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(database_error)?;
            if found.is_some() {
                active.push(node_id.clone());
            } else {
                missing.push(node_id.clone());
            }
        }
        Ok((active, missing))
    }

    pub(crate) async fn get_media_metadata(
        &self,
        owner_id: &str,
        node_id: &str,
    ) -> Result<Option<MediaMetadataView>, AppError> {
        let row = sqlx::query(
            "SELECT n.id AS node_id, n.current_version_id AS node_version_id,
                    CASE
                        WHEN m.processing_status IN ('pending', 'processing') THEN 'pending'
                        ELSE COALESCE(md.status, CASE m.processing_status
                            WHEN 'failed' THEN 'failed'
                            ELSE 'unsupported'
                        END)
                    END AS metadata_status,
                    md.error AS metadata_error,
                    md.metadata_json,
                    md.extracted_at
             FROM nodes n
             JOIN files f ON f.id = n.file_id AND f.space = 'default'
             JOIN media_assets m ON m.file_id = f.id AND m.owner_id = n.owner_id
             LEFT JOIN media_metadata md ON md.asset_id = m.id
             WHERE m.owner_id = ? AND n.id = ? AND n.space = 'default'
               AND n.in_trash = 0 AND n.current_version_id IS NOT NULL",
        )
        .bind(owner_id)
        .bind(node_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let status: String = row.try_get("metadata_status").map_err(database_error)?;
        let metadata_json: Option<String> = row.try_get("metadata_json").map_err(database_error)?;
        let metadata = if status == "ready" {
            metadata_json
                .as_deref()
                .and_then(|raw| serde_json::from_str::<MediaMetadata>(raw).ok())
        } else {
            None
        };
        Ok(Some(MediaMetadataView {
            node_id: row.try_get("node_id").map_err(database_error)?,
            node_version_id: row.try_get("node_version_id").map_err(database_error)?,
            status,
            error: row.try_get("metadata_error").map_err(database_error)?,
            metadata,
            extracted_at: row.try_get("extracted_at").map_err(database_error)?,
        }))
    }

    pub(crate) async fn finalize_live_photo_group(
        &self,
        owner_id: &str,
        image_node_id: &str,
        motion_node_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let image = sqlx::query(
            "SELECT file_id, mime_type FROM nodes
             WHERE id = ? AND owner_id = ? AND space = 'default'
               AND in_trash = 0 AND kind = 'file'",
        )
        .bind(image_node_id)
        .bind(owner_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        let motion = sqlx::query(
            "SELECT file_id, mime_type FROM nodes
             WHERE id = ? AND owner_id = ? AND space = 'default'
               AND in_trash = 0 AND kind = 'file'",
        )
        .bind(motion_node_id)
        .bind(owner_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        let (Some(image), Some(motion)) = (image, motion) else {
            return Err(AppError::NotFound(
                "实况照片的图片或动态文件不存在".to_string(),
            ));
        };
        let image_mime: String = image.try_get("mime_type").map_err(database_error)?;
        let motion_mime: String = motion.try_get("mime_type").map_err(database_error)?;
        if !image_mime.to_lowercase().starts_with("image/")
            || !motion_mime.to_lowercase().starts_with("video/")
        {
            return Err(AppError::BadRequest(
                "实况照片组必须由图片和视频组成".to_string(),
            ));
        }
        let image_file_id: String = image.try_get("file_id").map_err(database_error)?;
        let motion_file_id: String = motion.try_get("file_id").map_err(database_error)?;
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        sqlx::query(
            "INSERT INTO live_photo_groups(
                owner_id, image_node_id, motion_node_id, created_at, updated_at
             ) VALUES (?, ?, ?, ?, ?)
             ON CONFLICT(owner_id, image_node_id, motion_node_id) DO UPDATE SET
                updated_at = excluded.updated_at",
        )
        .bind(owner_id)
        .bind(image_node_id)
        .bind(motion_node_id)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        sqlx::query(
            "UPDATE media_assets
             SET motion_file_id = ?,
                 subtype = 'live_photo',
                 processing_status = 'pending',
                 processing_error = NULL,
                 processing_attempts = 0,
                 updated_at = ?
             WHERE owner_id = ? AND file_id = ?
               AND (motion_file_id IS NULL OR motion_file_id <> ? OR subtype IS NULL)",
        )
        .bind(&motion_file_id)
        .bind(now)
        .bind(owner_id)
        .bind(&image_file_id)
        .bind(&motion_file_id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok(())
    }

    pub(crate) async fn find_live_photo_motion(
        &self,
        owner_id: &str,
        node_id: &str,
        name: &str,
    ) -> Result<Option<Node>, AppError> {
        let row = sqlx::query(
            "SELECT n.* FROM nodes n
             WHERE n.id = ? AND n.owner_id = ? AND n.space = 'default'
               AND n.in_trash = 0 AND n.kind = 'file'",
        )
        .bind(node_id)
        .bind(owner_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        let Some(node) = row
            .as_ref()
            .map(row_to_node)
            .transpose()
            .map_err(database_error)?
        else {
            return Ok(None);
        };
        let lower_mime = node.mime_type.to_lowercase();
        if !matches!(
            lower_mime.as_str(),
            "image/heic" | "image/heif" | "image/jpeg" | "image/jpg"
        ) {
            return Ok(None);
        }
        let stem = file_stem_key(name);
        if stem.is_empty() {
            return Ok(None);
        }
        let rows = sqlx::query(
            "SELECT * FROM nodes
             WHERE owner_id = ? AND space = 'default' AND in_trash = 0
               AND kind = 'file' AND id <> ? AND parent_id IS ?
               AND lower(mime_type) IN ('video/quicktime', 'video/mov')
             ORDER BY created_at DESC, id DESC",
        )
        .bind(owner_id)
        .bind(node_id)
        .bind(node.parent_id.as_deref())
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        for row in rows {
            let candidate = row_to_node(&row).map_err(database_error)?;
            if file_stem_key(&candidate.name) == stem {
                return Ok(Some(candidate));
            }
        }
        Ok(None)
    }

    pub(crate) async fn complete_media_processing(
        &self,
        completed: &CompletedMediaProcessing,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(database_error)?;
        let lease: Option<(String, i64, Option<String>)> = sqlx::query_as(
            "SELECT state, attempts, input_version FROM jobs
             WHERE id = ? AND kind = 'media_process' AND lease_token = ?",
        )
        .bind(&completed.job_id)
        .bind(&completed.lease_token)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?;
        if !lease.is_some_and(|(state, _, _)| state == "running") {
            tx.rollback().await.map_err(database_error)?;
            return Ok(false);
        }
        let current_version: Option<String> = sqlx::query_scalar(
            "SELECT COALESCE(current_version_id, '') FROM nodes
             WHERE id = ? AND owner_id = ? AND in_trash = 0",
        )
        .bind(&completed.node_id)
        .bind(&completed.owner_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?;
        if current_version.as_deref() != Some(completed.node_version_id.as_str()) {
            sqlx::query(
                "UPDATE jobs
                 SET state = CASE WHEN ? = '' THEN 'cancelled' ELSE 'retry_wait' END,
                     input_version = NULLIF(?, ''),
                     run_after = ?, attempts = 0, lease_token = NULL,
                     lease_expires_at = NULL, locked_by = NULL, updated_at = ?,
                     finished_at = CASE WHEN ? = '' THEN ? ELSE NULL END,
                     last_error = '媒体输入版本已变化，等待重新处理'
                 WHERE id = ? AND lease_token = ? AND state = 'running'",
            )
            .bind(current_version.as_deref().unwrap_or(""))
            .bind(current_version.as_deref().unwrap_or(""))
            .bind(now)
            .bind(now)
            .bind(current_version.as_deref().unwrap_or(""))
            .bind(now)
            .bind(&completed.job_id)
            .bind(&completed.lease_token)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            sqlx::query(
                "UPDATE media_assets
                 SET processing_status = 'pending', processing_attempts = 0, updated_at = ?
                 WHERE id = ? AND processing_status = 'processing'",
            )
            .bind(now)
            .bind(&completed.asset_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            tx.commit().await.map_err(database_error)?;
            return Ok(false);
        }
        let processing_state: Option<(String, i64)> = sqlx::query_as(
            "SELECT processing_status, processing_attempts FROM media_assets WHERE id = ?",
        )
        .bind(&completed.asset_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?;
        if processing_state.as_ref() != Some(&("processing".to_string(), completed.attempt)) {
            tx.rollback().await.map_err(database_error)?;
            return Ok(false);
        }
        let old_objects: Vec<(String, String)> = sqlx::query_as(
            "SELECT storage_id, storage_key FROM media_derivatives WHERE asset_id = ?",
        )
        .bind(&completed.asset_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(database_error)?;
        for (storage_id, key) in old_objects {
            sqlx::query(
                "UPDATE blobs SET ref_count = 0, state = 'deleting'
                 WHERE storage_id = ? AND storage_key = ? AND state = 'derivative'",
            )
            .bind(storage_id)
            .bind(key)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        }
        sqlx::query("DELETE FROM media_derivatives WHERE asset_id = ?")
            .bind(&completed.asset_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        for derivative in &completed.derivatives {
            sqlx::query(
                "INSERT INTO media_derivatives(
                    id, owner_id, asset_id, profile, storage_id,
                    storage_key, mime_type, width, height, duration_ms, size_bytes, status,
                    created_at, updated_at
                 ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'ready', ?, ?)",
            )
            .bind(uuid::Uuid::now_v7().to_string())
            .bind(&completed.owner_id)
            .bind(&completed.asset_id)
            .bind(&derivative.profile)
            .bind(&derivative.storage_id)
            .bind(&derivative.storage_key)
            .bind(&derivative.mime_type)
            .bind(derivative.width)
            .bind(derivative.height)
            .bind(derivative.duration_ms)
            .bind(derivative.size_bytes)
            .bind(now)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            sqlx::query(
                "INSERT INTO blobs(
                    id, storage_id, storage_key, size_bytes, checksum_sha256, ref_count, state,
                    created_at, owner_id, space
                 ) VALUES (?, ?, ?, ?, ?, 1, 'derivative', ?, ?, 'default')",
            )
            .bind(uuid::Uuid::now_v7().to_string())
            .bind(&derivative.storage_id)
            .bind(&derivative.storage_key)
            .bind(derivative.size_bytes)
            .bind(&derivative.checksum_sha256)
            .bind(now)
            .bind(&completed.owner_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        }
        sqlx::query(
            "UPDATE media_assets
             SET subtype = ?,
                 motion_file_id = (
                     SELECT file_id FROM nodes
                     WHERE id = ? AND owner_id = ?
                 ),
                 motion_source = ?,
                 width = ?, height = ?, motion_duration_ms = ?,
                 processing_status = ?, processing_error = ?,
                 capture_time = CASE WHEN capture_time_manual = 1 THEN capture_time ELSE ? END,
                 updated_at = ?
             WHERE id = ?",
        )
        .bind(&completed.subtype)
        .bind(&completed.motion_node_id)
        .bind(&completed.owner_id)
        .bind(&completed.motion_source)
        .bind(completed.width)
        .bind(completed.height)
        .bind(completed.motion_duration_ms)
        .bind(&completed.status)
        .bind(&completed.error)
        .bind(completed.metadata.captured_at)
        .bind(now)
        .bind(&completed.asset_id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        sqlx::query("DELETE FROM media_metadata WHERE asset_id = ?")
            .bind(&completed.asset_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        let metadata_json = serde_json::to_string(&completed.metadata)
            .map_err(|error| AppError::Internal(format!("序列化媒体元数据失败: {error}")))?;
        let metadata_error = completed
            .metadata_error
            .as_deref()
            .map(|message| message.chars().take(1000).collect::<String>());
        sqlx::query(
            "INSERT INTO media_metadata(
                id, owner_id, asset_id, status, error,
                metadata_json, extracted_at, created_at, updated_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(uuid::Uuid::now_v7().to_string())
        .bind(&completed.owner_id)
        .bind(&completed.asset_id)
        .bind(&completed.metadata_status)
        .bind(metadata_error)
        .bind(metadata_json)
        .bind(now)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        let finished = sqlx::query(
            "UPDATE jobs
             SET state = 'succeeded', progress = 100, finished_at = ?, updated_at = ?,
                 lease_token = NULL, lease_expires_at = NULL, locked_by = NULL,
                 last_error = NULL
             WHERE id = ? AND lease_token = ? AND state = 'running'",
        )
        .bind(now)
        .bind(now)
        .bind(&completed.job_id)
        .bind(&completed.lease_token)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?
        .rows_affected();
        if finished != 1 {
            tx.rollback().await.map_err(database_error)?;
            return Ok(false);
        }
        tx.commit().await.map_err(database_error)?;
        Ok(true)
    }

    pub(crate) async fn fail_media_processing(
        &self,
        failure: &MediaJobFailure,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(database_error)?;
        let job: Option<(String, i64, i64)> = sqlx::query_as(
            "SELECT state, attempts, max_attempts FROM jobs
             WHERE id = ? AND kind = 'media_process' AND lease_token = ?",
        )
        .bind(&failure.job_id)
        .bind(&failure.lease_token)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?;
        let Some((state, attempts, max_attempts)) = job else {
            tx.rollback().await.map_err(database_error)?;
            return Ok(());
        };
        if state != "running" {
            tx.rollback().await.map_err(database_error)?;
            return Ok(());
        }
        let message: String = failure.error.chars().take(500).collect();
        let retry = failure.retryable && attempts < max_attempts;
        sqlx::query(
            "UPDATE media_assets
             SET processing_status = ?, processing_error = ?, updated_at = ?
             WHERE id = ?
               AND processing_status = 'processing' AND processing_attempts = ?
            ",
        )
        .bind(if retry {
            "pending"
        } else {
            failure.status.as_str()
        })
        .bind(&message)
        .bind(now)
        .bind(&failure.asset_id)
        .bind(failure.attempt)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        if retry {
            let run_after = now + retry_delay(attempts);
            sqlx::query(
                "UPDATE jobs
                 SET state = 'retry_wait', run_after = ?, updated_at = ?, last_error = ?,
                     lease_token = NULL, lease_expires_at = NULL, locked_by = NULL
                 WHERE id = ? AND lease_token = ? AND state = 'running'",
            )
            .bind(run_after)
            .bind(now)
            .bind(&message)
            .bind(&failure.job_id)
            .bind(&failure.lease_token)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        } else {
            sqlx::query(
                "UPDATE jobs
                 SET state = 'failed', finished_at = ?, updated_at = ?, last_error = ?,
                     lease_token = NULL, lease_expires_at = NULL, locked_by = NULL
                 WHERE id = ? AND lease_token = ? AND state = 'running'",
            )
            .bind(now)
            .bind(now)
            .bind(&message)
            .bind(&failure.job_id)
            .bind(&failure.lease_token)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        }
        tx.commit().await.map_err(database_error)?;
        Ok(())
    }

    pub(crate) async fn get_derivative(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        profile: &str,
    ) -> Result<Option<StoredDerivative>, AppError> {
        let row = sqlx::query(
            "SELECT d.storage_id, d.storage_key, d.mime_type, d.size_bytes
             FROM nodes n
             JOIN files f ON f.id = n.file_id
             JOIN media_assets m ON m.file_id = f.id
             JOIN media_derivatives d ON d.asset_id = m.id
             WHERE n.id = ? AND n.owner_id = ? AND n.space = ? AND n.in_trash = 0
               AND d.profile = ? AND d.status = 'ready'
               AND (
                   d.profile NOT IN ('motion_preview', 'motion_poster')
                   OR m.motion_source = 'embedded'
                   OR EXISTS (
                       SELECT 1 FROM ordinary_nodes mn
                       WHERE mn.file_id = m.motion_file_id AND mn.in_trash = 0
                   )
               )",
        )
        .bind(node_id)
        .bind(owner_id)
        .bind(space.as_str())
        .bind(profile)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        row.as_ref()
            .map(|row| {
                Ok(StoredDerivative {
                    storage_id: row.try_get("storage_id")?,
                    storage_key: row.try_get("storage_key")?,
                    mime_type: row.try_get("mime_type")?,
                    size_bytes: row.try_get("size_bytes")?,
                })
            })
            .transpose()
            .map_err(database_error)
    }

    async fn update_media_flag(
        &self,
        owner_id: &str,
        asset_id: &str,
        column: &str,
        value: bool,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let statement = format!(
            "UPDATE media_assets SET {column} = ?, updated_at = ? WHERE id = ? AND owner_id = ?"
        );
        let result = sqlx::query(&statement)
            .bind(value)
            .bind(now)
            .bind(asset_id)
            .bind(owner_id)
            .execute(&self.pool)
            .await
            .map_err(database_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound("媒体不存在".to_string()));
        }
        Ok(())
    }

    pub(crate) async fn set_media_favorite(
        &self,
        owner_id: &str,
        asset_id: &str,
        favorite: bool,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        self.update_media_flag(owner_id, asset_id, "favorite", favorite, now)
            .await
    }

    pub(crate) async fn set_media_archived(
        &self,
        owner_id: &str,
        asset_id: &str,
        archived: bool,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        self.update_media_flag(owner_id, asset_id, "archived", archived, now)
            .await
    }

    pub(crate) async fn set_media_capture_time(
        &self,
        owner_id: &str,
        asset_id: &str,
        capture_time: Option<DateTime<Utc>>,
        manual: bool,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let exists: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM media_assets WHERE id = ? AND owner_id = ?")
                .bind(asset_id)
                .bind(owner_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(database_error)?;
        if exists.is_none() {
            return Err(AppError::NotFound("媒体不存在".to_string()));
        }
        let resolved = if manual {
            capture_time
        } else {
            let metadata_json: Option<String> = sqlx::query_scalar(
                "SELECT metadata_json FROM media_metadata WHERE asset_id = ? AND status = 'ready'",
            )
            .bind(asset_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(database_error)?;
            metadata_json
                .and_then(|raw| serde_json::from_str::<MediaMetadata>(&raw).ok())
                .and_then(|metadata| metadata.captured_at)
        };
        sqlx::query(
            "UPDATE media_assets
             SET capture_time = ?, capture_time_manual = ?, updated_at = ?
             WHERE id = ? AND owner_id = ?",
        )
        .bind(resolved)
        .bind(manual)
        .bind(now)
        .bind(asset_id)
        .bind(owner_id)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(())
    }
}
