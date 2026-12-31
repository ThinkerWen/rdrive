use std::{path::Path, pin::Pin};

use async_trait::async_trait;
use bytes::Bytes;
use chrono::{DateTime, Utc};
use futures_util::Stream;
use rdrive_domain::{
    AccessLink, AppError, BlobLocator, Collection, Device, FileInfo, MediaAsset,
    MediaDuplicateItem, MediaMetadataView, MediaSearchFilter, Node, NodeKind, NodeSpace,
    SyncChange, SyncProfile, UploadConflictPolicy, UploadPart, UploadSession, User,
};

use crate::models::{
    ApiTokenRecord, AssetReferences, AssetTrash, BackupRuntimeState, BackupSettings, ClaimedJob,
    CleanupReport, CompletedMediaProcessing, DatabaseBackupSnapshot, DeviceAssetInput,
    DeviceAssetStatus, JobRecord, MediaCompressionInput, MediaCompressionOutput, MediaJobFailure,
    MediaProcessInput, MediaProcessOutput, MediaProcessingJob, MediaRebuildReport, NewBlob,
    NewImagePublication, NewJob, ServerEvent, SnapshotPage, StorageBackend, StorageMigrationItem,
    StorageMigrationJob, StorageObjectKind, StorageObjectRecord, StorageSettings, StorageUsageView,
    StoredDerivative, StoredImagePublication, StoredImagebedRequest, StoredObject,
    StoredStorageSettings, StoredUserAvatar, SyncApplyResult, SyncMutation, UploadCheck,
    UploadFinalizeResult, VersionFileInfo,
};

pub type ChunkStream = Pin<Box<dyn Stream<Item = Result<Bytes, std::io::Error>> + Send + 'static>>;
pub type ByteReader = Pin<Box<dyn tokio::io::AsyncRead + Send + Unpin + 'static>>;

#[derive(Debug, Clone)]
pub struct BackupStoredFile {
    pub key: String,
    pub size_bytes: u64,
}

#[async_trait]
pub trait BackupStorage: Send + Sync {
    async fn put_file(&self, key: &str, source: &Path) -> Result<(), AppError>;
    async fn copy_to_path(&self, key: &str, target: &Path) -> Result<(), AppError>;
    async fn delete_prefix(&self, prefix: &str) -> Result<(), AppError>;
    async fn list(&self, prefix: &str) -> Result<Vec<BackupStoredFile>, AppError>;
}

#[async_trait]
pub trait BackupStorageFactory: Send + Sync {
    async fn create(
        &self,
        settings: &crate::BackupRemoteSettings,
    ) -> Result<std::sync::Arc<dyn BackupStorage>, AppError>;
}

#[async_trait]
pub trait Clock: Send + Sync {
    fn now(&self) -> DateTime<Utc>;
}

#[async_trait]
pub trait PasswordHasher: Send + Sync {
    async fn hash(&self, password: &str) -> Result<String, AppError>;
    async fn verify(&self, password: &str, hash: &str) -> Result<bool, AppError>;
}

#[async_trait]
pub trait BlobStore: Send + Sync {
    fn default_storage_id(&self) -> &str;

    async fn apply_storage_settings(&self, settings: &StorageSettings) -> Result<(), AppError> {
        if settings.backend == StorageBackend::Local {
            Ok(())
        } else {
            Err(AppError::BadRequest(
                "当前运行实例不支持切换到该存储后端".to_string(),
            ))
        }
    }

    async fn write_part(
        &self,
        session_id: &str,
        part_no: i64,
        stream: ChunkStream,
        max_bytes: u64,
    ) -> Result<StoredObject, AppError>;

    async fn assemble_upload(
        &self,
        session_id: &str,
        part_numbers: &[i64],
        target: &BlobLocator,
    ) -> Result<StoredObject, AppError>;

    async fn checksum_upload(
        &self,
        session_id: &str,
        part_numbers: &[i64],
    ) -> Result<StoredObject, AppError>;

    async fn put_bytes(&self, target: &BlobLocator, bytes: Bytes)
    -> Result<StoredObject, AppError>;

    async fn copy_to_path(&self, source: &BlobLocator, target: &Path) -> Result<(), AppError>;

    async fn put_file(&self, target: &BlobLocator, source: &Path)
    -> Result<StoredObject, AppError>;

    async fn open(
        &self,
        source: &BlobLocator,
        offset: u64,
        length: u64,
    ) -> Result<ByteReader, AppError>;

    async fn object_size(&self, source: &BlobLocator) -> Result<u64, AppError>;

    async fn delete(&self, target: &BlobLocator) -> Result<(), AppError>;

    async fn discard_upload(&self, session_id: &str) -> Result<(), AppError>;
}

#[async_trait]
pub trait MediaProcessor: Send + Sync {
    async fn process(&self, input: MediaProcessInput) -> Result<MediaProcessOutput, AppError>;
    async fn compress_image(
        &self,
        input: MediaCompressionInput,
    ) -> Result<MediaCompressionOutput, AppError>;
}

#[async_trait]
pub trait DriveStore: Send + Sync {
    async fn site_overrides(&self) -> Result<crate::SiteOverrides, AppError>;
    async fn patch_site_overrides(
        &self,
        settings: serde_json::Value,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;
    async fn has_users(&self) -> Result<bool, AppError>;
    async fn create_initial_user(&self, user: &User) -> Result<User, AppError>;

    async fn storage_settings(&self) -> Result<Option<StoredStorageSettings>, AppError>;
    async fn save_storage_settings(
        &self,
        settings: &StorageSettings,
        now: DateTime<Utc>,
    ) -> Result<StoredStorageSettings, AppError>;
    async fn storage_has_objects(&self, storage_id: &str) -> Result<bool, AppError>;
    async fn storage_usage(&self, now: DateTime<Utc>) -> Result<StorageUsageView, AppError>;
    async fn storage_objects(&self) -> Result<Vec<StorageObjectRecord>, AppError>;
    async fn pin_backup_objects(
        &self,
        backup_id: &str,
        objects: &[StorageObjectRecord],
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;
    async fn refresh_backup_pins(
        &self,
        backup_id: &str,
        expires_at: DateTime<Utc>,
    ) -> Result<(), AppError>;
    async fn release_backup_pins(&self, backup_id: &str) -> Result<(), AppError>;
    async fn create_storage_migration(
        &self,
        target_storage_id: &str,
        now: DateTime<Utc>,
    ) -> Result<StorageMigrationJob, AppError>;
    async fn latest_storage_migration(&self) -> Result<Option<StorageMigrationJob>, AppError>;
    async fn cancel_storage_migration(
        &self,
        job_id: &str,
        now: DateTime<Utc>,
    ) -> Result<StorageMigrationJob, AppError>;
    async fn retry_storage_migration(
        &self,
        job_id: &str,
        target_storage_id: &str,
        now: DateTime<Utc>,
    ) -> Result<StorageMigrationJob, AppError>;
    async fn claim_storage_migration(
        &self,
        now: DateTime<Utc>,
    ) -> Result<Option<StorageMigrationJob>, AppError>;
    async fn next_storage_migration_item(
        &self,
        job_id: &str,
    ) -> Result<Option<StorageMigrationItem>, AppError>;
    async fn finish_storage_migration_item(
        &self,
        job_id: &str,
        item: &StorageMigrationItem,
        state: &str,
        message: Option<&str>,
        migrated_bytes: i64,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;
    async fn storage_migration_cancel_requested(&self, job_id: &str) -> Result<bool, AppError>;
    async fn finish_storage_migration(
        &self,
        job_id: &str,
        state: &str,
        last_error: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;
    async fn storage_object(
        &self,
        kind: StorageObjectKind,
        id: &str,
    ) -> Result<Option<StorageObjectRecord>, AppError>;
    async fn switch_storage_object(
        &self,
        object: &StorageObjectRecord,
        target: &BlobLocator,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError>;
    async fn confirm_storage_gc(&self, locators: &[BlobLocator]) -> Result<u64, AppError>;
    async fn backup_database(
        &self,
        destination: std::path::PathBuf,
        now: DateTime<Utc>,
    ) -> Result<DatabaseBackupSnapshot, AppError>;
    async fn verify_database_backup(&self, path: std::path::PathBuf) -> Result<(), AppError>;
    async fn backup_settings(&self) -> Result<BackupSettings, AppError>;
    async fn save_backup_settings(
        &self,
        settings: &BackupSettings,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;
    async fn backup_runtime_state(&self) -> Result<BackupRuntimeState, AppError>;
    async fn save_backup_runtime_state(
        &self,
        state: &BackupRuntimeState,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;
    async fn rebuild_media_derivatives(
        &self,
        now: DateTime<Utc>,
    ) -> Result<MediaRebuildReport, AppError>;

    async fn imagebed_enabled(&self) -> Result<bool, AppError>;
    async fn save_imagebed_enabled(
        &self,
        enabled: bool,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;
    async fn imagebed_compression_enabled(&self) -> Result<bool, AppError>;
    async fn save_imagebed_compression_enabled(
        &self,
        enabled: bool,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;
    async fn instance_id(&self) -> Result<Option<String>, AppError>;
    async fn save_instance_id(&self, instance_id: &str, now: DateTime<Utc>)
    -> Result<(), AppError>;

    async fn user_by_username(&self, username: &str) -> Result<Option<User>, AppError>;
    async fn user_by_id(&self, user_id: &str) -> Result<Option<User>, AppError>;
    async fn user_avatar(&self, owner_id: &str) -> Result<Option<StoredUserAvatar>, AppError>;
    async fn replace_user_avatar(
        &self,
        avatar: &StoredUserAvatar,
    ) -> Result<Option<StoredUserAvatar>, AppError>;
    async fn delete_user_avatar(
        &self,
        owner_id: &str,
    ) -> Result<Option<StoredUserAvatar>, AppError>;
    async fn insert_session(
        &self,
        session_id: &str,
        user_id: &str,
        token_hash: &str,
        client_name: &str,
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;
    async fn user_by_session(
        &self,
        token_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<User>, AppError>;
    async fn delete_session(&self, token_hash: &str) -> Result<(), AppError>;
    async fn session_active(
        &self,
        owner_id: &str,
        hash: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError>;
    async fn list_sessions(
        &self,
        owner_id: &str,
        current_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Vec<crate::SessionView>, AppError>;
    async fn revoke_session(&self, owner_id: &str, session_id: &str) -> Result<bool, AppError>;
    async fn revoke_other_sessions(
        &self,
        owner_id: &str,
        current_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<u64, AppError>;
    async fn change_user_password(
        &self,
        owner_id: &str,
        password_hash: &str,
        current_session_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<u64, AppError>;
    async fn insert_security_event(
        &self,
        owner_id: &str,
        kind: &str,
        client_name: &str,
        metadata_json: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;
    async fn list_security_events(
        &self,
        owner_id: &str,
        limit: i64,
    ) -> Result<Vec<crate::SecurityEventView>, AppError>;

    async fn insert_api_token(&self, token: &ApiTokenRecord) -> Result<(), AppError>;
    async fn revoke_api_tokens(
        &self,
        owner_id: &str,
        purpose: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;
    async fn active_api_token(
        &self,
        owner_id: &str,
        purpose: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<ApiTokenRecord>, AppError>;
    async fn api_token_by_key_id(&self, key_id: &str) -> Result<Option<ApiTokenRecord>, AppError>;
    async fn touch_api_token(&self, token_id: &str, now: DateTime<Utc>) -> Result<(), AppError>;

    async fn insert_image_publication(
        &self,
        publication: &NewImagePublication,
    ) -> Result<bool, AppError>;
    async fn image_publication_by_slug(
        &self,
        slug: &str,
        extension: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<StoredImagePublication>, AppError>;
    async fn image_publication_by_id(
        &self,
        owner_id: &str,
        id: &str,
    ) -> Result<Option<StoredImagePublication>, AppError>;
    async fn list_image_publications(
        &self,
        owner_id: &str,
        now: DateTime<Utc>,
    ) -> Result<Vec<StoredImagePublication>, AppError>;
    async fn imagebed_request(
        &self,
        owner_id: &str,
        idempotency_key: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<StoredImagebedRequest>, AppError>;
    async fn save_imagebed_request(
        &self,
        owner_id: &str,
        idempotency_key: &str,
        checksum_sha256: &str,
        response_json: &str,
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError>;

    async fn vault_password_hash(&self, owner_id: &str) -> Result<Option<String>, AppError>;
    async fn create_vault_password(
        &self,
        owner_id: &str,
        password_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;
    async fn change_vault_password(
        &self,
        owner_id: &str,
        password_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError>;
    async fn insert_vault_grant(
        &self,
        grant_id: &str,
        owner_id: &str,
        token_hash: &str,
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;
    async fn vault_grant_expiry(
        &self,
        owner_id: &str,
        token_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<DateTime<Utc>>, AppError>;
    async fn revoke_vault_grants(&self, owner_id: &str, now: DateTime<Utc>)
    -> Result<(), AppError>;

    #[allow(clippy::too_many_arguments)]
    async fn list_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        parent_id: Option<&str>,
        kind: Option<NodeKind>,
        query: Option<&str>,
        text_only: bool,
        page: Option<&crate::DirectoryPage>,
    ) -> Result<Vec<Node>, AppError>;
    async fn list_all_nodes(&self, owner_id: &str) -> Result<Vec<Node>, AppError>;
    async fn list_subtree_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
    ) -> Result<Vec<Node>, AppError>;
    async fn set_favorite(
        &self,
        owner_id: &str,
        node_id: &str,
        now: DateTime<Utc>,
        favorite: bool,
    ) -> Result<(), AppError>;
    async fn is_favorite(&self, owner_id: &str, node_id: &str) -> Result<bool, AppError>;
    async fn list_favorite_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        limit: i64,
    ) -> Result<Vec<Node>, AppError>;
    async fn touch_recent_access(
        &self,
        owner_id: &str,
        node_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;
    async fn list_recent_accessed_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        limit: i64,
    ) -> Result<Vec<Node>, AppError>;
    async fn list_recent_uploaded_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        limit: i64,
    ) -> Result<Vec<Node>, AppError>;
    async fn search_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        query: &str,
        limit: i64,
    ) -> Result<Vec<Node>, AppError>;
    async fn list_favorite_nodes_page(
        &self,
        owner_id: &str,
        space: NodeSpace,
        limit: i64,
        cursor: Option<&str>,
    ) -> Result<crate::NodeCursorPage, AppError>;
    async fn list_recent_accessed_nodes_page(
        &self,
        owner_id: &str,
        space: NodeSpace,
        limit: i64,
        cursor: Option<&str>,
    ) -> Result<crate::NodeCursorPage, AppError>;
    async fn list_recent_uploaded_nodes_page(
        &self,
        owner_id: &str,
        space: NodeSpace,
        limit: i64,
        cursor: Option<&str>,
    ) -> Result<crate::NodeCursorPage, AppError>;
    async fn search_nodes_page(
        &self,
        owner_id: &str,
        space: NodeSpace,
        query: &str,
        limit: i64,
        cursor: Option<&str>,
    ) -> Result<crate::NodeCursorPage, AppError>;
    async fn node_path(
        &self,
        owner_id: &str,
        node_id: &str,
        space: NodeSpace,
    ) -> Result<Option<String>, AppError>;
    async fn get_node(
        &self,
        owner_id: &str,
        node_id: &str,
        include_trash: bool,
    ) -> Result<Option<Node>, AppError>;
    async fn create_folder(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        parent_id: Option<&str>,
        name: &str,
        now: DateTime<Utc>,
    ) -> Result<Node, AppError>;
    async fn update_node(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        name: Option<&str>,
        parent_id: Option<Option<&str>>,
        now: DateTime<Utc>,
    ) -> Result<Node, AppError>;

    async fn copy_node(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        parent_id: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<Node, AppError>;

    async fn trash_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_ids: &[String],
        now: DateTime<Utc>,
    ) -> Result<Vec<Node>, AppError>;
    async fn list_trash(&self, owner_id: &str, space: NodeSpace) -> Result<Vec<Node>, AppError>;
    async fn restore_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_ids: &[String],
        now: DateTime<Utc>,
    ) -> Result<Vec<Node>, AppError>;
    async fn purge_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_ids: &[String],
        now: DateTime<Utc>,
    ) -> Result<Vec<String>, AppError>;

    async fn create_upload(&self, upload: &UploadSession) -> Result<UploadSession, AppError>;
    async fn get_upload(
        &self,
        owner_id: &str,
        session_id: &str,
    ) -> Result<Option<UploadSession>, AppError>;
    async fn save_upload_part(&self, part: &UploadPart) -> Result<(), AppError>;
    async fn list_upload_parts(&self, session_id: &str) -> Result<Vec<UploadPart>, AppError>;
    async fn set_upload_checksum(
        &self,
        owner_id: &str,
        session_id: &str,
        checksum_sha256: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;
    #[allow(clippy::too_many_arguments)]
    async fn check_upload_conflicts(
        &self,
        owner_id: &str,
        space: NodeSpace,
        parent_id: Option<&str>,
        name: &str,
        size_bytes: i64,
        checksum_sha256: &str,
    ) -> Result<UploadCheck, AppError>;
    async fn finalize_upload(
        &self,
        owner_id: &str,
        session_id: &str,
        blob: &NewBlob,
        policy: UploadConflictPolicy,
        expected: Option<(&str, i64)>,
        now: DateTime<Utc>,
    ) -> Result<UploadFinalizeResult, AppError>;
    #[allow(clippy::too_many_arguments)]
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
    ) -> Result<UploadFinalizeResult, AppError>;
    async fn cancel_upload(
        &self,
        owner_id: &str,
        session_id: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<UploadSession>, AppError>;

    async fn get_file_info(
        &self,
        owner_id: &str,
        node_id: &str,
        include_trash: bool,
    ) -> Result<Option<FileInfo>, AppError>;
    async fn list_node_versions(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
    ) -> Result<Vec<crate::NodeVersionView>, AppError>;
    async fn get_node_version(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        version_id: &str,
    ) -> Result<Option<VersionFileInfo>, AppError>;
    async fn restore_node_version(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        version_id: &str,
        now: DateTime<Utc>,
    ) -> Result<Node, AppError>;
    async fn delete_node_version(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        version_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;
    async fn prune_file_history(&self, now: DateTime<Utc>) -> Result<u64, AppError>;
    #[allow(clippy::too_many_arguments)]
    async fn create_document_file(
        &self,
        owner_id: &str,
        node_id: &str,
        parent_id: Option<&str>,
        name: &str,
        mime_type: &str,
        blob: &NewBlob,
        now: DateTime<Utc>,
    ) -> Result<Node, AppError>;
    async fn replace_file_version(
        &self,
        owner_id: &str,
        node_id: &str,
        expected_version: i64,
        mime_type: &str,
        blob: &NewBlob,
        now: DateTime<Utc>,
    ) -> Result<Node, AppError>;

    async fn insert_access_link(&self, link: &AccessLink) -> Result<AccessLink, AppError>;
    async fn list_access_links(&self, owner_id: &str) -> Result<Vec<AccessLink>, AppError>;
    async fn access_link(&self, token: &str) -> Result<Option<AccessLink>, AppError>;
    async fn revoke_access_link(
        &self,
        owner_id: &str,
        link_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;
    async fn update_access_link_password(
        &self,
        owner_id: &str,
        link_id: &str,
        password_hash: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<AccessLink, AppError>;
    async fn increment_link_view(
        &self,
        link_id: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError>;
    async fn increment_link_download(
        &self,
        link_id: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError>;
    async fn create_access_grant(
        &self,
        grant_id: &str,
        link_id: &str,
        token_hash: &str,
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;
    async fn validate_access_grant(
        &self,
        link_id: &str,
        token_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError>;

    async fn list_media(
        &self,
        owner_id: &str,
        filter: &MediaSearchFilter,
    ) -> Result<Vec<MediaAsset>, AppError>;
    async fn media_map_buckets(
        &self,
        owner_id: &str,
        cell: f64,
        bbox: Option<(f64, f64, f64, f64)>,
    ) -> Result<Vec<crate::MediaMapBucket>, AppError>;
    async fn media_by_ids(
        &self,
        owner_id: &str,
        ids: &[String],
    ) -> Result<std::collections::HashMap<String, MediaAsset>, AppError>;
    async fn media_timeline(
        &self,
        owner_id: &str,
        kind: &str,
        timezone: &str,
        month: Option<&str>,
    ) -> Result<Vec<crate::TimelineBucket>, AppError>;
    async fn list_media_page(
        &self,
        owner_id: &str,
        filter: &MediaSearchFilter,
        offset: i64,
        after: Option<&str>,
        limit: i64,
    ) -> Result<(Vec<MediaAsset>, bool, Option<String>), AppError>;
    async fn list_duplicate_media_items(
        &self,
        owner_id: &str,
    ) -> Result<Vec<MediaDuplicateItem>, AppError>;
    async fn media_node_statuses(
        &self,
        owner_id: &str,
        node_ids: &[String],
    ) -> Result<(Vec<String>, Vec<String>), AppError>;
    async fn get_media_metadata(
        &self,
        owner_id: &str,
        node_id: &str,
    ) -> Result<Option<MediaMetadataView>, AppError>;
    async fn finalize_live_photo_group(
        &self,
        owner_id: &str,
        image_node_id: &str,
        motion_node_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;
    async fn enqueue_job(&self, job: &NewJob, now: DateTime<Utc>) -> Result<String, AppError>;
    async fn claim_jobs(
        &self,
        kind: &str,
        worker_id: &str,
        limit: i64,
        lease_seconds: i64,
        now: DateTime<Utc>,
    ) -> Result<Vec<ClaimedJob>, AppError>;
    async fn renew_job_lease(
        &self,
        job_id: &str,
        lease_token: &str,
        lease_seconds: i64,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError>;
    async fn complete_job(
        &self,
        job_id: &str,
        lease_token: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError>;
    async fn fail_job(
        &self,
        job_id: &str,
        lease_token: &str,
        retryable: bool,
        error: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<String>, AppError>;
    async fn list_jobs(
        &self,
        state: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<JobRecord>, AppError>;
    async fn retry_job(&self, job_id: &str, now: DateTime<Utc>) -> Result<bool, AppError>;
    async fn latest_event_seq(&self, owner_id: &str) -> Result<i64, AppError>;
    async fn events_after(
        &self,
        owner_id: &str,
        after: i64,
        limit: i64,
    ) -> Result<Vec<ServerEvent>, AppError>;
    async fn claim_media_jobs(
        &self,
        limit: i64,
        now: DateTime<Utc>,
    ) -> Result<Vec<MediaProcessingJob>, AppError>;
    async fn find_live_photo_motion(
        &self,
        owner_id: &str,
        node_id: &str,
        name: &str,
    ) -> Result<Option<Node>, AppError>;
    async fn complete_media_processing(
        &self,
        completed: &CompletedMediaProcessing,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError>;
    async fn fail_media_processing(
        &self,
        failure: &MediaJobFailure,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;
    async fn get_derivative(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        profile: &str,
    ) -> Result<Option<StoredDerivative>, AppError>;
    async fn list_collections(&self, owner_id: &str) -> Result<Vec<Collection>, AppError>;
    async fn create_collection(
        &self,
        owner_id: &str,
        collection_id: &str,
        name: &str,
        description: &str,
        now: DateTime<Utc>,
    ) -> Result<Collection, AppError>;
    async fn update_collection(
        &self,
        owner_id: &str,
        collection_id: &str,
        name: Option<&str>,
        description: Option<&str>,
        cover_asset_id: Option<Option<&str>>,
        now: DateTime<Utc>,
    ) -> Result<Collection, AppError>;
    async fn delete_collection(
        &self,
        owner_id: &str,
        collection_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;
    async fn asset_references(
        &self,
        owner_id: &str,
        asset_id: &str,
    ) -> Result<AssetReferences, AppError>;

    async fn trash_asset(
        &self,
        owner_id: &str,
        request: &AssetTrash,
        now: DateTime<Utc>,
    ) -> Result<Vec<Node>, AppError>;

    async fn collection_asset(
        &self,
        owner_id: &str,
        collection_id: &str,
        asset_id: &str,
        add: bool,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;

    async fn add_collection_item(
        &self,
        owner_id: &str,
        collection_id: &str,
        node_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;
    async fn remove_collection_item(
        &self,
        owner_id: &str,
        collection_id: &str,
        node_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;
    async fn list_collection_items(
        &self,
        owner_id: &str,
        collection_id: &str,
    ) -> Result<Vec<MediaAsset>, AppError>;
    async fn get_collection(
        &self,
        owner_id: &str,
        collection_id: &str,
    ) -> Result<Collection, AppError>;
    async fn insert_access_link_targets(
        &self,
        link_id: &str,
        node_ids: &[String],
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;
    async fn share_link_targets(
        &self,
        link_id: &str,
    ) -> Result<Vec<crate::PublicShareItem>, AppError>;
    async fn share_link_target_count(&self, link_id: &str) -> Result<i64, AppError>;
    async fn public_folder_items(
        &self,
        owner_id: &str,
        folder_id: &str,
    ) -> Result<Vec<crate::PublicShareItem>, AppError>;
    async fn public_collection_items(
        &self,
        owner_id: &str,
        collection_id: &str,
    ) -> Result<Vec<crate::PublicShareItem>, AppError>;
    async fn node_in_shared_folder(
        &self,
        owner_id: &str,
        node_id: &str,
        folder_id: &str,
        include_root: bool,
    ) -> Result<bool, AppError>;
    async fn node_visible(&self, owner_id: &str, node_id: &str) -> Result<bool, AppError>;
    async fn node_visible_in_collection(
        &self,
        owner_id: &str,
        collection_id: &str,
        node_id: &str,
    ) -> Result<bool, AppError>;
    async fn reserve_link_upload(
        &self,
        link_id: &str,
        size_bytes: i64,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError>;
    async fn release_link_upload(&self, link_id: &str, size_bytes: i64) -> Result<(), AppError>;
    async fn set_media_favorite(
        &self,
        owner_id: &str,
        asset_id: &str,
        favorite: bool,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;
    async fn set_media_archived(
        &self,
        owner_id: &str,
        asset_id: &str,
        archived: bool,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;
    async fn set_media_capture_time(
        &self,
        owner_id: &str,
        asset_id: &str,
        capture_time: Option<DateTime<Utc>>,
        manual: bool,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;

    async fn create_pairing(
        &self,
        owner_id: &str,
        code_hash: &str,
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;
    async fn list_devices(&self, owner_id: &str) -> Result<Vec<Device>, AppError>;
    async fn exchange_pairing(
        &self,
        code_hash: &str,
        device: &Device,
        credential_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<String>, AppError>;
    async fn device_by_credential(
        &self,
        credential_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<Device>, AppError>;
    async fn create_sync_profile(&self, profile: &SyncProfile) -> Result<SyncProfile, AppError>;
    async fn list_sync_profiles(
        &self,
        owner_id: &str,
        device_id: &str,
    ) -> Result<Vec<SyncProfile>, AppError>;
    async fn revoke_device(
        &self,
        owner_id: &str,
        device_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;
    async fn sync_high_water(&self, owner_id: &str) -> Result<(i64, i64), AppError>;
    async fn sync_bootstrap_snapshot(
        &self,
        owner_id: &str,
    ) -> Result<(i64, Vec<Node>, Vec<Collection>), AppError>;
    async fn sync_snapshot_page(
        &self,
        owner_id: &str,
        device_id: &str,
        snapshot_id: Option<&str>,
        cursor: Option<&str>,
        limit: i64,
        now: DateTime<Utc>,
    ) -> Result<SnapshotPage, AppError>;
    async fn sync_changes(
        &self,
        owner_id: &str,
        after: i64,
        limit: i64,
    ) -> Result<Option<(Vec<SyncChange>, i64)>, AppError>;
    async fn reconcile_device_assets(
        &self,
        owner_id: &str,
        device_id: &str,
        assets: &[DeviceAssetInput],
        now: DateTime<Utc>,
    ) -> Result<Vec<DeviceAssetStatus>, AppError>;
    async fn apply_sync_mutation(
        &self,
        owner_id: &str,
        device_id: &str,
        mutation: &SyncMutation,
        v2: bool,
        now: DateTime<Utc>,
    ) -> Result<(SyncApplyResult, bool), AppError>;

    async fn cleanup(
        &self,
        now: DateTime<Utc>,
        trash_retention_days: i64,
    ) -> Result<CleanupReport, AppError>;
    async fn confirm_blob_deletions(&self, locators: &[BlobLocator]) -> Result<u64, AppError>;
}
