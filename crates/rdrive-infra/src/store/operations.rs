use std::collections::BTreeMap;

use rdrive_application::{
    StorageIssue, StorageMigrationItem, StorageMigrationJob, StorageUsageBackend,
    StorageUsageCategory,
};

use super::*;

async fn load_storage_objects(pool: &SqlitePool) -> Result<Vec<StorageObjectRecord>, AppError> {
    let mut objects = Vec::new();

    let blobs: Vec<(String, String, String, i64, String)> = sqlx::query_as(
        "SELECT id, storage_id, storage_key, size_bytes, checksum_sha256
         FROM blobs
         WHERE state NOT IN ('derivative', 'deleting')
         ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .map_err(database_error)?;
    objects.extend(blobs.into_iter().map(
        |(id, storage_id, storage_key, size_bytes, checksum_sha256)| StorageObjectRecord {
            kind: rdrive_application::StorageObjectKind::Blob,
            id,
            storage_id,
            storage_key,
            size_bytes,
            checksum_sha256: Some(checksum_sha256),
        },
    ));

    let derivatives: Vec<(String, String, String, i64, Option<String>)> = sqlx::query_as(
        "SELECT d.id, d.storage_id, d.storage_key, d.size_bytes, b.checksum_sha256
         FROM media_derivatives d
         LEFT JOIN blobs b
           ON b.storage_id = d.storage_id
          AND b.storage_key = d.storage_key
          AND b.state = 'derivative'
         ORDER BY d.id",
    )
    .fetch_all(pool)
    .await
    .map_err(database_error)?;
    objects.extend(derivatives.into_iter().map(
        |(id, storage_id, storage_key, size_bytes, checksum_sha256)| StorageObjectRecord {
            kind: rdrive_application::StorageObjectKind::Derivative,
            id,
            storage_id,
            storage_key,
            size_bytes,
            checksum_sha256,
        },
    ));

    let avatars: Vec<(String, String, String, i64)> = sqlx::query_as(
        "SELECT owner_id, storage_id, storage_key, size_bytes
         FROM user_avatars
         ORDER BY owner_id",
    )
    .fetch_all(pool)
    .await
    .map_err(database_error)?;
    objects.extend(
        avatars.into_iter().map(
            |(id, storage_id, storage_key, size_bytes)| StorageObjectRecord {
                kind: rdrive_application::StorageObjectKind::Avatar,
                id,
                storage_id,
                storage_key,
                size_bytes,
                checksum_sha256: None,
            },
        ),
    );

    Ok(objects)
}

impl SqliteStore {
    pub(crate) async fn storage_objects(&self) -> Result<Vec<StorageObjectRecord>, AppError> {
        load_storage_objects(&self.pool).await
    }

    pub(crate) async fn pin_backup_objects(
        &self,
        backup_id: &str,
        objects: &[StorageObjectRecord],
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        for object in objects {
            sqlx::query(
                "INSERT INTO backup_object_pins(
                    backup_id, storage_id, storage_key, expires_at, created_at
                 ) VALUES (?, ?, ?, ?, ?)
                 ON CONFLICT(backup_id, storage_id, storage_key) DO UPDATE SET
                    expires_at = excluded.expires_at",
            )
            .bind(backup_id)
            .bind(&object.storage_id)
            .bind(&object.storage_key)
            .bind(expires_at)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        }
        tx.commit().await.map_err(database_error)?;
        Ok(())
    }

    pub(crate) async fn refresh_backup_pins(
        &self,
        backup_id: &str,
        expires_at: DateTime<Utc>,
    ) -> Result<(), AppError> {
        sqlx::query("UPDATE backup_object_pins SET expires_at = ? WHERE backup_id = ?")
            .bind(expires_at)
            .bind(backup_id)
            .execute(&self.pool)
            .await
            .map_err(database_error)?;
        Ok(())
    }

    pub(crate) async fn release_backup_pins(&self, backup_id: &str) -> Result<(), AppError> {
        sqlx::query("DELETE FROM backup_object_pins WHERE backup_id = ?")
            .bind(backup_id)
            .execute(&self.pool)
            .await
            .map_err(database_error)?;
        Ok(())
    }

    pub(crate) async fn storage_object(
        &self,
        kind: rdrive_application::StorageObjectKind,
        id: &str,
    ) -> Result<Option<StorageObjectRecord>, AppError> {
        let object = match kind {
            rdrive_application::StorageObjectKind::Blob => sqlx::query_as(
                "SELECT id, storage_id, storage_key, size_bytes, checksum_sha256
                 FROM blobs
                 WHERE id = ? AND state NOT IN ('derivative', 'deleting')",
            )
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(database_error)?
            .map(
                |(id, storage_id, storage_key, size_bytes, checksum_sha256)| StorageObjectRecord {
                    kind,
                    id,
                    storage_id,
                    storage_key,
                    size_bytes,
                    checksum_sha256: Some(checksum_sha256),
                },
            ),
            rdrive_application::StorageObjectKind::Derivative => sqlx::query_as(
                "SELECT d.id, d.storage_id, d.storage_key, d.size_bytes, b.checksum_sha256
                 FROM media_derivatives d
                 LEFT JOIN blobs b
                   ON b.storage_id = d.storage_id
                  AND b.storage_key = d.storage_key
                  AND b.state = 'derivative'
                 WHERE d.id = ?",
            )
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(database_error)?
            .map(
                |(id, storage_id, storage_key, size_bytes, checksum_sha256)| StorageObjectRecord {
                    kind,
                    id,
                    storage_id,
                    storage_key,
                    size_bytes,
                    checksum_sha256,
                },
            ),
            rdrive_application::StorageObjectKind::Avatar => sqlx::query_as(
                "SELECT owner_id, storage_id, storage_key, size_bytes
                 FROM user_avatars WHERE owner_id = ?",
            )
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(database_error)?
            .map(
                |(id, storage_id, storage_key, size_bytes)| StorageObjectRecord {
                    kind,
                    id,
                    storage_id,
                    storage_key,
                    size_bytes,
                    checksum_sha256: None,
                },
            ),
        };
        Ok(object)
    }

    pub(crate) async fn create_storage_migration(
        &self,
        target_storage_id: &str,
        now: DateTime<Utc>,
    ) -> Result<StorageMigrationJob, AppError> {
        let objects = self.storage_objects().await?;
        let job_id = uuid::Uuid::now_v7().to_string();
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(database_error)?;
        let active: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM jobs
             WHERE kind = 'storage_migration' AND state IN ('queued', 'running')",
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(database_error)?;
        if active > 0 {
            return Err(AppError::Conflict(
                "已有存储迁移任务正在等待或运行".to_string(),
            ));
        }
        sqlx::query(
            "INSERT INTO jobs(
                id, kind, payload, state, attempts, run_after, created_at, updated_at,
                dedupe_key, max_attempts, progress
             ) VALUES (
                ?, 'storage_migration', ?,
                'queued', 0, ?, ?, ?, 'global', 1, 0
             )",
        )
        .bind(&job_id)
        .bind(
            serde_json::json!({
                "target_storage_id": target_storage_id,
                "cancel_requested": 0
            })
            .to_string(),
        )
        .bind(now)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        for object in &objects {
            sqlx::query(
                "INSERT INTO storage_migration_items(
                    job_id, object_kind, object_id, storage_id, storage_key,
                    size_bytes, checksum_sha256, state, updated_at
                 ) VALUES (?, ?, ?, ?, ?, ?, ?, 'pending', ?)",
            )
            .bind(&job_id)
            .bind(object.kind.as_str())
            .bind(&object.id)
            .bind(&object.storage_id)
            .bind(&object.storage_key)
            .bind(object.size_bytes)
            .bind(&object.checksum_sha256)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        }
        tx.commit().await.map_err(database_error)?;
        self.storage_migration_job(&job_id)
            .await?
            .ok_or_else(|| AppError::NotFound("迁移任务不存在".to_string()))
    }

    pub(crate) async fn latest_storage_migration(
        &self,
    ) -> Result<Option<StorageMigrationJob>, AppError> {
        let id: Option<String> = sqlx::query_scalar(
            "SELECT id FROM jobs
             WHERE kind = 'storage_migration'
             ORDER BY created_at DESC, id DESC LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        match id {
            Some(id) => self.storage_migration_job(&id).await,
            None => Ok(None),
        }
    }

    pub(crate) async fn cancel_storage_migration(
        &self,
        job_id: &str,
        now: DateTime<Utc>,
    ) -> Result<StorageMigrationJob, AppError> {
        sqlx::query(
            "UPDATE jobs
             SET payload = json_set(payload, '$.cancel_requested', 1),
                 state = CASE WHEN state = 'queued' THEN 'cancelled' ELSE state END,
                 finished_at = CASE WHEN state = 'queued' THEN ? ELSE finished_at END,
                 updated_at = ?
             WHERE id = ? AND kind = 'storage_migration'
               AND state IN ('queued', 'running')",
        )
        .bind(now)
        .bind(now)
        .bind(job_id)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        self.storage_migration_job(job_id)
            .await?
            .ok_or_else(|| AppError::NotFound("迁移任务不存在".to_string()))
    }

    pub(crate) async fn retry_storage_migration(
        &self,
        job_id: &str,
        target_storage_id: &str,
        now: DateTime<Utc>,
    ) -> Result<StorageMigrationJob, AppError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(database_error)?;
        let active: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM jobs
             WHERE kind = 'storage_migration' AND state IN ('queued', 'running')",
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(database_error)?;
        if active > 0 {
            return Err(AppError::Conflict(
                "已有存储迁移任务正在等待或运行".to_string(),
            ));
        }
        let new_id = uuid::Uuid::now_v7().to_string();
        let failed: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM storage_migration_items
             WHERE job_id = ? AND state = 'failed'",
        )
        .bind(job_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(database_error)?;
        if failed == 0 {
            return Err(AppError::Conflict("该迁移任务没有失败项可重试".to_string()));
        }
        sqlx::query(
            "INSERT INTO jobs(
                id, kind, payload, state, attempts, run_after, created_at, updated_at,
                dedupe_key, max_attempts, progress
             ) VALUES (
                ?, 'storage_migration', ?,
                'queued', 0, ?, ?, ?, 'global', 1, 0
             )",
        )
        .bind(&new_id)
        .bind(
            serde_json::json!({
                "target_storage_id": target_storage_id,
                "cancel_requested": 0
            })
            .to_string(),
        )
        .bind(now)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        sqlx::query(
            "INSERT INTO storage_migration_items(
                job_id, object_kind, object_id, storage_id, storage_key,
                size_bytes, checksum_sha256, state, updated_at
             )
             SELECT ?, object_kind, object_id, storage_id, storage_key,
                    size_bytes, checksum_sha256, 'pending', ?
             FROM storage_migration_items
             WHERE job_id = ? AND state = 'failed'",
        )
        .bind(&new_id)
        .bind(now)
        .bind(job_id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        self.storage_migration_job(&new_id)
            .await?
            .ok_or_else(|| AppError::NotFound("迁移任务不存在".to_string()))
    }

    pub(crate) async fn claim_storage_migration(
        &self,
        now: DateTime<Utc>,
    ) -> Result<Option<StorageMigrationJob>, AppError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(database_error)?;
        sqlx::query(
            "UPDATE jobs
             SET state = 'queued', lease_expires_at = NULL, updated_at = ?
             WHERE kind = 'storage_migration' AND state = 'running'
               AND (lease_expires_at IS NULL OR lease_expires_at <= ?)",
        )
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        let job_id: Option<String> = sqlx::query_scalar(
            "SELECT id FROM jobs
             WHERE kind = 'storage_migration' AND state = 'queued'
               AND COALESCE(json_extract(payload, '$.cancel_requested'), 0) = 0
             ORDER BY created_at, id LIMIT 1",
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?;
        let Some(job_id) = job_id else {
            tx.commit().await.map_err(database_error)?;
            return Ok(None);
        };
        sqlx::query(
            "UPDATE jobs
             SET state = 'running',
                 locked_at = COALESCE(locked_at, ?),
                 lease_expires_at = ?,
                 locked_by = 'storage-migration-worker',
                 updated_at = ?
             WHERE id = ? AND kind = 'storage_migration'",
        )
        .bind(now)
        .bind(now + chrono::Duration::minutes(2))
        .bind(now)
        .bind(&job_id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        self.storage_migration_job(&job_id).await
    }

    pub(crate) async fn next_storage_migration_item(
        &self,
        job_id: &str,
    ) -> Result<Option<StorageMigrationItem>, AppError> {
        let row: Option<(String, String, String, String, i64, Option<String>)> = sqlx::query_as(
            "SELECT object_kind, object_id, storage_id, storage_key,
                        size_bytes, checksum_sha256
                 FROM storage_migration_items
                 WHERE job_id = ? AND state = 'pending'
                 ORDER BY object_kind, object_id LIMIT 1",
        )
        .bind(job_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(row.map(
            |(kind, object_id, storage_id, storage_key, size_bytes, checksum_sha256)| {
                StorageMigrationItem {
                    job_id: job_id.to_string(),
                    object_kind: match kind.as_str() {
                        "derivative" => rdrive_application::StorageObjectKind::Derivative,
                        "avatar" => rdrive_application::StorageObjectKind::Avatar,
                        _ => rdrive_application::StorageObjectKind::Blob,
                    },
                    object_id,
                    storage_id,
                    storage_key,
                    size_bytes,
                    checksum_sha256,
                }
            },
        ))
    }

    pub(crate) async fn finish_storage_migration_item(
        &self,
        job_id: &str,
        item: &StorageMigrationItem,
        state: &str,
        message: Option<&str>,
        _migrated_bytes: i64,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let changed = sqlx::query(
            "UPDATE storage_migration_items
             SET state = ?, message = ?, updated_at = ?
             WHERE job_id = ? AND object_kind = ? AND object_id = ? AND state = 'pending'",
        )
        .bind(state)
        .bind(message)
        .bind(now)
        .bind(job_id)
        .bind(item.object_kind.as_str())
        .bind(&item.object_id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?
        .rows_affected();
        if changed == 1 {
            sqlx::query(
                "UPDATE jobs
                 SET progress = CASE
                         WHEN (
                             SELECT COUNT(*) FROM storage_migration_items
                             WHERE job_id = jobs.id
                         ) = 0 THEN 100
                         ELSE (
                             SELECT COUNT(*) * 100 / (
                                 SELECT COUNT(*) FROM storage_migration_items
                                 WHERE job_id = jobs.id
                             )
                             FROM storage_migration_items
                             WHERE job_id = jobs.id AND state <> 'pending'
                         )
                     END,
                     lease_expires_at = ?, updated_at = ?
                 WHERE id = ? AND kind = 'storage_migration'",
            )
            .bind(now + chrono::Duration::minutes(2))
            .bind(now)
            .bind(job_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        }
        tx.commit().await.map_err(database_error)?;
        Ok(())
    }

    pub(crate) async fn storage_migration_cancel_requested(
        &self,
        job_id: &str,
    ) -> Result<bool, AppError> {
        let requested: Option<i64> = sqlx::query_scalar(
            "SELECT COALESCE(json_extract(payload, '$.cancel_requested'), 0)
             FROM jobs WHERE id = ? AND kind = 'storage_migration'",
        )
        .bind(job_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(requested.unwrap_or(0) != 0)
    }

    pub(crate) async fn finish_storage_migration(
        &self,
        job_id: &str,
        state: &str,
        last_error: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        sqlx::query(
            "UPDATE jobs
             SET state = ?, last_error = ?, finished_at = ?, updated_at = ?,
                 lease_token = NULL, lease_expires_at = NULL, locked_by = NULL
             WHERE id = ? AND kind = 'storage_migration'",
        )
        .bind(state)
        .bind(last_error)
        .bind(now)
        .bind(now)
        .bind(job_id)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(())
    }

    async fn storage_migration_job(
        &self,
        job_id: &str,
    ) -> Result<Option<StorageMigrationJob>, AppError> {
        let row = sqlx::query(
            "SELECT
                 j.id,
                 COALESCE(json_extract(j.payload, '$.target_storage_id'), '')
                     AS target_storage_id,
                 j.state,
                 COUNT(i.object_id) AS total_objects,
                 COALESCE(SUM(CASE WHEN i.state <> 'pending' THEN 1 ELSE 0 END), 0)
                     AS processed_objects,
                 COALESCE(SUM(CASE WHEN i.state = 'migrated' THEN 1 ELSE 0 END), 0)
                     AS migrated_objects,
                 COALESCE(SUM(CASE WHEN i.state = 'migrated' THEN i.size_bytes ELSE 0 END), 0)
                     AS migrated_bytes,
                 COALESCE(SUM(CASE WHEN i.state = 'skipped' THEN 1 ELSE 0 END), 0)
                     AS skipped_objects,
                 COALESCE(SUM(CASE WHEN i.state = 'failed' THEN 1 ELSE 0 END), 0)
                     AS failed_objects,
                 COALESCE(json_extract(j.payload, '$.cancel_requested'), 0)
                     AS cancel_requested,
                 j.last_error,
                 j.created_at,
                 j.locked_at AS started_at,
                 j.finished_at,
                 j.updated_at
             FROM jobs j
             LEFT JOIN storage_migration_items i ON i.job_id = j.id
             WHERE j.id = ? AND j.kind = 'storage_migration'
             GROUP BY j.id",
        )
        .bind(job_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let failures: Vec<(String, String, String, String, String)> = sqlx::query_as(
            "SELECT object_kind, object_id, storage_id, storage_key, message
             FROM storage_migration_items
             WHERE job_id = ? AND state = 'failed'
             ORDER BY object_kind, object_id LIMIT 500",
        )
        .bind(job_id)
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(Some(StorageMigrationJob {
            id: row.get("id"),
            target_storage_id: row.get("target_storage_id"),
            state: row.get("state"),
            total_objects: row.get("total_objects"),
            processed_objects: row.get("processed_objects"),
            migrated_objects: row.get("migrated_objects"),
            migrated_bytes: row.get("migrated_bytes"),
            skipped_objects: row.get("skipped_objects"),
            failed_objects: row.get("failed_objects"),
            cancel_requested: row.get::<i64, _>("cancel_requested") != 0,
            last_error: row.get("last_error"),
            created_at: row.get("created_at"),
            started_at: row.get("started_at"),
            finished_at: row.get("finished_at"),
            updated_at: row.get("updated_at"),
            failures: failures
                .into_iter()
                .map(
                    |(kind, object_id, storage_id, storage_key, message)| StorageIssue {
                        kind: "migration_failed".to_string(),
                        object_kind: Some(match kind.as_str() {
                            "derivative" => rdrive_application::StorageObjectKind::Derivative,
                            "avatar" => rdrive_application::StorageObjectKind::Avatar,
                            _ => rdrive_application::StorageObjectKind::Blob,
                        }),
                        object_id: Some(object_id),
                        storage_id: Some(storage_id),
                        storage_key: Some(storage_key),
                        message,
                    },
                )
                .collect(),
        }))
    }

    pub(crate) async fn storage_usage(
        &self,
        now: DateTime<Utc>,
    ) -> Result<StorageUsageView, AppError> {
        let mut backends: BTreeMap<String, BTreeMap<String, (i64, i64)>> = BTreeMap::new();

        let blob_rows: Vec<(String, String, i64, i64)> = sqlx::query_as(
            "SELECT storage_id, category, SUM(size_bytes), COUNT(*)
             FROM (
                 SELECT b.storage_id, b.size_bytes,
                        CASE
                            WHEN b.state = 'deleting' THEN 'reclaimable'
                            WHEN b.state = 'derivative' THEN 'reclaimable'
                            WHEN EXISTS (
                                SELECT 1
                                FROM nodes n
                                JOIN node_versions v ON v.id = n.current_version_id
                                WHERE v.blob_id = b.id AND n.in_trash = 0
                            ) THEN 'current_content'
                            WHEN EXISTS (
                                SELECT 1
                                FROM node_versions v
                                JOIN nodes n ON n.id = v.node_id
                                WHERE v.blob_id = b.id AND n.in_trash = 0
                            ) THEN 'historical_versions'
                            WHEN EXISTS (
                                SELECT 1
                                FROM node_versions v
                                JOIN nodes n ON n.id = v.node_id
                                WHERE v.blob_id = b.id AND n.in_trash = 1
                            ) THEN 'trash'
                            WHEN b.ref_count = 0 THEN 'reclaimable'
                            ELSE 'other'
                        END AS category
                 FROM blobs b
                 WHERE b.state <> 'derivative'
                    OR NOT EXISTS (
                        SELECT 1 FROM media_derivatives d
                        WHERE d.storage_id = b.storage_id
                          AND d.storage_key = b.storage_key
                    )
             )
             GROUP BY storage_id, category",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        for (storage_id, category, bytes, objects) in blob_rows {
            add_usage(&mut backends, &storage_id, &category, bytes, objects);
        }

        let derivative_rows: Vec<(String, i64, i64)> = sqlx::query_as(
            "SELECT storage_id, COALESCE(SUM(size_bytes), 0), COUNT(*)
             FROM media_derivatives
             GROUP BY storage_id",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        for (storage_id, bytes, objects) in derivative_rows {
            add_usage(&mut backends, &storage_id, "derivatives", bytes, objects);
        }

        let avatar_rows: Vec<(String, i64, i64)> = sqlx::query_as(
            "SELECT storage_id, COALESCE(SUM(size_bytes), 0), COUNT(*)
             FROM user_avatars
             GROUP BY storage_id",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        for (storage_id, bytes, objects) in avatar_rows {
            add_usage(&mut backends, &storage_id, "avatars", bytes, objects);
        }

        let staging: (i64, i64) = sqlx::query_as(
            "SELECT COALESCE(SUM(p.size_bytes), 0), COUNT(*)
             FROM upload_parts p
             JOIN upload_sessions s ON s.id = p.session_id
             WHERE s.state = 'initialized'",
        )
        .fetch_one(&self.pool)
        .await
        .map_err(database_error)?;
        if staging.1 > 0 {
            add_usage(
                &mut backends,
                rdrive_domain::LOCAL_STORAGE_ID,
                "upload_staging",
                staging.0,
                staging.1,
            );
        }

        let migration_copies: Vec<(String, i64, i64)> = sqlx::query_as(
            "SELECT storage_id, COALESCE(SUM(size_bytes), 0), COUNT(*)
             FROM storage_gc_queue
             GROUP BY storage_id",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        for (storage_id, bytes, objects) in migration_copies {
            add_usage(
                &mut backends,
                &storage_id,
                "migration_copies",
                bytes,
                objects,
            );
        }

        let mut total_bytes = 0;
        let mut total_objects = 0;
        let backend_views = backends
            .into_iter()
            .map(|(storage_id, categories)| {
                let bytes = categories.values().map(|(bytes, _)| *bytes).sum();
                let objects = categories.values().map(|(_, objects)| *objects).sum();
                total_bytes += bytes;
                total_objects += objects;
                StorageUsageBackend {
                    storage_id,
                    bytes,
                    objects,
                    categories: categories
                        .into_iter()
                        .map(|(category, (bytes, objects))| StorageUsageCategory {
                            category,
                            bytes,
                            objects,
                        })
                        .collect(),
                }
            })
            .collect();

        Ok(StorageUsageView {
            generated_at: now,
            total_bytes,
            total_objects,
            backends: backend_views,
        })
    }

    pub(crate) async fn switch_storage_object(
        &self,
        object: &StorageObjectRecord,
        target: &BlobLocator,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let changed = match object.kind {
            rdrive_application::StorageObjectKind::Blob => sqlx::query(
                "UPDATE blobs
                 SET storage_id = ?, storage_key = ?
                 WHERE id = ? AND storage_id = ? AND storage_key = ?",
            )
            .bind(&target.storage_id)
            .bind(&target.key)
            .bind(&object.id)
            .bind(&object.storage_id)
            .bind(&object.storage_key)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?
            .rows_affected(),
            rdrive_application::StorageObjectKind::Derivative => {
                let changed = sqlx::query(
                    "UPDATE media_derivatives
                     SET storage_id = ?, storage_key = ?, updated_at = ?
                     WHERE id = ? AND storage_id = ? AND storage_key = ?",
                )
                .bind(&target.storage_id)
                .bind(&target.key)
                .bind(now)
                .bind(&object.id)
                .bind(&object.storage_id)
                .bind(&object.storage_key)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?
                .rows_affected();
                if changed == 1 {
                    sqlx::query(
                        "UPDATE blobs
                         SET storage_id = ?, storage_key = ?
                         WHERE storage_id = ? AND storage_key = ? AND state = 'derivative'",
                    )
                    .bind(&target.storage_id)
                    .bind(&target.key)
                    .bind(&object.storage_id)
                    .bind(&object.storage_key)
                    .execute(&mut *tx)
                    .await
                    .map_err(database_error)?;
                }
                changed
            }
            rdrive_application::StorageObjectKind::Avatar => sqlx::query(
                "UPDATE users
                 SET avatar_storage_id = ?, avatar_key = ?, avatar_updated_at = ?
                 WHERE id = ? AND avatar_storage_id = ? AND avatar_key = ?",
            )
            .bind(&target.storage_id)
            .bind(&target.key)
            .bind(now)
            .bind(&object.id)
            .bind(&object.storage_id)
            .bind(&object.storage_key)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?
            .rows_affected(),
        };
        if changed != 1 {
            tx.rollback().await.map_err(database_error)?;
            return Ok(false);
        }
        sqlx::query(
            "INSERT INTO storage_gc_queue(
                storage_id, storage_key, size_bytes, available_at, created_at
             ) VALUES (?, ?, ?, ?, ?)
             ON CONFLICT(storage_id, storage_key) DO UPDATE SET
                size_bytes = excluded.size_bytes,
                available_at = excluded.available_at",
        )
        .bind(&object.storage_id)
        .bind(&object.storage_key)
        .bind(object.size_bytes)
        .bind(now + chrono::Duration::hours(24))
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok(true)
    }

    pub(crate) async fn confirm_storage_gc(
        &self,
        locators: &[BlobLocator],
    ) -> Result<u64, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let mut removed = 0;
        for locator in locators {
            removed += sqlx::query(
                "DELETE FROM storage_gc_queue WHERE storage_id = ? AND storage_key = ?",
            )
            .bind(&locator.storage_id)
            .bind(&locator.key)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?
            .rows_affected();
        }
        tx.commit().await.map_err(database_error)?;
        Ok(removed)
    }

    pub(crate) async fn backup_database(
        &self,
        destination: PathBuf,
        _now: DateTime<Utc>,
    ) -> Result<DatabaseBackupSnapshot, AppError> {
        let source = self.path.clone();
        let runtime = tokio::runtime::Handle::current();
        tokio::task::spawn_blocking(move || {
            runtime.block_on(async move {
                crate::schema::backup(&source, &destination).await?;
                let options = SqliteConnectOptions::new()
                    .filename(&destination)
                    .create_if_missing(false)
                    .read_only(true)
                    .busy_timeout(Duration::from_secs(8));
                let pool = SqlitePoolOptions::new()
                    .max_connections(1)
                    .connect_with(options)
                    .await
                    .map_err(database_error)?;
                let result = async {
                    let mut objects = load_storage_objects(&pool).await?;
                    objects.retain(|object| {
                        object.kind != rdrive_application::StorageObjectKind::Derivative
                    });
                    let instance_id: Option<String> = sqlx::query_scalar(
                        "SELECT value FROM app_settings WHERE key = 'instance_id'",
                    )
                    .fetch_optional(&pool)
                    .await
                    .map_err(database_error)?;
                    let (excluded_rebuildable_objects, excluded_rebuildable_bytes): (i64, i64) =
                        sqlx::query_as(
                            "SELECT COUNT(*), COALESCE(SUM(size_bytes), 0) FROM media_derivatives",
                        )
                        .fetch_one(&pool)
                        .await
                        .map_err(database_error)?;
                    Ok(DatabaseBackupSnapshot {
                        objects,
                        instance_id,
                        excluded_rebuildable_objects,
                        excluded_rebuildable_bytes,
                    })
                }
                .await;
                pool.close().await;
                result
            })
        })
        .await
        .map_err(|error| AppError::Internal(format!("数据库备份任务异常终止: {error}")))?
    }

    pub(crate) async fn backup_settings(&self) -> Result<BackupSettings, AppError> {
        let value: Option<String> =
            sqlx::query_scalar("SELECT value FROM app_settings WHERE key = 'backup_settings'")
                .fetch_optional(&self.pool)
                .await
                .map_err(database_error)?;
        value
            .map(|value| serde_json::from_str(&value))
            .transpose()
            .map(Option::unwrap_or_default)
            .map_err(|error| AppError::Internal(format!("解析备份设置失败: {error}")))
    }

    pub(crate) async fn save_backup_settings(
        &self,
        settings: &BackupSettings,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let value = serde_json::to_string(settings)
            .map_err(|error| AppError::Internal(format!("序列化备份设置失败: {error}")))?;
        sqlx::query(
            "INSERT INTO schema_meta(key, value, updated_at)
             VALUES ('setting/backup_settings', ?, ?)
             ON CONFLICT(key) DO UPDATE SET
                value = excluded.value,
                updated_at = excluded.updated_at",
        )
        .bind(value)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(())
    }

    pub(crate) async fn backup_runtime_state(&self) -> Result<BackupRuntimeState, AppError> {
        let value: Option<String> =
            sqlx::query_scalar("SELECT value FROM app_settings WHERE key = 'backup_state'")
                .fetch_optional(&self.pool)
                .await
                .map_err(database_error)?;
        value
            .map(|value| serde_json::from_str(&value))
            .transpose()
            .map(Option::unwrap_or_default)
            .map_err(|error| AppError::Internal(format!("解析备份状态失败: {error}")))
    }

    pub(crate) async fn save_backup_runtime_state(
        &self,
        state: &BackupRuntimeState,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let value = serde_json::to_string(state)
            .map_err(|error| AppError::Internal(format!("序列化备份状态失败: {error}")))?;
        sqlx::query(
            "INSERT INTO schema_meta(key, value, updated_at)
             VALUES ('setting/backup_state', ?, ?)
             ON CONFLICT(key) DO UPDATE SET
                value = excluded.value,
                updated_at = excluded.updated_at",
        )
        .bind(value)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(())
    }

    pub(crate) async fn rebuild_media_derivatives(
        &self,
        now: DateTime<Utc>,
    ) -> Result<MediaRebuildReport, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        sqlx::query(
            "UPDATE blobs
             SET ref_count = 0, state = 'deleting'
             WHERE state = 'derivative'
               AND EXISTS (
                   SELECT 1 FROM media_derivatives d
                   WHERE d.storage_id = blobs.storage_id
                     AND d.storage_key = blobs.storage_key
               )",
        )
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        let removed_derivatives = sqlx::query("DELETE FROM media_derivatives")
            .execute(&mut *tx)
            .await
            .map_err(database_error)?
            .rows_affected() as i64;
        let queued_assets = sqlx::query(
            "UPDATE media_assets
             SET processing_status = 'pending', processing_error = NULL,
                 processing_attempts = 0, updated_at = ?
             WHERE processing_status <> 'processing'
               AND EXISTS (
                   SELECT 1 FROM nodes n
                   WHERE n.file_id = media_assets.file_id
                     AND n.owner_id = media_assets.owner_id
                     AND n.space = 'default'
                     AND n.in_trash = 0
                     AND n.kind = 'file'
               )",
        )
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?
        .rows_affected() as i64;
        super::enqueue_pending_media_jobs(&mut tx, now).await?;
        tx.commit().await.map_err(database_error)?;
        Ok(MediaRebuildReport {
            queued_assets,
            removed_derivatives,
        })
    }
}

fn add_usage(
    backends: &mut BTreeMap<String, BTreeMap<String, (i64, i64)>>,
    storage_id: &str,
    category: &str,
    bytes: i64,
    objects: i64,
) {
    let entry = backends
        .entry(storage_id.to_string())
        .or_default()
        .entry(category.to_string())
        .or_default();
    entry.0 += bytes;
    entry.1 += objects;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn derivative_migration_updates_derivative_blob_tracking() {
        let directory = tempfile::tempdir().unwrap();
        let store = SqliteStore::connect(directory.path().join("rdrive.db"))
            .await
            .unwrap();
        let now = Utc::now();
        sqlx::query(
            "INSERT INTO users(
                id, username, password_hash, quota_bytes, used_bytes, reserved_bytes, created_at
             ) VALUES ('owner', 'owner', 'hash', 1000, 0, 0, ?)",
        )
        .bind(now)
        .execute(store.pool())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO blobs(
                id, storage_key, size_bytes, checksum_sha256, ref_count, created_at,
                owner_id, state
             ) VALUES ('content', 'content.bin', 1, 'content-checksum', 1, ?, 'owner', 'active')",
        )
        .bind(now)
        .execute(store.pool())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO files(
                id, owner_id, blob_id, size_bytes, name, created_at, updated_at
             ) VALUES ('file', 'owner', 'content', 1, 'content.bin', ?, ?)",
        )
        .bind(now)
        .bind(now)
        .execute(store.pool())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO media_assets(
                id, owner_id, file_id, asset_kind, created_at
             ) VALUES ('asset', 'owner', 'file', 'image', ?)",
        )
        .bind(now)
        .execute(store.pool())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO media_derivatives(
                id, owner_id, asset_id, profile, storage_id, storage_key, mime_type,
                size_bytes, status, created_at, updated_at
             ) VALUES (
                'derivative', 'owner', 'asset', 'thumbnail', 'local',
                'derivatives/old.webp', 'image/webp', 4, 'ready', ?, ?
             )",
        )
        .bind(now)
        .bind(now)
        .execute(store.pool())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO blobs(
                id, storage_key, size_bytes, checksum_sha256, ref_count, state,
                created_at, owner_id, storage_id
             ) VALUES (
                'derivative-blob', 'derivatives/old.webp', 4, 'derivative-checksum',
                1, 'derivative', ?, 'owner', 'local'
             )",
        )
        .bind(now)
        .execute(store.pool())
        .await
        .unwrap();

        let object = StorageObjectRecord {
            kind: rdrive_application::StorageObjectKind::Derivative,
            id: "derivative".to_string(),
            storage_id: "local".to_string(),
            storage_key: "derivatives/old.webp".to_string(),
            size_bytes: 4,
            checksum_sha256: Some("derivative-checksum".to_string()),
        };
        let target = BlobLocator::new("s3", "migrated/derivative.webp");
        assert!(
            store
                .switch_storage_object(&object, &target, now)
                .await
                .unwrap()
        );

        let derivative_locator: (String, String) = sqlx::query_as(
            "SELECT storage_id, storage_key FROM media_derivatives WHERE id = 'derivative'",
        )
        .fetch_one(store.pool())
        .await
        .unwrap();
        let blob_locator: (String, String) = sqlx::query_as(
            "SELECT storage_id, storage_key FROM blobs WHERE id = 'derivative-blob'",
        )
        .fetch_one(store.pool())
        .await
        .unwrap();
        assert_eq!(derivative_locator, ("s3".to_string(), target.key.clone()));
        assert_eq!(blob_locator, derivative_locator);
        let quarantined: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM storage_gc_queue
             WHERE storage_id = 'local' AND storage_key = 'derivatives/old.webp'",
        )
        .fetch_one(store.pool())
        .await
        .unwrap();
        assert_eq!(quarantined, 1);

        let stale = StorageObjectRecord {
            storage_key: "derivatives/stale.webp".to_string(),
            ..object
        };
        assert!(
            !store
                .switch_storage_object(&stale, &target, now)
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn backup_pins_prevent_zero_reference_objects_from_being_reclaimed() {
        let directory = tempfile::tempdir().unwrap();
        let store = SqliteStore::connect(directory.path().join("rdrive.db"))
            .await
            .unwrap();
        let now = Utc::now();
        let old = now - chrono::Duration::days(2);
        sqlx::query(
            "INSERT INTO blobs(
                id, storage_key, size_bytes, checksum_sha256, ref_count, state,
                created_at, storage_id
             ) VALUES (
                'pinned', 'pinned.bin', 4, 'pinned-checksum', 0, 'active', ?, 'local'
             )",
        )
        .bind(old)
        .execute(store.pool())
        .await
        .unwrap();
        let object = StorageObjectRecord {
            kind: rdrive_application::StorageObjectKind::Blob,
            id: "pinned".to_string(),
            storage_id: "local".to_string(),
            storage_key: "pinned.bin".to_string(),
            size_bytes: 4,
            checksum_sha256: Some("pinned-checksum".to_string()),
        };
        store
            .pin_backup_objects("backup", &[object], now + chrono::Duration::hours(1), now)
            .await
            .unwrap();
        let report = store.cleanup(now, 7).await.unwrap();
        assert!(
            report
                .orphan_object_keys
                .iter()
                .all(|locator| locator.key != "pinned.bin")
        );
        store.release_backup_pins("backup").await.unwrap();
        let report = store.cleanup(now, 7).await.unwrap();
        assert!(
            report
                .orphan_object_keys
                .iter()
                .any(|locator| locator.key == "pinned.bin")
        );
    }
}
