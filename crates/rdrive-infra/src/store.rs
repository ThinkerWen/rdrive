use std::{collections::HashSet, path::Path, str::FromStr, time::Duration};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use rdrive_application::{
    ApiTokenRecord, AssetReference, AssetReferences, AssetTrash, ClaimedJob, CleanupReport,
    CompletedMediaProcessing, DeviceAssetInput, DeviceAssetStatus, DriveStore, JobRecord,
    MediaJobFailure, MediaProcessingJob, NewBlob, NewImagePublication, NewJob, ServerEvent,
    SnapshotPage, StorageSettings, StoredDerivative, StoredImagePublication, StoredImagebedRequest,
    StoredStorageSettings, StoredUserAvatar, SyncApplyResult, SyncMutation, UploadCheck,
    UploadFinalizeResult,
};
use rdrive_domain::{
    AccessLink, AppError, Blob, BlobLocator, Collection, Device, FileInfo, MediaAsset,
    MediaDuplicateItem, MediaMetadata, MediaMetadataView, MediaSearchFilter, Node, NodeKind,
    NodeSpace, SyncChange, SyncProfile, UploadConflictPolicy, UploadPart, UploadSession, User,
    clean_name, media_kind, name_key,
};
use sha2::Digest;
use sqlx::{
    QueryBuilder, Row, Sqlite, SqlitePool, Transaction,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
};

pub struct SqliteStore {
    pool: SqlitePool,
}

impl SqliteStore {
    pub async fn connect(path: impl AsRef<Path>) -> Result<Self, AppError> {
        if let Some(parent) = path.as_ref().parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .map_err(|error| AppError::Internal(format!("创建数据目录失败: {error}")))?;
        }
        let options = SqliteConnectOptions::from_str(&format!(
            "sqlite://{}",
            path.as_ref().to_string_lossy()
        ))
        .map_err(database_error)?
        .create_if_missing(true)
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .busy_timeout(Duration::from_secs(8));
        let pool = SqlitePoolOptions::new()
            .max_connections(8)
            .connect_with(options)
            .await
            .map_err(database_error)?;
        crate::schema::upgrade(&pool, path.as_ref()).await?;
        Ok(Self { pool })
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }
}

fn retry_delay(attempt: i64) -> chrono::Duration {
    let exponent = (attempt.saturating_sub(1)).clamp(0, 12) as u32;
    let seconds = (30_i64.saturating_mul(1_i64 << exponent)).min(3600);
    chrono::Duration::seconds(seconds)
}

async fn claim_job_rows(
    tx: &mut Transaction<'_, Sqlite>,
    kind: &str,
    worker_id: &str,
    limit: i64,
    lease_seconds: i64,
    now: DateTime<Utc>,
) -> Result<Vec<ClaimedJob>, AppError> {
    let rows = sqlx::query(
        "SELECT id FROM jobs
         WHERE kind = ?
           AND (
               (state IN ('queued', 'retry_wait') AND run_after <= ?)
               OR (state = 'running' AND lease_expires_at IS NOT NULL AND lease_expires_at <= ?)
           )
         ORDER BY run_after, created_at, id
         LIMIT ?",
    )
    .bind(kind)
    .bind(now)
    .bind(now)
    .bind(limit.clamp(1, 64))
    .fetch_all(&mut **tx)
    .await
    .map_err(database_error)?;
    let mut claimed = Vec::with_capacity(rows.len());
    for row in rows {
        let id: String = row.get("id");
        let state: (String, i64, i64, String, Option<String>) = sqlx::query_as(
            "SELECT state, attempts, max_attempts, payload, input_version FROM jobs WHERE id = ?",
        )
        .bind(&id)
        .fetch_one(&mut **tx)
        .await
        .map_err(database_error)?;
        let (state, attempts, max_attempts, payload, input_version) = state;
        if attempts >= max_attempts {
            sqlx::query(
                "UPDATE jobs
                 SET state = 'failed', finished_at = ?, updated_at = ?,
                     lease_token = NULL, lease_expires_at = NULL, locked_by = NULL,
                     last_error = COALESCE(last_error, '任务租约过期且已达到最大尝试次数')
                 WHERE id = ? AND state = ?",
            )
            .bind(now)
            .bind(now)
            .bind(&id)
            .bind(&state)
            .execute(&mut **tx)
            .await
            .map_err(database_error)?;
            continue;
        }
        let attempt = attempts + 1;
        let lease_token = uuid::Uuid::now_v7().to_string();
        let lease_expires_at = now + chrono::Duration::seconds(lease_seconds.clamp(5, 3600));
        let updated = sqlx::query(
            "UPDATE jobs
             SET state = 'running', attempts = ?, lease_token = ?, lease_expires_at = ?,
                 locked_at = ?, locked_by = ?, updated_at = ?
             WHERE id = ? AND state = ?",
        )
        .bind(attempt)
        .bind(&lease_token)
        .bind(lease_expires_at)
        .bind(now)
        .bind(worker_id)
        .bind(now)
        .bind(&id)
        .bind(&state)
        .execute(&mut **tx)
        .await
        .map_err(database_error)?
        .rows_affected();
        if updated == 1 {
            claimed.push(ClaimedJob {
                id,
                kind: kind.to_string(),
                payload,
                lease_token,
                attempt,
                max_attempts,
                input_version,
            });
        }
    }
    Ok(claimed)
}

async fn enqueue_pending_media_jobs(
    tx: &mut Transaction<'_, Sqlite>,
    now: DateTime<Utc>,
) -> Result<(), AppError> {
    sqlx::query(
        "INSERT OR IGNORE INTO jobs(
            id, kind, payload, state, attempts, run_after, created_at, updated_at,
            dedupe_key, progress, max_attempts
         )
         SELECT 'media-' || lower(hex(randomblob(16))),
                'media_process',
                json_object('asset_id', m.id),
                'queued',
                0,
                ?,
                ?,
                ?,
                'media:' || m.id,
                0,
                5
         FROM media_assets m
         WHERE m.processing_status = 'pending'
           AND NOT EXISTS (
               SELECT 1 FROM jobs j
               WHERE j.kind = 'media_process'
                 AND j.dedupe_key = 'media:' || m.id
                 AND j.state IN ('queued', 'running', 'retry_wait')
           )",
    )
    .bind(now)
    .bind(now)
    .bind(now)
    .execute(&mut **tx)
    .await
    .map_err(database_error)?;
    Ok(())
}

mod media_query;

#[async_trait]
impl DriveStore for SqliteStore {
    async fn site_overrides(&self) -> Result<rdrive_application::SiteOverrides, AppError> {
        let value: Option<String> =
            sqlx::query_scalar("SELECT value FROM app_settings WHERE key = 'site'")
                .fetch_optional(&self.pool)
                .await
                .map_err(database_error)?;
        value
            .map(|raw| serde_json::from_str(&raw))
            .transpose()
            .map(Option::unwrap_or_default)
            .map_err(|error| AppError::Internal(format!("解析站点设置失败: {error}")))
    }

    async fn patch_site_overrides(
        &self,
        settings: serde_json::Value,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        sqlx::query("INSERT INTO app_settings(key, value, updated_at) VALUES ('site', ?, ?)
            ON CONFLICT(key) DO UPDATE SET value = json_patch(app_settings.value, excluded.value), updated_at = excluded.updated_at")
            .bind(settings.to_string()).bind(now).execute(&self.pool).await.map_err(database_error)?;
        Ok(())
    }

    async fn has_users(&self) -> Result<bool, AppError> {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
            .fetch_one(&self.pool)
            .await
            .map_err(database_error)?;
        Ok(count > 0)
    }

    async fn storage_settings(&self) -> Result<Option<StoredStorageSettings>, AppError> {
        let row = sqlx::query("SELECT value, updated_at FROM app_settings WHERE key = 'storage'")
            .fetch_optional(&self.pool)
            .await
            .map_err(database_error)?;
        row.map(|row| {
            let value: String = row.try_get("value").map_err(database_error)?;
            let settings = serde_json::from_str::<StorageSettings>(&value)
                .map_err(|error| AppError::Internal(format!("解析存储配置失败: {error}")))?;
            let updated_at: DateTime<Utc> = row.try_get("updated_at").map_err(database_error)?;
            Ok(StoredStorageSettings {
                settings,
                updated_at,
            })
        })
        .transpose()
    }

    async fn save_storage_settings(
        &self,
        settings: &StorageSettings,
        now: DateTime<Utc>,
    ) -> Result<StoredStorageSettings, AppError> {
        let value = serde_json::to_string(settings)
            .map_err(|error| AppError::Internal(format!("序列化存储配置失败: {error}")))?;
        sqlx::query(
            "INSERT INTO app_settings(key, value, updated_at)
             VALUES ('storage', ?, ?)
             ON CONFLICT(key) DO UPDATE SET
                 value = excluded.value,
                 updated_at = excluded.updated_at",
        )
        .bind(&value)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(StoredStorageSettings {
            settings: settings.clone(),
            updated_at: now,
        })
    }

    async fn storage_has_objects(&self, storage_id: &str) -> Result<bool, AppError> {
        let exists: i64 = sqlx::query_scalar(
            "SELECT CASE
                 WHEN EXISTS (SELECT 1 FROM blobs WHERE storage_id = ?)
                   OR EXISTS (SELECT 1 FROM media_derivatives WHERE storage_id = ?)
                   OR EXISTS (SELECT 1 FROM user_avatars WHERE storage_id = ?)
                 THEN 1 ELSE 0 END",
        )
        .bind(storage_id)
        .bind(storage_id)
        .bind(storage_id)
        .fetch_one(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(exists > 0)
    }

    async fn imagebed_enabled(&self) -> Result<bool, AppError> {
        let value: Option<String> =
            sqlx::query_scalar("SELECT value FROM app_settings WHERE key = 'imagebed'")
                .fetch_optional(&self.pool)
                .await
                .map_err(database_error)?;
        let Some(value) = value else {
            return Ok(false);
        };
        let value = serde_json::from_str::<serde_json::Value>(&value)
            .map_err(|error| AppError::Internal(format!("解析图床设置失败: {error}")))?;
        Ok(value
            .get("enabled")
            .and_then(serde_json::Value::as_bool)
            .or_else(|| value.as_bool())
            .unwrap_or(false))
    }

    async fn save_imagebed_enabled(
        &self,
        enabled: bool,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let value = serde_json::json!({ "enabled": enabled }).to_string();
        sqlx::query(
            "INSERT INTO app_settings(key, value, updated_at)
             VALUES ('imagebed', ?, ?)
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

    async fn instance_id(&self) -> Result<Option<String>, AppError> {
        sqlx::query_scalar("SELECT value FROM app_settings WHERE key = 'instance_id'")
            .fetch_optional(&self.pool)
            .await
            .map_err(database_error)
    }

    async fn save_instance_id(
        &self,
        instance_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        sqlx::query(
            "INSERT INTO app_settings(key, value, updated_at)
             VALUES ('instance_id', ?, ?)
             ON CONFLICT(key) DO NOTHING",
        )
        .bind(instance_id)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(())
    }

    async fn create_initial_user(&self, user: &User) -> Result<User, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
            .fetch_one(&mut *tx)
            .await
            .map_err(database_error)?;
        if count > 0 {
            return Err(AppError::Conflict("系统已经初始化".to_string()));
        }
        sqlx::query(
            "INSERT INTO users(id, username, password_hash, quota_bytes, used_bytes, reserved_bytes, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&user.id)
        .bind(&user.username)
        .bind(&user.password_hash)
        .bind(user.quota_bytes)
        .bind(user.used_bytes)
        .bind(user.reserved_bytes)
        .bind(user.created_at)
        .execute(&mut *tx)
        .await
        .map_err(|error| map_write_error(error, "用户名已存在"))?;
        sqlx::query(
            "INSERT INTO sync_sequences(owner_id, current_seq, min_retained_seq) VALUES (?, 0, 0)",
        )
        .bind(&user.id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok(user.clone())
    }

    async fn user_by_username(&self, username: &str) -> Result<Option<User>, AppError> {
        let row = sqlx::query(
            "SELECT u.*,
                    (SELECT a.updated_at FROM user_avatars a WHERE a.owner_id = u.id)
                        AS avatar_updated_at
             FROM users u
             WHERE u.username = ?",
        )
        .bind(username)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        row.as_ref()
            .map(row_to_user)
            .transpose()
            .map_err(database_error)
    }

    async fn user_by_id(&self, user_id: &str) -> Result<Option<User>, AppError> {
        let row = sqlx::query(
            "SELECT u.*,
                    (SELECT a.updated_at FROM user_avatars a WHERE a.owner_id = u.id)
                        AS avatar_updated_at
             FROM users u
             WHERE u.id = ?",
        )
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        row.as_ref()
            .map(row_to_user)
            .transpose()
            .map_err(database_error)
    }

    async fn user_avatar(&self, owner_id: &str) -> Result<Option<StoredUserAvatar>, AppError> {
        let row = sqlx::query(
            "SELECT owner_id, storage_id, storage_key, mime_type, size_bytes, updated_at
             FROM user_avatars
             WHERE owner_id = ?",
        )
        .bind(owner_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        row.as_ref()
            .map(row_to_user_avatar)
            .transpose()
            .map_err(database_error)
    }

    async fn replace_user_avatar(
        &self,
        avatar: &StoredUserAvatar,
    ) -> Result<Option<StoredUserAvatar>, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let previous = sqlx::query(
            "SELECT owner_id, storage_id, storage_key, mime_type, size_bytes, updated_at
             FROM user_avatars
             WHERE owner_id = ?",
        )
        .bind(&avatar.owner_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?
        .as_ref()
        .map(row_to_user_avatar)
        .transpose()
        .map_err(database_error)?;
        sqlx::query(
            "INSERT INTO user_avatars(
                 owner_id, storage_id, storage_key, mime_type, size_bytes, updated_at
             ) VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(owner_id) DO UPDATE SET
                 storage_id = excluded.storage_id,
                 storage_key = excluded.storage_key,
                 mime_type = excluded.mime_type,
                 size_bytes = excluded.size_bytes,
                 updated_at = excluded.updated_at",
        )
        .bind(&avatar.owner_id)
        .bind(&avatar.storage_id)
        .bind(&avatar.storage_key)
        .bind(&avatar.mime_type)
        .bind(avatar.size_bytes)
        .bind(avatar.updated_at)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok(previous)
    }

    async fn delete_user_avatar(
        &self,
        owner_id: &str,
    ) -> Result<Option<StoredUserAvatar>, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let previous = sqlx::query(
            "SELECT owner_id, storage_id, storage_key, mime_type, size_bytes, updated_at
             FROM user_avatars
             WHERE owner_id = ?",
        )
        .bind(owner_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?
        .as_ref()
        .map(row_to_user_avatar)
        .transpose()
        .map_err(database_error)?;
        sqlx::query("DELETE FROM user_avatars WHERE owner_id = ?")
            .bind(owner_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok(previous)
    }

    async fn insert_session(
        &self,
        session_id: &str,
        user_id: &str,
        token_hash: &str,
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        sqlx::query(
            "INSERT INTO sessions(id, user_id, token_hash, expires_at, created_at, last_seen_at)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(session_id)
        .bind(user_id)
        .bind(token_hash)
        .bind(expires_at)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(|error| map_write_error(error, "会话冲突"))?;
        Ok(())
    }

    async fn user_by_session(
        &self,
        token_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<User>, AppError> {
        let row = sqlx::query(
            "SELECT u.*,
                    (SELECT a.updated_at FROM user_avatars a WHERE a.owner_id = u.id)
                        AS avatar_updated_at
             FROM sessions s
             JOIN users u ON u.id = s.user_id
             WHERE s.token_hash = ? AND s.expires_at > ?",
        )
        .bind(token_hash)
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        if row.is_some() {
            sqlx::query("UPDATE sessions SET last_seen_at = ? WHERE token_hash = ?")
                .bind(now)
                .bind(token_hash)
                .execute(&self.pool)
                .await
                .map_err(database_error)?;
        }
        row.as_ref()
            .map(row_to_user)
            .transpose()
            .map_err(database_error)
    }

    async fn session_active(
        &self,
        owner_id: &str,
        hash: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM sessions WHERE token_hash=? AND user_id=? AND expires_at>?)",
        )
        .bind(hash)
        .bind(owner_id)
        .bind(now)
        .fetch_one(&self.pool)
        .await
        .map_err(database_error)
    }

    async fn delete_session(&self, token_hash: &str) -> Result<(), AppError> {
        sqlx::query("DELETE FROM sessions WHERE token_hash = ?")
            .bind(token_hash)
            .execute(&self.pool)
            .await
            .map_err(database_error)?;
        Ok(())
    }

    async fn insert_api_token(&self, token: &ApiTokenRecord) -> Result<(), AppError> {
        sqlx::query(
            "INSERT INTO api_tokens(
                id, owner_id, name, purpose, key_id, token_hash, display_prefix,
                display_suffix, scopes, created_at, last_used_at, expires_at, revoked_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&token.id)
        .bind(&token.owner_id)
        .bind(&token.name)
        .bind(&token.purpose)
        .bind(&token.key_id)
        .bind(&token.token_hash)
        .bind(&token.display_prefix)
        .bind(&token.display_suffix)
        .bind(&token.scopes)
        .bind(token.created_at)
        .bind(token.last_used_at)
        .bind(token.expires_at)
        .bind(token.revoked_at)
        .execute(&self.pool)
        .await
        .map_err(|error| map_write_error(error, "访问令牌标识冲突"))?;
        Ok(())
    }

    async fn revoke_api_tokens(
        &self,
        owner_id: &str,
        purpose: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        sqlx::query(
            "UPDATE api_tokens SET revoked_at = ?
             WHERE owner_id = ? AND purpose = ? AND revoked_at IS NULL",
        )
        .bind(now)
        .bind(owner_id)
        .bind(purpose)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(())
    }

    async fn active_api_token(
        &self,
        owner_id: &str,
        purpose: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<ApiTokenRecord>, AppError> {
        let row = sqlx::query(
            "SELECT * FROM api_tokens
             WHERE owner_id = ? AND purpose = ? AND revoked_at IS NULL
               AND (expires_at IS NULL OR expires_at > ?)
             ORDER BY created_at DESC, id DESC
             LIMIT 1",
        )
        .bind(owner_id)
        .bind(purpose)
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        row.as_ref()
            .map(row_to_api_token)
            .transpose()
            .map_err(database_error)
    }

    async fn api_token_by_key_id(&self, key_id: &str) -> Result<Option<ApiTokenRecord>, AppError> {
        let row = sqlx::query("SELECT * FROM api_tokens WHERE key_id = ?")
            .bind(key_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(database_error)?;
        row.as_ref()
            .map(row_to_api_token)
            .transpose()
            .map_err(database_error)
    }

    async fn touch_api_token(&self, token_id: &str, now: DateTime<Utc>) -> Result<(), AppError> {
        let threshold = now - chrono::Duration::minutes(1);
        sqlx::query(
            "UPDATE api_tokens SET last_used_at = ?
             WHERE id = ? AND (last_used_at IS NULL OR last_used_at <= ?)",
        )
        .bind(now)
        .bind(token_id)
        .bind(threshold)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(())
    }

    async fn insert_image_publication(
        &self,
        publication: &NewImagePublication,
    ) -> Result<bool, AppError> {
        let result = sqlx::query(
            "INSERT INTO image_publications(
                id, owner_id, node_id, node_version_id, slug, extension, representation,
                mime_type, size_bytes, checksum_sha256, status, expires_at, revoked_at, created_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'active', ?, NULL, ?)
             ON CONFLICT(slug) DO NOTHING",
        )
        .bind(&publication.id)
        .bind(&publication.owner_id)
        .bind(&publication.node_id)
        .bind(&publication.node_version_id)
        .bind(&publication.slug)
        .bind(&publication.extension)
        .bind(&publication.representation)
        .bind(&publication.mime_type)
        .bind(publication.size_bytes)
        .bind(&publication.checksum_sha256)
        .bind(publication.expires_at)
        .bind(publication.created_at)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(result.rows_affected() == 1)
    }

    async fn image_publication_by_slug(
        &self,
        slug: &str,
        extension: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<StoredImagePublication>, AppError> {
        let _ = now;
        let row = sqlx::query(
            "SELECT p.id, p.owner_id, p.node_id, n.name AS node_name, p.slug, p.extension,
                    p.mime_type, p.size_bytes, p.checksum_sha256, b.storage_id, b.storage_key,
                    p.expires_at, p.status, p.created_at
             FROM image_publications p
             JOIN nodes n ON n.id = p.node_id AND n.owner_id = p.owner_id
             JOIN node_versions v ON v.id = p.node_version_id AND v.node_id = p.node_id
             JOIN blobs b ON b.id = v.blob_id
             WHERE p.slug = ? AND p.extension = ? AND n.in_trash = 0",
        )
        .bind(slug)
        .bind(extension)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        row.as_ref()
            .map(row_to_image_publication)
            .transpose()
            .map_err(database_error)
    }

    async fn image_publication_by_id(
        &self,
        owner_id: &str,
        id: &str,
    ) -> Result<Option<StoredImagePublication>, AppError> {
        let row = sqlx::query(
            "SELECT p.id, p.owner_id, p.node_id, n.name AS node_name, p.slug, p.extension,
                    p.mime_type, p.size_bytes, p.checksum_sha256, b.storage_id, b.storage_key,
                    p.expires_at, p.status, p.created_at
             FROM image_publications p
             JOIN nodes n ON n.id = p.node_id AND n.owner_id = p.owner_id
             JOIN node_versions v ON v.id = p.node_version_id AND v.node_id = p.node_id
             JOIN blobs b ON b.id = v.blob_id
             WHERE p.id = ? AND p.owner_id = ?",
        )
        .bind(id)
        .bind(owner_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        row.as_ref()
            .map(row_to_image_publication)
            .transpose()
            .map_err(database_error)
    }

    async fn list_image_publications(
        &self,
        owner_id: &str,
        now: DateTime<Utc>,
    ) -> Result<Vec<StoredImagePublication>, AppError> {
        let rows = sqlx::query(
            "SELECT p.id, p.owner_id, p.node_id, n.name AS node_name, p.slug, p.extension,
                    p.mime_type, p.size_bytes, p.checksum_sha256, b.storage_id, b.storage_key,
                    p.expires_at, p.status, p.created_at
             FROM image_publications p
             JOIN nodes n ON n.id = p.node_id AND n.owner_id = p.owner_id
             JOIN node_versions v ON v.id = p.node_version_id AND v.node_id = p.node_id
             JOIN blobs b ON b.id = v.blob_id
             WHERE p.owner_id = ?
               AND p.status = 'active'
               AND p.revoked_at IS NULL
               AND n.in_trash = 0
               AND (p.expires_at IS NULL OR p.expires_at > ?)
             ORDER BY p.created_at DESC",
        )
        .bind(owner_id)
        .bind(now)
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        rows.iter()
            .map(row_to_image_publication)
            .collect::<Result<Vec<_>, _>>()
            .map_err(database_error)
    }

    async fn imagebed_request(
        &self,
        owner_id: &str,
        idempotency_key: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<StoredImagebedRequest>, AppError> {
        let row = sqlx::query(
            "SELECT checksum_sha256, response_json
             FROM imagebed_requests
             WHERE owner_id = ? AND idempotency_key = ? AND expires_at > ?",
        )
        .bind(owner_id)
        .bind(idempotency_key)
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        row.map(|row| {
            Ok(StoredImagebedRequest {
                checksum_sha256: row.try_get("checksum_sha256").map_err(database_error)?,
                response_json: row.try_get("response_json").map_err(database_error)?,
            })
        })
        .transpose()
    }

    async fn save_imagebed_request(
        &self,
        owner_id: &str,
        idempotency_key: &str,
        checksum_sha256: &str,
        response_json: &str,
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        let result = sqlx::query(
            "INSERT INTO imagebed_requests(
                owner_id, idempotency_key, checksum_sha256, response_json, expires_at, created_at
             ) VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(owner_id, idempotency_key) DO NOTHING",
        )
        .bind(owner_id)
        .bind(idempotency_key)
        .bind(checksum_sha256)
        .bind(response_json)
        .bind(expires_at)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(result.rows_affected() == 1)
    }

    async fn vault_password_hash(&self, owner_id: &str) -> Result<Option<String>, AppError> {
        sqlx::query_scalar("SELECT password_hash FROM vault_settings WHERE owner_id = ?")
            .bind(owner_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(database_error)
    }

    async fn create_vault_password(
        &self,
        owner_id: &str,
        password_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        sqlx::query(
            "INSERT INTO vault_settings(owner_id, password_hash, created_at, updated_at)
             VALUES (?, ?, ?, ?)",
        )
        .bind(owner_id)
        .bind(password_hash)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(|error| map_write_error(error, "私密空间已经初始化"))?;
        Ok(())
    }

    async fn insert_vault_grant(
        &self,
        grant_id: &str,
        owner_id: &str,
        token_hash: &str,
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        sqlx::query(
            "INSERT INTO vault_grants(id, owner_id, token_hash, expires_at, created_at)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(grant_id)
        .bind(owner_id)
        .bind(token_hash)
        .bind(expires_at)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(())
    }

    async fn vault_grant_expiry(
        &self,
        owner_id: &str,
        token_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<DateTime<Utc>>, AppError> {
        sqlx::query_scalar(
            "SELECT expires_at FROM vault_grants
             WHERE owner_id = ? AND token_hash = ? AND revoked_at IS NULL AND expires_at > ?",
        )
        .bind(owner_id)
        .bind(token_hash)
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)
    }

    async fn revoke_vault_grants(
        &self,
        owner_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        sqlx::query(
            "UPDATE vault_grants SET revoked_at = ? WHERE owner_id = ? AND revoked_at IS NULL",
        )
        .bind(now)
        .bind(owner_id)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(())
    }

    async fn list_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        parent_id: Option<&str>,
        kind: Option<NodeKind>,
        query: Option<&str>,
        text_only: bool,
        page: Option<&rdrive_application::DirectoryPage>,
    ) -> Result<Vec<Node>, AppError> {
        let text_only = i64::from(text_only);
        let kind = kind.map(|kind| kind.as_str());
        let mut sql = QueryBuilder::<Sqlite>::new("SELECT * FROM nodes WHERE owner_id = ");
        sql.push_bind(owner_id)
            .push(" AND space = ")
            .push_bind(space.as_str())
            .push(" AND in_trash=0");
        if text_only == 0 {
            sql.push(" AND parent_id IS ").push_bind(parent_id);
        } else {
            sql.push(" AND (mime_type LIKE 'text/%' OR mime_type IN ('application/json','application/xml'))");
        }
        if let Some(kind) = kind {
            sql.push(" AND kind=").push_bind(kind);
        }
        if let Some(value) = query.map(str::trim).filter(|value| !value.is_empty()) {
            sql.push(" AND name_key LIKE '%' || lower(")
                .push_bind(value)
                .push(") || '%'");
        }
        if page.is_some() || text_only == 1 {
            sql.push(" AND substr(name,1,1) <> '.'");
        }
        let sort = page.map_or("name", |page| page.sort.as_str());
        let column = match sort {
            "name" => "name_key",
            "size" => "size_bytes",
            "created_at" => "julianday(created_at)",
            "updated_at" => "julianday(updated_at)",
            _ => return Err(AppError::BadRequest("无效的排序字段".into())),
        };
        let descending = page.is_some_and(|page| page.descending);
        if let Some(page) = page
            && let Some(cursor) = page.after.as_deref()
        {
            let invalid = || AppError::BadRequest("目录游标无效".into());
            let bytes = cursor
                .strip_prefix("v1.")
                .and_then(|key| hex::decode(key).ok())
                .ok_or_else(invalid)?;
            let (scope, group, key, id): (String, i64, String, String) =
                serde_json::from_slice(&bytes).map_err(|_| invalid())?;
            let expected = format!(
                "{:?}",
                (
                    owner_id,
                    space,
                    parent_id,
                    kind.and_then(NodeKind::parse),
                    query,
                    sort,
                    descending
                )
            );
            if scope != hex::encode(sha2::Sha256::digest(expected)) {
                return Err(invalid());
            }
            sql.push(" AND (CASE kind WHEN 'folder' THEN 0 ELSE 1 END > ")
                .push_bind(group)
                .push(" OR (CASE kind WHEN 'folder' THEN 0 ELSE 1 END = ")
                .push_bind(group)
                .push(" AND (")
                .push(column)
                .push(",id)")
                .push(if descending { " < (" } else { " > (" });
            match sort {
                "size" => {
                    sql.push_bind(key.parse::<i64>().map_err(|_| invalid())?);
                }
                "name" => {
                    sql.push_bind(key);
                }
                _ => {
                    sql.push("julianday(").push_bind(key).push(")");
                }
            }
            sql.push(",").push_bind(id).push(")))");
        }
        let direction = if descending { " DESC" } else { " ASC" };
        sql.push(" ORDER BY CASE kind WHEN 'folder' THEN 0 ELSE 1 END, ")
            .push(column)
            .push(direction)
            .push(",id")
            .push(direction);
        if let Some(page) = page {
            sql.push(" LIMIT ").push_bind(page.limit + 1);
        }
        let rows = sql
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(database_error)?;
        rows.iter()
            .map(row_to_node)
            .collect::<Result<_, _>>()
            .map_err(database_error)
    }

    async fn list_all_nodes(&self, owner_id: &str) -> Result<Vec<Node>, AppError> {
        let rows = sqlx::query(
            "SELECT * FROM nodes
             WHERE owner_id = ? AND space = 'default' AND in_trash = 0
             ORDER BY change_seq, id",
        )
        .bind(owner_id)
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        rows.iter()
            .map(row_to_node)
            .collect::<Result<_, _>>()
            .map_err(database_error)
    }

    async fn get_node(
        &self,
        owner_id: &str,
        node_id: &str,
        include_trash: bool,
    ) -> Result<Option<Node>, AppError> {
        let row = sqlx::query(
            "SELECT * FROM nodes WHERE id = ? AND owner_id = ? AND (? = 1 OR in_trash = 0)",
        )
        .bind(node_id)
        .bind(owner_id)
        .bind(i64::from(include_trash))
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        row.as_ref()
            .map(row_to_node)
            .transpose()
            .map_err(database_error)
    }

    async fn create_folder(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        parent_id: Option<&str>,
        name: &str,
        now: DateTime<Utc>,
    ) -> Result<Node, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let node =
            create_folder_in_tx(&mut tx, owner_id, space, node_id, parent_id, name, now).await?;
        tx.commit().await.map_err(database_error)?;
        Ok(node)
    }

    async fn update_node(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        name: Option<&str>,
        parent_id: Option<Option<&str>>,
        now: DateTime<Utc>,
    ) -> Result<Node, AppError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(database_error)?;
        let mutation = SyncMutation {
            mutation_id: String::new(),
            operation: if parent_id.is_some() {
                "move"
            } else {
                "rename"
            }
            .into(),
            node_id: node_id.into(),
            parent_id: parent_id.flatten().map(str::to_owned),
            name: name.map(str::to_owned),
            base_version: None,
        };
        let result = apply_update_node(&mut tx, owner_id, space, &mutation, now).await?;
        let updated = applied_node(result)?;
        tx.commit().await.map_err(database_error)?;
        Ok(updated)
    }

    async fn trash_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_ids: &[String],
        now: DateTime<Utc>,
    ) -> Result<Vec<Node>, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let roots = trash_in_tx(&mut tx, owner_id, space, node_ids, now).await?;
        tx.commit().await.map_err(database_error)?;
        Ok(roots)
    }

    async fn list_trash(&self, owner_id: &str, space: NodeSpace) -> Result<Vec<Node>, AppError> {
        let rows = sqlx::query(
            "SELECT * FROM nodes
             WHERE owner_id = ? AND space = ? AND in_trash = 1 AND trash_root_id = id
             ORDER BY trashed_at DESC, id",
        )
        .bind(owner_id)
        .bind(space.as_str())
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        rows.iter()
            .map(row_to_node)
            .collect::<Result<_, _>>()
            .map_err(database_error)
    }

    async fn restore_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_ids: &[String],
        now: DateTime<Utc>,
    ) -> Result<Vec<Node>, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let mut restored = Vec::new();
        for root_id in node_ids {
            let root = node_in_tx(&mut tx, owner_id, root_id, true).await?;
            if !root
                .as_ref()
                .is_some_and(|node| node.in_trash && node.space == space)
            {
                continue;
            }
            let is_root: Option<i64> = sqlx::query_scalar(
                "SELECT 1 FROM nodes
                 WHERE id = ? AND owner_id = ? AND space = ? AND in_trash = 1 AND trash_root_id = id",
            )
            .bind(root_id)
            .bind(owner_id)
            .bind(space.as_str())
            .fetch_optional(&mut *tx)
            .await
            .map_err(database_error)?;
            if is_root.is_none() {
                continue;
            }
            let ids: Vec<String> = sqlx::query_scalar(
                "SELECT id FROM nodes
                 WHERE owner_id = ? AND space = ? AND in_trash = 1 AND trash_root_id = ?",
            )
            .bind(owner_id)
            .bind(space.as_str())
            .bind(root_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(database_error)?;
            for id in ids {
                let seq = next_seq(&mut tx, owner_id, now).await?;
                sqlx::query(
                    "UPDATE nodes
                     SET in_trash = 0, trashed_at = NULL, trash_root_id = NULL,
                         version = version + 1, change_seq = ?, updated_at = ?
                     WHERE id = ? AND owner_id = ?",
                )
                .bind(seq)
                .bind(now)
                .bind(&id)
                .bind(owner_id)
                .execute(&mut *tx)
                .await
                .map_err(|error| map_write_error(error, "原位置已存在同名项目"))?;
                let node = node_in_tx(&mut tx, owner_id, &id, false)
                    .await?
                    .ok_or_else(|| AppError::NotFound("节点不存在".to_string()))?;
                record_change(
                    &mut tx,
                    owner_id,
                    seq,
                    node_entity_type(node.space),
                    &id,
                    "update",
                    node.version,
                    Some(&node),
                    now,
                )
                .await?;
            }
            if let Some(node) = node_in_tx(&mut tx, owner_id, root_id, false).await? {
                restored.push(node);
            }
        }
        tx.commit().await.map_err(database_error)?;
        Ok(restored)
    }

    async fn purge_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_ids: &[String],
        now: DateTime<Utc>,
    ) -> Result<Vec<String>, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        for root_id in node_ids {
            let is_root: Option<i64> = sqlx::query_scalar(
                "SELECT 1 FROM nodes
                 WHERE id = ? AND owner_id = ? AND space = ? AND in_trash = 1 AND trash_root_id = id",
            )
            .bind(root_id)
            .bind(owner_id)
            .bind(space.as_str())
            .fetch_optional(&mut *tx)
            .await
            .map_err(database_error)?;
            if is_root.is_none() {
                continue;
            }
            let ids: Vec<String> = sqlx::query_scalar(
                "WITH RECURSIVE subtree(id) AS (
                    SELECT id FROM nodes WHERE id = ?1 AND owner_id = ?2 AND space = ?3
                    UNION ALL
                    SELECT n.id FROM nodes n JOIN subtree s ON n.parent_id = s.id WHERE n.space = ?3
                 )
                 SELECT id FROM subtree ORDER BY id",
            )
            .bind(root_id)
            .bind(owner_id)
            .bind(space.as_str())
            .fetch_all(&mut *tx)
            .await
            .map_err(database_error)?;
            for id in &ids {
                let node = node_in_tx(&mut tx, owner_id, id, true)
                    .await?
                    .ok_or_else(|| AppError::NotFound("节点不存在".to_string()))?;
                let blob_ids: Vec<String> =
                    sqlx::query_scalar("SELECT blob_id FROM node_versions WHERE node_id = ?")
                        .bind(id)
                        .fetch_all(&mut *tx)
                        .await
                        .map_err(database_error)?;
                for blob_id in blob_ids {
                    sqlx::query("UPDATE blobs SET ref_count = MAX(ref_count - 1, 0) WHERE id = ?")
                        .bind(blob_id)
                        .execute(&mut *tx)
                        .await
                        .map_err(database_error)?;
                }
                let seq = next_seq(&mut tx, owner_id, now).await?;
                record_change::<Node>(
                    &mut tx,
                    owner_id,
                    seq,
                    node_entity_type(space),
                    id,
                    "delete",
                    node.version + 1,
                    None,
                    now,
                )
                .await?;
            }
            for id in &ids {
                sqlx::query("DELETE FROM nodes WHERE id = ? AND owner_id = ?")
                    .bind(id)
                    .bind(owner_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(database_error)?;
            }
        }
        cleanup_orphan_files(&mut tx, owner_id, now).await?;
        recompute_used_bytes(&mut tx, owner_id).await?;
        tx.commit().await.map_err(database_error)?;
        Ok(Vec::new())
    }

    async fn create_upload(&self, upload: &UploadSession) -> Result<UploadSession, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        validate_parent(
            &mut tx,
            &upload.owner_id,
            upload.parent_id.as_deref(),
            upload.space,
        )
        .await?;
        let updated = sqlx::query(
            "UPDATE users
             SET reserved_bytes = reserved_bytes + ?
             WHERE id = ? AND used_bytes + reserved_bytes + ? <= quota_bytes",
        )
        .bind(upload.size_bytes)
        .bind(&upload.owner_id)
        .bind(upload.size_bytes)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?
        .rows_affected();
        if updated == 0 {
            let exists: Option<i64> = sqlx::query_scalar("SELECT 1 FROM users WHERE id = ?")
                .bind(&upload.owner_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(database_error)?;
            return if exists.is_some() {
                Err(AppError::QuotaExceeded("存储配额不足".to_string()))
            } else {
                Err(AppError::Unauthorized)
            };
        }
        sqlx::query(
            "INSERT INTO upload_sessions(
                id, owner_id, parent_id, space, storage_id, name, size_bytes, mime_type, chunk_size,
                part_count, state, reserved_bytes, result_node_id, checksum_sha256, expires_at,
                created_at, updated_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&upload.id)
        .bind(&upload.owner_id)
        .bind(&upload.parent_id)
        .bind(upload.space.as_str())
        .bind(&upload.storage_id)
        .bind(&upload.name)
        .bind(upload.size_bytes)
        .bind(&upload.mime_type)
        .bind(upload.chunk_size)
        .bind(upload.part_count)
        .bind(&upload.state)
        .bind(upload.reserved_bytes)
        .bind(&upload.result_node_id)
        .bind(&upload.checksum_sha256)
        .bind(upload.expires_at)
        .bind(upload.created_at)
        .bind(upload.updated_at)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok(upload.clone())
    }

    async fn get_upload(
        &self,
        owner_id: &str,
        session_id: &str,
    ) -> Result<Option<UploadSession>, AppError> {
        let row = sqlx::query("SELECT * FROM upload_sessions WHERE id = ? AND owner_id = ?")
            .bind(session_id)
            .bind(owner_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(database_error)?;
        row.as_ref()
            .map(row_to_upload)
            .transpose()
            .map_err(database_error)
    }

    async fn save_upload_part(&self, part: &UploadPart) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        sqlx::query(
            "INSERT INTO upload_parts(session_id, part_no, size_bytes, checksum_sha256, received_at)
             VALUES (?, ?, ?, ?, ?)
             ON CONFLICT(session_id, part_no) DO UPDATE SET
                size_bytes = excluded.size_bytes,
                checksum_sha256 = excluded.checksum_sha256,
                received_at = excluded.received_at",
        )
        .bind(&part.session_id)
        .bind(part.part_no)
        .bind(part.size_bytes)
        .bind(&part.checksum_sha256)
        .bind(part.received_at)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        sqlx::query(
            "UPDATE upload_sessions
             SET checksum_sha256 = NULL, updated_at = ?
             WHERE id = ? AND state = 'initialized'",
        )
        .bind(part.received_at)
        .bind(&part.session_id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok(())
    }

    async fn list_upload_parts(&self, session_id: &str) -> Result<Vec<UploadPart>, AppError> {
        let rows = sqlx::query("SELECT * FROM upload_parts WHERE session_id = ? ORDER BY part_no")
            .bind(session_id)
            .fetch_all(&self.pool)
            .await
            .map_err(database_error)?;
        rows.iter()
            .map(row_to_part)
            .collect::<Result<_, _>>()
            .map_err(database_error)
    }

    async fn set_upload_checksum(
        &self,
        owner_id: &str,
        session_id: &str,
        checksum_sha256: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let updated = sqlx::query(
            "UPDATE upload_sessions
             SET checksum_sha256 = ?, updated_at = ?
             WHERE id = ? AND owner_id = ? AND state = 'initialized'",
        )
        .bind(checksum_sha256)
        .bind(now)
        .bind(session_id)
        .bind(owner_id)
        .execute(&self.pool)
        .await
        .map_err(database_error)?
        .rows_affected();
        if updated == 0 {
            return Err(AppError::Conflict("上传会话当前不可检测".to_string()));
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn check_upload_conflicts(
        &self,
        owner_id: &str,
        space: NodeSpace,
        parent_id: Option<&str>,
        name: &str,
        size_bytes: i64,
        checksum_sha256: &str,
    ) -> Result<UploadCheck, AppError> {
        let name_conflict = find_active_child(&self.pool, owner_id, space, parent_id, name).await?;
        let suggested_name = if name_conflict.is_some() {
            let names = sibling_names(&self.pool, owner_id, space, parent_id).await?;
            Some(next_available_name(&names, name))
        } else {
            None
        };
        let overwrite_target = name_conflict
            .clone()
            .filter(|node| node.kind == NodeKind::File);
        let row = sqlx::query(
            "SELECT n.*
             FROM blobs b
             JOIN node_versions v ON v.blob_id = b.id
             JOIN nodes n ON n.current_version_id = v.id
             WHERE b.owner_id = ? AND b.space = ?
               AND b.checksum_sha256 = ?
               AND b.size_bytes = ? AND b.state = 'active'
               AND n.owner_id = ? AND n.space = ? AND n.in_trash = 0 AND n.kind = 'file'
             ORDER BY n.updated_at DESC, n.id
             LIMIT 1",
        )
        .bind(owner_id)
        .bind(space.as_str())
        .bind(checksum_sha256)
        .bind(size_bytes)
        .bind(owner_id)
        .bind(space.as_str())
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        let content_duplicate = row
            .as_ref()
            .map(row_to_node)
            .transpose()
            .map_err(database_error)?;
        Ok(UploadCheck {
            name_conflict,
            content_duplicate,
            suggested_name,
            overwrite_target,
            checksum_sha256: checksum_sha256.to_string(),
            size_bytes,
        })
    }

    async fn finalize_upload(
        &self,
        owner_id: &str,
        session_id: &str,
        blob: &NewBlob,
        policy: UploadConflictPolicy,
        expected: Option<(&str, i64)>,
        now: DateTime<Utc>,
    ) -> Result<UploadFinalizeResult, AppError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(database_error)?;
        let row = sqlx::query("SELECT * FROM upload_sessions WHERE id = ? AND owner_id = ?")
            .bind(session_id)
            .bind(owner_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(database_error)?
            .ok_or_else(|| AppError::NotFound("上传会话不存在".to_string()))?;
        let upload = row_to_upload(&row).map_err(database_error)?;
        if upload.state == "completed"
            && let Some(node_id) = upload.result_node_id
        {
            let node = node_in_tx(&mut tx, owner_id, &node_id, false)
                .await?
                .ok_or_else(|| AppError::Conflict("上传结果不可用".to_string()))?;
            return Ok(UploadFinalizeResult {
                renamed: node.name != upload.name,
                node,
                blob_reused: false,
                overwritten: false,
            });
        }
        if upload.state != "initialized" || upload.expires_at <= now {
            return Err(AppError::Conflict("上传会话不可完成".to_string()));
        }
        if let Some(expected) = upload.checksum_sha256.as_deref()
            && expected != blob.checksum_sha256
        {
            return Err(AppError::Conflict(
                "文件内容在检测后发生变化，请重新检测".to_string(),
            ));
        }
        validate_parent(&mut tx, owner_id, upload.parent_id.as_deref(), upload.space).await?;
        let existing = find_active_child(
            &mut *tx,
            owner_id,
            upload.space,
            upload.parent_id.as_deref(),
            &upload.name,
        )
        .await?;
        if let Some((id, version)) = expected
            && (policy != UploadConflictPolicy::Overwrite
                || !existing
                    .as_ref()
                    .is_some_and(|node| node.id == id && node.version == version))
        {
            return Err(AppError::PreconditionFailed(
                "覆盖目标已变化，请重新检查".into(),
            ));
        }
        let reused = match policy {
            UploadConflictPolicy::Reuse => {
                find_active_content_child(
                    &mut *tx,
                    owner_id,
                    upload.space,
                    upload.parent_id.as_deref(),
                    &blob.checksum_sha256,
                    blob.size_bytes,
                )
                .await?
            }
            UploadConflictPolicy::KeepBoth => match existing.as_ref() {
                Some(node)
                    if node.kind == NodeKind::File
                        && node_content_matches(
                            &mut *tx,
                            &node.id,
                            &blob.checksum_sha256,
                            blob.size_bytes,
                        )
                        .await? =>
                {
                    Some(node.clone())
                }
                _ => None,
            },
            _ => None,
        };
        if let Some(reused) = reused {
            sqlx::query(
                "UPDATE users
                 SET reserved_bytes = MAX(reserved_bytes - ?, 0)
                 WHERE id = ?",
            )
            .bind(upload.reserved_bytes)
            .bind(owner_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            sqlx::query(
                "UPDATE upload_sessions
                 SET state = 'completed', reserved_bytes = 0, result_node_id = ?, updated_at = ?
                 WHERE id = ?",
            )
            .bind(&reused.id)
            .bind(now)
            .bind(session_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            tx.commit().await.map_err(database_error)?;
            return Ok(UploadFinalizeResult {
                renamed: reused.name != upload.name,
                node: reused,
                blob_reused: true,
                overwritten: false,
            });
        }
        let mut final_name = upload.name.clone();
        match policy {
            UploadConflictPolicy::Strict if existing.is_some() => {
                return Err(AppError::Conflict("同级目录已存在同名项目".to_string()));
            }
            UploadConflictPolicy::KeepBoth | UploadConflictPolicy::Reuse if existing.is_some() => {
                let names = sibling_names(
                    &mut *tx,
                    owner_id,
                    upload.space,
                    upload.parent_id.as_deref(),
                )
                .await?;
                final_name = next_available_name(&names, &upload.name);
            }
            UploadConflictPolicy::Overwrite
                if existing
                    .as_ref()
                    .is_some_and(|node| node.kind == NodeKind::Folder) =>
            {
                return Err(AppError::Conflict("同名文件夹不能被文件覆盖".to_string()));
            }
            _ => {}
        }
        let seq = next_seq(&mut tx, owner_id, now).await?;
        let (blob_id, blob_reused) =
            acquire_blob(&mut tx, owner_id, upload.space, blob, now).await?;
        let (file_id, _file_created) = ensure_file_for_blob(
            &mut tx,
            owner_id,
            upload.space,
            &blob_id,
            blob.size_bytes,
            &upload.mime_type,
            &upload.name,
            now,
        )
        .await?;
        let overwrite_current = if policy == UploadConflictPolicy::Overwrite {
            existing.clone().filter(|node| node.kind == NodeKind::File)
        } else {
            None
        };
        let overwritten = overwrite_current.is_some();
        let renamed = final_name != upload.name;
        let node = if let Some(current) = overwrite_current {
            let version_id = uuid::Uuid::now_v7().to_string();
            sqlx::query(
                "INSERT INTO node_versions(id, node_id, version, blob_id, created_at)
                 VALUES (?, ?, ?, ?, ?)",
            )
            .bind(&version_id)
            .bind(&current.id)
            .bind(current.version + 1)
            .bind(&blob_id)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            sqlx::query(
                "UPDATE nodes
                 SET file_id = ?, current_version_id = ?, size_bytes = ?, mime_type = ?,
                     version = version + 1, change_seq = ?, updated_at = ?
                 WHERE id = ? AND owner_id = ?",
            )
            .bind(&file_id)
            .bind(&version_id)
            .bind(blob.size_bytes)
            .bind(&upload.mime_type)
            .bind(seq)
            .bind(now)
            .bind(&current.id)
            .bind(owner_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            node_in_tx(&mut tx, owner_id, &current.id, false)
                .await?
                .ok_or_else(|| AppError::Internal("覆盖后的节点不可用".to_string()))?
        } else {
            let node_id = uuid::Uuid::now_v7().to_string();
            let version_id = uuid::Uuid::now_v7().to_string();
            let node = Node {
                id: node_id.clone(),
                owner_id: owner_id.to_string(),
                parent_id: upload.parent_id.clone(),
                space: upload.space,
                name: final_name,
                kind: NodeKind::File,
                size_bytes: blob.size_bytes,
                mime_type: upload.mime_type.clone(),
                current_version_id: Some(version_id.clone()),
                version: 1,
                change_seq: seq,
                in_trash: false,
                created_at: now,
                updated_at: now,
            };
            insert_node(&mut tx, &node, &name_key(&node.name)).await?;
            sqlx::query("UPDATE nodes SET file_id = ? WHERE id = ?")
                .bind(&file_id)
                .bind(&node_id)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
            sqlx::query(
                "INSERT INTO node_versions(id, node_id, version, blob_id, created_at)
                 VALUES (?, ?, 1, ?, ?)",
            )
            .bind(&version_id)
            .bind(&node_id)
            .bind(&blob_id)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            node
        };
        if upload.space == NodeSpace::Default {
            refresh_live_photo_pair_candidates(&mut tx, owner_id, &node, now).await?;
        }
        cleanup_orphan_files(&mut tx, owner_id, now).await?;
        sqlx::query(
            "UPDATE users
             SET reserved_bytes = MAX(reserved_bytes - ?, 0)
             WHERE id = ?",
        )
        .bind(upload.reserved_bytes)
        .bind(owner_id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        recompute_used_bytes(&mut tx, owner_id).await?;
        sqlx::query(
            "UPDATE upload_sessions
             SET state = 'completed', reserved_bytes = 0, result_node_id = ?, updated_at = ?
             WHERE id = ?",
        )
        .bind(&node.id)
        .bind(now)
        .bind(session_id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        record_change(
            &mut tx,
            owner_id,
            seq,
            node_entity_type(upload.space),
            &node.id,
            if overwritten { "update" } else { "create" },
            node.version,
            Some(&node),
            now,
        )
        .await?;
        tx.commit().await.map_err(database_error)?;
        Ok(UploadFinalizeResult {
            node,
            blob_reused,
            overwritten,
            renamed,
        })
    }

    async fn finalize_reference(
        &self,
        owner_id: &str,
        space: NodeSpace,
        parent_id: Option<&str>,
        name: &str,
        size_bytes: i64,
        checksum_sha256: &str,
        policy: UploadConflictPolicy,
        expected: Option<(&str, i64)>,
        now: DateTime<Utc>,
        max_media_bytes: i64,
    ) -> Result<UploadFinalizeResult, AppError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(database_error)?;
        let existing_file: Option<(String, String, i64, String)> = sqlx::query_as(
            "SELECT f.id, f.blob_id, f.size_bytes, f.mime_type
             FROM files f
             JOIN blobs b ON b.id = f.blob_id
             WHERE f.owner_id = ? AND f.space = ?
               AND b.checksum_sha256 = ? AND b.size_bytes = ? AND b.state = 'active'
               AND EXISTS (
                   SELECT 1 FROM nodes fn
                   WHERE fn.file_id = f.id AND fn.in_trash = 0 AND fn.kind = 'file'
               )
             ORDER BY f.created_at, f.id
             LIMIT 1",
        )
        .bind(owner_id)
        .bind(space.as_str())
        .bind(checksum_sha256)
        .bind(size_bytes)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?;
        let Some((file_id, blob_id, file_size, file_mime)) = existing_file else {
            return Err(AppError::NotFound("云端不存在相同内容的文件".to_string()));
        };
        if max_media_bytes > 0 && file_size > max_media_bytes && media_kind(&file_mime).is_some() {
            return Err(AppError::PayloadTooLarge(format!(
                "媒体文件超过单文件上传上限（{max_media_bytes} 字节）"
            )));
        }
        validate_parent(&mut tx, owner_id, parent_id, space).await?;
        let existing = find_active_child(&mut *tx, owner_id, space, parent_id, name).await?;
        if let Some((id, version)) = expected
            && (policy != UploadConflictPolicy::Overwrite
                || !existing
                    .as_ref()
                    .is_some_and(|node| node.id == id && node.version == version))
        {
            return Err(AppError::PreconditionFailed(
                "覆盖目标已变化，请重新检查".into(),
            ));
        }
        let reused = if policy == UploadConflictPolicy::Reuse {
            find_active_file_child(&mut *tx, owner_id, space, parent_id, &file_id).await?
        } else if policy == UploadConflictPolicy::KeepBoth
            && let Some(current) = existing.as_ref().filter(|node| node.kind == NodeKind::File)
        {
            let current_file_id: Option<String> =
                sqlx::query_scalar("SELECT file_id FROM nodes WHERE id = ?")
                    .bind(&current.id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(database_error)?;
            (current_file_id.as_deref() == Some(file_id.as_str())).then(|| current.clone())
        } else {
            None
        };
        if let Some(reused) = reused {
            tx.rollback().await.map_err(database_error)?;
            return Ok(UploadFinalizeResult {
                node: reused,
                blob_reused: true,
                overwritten: false,
                renamed: false,
            });
        }
        let mut final_name = clean_name(name);
        match policy {
            UploadConflictPolicy::Strict if existing.is_some() => {
                return Err(AppError::Conflict("同级目录已存在同名项目".to_string()));
            }
            UploadConflictPolicy::Reuse if existing.is_some() => {
                let existing = existing.as_ref().expect("checked above");
                if existing.kind == NodeKind::File {
                    let existing_file_id: Option<String> =
                        sqlx::query_scalar("SELECT file_id FROM nodes WHERE id = ?")
                            .bind(&existing.id)
                            .fetch_optional(&mut *tx)
                            .await
                            .map_err(database_error)?;
                    if existing_file_id.as_deref() == Some(file_id.as_str()) {
                        tx.rollback().await.map_err(database_error)?;
                        return Ok(UploadFinalizeResult {
                            node: existing.clone(),
                            blob_reused: true,
                            overwritten: false,
                            renamed: false,
                        });
                    }
                }
                let names = sibling_names(&mut *tx, owner_id, space, parent_id).await?;
                final_name = next_available_name(&names, &final_name);
            }
            UploadConflictPolicy::KeepBoth if existing.is_some() => {
                let names = sibling_names(&mut *tx, owner_id, space, parent_id).await?;
                final_name = next_available_name(&names, &final_name);
            }
            UploadConflictPolicy::Overwrite
                if existing
                    .as_ref()
                    .is_some_and(|node| node.kind == NodeKind::Folder) =>
            {
                return Err(AppError::Conflict("同名文件夹不能被文件覆盖".to_string()));
            }
            _ => {}
        }
        let seq = next_seq(&mut tx, owner_id, now).await?;
        sqlx::query("UPDATE blobs SET ref_count = ref_count + 1 WHERE id = ?")
            .bind(&blob_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        let overwrite_current = if policy == UploadConflictPolicy::Overwrite {
            existing.clone().filter(|node| node.kind == NodeKind::File)
        } else {
            None
        };
        let overwritten = overwrite_current.is_some();
        let renamed = final_name != clean_name(name);
        let node = if let Some(current) = overwrite_current {
            let version_id = uuid::Uuid::now_v7().to_string();
            sqlx::query(
                "INSERT INTO node_versions(id, node_id, version, blob_id, created_at)
                 VALUES (?, ?, ?, ?, ?)",
            )
            .bind(&version_id)
            .bind(&current.id)
            .bind(current.version + 1)
            .bind(&blob_id)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            sqlx::query(
                "UPDATE nodes
                 SET file_id = ?, current_version_id = ?, size_bytes = ?, mime_type = ?,
                     version = version + 1, change_seq = ?, updated_at = ?
                 WHERE id = ? AND owner_id = ?",
            )
            .bind(&file_id)
            .bind(&version_id)
            .bind(file_size)
            .bind(&file_mime)
            .bind(seq)
            .bind(now)
            .bind(&current.id)
            .bind(owner_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            node_in_tx(&mut tx, owner_id, &current.id, false)
                .await?
                .ok_or_else(|| AppError::Internal("覆盖后的节点不可用".to_string()))?
        } else {
            let node_id = uuid::Uuid::now_v7().to_string();
            let version_id = uuid::Uuid::now_v7().to_string();
            let node = Node {
                id: node_id.clone(),
                owner_id: owner_id.to_string(),
                parent_id: parent_id.map(ToOwned::to_owned),
                space,
                name: final_name,
                kind: NodeKind::File,
                size_bytes: file_size,
                mime_type: file_mime,
                current_version_id: Some(version_id.clone()),
                version: 1,
                change_seq: seq,
                in_trash: false,
                created_at: now,
                updated_at: now,
            };
            insert_node(&mut tx, &node, &name_key(&node.name)).await?;
            sqlx::query("UPDATE nodes SET file_id = ? WHERE id = ?")
                .bind(&file_id)
                .bind(&node_id)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
            sqlx::query(
                "INSERT INTO node_versions(id, node_id, version, blob_id, created_at)
                 VALUES (?, ?, 1, ?, ?)",
            )
            .bind(&version_id)
            .bind(&node_id)
            .bind(&blob_id)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            node
        };
        if space == NodeSpace::Default {
            refresh_live_photo_pair_candidates(&mut tx, owner_id, &node, now).await?;
        }
        cleanup_orphan_files(&mut tx, owner_id, now).await?;
        recompute_used_bytes(&mut tx, owner_id).await?;
        record_change(
            &mut tx,
            owner_id,
            seq,
            node_entity_type(space),
            &node.id,
            if overwritten { "update" } else { "create" },
            node.version,
            Some(&node),
            now,
        )
        .await?;
        tx.commit().await.map_err(database_error)?;
        Ok(UploadFinalizeResult {
            node,
            blob_reused: true,
            overwritten,
            renamed,
        })
    }

    async fn cancel_upload(
        &self,
        owner_id: &str,
        session_id: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<UploadSession>, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let row = sqlx::query(
            "SELECT * FROM upload_sessions WHERE id = ? AND owner_id = ? AND state = 'initialized'",
        )
        .bind(session_id)
        .bind(owner_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?;
        let Some(row) = row else {
            tx.commit().await.map_err(database_error)?;
            return Ok(None);
        };
        let upload = row_to_upload(&row).map_err(database_error)?;
        sqlx::query(
            "UPDATE upload_sessions SET state = 'cancelled', reserved_bytes = 0, updated_at = ?
             WHERE id = ?",
        )
        .bind(now)
        .bind(session_id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        sqlx::query("UPDATE users SET reserved_bytes = MAX(reserved_bytes - ?, 0) WHERE id = ?")
            .bind(upload.reserved_bytes)
            .bind(owner_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok(Some(upload))
    }

    async fn get_file_info(
        &self,
        owner_id: &str,
        node_id: &str,
        include_trash: bool,
    ) -> Result<Option<FileInfo>, AppError> {
        let row = sqlx::query(
            "SELECT n.id AS n_id, n.owner_id AS n_owner_id, n.parent_id AS n_parent_id,
                    n.space AS n_space,
                    n.name AS n_name, n.kind AS n_kind, n.size_bytes AS n_size_bytes,
                    n.mime_type AS n_mime_type, n.current_version_id AS n_current_version_id,
                    n.version AS n_version, n.change_seq AS n_change_seq,
                    n.in_trash AS n_in_trash, n.created_at AS n_created_at,
                    n.updated_at AS n_updated_at,
                    b.id AS b_id, b.storage_id AS b_storage_id, b.storage_key AS b_storage_key,
                    b.size_bytes AS b_size_bytes,
                    b.checksum_sha256 AS b_checksum_sha256, b.ref_count AS b_ref_count,
                    b.state AS b_state
             FROM nodes n
             JOIN node_versions v ON v.id = n.current_version_id
             JOIN blobs b ON b.id = v.blob_id
             WHERE n.id = ? AND n.owner_id = ? AND n.kind = 'file'
               AND (? = 1 OR n.in_trash = 0)",
        )
        .bind(node_id)
        .bind(owner_id)
        .bind(i64::from(include_trash))
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let node = Node {
            id: row.get("n_id"),
            owner_id: row.get("n_owner_id"),
            parent_id: row.get("n_parent_id"),
            space: NodeSpace::parse(row.get("n_space")).unwrap_or_default(),
            name: row.get("n_name"),
            kind: NodeKind::parse(row.get("n_kind"))
                .ok_or_else(|| AppError::Internal("节点类型损坏".to_string()))?,
            size_bytes: row.get("n_size_bytes"),
            mime_type: row.get("n_mime_type"),
            current_version_id: row.get("n_current_version_id"),
            version: row.get("n_version"),
            change_seq: row.get("n_change_seq"),
            in_trash: row.get::<i64, _>("n_in_trash") != 0,
            created_at: row.get("n_created_at"),
            updated_at: row.get("n_updated_at"),
        };
        let blob = Blob {
            id: row.get("b_id"),
            storage_id: row.get("b_storage_id"),
            storage_key: row.get("b_storage_key"),
            size_bytes: row.get("b_size_bytes"),
            checksum_sha256: row.get("b_checksum_sha256"),
            ref_count: row.get("b_ref_count"),
            state: row.get("b_state"),
        };
        Ok(Some(FileInfo { node, blob }))
    }

    async fn create_document_file(
        &self,
        owner_id: &str,
        node_id: &str,
        parent_id: Option<&str>,
        name: &str,
        mime_type: &str,
        blob: &NewBlob,
        now: DateTime<Utc>,
    ) -> Result<Node, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        validate_parent(&mut tx, owner_id, parent_id, NodeSpace::Default).await?;
        let updated = sqlx::query(
            "UPDATE users SET used_bytes = used_bytes + ?
             WHERE id = ? AND used_bytes + reserved_bytes + ? <= quota_bytes",
        )
        .bind(blob.size_bytes)
        .bind(owner_id)
        .bind(blob.size_bytes)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?
        .rows_affected();
        if updated == 0 {
            return Err(AppError::QuotaExceeded("存储配额不足".to_string()));
        }
        let seq = next_seq(&mut tx, owner_id, now).await?;
        let version_id = uuid::Uuid::now_v7().to_string();
        insert_blob(&mut tx, owner_id, NodeSpace::Default, blob, now).await?;
        let (file_id, _) = ensure_file_for_blob(
            &mut tx,
            owner_id,
            NodeSpace::Default,
            &blob.id,
            blob.size_bytes,
            mime_type,
            &clean_name(name),
            now,
        )
        .await?;
        let node = Node {
            id: node_id.to_string(),
            owner_id: owner_id.to_string(),
            parent_id: parent_id.map(ToOwned::to_owned),
            space: NodeSpace::Default,
            name: clean_name(name),
            kind: NodeKind::File,
            size_bytes: blob.size_bytes,
            mime_type: mime_type.to_string(),
            current_version_id: Some(version_id.clone()),
            version: 1,
            change_seq: seq,
            in_trash: false,
            created_at: now,
            updated_at: now,
        };
        insert_node(&mut tx, &node, &name_key(&node.name)).await?;
        sqlx::query("UPDATE nodes SET file_id = ? WHERE id = ?")
            .bind(&file_id)
            .bind(node_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        sqlx::query(
            "INSERT INTO node_versions(id, node_id, version, blob_id, created_at)
             VALUES (?, ?, 1, ?, ?)",
        )
        .bind(&version_id)
        .bind(node_id)
        .bind(&blob.id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        record_change(
            &mut tx,
            owner_id,
            seq,
            node_entity_type(node.space),
            node_id,
            "create",
            node.version,
            Some(&node),
            now,
        )
        .await?;
        tx.commit().await.map_err(database_error)?;
        Ok(node)
    }

    async fn replace_file_version(
        &self,
        owner_id: &str,
        node_id: &str,
        expected_version: i64,
        mime_type: &str,
        blob: &NewBlob,
        now: DateTime<Utc>,
    ) -> Result<Node, AppError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(database_error)?;
        let current = node_in_tx(&mut tx, owner_id, node_id, false)
            .await?
            .ok_or_else(|| AppError::NotFound("文件不存在".to_string()))?;
        if current.kind != NodeKind::File {
            return Err(AppError::BadRequest("只有文件可以写入版本".to_string()));
        }
        if current.version != expected_version {
            return Err(AppError::PreconditionFailed(
                "文档已被其他客户端修改".into(),
            ));
        }
        let delta = blob.size_bytes - current.size_bytes;
        let updated = sqlx::query(
            "UPDATE users SET used_bytes = used_bytes + ?
             WHERE id = ? AND used_bytes + ? >= 0
               AND used_bytes + reserved_bytes + ? <= quota_bytes",
        )
        .bind(delta)
        .bind(owner_id)
        .bind(delta)
        .bind(delta)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?
        .rows_affected();
        if updated == 0 {
            return Err(AppError::QuotaExceeded("存储配额不足".to_string()));
        }
        let seq = next_seq(&mut tx, owner_id, now).await?;
        let version_id = uuid::Uuid::now_v7().to_string();
        insert_blob(&mut tx, owner_id, current.space, blob, now).await?;
        let (file_id, _) = ensure_file_for_blob(
            &mut tx,
            owner_id,
            current.space,
            &blob.id,
            blob.size_bytes,
            mime_type,
            &current.name,
            now,
        )
        .await?;
        sqlx::query(
            "INSERT INTO node_versions(id, node_id, version, blob_id, created_at)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(&version_id)
        .bind(node_id)
        .bind(current.version + 1)
        .bind(&blob.id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        sqlx::query(
            "UPDATE nodes
             SET file_id = ?, current_version_id = ?, size_bytes = ?, mime_type = ?,
                 version = version + 1, change_seq = ?, updated_at = ?
             WHERE id = ? AND owner_id = ?",
        )
        .bind(&file_id)
        .bind(&version_id)
        .bind(blob.size_bytes)
        .bind(mime_type)
        .bind(seq)
        .bind(now)
        .bind(node_id)
        .bind(owner_id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        cleanup_orphan_files(&mut tx, owner_id, now).await?;
        recompute_used_bytes(&mut tx, owner_id).await?;
        let node = node_in_tx(&mut tx, owner_id, node_id, false)
            .await?
            .ok_or_else(|| AppError::NotFound("文件不存在".to_string()))?;
        record_change(
            &mut tx,
            owner_id,
            seq,
            node_entity_type(node.space),
            node_id,
            "update",
            node.version,
            Some(&node),
            now,
        )
        .await?;
        tx.commit().await.map_err(database_error)?;
        Ok(node)
    }

    async fn insert_access_link(&self, link: &AccessLink) -> Result<AccessLink, AppError> {
        sqlx::query(
            "INSERT INTO access_links(
                id, token, owner_id, target_node_id, target_name, capabilities, password_hash,
                expires_at, max_views, max_downloads, view_count, download_count, status,
                created_at, last_accessed_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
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
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(link.clone())
    }

    async fn list_access_links(&self, owner_id: &str) -> Result<Vec<AccessLink>, AppError> {
        let rows = sqlx::query(
            "SELECT * FROM access_links WHERE owner_id = ? ORDER BY created_at DESC, id",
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

    async fn access_link(&self, token: &str) -> Result<Option<AccessLink>, AppError> {
        let row = sqlx::query("SELECT * FROM access_links WHERE token = ?")
            .bind(token)
            .fetch_optional(&self.pool)
            .await
            .map_err(database_error)?;
        row.as_ref()
            .map(row_to_link)
            .transpose()
            .map_err(database_error)
    }

    async fn revoke_access_link(
        &self,
        owner_id: &str,
        link_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let result = sqlx::query(
            "UPDATE access_links SET status = 'revoked', last_accessed_at = COALESCE(last_accessed_at, ?)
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

    async fn update_access_link_password(
        &self,
        owner_id: &str,
        link_id: &str,
        password_hash: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<AccessLink, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let row = sqlx::query(
            "UPDATE access_links SET password_hash = ?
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
            "UPDATE access_grants SET revoked_at = ?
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

    async fn increment_link_view(
        &self,
        link_id: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        let result = sqlx::query(
            "UPDATE access_links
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

    async fn increment_link_download(
        &self,
        link_id: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        let result = sqlx::query(
            "UPDATE access_links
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

    async fn create_access_grant(
        &self,
        grant_id: &str,
        link_id: &str,
        token_hash: &str,
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        sqlx::query(
            "INSERT INTO access_grants(id, link_id, token_hash, expires_at, created_at)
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

    async fn validate_access_grant(
        &self,
        link_id: &str,
        token_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        let found: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM access_grants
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

    async fn list_media(
        &self,
        owner_id: &str,
        filter: &MediaSearchFilter,
    ) -> Result<Vec<MediaAsset>, AppError> {
        self.query_media(owner_id, filter, None, 0, -1)
            .await
            .map(|result| result.0)
    }

    async fn media_timeline(
        &self,
        owner_id: &str,
        kind: &str,
        timezone: &str,
        month: Option<&str>,
    ) -> Result<Vec<rdrive_application::TimelineBucket>, AppError> {
        self.timeline_buckets(owner_id, kind, timezone, month).await
    }

    async fn list_media_page(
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

    async fn list_duplicate_media_items(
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

    async fn media_node_statuses(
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

    async fn get_media_metadata(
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

    async fn finalize_live_photo_group(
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

    async fn enqueue_job(&self, job: &NewJob, now: DateTime<Utc>) -> Result<String, AppError> {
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

    async fn claim_jobs(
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

    async fn renew_job_lease(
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

    async fn complete_job(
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

    async fn fail_job(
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

    async fn list_jobs(
        &self,
        state: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<JobRecord>, AppError> {
        let rows = match state {
            Some(state) => sqlx::query(
                "SELECT * FROM jobs WHERE state = ?
                     ORDER BY created_at DESC, id DESC LIMIT ? OFFSET ?",
            )
            .bind(state)
            .bind(limit.clamp(1, 200))
            .bind(offset.max(0))
            .fetch_all(&self.pool)
            .await
            .map_err(database_error)?,
            None => {
                sqlx::query("SELECT * FROM jobs ORDER BY created_at DESC, id DESC LIMIT ? OFFSET ?")
                    .bind(limit.clamp(1, 200))
                    .bind(offset.max(0))
                    .fetch_all(&self.pool)
                    .await
                    .map_err(database_error)?
            }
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

    async fn retry_job(&self, job_id: &str, now: DateTime<Utc>) -> Result<bool, AppError> {
        let updated = sqlx::query(
            "UPDATE jobs
             SET state = 'queued', attempts = 0, progress = 0, run_after = ?, updated_at = ?,
                 lease_token = NULL, lease_expires_at = NULL, locked_by = NULL,
                 finished_at = NULL, last_error = NULL
             WHERE id = ? AND state IN ('failed', 'cancelled')",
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

    async fn latest_event_seq(&self, owner_id: &str) -> Result<i64, AppError> {
        sqlx::query_scalar("SELECT COALESCE(MAX(rowid), 0) FROM outbox_events WHERE owner_id = ?")
            .bind(owner_id)
            .fetch_one(&self.pool)
            .await
            .map_err(database_error)
    }

    async fn events_after(
        &self,
        owner_id: &str,
        after: i64,
        limit: i64,
    ) -> Result<Vec<ServerEvent>, AppError> {
        let rows = sqlx::query(
            "SELECT rowid AS seq, kind, aggregate_id, payload, created_at
             FROM outbox_events
             WHERE owner_id = ? AND rowid > ?
             ORDER BY rowid
             LIMIT ?",
        )
        .bind(owner_id)
        .bind(after.max(0))
        .bind(limit.clamp(1, 200))
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        rows.iter()
            .map(|row| {
                let payload: String = row.get("payload");
                Ok(ServerEvent {
                    seq: row.get("seq"),
                    kind: row.get("kind"),
                    aggregate_id: row.get("aggregate_id"),
                    payload: serde_json::from_str(&payload)
                        .unwrap_or(serde_json::Value::String(payload)),
                    created_at: row.get("created_at"),
                })
            })
            .collect::<Result<Vec<_>, _>>()
            .map_err(database_error)
    }

    async fn claim_media_jobs(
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

    async fn find_live_photo_motion(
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

    async fn complete_media_processing(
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
                 processing_status = ?, processing_error = ?, capture_time = ?,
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

    async fn fail_media_processing(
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

    async fn get_derivative(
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

    async fn list_collections(&self, owner_id: &str) -> Result<Vec<Collection>, AppError> {
        let rows = sqlx::query(
            "SELECT c.*, (SELECT COUNT(*) FROM visible_collection_assets ci WHERE ci.collection_id = c.id) AS item_count
             FROM collections c WHERE c.owner_id = ? ORDER BY c.updated_at DESC, c.id",
        )
        .bind(owner_id)
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        rows.iter()
            .map(row_to_collection)
            .collect::<Result<_, _>>()
            .map_err(database_error)
    }

    async fn create_collection(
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

    async fn asset_references(
        &self,
        owner_id: &str,
        asset_id: &str,
    ) -> Result<AssetReferences, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        asset_references(&mut tx, owner_id, asset_id).await
    }

    async fn trash_asset(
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

    async fn collection_asset(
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

    async fn add_collection_item(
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

    async fn remove_collection_item(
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

    async fn list_collection_items(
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

    async fn create_pairing(
        &self,
        owner_id: &str,
        code_hash: &str,
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        sqlx::query(
            "INSERT INTO device_pairings(code_hash, owner_id, expires_at, created_at)
             VALUES (?, ?, ?, ?)",
        )
        .bind(code_hash)
        .bind(owner_id)
        .bind(expires_at)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(())
    }

    async fn list_devices(&self, owner_id: &str) -> Result<Vec<Device>, AppError> {
        let rows =
            sqlx::query("SELECT * FROM devices WHERE owner_id = ? ORDER BY created_at DESC, id")
                .bind(owner_id)
                .fetch_all(&self.pool)
                .await
                .map_err(database_error)?;
        rows.iter()
            .map(row_to_device)
            .collect::<Result<_, _>>()
            .map_err(database_error)
    }

    async fn exchange_pairing(
        &self,
        code_hash: &str,
        device: &Device,
        credential_id: &str,
        credential_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<String>, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let row = sqlx::query(
            "SELECT owner_id FROM device_pairings
             WHERE code_hash = ? AND consumed_at IS NULL AND expires_at > ?",
        )
        .bind(code_hash)
        .bind(now)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let owner_id: String = row.get("owner_id");
        sqlx::query("UPDATE device_pairings SET consumed_at = ? WHERE code_hash = ?")
            .bind(now)
            .bind(code_hash)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        sqlx::query("INSERT OR IGNORE INTO sync_sequences(owner_id, current_seq, min_retained_seq) VALUES (?, 0, 0)")
            .bind(&owner_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        sqlx::query(
            "INSERT INTO devices(id, owner_id, name, platform, app_version, status, last_seen_at, created_at)
             VALUES (?, ?, ?, ?, ?, 'active', ?, ?)",
        )
        .bind(&device.id)
        .bind(&owner_id)
        .bind(&device.name)
        .bind(&device.platform)
        .bind(&device.app_version)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        sqlx::query(
            "INSERT INTO device_credentials(id, device_id, token_hash, created_at)
             VALUES (?, ?, ?, ?)",
        )
        .bind(credential_id)
        .bind(&device.id)
        .bind(credential_hash)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok(Some(owner_id))
    }

    async fn device_by_credential(
        &self,
        credential_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<Device>, AppError> {
        let row = sqlx::query(
            "SELECT d.* FROM device_credentials c JOIN devices d ON d.id = c.device_id
             WHERE c.token_hash = ? AND c.revoked_at IS NULL AND d.status = 'active'",
        )
        .bind(credential_hash)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        if row.is_some() {
            sqlx::query("UPDATE devices SET last_seen_at = ? WHERE id = (SELECT device_id FROM device_credentials WHERE token_hash = ?)")
                .bind(now)
                .bind(credential_hash)
                .execute(&self.pool)
                .await
                .map_err(database_error)?;
        }
        row.as_ref()
            .map(row_to_device)
            .transpose()
            .map_err(database_error)
    }

    async fn create_sync_profile(&self, profile: &SyncProfile) -> Result<SyncProfile, AppError> {
        sqlx::query(
            "INSERT INTO sync_profiles(
                id, device_id, owner_id, name, scope_type, scope_id, direction,
                delete_policy, conflict_policy, enabled, created_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&profile.id)
        .bind(&profile.device_id)
        .bind(
            sqlx::query_scalar::<_, String>("SELECT owner_id FROM devices WHERE id = ?")
                .bind(&profile.device_id)
                .fetch_one(&self.pool)
                .await
                .map_err(database_error)?,
        )
        .bind(&profile.name)
        .bind(&profile.scope_type)
        .bind(&profile.scope_id)
        .bind(&profile.direction)
        .bind(&profile.delete_policy)
        .bind(&profile.conflict_policy)
        .bind(i64::from(profile.enabled))
        .bind(profile.created_at)
        .execute(&self.pool)
        .await
        .map_err(|error| map_write_error(error, "同步配置无效"))?;
        Ok(profile.clone())
    }

    async fn list_sync_profiles(
        &self,
        owner_id: &str,
        device_id: &str,
    ) -> Result<Vec<SyncProfile>, AppError> {
        let rows = sqlx::query(
            "SELECT p.* FROM sync_profiles p JOIN devices d ON d.id = p.device_id
             WHERE d.owner_id = ? AND p.device_id = ? ORDER BY p.created_at, p.id",
        )
        .bind(owner_id)
        .bind(device_id)
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        rows.iter()
            .map(row_to_profile)
            .collect::<Result<_, _>>()
            .map_err(database_error)
    }

    async fn revoke_device(
        &self,
        owner_id: &str,
        device_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let updated = sqlx::query(
            "UPDATE devices SET status = 'revoked', last_seen_at = COALESCE(last_seen_at, ?)
             WHERE id = ? AND owner_id = ?",
        )
        .bind(now)
        .bind(device_id)
        .bind(owner_id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?
        .rows_affected();
        if updated == 0 {
            return Err(AppError::NotFound("设备不存在".to_string()));
        }
        sqlx::query(
            "UPDATE device_credentials SET revoked_at = ? WHERE device_id = ? AND revoked_at IS NULL",
        )
        .bind(now)
        .bind(device_id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok(())
    }

    async fn sync_high_water(&self, owner_id: &str) -> Result<(i64, i64), AppError> {
        let row = sqlx::query(
            "SELECT current_seq, min_retained_seq FROM sync_sequences WHERE owner_id = ?",
        )
        .bind(owner_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(row
            .map(|row| (row.get("current_seq"), row.get("min_retained_seq")))
            .unwrap_or((0, 0)))
    }

    async fn sync_bootstrap_snapshot(
        &self,
        owner_id: &str,
    ) -> Result<(i64, Vec<Node>, Vec<Collection>), AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let cursor: i64 =
            sqlx::query_scalar("SELECT current_seq FROM sync_sequences WHERE owner_id = ?")
                .bind(owner_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(database_error)?
                .unwrap_or(0);
        let node_rows = sqlx::query(
            "SELECT * FROM ordinary_nodes
             WHERE owner_id = ? AND space = 'default' AND in_trash = 0
             ORDER BY change_seq, id",
        )
        .bind(owner_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(database_error)?;
        let collection_rows = sqlx::query(
            "SELECT c.*, (SELECT COUNT(*) FROM visible_collection_assets ci WHERE ci.collection_id = c.id) AS item_count
             FROM collections c WHERE c.owner_id = ? ORDER BY c.updated_at DESC, c.id",
        )
        .bind(owner_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(database_error)?;
        let nodes = node_rows
            .iter()
            .map(row_to_node)
            .collect::<Result<Vec<_>, _>>()
            .map_err(database_error)?;
        let collections = collection_rows
            .iter()
            .map(row_to_collection)
            .collect::<Result<Vec<_>, _>>()
            .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok((cursor, nodes, collections))
    }

    async fn sync_snapshot_page(
        &self,
        owner_id: &str,
        device_id: &str,
        snapshot_id: Option<&str>,
        cursor: Option<&str>,
        limit: i64,
        now: DateTime<Utc>,
    ) -> Result<SnapshotPage, AppError> {
        let limit = limit.clamp(1, 500);
        let Some(snapshot_id) = snapshot_id else {
            let mut tx = self
                .pool
                .begin_with("BEGIN IMMEDIATE")
                .await
                .map_err(database_error)?;
            let high_water: i64 =
                sqlx::query_scalar("SELECT current_seq FROM sync_sequences WHERE owner_id = ?")
                    .bind(owner_id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(database_error)?
                    .unwrap_or(0);
            let snapshot_id = uuid::Uuid::now_v7().to_string();
            let expires_at = now + chrono::Duration::minutes(30);
            let node_rows = sqlx::query(
                "SELECT * FROM ordinary_nodes
                 WHERE owner_id = ? AND space = 'default' AND in_trash = 0
                 ORDER BY change_seq, id",
            )
            .bind(owner_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(database_error)?;
            let collection_rows = sqlx::query(
                "SELECT c.*,
                        (SELECT COUNT(*) FROM visible_collection_assets ci
                         WHERE ci.collection_id = c.id) AS item_count
                 FROM collections c
                 WHERE c.owner_id = ?
                 ORDER BY c.updated_at DESC, c.id",
            )
            .bind(owner_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(database_error)?;
            let member_rows = sqlx::query(
                "SELECT ca.collection_id, ca.asset_id, ca.added_at
                 FROM collection_assets ca
                 JOIN collections c ON c.id = ca.collection_id AND c.owner_id = ?
                 JOIN media_assets m ON m.id = ca.asset_id AND m.owner_id = ?
                 WHERE EXISTS (
                     SELECT 1 FROM ordinary_nodes n
                     WHERE n.owner_id = m.owner_id AND n.file_id = m.file_id
                 )
                 ORDER BY ca.collection_id, ca.asset_id",
            )
            .bind(owner_id)
            .bind(owner_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(database_error)?;
            let mut items: Vec<(String, String)> = Vec::new();
            for row in &node_rows {
                let node = row_to_node(row).map_err(database_error)?;
                items.push((
                    "node".to_string(),
                    serde_json::to_string(&node)
                        .map_err(|error| AppError::Internal(error.to_string()))?,
                ));
            }
            for row in &collection_rows {
                let collection = row_to_collection(row).map_err(database_error)?;
                items.push((
                    "collection".to_string(),
                    serde_json::to_string(&collection)
                        .map_err(|error| AppError::Internal(error.to_string()))?,
                ));
            }
            for row in &member_rows {
                let payload = serde_json::json!({
                    "collection_id": row.get::<String, _>("collection_id"),
                    "asset_id": row.get::<String, _>("asset_id"),
                    "added_at": row.get::<DateTime<Utc>, _>("added_at"),
                });
                items.push((
                    "member".to_string(),
                    serde_json::to_string(&payload)
                        .map_err(|error| AppError::Internal(error.to_string()))?,
                ));
            }
            sqlx::query("DELETE FROM sync_snapshots WHERE device_id = ?")
                .bind(device_id)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
            sqlx::query(
                "INSERT INTO sync_snapshots(id, device_id, high_water, expires_at)
                 VALUES (?, ?, ?, ?)",
            )
            .bind(&snapshot_id)
            .bind(device_id)
            .bind(high_water)
            .bind(expires_at)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            for (position, (kind, payload)) in items.iter().enumerate() {
                sqlx::query(
                    "INSERT INTO sync_snapshot_items(snapshot_id, position, kind, payload)
                     VALUES (?, ?, ?, ?)",
                )
                .bind(&snapshot_id)
                .bind(position as i64)
                .bind(kind)
                .bind(payload)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
            }
            tx.commit().await.map_err(database_error)?;
            return build_snapshot_page(snapshot_id, high_water, expires_at, 0, limit, items);
        };

        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let snapshot: Option<(i64, DateTime<Utc>)> = sqlx::query_as(
            "SELECT s.high_water, s.expires_at
             FROM sync_snapshots s
             JOIN devices d ON d.id = s.device_id AND d.owner_id = ?
             WHERE s.id = ? AND s.device_id = ?",
        )
        .bind(owner_id)
        .bind(snapshot_id)
        .bind(device_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?;
        let Some((high_water, expires_at)) = snapshot else {
            return Err(AppError::ResyncRequired("同步快照不存在".to_string()));
        };
        if expires_at <= now {
            return Err(AppError::ResyncRequired("同步快照已过期".to_string()));
        }
        let after = snapshot_cursor_after(cursor, snapshot_id)?;
        let rows = sqlx::query_as::<_, (String, String)>(
            "SELECT kind, payload FROM sync_snapshot_items
             WHERE snapshot_id = ? AND position >= ?
             ORDER BY position
             LIMIT ?",
        )
        .bind(snapshot_id)
        .bind(after)
        .bind(limit + 1)
        .fetch_all(&mut *tx)
        .await
        .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        build_snapshot_page(
            snapshot_id.to_string(),
            high_water,
            expires_at,
            after,
            limit,
            rows,
        )
    }

    async fn sync_changes(
        &self,
        owner_id: &str,
        after: i64,
        limit: i64,
    ) -> Result<Option<(Vec<SyncChange>, i64)>, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let (current, min_retained): (i64, i64) = sqlx::query_as(
            "SELECT current_seq,min_retained_seq FROM sync_sequences WHERE owner_id=?",
        )
        .bind(owner_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?
        .unwrap_or_default();
        if after < min_retained || after > current {
            return Ok(None);
        }
        let rows = sqlx::query(
            "SELECT * FROM sync_changes
             WHERE owner_id = ? AND seq > ? AND entity_type <> 'vault_node'
               AND NOT EXISTS(SELECT 1 FROM image_publications ip WHERE ip.node_id=sync_changes.entity_id)
               AND COALESCE(json_extract(snapshot,'$.name'),'')<>'.图床'
               AND NOT EXISTS(
                   WITH RECURSIVE chain(id, parent_id, name) AS (
                       SELECT n.id, n.parent_id, n.name FROM nodes n
                       WHERE n.id = COALESCE(
                           json_extract(sync_changes.snapshot,'$.parent_id'),
                           sync_changes.entity_id
                       )
                       UNION
                       SELECT p.id, p.parent_id, p.name FROM nodes p
                       JOIN chain c ON p.id = c.parent_id
                   )
                   SELECT 1 FROM chain WHERE name = '.图床'
               )
             ORDER BY seq LIMIT ?",
        )
        .bind(owner_id)
        .bind(after)
        .bind(limit)
        .fetch_all(&mut *tx)
        .await
        .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        rows.iter()
            .map(row_to_change)
            .collect::<Result<Vec<_>, _>>()
            .map(|changes| Some((changes, current)))
            .map_err(database_error)
    }

    async fn reconcile_device_assets(
        &self,
        owner_id: &str,
        device_id: &str,
        assets: &[DeviceAssetInput],
        now: DateTime<Utc>,
    ) -> Result<Vec<DeviceAssetStatus>, AppError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(database_error)?;
        let mut results = Vec::with_capacity(assets.len());
        for input in assets {
            let library_id = if input.library_id.trim().is_empty() {
                "default"
            } else {
                input.library_id.trim()
            };
            let checksum = input.checksum_sha256.to_ascii_lowercase();
            let previous: Option<(
                Option<String>,
                Option<String>,
                String,
                String,
                i64,
                Option<DateTime<Utc>>,
            )> = sqlx::query_as(
                "SELECT asset_id, motion_asset_id, state, checksum_sha256, size_bytes,
                            backed_up_at
                     FROM device_assets
                     WHERE device_id = ? AND library_id = ? AND local_asset_id = ?",
            )
            .bind(device_id)
            .bind(library_id)
            .bind(&input.local_asset_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(database_error)?;
            let same_content = previous.as_ref().is_some_and(|row| {
                row.3.eq_ignore_ascii_case(&checksum) && row.4 == input.size_bytes
            });
            let was_uploaded = previous
                .as_ref()
                .is_some_and(|row| row.2 == "uploaded" || row.2 == "partial");

            let original = match input.asset_id.as_deref() {
                Some(asset_id) => resolve_visible_asset(&mut tx, owner_id, asset_id).await?,
                None => {
                    resolve_visible_asset_by_content(&mut tx, owner_id, &checksum, input.size_bytes)
                        .await?
                }
            };
            let mut motion = None;
            if let Some(original) = original.as_ref()
                && let Some(motion_file_id) = original.motion_file_id.as_deref()
            {
                motion = resolve_visible_asset_by_file(&mut tx, owner_id, motion_file_id).await?;
            }
            if input.live_photo {
                if let Some(requested) = input.motion_asset_id.as_deref() {
                    let requested = resolve_visible_asset(&mut tx, owner_id, requested).await?;
                    let matches_original = match (&original, &requested) {
                        (Some(original), Some(requested)) => original
                            .motion_file_id
                            .as_deref()
                            .is_some_and(|file_id| file_id == requested.file_id),
                        _ => false,
                    };
                    if matches_original {
                        motion = requested;
                    }
                }
            } else {
                motion = None;
            }

            let status = if original.is_some() && (!input.live_photo || motion.is_some()) {
                "uploaded"
            } else if original.is_some() || motion.is_some() {
                "partial"
            } else if same_content && was_uploaded {
                "cloud_missing"
            } else {
                "pending"
            };
            let asset_id = original.as_ref().map(|asset| asset.id.clone());
            let motion_asset_id = motion.as_ref().map(|asset| asset.id.clone());
            let uploaded = status == "uploaded";
            let backed_up_at = uploaded.then(|| {
                if same_content {
                    previous.as_ref().and_then(|row| row.5).unwrap_or(now)
                } else {
                    now
                }
            });
            sqlx::query(
                "INSERT INTO device_assets(
                    device_id, library_id, local_asset_id, asset_id, motion_asset_id,
                    source_album, original_name, source_modified_at, checksum_sha256,
                    size_bytes, state, backed_up_at, last_seen_at
                 ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT(device_id, library_id, local_asset_id) DO UPDATE SET
                    asset_id = excluded.asset_id,
                    motion_asset_id = excluded.motion_asset_id,
                    source_album = excluded.source_album,
                    original_name = excluded.original_name,
                    source_modified_at = excluded.source_modified_at,
                    checksum_sha256 = excluded.checksum_sha256,
                    size_bytes = excluded.size_bytes,
                    state = excluded.state,
                    backed_up_at = excluded.backed_up_at,
                    last_seen_at = excluded.last_seen_at",
            )
            .bind(device_id)
            .bind(library_id)
            .bind(&input.local_asset_id)
            .bind(&asset_id)
            .bind(&motion_asset_id)
            .bind(&input.source_album)
            .bind(&input.original_name)
            .bind(&input.source_modified_at)
            .bind(&checksum)
            .bind(input.size_bytes)
            .bind(status)
            .bind(backed_up_at)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            results.push(DeviceAssetStatus {
                local_asset_id: input.local_asset_id.clone(),
                asset_id,
                motion_asset_id,
                status: status.to_string(),
            });
        }
        tx.commit().await.map_err(database_error)?;
        Ok(results)
    }

    async fn apply_sync_mutation(
        &self,
        owner_id: &str,
        device_id: &str,
        mutation: &SyncMutation,
        v2: bool,
        now: DateTime<Utc>,
    ) -> Result<(SyncApplyResult, bool), AppError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(database_error)?;
        let hash = hex::encode(sha2::Sha256::digest(
            serde_json::to_vec(mutation).map_err(|e| AppError::Internal(e.to_string()))?,
        ));
        let existing: Option<(String,Option<String>)> = sqlx::query_as(
            "SELECT result_json,request_hash FROM sync_mutations WHERE device_id = ? AND mutation_id = ?",
        )
        .bind(device_id)
        .bind(&mutation.mutation_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?;
        if let Some((json, previous_hash)) = existing {
            if v2 && previous_hash.is_some_and(|key| key != hash) {
                return Ok((
                    SyncApplyResult::Rejected {
                        code: "idempotency_key_reused".into(),
                        message: "同一操作标识对应不同内容".into(),
                    },
                    false,
                ));
            }
            let previous: SyncApplyResult = serde_json::from_str(&json)
                .map_err(|error| AppError::Internal(format!("同步幂等记录损坏: {error}")))?;
            if v2 {
                return Ok((previous, true));
            }
            let node = match previous {
                SyncApplyResult::Applied { node } => Some(node),
                SyncApplyResult::Conflict { node, .. } => node,
                SyncApplyResult::Duplicate { node } => node,
                SyncApplyResult::Rejected { .. } => None,
            };
            tx.commit().await.map_err(database_error)?;
            return Ok((SyncApplyResult::Duplicate { node }, true));
        }

        let result = match mutation.operation.as_str() {
            "create_folder" => apply_create_folder(&mut tx, owner_id, mutation, now).await?,
            "rename" | "move" => {
                apply_update_node(&mut tx, owner_id, NodeSpace::Default, mutation, now).await?
            }
            "delete" => apply_delete_node(&mut tx, owner_id, mutation, now).await?,
            other => SyncApplyResult::Rejected {
                code: "unsupported_operation".to_string(),
                message: format!("不支持的同步操作: {other}"),
            },
        };
        let json = serde_json::to_string(&result)
            .map_err(|error| AppError::Internal(format!("同步结果序列化失败: {error}")))?;
        sqlx::query(
            "INSERT INTO sync_mutations(device_id, mutation_id, result_json, created_at,request_hash)
             VALUES (?, ?, ?, ?,?)",
        )
        .bind(device_id)
        .bind(&mutation.mutation_id)
        .bind(json)
        .bind(now)
        .bind(hash)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok((result, false))
    }

    async fn cleanup(&self, now: DateTime<Utc>) -> Result<CleanupReport, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        sqlx::query("DELETE FROM sync_snapshots WHERE expires_at<=?")
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        let mut report = CleanupReport {
            expired_uploads: 0,
            expired_upload_ids: Vec::new(),
            expired_links: 0,
            expired_grants: 0,
            removed_blobs: 0,
            removed_changes: 0,
            removed_events: 0,
            orphan_object_keys: Vec::new(),
        };

        let expired_uploads = sqlx::query(
            "SELECT id, owner_id, reserved_bytes FROM upload_sessions
             WHERE state = 'initialized' AND expires_at <= ? LIMIT 500",
        )
        .bind(now)
        .fetch_all(&mut *tx)
        .await
        .map_err(database_error)?;
        for row in expired_uploads {
            let id: String = row.get("id");
            let owner_id: String = row.get("owner_id");
            let reserved: i64 = row.get("reserved_bytes");
            sqlx::query(
                "UPDATE upload_sessions SET state = 'expired', reserved_bytes = 0, updated_at = ?
                 WHERE id = ? AND state = 'initialized'",
            )
            .bind(now)
            .bind(&id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            sqlx::query(
                "UPDATE users SET reserved_bytes = MAX(reserved_bytes - ?, 0) WHERE id = ?",
            )
            .bind(reserved)
            .bind(owner_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            report.expired_uploads += 1;
            report.expired_upload_ids.push(id);
        }

        report.expired_grants = sqlx::query(
            "DELETE FROM access_grants WHERE expires_at <= ? OR revoked_at IS NOT NULL",
        )
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?
        .rows_affected();
        sqlx::query("DELETE FROM vault_grants WHERE expires_at <= ? OR revoked_at IS NOT NULL")
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        report.expired_links = sqlx::query(
            "UPDATE access_links SET status = 'expired'
             WHERE status = 'active' AND expires_at IS NOT NULL AND expires_at <= ?",
        )
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?
        .rows_affected();
        sqlx::query("DELETE FROM sessions WHERE expires_at <= ?")
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        sqlx::query("DELETE FROM imagebed_requests WHERE expires_at <= ?")
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        report.removed_events = sqlx::query("DELETE FROM outbox_events WHERE created_at < ?")
            .bind(now - chrono::Duration::days(7))
            .execute(&mut *tx)
            .await
            .map_err(database_error)?
            .rows_affected();
        sqlx::query("DELETE FROM device_pairings WHERE expires_at <= ? OR consumed_at IS NOT NULL")
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;

        let grace = now - chrono::Duration::hours(24);
        sqlx::query(
            "UPDATE blobs
             SET ref_count = 0, state = 'deleting'
             WHERE state = 'derivative' AND ref_count > 0
               AND NOT EXISTS (
                   SELECT 1 FROM media_derivatives d
                   WHERE d.storage_id = blobs.storage_id
                     AND d.storage_key = blobs.storage_key
               )",
        )
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        let zero_refs = sqlx::query(
            "SELECT id, storage_id, storage_key FROM blobs
             WHERE ref_count = 0 AND created_at <= ? AND state IN ('active', 'deleting')
             LIMIT 500",
        )
        .bind(grace)
        .fetch_all(&mut *tx)
        .await
        .map_err(database_error)?;
        for row in zero_refs {
            let id: String = row.get("id");
            let storage_id: String = row.get("storage_id");
            let key: String = row.get("storage_key");
            sqlx::query("UPDATE blobs SET state = 'deleting' WHERE id = ? AND ref_count = 0")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
            report
                .orphan_object_keys
                .push(BlobLocator::new(storage_id, key));
        }

        let owners: Vec<String> = sqlx::query_scalar("SELECT owner_id FROM sync_sequences")
            .fetch_all(&mut *tx)
            .await
            .map_err(database_error)?;
        for owner_id in owners {
            let count: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM sync_changes WHERE owner_id = ?")
                    .bind(&owner_id)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(database_error)?;
            if count > 100_000 {
                let cutoff: Option<i64> = sqlx::query_scalar(
                    "SELECT seq FROM sync_changes WHERE owner_id = ? ORDER BY seq DESC LIMIT 1 OFFSET 99999",
                )
                .bind(&owner_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(database_error)?;
                if let Some(cutoff) = cutoff {
                    let floor:Option<i64>=sqlx::query_scalar("SELECT MIN(s.high_water) FROM sync_snapshots s JOIN devices d ON d.id=s.device_id WHERE d.owner_id=? AND d.status='active'").bind(&owner_id).fetch_one(&mut *tx).await.map_err(database_error)?;
                    let cutoff = cutoff.min(floor.unwrap_or(cutoff));
                    report.removed_changes +=
                        sqlx::query("DELETE FROM sync_changes WHERE owner_id = ? AND seq < ?")
                            .bind(&owner_id)
                            .bind(cutoff)
                            .execute(&mut *tx)
                            .await
                            .map_err(database_error)?
                            .rows_affected();
                    sqlx::query(
                        "UPDATE sync_sequences SET min_retained_seq = MAX(min_retained_seq, ?) WHERE owner_id = ?",
                    )
                    .bind(cutoff)
                    .bind(&owner_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(database_error)?;
                }
            }
        }
        tx.commit().await.map_err(database_error)?;
        Ok(report)
    }

    async fn confirm_blob_deletions(&self, locators: &[BlobLocator]) -> Result<u64, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let mut removed = 0_u64;
        for locator in locators {
            removed += sqlx::query(
                "DELETE FROM blobs
                 WHERE storage_id = ? AND storage_key = ?
                   AND ref_count = 0 AND state = 'deleting'",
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
}

fn row_to_user(row: &sqlx::sqlite::SqliteRow) -> Result<User, sqlx::Error> {
    Ok(User {
        id: row.try_get("id")?,
        username: row.try_get("username")?,
        password_hash: row.try_get("password_hash")?,
        quota_bytes: row.try_get("quota_bytes")?,
        used_bytes: row.try_get("used_bytes")?,
        reserved_bytes: row.try_get("reserved_bytes")?,
        created_at: row.try_get("created_at")?,
        avatar_updated_at: row.try_get("avatar_updated_at").ok().flatten(),
    })
}

fn row_to_user_avatar(row: &sqlx::sqlite::SqliteRow) -> Result<StoredUserAvatar, sqlx::Error> {
    Ok(StoredUserAvatar {
        owner_id: row.try_get("owner_id")?,
        storage_id: row.try_get("storage_id")?,
        storage_key: row.try_get("storage_key")?,
        mime_type: row.try_get("mime_type")?,
        size_bytes: row.try_get("size_bytes")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn row_to_api_token(row: &sqlx::sqlite::SqliteRow) -> Result<ApiTokenRecord, sqlx::Error> {
    Ok(ApiTokenRecord {
        id: row.try_get("id")?,
        owner_id: row.try_get("owner_id")?,
        name: row.try_get("name")?,
        purpose: row.try_get("purpose")?,
        key_id: row.try_get("key_id")?,
        token_hash: row.try_get("token_hash")?,
        display_prefix: row.try_get("display_prefix")?,
        display_suffix: row.try_get("display_suffix")?,
        scopes: row.try_get("scopes")?,
        created_at: row.try_get("created_at")?,
        last_used_at: row.try_get("last_used_at")?,
        expires_at: row.try_get("expires_at")?,
        revoked_at: row.try_get("revoked_at")?,
    })
}

fn row_to_image_publication(
    row: &sqlx::sqlite::SqliteRow,
) -> Result<StoredImagePublication, sqlx::Error> {
    Ok(StoredImagePublication {
        id: row.try_get("id")?,
        owner_id: row.try_get("owner_id")?,
        node_id: row.try_get("node_id")?,
        node_name: row.try_get("node_name")?,
        slug: row.try_get("slug")?,
        extension: row.try_get("extension")?,
        mime_type: row.try_get("mime_type")?,
        size_bytes: row.try_get("size_bytes")?,
        checksum_sha256: row.try_get("checksum_sha256")?,
        storage_id: row.try_get("storage_id")?,
        storage_key: row.try_get("storage_key")?,
        expires_at: row.try_get("expires_at")?,
        status: row.try_get("status")?,
        created_at: row.try_get("created_at")?,
    })
}

fn row_to_node(row: &sqlx::sqlite::SqliteRow) -> Result<Node, sqlx::Error> {
    let kind: String = row.try_get("kind")?;
    let space: String = row.try_get("space")?;
    Ok(Node {
        id: row.try_get("id")?,
        owner_id: row.try_get("owner_id")?,
        parent_id: row.try_get("parent_id")?,
        space: NodeSpace::parse(&space).unwrap_or_default(),
        name: row.try_get("name")?,
        kind: NodeKind::parse(&kind).unwrap_or(NodeKind::File),
        size_bytes: row.try_get("size_bytes")?,
        mime_type: row.try_get("mime_type")?,
        current_version_id: row.try_get("current_version_id")?,
        version: row.try_get("version")?,
        change_seq: row.try_get("change_seq")?,
        in_trash: row.try_get::<i64, _>("in_trash")? != 0,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn row_to_upload(row: &sqlx::sqlite::SqliteRow) -> Result<UploadSession, sqlx::Error> {
    let space: String = row.try_get("space")?;
    Ok(UploadSession {
        id: row.try_get("id")?,
        owner_id: row.try_get("owner_id")?,
        parent_id: row.try_get("parent_id")?,
        space: NodeSpace::parse(&space).unwrap_or_default(),
        storage_id: row.try_get("storage_id")?,
        name: row.try_get("name")?,
        size_bytes: row.try_get("size_bytes")?,
        mime_type: row.try_get("mime_type")?,
        chunk_size: row.try_get("chunk_size")?,
        part_count: row.try_get("part_count")?,
        state: row.try_get("state")?,
        reserved_bytes: row.try_get("reserved_bytes")?,
        result_node_id: row.try_get("result_node_id")?,
        checksum_sha256: row.try_get("checksum_sha256")?,
        expires_at: row.try_get("expires_at")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn row_to_part(row: &sqlx::sqlite::SqliteRow) -> Result<UploadPart, sqlx::Error> {
    Ok(UploadPart {
        session_id: row.try_get("session_id")?,
        part_no: row.try_get("part_no")?,
        size_bytes: row.try_get("size_bytes")?,
        checksum_sha256: row.try_get("checksum_sha256")?,
        received_at: row.try_get("received_at")?,
    })
}

fn row_to_link(row: &sqlx::sqlite::SqliteRow) -> Result<AccessLink, sqlx::Error> {
    Ok(AccessLink {
        id: row.try_get("id")?,
        token: row.try_get("token")?,
        owner_id: row.try_get("owner_id")?,
        target_node_id: row.try_get("target_node_id")?,
        target_name: row.try_get("target_name")?,
        capabilities: row.try_get("capabilities")?,
        password_hash: row.try_get("password_hash")?,
        expires_at: row.try_get("expires_at")?,
        max_views: row.try_get("max_views")?,
        max_downloads: row.try_get("max_downloads")?,
        view_count: row.try_get("view_count")?,
        download_count: row.try_get("download_count")?,
        status: row.try_get("status")?,
        created_at: row.try_get("created_at")?,
        last_accessed_at: row.try_get("last_accessed_at")?,
    })
}

fn row_to_media(row: &sqlx::sqlite::SqliteRow) -> Result<MediaAsset, sqlx::Error> {
    let profiles: String = row.try_get("available_profiles").unwrap_or_default();
    let metadata_status: String = row
        .try_get("metadata_status")
        .unwrap_or_else(|_| "unsupported".to_string());
    let metadata = (metadata_status == "ready")
        .then(|| {
            row.try_get::<Option<String>, _>("metadata_json")
                .ok()
                .flatten()
                .and_then(|raw| serde_json::from_str::<MediaMetadata>(&raw).ok())
                .map(|metadata| metadata.summary())
                .filter(|summary| !summary.is_empty())
        })
        .flatten();
    Ok(MediaAsset {
        id: row.try_get("id")?,
        asset_id: row.try_get("id")?,
        primary_node_id: row.try_get("primary_file_id")?,
        owner_id: row.try_get("owner_id")?,
        primary_file_id: row.try_get("primary_file_id")?,
        asset_kind: row.try_get("asset_kind")?,
        capture_time: row.try_get("capture_time")?,
        created_at: row.try_get("created_at")?,
        name: row.try_get("name")?,
        size_bytes: row.try_get("size_bytes")?,
        mime_type: row.try_get("mime_type")?,
        subtype: row.try_get("subtype")?,
        motion_node_id: row.try_get("motion_node_id")?,
        width: row.try_get("width")?,
        height: row.try_get("height")?,
        motion_duration_ms: row.try_get("motion_duration_ms")?,
        processing_status: row.try_get("processing_status")?,
        processing_error: row.try_get("processing_error")?,
        metadata_status,
        metadata,
        available_profiles: profiles
            .split(',')
            .filter(|profile| !profile.is_empty())
            .map(ToOwned::to_owned)
            .collect(),
    })
}

fn row_to_collection(row: &sqlx::sqlite::SqliteRow) -> Result<Collection, sqlx::Error> {
    Ok(Collection {
        id: row.try_get("id")?,
        owner_id: row.try_get("owner_id")?,
        name: row.try_get("name")?,
        description: row.try_get("description")?,
        item_count: row.try_get("item_count")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn row_to_device(row: &sqlx::sqlite::SqliteRow) -> Result<Device, sqlx::Error> {
    Ok(Device {
        id: row.try_get("id")?,
        owner_id: row.try_get("owner_id")?,
        name: row.try_get("name")?,
        platform: row.try_get("platform")?,
        app_version: row.try_get("app_version")?,
        status: row.try_get("status")?,
        last_seen_at: row.try_get("last_seen_at")?,
        created_at: row.try_get("created_at")?,
    })
}

fn row_to_profile(row: &sqlx::sqlite::SqliteRow) -> Result<SyncProfile, sqlx::Error> {
    Ok(SyncProfile {
        id: row.try_get("id")?,
        device_id: row.try_get("device_id")?,
        name: row.try_get("name")?,
        scope_type: row.try_get("scope_type")?,
        scope_id: row.try_get("scope_id")?,
        direction: row.try_get("direction")?,
        delete_policy: row.try_get("delete_policy")?,
        conflict_policy: row.try_get("conflict_policy")?,
        enabled: row.try_get::<i64, _>("enabled")? != 0,
        created_at: row.try_get("created_at")?,
    })
}

fn row_to_change(row: &sqlx::sqlite::SqliteRow) -> Result<SyncChange, sqlx::Error> {
    let snapshot: Option<String> = row.try_get("snapshot")?;
    let snapshot = snapshot
        .map(|value| serde_json::from_str(&value))
        .transpose()
        .map_err(|error| sqlx::Error::Decode(Box::new(error)))?;
    Ok(SyncChange {
        seq: row.try_get("seq")?,
        entity_type: row.try_get("entity_type")?,
        entity_id: row.try_get("entity_id")?,
        operation: row.try_get("operation")?,
        version: row.try_get("version")?,
        snapshot,
        changed_at: row.try_get("changed_at")?,
    })
}

async fn next_seq(
    tx: &mut Transaction<'_, Sqlite>,
    owner_id: &str,
    _now: DateTime<Utc>,
) -> Result<i64, AppError> {
    sqlx::query(
        "INSERT INTO sync_sequences(owner_id, current_seq, min_retained_seq)
         VALUES (?, 0, 0) ON CONFLICT(owner_id) DO NOTHING",
    )
    .bind(owner_id)
    .execute(&mut **tx)
    .await
    .map_err(database_error)?;
    sqlx::query_scalar(
        "UPDATE sync_sequences SET current_seq = current_seq + 1
         WHERE owner_id = ? RETURNING current_seq",
    )
    .bind(owner_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(database_error)
}

#[allow(clippy::too_many_arguments)]
async fn record_change<T: serde::Serialize>(
    tx: &mut Transaction<'_, Sqlite>,
    owner_id: &str,
    seq: i64,
    entity_type: &str,
    entity_id: &str,
    operation: &str,
    version: i64,
    snapshot: Option<&T>,
    now: DateTime<Utc>,
) -> Result<(), AppError> {
    let snapshot = snapshot
        .map(serde_json::to_string)
        .transpose()
        .map_err(|error| AppError::Internal(format!("同步快照序列化失败: {error}")))?;
    sqlx::query(
        "INSERT INTO sync_changes(
            owner_id, seq, entity_type, entity_id, operation, version, snapshot, changed_at
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(owner_id)
    .bind(seq)
    .bind(entity_type)
    .bind(entity_id)
    .bind(operation)
    .bind(version)
    .bind(snapshot)
    .bind(now)
    .execute(&mut **tx)
    .await
    .map_err(database_error)?;
    Ok(())
}

async fn validate_parent(
    tx: &mut Transaction<'_, Sqlite>,
    owner_id: &str,
    parent_id: Option<&str>,
    space: NodeSpace,
) -> Result<(), AppError> {
    let Some(parent_id) = parent_id else {
        return Ok(());
    };
    let kind: Option<String> = sqlx::query_scalar(
        "SELECT kind FROM nodes
         WHERE id = ? AND owner_id = ? AND space = ? AND in_trash = 0",
    )
    .bind(parent_id)
    .bind(owner_id)
    .bind(space.as_str())
    .fetch_optional(&mut **tx)
    .await
    .map_err(database_error)?;
    match kind.as_deref() {
        Some("folder") => Ok(()),
        Some(_) => Err(AppError::BadRequest("目标父节点不是文件夹".to_string())),
        None => Err(AppError::NotFound("目标父文件夹不存在".to_string())),
    }
}

async fn insert_node(
    tx: &mut Transaction<'_, Sqlite>,
    node: &Node,
    key: &str,
) -> Result<(), AppError> {
    sqlx::query(
        "INSERT INTO nodes(
            id, owner_id, parent_id, space, name, name_key, kind, size_bytes, mime_type,
            current_version_id, version, change_seq, in_trash, created_at, updated_at
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, ?, ?)",
    )
    .bind(&node.id)
    .bind(&node.owner_id)
    .bind(&node.parent_id)
    .bind(node.space.as_str())
    .bind(&node.name)
    .bind(key)
    .bind(node.kind.as_str())
    .bind(node.size_bytes)
    .bind(&node.mime_type)
    .bind(&node.current_version_id)
    .bind(node.version)
    .bind(node.change_seq)
    .bind(node.created_at)
    .bind(node.updated_at)
    .execute(&mut **tx)
    .await
    .map_err(|error| map_write_error(error, "同级目录已存在同名项目"))?;
    Ok(())
}

async fn insert_blob(
    tx: &mut Transaction<'_, Sqlite>,
    owner_id: &str,
    space: NodeSpace,
    blob: &NewBlob,
    now: DateTime<Utc>,
) -> Result<(), AppError> {
    sqlx::query(
        "INSERT INTO blobs(
            id, storage_id, storage_key, size_bytes, checksum_sha256, ref_count, state,
            created_at, owner_id, space
         ) VALUES (?, ?, ?, ?, ?, 1, 'active', ?, ?, ?)",
    )
    .bind(&blob.id)
    .bind(&blob.storage_id)
    .bind(&blob.storage_key)
    .bind(blob.size_bytes)
    .bind(&blob.checksum_sha256)
    .bind(now)
    .bind(owner_id)
    .bind(space.as_str())
    .execute(&mut **tx)
    .await
    .map_err(database_error)?;
    Ok(())
}

async fn acquire_blob(
    tx: &mut Transaction<'_, Sqlite>,
    owner_id: &str,
    space: NodeSpace,
    blob: &NewBlob,
    now: DateTime<Utc>,
) -> Result<(String, bool), AppError> {
    let existing: Option<String> = sqlx::query_scalar(
        "SELECT id FROM blobs
         WHERE owner_id = ? AND space = ? AND storage_id = ? AND checksum_sha256 = ?
           AND size_bytes = ?
           AND state = 'active' AND ref_count > 0
         ORDER BY created_at, id
         LIMIT 1",
    )
    .bind(owner_id)
    .bind(space.as_str())
    .bind(&blob.storage_id)
    .bind(&blob.checksum_sha256)
    .bind(blob.size_bytes)
    .fetch_optional(&mut **tx)
    .await
    .map_err(database_error)?;
    if let Some(id) = existing {
        sqlx::query("UPDATE blobs SET ref_count = ref_count + 1 WHERE id = ?")
            .bind(&id)
            .execute(&mut **tx)
            .await
            .map_err(database_error)?;
        return Ok((id, true));
    }
    sqlx::query(
        "INSERT INTO blobs(
            id, storage_id, storage_key, size_bytes, checksum_sha256, ref_count, state,
            created_at, owner_id, space
         ) VALUES (?, ?, ?, ?, ?, 1, 'active', ?, ?, ?)",
    )
    .bind(&blob.id)
    .bind(&blob.storage_id)
    .bind(&blob.storage_key)
    .bind(blob.size_bytes)
    .bind(&blob.checksum_sha256)
    .bind(now)
    .bind(owner_id)
    .bind(space.as_str())
    .execute(&mut **tx)
    .await
    .map_err(database_error)?;
    Ok((blob.id.clone(), false))
}

async fn find_active_child<'e, E>(
    executor: E,
    owner_id: &str,
    space: NodeSpace,
    parent_id: Option<&str>,
    name: &str,
) -> Result<Option<Node>, AppError>
where
    E: sqlx::Executor<'e, Database = Sqlite>,
{
    let row = sqlx::query(
        "SELECT * FROM nodes
         WHERE owner_id = ? AND space = ?
           AND COALESCE(parent_id, '') = COALESCE(?, '')
           AND name_key = ? AND in_trash = 0
         LIMIT 1",
    )
    .bind(owner_id)
    .bind(space.as_str())
    .bind(parent_id)
    .bind(name_key(name))
    .fetch_optional(executor)
    .await
    .map_err(database_error)?;
    row.as_ref()
        .map(row_to_node)
        .transpose()
        .map_err(database_error)
}

async fn find_active_content_child<'e, E>(
    executor: E,
    owner_id: &str,
    space: NodeSpace,
    parent_id: Option<&str>,
    checksum_sha256: &str,
    size_bytes: i64,
) -> Result<Option<Node>, AppError>
where
    E: sqlx::Executor<'e, Database = Sqlite>,
{
    let row = sqlx::query(
        "SELECT n.* FROM nodes n
         JOIN files f ON f.id = n.file_id
         JOIN blobs b ON b.id = f.blob_id
         WHERE n.owner_id = ? AND n.space = ?
           AND COALESCE(n.parent_id, '') = COALESCE(?, '')
           AND n.in_trash = 0 AND n.kind = 'file'
           AND f.owner_id = ? AND f.space = ?
           AND b.checksum_sha256 = ? AND b.size_bytes = ? AND b.state = 'active'
         ORDER BY n.created_at, n.id
         LIMIT 1",
    )
    .bind(owner_id)
    .bind(space.as_str())
    .bind(parent_id)
    .bind(owner_id)
    .bind(space.as_str())
    .bind(checksum_sha256)
    .bind(size_bytes)
    .fetch_optional(executor)
    .await
    .map_err(database_error)?;
    row.as_ref()
        .map(row_to_node)
        .transpose()
        .map_err(database_error)
}

async fn node_content_matches<'e, E>(
    executor: E,
    node_id: &str,
    checksum_sha256: &str,
    size_bytes: i64,
) -> Result<bool, AppError>
where
    E: sqlx::Executor<'e, Database = Sqlite>,
{
    let matched: Option<i64> = sqlx::query_scalar(
        "SELECT 1 FROM nodes n
         JOIN files f ON f.id = n.file_id
         JOIN blobs b ON b.id = f.blob_id
         WHERE n.id = ? AND b.checksum_sha256 = ? AND b.size_bytes = ?
           AND b.state = 'active'
         LIMIT 1",
    )
    .bind(node_id)
    .bind(checksum_sha256)
    .bind(size_bytes)
    .fetch_optional(executor)
    .await
    .map_err(database_error)?;
    Ok(matched.is_some())
}

async fn find_active_file_child<'e, E>(
    executor: E,
    owner_id: &str,
    space: NodeSpace,
    parent_id: Option<&str>,
    file_id: &str,
) -> Result<Option<Node>, AppError>
where
    E: sqlx::Executor<'e, Database = Sqlite>,
{
    let row = sqlx::query(
        "SELECT * FROM nodes
         WHERE owner_id = ? AND space = ?
           AND COALESCE(parent_id, '') = COALESCE(?, '')
           AND in_trash = 0 AND kind = 'file' AND file_id = ?
         ORDER BY created_at, id
         LIMIT 1",
    )
    .bind(owner_id)
    .bind(space.as_str())
    .bind(parent_id)
    .bind(file_id)
    .fetch_optional(executor)
    .await
    .map_err(database_error)?;
    row.as_ref()
        .map(row_to_node)
        .transpose()
        .map_err(database_error)
}

async fn sibling_names<'e, E>(
    executor: E,
    owner_id: &str,
    space: NodeSpace,
    parent_id: Option<&str>,
) -> Result<Vec<String>, AppError>
where
    E: sqlx::Executor<'e, Database = Sqlite>,
{
    sqlx::query_scalar(
        "SELECT name FROM nodes
         WHERE owner_id = ? AND space = ?
           AND COALESCE(parent_id, '') = COALESCE(?, '') AND in_trash = 0",
    )
    .bind(owner_id)
    .bind(space.as_str())
    .bind(parent_id)
    .fetch_all(executor)
    .await
    .map_err(database_error)
}

fn next_available_name(names: &[String], name: &str) -> String {
    let existing = names
        .iter()
        .map(|value| name_key(value))
        .collect::<HashSet<_>>();
    if !existing.contains(&name_key(name)) {
        return name.to_string();
    }
    let (base, extension) = split_extension(name);
    for index in 1..100_000 {
        let suffix = format!(" ({index})");
        let max_base = 255_usize.saturating_sub(extension.chars().count() + suffix.chars().count());
        let truncated = base.chars().take(max_base).collect::<String>();
        let candidate = format!("{truncated}{suffix}{extension}");
        if !existing.contains(&name_key(&candidate)) {
            return candidate;
        }
    }
    format!("{base} ({}){extension}", uuid::Uuid::now_v7())
}

fn split_extension(name: &str) -> (&str, &str) {
    if let Some(index) = name.rfind('.')
        && index > 0
        && index + 1 < name.len()
    {
        return (&name[..index], &name[index..]);
    }
    (name, "")
}

fn file_stem_key(name: &str) -> String {
    let trimmed = name.trim();
    let stem = match trimmed.rfind('.') {
        Some(index) if index > 0 => &trimmed[..index],
        _ => trimmed,
    };
    stem.to_lowercase()
}

async fn insert_media_asset(
    tx: &mut Transaction<'_, Sqlite>,
    owner_id: &str,
    file_id: &str,
    kind: &str,
    now: DateTime<Utc>,
) -> Result<(), AppError> {
    let asset_id = uuid::Uuid::now_v7().to_string();
    sqlx::query(
        "INSERT OR IGNORE INTO media_assets(
            id, owner_id, file_id, asset_kind, created_at,
            processing_status, updated_at
         ) VALUES (?, ?, ?, ?, ?, 'pending', ?)",
    )
    .bind(&asset_id)
    .bind(owner_id)
    .bind(file_id)
    .bind(kind)
    .bind(now)
    .bind(now)
    .execute(&mut **tx)
    .await
    .map_err(database_error)?;
    let actual_asset_id: String =
        sqlx::query_scalar("SELECT id FROM media_assets WHERE owner_id = ? AND file_id = ?")
            .bind(owner_id)
            .bind(file_id)
            .fetch_one(&mut **tx)
            .await
            .map_err(database_error)?;
    sqlx::query(
        "INSERT OR IGNORE INTO jobs(
            id, kind, payload, state, attempts, run_after, created_at, updated_at,
            dedupe_key, progress, max_attempts
         ) VALUES (?, 'media_process', json_object('asset_id', ?), 'queued', 0, ?, ?, ?,
                   ?, 0, 5)",
    )
    .bind(uuid::Uuid::now_v7().to_string())
    .bind(&actual_asset_id)
    .bind(now)
    .bind(now)
    .bind(now)
    .bind(format!("media:{actual_asset_id}"))
    .execute(&mut **tx)
    .await
    .map_err(database_error)?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn ensure_file_for_blob(
    tx: &mut Transaction<'_, Sqlite>,
    owner_id: &str,
    space: NodeSpace,
    blob_id: &str,
    size_bytes: i64,
    mime_type: &str,
    name: &str,
    now: DateTime<Utc>,
) -> Result<(String, bool), AppError> {
    if let Some(existing) = sqlx::query_scalar::<_, String>(
        "SELECT id FROM files WHERE owner_id = ? AND space = ? AND blob_id = ?",
    )
    .bind(owner_id)
    .bind(space.as_str())
    .bind(blob_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(database_error)?
    {
        return Ok((existing, false));
    }
    let file_id = uuid::Uuid::now_v7().to_string();
    sqlx::query(
        "INSERT INTO files(
            id, owner_id, space, blob_id, size_bytes, mime_type, name, created_at, updated_at
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&file_id)
    .bind(owner_id)
    .bind(space.as_str())
    .bind(blob_id)
    .bind(size_bytes)
    .bind(mime_type)
    .bind(name)
    .bind(now)
    .bind(now)
    .execute(&mut **tx)
    .await
    .map_err(database_error)?;
    if space == NodeSpace::Default
        && let Some(kind) = media_kind(mime_type)
    {
        insert_media_asset(tx, owner_id, &file_id, kind, now).await?;
    }
    Ok((file_id, true))
}

async fn recompute_used_bytes(
    tx: &mut Transaction<'_, Sqlite>,
    owner_id: &str,
) -> Result<(), AppError> {
    sqlx::query(
        "UPDATE users
         SET used_bytes = COALESCE(
             (SELECT SUM(size_bytes) FROM files WHERE owner_id = ?), 0
         )
         WHERE id = ?",
    )
    .bind(owner_id)
    .bind(owner_id)
    .execute(&mut **tx)
    .await
    .map_err(database_error)?;
    Ok(())
}

async fn cleanup_orphan_files(
    tx: &mut Transaction<'_, Sqlite>,
    owner_id: &str,
    now: DateTime<Utc>,
) -> Result<(), AppError> {
    let orphan_files: Vec<String> = sqlx::query_scalar(
        "SELECT f.id FROM files f
         WHERE f.owner_id = ?
           AND NOT EXISTS (SELECT 1 FROM nodes n WHERE n.file_id = f.id)",
    )
    .bind(owner_id)
    .fetch_all(&mut **tx)
    .await
    .map_err(database_error)?;
    for file_id in &orphan_files {
        detach_motion_for_file(tx, file_id, now).await?;
    }
    for file_id in orphan_files {
        sqlx::query("DELETE FROM files WHERE id = ? AND owner_id = ?")
            .bind(&file_id)
            .bind(owner_id)
            .execute(&mut **tx)
            .await
            .map_err(database_error)?;
    }
    Ok(())
}

async fn refresh_live_photo_pair_candidates(
    tx: &mut Transaction<'_, Sqlite>,
    owner_id: &str,
    node: &Node,
    now: DateTime<Utc>,
) -> Result<(), AppError> {
    if node.kind != NodeKind::File || node.in_trash {
        return Ok(());
    }
    let mime = node.mime_type.to_lowercase();
    let current_is_photo = matches!(
        mime.as_str(),
        "image/heic" | "image/heif" | "image/jpeg" | "image/jpg"
    );
    let current_is_motion = matches!(mime.as_str(), "video/quicktime" | "video/mov");
    if !current_is_photo && !current_is_motion {
        return Ok(());
    }
    let stem = file_stem_key(&node.name);
    if stem.is_empty() {
        return Ok(());
    }
    let rows = sqlx::query(
        "SELECT id, name, mime_type FROM nodes
         WHERE owner_id = ? AND space = 'default' AND in_trash = 0
           AND kind = 'file' AND id <> ? AND parent_id IS ?",
    )
    .bind(owner_id)
    .bind(&node.id)
    .bind(node.parent_id.as_deref())
    .fetch_all(&mut **tx)
    .await
    .map_err(database_error)?;
    for row in rows {
        let sibling_id: String = row.get("id");
        let sibling_name: String = row.get("name");
        if file_stem_key(&sibling_name) != stem {
            continue;
        }
        let sibling_mime: String = row.get("mime_type");
        let sibling_mime = sibling_mime.to_lowercase();
        let sibling_is_photo = matches!(
            sibling_mime.as_str(),
            "image/heic" | "image/heif" | "image/jpeg" | "image/jpg"
        );
        let sibling_is_motion = matches!(sibling_mime.as_str(), "video/quicktime" | "video/mov");
        let (photo_id, motion_id) = if current_is_photo && sibling_is_motion {
            (node.id.as_str(), sibling_id.as_str())
        } else if current_is_motion && sibling_is_photo {
            (sibling_id.as_str(), node.id.as_str())
        } else {
            continue;
        };
        sqlx::query(
            "UPDATE media_assets
             SET processing_status = 'pending', processing_error = NULL, updated_at = ?
             WHERE file_id = (SELECT file_id FROM nodes WHERE id = ?)
               AND (
                   motion_file_id IS NULL
                   OR motion_file_id <> (SELECT file_id FROM nodes WHERE id = ?)
               )",
        )
        .bind(now)
        .bind(photo_id)
        .bind(motion_id)
        .execute(&mut **tx)
        .await
        .map_err(database_error)?;
    }
    Ok(())
}

async fn clear_motion_derivatives(
    tx: &mut Transaction<'_, Sqlite>,
    asset_id: &str,
) -> Result<(), AppError> {
    let objects: Vec<(String, String)> = sqlx::query_as(
        "SELECT storage_id, storage_key FROM media_derivatives
         WHERE asset_id = ? AND profile IN ('motion_preview', 'motion_poster')",
    )
    .bind(asset_id)
    .fetch_all(&mut **tx)
    .await
    .map_err(database_error)?;
    for (storage_id, key) in objects {
        sqlx::query(
            "UPDATE blobs SET ref_count = 0, state = 'deleting'
             WHERE storage_id = ? AND storage_key = ? AND state = 'derivative'",
        )
        .bind(storage_id)
        .bind(key)
        .execute(&mut **tx)
        .await
        .map_err(database_error)?;
    }
    sqlx::query(
        "DELETE FROM media_derivatives
         WHERE asset_id = ? AND profile IN ('motion_preview', 'motion_poster')",
    )
    .bind(asset_id)
    .execute(&mut **tx)
    .await
    .map_err(database_error)?;
    Ok(())
}

async fn detach_motion_for_file(
    tx: &mut Transaction<'_, Sqlite>,
    motion_file_id: &str,
    now: DateTime<Utc>,
) -> Result<(), AppError> {
    let assets: Vec<String> =
        sqlx::query_scalar("SELECT id FROM media_assets WHERE motion_file_id = ?")
            .bind(motion_file_id)
            .fetch_all(&mut **tx)
            .await
            .map_err(database_error)?;
    for asset_id in assets {
        clear_motion_derivatives(tx, &asset_id).await?;
        sqlx::query(
            "UPDATE media_assets
             SET subtype = NULL, motion_file_id = NULL, motion_source = NULL,
                 motion_duration_ms = NULL, processing_status = 'pending',
                 processing_error = NULL, updated_at = ?
             WHERE id = ?",
        )
        .bind(now)
        .bind(&asset_id)
        .execute(&mut **tx)
        .await
        .map_err(database_error)?;
    }
    Ok(())
}

async fn node_in_tx(
    tx: &mut Transaction<'_, Sqlite>,
    owner_id: &str,
    node_id: &str,
    include_trash: bool,
) -> Result<Option<Node>, AppError> {
    let row = sqlx::query(
        "SELECT * FROM nodes WHERE id = ? AND owner_id = ? AND (? = 1 OR in_trash = 0)",
    )
    .bind(node_id)
    .bind(owner_id)
    .bind(i64::from(include_trash))
    .fetch_optional(&mut **tx)
    .await
    .map_err(database_error)?;
    row.as_ref()
        .map(row_to_node)
        .transpose()
        .map_err(database_error)
}

struct ResolvedAsset {
    id: String,
    file_id: String,
    motion_file_id: Option<String>,
}

fn snapshot_cursor_after(cursor: Option<&str>, snapshot_id: &str) -> Result<i64, AppError> {
    let Some(cursor) = cursor else {
        return Ok(0);
    };
    let invalid = || AppError::BadRequest("快照游标无效".to_string());
    let (bound_snapshot, position) = cursor
        .strip_prefix("v2.")
        .and_then(|value| value.split_once('.'))
        .ok_or_else(invalid)?;
    if bound_snapshot != snapshot_id {
        return Err(invalid());
    }
    position
        .parse::<i64>()
        .ok()
        .filter(|position| *position >= 0)
        .ok_or_else(invalid)
}

fn build_snapshot_page(
    snapshot_id: String,
    high_water: i64,
    expires_at: DateTime<Utc>,
    after: i64,
    limit: i64,
    rows: Vec<(String, String)>,
) -> Result<SnapshotPage, AppError> {
    let has_more = rows.len() as i64 > limit;
    let take = rows.len().min(limit as usize);
    let mut nodes = Vec::new();
    let mut collections = Vec::new();
    let mut members = Vec::new();
    for (kind, payload) in rows.into_iter().take(take) {
        match kind.as_str() {
            "node" => nodes.push(
                serde_json::from_str::<Node>(&payload)
                    .map_err(|error| AppError::Internal(error.to_string()))?,
            ),
            "collection" => collections.push(
                serde_json::from_str::<Collection>(&payload)
                    .map_err(|error| AppError::Internal(error.to_string()))?,
            ),
            "member" => members.push(
                serde_json::from_str::<serde_json::Value>(&payload)
                    .map_err(|error| AppError::Internal(error.to_string()))?,
            ),
            other => {
                return Err(AppError::Internal(format!("未知的快照条目类型: {other}")));
            }
        }
    }
    let next_cursor = has_more.then(|| format!("v2.{snapshot_id}.{}", after + take as i64));
    Ok(SnapshotPage {
        snapshot_id,
        high_water,
        expires_at,
        next_cursor,
        has_more,
        nodes,
        collections,
        members,
    })
}

fn resolved_asset(row: &sqlx::sqlite::SqliteRow) -> Result<ResolvedAsset, sqlx::Error> {
    Ok(ResolvedAsset {
        id: row.try_get("id")?,
        file_id: row.try_get("file_id")?,
        motion_file_id: row.try_get("motion_file_id")?,
    })
}

async fn resolve_visible_asset(
    tx: &mut Transaction<'_, Sqlite>,
    owner_id: &str,
    asset_id: &str,
) -> Result<Option<ResolvedAsset>, AppError> {
    let row = sqlx::query(
        "SELECT m.id, m.file_id, m.motion_file_id
         FROM media_assets m
         JOIN files f ON f.id = m.file_id AND f.space = 'default'
         WHERE m.id = ? AND m.owner_id = ?
           AND EXISTS (
               SELECT 1 FROM ordinary_nodes n
               WHERE n.owner_id = m.owner_id AND n.file_id = m.file_id
                 AND n.kind = 'file'
           )",
    )
    .bind(asset_id)
    .bind(owner_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(database_error)?;
    row.as_ref()
        .map(resolved_asset)
        .transpose()
        .map_err(database_error)
}

async fn resolve_visible_asset_by_content(
    tx: &mut Transaction<'_, Sqlite>,
    owner_id: &str,
    checksum_sha256: &str,
    size_bytes: i64,
) -> Result<Option<ResolvedAsset>, AppError> {
    let row = sqlx::query(
        "SELECT m.id, m.file_id, m.motion_file_id
         FROM media_assets m
         JOIN files f ON f.id = m.file_id AND f.space = 'default'
         JOIN blobs b ON b.id = f.blob_id
         WHERE m.owner_id = ? AND b.checksum_sha256 = ? AND b.size_bytes = ?
           AND EXISTS (
               SELECT 1 FROM ordinary_nodes n
               WHERE n.owner_id = m.owner_id AND n.file_id = m.file_id
                 AND n.kind = 'file'
           )
         ORDER BY m.created_at, m.id
         LIMIT 1",
    )
    .bind(owner_id)
    .bind(checksum_sha256)
    .bind(size_bytes)
    .fetch_optional(&mut **tx)
    .await
    .map_err(database_error)?;
    row.as_ref()
        .map(resolved_asset)
        .transpose()
        .map_err(database_error)
}

async fn resolve_visible_asset_by_file(
    tx: &mut Transaction<'_, Sqlite>,
    owner_id: &str,
    file_id: &str,
) -> Result<Option<ResolvedAsset>, AppError> {
    let row = sqlx::query(
        "SELECT m.id, m.file_id, m.motion_file_id
         FROM media_assets m
         JOIN files f ON f.id = m.file_id AND f.space = 'default'
         WHERE m.owner_id = ? AND m.file_id = ?
           AND EXISTS (
               SELECT 1 FROM ordinary_nodes n
               WHERE n.owner_id = m.owner_id AND n.file_id = m.file_id
                 AND n.kind = 'file'
           )
         ORDER BY m.created_at, m.id
         LIMIT 1",
    )
    .bind(owner_id)
    .bind(file_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(database_error)?;
    row.as_ref()
        .map(resolved_asset)
        .transpose()
        .map_err(database_error)
}

async fn asset_references(
    tx: &mut Transaction<'_, Sqlite>,
    owner_id: &str,
    asset_id: &str,
) -> Result<AssetReferences, AppError> {
    let rows = sqlx::query(
        "WITH RECURSIVE paths(id,path,version,role,parent_id) AS (
            SELECT n.id,n.name,n.version,CASE WHEN n.file_id=m.file_id THEN 'original' ELSE 'motion' END,n.parent_id
            FROM media_assets m JOIN ordinary_nodes n ON n.owner_id=m.owner_id
            WHERE m.id=?1 AND m.owner_id=?2 AND (n.file_id=m.file_id OR EXISTS (
              SELECT 1 FROM live_photo_groups g JOIN ordinary_nodes i ON i.id=g.image_node_id
              WHERE i.file_id=m.file_id AND g.motion_node_id=n.id AND g.owner_id=m.owner_id
              AND n.file_id=m.motion_file_id
            ))
            UNION ALL
            SELECT p.id,n.name||'/'||p.path,p.version,p.role,n.parent_id
            FROM paths p JOIN ordinary_nodes n ON n.id=p.parent_id AND n.owner_id=?2
         )
         SELECT id,path,version,role FROM paths WHERE parent_id IS NULL ORDER BY id"
    ).bind(asset_id).bind(owner_id).fetch_all(&mut **tx).await.map_err(database_error)?;
    let references = rows
        .into_iter()
        .map(|row| AssetReference {
            node_id: row.get("id"),
            path: row.get("path"),
            version: row.get("version"),
            role: row.get("role"),
        })
        .collect::<Vec<_>>();
    if !references.iter().any(|item| item.role == "original") {
        return Err(AppError::NotFound("媒体不存在".into()));
    }
    let revision = hex::encode(sha2::Sha256::digest(
        serde_json::to_vec(&references).map_err(|e| AppError::Internal(e.to_string()))?,
    ));
    Ok(AssetReferences {
        asset_id: asset_id.into(),
        revision,
        references,
    })
}

async fn change_membership(
    tx: &mut Transaction<'_, Sqlite>,
    owner_id: &str,
    collection_id: &str,
    asset_id: &str,
    add: bool,
    now: DateTime<Utc>,
) -> Result<(), AppError> {
    let removed = if add {
        sqlx::query(
            "INSERT OR IGNORE INTO collection_assets(collection_id, asset_id, added_at)
             VALUES (?, ?, ?)",
        )
        .bind(collection_id)
        .bind(asset_id)
        .bind(now)
        .execute(&mut **tx)
        .await
        .map_err(database_error)?
        .rows_affected()
    } else {
        sqlx::query("DELETE FROM collection_assets WHERE collection_id=? AND asset_id=?")
            .bind(collection_id)
            .bind(asset_id)
            .execute(&mut **tx)
            .await
            .map_err(database_error)?
            .rows_affected()
    };
    if removed > 0 {
        sqlx::query("UPDATE collections SET updated_at = ? WHERE id = ?")
            .bind(now)
            .bind(collection_id)
            .execute(&mut **tx)
            .await
            .map_err(database_error)?;
        let seq = next_seq(tx, owner_id, now).await?;
        let collection = collection_in_tx(tx, owner_id, collection_id).await?;
        record_change(
            tx,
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
    }

    Ok(())
}

async fn collection_in_tx(
    tx: &mut Transaction<'_, Sqlite>,
    owner_id: &str,
    collection_id: &str,
) -> Result<Collection, AppError> {
    let row = sqlx::query(
        "SELECT c.*, (SELECT COUNT(*) FROM visible_collection_assets ci WHERE ci.collection_id = c.id) AS item_count
         FROM collections c WHERE c.id = ? AND c.owner_id = ?",
    )
    .bind(collection_id)
    .bind(owner_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(database_error)?
    .ok_or_else(|| AppError::NotFound("集合不存在".to_string()))?;
    row_to_collection(&row).map_err(database_error)
}

async fn ensure_collection(
    tx: &mut Transaction<'_, Sqlite>,
    owner_id: &str,
    collection_id: &str,
) -> Result<(), AppError> {
    let exists: Option<i64> =
        sqlx::query_scalar("SELECT 1 FROM collections WHERE id = ? AND owner_id = ?")
            .bind(collection_id)
            .bind(owner_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(database_error)?;
    if exists.is_none() {
        return Err(AppError::NotFound("集合不存在".to_string()));
    }
    Ok(())
}

fn database_error(error: sqlx::Error) -> AppError {
    tracing::error!(%error, "SQLite 操作失败");
    AppError::Internal("数据存储操作失败".to_string())
}

fn map_write_error(error: sqlx::Error, conflict_message: &str) -> AppError {
    if let sqlx::Error::Database(database) = &error
        && database.is_unique_violation()
    {
        return AppError::Conflict(conflict_message.to_string());
    }
    database_error(error)
}

fn node_entity_type(space: NodeSpace) -> &'static str {
    match space {
        NodeSpace::Default => "node",
        NodeSpace::Private => "vault_node",
    }
}

fn applied_node(result: SyncApplyResult) -> Result<Node, AppError> {
    match result {
        SyncApplyResult::Applied { node } => Ok(node),
        SyncApplyResult::Conflict { message, .. } => Err(AppError::Conflict(message)),
        SyncApplyResult::Rejected { code, message } if code == "not_found" => {
            Err(AppError::NotFound(message))
        }
        SyncApplyResult::Rejected { message, .. } => Err(AppError::BadRequest(message)),
        SyncApplyResult::Duplicate { .. } => Err(AppError::Internal("意外的命令结果".into())),
    }
}

async fn create_folder_in_tx(
    tx: &mut Transaction<'_, Sqlite>,
    owner_id: &str,
    space: NodeSpace,
    node_id: &str,
    parent_id: Option<&str>,
    name: &str,
    now: DateTime<Utc>,
) -> Result<Node, AppError> {
    validate_parent(tx, owner_id, parent_id, space).await?;
    let seq = next_seq(tx, owner_id, now).await?;
    let node = Node {
        id: node_id.to_string(),
        owner_id: owner_id.to_string(),
        parent_id: parent_id.map(ToOwned::to_owned),
        space,
        name: clean_name(name),
        kind: NodeKind::Folder,
        size_bytes: 0,
        mime_type: "inode/directory".to_string(),
        current_version_id: None,
        version: 1,
        change_seq: seq,
        in_trash: false,
        created_at: now,
        updated_at: now,
    };
    insert_node(tx, &node, &name_key(&node.name)).await?;
    record_change(
        tx,
        owner_id,
        seq,
        node_entity_type(space),
        &node.id,
        "create",
        node.version,
        Some(&node),
        now,
    )
    .await?;

    Ok(node)
}

async fn apply_create_folder(
    tx: &mut Transaction<'_, Sqlite>,
    owner_id: &str,
    mutation: &SyncMutation,
    now: DateTime<Utc>,
) -> Result<SyncApplyResult, AppError> {
    if let Some(existing) = node_in_tx(tx, owner_id, &mutation.node_id, true).await? {
        return Ok(SyncApplyResult::Conflict {
            message: "节点标识已被占用".to_string(),
            node: Some(existing),
        });
    }
    match create_folder_in_tx(
        tx,
        owner_id,
        NodeSpace::Default,
        &mutation.node_id,
        mutation.parent_id.as_deref(),
        mutation.name.as_deref().unwrap_or("untitled"),
        now,
    )
    .await
    {
        Ok(node) => Ok(SyncApplyResult::Applied { node }),
        Err(AppError::Conflict(message)) => Ok(SyncApplyResult::Conflict {
            message,
            node: None,
        }),
        Err(error @ (AppError::BadRequest(_) | AppError::NotFound(_))) => {
            Ok(SyncApplyResult::Rejected {
                code: error.code().into(),
                message: error.to_string(),
            })
        }
        Err(error) => Err(error),
    }
}

async fn apply_update_node(
    tx: &mut Transaction<'_, Sqlite>,
    owner_id: &str,
    space: NodeSpace,
    mutation: &SyncMutation,
    now: DateTime<Utc>,
) -> Result<SyncApplyResult, AppError> {
    let current = node_in_tx(tx, owner_id, &mutation.node_id, false).await?;
    let Some(current) = current else {
        return Ok(SyncApplyResult::Rejected {
            code: "not_found".to_string(),
            message: "节点不存在".to_string(),
        });
    };
    if current.space != space {
        return Ok(SyncApplyResult::Rejected {
            code: "not_found".to_string(),
            message: "节点不存在".to_string(),
        });
    }
    if mutation
        .base_version
        .is_some_and(|version| version != current.version)
    {
        return Ok(SyncApplyResult::Conflict {
            message: "节点版本已变化".to_string(),
            node: Some(current),
        });
    }
    let rename = mutation.operation == "rename";
    if (rename || mutation.name.is_some())
        && mutation
            .name
            .as_deref()
            .is_none_or(|name| name.trim().is_empty())
    {
        return Ok(SyncApplyResult::Rejected {
            code: "bad_request".to_string(),
            message: "重命名必须提供名称".to_string(),
        });
    }
    if !rename && current.kind == NodeKind::Folder {
        if let Err(error) =
            validate_parent(tx, owner_id, mutation.parent_id.as_deref(), space).await
        {
            return Ok(SyncApplyResult::Rejected {
                code: error.code().to_string(),
                message: error.to_string(),
            });
        }
        if let Some(parent_id) = mutation.parent_id.as_deref() {
            let cycle: Option<i64> = sqlx::query_scalar(
                "WITH RECURSIVE ancestors(id) AS (
                    SELECT ?1
                    UNION ALL
                    SELECT n.parent_id FROM nodes n JOIN ancestors a ON n.id = a.id
                    WHERE n.parent_id IS NOT NULL
                 )
                 SELECT 1 FROM ancestors WHERE id = ?2 LIMIT 1",
            )
            .bind(parent_id)
            .bind(&mutation.node_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(database_error)?;
            if cycle.is_some() {
                return Ok(SyncApplyResult::Rejected {
                    code: "bad_request".to_string(),
                    message: "不能移动到自身或子目录".to_string(),
                });
            }
        }
    } else if !rename
        && let Err(error) =
            validate_parent(tx, owner_id, mutation.parent_id.as_deref(), space).await
    {
        return Ok(SyncApplyResult::Rejected {
            code: error.code().to_string(),
            message: error.to_string(),
        });
    }
    let seq = next_seq(tx, owner_id, now).await?;
    let new_name = mutation
        .name
        .as_deref()
        .map(clean_name)
        .unwrap_or_else(|| current.name.clone());
    let parent_id = if rename {
        current.parent_id.as_deref()
    } else {
        mutation.parent_id.as_deref()
    };
    let update = if rename {
        sqlx::query(
            "UPDATE nodes SET name = ?, name_key = ?, version = version + 1,
                    change_seq = ?, updated_at = ? WHERE id = ? AND owner_id = ?",
        )
        .bind(&new_name)
        .bind(name_key(&new_name))
        .bind(seq)
        .bind(now)
        .bind(&mutation.node_id)
        .bind(owner_id)
        .execute(&mut **tx)
        .await
    } else {
        sqlx::query(
            "UPDATE nodes SET parent_id = ?, name = ?, name_key = ?, version = version + 1,
                    change_seq = ?, updated_at = ? WHERE id = ? AND owner_id = ?",
        )
        .bind(parent_id)
        .bind(&new_name)
        .bind(name_key(&new_name))
        .bind(seq)
        .bind(now)
        .bind(&mutation.node_id)
        .bind(owner_id)
        .execute(&mut **tx)
        .await
    };
    if let Err(error) = update {
        if let sqlx::Error::Database(database) = &error
            && database.is_unique_violation()
        {
            return Ok(SyncApplyResult::Conflict {
                message: "同级目录已存在同名项目".to_string(),
                node: Some(current),
            });
        }
        return Err(database_error(error));
    }
    let updated = node_in_tx(tx, owner_id, &mutation.node_id, false)
        .await?
        .ok_or_else(|| AppError::NotFound("节点不存在".to_string()))?;
    record_change(
        tx,
        owner_id,
        seq,
        node_entity_type(space),
        &updated.id,
        "update",
        updated.version,
        Some(&updated),
        now,
    )
    .await?;
    Ok(SyncApplyResult::Applied { node: updated })
}

async fn trash_in_tx(
    tx: &mut Transaction<'_, Sqlite>,
    owner_id: &str,
    space: NodeSpace,
    node_ids: &[String],
    now: DateTime<Utc>,
) -> Result<Vec<Node>, AppError> {
    let mut roots = Vec::new();
    for node_id in node_ids {
        let existing = node_in_tx(tx, owner_id, node_id, false).await?;
        if !existing.is_some_and(|node| node.space == space) {
            continue;
        }
        let ids: Vec<String> = sqlx::query_scalar(
                "WITH RECURSIVE subtree(id) AS (
                    SELECT id FROM nodes WHERE id = ?1 AND owner_id = ?2 AND space = ?3 AND in_trash = 0
                    UNION ALL
                    SELECT n.id FROM nodes n JOIN subtree s ON n.parent_id = s.id
                    WHERE n.in_trash = 0 AND n.space = ?3
                 )
                 SELECT id FROM subtree",
            )
            .bind(node_id)
            .bind(owner_id)
            .bind(space.as_str())
            .fetch_all(&mut **tx)
            .await
            .map_err(database_error)?;
        for id in ids {
            let seq = next_seq(tx, owner_id, now).await?;
            sqlx::query(
                "UPDATE nodes
                     SET in_trash = 1, trashed_at = ?, trash_root_id = ?, version = version + 1,
                         change_seq = ?, updated_at = ?
                     WHERE id = ? AND owner_id = ? AND space = ?",
            )
            .bind(now)
            .bind(node_id)
            .bind(seq)
            .bind(now)
            .bind(&id)
            .bind(owner_id)
            .bind(space.as_str())
            .execute(&mut **tx)
            .await
            .map_err(database_error)?;
            sqlx::query(
                "UPDATE image_publications
                     SET status = 'revoked', revoked_at = ?
                     WHERE node_id = ? AND owner_id = ? AND revoked_at IS NULL",
            )
            .bind(now)
            .bind(&id)
            .bind(owner_id)
            .execute(&mut **tx)
            .await
            .map_err(database_error)?;
            let node = node_in_tx(tx, owner_id, &id, true)
                .await?
                .ok_or_else(|| AppError::NotFound("节点不存在".to_string()))?;
            record_change(
                tx,
                owner_id,
                seq,
                node_entity_type(node.space),
                &id,
                "update",
                node.version,
                Some(&node),
                now,
            )
            .await?;
        }
        if let Some(root) = node_in_tx(tx, owner_id, node_id, true).await? {
            roots.push(root);
        }
    }

    Ok(roots)
}

async fn apply_delete_node(
    tx: &mut Transaction<'_, Sqlite>,
    owner_id: &str,
    mutation: &SyncMutation,
    now: DateTime<Utc>,
) -> Result<SyncApplyResult, AppError> {
    let current = node_in_tx(tx, owner_id, &mutation.node_id, false).await?;
    let Some(current) = current else {
        return Ok(SyncApplyResult::Rejected {
            code: "not_found".to_string(),
            message: "节点不存在".to_string(),
        });
    };
    if current.space != NodeSpace::Default {
        return Ok(SyncApplyResult::Rejected {
            code: "not_found".to_string(),
            message: "节点不存在".to_string(),
        });
    }
    if mutation
        .base_version
        .is_some_and(|version| version != current.version)
    {
        return Ok(SyncApplyResult::Conflict {
            message: "节点版本已变化".to_string(),
            node: Some(current),
        });
    }
    trash_in_tx(
        tx,
        owner_id,
        NodeSpace::Default,
        std::slice::from_ref(&mutation.node_id),
        now,
    )
    .await?;
    let root = node_in_tx(tx, owner_id, &mutation.node_id, true)
        .await?
        .ok_or_else(|| AppError::NotFound("节点不存在".to_string()))?;
    Ok(SyncApplyResult::Applied { node: root })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn consolidated_schema_initializes_fresh_database_idempotently() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("rdrive.db");

        let store = SqliteStore::connect(&path).await.unwrap();
        let version: String =
            sqlx::query_scalar("SELECT value FROM schema_meta WHERE key = 'schema_version'")
                .fetch_one(store.pool())
                .await
                .unwrap();
        assert_eq!(version, "17");
        for table in [
            "blobs",
            "media_derivatives",
            "upload_sessions",
            "user_avatars",
        ] {
            let column: Option<String> = sqlx::query_scalar(&format!(
                "SELECT name FROM pragma_table_info('{table}') WHERE name = 'storage_id'"
            ))
            .fetch_optional(store.pool())
            .await
            .unwrap();
            assert_eq!(column.as_deref(), Some("storage_id"));
        }
        for table in ["files", "live_photo_groups", "user_avatars"] {
            let exists: Option<String> = sqlx::query_scalar(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?",
            )
            .bind(table)
            .fetch_optional(store.pool())
            .await
            .unwrap();
            assert_eq!(exists.as_deref(), Some(table));
        }
        store.pool().close().await;

        let reopened = SqliteStore::connect(&path).await.unwrap();
        let version: String =
            sqlx::query_scalar("SELECT value FROM schema_meta WHERE key = 'schema_version'")
                .fetch_one(reopened.pool())
                .await
                .unwrap();
        assert_eq!(version, "17");
        let violations = sqlx::query("PRAGMA foreign_key_check")
            .fetch_all(reopened.pool())
            .await
            .unwrap();
        assert!(violations.is_empty());
    }

    #[tokio::test]
    async fn storage_settings_persist_and_track_existing_s3_objects() {
        let directory = tempfile::tempdir().unwrap();
        let store = SqliteStore::connect(directory.path().join("rdrive.db"))
            .await
            .unwrap();
        assert!(store.storage_settings().await.unwrap().is_none());
        assert!(!store.storage_has_objects("s3").await.unwrap());
        let settings = StorageSettings {
            backend: rdrive_application::StorageBackend::S3,
            s3: Some(rdrive_application::S3StorageSettings {
                endpoint: "http://127.0.0.1:9000".to_string(),
                region: "us-east-1".to_string(),
                bucket: "rdrive".to_string(),
                prefix: "objects".to_string(),
                access_key: "access".to_string(),
                secret_key: "secret".to_string(),
            }),
        };
        let saved = store
            .save_storage_settings(&settings, Utc::now())
            .await
            .unwrap();
        let loaded = store.storage_settings().await.unwrap().unwrap();
        assert_eq!(loaded.settings, settings);
        assert_eq!(loaded.updated_at, saved.updated_at);

        sqlx::query(
            "INSERT INTO blobs(
                 id, storage_id, storage_key, size_bytes, checksum_sha256,
                 ref_count, state, created_at
             ) VALUES ('s3-blob', 's3', 'blobs/s3', 0, ?, 0, 'active', ?)",
        )
        .bind("0".repeat(64))
        .bind(Utc::now())
        .execute(store.pool())
        .await
        .unwrap();
        assert!(store.storage_has_objects("s3").await.unwrap());
    }

    fn test_job(kind: &str, dedupe_key: Option<&str>) -> NewJob {
        NewJob {
            kind: kind.to_string(),
            payload: "{}".to_string(),
            dedupe_key: dedupe_key.map(ToOwned::to_owned),
            input_version: None,
            max_attempts: 3,
            run_after: Utc::now(),
        }
    }

    #[tokio::test]
    async fn job_leases_are_exclusive_and_stale_tokens_cannot_finalize() {
        let directory = tempfile::tempdir().unwrap();
        let store = SqliteStore::connect(directory.path().join("rdrive.db"))
            .await
            .unwrap();
        let now = Utc::now();
        let mut job = test_job("lease_test", None);
        job.run_after = now;
        let job_id = store.enqueue_job(&job, now).await.unwrap();
        let first = store
            .claim_jobs("lease_test", "worker-a", 1, 60, now)
            .await
            .unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].id, job_id);
        assert_eq!(first[0].attempt, 1);
        assert!(
            store
                .claim_jobs(
                    "lease_test",
                    "worker-b",
                    1,
                    60,
                    now + chrono::Duration::seconds(30)
                )
                .await
                .unwrap()
                .is_empty(),
            "a live lease must not be claimed twice"
        );
        assert!(
            store
                .renew_job_lease(
                    &job_id,
                    &first[0].lease_token,
                    60,
                    now + chrono::Duration::seconds(30)
                )
                .await
                .unwrap()
        );
        assert!(
            store
                .claim_jobs(
                    "lease_test",
                    "worker-b",
                    1,
                    60,
                    now + chrono::Duration::seconds(80)
                )
                .await
                .unwrap()
                .is_empty(),
            "renewal should move the expiry"
        );
        let second = store
            .claim_jobs(
                "lease_test",
                "worker-b",
                1,
                60,
                now + chrono::Duration::seconds(91),
            )
            .await
            .unwrap();
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].attempt, 2);
        assert_ne!(second[0].lease_token, first[0].lease_token);
        assert!(
            !store
                .complete_job(
                    &job_id,
                    &first[0].lease_token,
                    now + chrono::Duration::seconds(92)
                )
                .await
                .unwrap(),
            "a stale worker must not complete the new lease"
        );
        assert_eq!(
            store
                .fail_job(
                    &job_id,
                    &first[0].lease_token,
                    false,
                    "stale",
                    now + chrono::Duration::seconds(92)
                )
                .await
                .unwrap(),
            None
        );
        assert!(
            store
                .complete_job(
                    &job_id,
                    &second[0].lease_token,
                    now + chrono::Duration::seconds(93)
                )
                .await
                .unwrap()
        );
        let jobs = store.list_jobs(Some("succeeded"), 10, 0).await.unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].progress, 100);
        assert!(jobs[0].finished_at.is_some());
    }

    #[tokio::test]
    async fn job_retries_back_off_and_stop_at_max_attempts_while_deduplicating() {
        let directory = tempfile::tempdir().unwrap();
        let store = SqliteStore::connect(directory.path().join("rdrive.db"))
            .await
            .unwrap();
        let now = Utc::now();
        let mut job = test_job("retry_test", Some("same-key"));
        job.run_after = now;
        let first_id = store.enqueue_job(&job, now).await.unwrap();
        let second_id = store.enqueue_job(&job, now).await.unwrap();
        assert_eq!(first_id, second_id, "active jobs must share one dedupe key");
        let first = store
            .claim_jobs("retry_test", "worker", 1, 60, now)
            .await
            .unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(
            store
                .fail_job(&first_id, &first[0].lease_token, true, "temporary", now)
                .await
                .unwrap()
                .as_deref(),
            Some("retry_wait")
        );
        assert!(
            store
                .claim_jobs(
                    "retry_test",
                    "worker",
                    1,
                    60,
                    now + chrono::Duration::seconds(10)
                )
                .await
                .unwrap()
                .is_empty(),
            "retry must respect backoff"
        );
        let second = store
            .claim_jobs(
                "retry_test",
                "worker",
                1,
                60,
                now + chrono::Duration::seconds(31),
            )
            .await
            .unwrap();
        assert_eq!(second[0].attempt, 2);
        assert_eq!(
            store
                .fail_job(
                    &first_id,
                    &second[0].lease_token,
                    true,
                    "temporary",
                    now + chrono::Duration::seconds(31),
                )
                .await
                .unwrap()
                .as_deref(),
            Some("retry_wait")
        );
        let third = store
            .claim_jobs(
                "retry_test",
                "worker",
                1,
                60,
                now + chrono::Duration::seconds(92),
            )
            .await
            .unwrap();
        assert_eq!(third[0].attempt, 3);
        assert_eq!(
            store
                .fail_job(
                    &first_id,
                    &third[0].lease_token,
                    true,
                    "still failing",
                    now + chrono::Duration::seconds(92),
                )
                .await
                .unwrap()
                .as_deref(),
            Some("failed")
        );
        let replacement = store.enqueue_job(&job, now).await.unwrap();
        assert_ne!(
            replacement, first_id,
            "terminal jobs release the dedupe key"
        );
    }

    #[tokio::test]
    async fn outbox_records_owned_changes_with_monotonic_cursors() {
        let directory = tempfile::tempdir().unwrap();
        let store = SqliteStore::connect(directory.path().join("rdrive.db"))
            .await
            .unwrap();
        let now = Utc::now();
        for (id, name) in [("owner-a", "a"), ("owner-b", "b")] {
            sqlx::query(
                "INSERT INTO users(
                    id, username, password_hash, quota_bytes, used_bytes, reserved_bytes, created_at
                 ) VALUES (?, ?, 'hash', 1000, 0, 0, ?)",
            )
            .bind(id)
            .bind(name)
            .bind(now)
            .execute(store.pool())
            .await
            .unwrap();
        }
        sqlx::query(
            "INSERT INTO nodes(
                id, owner_id, name, name_key, kind, created_at, updated_at
             ) VALUES ('node-a', 'owner-a', 'a.txt', 'a.txt', 'file', ?, ?)",
        )
        .bind(now)
        .bind(now)
        .execute(store.pool())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO blobs(
                id, storage_key, size_bytes, checksum_sha256, ref_count, created_at, owner_id
             ) VALUES ('blob-a', 'key-a', 1, 'abc', 1, ?, 'owner-a')",
        )
        .bind(now)
        .execute(store.pool())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO files(
                id, owner_id, blob_id, size_bytes, mime_type, name, created_at, updated_at
             ) VALUES ('file-a', 'owner-a', 'blob-a', 1, 'image/jpeg', 'a.jpg', ?, ?)",
        )
        .bind(now)
        .bind(now)
        .execute(store.pool())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO media_assets(
                id, owner_id, file_id, asset_kind, created_at, processing_status, updated_at
             ) VALUES ('asset-a', 'owner-a', 'file-a', 'image', ?, 'pending', ?)",
        )
        .bind(now)
        .bind(now)
        .execute(store.pool())
        .await
        .unwrap();
        let inserted = store.events_after("owner-a", 0, 100).await.unwrap();
        assert_eq!(inserted.len(), 2);
        assert_eq!(inserted[0].kind, "node");
        assert_eq!(inserted[0].payload["op"], "insert");
        assert_eq!(inserted[1].kind, "media_asset");
        assert!(inserted[0].seq < inserted[1].seq);

        sqlx::query(
            "UPDATE media_assets SET processing_status = 'ready', updated_at = ? WHERE id = 'asset-a'",
        )
        .bind(now)
        .execute(store.pool())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO nodes(
                id, owner_id, name, name_key, kind, created_at, updated_at
             ) VALUES ('node-b', 'owner-b', 'b.txt', 'b.txt', 'file', ?, ?)",
        )
        .bind(now)
        .bind(now)
        .execute(store.pool())
        .await
        .unwrap();
        let after_insert = inserted.last().unwrap().seq;
        let updated = store
            .events_after("owner-a", after_insert, 100)
            .await
            .unwrap();
        assert_eq!(updated.len(), 1);
        assert_eq!(updated[0].kind, "media_asset");
        assert_eq!(updated[0].payload["processing_status"], "ready");
        assert_eq!(
            store.latest_event_seq("owner-a").await.unwrap(),
            updated[0].seq
        );
        assert!(
            store
                .events_after("owner-b", 0, 100)
                .await
                .unwrap()
                .iter()
                .all(|event| event.aggregate_id != "node-a")
        );
    }
}
