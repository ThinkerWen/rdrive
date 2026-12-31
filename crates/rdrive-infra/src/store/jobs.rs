use super::*;

impl SqliteStore {
    pub(crate) async fn enqueue_job(
        &self,
        job: &NewJob,
        now: DateTime<Utc>,
    ) -> Result<String, AppError> {
        let id = uuid::Uuid::now_v7().to_string();
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let inserted = sqlx::query(
            "INSERT OR IGNORE INTO jobs(
                id, kind, payload, state, attempts, run_after, created_at, updated_at,
                dedupe_key, input_version, max_attempts, progress
             ) VALUES (?, ?, ?, 'queued', 0, ?, ?, ?, ?, ?, ?, 0)",
        )
        .bind(&id)
        .bind(&job.kind)
        .bind(&job.payload)
        .bind(job.run_after)
        .bind(now)
        .bind(now)
        .bind(&job.dedupe_key)
        .bind(&job.input_version)
        .bind(job.max_attempts.max(1))
        .execute(&mut *tx)
        .await
        .map_err(database_error)?
        .rows_affected();
        let id = if inserted == 1 {
            id
        } else if let Some(dedupe_key) = &job.dedupe_key {
            sqlx::query_scalar(
                "SELECT id FROM jobs
                 WHERE kind = ? AND dedupe_key = ?
                   AND state IN ('queued', 'running', 'retry_wait')",
            )
            .bind(&job.kind)
            .bind(dedupe_key)
            .fetch_one(&mut *tx)
            .await
            .map_err(database_error)?
        } else {
            return Err(AppError::Internal("任务入队失败".to_string()));
        };
        tx.commit().await.map_err(database_error)?;
        Ok(id)
    }

    pub(crate) async fn claim_jobs(
        &self,
        kind: &str,
        worker_id: &str,
        limit: i64,
        lease_seconds: i64,
        now: DateTime<Utc>,
    ) -> Result<Vec<ClaimedJob>, AppError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(database_error)?;
        let jobs = claim_job_rows(&mut tx, kind, worker_id, limit, lease_seconds, now).await?;
        tx.commit().await.map_err(database_error)?;
        Ok(jobs)
    }

    pub(crate) async fn renew_job_lease(
        &self,
        job_id: &str,
        lease_token: &str,
        lease_seconds: i64,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        let updated = sqlx::query(
            "UPDATE jobs
             SET lease_expires_at = ?, updated_at = ?
             WHERE id = ? AND lease_token = ? AND state = 'running'",
        )
        .bind(now + chrono::Duration::seconds(lease_seconds.clamp(5, 3600)))
        .bind(now)
        .bind(job_id)
        .bind(lease_token)
        .execute(&self.pool)
        .await
        .map_err(database_error)?
        .rows_affected();
        Ok(updated == 1)
    }

    pub(crate) async fn complete_job(
        &self,
        job_id: &str,
        lease_token: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        let updated = sqlx::query(
            "UPDATE jobs
             SET state = 'succeeded', progress = 100, finished_at = ?, updated_at = ?,
                 lease_token = NULL, lease_expires_at = NULL, locked_by = NULL,
                 last_error = NULL
             WHERE id = ? AND lease_token = ? AND state = 'running'",
        )
        .bind(now)
        .bind(now)
        .bind(job_id)
        .bind(lease_token)
        .execute(&self.pool)
        .await
        .map_err(database_error)?
        .rows_affected();
        Ok(updated == 1)
    }

    pub(crate) async fn fail_job(
        &self,
        job_id: &str,
        lease_token: &str,
        retryable: bool,
        error: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<String>, AppError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(database_error)?;
        let job: Option<(String, i64, i64)> = sqlx::query_as(
            "SELECT state, attempts, max_attempts FROM jobs WHERE id = ? AND lease_token = ?",
        )
        .bind(job_id)
        .bind(lease_token)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?;
        let Some((state, attempts, max_attempts)) = job else {
            tx.rollback().await.map_err(database_error)?;
            return Ok(None);
        };
        if state != "running" {
            tx.rollback().await.map_err(database_error)?;
            return Ok(None);
        }
        let message: String = error.chars().take(500).collect();
        let next_state = if retryable && attempts < max_attempts {
            "retry_wait"
        } else {
            "failed"
        };
        if next_state == "retry_wait" {
            sqlx::query(
                "UPDATE jobs
                 SET state = 'retry_wait', run_after = ?, updated_at = ?, last_error = ?,
                     lease_token = NULL, lease_expires_at = NULL, locked_by = NULL
                 WHERE id = ? AND lease_token = ? AND state = 'running'",
            )
            .bind(now + retry_delay(attempts))
            .bind(now)
            .bind(&message)
            .bind(job_id)
            .bind(lease_token)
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
            .bind(job_id)
            .bind(lease_token)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        }
        tx.commit().await.map_err(database_error)?;
        Ok(Some(next_state.to_string()))
    }

    pub(crate) async fn list_jobs(
        &self,
        state: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<JobRecord>, AppError> {
        let rows = match state {
            Some(state) => sqlx::query(
                "SELECT * FROM jobs
                     WHERE state = ? AND kind <> 'storage_migration'
                     ORDER BY created_at DESC, id DESC LIMIT ? OFFSET ?",
            )
            .bind(state)
            .bind(limit.clamp(1, 200))
            .bind(offset.max(0))
            .fetch_all(&self.pool)
            .await
            .map_err(database_error)?,
            None => sqlx::query(
                "SELECT * FROM jobs
                     WHERE kind <> 'storage_migration'
                     ORDER BY created_at DESC, id DESC LIMIT ? OFFSET ?",
            )
            .bind(limit.clamp(1, 200))
            .bind(offset.max(0))
            .fetch_all(&self.pool)
            .await
            .map_err(database_error)?,
        };
        Ok(rows
            .iter()
            .map(|row| JobRecord {
                id: row.get("id"),
                kind: row.get("kind"),
                payload: row.get("payload"),
                state: row.get("state"),
                attempts: row.get("attempts"),
                max_attempts: row.get("max_attempts"),
                progress: row.get("progress"),
                run_after: row.get("run_after"),
                lease_expires_at: row.get("lease_expires_at"),
                input_version: row.get("input_version"),
                dedupe_key: row.get("dedupe_key"),
                last_error: row.get("last_error"),
                created_at: row.get("created_at"),
                updated_at: row.get("updated_at"),
                finished_at: row.get("finished_at"),
            })
            .collect())
    }

    pub(crate) async fn retry_job(
        &self,
        job_id: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        let updated = sqlx::query(
            "UPDATE jobs
             SET state = 'queued', attempts = 0, progress = 0, run_after = ?, updated_at = ?,
                 lease_token = NULL, lease_expires_at = NULL, locked_by = NULL,
                 finished_at = NULL, last_error = NULL
             WHERE id = ? AND kind <> 'storage_migration'
               AND state IN ('failed', 'cancelled')",
        )
        .bind(now)
        .bind(now)
        .bind(job_id)
        .execute(&self.pool)
        .await
        .map_err(database_error)?
        .rows_affected();
        Ok(updated == 1)
    }

    pub(crate) async fn claim_media_jobs(
        &self,
        limit: i64,
        now: DateTime<Utc>,
    ) -> Result<Vec<MediaProcessingJob>, AppError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(database_error)?;
        enqueue_pending_media_jobs(&mut tx, now).await?;
        let claimed =
            claim_job_rows(&mut tx, "media_process", "media-worker", limit, 900, now).await?;
        let mut jobs = Vec::with_capacity(claimed.len());
        for job in claimed {
            let asset_id = serde_json::from_str::<serde_json::Value>(&job.payload)
                .ok()
                .and_then(|payload| payload.get("asset_id")?.as_str().map(ToOwned::to_owned));
            let Some(asset_id) = asset_id else {
                sqlx::query(
                    "UPDATE jobs
                     SET state = 'failed', finished_at = ?, updated_at = ?, last_error = ?,
                         lease_token = NULL, lease_expires_at = NULL, locked_by = NULL
                     WHERE id = ? AND lease_token = ? AND state = 'running'",
                )
                .bind(now)
                .bind(now)
                .bind("媒体任务缺少有效的 asset_id")
                .bind(&job.id)
                .bind(&job.lease_token)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
                continue;
            };
            let row = sqlx::query(
                "SELECT m.id AS asset_id, m.owner_id, n.id AS primary_file_id,
                    n.current_version_id AS node_version_id, m.asset_kind, n.name,
                    n.mime_type,
                    COALESCE(
                        (
                            SELECT g.motion_node_id FROM live_photo_groups g
                            JOIN nodes mn ON mn.id = g.motion_node_id
                            WHERE g.owner_id = m.owner_id
                              AND g.image_node_id = n.id
                              AND mn.in_trash = 0
                            ORDER BY g.updated_at DESC
                            LIMIT 1
                        ),
                        (
                            SELECT mn.id FROM ordinary_nodes mn
                            WHERE mn.file_id = m.motion_file_id AND mn.owner_id = m.owner_id
                              AND mn.in_trash = 0
                            ORDER BY mn.created_at, mn.id
                            LIMIT 1
                        )
                    ) AS motion_node_id,
                    0 AS processing_attempts
             FROM media_assets m
             JOIN files f ON f.id = m.file_id
             JOIN nodes n ON n.id = (
                 SELECT n2.id FROM ordinary_nodes n2
                 WHERE n2.file_id = m.file_id AND n2.owner_id = m.owner_id
                   AND n2.space = 'default' AND n2.in_trash = 0 AND n2.kind = 'file'
                 ORDER BY n2.created_at, n2.id
                 LIMIT 1
             )
             WHERE m.id = ?
               AND f.space = 'default'
               AND n.current_version_id IS NOT NULL
             LIMIT 1",
            )
            .bind(&asset_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(database_error)?;
            let Some(row) = row else {
                sqlx::query(
                    "UPDATE jobs
                 SET state = 'cancelled', finished_at = ?, updated_at = ?,
                     last_error = '媒体文件不存在或暂无可用节点',
                     lease_token = NULL, lease_expires_at = NULL, locked_by = NULL
                 WHERE id = ? AND lease_token = ? AND state = 'running'",
                )
                .bind(now)
                .bind(now)
                .bind(&job.id)
                .bind(&job.lease_token)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
                continue;
            };
            let node_version_id: String = row.get("node_version_id");
            let attempt = if job.input_version.as_deref() == Some(node_version_id.as_str()) {
                job.attempt
            } else {
                sqlx::query(
                    "UPDATE jobs SET input_version = ?, attempts = 1, updated_at = ?
                 WHERE id = ? AND lease_token = ?",
                )
                .bind(&node_version_id)
                .bind(now)
                .bind(&job.id)
                .bind(&job.lease_token)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
                1
            };
            sqlx::query(
                "UPDATE media_assets
                 SET processing_status = 'processing', processing_error = NULL,
                     processing_attempts = ?, updated_at = ?
                 WHERE id = ?",
            )
            .bind(attempt)
            .bind(now)
            .bind(&asset_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            jobs.push(MediaProcessingJob {
                job_id: job.id,
                lease_token: job.lease_token,
                asset_id,
                owner_id: row.get("owner_id"),
                primary_file_id: row.get("primary_file_id"),
                node_version_id,
                asset_kind: row.get("asset_kind"),
                name: row.get("name"),
                mime_type: row.get("mime_type"),
                motion_node_id: row.get("motion_node_id"),
                attempt,
            });
        }
        sqlx::query(
            "UPDATE media_assets
             SET processing_status = 'failed',
                 processing_error = COALESCE(
                     (
                         SELECT j.last_error FROM jobs j
                         WHERE j.kind = 'media_process'
                           AND json_extract(j.payload, '$.asset_id') = media_assets.id
                           AND j.state IN ('failed', 'cancelled')
                         ORDER BY j.updated_at DESC, j.id DESC
                         LIMIT 1
                     ),
                     '媒体处理任务已终止'
                 ),
                 updated_at = ?
             WHERE processing_status = 'processing'
               AND NOT EXISTS (
                   SELECT 1 FROM jobs j
                   WHERE j.kind = 'media_process'
                     AND json_extract(j.payload, '$.asset_id') = media_assets.id
                     AND j.state IN ('queued', 'running', 'retry_wait')
               )",
        )
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok(jobs)
    }
}
