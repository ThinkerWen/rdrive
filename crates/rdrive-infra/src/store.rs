use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    str::FromStr,
    time::Duration,
};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use rdrive_application::{
    ApiTokenRecord, AssetReference, AssetReferences, AssetTrash, BackupRuntimeState,
    BackupSettings, ClaimedJob, CleanupReport, CompletedMediaProcessing, DatabaseBackupSnapshot,
    DeviceAssetInput, DeviceAssetStatus, DriveStore, JobRecord, MediaJobFailure,
    MediaProcessingJob, MediaRebuildReport, NewBlob, NewImagePublication, NewJob, NodeCursorPage,
    PublicShareItem, SecurityEventView, ServerEvent, SessionView, SnapshotPage,
    StorageObjectRecord, StorageSettings, StorageUsageView, StoredDerivative,
    StoredImagePublication, StoredImagebedRequest, StoredStorageSettings, StoredUserAvatar,
    SyncApplyResult, SyncMutation, UploadCheck, UploadFinalizeResult,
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
    path: PathBuf,
}

impl SqliteStore {
    pub async fn connect(path: impl AsRef<Path>) -> Result<Self, AppError> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .map_err(|error| AppError::Internal(format!("创建数据目录失败: {error}")))?;
        }
        let options =
            SqliteConnectOptions::from_str(&format!("sqlite://{}", path.to_string_lossy()))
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
        crate::schema::ensure_schema(&pool).await?;
        Ok(Self { pool, path })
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
           AND EXISTS (
               SELECT 1 FROM ordinary_nodes n
               JOIN files f ON f.id = n.file_id
               WHERE n.file_id = m.file_id AND n.owner_id = m.owner_id
                 AND f.space = 'default' AND n.space = 'default'
                 AND n.in_trash = 0 AND n.kind = 'file' AND n.current_version_id IS NOT NULL
           )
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

mod auth;
mod collections;
mod devices;
mod events;
mod imagebed;
mod jobs;
mod maintenance;
mod media;
mod media_query;
mod nodes;
mod operations;
mod settings;
mod sharing;
mod uploads;
mod vault;
mod versions;
mod views;

#[async_trait]
impl DriveStore for SqliteStore {
    async fn site_overrides(&self) -> Result<rdrive_application::SiteOverrides, AppError> {
        SqliteStore::site_overrides(self).await
    }

    async fn patch_site_overrides(
        &self,
        settings: serde_json::Value,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::patch_site_overrides(self, settings, now).await
    }

    async fn has_users(&self) -> Result<bool, AppError> {
        SqliteStore::has_users(self).await
    }

    async fn storage_settings(&self) -> Result<Option<StoredStorageSettings>, AppError> {
        SqliteStore::storage_settings(self).await
    }

    async fn save_storage_settings(
        &self,
        settings: &StorageSettings,
        now: DateTime<Utc>,
    ) -> Result<StoredStorageSettings, AppError> {
        SqliteStore::save_storage_settings(self, settings, now).await
    }

    async fn storage_has_objects(&self, storage_id: &str) -> Result<bool, AppError> {
        SqliteStore::storage_has_objects(self, storage_id).await
    }

    async fn storage_usage(&self, now: DateTime<Utc>) -> Result<StorageUsageView, AppError> {
        SqliteStore::storage_usage(self, now).await
    }

    async fn storage_objects(&self) -> Result<Vec<StorageObjectRecord>, AppError> {
        SqliteStore::storage_objects(self).await
    }

    async fn pin_backup_objects(
        &self,
        backup_id: &str,
        objects: &[StorageObjectRecord],
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::pin_backup_objects(self, backup_id, objects, expires_at, now).await
    }

    async fn refresh_backup_pins(
        &self,
        backup_id: &str,
        expires_at: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::refresh_backup_pins(self, backup_id, expires_at).await
    }

    async fn release_backup_pins(&self, backup_id: &str) -> Result<(), AppError> {
        SqliteStore::release_backup_pins(self, backup_id).await
    }

    async fn create_storage_migration(
        &self,
        target_storage_id: &str,
        now: DateTime<Utc>,
    ) -> Result<rdrive_application::StorageMigrationJob, AppError> {
        SqliteStore::create_storage_migration(self, target_storage_id, now).await
    }

    async fn latest_storage_migration(
        &self,
    ) -> Result<Option<rdrive_application::StorageMigrationJob>, AppError> {
        SqliteStore::latest_storage_migration(self).await
    }

    async fn cancel_storage_migration(
        &self,
        job_id: &str,
        now: DateTime<Utc>,
    ) -> Result<rdrive_application::StorageMigrationJob, AppError> {
        SqliteStore::cancel_storage_migration(self, job_id, now).await
    }

    async fn retry_storage_migration(
        &self,
        job_id: &str,
        target_storage_id: &str,
        now: DateTime<Utc>,
    ) -> Result<rdrive_application::StorageMigrationJob, AppError> {
        SqliteStore::retry_storage_migration(self, job_id, target_storage_id, now).await
    }

    async fn claim_storage_migration(
        &self,
        now: DateTime<Utc>,
    ) -> Result<Option<rdrive_application::StorageMigrationJob>, AppError> {
        SqliteStore::claim_storage_migration(self, now).await
    }

    async fn next_storage_migration_item(
        &self,
        job_id: &str,
    ) -> Result<Option<rdrive_application::StorageMigrationItem>, AppError> {
        SqliteStore::next_storage_migration_item(self, job_id).await
    }

    async fn finish_storage_migration_item(
        &self,
        job_id: &str,
        item: &rdrive_application::StorageMigrationItem,
        state: &str,
        message: Option<&str>,
        migrated_bytes: i64,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::finish_storage_migration_item(
            self,
            job_id,
            item,
            state,
            message,
            migrated_bytes,
            now,
        )
        .await
    }

    async fn storage_migration_cancel_requested(&self, job_id: &str) -> Result<bool, AppError> {
        SqliteStore::storage_migration_cancel_requested(self, job_id).await
    }

    async fn finish_storage_migration(
        &self,
        job_id: &str,
        state: &str,
        last_error: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::finish_storage_migration(self, job_id, state, last_error, now).await
    }

    async fn storage_object(
        &self,
        kind: rdrive_application::StorageObjectKind,
        id: &str,
    ) -> Result<Option<StorageObjectRecord>, AppError> {
        SqliteStore::storage_object(self, kind, id).await
    }

    async fn switch_storage_object(
        &self,
        object: &StorageObjectRecord,
        target: &BlobLocator,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        SqliteStore::switch_storage_object(self, object, target, now).await
    }

    async fn confirm_storage_gc(&self, locators: &[BlobLocator]) -> Result<u64, AppError> {
        SqliteStore::confirm_storage_gc(self, locators).await
    }

    async fn backup_database(
        &self,
        destination: PathBuf,
        now: DateTime<Utc>,
    ) -> Result<DatabaseBackupSnapshot, AppError> {
        SqliteStore::backup_database(self, destination, now).await
    }

    async fn verify_database_backup(&self, path: PathBuf) -> Result<(), AppError> {
        let runtime = tokio::runtime::Handle::current();
        tokio::task::spawn_blocking(move || {
            runtime.block_on(async move { crate::schema::verify(&path).await })
        })
        .await
        .map_err(|error| AppError::Internal(format!("数据库备份校验任务异常终止: {error}")))?
    }

    async fn backup_settings(&self) -> Result<BackupSettings, AppError> {
        SqliteStore::backup_settings(self).await
    }

    async fn save_backup_settings(
        &self,
        settings: &BackupSettings,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::save_backup_settings(self, settings, now).await
    }

    async fn backup_runtime_state(&self) -> Result<BackupRuntimeState, AppError> {
        SqliteStore::backup_runtime_state(self).await
    }

    async fn save_backup_runtime_state(
        &self,
        state: &BackupRuntimeState,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::save_backup_runtime_state(self, state, now).await
    }

    async fn rebuild_media_derivatives(
        &self,
        now: DateTime<Utc>,
    ) -> Result<MediaRebuildReport, AppError> {
        SqliteStore::rebuild_media_derivatives(self, now).await
    }

    async fn imagebed_enabled(&self) -> Result<bool, AppError> {
        SqliteStore::imagebed_enabled(self).await
    }

    async fn save_imagebed_enabled(
        &self,
        enabled: bool,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::save_imagebed_enabled(self, enabled, now).await
    }

    async fn imagebed_compression_enabled(&self) -> Result<bool, AppError> {
        SqliteStore::imagebed_compression_enabled(self).await
    }

    async fn save_imagebed_compression_enabled(
        &self,
        enabled: bool,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::save_imagebed_compression_enabled(self, enabled, now).await
    }

    async fn instance_id(&self) -> Result<Option<String>, AppError> {
        SqliteStore::instance_id(self).await
    }

    async fn save_instance_id(
        &self,
        instance_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::save_instance_id(self, instance_id, now).await
    }

    async fn create_initial_user(&self, user: &User) -> Result<User, AppError> {
        SqliteStore::create_initial_user(self, user).await
    }

    async fn user_by_username(&self, username: &str) -> Result<Option<User>, AppError> {
        SqliteStore::user_by_username(self, username).await
    }

    async fn user_by_id(&self, user_id: &str) -> Result<Option<User>, AppError> {
        SqliteStore::user_by_id(self, user_id).await
    }

    async fn user_avatar(&self, owner_id: &str) -> Result<Option<StoredUserAvatar>, AppError> {
        SqliteStore::user_avatar(self, owner_id).await
    }

    async fn replace_user_avatar(
        &self,
        avatar: &StoredUserAvatar,
    ) -> Result<Option<StoredUserAvatar>, AppError> {
        SqliteStore::replace_user_avatar(self, avatar).await
    }

    async fn delete_user_avatar(
        &self,
        owner_id: &str,
    ) -> Result<Option<StoredUserAvatar>, AppError> {
        SqliteStore::delete_user_avatar(self, owner_id).await
    }

    async fn insert_session(
        &self,
        session_id: &str,
        user_id: &str,
        token_hash: &str,
        client_name: &str,
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::insert_session(
            self,
            session_id,
            user_id,
            token_hash,
            client_name,
            expires_at,
            now,
        )
        .await
    }

    async fn user_by_session(
        &self,
        token_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<User>, AppError> {
        SqliteStore::user_by_session(self, token_hash, now).await
    }

    async fn session_active(
        &self,
        owner_id: &str,
        hash: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        SqliteStore::session_active(self, owner_id, hash, now).await
    }

    async fn delete_session(&self, token_hash: &str) -> Result<(), AppError> {
        SqliteStore::delete_session(self, token_hash).await
    }

    async fn list_sessions(
        &self,
        owner_id: &str,
        current_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Vec<SessionView>, AppError> {
        SqliteStore::list_sessions(self, owner_id, current_hash, now).await
    }

    async fn revoke_session(&self, owner_id: &str, session_id: &str) -> Result<bool, AppError> {
        SqliteStore::revoke_session(self, owner_id, session_id).await
    }

    async fn revoke_other_sessions(
        &self,
        owner_id: &str,
        current_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<u64, AppError> {
        SqliteStore::revoke_other_sessions(self, owner_id, current_hash, now).await
    }

    async fn change_user_password(
        &self,
        owner_id: &str,
        password_hash: &str,
        current_session_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<u64, AppError> {
        SqliteStore::change_user_password(self, owner_id, password_hash, current_session_hash, now)
            .await
    }

    async fn insert_security_event(
        &self,
        owner_id: &str,
        kind: &str,
        client_name: &str,
        metadata_json: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::insert_security_event(self, owner_id, kind, client_name, metadata_json, now)
            .await
    }

    async fn list_security_events(
        &self,
        owner_id: &str,
        limit: i64,
    ) -> Result<Vec<SecurityEventView>, AppError> {
        SqliteStore::list_security_events(self, owner_id, limit).await
    }

    async fn insert_api_token(&self, token: &ApiTokenRecord) -> Result<(), AppError> {
        SqliteStore::insert_api_token(self, token).await
    }

    async fn revoke_api_tokens(
        &self,
        owner_id: &str,
        purpose: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::revoke_api_tokens(self, owner_id, purpose, now).await
    }

    async fn active_api_token(
        &self,
        owner_id: &str,
        purpose: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<ApiTokenRecord>, AppError> {
        SqliteStore::active_api_token(self, owner_id, purpose, now).await
    }

    async fn api_token_by_key_id(&self, key_id: &str) -> Result<Option<ApiTokenRecord>, AppError> {
        SqliteStore::api_token_by_key_id(self, key_id).await
    }

    async fn touch_api_token(&self, token_id: &str, now: DateTime<Utc>) -> Result<(), AppError> {
        SqliteStore::touch_api_token(self, token_id, now).await
    }

    async fn vault_password_hash(&self, owner_id: &str) -> Result<Option<String>, AppError> {
        SqliteStore::vault_password_hash(self, owner_id).await
    }

    async fn create_vault_password(
        &self,
        owner_id: &str,
        password_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::create_vault_password(self, owner_id, password_hash, now).await
    }

    async fn change_vault_password(
        &self,
        owner_id: &str,
        password_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        SqliteStore::change_vault_password(self, owner_id, password_hash, now).await
    }

    async fn insert_vault_grant(
        &self,
        grant_id: &str,
        owner_id: &str,
        token_hash: &str,
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::insert_vault_grant(self, grant_id, owner_id, token_hash, expires_at, now).await
    }

    async fn vault_grant_expiry(
        &self,
        owner_id: &str,
        token_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<DateTime<Utc>>, AppError> {
        SqliteStore::vault_grant_expiry(self, owner_id, token_hash, now).await
    }

    async fn revoke_vault_grants(
        &self,
        owner_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::revoke_vault_grants(self, owner_id, now).await
    }

    async fn insert_image_publication(
        &self,
        publication: &NewImagePublication,
    ) -> Result<bool, AppError> {
        SqliteStore::insert_image_publication(self, publication).await
    }

    async fn image_publication_by_slug(
        &self,
        slug: &str,
        extension: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<StoredImagePublication>, AppError> {
        SqliteStore::image_publication_by_slug(self, slug, extension, now).await
    }

    async fn image_publication_by_id(
        &self,
        owner_id: &str,
        id: &str,
    ) -> Result<Option<StoredImagePublication>, AppError> {
        SqliteStore::image_publication_by_id(self, owner_id, id).await
    }

    async fn list_image_publications(
        &self,
        owner_id: &str,
        now: DateTime<Utc>,
    ) -> Result<Vec<StoredImagePublication>, AppError> {
        SqliteStore::list_image_publications(self, owner_id, now).await
    }

    async fn imagebed_request(
        &self,
        owner_id: &str,
        idempotency_key: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<StoredImagebedRequest>, AppError> {
        SqliteStore::imagebed_request(self, owner_id, idempotency_key, now).await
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
        SqliteStore::save_imagebed_request(
            self,
            owner_id,
            idempotency_key,
            checksum_sha256,
            response_json,
            expires_at,
            now,
        )
        .await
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
        SqliteStore::list_nodes(
            self, owner_id, space, parent_id, kind, query, text_only, page,
        )
        .await
    }

    async fn list_all_nodes(&self, owner_id: &str) -> Result<Vec<Node>, AppError> {
        SqliteStore::list_all_nodes(self, owner_id).await
    }

    async fn list_subtree_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
    ) -> Result<Vec<Node>, AppError> {
        SqliteStore::list_subtree_nodes(self, owner_id, space, node_id).await
    }

    async fn set_favorite(
        &self,
        owner_id: &str,
        node_id: &str,
        now: DateTime<Utc>,
        favorite: bool,
    ) -> Result<(), AppError> {
        SqliteStore::set_favorite(self, owner_id, node_id, now, favorite).await
    }

    async fn is_favorite(&self, owner_id: &str, node_id: &str) -> Result<bool, AppError> {
        SqliteStore::is_favorite(self, owner_id, node_id).await
    }

    async fn list_favorite_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        limit: i64,
    ) -> Result<Vec<Node>, AppError> {
        SqliteStore::list_favorite_nodes(self, owner_id, space, limit).await
    }

    async fn touch_recent_access(
        &self,
        owner_id: &str,
        node_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::touch_recent_access(self, owner_id, node_id, now).await
    }

    async fn list_recent_accessed_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        limit: i64,
    ) -> Result<Vec<Node>, AppError> {
        SqliteStore::list_recent_accessed_nodes(self, owner_id, space, limit).await
    }

    async fn list_recent_uploaded_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        limit: i64,
    ) -> Result<Vec<Node>, AppError> {
        SqliteStore::list_recent_uploaded_nodes(self, owner_id, space, limit).await
    }

    async fn search_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        query: &str,
        limit: i64,
    ) -> Result<Vec<Node>, AppError> {
        SqliteStore::search_nodes(self, owner_id, space, query, limit).await
    }

    async fn list_favorite_nodes_page(
        &self,
        owner_id: &str,
        space: NodeSpace,
        limit: i64,
        cursor: Option<&str>,
    ) -> Result<rdrive_application::NodeCursorPage, AppError> {
        SqliteStore::list_favorite_nodes_page(self, owner_id, space, limit, cursor).await
    }

    async fn list_recent_accessed_nodes_page(
        &self,
        owner_id: &str,
        space: NodeSpace,
        limit: i64,
        cursor: Option<&str>,
    ) -> Result<rdrive_application::NodeCursorPage, AppError> {
        SqliteStore::list_recent_accessed_nodes_page(self, owner_id, space, limit, cursor).await
    }

    async fn list_recent_uploaded_nodes_page(
        &self,
        owner_id: &str,
        space: NodeSpace,
        limit: i64,
        cursor: Option<&str>,
    ) -> Result<rdrive_application::NodeCursorPage, AppError> {
        SqliteStore::list_recent_uploaded_nodes_page(self, owner_id, space, limit, cursor).await
    }

    async fn search_nodes_page(
        &self,
        owner_id: &str,
        space: NodeSpace,
        query: &str,
        limit: i64,
        cursor: Option<&str>,
    ) -> Result<rdrive_application::NodeCursorPage, AppError> {
        SqliteStore::search_nodes_page(self, owner_id, space, query, limit, cursor).await
    }

    async fn node_path(
        &self,
        owner_id: &str,
        node_id: &str,
        space: NodeSpace,
    ) -> Result<Option<String>, AppError> {
        SqliteStore::node_path(self, owner_id, node_id, space).await
    }

    async fn get_node(
        &self,
        owner_id: &str,
        node_id: &str,
        include_trash: bool,
    ) -> Result<Option<Node>, AppError> {
        SqliteStore::get_node(self, owner_id, node_id, include_trash).await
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
        SqliteStore::create_folder(self, owner_id, space, node_id, parent_id, name, now).await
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
        SqliteStore::update_node(self, owner_id, space, node_id, name, parent_id, now).await
    }

    async fn copy_node(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        parent_id: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<Node, AppError> {
        SqliteStore::copy_node(self, owner_id, space, node_id, parent_id, now).await
    }

    async fn trash_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_ids: &[String],
        now: DateTime<Utc>,
    ) -> Result<Vec<Node>, AppError> {
        SqliteStore::trash_nodes(self, owner_id, space, node_ids, now).await
    }

    async fn list_trash(&self, owner_id: &str, space: NodeSpace) -> Result<Vec<Node>, AppError> {
        SqliteStore::list_trash(self, owner_id, space).await
    }

    async fn restore_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_ids: &[String],
        now: DateTime<Utc>,
    ) -> Result<Vec<Node>, AppError> {
        SqliteStore::restore_nodes(self, owner_id, space, node_ids, now).await
    }

    async fn purge_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_ids: &[String],
        now: DateTime<Utc>,
    ) -> Result<Vec<String>, AppError> {
        SqliteStore::purge_nodes(self, owner_id, space, node_ids, now).await
    }

    async fn get_file_info(
        &self,
        owner_id: &str,
        node_id: &str,
        include_trash: bool,
    ) -> Result<Option<FileInfo>, AppError> {
        SqliteStore::get_file_info(self, owner_id, node_id, include_trash).await
    }

    async fn list_node_versions(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
    ) -> Result<Vec<rdrive_application::NodeVersionView>, AppError> {
        SqliteStore::list_node_versions(self, owner_id, space, node_id).await
    }

    async fn get_node_version(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        version_id: &str,
    ) -> Result<Option<rdrive_application::VersionFileInfo>, AppError> {
        SqliteStore::get_node_version(self, owner_id, space, node_id, version_id).await
    }

    async fn restore_node_version(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        version_id: &str,
        now: DateTime<Utc>,
    ) -> Result<Node, AppError> {
        SqliteStore::restore_node_version(self, owner_id, space, node_id, version_id, now).await
    }

    async fn delete_node_version(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        version_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::delete_node_version(self, owner_id, space, node_id, version_id, now).await
    }

    async fn prune_file_history(&self, now: DateTime<Utc>) -> Result<u64, AppError> {
        SqliteStore::prune_file_history(self, now).await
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
        SqliteStore::create_document_file(
            self, owner_id, node_id, parent_id, name, mime_type, blob, now,
        )
        .await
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
        SqliteStore::replace_file_version(
            self,
            owner_id,
            node_id,
            expected_version,
            mime_type,
            blob,
            now,
        )
        .await
    }

    async fn create_upload(&self, upload: &UploadSession) -> Result<UploadSession, AppError> {
        SqliteStore::create_upload(self, upload).await
    }

    async fn get_upload(
        &self,
        owner_id: &str,
        session_id: &str,
    ) -> Result<Option<UploadSession>, AppError> {
        SqliteStore::get_upload(self, owner_id, session_id).await
    }

    async fn save_upload_part(&self, part: &UploadPart) -> Result<(), AppError> {
        SqliteStore::save_upload_part(self, part).await
    }

    async fn list_upload_parts(&self, session_id: &str) -> Result<Vec<UploadPart>, AppError> {
        SqliteStore::list_upload_parts(self, session_id).await
    }

    async fn set_upload_checksum(
        &self,
        owner_id: &str,
        session_id: &str,
        checksum_sha256: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::set_upload_checksum(self, owner_id, session_id, checksum_sha256, now).await
    }

    async fn check_upload_conflicts(
        &self,
        owner_id: &str,
        space: NodeSpace,
        parent_id: Option<&str>,
        name: &str,
        size_bytes: i64,
        checksum_sha256: &str,
    ) -> Result<UploadCheck, AppError> {
        SqliteStore::check_upload_conflicts(
            self,
            owner_id,
            space,
            parent_id,
            name,
            size_bytes,
            checksum_sha256,
        )
        .await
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
        SqliteStore::finalize_upload(self, owner_id, session_id, blob, policy, expected, now).await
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
        SqliteStore::finalize_reference(
            self,
            owner_id,
            space,
            parent_id,
            name,
            size_bytes,
            checksum_sha256,
            policy,
            expected,
            now,
            max_media_bytes,
        )
        .await
    }

    async fn cancel_upload(
        &self,
        owner_id: &str,
        session_id: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<UploadSession>, AppError> {
        SqliteStore::cancel_upload(self, owner_id, session_id, now).await
    }

    async fn insert_access_link(&self, link: &AccessLink) -> Result<AccessLink, AppError> {
        SqliteStore::insert_access_link(self, link).await
    }

    async fn list_access_links(&self, owner_id: &str) -> Result<Vec<AccessLink>, AppError> {
        SqliteStore::list_access_links(self, owner_id).await
    }

    async fn access_link(&self, token: &str) -> Result<Option<AccessLink>, AppError> {
        SqliteStore::access_link(self, token).await
    }

    async fn revoke_access_link(
        &self,
        owner_id: &str,
        link_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::revoke_access_link(self, owner_id, link_id, now).await
    }

    async fn update_access_link_password(
        &self,
        owner_id: &str,
        link_id: &str,
        password_hash: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<AccessLink, AppError> {
        SqliteStore::update_access_link_password(self, owner_id, link_id, password_hash, now).await
    }

    async fn increment_link_view(
        &self,
        link_id: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        SqliteStore::increment_link_view(self, link_id, now).await
    }

    async fn increment_link_download(
        &self,
        link_id: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        SqliteStore::increment_link_download(self, link_id, now).await
    }

    async fn create_access_grant(
        &self,
        grant_id: &str,
        link_id: &str,
        token_hash: &str,
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::create_access_grant(self, grant_id, link_id, token_hash, expires_at, now).await
    }

    async fn validate_access_grant(
        &self,
        link_id: &str,
        token_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        SqliteStore::validate_access_grant(self, link_id, token_hash, now).await
    }

    async fn list_media(
        &self,
        owner_id: &str,
        filter: &MediaSearchFilter,
    ) -> Result<Vec<MediaAsset>, AppError> {
        SqliteStore::list_media(self, owner_id, filter).await
    }

    async fn media_map_buckets(
        &self,
        owner_id: &str,
        cell: f64,
        bbox: Option<(f64, f64, f64, f64)>,
    ) -> Result<Vec<rdrive_application::MediaMapBucket>, AppError> {
        SqliteStore::media_map_buckets(self, owner_id, cell, bbox).await
    }

    async fn media_by_ids(
        &self,
        owner_id: &str,
        ids: &[String],
    ) -> Result<std::collections::HashMap<String, MediaAsset>, AppError> {
        SqliteStore::media_by_ids(self, owner_id, ids).await
    }

    async fn media_timeline(
        &self,
        owner_id: &str,
        kind: &str,
        timezone: &str,
        month: Option<&str>,
    ) -> Result<Vec<rdrive_application::TimelineBucket>, AppError> {
        SqliteStore::media_timeline(self, owner_id, kind, timezone, month).await
    }

    async fn list_media_page(
        &self,
        owner_id: &str,
        filter: &MediaSearchFilter,
        offset: i64,
        after: Option<&str>,
        limit: i64,
    ) -> Result<(Vec<MediaAsset>, bool, Option<String>), AppError> {
        SqliteStore::list_media_page(self, owner_id, filter, offset, after, limit).await
    }

    async fn list_duplicate_media_items(
        &self,
        owner_id: &str,
    ) -> Result<Vec<MediaDuplicateItem>, AppError> {
        SqliteStore::list_duplicate_media_items(self, owner_id).await
    }

    async fn media_node_statuses(
        &self,
        owner_id: &str,
        node_ids: &[String],
    ) -> Result<(Vec<String>, Vec<String>), AppError> {
        SqliteStore::media_node_statuses(self, owner_id, node_ids).await
    }

    async fn get_media_metadata(
        &self,
        owner_id: &str,
        node_id: &str,
    ) -> Result<Option<MediaMetadataView>, AppError> {
        SqliteStore::get_media_metadata(self, owner_id, node_id).await
    }

    async fn finalize_live_photo_group(
        &self,
        owner_id: &str,
        image_node_id: &str,
        motion_node_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::finalize_live_photo_group(self, owner_id, image_node_id, motion_node_id, now)
            .await
    }

    async fn find_live_photo_motion(
        &self,
        owner_id: &str,
        node_id: &str,
        name: &str,
    ) -> Result<Option<Node>, AppError> {
        SqliteStore::find_live_photo_motion(self, owner_id, node_id, name).await
    }

    async fn complete_media_processing(
        &self,
        completed: &CompletedMediaProcessing,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        SqliteStore::complete_media_processing(self, completed, now).await
    }

    async fn fail_media_processing(
        &self,
        failure: &MediaJobFailure,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::fail_media_processing(self, failure, now).await
    }

    async fn get_derivative(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        profile: &str,
    ) -> Result<Option<StoredDerivative>, AppError> {
        SqliteStore::get_derivative(self, owner_id, space, node_id, profile).await
    }

    async fn enqueue_job(&self, job: &NewJob, now: DateTime<Utc>) -> Result<String, AppError> {
        SqliteStore::enqueue_job(self, job, now).await
    }

    async fn claim_jobs(
        &self,
        kind: &str,
        worker_id: &str,
        limit: i64,
        lease_seconds: i64,
        now: DateTime<Utc>,
    ) -> Result<Vec<ClaimedJob>, AppError> {
        SqliteStore::claim_jobs(self, kind, worker_id, limit, lease_seconds, now).await
    }

    async fn renew_job_lease(
        &self,
        job_id: &str,
        lease_token: &str,
        lease_seconds: i64,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        SqliteStore::renew_job_lease(self, job_id, lease_token, lease_seconds, now).await
    }

    async fn complete_job(
        &self,
        job_id: &str,
        lease_token: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        SqliteStore::complete_job(self, job_id, lease_token, now).await
    }

    async fn fail_job(
        &self,
        job_id: &str,
        lease_token: &str,
        retryable: bool,
        error: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<String>, AppError> {
        SqliteStore::fail_job(self, job_id, lease_token, retryable, error, now).await
    }

    async fn list_jobs(
        &self,
        state: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<JobRecord>, AppError> {
        SqliteStore::list_jobs(self, state, limit, offset).await
    }

    async fn retry_job(&self, job_id: &str, now: DateTime<Utc>) -> Result<bool, AppError> {
        SqliteStore::retry_job(self, job_id, now).await
    }

    async fn claim_media_jobs(
        &self,
        limit: i64,
        now: DateTime<Utc>,
    ) -> Result<Vec<MediaProcessingJob>, AppError> {
        SqliteStore::claim_media_jobs(self, limit, now).await
    }

    async fn latest_event_seq(&self, owner_id: &str) -> Result<i64, AppError> {
        SqliteStore::latest_event_seq(self, owner_id).await
    }

    async fn events_after(
        &self,
        owner_id: &str,
        after: i64,
        limit: i64,
    ) -> Result<Vec<ServerEvent>, AppError> {
        SqliteStore::events_after(self, owner_id, after, limit).await
    }

    async fn list_collections(&self, owner_id: &str) -> Result<Vec<Collection>, AppError> {
        SqliteStore::list_collections(self, owner_id).await
    }

    async fn create_collection(
        &self,
        owner_id: &str,
        collection_id: &str,
        name: &str,
        description: &str,
        now: DateTime<Utc>,
    ) -> Result<Collection, AppError> {
        SqliteStore::create_collection(self, owner_id, collection_id, name, description, now).await
    }

    async fn update_collection(
        &self,
        owner_id: &str,
        collection_id: &str,
        name: Option<&str>,
        description: Option<&str>,
        cover_asset_id: Option<Option<&str>>,
        now: DateTime<Utc>,
    ) -> Result<Collection, AppError> {
        SqliteStore::update_collection(
            self,
            owner_id,
            collection_id,
            name,
            description,
            cover_asset_id,
            now,
        )
        .await
    }

    async fn delete_collection(
        &self,
        owner_id: &str,
        collection_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::delete_collection(self, owner_id, collection_id, now).await
    }

    async fn asset_references(
        &self,
        owner_id: &str,
        asset_id: &str,
    ) -> Result<AssetReferences, AppError> {
        SqliteStore::asset_references(self, owner_id, asset_id).await
    }

    async fn trash_asset(
        &self,
        owner_id: &str,
        request: &AssetTrash,
        now: DateTime<Utc>,
    ) -> Result<Vec<Node>, AppError> {
        SqliteStore::trash_asset(self, owner_id, request, now).await
    }

    async fn collection_asset(
        &self,
        owner_id: &str,
        collection_id: &str,
        asset_id: &str,
        add: bool,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::collection_asset(self, owner_id, collection_id, asset_id, add, now).await
    }

    async fn add_collection_item(
        &self,
        owner_id: &str,
        collection_id: &str,
        node_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::add_collection_item(self, owner_id, collection_id, node_id, now).await
    }

    async fn remove_collection_item(
        &self,
        owner_id: &str,
        collection_id: &str,
        node_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::remove_collection_item(self, owner_id, collection_id, node_id, now).await
    }

    async fn list_collection_items(
        &self,
        owner_id: &str,
        collection_id: &str,
    ) -> Result<Vec<MediaAsset>, AppError> {
        SqliteStore::list_collection_items(self, owner_id, collection_id).await
    }

    async fn get_collection(
        &self,
        owner_id: &str,
        collection_id: &str,
    ) -> Result<Collection, AppError> {
        SqliteStore::get_collection(self, owner_id, collection_id).await
    }

    async fn insert_access_link_targets(
        &self,
        link_id: &str,
        node_ids: &[String],
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::insert_access_link_targets(self, link_id, node_ids, now).await
    }

    async fn share_link_targets(&self, link_id: &str) -> Result<Vec<PublicShareItem>, AppError> {
        SqliteStore::share_link_targets(self, link_id).await
    }

    async fn share_link_target_count(&self, link_id: &str) -> Result<i64, AppError> {
        SqliteStore::share_link_target_count(self, link_id).await
    }

    async fn public_folder_items(
        &self,
        owner_id: &str,
        folder_id: &str,
    ) -> Result<Vec<PublicShareItem>, AppError> {
        SqliteStore::public_folder_items(self, owner_id, folder_id).await
    }

    async fn public_collection_items(
        &self,
        owner_id: &str,
        collection_id: &str,
    ) -> Result<Vec<PublicShareItem>, AppError> {
        SqliteStore::public_collection_items(self, owner_id, collection_id).await
    }

    async fn node_in_shared_folder(
        &self,
        owner_id: &str,
        node_id: &str,
        folder_id: &str,
        include_root: bool,
    ) -> Result<bool, AppError> {
        SqliteStore::node_in_shared_folder(self, owner_id, node_id, folder_id, include_root).await
    }

    async fn node_visible(&self, owner_id: &str, node_id: &str) -> Result<bool, AppError> {
        SqliteStore::node_visible(self, owner_id, node_id).await
    }

    async fn node_visible_in_collection(
        &self,
        owner_id: &str,
        collection_id: &str,
        node_id: &str,
    ) -> Result<bool, AppError> {
        SqliteStore::node_visible_in_collection(self, owner_id, collection_id, node_id).await
    }

    async fn reserve_link_upload(
        &self,
        link_id: &str,
        size_bytes: i64,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        SqliteStore::reserve_link_upload(self, link_id, size_bytes, now).await
    }

    async fn release_link_upload(&self, link_id: &str, size_bytes: i64) -> Result<(), AppError> {
        SqliteStore::release_link_upload(self, link_id, size_bytes).await
    }

    async fn set_media_favorite(
        &self,
        owner_id: &str,
        asset_id: &str,
        favorite: bool,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::set_media_favorite(self, owner_id, asset_id, favorite, now).await
    }

    async fn set_media_archived(
        &self,
        owner_id: &str,
        asset_id: &str,
        archived: bool,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::set_media_archived(self, owner_id, asset_id, archived, now).await
    }

    async fn set_media_capture_time(
        &self,
        owner_id: &str,
        asset_id: &str,
        capture_time: Option<DateTime<Utc>>,
        manual: bool,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::set_media_capture_time(self, owner_id, asset_id, capture_time, manual, now)
            .await
    }

    async fn create_pairing(
        &self,
        owner_id: &str,
        code_hash: &str,
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::create_pairing(self, owner_id, code_hash, expires_at, now).await
    }

    async fn list_devices(&self, owner_id: &str) -> Result<Vec<Device>, AppError> {
        SqliteStore::list_devices(self, owner_id).await
    }

    async fn exchange_pairing(
        &self,
        code_hash: &str,
        device: &Device,
        credential_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<String>, AppError> {
        SqliteStore::exchange_pairing(self, code_hash, device, credential_hash, now).await
    }

    async fn device_by_credential(
        &self,
        credential_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<Device>, AppError> {
        SqliteStore::device_by_credential(self, credential_hash, now).await
    }

    async fn create_sync_profile(&self, profile: &SyncProfile) -> Result<SyncProfile, AppError> {
        SqliteStore::create_sync_profile(self, profile).await
    }

    async fn list_sync_profiles(
        &self,
        owner_id: &str,
        device_id: &str,
    ) -> Result<Vec<SyncProfile>, AppError> {
        SqliteStore::list_sync_profiles(self, owner_id, device_id).await
    }

    async fn revoke_device(
        &self,
        owner_id: &str,
        device_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        SqliteStore::revoke_device(self, owner_id, device_id, now).await
    }

    async fn sync_high_water(&self, owner_id: &str) -> Result<(i64, i64), AppError> {
        SqliteStore::sync_high_water(self, owner_id).await
    }

    async fn sync_bootstrap_snapshot(
        &self,
        owner_id: &str,
    ) -> Result<(i64, Vec<Node>, Vec<Collection>), AppError> {
        SqliteStore::sync_bootstrap_snapshot(self, owner_id).await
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
        SqliteStore::sync_snapshot_page(self, owner_id, device_id, snapshot_id, cursor, limit, now)
            .await
    }

    async fn sync_changes(
        &self,
        owner_id: &str,
        after: i64,
        limit: i64,
    ) -> Result<Option<(Vec<SyncChange>, i64)>, AppError> {
        SqliteStore::sync_changes(self, owner_id, after, limit).await
    }

    async fn reconcile_device_assets(
        &self,
        owner_id: &str,
        device_id: &str,
        assets: &[DeviceAssetInput],
        now: DateTime<Utc>,
    ) -> Result<Vec<DeviceAssetStatus>, AppError> {
        SqliteStore::reconcile_device_assets(self, owner_id, device_id, assets, now).await
    }

    async fn apply_sync_mutation(
        &self,
        owner_id: &str,
        device_id: &str,
        mutation: &SyncMutation,
        v2: bool,
        now: DateTime<Utc>,
    ) -> Result<(SyncApplyResult, bool), AppError> {
        SqliteStore::apply_sync_mutation(self, owner_id, device_id, mutation, v2, now).await
    }

    async fn cleanup(
        &self,
        now: DateTime<Utc>,
        trash_retention_days: i64,
    ) -> Result<CleanupReport, AppError> {
        SqliteStore::cleanup(self, now, trash_retention_days).await
    }

    async fn confirm_blob_deletions(&self, locators: &[BlobLocator]) -> Result<u64, AppError> {
        SqliteStore::confirm_blob_deletions(self, locators).await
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
        kind: row.try_get("kind")?,
        collection_id: row.try_get("collection_id")?,
        upload_max_files: row.try_get("upload_max_files")?,
        upload_max_file_size: row.try_get("upload_max_file_size")?,
        upload_max_total_size: row.try_get("upload_max_total_size")?,
        upload_allowed_extensions: row.try_get("upload_allowed_extensions")?,
        upload_count: row.try_get("upload_count")?,
        upload_bytes: row.try_get("upload_bytes")?,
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
        favorite: row.try_get::<bool, _>("favorite").unwrap_or(false),
        archived: row.try_get::<bool, _>("archived").unwrap_or(false),
        capture_time_manual: row
            .try_get::<bool, _>("capture_time_manual")
            .unwrap_or(false),
    })
}

pub(crate) const COLLECTION_COLUMNS: &str = "
    c.id, c.owner_id, c.name, c.description, c.created_at, c.updated_at,
    (SELECT COUNT(*) FROM visible_collection_assets ci WHERE ci.collection_id = c.id) AS item_count,
    COALESCE(
        CASE WHEN c.cover_asset_id IS NOT NULL AND EXISTS (
            SELECT 1 FROM visible_collection_assets ci
            WHERE ci.collection_id = c.id AND ci.asset_id = c.cover_asset_id
        ) THEN c.cover_asset_id END,
        (SELECT ci.asset_id FROM visible_collection_assets ci
         WHERE ci.collection_id = c.id
         ORDER BY ci.added_at DESC, ci.asset_id DESC LIMIT 1)
    ) AS cover_asset_id,
    (SELECT n.id FROM ordinary_nodes n
     JOIN media_assets cm ON cm.file_id = n.file_id AND cm.owner_id = n.owner_id
     WHERE cm.id = COALESCE(
         CASE WHEN c.cover_asset_id IS NOT NULL AND EXISTS (
             SELECT 1 FROM visible_collection_assets ci
             WHERE ci.collection_id = c.id AND ci.asset_id = c.cover_asset_id
         ) THEN c.cover_asset_id END,
         (SELECT ci.asset_id FROM visible_collection_assets ci
          WHERE ci.collection_id = c.id
          ORDER BY ci.added_at DESC, ci.asset_id DESC LIMIT 1)
     )
     ORDER BY n.created_at, n.id LIMIT 1) AS cover_node_id
";

fn row_to_collection(row: &sqlx::sqlite::SqliteRow) -> Result<Collection, sqlx::Error> {
    Ok(Collection {
        id: row.try_get("id")?,
        owner_id: row.try_get("owner_id")?,
        name: row.try_get("name")?,
        description: row.try_get("description")?,
        item_count: row.try_get("item_count")?,
        cover_asset_id: row.try_get("cover_asset_id")?,
        cover_node_id: row.try_get("cover_node_id")?,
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
    sqlx::query_scalar(
        "UPDATE users SET current_seq = current_seq + 1
         WHERE id = ? RETURNING current_seq",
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

async fn prune_node_history(
    tx: &mut Transaction<'_, Sqlite>,
    owner_id: &str,
    node_id: &str,
    now: DateTime<Utc>,
) -> Result<u64, AppError> {
    const RETAINED_OLD_VERSIONS: i64 = 7;
    let cutoff = now - chrono::Duration::days(7);
    let candidates: Vec<(String, String)> = sqlx::query_as(
        r#"WITH ranked AS (
               SELECT v.id, v.blob_id, v.created_at,
                      ROW_NUMBER() OVER (
                          ORDER BY v.version DESC, v.created_at DESC, v.id DESC
                      ) AS history_rank
               FROM node_versions v
               JOIN nodes n ON n.id = v.node_id
               WHERE v.node_id = ? AND n.owner_id = ?
                 AND v.id <> n.current_version_id
                 AND NOT EXISTS (
                     SELECT 1 FROM image_publications p
                     WHERE p.node_version_id = v.id
                 )
           )
           SELECT id, blob_id
           FROM ranked
           WHERE history_rank > ? OR created_at <= ?"#,
    )
    .bind(node_id)
    .bind(owner_id)
    .bind(RETAINED_OLD_VERSIONS)
    .bind(cutoff)
    .fetch_all(&mut **tx)
    .await
    .map_err(database_error)?;
    let mut removed = 0_u64;
    for (version_id, blob_id) in candidates {
        removed += sqlx::query("DELETE FROM node_versions WHERE id = ? AND node_id = ?")
            .bind(version_id)
            .bind(node_id)
            .execute(&mut **tx)
            .await
            .map_err(database_error)?
            .rows_affected();
        sqlx::query("UPDATE blobs SET ref_count = MAX(ref_count - 1, 0) WHERE id = ?")
            .bind(blob_id)
            .execute(&mut **tx)
            .await
            .map_err(database_error)?;
    }
    Ok(removed)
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
        "SELECT m.id, m.file_id,
                COALESCE(m.motion_file_id, (
                    SELECT clip.file_id
                    FROM ordinary_nodes cover
                    JOIN live_photo_groups pair ON pair.image_node_id = cover.id
                      AND pair.owner_id = cover.owner_id
                    JOIN ordinary_nodes clip ON clip.id = pair.motion_node_id
                      AND clip.owner_id = pair.owner_id
                    WHERE cover.owner_id = m.owner_id AND cover.file_id = m.file_id
                      AND cover.kind = 'file' AND clip.kind = 'file'
                    ORDER BY pair.updated_at DESC, clip.id
                    LIMIT 1
                )) AS motion_file_id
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
            "INSERT OR IGNORE INTO resource_links(collection_id, asset_id, added_at)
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
        sqlx::query("DELETE FROM resource_links WHERE collection_id=? AND asset_id=?")
            .bind(collection_id)
            .bind(asset_id)
            .execute(&mut **tx)
            .await
            .map_err(database_error)?
            .rows_affected()
    };
    if removed > 0 {
        if !add {
            sqlx::query(
                "UPDATE collections SET cover_asset_id = NULL
                 WHERE id = ? AND owner_id = ? AND cover_asset_id = ?",
            )
            .bind(collection_id)
            .bind(owner_id)
            .bind(asset_id)
            .execute(&mut **tx)
            .await
            .map_err(database_error)?;
        }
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
    let sql =
        format!("SELECT {COLLECTION_COLUMNS} FROM collections c WHERE c.id = ? AND c.owner_id = ?");
    let row = sqlx::query(&sql)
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
        let schema_version_rows: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM schema_meta WHERE key = 'schema_version'")
                .fetch_one(store.pool())
                .await
                .unwrap();
        assert_eq!(schema_version_rows, 0);
        for table in [
            "blobs",
            "media_derivatives",
            "upload_sessions",
            "storage_gc_queue",
        ] {
            let column: Option<String> = sqlx::query_scalar(&format!(
                "SELECT name FROM pragma_table_info('{table}') WHERE name = 'storage_id'"
            ))
            .fetch_optional(store.pool())
            .await
            .unwrap();
            assert_eq!(column.as_deref(), Some("storage_id"));
        }
        let tables: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'",
        )
        .fetch_one(store.pool())
        .await
        .unwrap();
        assert_eq!(tables, 30);
        for table in ["files", "resource_links", "users", "node_versions"] {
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
        let schema_version_rows: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM schema_meta WHERE key = 'schema_version'")
                .fetch_one(reopened.pool())
                .await
                .unwrap();
        assert_eq!(schema_version_rows, 0);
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
