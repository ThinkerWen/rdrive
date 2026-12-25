use std::{collections::HashSet, path::Path, str::FromStr, time::Duration};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use rdrive_application::{
    ApiTokenRecord, CleanupReport, CompletedMediaProcessing, DriveStore, MediaProcessingJob,
    NewBlob, NewImagePublication, StorageSettings, StoredDerivative, StoredImagePublication,
    StoredImagebedRequest, StoredStorageSettings, StoredUserAvatar, SyncApplyResult, SyncMutation,
    UploadCheck, UploadFinalizeResult,
};
use rdrive_domain::{
    AccessLink, AppError, Blob, BlobLocator, Collection, Device, FileInfo, MediaAsset,
    MediaDuplicateItem, MediaMetadata, MediaMetadataView, MediaSearchFilter, Node, NodeKind,
    NodeSpace, SyncChange, SyncProfile, UploadConflictPolicy, UploadPart, UploadSession, User,
    clean_name, media_kind, name_key,
};
use sqlx::{
    Connection, QueryBuilder, Row, Sqlite, SqlitePool, Transaction,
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
        sqlx::raw_sql(include_str!("../../../migrations/0001_init.sql"))
            .execute(&pool)
            .await
            .map_err(database_error)?;
        let schema_version: Option<String> =
            sqlx::query_scalar("SELECT value FROM schema_meta WHERE key = 'schema_version'")
                .fetch_optional(&pool)
                .await
                .map_err(database_error)?;
        let schema_version = schema_version
            .as_deref()
            .and_then(|value| value.parse::<i64>().ok())
            .unwrap_or(1);
        if schema_version < 2 {
            let mut tx = pool.begin().await.map_err(database_error)?;
            sqlx::raw_sql(include_str!("../../../migrations/0002_vault_and_music.sql"))
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
            tx.commit().await.map_err(database_error)?;
        }
        if schema_version < 3 {
            let mut tx = pool.begin().await.map_err(database_error)?;
            sqlx::raw_sql(include_str!("../../../migrations/0003_upload_dedup.sql"))
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
            tx.commit().await.map_err(database_error)?;
        }
        if schema_version < 4 {
            let mut tx = pool.begin().await.map_err(database_error)?;
            sqlx::raw_sql(include_str!(
                "../../../migrations/0004_media_derivatives.sql"
            ))
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            tx.commit().await.map_err(database_error)?;
        }
        if schema_version < 5 {
            let mut tx = pool.begin().await.map_err(database_error)?;
            sqlx::raw_sql(include_str!("../../../migrations/0005_media_metadata.sql"))
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
            tx.commit().await.map_err(database_error)?;
        }
        if schema_version < 6 {
            let mut tx = pool.begin().await.map_err(database_error)?;
            sqlx::raw_sql(include_str!(
                "../../../migrations/0006_storage_backends.sql"
            ))
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            tx.commit().await.map_err(database_error)?;
        }
        if schema_version < 7 {
            let mut tx = pool.begin().await.map_err(database_error)?;
            sqlx::raw_sql(include_str!("../../../migrations/0007_app_settings.sql"))
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
            tx.commit().await.map_err(database_error)?;
        }
        if schema_version < 8 {
            let mut tx = pool.begin().await.map_err(database_error)?;
            sqlx::raw_sql(include_str!("../../../migrations/0008_imagebed.sql"))
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
            tx.commit().await.map_err(database_error)?;
        }
        if schema_version < 9 {
            let mut tx = pool.begin().await.map_err(database_error)?;
            sqlx::raw_sql(include_str!("../../../migrations/0009_video_posters.sql"))
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
            tx.commit().await.map_err(database_error)?;
        }
        if schema_version < 10 {
            let mut connection = pool.acquire().await.map_err(database_error)?;
            sqlx::query("PRAGMA foreign_keys = OFF")
                .execute(&mut *connection)
                .await
                .map_err(database_error)?;
            let migration: Result<(), AppError> = async {
                let mut tx = connection.begin().await.map_err(database_error)?;
                sqlx::raw_sql(include_str!("../../../migrations/0010_global_files.sql"))
                    .execute(&mut *tx)
                    .await
                    .map_err(database_error)?;
                tx.commit().await.map_err(database_error)?;
                let violations = sqlx::query("PRAGMA foreign_key_check")
                    .fetch_all(&mut *connection)
                    .await
                    .map_err(database_error)?;
                if !violations.is_empty() {
                    return Err(AppError::Internal(format!(
                        "数据库迁移后存在 {} 条外键冲突",
                        violations.len()
                    )));
                }
                Ok(())
            }
            .await;
            let restored = sqlx::query("PRAGMA foreign_keys = ON")
                .execute(&mut *connection)
                .await;
            restored.map_err(database_error)?;
            migration?;
        }
        if schema_version < 11 {
            let mut tx = pool.begin().await.map_err(database_error)?;
            sqlx::raw_sql(include_str!(
                "../../../migrations/0011_hide_imagebed_folder.sql"
            ))
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            tx.commit().await.map_err(database_error)?;
        }
        if schema_version < 12 {
            let mut tx = pool.begin().await.map_err(database_error)?;
            sqlx::raw_sql(include_str!(
                "../../../migrations/0012_live_photo_groups.sql"
            ))
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            tx.commit().await.map_err(database_error)?;
        }
        if schema_version < 13 {
            let mut tx = pool.begin().await.map_err(database_error)?;
            sqlx::raw_sql(include_str!("../../../migrations/0013_user_avatars.sql"))
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
            tx.commit().await.map_err(database_error)?;
        }
        Ok(Self { pool })
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }
}

impl SqliteStore {
    async fn query_media(
        &self,
        owner_id: &str,
        filter: &MediaSearchFilter,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<MediaAsset>, AppError> {
        let mut query = QueryBuilder::<Sqlite>::new(
            "SELECT m.id, m.owner_id, n.id AS primary_file_id, m.asset_kind, m.capture_time,
                    m.created_at, n.name, n.size_bytes, n.mime_type,
                    m.subtype,
                    (
                        SELECT mn.id FROM nodes mn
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
                                  SELECT 1 FROM nodes mn
                                  WHERE mn.file_id = m.motion_file_id AND mn.in_trash = 0
                              )
                          )
                    ), '') AS available_profiles
             FROM media_assets m
             JOIN files f ON f.id = m.file_id AND f.space = 'default'
             JOIN nodes n ON n.id = (
                 SELECT n2.id FROM nodes n2
                 WHERE n2.file_id = m.file_id AND n2.owner_id = m.owner_id
                   AND n2.space = 'default' AND n2.in_trash = 0 AND n2.kind = 'file'
                   AND NOT EXISTS (
                       SELECT 1 FROM image_publications p
                       WHERE p.node_id = n2.id
                   )
                 ORDER BY n2.created_at, n2.id
                 LIMIT 1
             )
             LEFT JOIN media_metadata md ON md.asset_id = m.id
             WHERE m.owner_id = ",
        );
        query.push_bind(owner_id);
        if let Some(kind) = filter
            .asset_kind
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            query.push(" AND m.asset_kind = ").push_bind(kind);
        }
        if let Some(search) = filter
            .query
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            let pattern = format!("%{}%", search.to_lowercase());
            query
                .push(
                    " AND (EXISTS ( \
                        SELECT 1 FROM nodes sn \
                        WHERE sn.file_id = m.file_id AND sn.owner_id = m.owner_id \
                          AND sn.space = 'default' AND sn.in_trash = 0 AND sn.kind = 'file' \
                          AND NOT EXISTS ( \
                              SELECT 1 FROM image_publications sp WHERE sp.node_id = sn.id \
                          ) \
                          AND LOWER(sn.name) LIKE ",
                )
                .push_bind(pattern.clone())
                .push(") ")
                .push(
                    " OR (md.status = 'ready' AND ( \
                       LOWER(COALESCE(json_extract(md.metadata_json, '$.creator'), '')) LIKE ",
                )
                .push_bind(pattern.clone())
                .push(
                    " OR LOWER(COALESCE(json_extract(md.metadata_json, '$.make'), '')) LIKE ",
                )
                .push_bind(pattern.clone())
                .push(
                    " OR LOWER(COALESCE(json_extract(md.metadata_json, '$.model'), '')) LIKE ",
                )
                .push_bind(pattern.clone())
                .push(
                    " OR LOWER(COALESCE(json_extract(md.metadata_json, '$.lens_model'), '')) LIKE ",
                )
                .push_bind(pattern.clone())
                .push(
                    " OR LOWER(COALESCE(json_extract(md.metadata_json, '$.artist'), '')) LIKE ",
                )
                .push_bind(pattern.clone())
                .push(
                    " OR LOWER(COALESCE(json_extract(md.metadata_json, '$.album'), '')) LIKE ",
                )
                .push_bind(pattern.clone())
                .push(
                    " OR LOWER(COALESCE(json_extract(md.metadata_json, '$.title'), '')) LIKE ",
                )
                .push_bind(pattern.clone())
                .push(
                    " OR LOWER(COALESCE(json_extract(md.metadata_json, '$.description'), '')) LIKE ",
                )
                .push_bind(pattern)
                .push(")))");
        }
        if let Some(from) = filter.from {
            query
                .push(" AND COALESCE(m.capture_time, n.created_at) >= ")
                .push_bind(from.to_rfc3339());
        }
        if let Some(to) = filter.to {
            query
                .push(" AND COALESCE(m.capture_time, n.created_at) <= ")
                .push_bind(to.to_rfc3339());
        }
        if filter.has_location {
            query.push(
                " AND md.status = 'ready' \
                  AND json_extract(md.metadata_json, '$.latitude') IS NOT NULL \
                  AND json_extract(md.metadata_json, '$.longitude') IS NOT NULL \
                  AND NOT (COALESCE(json_extract(md.metadata_json, '$.latitude'), 0) = 0 \
                    AND COALESCE(json_extract(md.metadata_json, '$.longitude'), 0) = 0)",
            );
        }
        query
            .push(
                " AND NOT EXISTS (
                   SELECT 1 FROM media_assets live
                   WHERE live.owner_id = m.owner_id
                     AND live.motion_file_id = m.file_id
                     AND live.subtype IN ('live_photo', 'motion_photo')
               )
             ORDER BY COALESCE(m.capture_time, n.created_at) DESC, m.id DESC
             LIMIT ",
            )
            .push_bind(limit)
            .push(" OFFSET ")
            .push_bind(offset);
        let rows = query
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(database_error)?;
        rows.iter()
            .map(row_to_media)
            .collect::<Result<_, _>>()
            .map_err(database_error)
    }
}

#[async_trait]
impl DriveStore for SqliteStore {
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
    ) -> Result<Vec<Node>, AppError> {
        let text_only = i64::from(text_only);
        let kind = kind.map(|kind| kind.as_str());
        let rows = sqlx::query(
            "SELECT * FROM nodes
             WHERE owner_id = ? AND space = ? AND in_trash = 0
               AND (? = 1 OR (? IS NULL AND parent_id IS NULL) OR parent_id = ?)
               AND (? IS NULL OR kind = ?)
               AND (? IS NULL OR name_key LIKE '%' || lower(?) || '%')
               AND (? = 0 OR mime_type LIKE 'text/%' OR mime_type IN ('application/json', 'application/xml'))
             ORDER BY CASE kind WHEN 'folder' THEN 0 ELSE 1 END, name_key, id
             LIMIT 1000",
        )
        .bind(owner_id)
        .bind(space.as_str())
        .bind(text_only)
        .bind(parent_id)
        .bind(parent_id)
        .bind(kind)
        .bind(kind)
        .bind(query.map(str::trim).filter(|value| !value.is_empty()))
        .bind(query.map(str::trim).filter(|value| !value.is_empty()))
        .bind(text_only)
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
        validate_parent(&mut tx, owner_id, parent_id, space).await?;
        let seq = next_seq(&mut tx, owner_id, now).await?;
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
        insert_node(&mut tx, &node, &name_key(&node.name)).await?;
        record_change(
            &mut tx,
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
        tx.commit().await.map_err(database_error)?;
        Ok(node)
    }

    async fn rename_node(
        &self,
        owner_id: &str,
        node_id: &str,
        name: &str,
        now: DateTime<Utc>,
    ) -> Result<Node, AppError> {
        let name = clean_name(name);
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let current = node_in_tx(&mut tx, owner_id, node_id, false)
            .await?
            .ok_or_else(|| AppError::NotFound("节点不存在".to_string()))?;
        let seq = next_seq(&mut tx, owner_id, now).await?;
        sqlx::query(
            "UPDATE nodes SET name = ?, name_key = ?, version = version + 1, change_seq = ?, updated_at = ?
             WHERE id = ? AND owner_id = ? AND in_trash = 0",
        )
        .bind(&name)
        .bind(name_key(&name))
        .bind(seq)
        .bind(now)
        .bind(node_id)
        .bind(owner_id)
        .execute(&mut *tx)
        .await
        .map_err(|error| map_write_error(error, "同级目录已存在同名项目"))?;
        let updated = node_in_tx(&mut tx, owner_id, node_id, false)
            .await?
            .ok_or_else(|| AppError::NotFound("节点不存在".to_string()))?;
        record_change(
            &mut tx,
            owner_id,
            seq,
            node_entity_type(current.space),
            node_id,
            "update",
            updated.version,
            Some(&updated),
            now,
        )
        .await?;
        let _ = current;
        tx.commit().await.map_err(database_error)?;
        Ok(updated)
    }

    async fn move_node(
        &self,
        owner_id: &str,
        node_id: &str,
        parent_id: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<Node, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let current = node_in_tx(&mut tx, owner_id, node_id, false)
            .await?
            .ok_or_else(|| AppError::NotFound("节点不存在".to_string()))?;
        if current.kind == NodeKind::Folder {
            validate_parent(&mut tx, owner_id, parent_id, current.space).await?;
            if let Some(target_parent) = parent_id {
                let cycle: Option<i64> = sqlx::query_scalar(
                    "WITH RECURSIVE ancestors(id) AS (
                        SELECT ?1
                        UNION ALL
                        SELECT n.parent_id FROM nodes n JOIN ancestors a ON n.id = a.id
                        WHERE n.parent_id IS NOT NULL
                     )
                     SELECT 1 FROM ancestors WHERE id = ?2 LIMIT 1",
                )
                .bind(target_parent)
                .bind(node_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(database_error)?;
                if cycle.is_some() {
                    return Err(AppError::BadRequest(
                        "不能将文件夹移动到自身或其子目录".to_string(),
                    ));
                }
            }
        } else {
            validate_parent(&mut tx, owner_id, parent_id, current.space).await?;
        }
        let seq = next_seq(&mut tx, owner_id, now).await?;
        sqlx::query(
            "UPDATE nodes SET parent_id = ?, version = version + 1, change_seq = ?, updated_at = ?
             WHERE id = ? AND owner_id = ? AND in_trash = 0",
        )
        .bind(parent_id)
        .bind(seq)
        .bind(now)
        .bind(node_id)
        .bind(owner_id)
        .execute(&mut *tx)
        .await
        .map_err(|error| map_write_error(error, "目标目录已存在同名项目"))?;
        let updated = node_in_tx(&mut tx, owner_id, node_id, false)
            .await?
            .ok_or_else(|| AppError::NotFound("节点不存在".to_string()))?;
        record_change(
            &mut tx,
            owner_id,
            seq,
            node_entity_type(current.space),
            node_id,
            "update",
            updated.version,
            Some(&updated),
            now,
        )
        .await?;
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
        let mut roots = Vec::new();
        for node_id in node_ids {
            let existing = node_in_tx(&mut tx, owner_id, node_id, false).await?;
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
            .fetch_all(&mut *tx)
            .await
            .map_err(database_error)?;
            for id in ids {
                let seq = next_seq(&mut tx, owner_id, now).await?;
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
                .execute(&mut *tx)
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
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
                let node = node_in_tx(&mut tx, owner_id, &id, true)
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
            if let Some(root) = node_in_tx(&mut tx, owner_id, node_id, true).await? {
                roots.push(root);
            }
        }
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
        now: DateTime<Utc>,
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
        validate_parent(&mut tx, owner_id, parent_id, space).await?;
        let existing = find_active_child(&mut *tx, owner_id, space, parent_id, name).await?;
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
        mime_type: &str,
        blob: &NewBlob,
        now: DateTime<Utc>,
    ) -> Result<Node, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let current = node_in_tx(&mut tx, owner_id, node_id, false)
            .await?
            .ok_or_else(|| AppError::NotFound("文件不存在".to_string()))?;
        if current.kind != NodeKind::File {
            return Err(AppError::BadRequest("只有文件可以写入版本".to_string()));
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
        self.query_media(owner_id, filter, 0, -1).await
    }

    async fn list_media_page(
        &self,
        owner_id: &str,
        filter: &MediaSearchFilter,
        offset: i64,
        limit: i64,
    ) -> Result<(Vec<MediaAsset>, bool), AppError> {
        let mut rows = self
            .query_media(owner_id, filter, offset.max(0), limit + 1)
            .await?;
        let has_more = rows.len() as i64 > limit;
        rows.truncate(limit as usize);
        Ok((rows, has_more))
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
                   FROM nodes n2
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

    async fn claim_media_jobs(
        &self,
        limit: i64,
        now: DateTime<Utc>,
    ) -> Result<Vec<MediaProcessingJob>, AppError> {
        let stale_before = now - chrono::Duration::minutes(15);
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        sqlx::query(
            "UPDATE media_assets
             SET processing_status = 'pending', updated_at = ?
             WHERE processing_status = 'processing'
               AND (updated_at IS NULL OR updated_at <= ?)",
        )
        .bind(now)
        .bind(stale_before)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        let rows = sqlx::query(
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
                            SELECT mn.id FROM nodes mn
                            WHERE mn.file_id = m.motion_file_id AND mn.owner_id = m.owner_id
                              AND mn.in_trash = 0
                            ORDER BY mn.created_at, mn.id
                            LIMIT 1
                        )
                    ) AS motion_node_id,
                    m.processing_attempts
             FROM media_assets m
             JOIN files f ON f.id = m.file_id
             JOIN nodes n ON n.id = (
                 SELECT n2.id FROM nodes n2
                 WHERE n2.file_id = m.file_id AND n2.owner_id = m.owner_id
                   AND n2.space = 'default' AND n2.in_trash = 0 AND n2.kind = 'file'
                 ORDER BY n2.created_at, n2.id
                 LIMIT 1
             )
             WHERE m.processing_status = 'pending'
               AND f.space = 'default'
               AND n.current_version_id IS NOT NULL
             ORDER BY m.created_at, m.id
             LIMIT ?",
        )
        .bind(limit.clamp(1, 64))
        .fetch_all(&mut *tx)
        .await
        .map_err(database_error)?;
        let mut jobs = Vec::with_capacity(rows.len());
        for row in rows {
            let asset_id: String = row.get("asset_id");
            let attempt: i64 = row.get::<i64, _>("processing_attempts") + 1;
            let updated = sqlx::query(
                "UPDATE media_assets
                 SET processing_status = 'processing', processing_error = NULL,
                     processing_attempts = ?, updated_at = ?
                 WHERE id = ? AND processing_status = 'pending'",
            )
            .bind(attempt)
            .bind(now)
            .bind(&asset_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?
            .rows_affected();
            if updated == 0 {
                continue;
            }
            jobs.push(MediaProcessingJob {
                asset_id,
                owner_id: row.get("owner_id"),
                primary_file_id: row.get("primary_file_id"),
                node_version_id: row.get("node_version_id"),
                asset_kind: row.get("asset_kind"),
                name: row.get("name"),
                mime_type: row.get("mime_type"),
                motion_node_id: row.get("motion_node_id"),
                attempt,
            });
        }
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
        let mut tx = self.pool.begin().await.map_err(database_error)?;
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
        tx.commit().await.map_err(database_error)?;
        Ok(true)
    }

    async fn fail_media_processing(
        &self,
        asset_id: &str,
        _node_version_id: &str,
        attempt: i64,
        status: &str,
        error: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let message: String = error.chars().take(500).collect();
        sqlx::query(
            "UPDATE media_assets
             SET processing_status = ?, processing_error = ?, updated_at = ?
             WHERE id = ?
               AND processing_status = 'processing' AND processing_attempts = ?
            ",
        )
        .bind(status)
        .bind(message)
        .bind(now)
        .bind(asset_id)
        .bind(attempt)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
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
                       SELECT 1 FROM nodes mn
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
            "SELECT c.*, (SELECT COUNT(*) FROM collection_items ci WHERE ci.collection_id = c.id) AS item_count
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

    async fn add_collection_item(
        &self,
        owner_id: &str,
        collection_id: &str,
        node_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        ensure_collection(&mut tx, owner_id, collection_id).await?;
        let is_media: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM nodes n
             JOIN media_assets m ON m.file_id = n.file_id AND m.owner_id = n.owner_id
             WHERE n.owner_id = ? AND n.id = ?
               AND n.space = 'default' AND n.in_trash = 0",
        )
        .bind(owner_id)
        .bind(node_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?;
        if is_media.is_none() {
            return Err(AppError::BadRequest("只有媒体文件可以加入集合".to_string()));
        }
        let inserted = sqlx::query(
            "INSERT OR IGNORE INTO collection_items(collection_id, node_id, added_at)
             VALUES (?, ?, ?)",
        )
        .bind(collection_id)
        .bind(node_id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?
        .rows_affected();
        if inserted > 0 {
            sqlx::query("UPDATE collections SET updated_at = ? WHERE id = ?")
                .bind(now)
                .bind(collection_id)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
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
        }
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
        let removed =
            sqlx::query("DELETE FROM collection_items WHERE collection_id = ? AND node_id = ?")
                .bind(collection_id)
                .bind(node_id)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?
                .rows_affected();
        if removed > 0 {
            sqlx::query("UPDATE collections SET updated_at = ? WHERE id = ?")
                .bind(now)
                .bind(collection_id)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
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
                        SELECT mn.id FROM nodes mn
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
                                  SELECT 1 FROM nodes mn
                                  WHERE mn.file_id = m.motion_file_id AND mn.in_trash = 0
                              )
                          )
                    ), '') AS available_profiles
             FROM media_assets m
             JOIN files f ON f.id = m.file_id AND f.space = 'default'
             JOIN nodes n ON n.id = (
                 SELECT n2.id FROM nodes n2
                 WHERE n2.file_id = m.file_id AND n2.owner_id = m.owner_id
                   AND n2.space = 'default' AND n2.in_trash = 0 AND n2.kind = 'file'
                 ORDER BY n2.created_at, n2.id
                 LIMIT 1
             )
             LEFT JOIN media_metadata md ON md.asset_id = m.id
             WHERE EXISTS (
                 SELECT 1 FROM collection_items ci
                 JOIN nodes cn ON cn.id = ci.node_id
                 WHERE ci.collection_id = ? AND cn.file_id = m.file_id AND cn.in_trash = 0
             )
             ORDER BY (
                 SELECT MAX(ci.added_at) FROM collection_items ci
                 JOIN nodes cn ON cn.id = ci.node_id
                 WHERE ci.collection_id = ? AND cn.file_id = m.file_id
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
            "SELECT * FROM nodes
             WHERE owner_id = ? AND space = 'default' AND in_trash = 0
             ORDER BY change_seq, id",
        )
        .bind(owner_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(database_error)?;
        let collection_rows = sqlx::query(
            "SELECT c.*, (SELECT COUNT(*) FROM collection_items ci WHERE ci.collection_id = c.id) AS item_count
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

    async fn sync_changes(
        &self,
        owner_id: &str,
        after: i64,
        limit: i64,
    ) -> Result<Option<Vec<SyncChange>>, AppError> {
        let (current, min_retained) = self.sync_high_water(owner_id).await?;
        if after < min_retained || after > current {
            return Ok(None);
        }
        let rows = sqlx::query(
            "SELECT * FROM sync_changes
             WHERE owner_id = ? AND seq > ? AND entity_type <> 'vault_node'
             ORDER BY seq LIMIT ?",
        )
        .bind(owner_id)
        .bind(after)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        rows.iter()
            .map(row_to_change)
            .collect::<Result<Vec<_>, _>>()
            .map(Some)
            .map_err(database_error)
    }

    async fn apply_sync_mutation(
        &self,
        owner_id: &str,
        device_id: &str,
        mutation: &SyncMutation,
        now: DateTime<Utc>,
    ) -> Result<SyncApplyResult, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let existing: Option<String> = sqlx::query_scalar(
            "SELECT result_json FROM sync_mutations WHERE device_id = ? AND mutation_id = ?",
        )
        .bind(device_id)
        .bind(&mutation.mutation_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?;
        if let Some(json) = existing {
            let previous: SyncApplyResult = serde_json::from_str(&json)
                .map_err(|error| AppError::Internal(format!("同步幂等记录损坏: {error}")))?;
            let node = match previous {
                SyncApplyResult::Applied { node } => Some(node),
                SyncApplyResult::Conflict { node, .. } => node,
                SyncApplyResult::Duplicate { node } => node,
                SyncApplyResult::Rejected { .. } => None,
            };
            tx.commit().await.map_err(database_error)?;
            return Ok(SyncApplyResult::Duplicate { node });
        }

        let result = match mutation.operation.as_str() {
            "create_folder" => apply_create_folder(&mut tx, owner_id, mutation, now).await?,
            "rename" | "move" => apply_update_node(&mut tx, owner_id, mutation, now).await?,
            "delete" => apply_delete_node(&mut tx, owner_id, mutation, now).await?,
            other => SyncApplyResult::Rejected {
                code: "unsupported_operation".to_string(),
                message: format!("不支持的同步操作: {other}"),
            },
        };
        let json = serde_json::to_string(&result)
            .map_err(|error| AppError::Internal(format!("同步结果序列化失败: {error}")))?;
        sqlx::query(
            "INSERT INTO sync_mutations(device_id, mutation_id, result_json, created_at)
             VALUES (?, ?, ?, ?)",
        )
        .bind(device_id)
        .bind(&mutation.mutation_id)
        .bind(json)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok(result)
    }

    async fn cleanup(&self, now: DateTime<Utc>) -> Result<CleanupReport, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let mut report = CleanupReport {
            expired_uploads: 0,
            expired_upload_ids: Vec::new(),
            expired_links: 0,
            expired_grants: 0,
            removed_blobs: 0,
            removed_changes: 0,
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

async fn collection_in_tx(
    tx: &mut Transaction<'_, Sqlite>,
    owner_id: &str,
    collection_id: &str,
) -> Result<Collection, AppError> {
    let row = sqlx::query(
        "SELECT c.*, (SELECT COUNT(*) FROM collection_items ci WHERE ci.collection_id = c.id) AS item_count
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
    if let Err(error) = validate_parent(
        tx,
        owner_id,
        mutation.parent_id.as_deref(),
        NodeSpace::Default,
    )
    .await
    {
        return Ok(SyncApplyResult::Rejected {
            code: error.code().to_string(),
            message: error.to_string(),
        });
    }
    let name = clean_name(mutation.name.as_deref().unwrap_or("untitled"));
    let seq = next_seq(tx, owner_id, now).await?;
    let node = Node {
        id: mutation.node_id.clone(),
        owner_id: owner_id.to_string(),
        parent_id: mutation.parent_id.clone(),
        space: NodeSpace::Default,
        name,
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
    match insert_node(tx, &node, &name_key(&node.name)).await {
        Ok(()) => {
            record_change(
                tx,
                owner_id,
                seq,
                "node",
                &node.id,
                "create",
                node.version,
                Some(&node),
                now,
            )
            .await?;
            Ok(SyncApplyResult::Applied { node })
        }
        Err(AppError::Conflict(message)) => Ok(SyncApplyResult::Conflict {
            message,
            node: None,
        }),
        Err(error) => Err(error),
    }
}

async fn apply_update_node(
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
    let rename = mutation.operation == "rename";
    if rename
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
        if let Err(error) = validate_parent(
            tx,
            owner_id,
            mutation.parent_id.as_deref(),
            NodeSpace::Default,
        )
        .await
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
        && let Err(error) = validate_parent(
            tx,
            owner_id,
            mutation.parent_id.as_deref(),
            NodeSpace::Default,
        )
        .await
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
        "node",
        &updated.id,
        "update",
        updated.version,
        Some(&updated),
        now,
    )
    .await?;
    Ok(SyncApplyResult::Applied { node: updated })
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
    let ids: Vec<String> = sqlx::query_scalar(
        "WITH RECURSIVE subtree(id) AS (
            SELECT id FROM nodes
            WHERE id = ?1 AND owner_id = ?2 AND space = 'default' AND in_trash = 0
            UNION ALL
            SELECT n.id FROM nodes n JOIN subtree s ON n.parent_id = s.id
            WHERE n.in_trash = 0 AND n.space = 'default'
         )
         SELECT id FROM subtree",
    )
    .bind(&mutation.node_id)
    .bind(owner_id)
    .fetch_all(&mut **tx)
    .await
    .map_err(database_error)?;
    for id in ids {
        let seq = next_seq(tx, owner_id, now).await?;
        sqlx::query(
            "UPDATE nodes SET in_trash = 1, trashed_at = ?, trash_root_id = ?,
                    version = version + 1, change_seq = ?, updated_at = ?
             WHERE id = ? AND owner_id = ?",
        )
        .bind(now)
        .bind(&mutation.node_id)
        .bind(seq)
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
            "node",
            &id,
            "update",
            node.version,
            Some(&node),
            now,
        )
        .await?;
    }
    let root = node_in_tx(tx, owner_id, &mutation.node_id, true)
        .await?
        .ok_or_else(|| AppError::NotFound("节点不存在".to_string()))?;
    Ok(SyncApplyResult::Applied { node: root })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn storage_backend_migration_defaults_existing_rows_to_local() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("rdrive.db");
        let options =
            SqliteConnectOptions::from_str(&format!("sqlite://{}", path.to_string_lossy()))
                .unwrap()
                .create_if_missing(true)
                .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .unwrap();
        for migration in [
            include_str!("../../../migrations/0001_init.sql"),
            include_str!("../../../migrations/0002_vault_and_music.sql"),
            include_str!("../../../migrations/0003_upload_dedup.sql"),
            include_str!("../../../migrations/0004_media_derivatives.sql"),
            include_str!("../../../migrations/0005_media_metadata.sql"),
        ] {
            sqlx::raw_sql(migration).execute(&pool).await.unwrap();
        }
        sqlx::query(
            "INSERT INTO blobs(id, storage_key, size_bytes, checksum_sha256, ref_count, state, created_at)
             VALUES ('legacy-blob', 'blobs/legacy', 0, ?, 0, 'active', ?)",
        )
        .bind("0".repeat(64))
        .bind(Utc::now())
        .execute(&pool)
        .await
        .unwrap();
        pool.close().await;

        let store = SqliteStore::connect(&path).await.unwrap();
        let version: String =
            sqlx::query_scalar("SELECT value FROM schema_meta WHERE key = 'schema_version'")
                .fetch_one(store.pool())
                .await
                .unwrap();
        assert_eq!(version, "13");
        let storage_id: String =
            sqlx::query_scalar("SELECT storage_id FROM blobs WHERE id = 'legacy-blob'")
                .fetch_one(store.pool())
                .await
                .unwrap();
        assert_eq!(storage_id, "local");
        for table in ["blobs", "media_derivatives", "upload_sessions"] {
            let column: Option<String> = sqlx::query_scalar(&format!(
                "SELECT name FROM pragma_table_info('{table}') WHERE name = 'storage_id'"
            ))
            .fetch_optional(store.pool())
            .await
            .unwrap();
            assert_eq!(column.as_deref(), Some("storage_id"));
        }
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
}
