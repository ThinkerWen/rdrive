use std::path::PathBuf;

use chrono::{DateTime, Utc};
use rdrive_domain::{
    AccessLink, BlobLocator, Collection, Device, FileInfo, MediaAsset, MediaDuplicateItem,
    MediaMetadata, Node, SyncChange, User,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SiteOverrides {
    pub title: Option<String>,
    pub public_base_url: Option<String>,
    pub default_chunk_size: Option<i64>,
    pub max_part_size: Option<i64>,
    pub max_imagebed_bytes: Option<i64>,
    pub max_media_bytes: Option<i64>,
    pub trash_retention_days: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteSettingsUpdate {
    pub title: Option<String>,
    pub default_chunk_size: Option<i64>,
    pub max_part_size: Option<i64>,
    pub max_media_bytes: Option<i64>,
    pub trash_retention_days: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImagebedOverrides {
    pub public_base_url: Option<String>,
    pub max_imagebed_bytes: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SiteSettings {
    pub title: String,
    pub public_base_url: Option<String>,
    pub default_chunk_size: i64,
    pub max_part_size: i64,
    pub max_imagebed_bytes: i64,
    pub max_avatar_bytes: i64,
    pub max_media_bytes: i64,
    pub trash_retention_days: i64,
}

impl SiteOverrides {
    pub fn resolve(&self, config: &AppConfig) -> SiteSettings {
        SiteSettings {
            title: self.title.clone().unwrap_or_else(|| "RDrive".into()),
            public_base_url: self
                .public_base_url
                .clone()
                .or_else(|| config.public_base_url.clone()),
            default_chunk_size: self.default_chunk_size.unwrap_or(config.default_chunk_size),
            max_part_size: self.max_part_size.unwrap_or(config.max_part_size),
            max_imagebed_bytes: self.max_imagebed_bytes.unwrap_or(config.max_imagebed_bytes),
            max_avatar_bytes: config.max_avatar_bytes,
            max_media_bytes: self.max_media_bytes.unwrap_or_default(),
            trash_retention_days: self.trash_retention_days.unwrap_or(7),
        }
    }

    pub fn site_update(&self) -> SiteSettingsUpdate {
        SiteSettingsUpdate {
            title: self.title.clone(),
            default_chunk_size: self.default_chunk_size,
            max_part_size: self.max_part_size,
            max_media_bytes: self.max_media_bytes,
            trash_retention_days: self.trash_retention_days,
        }
    }
}

impl SiteSettingsUpdate {
    pub fn validate(&mut self, config: &AppConfig) -> Result<(), rdrive_domain::AppError> {
        use rdrive_domain::AppError;
        if let Some(title) = &mut self.title {
            *title = title.trim().to_owned();
            if title.is_empty() || title.chars().count() > 80 || title.chars().any(char::is_control)
            {
                return Err(AppError::BadRequest("网站标题应为 1 至 80 个字符".into()));
            }
        }
        let chunk = self.default_chunk_size.unwrap_or(config.default_chunk_size);
        let part = self.max_part_size.unwrap_or(config.max_part_size);
        if chunk < 64 * 1024 || chunk > part {
            return Err(AppError::BadRequest(
                "默认分片至少为 64 KiB，且不能超过单个分片上限".into(),
            ));
        }
        if self.max_media_bytes.is_some_and(|limit| limit < 0) {
            return Err(AppError::BadRequest("媒体上传上限不能为负数".into()));
        }
        if self
            .trash_retention_days
            .is_some_and(|days| !(1..=365).contains(&days))
        {
            return Err(AppError::BadRequest(
                "回收站保留天数必须在 1 到 365 天之间".into(),
            ));
        }
        Ok(())
    }
}

impl ImagebedOverrides {
    pub fn validate(&mut self) -> Result<(), rdrive_domain::AppError> {
        use rdrive_domain::AppError;
        if let Some(base) = &mut self.public_base_url {
            let invalid = || {
                AppError::BadRequest(
                    "公网地址须为 HTTP 或 HTTPS 地址，且不能包含凭据、查询参数或片段".into(),
                )
            };
            let raw = base.trim();
            let url = url::Url::parse(raw).map_err(|_| invalid())?;
            if !matches!(url.scheme(), "http" | "https")
                || !url.has_host()
                || !raw
                    .split_once("://")
                    .is_some_and(|(_, rest)| !rest.starts_with('/'))
                || !url.username().is_empty()
                || url.password().is_some()
                || url.query().is_some()
                || url.fragment().is_some()
                || raw.contains(['\\', '\n', '\r', '\t'])
            {
                return Err(invalid());
            }
            *base = url.as_str().trim_end_matches('/').to_owned();
        }
        if self.max_imagebed_bytes.is_some_and(|limit| limit <= 0) {
            return Err(AppError::BadRequest("图床单张图片上限必须为正数".into()));
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub default_chunk_size: i64,
    pub max_part_size: i64,
    pub max_imagebed_bytes: i64,
    pub max_avatar_bytes: i64,
    pub default_quota_bytes: i64,
    pub session_ttl_hours: i64,
    pub upload_ttl_hours: i64,
    pub pairing_ttl_minutes: i64,
    pub grant_ttl_minutes: i64,
    pub vault_grant_ttl_minutes: i64,
    pub max_document_bytes: i64,
    pub sync_tombstone_retention: i64,
    pub public_base_url: Option<String>,
    pub backup_directory: PathBuf,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            default_chunk_size: 4 * 1024 * 1024,
            max_part_size: 32 * 1024 * 1024,
            max_imagebed_bytes: 50 * 1024 * 1024,
            max_avatar_bytes: 5 * 1024 * 1024,
            default_quota_bytes: 20 * 1024 * 1024 * 1024,
            session_ttl_hours: 24 * 30,
            upload_ttl_hours: 24,
            pairing_ttl_minutes: 10,
            grant_ttl_minutes: 120,
            vault_grant_ttl_minutes: 30,
            max_document_bytes: 2 * 1024 * 1024,
            sync_tombstone_retention: 100_000,
            public_base_url: None,
            backup_directory: PathBuf::from("data/backups"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ApiTokenRecord {
    pub id: String,
    pub owner_id: String,
    pub name: String,
    pub purpose: String,
    pub key_id: String,
    pub token_hash: String,
    pub display_prefix: String,
    pub display_suffix: String,
    pub scopes: String,
    pub created_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImagebedAuthorizationView {
    pub configured: bool,
    pub display_prefix: String,
    pub display_suffix: String,
    pub scopes: Vec<String>,
    pub created_at: Option<DateTime<Utc>>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImagebedSettingsView {
    pub enabled: bool,
    pub compression_enabled: bool,
    pub public_base_url: Option<String>,
    pub max_upload_bytes: i64,
    pub defaults: ImagebedOverrides,
    pub overrides: ImagebedOverrides,
    pub upload_scope: &'static str,
    pub authorization: ImagebedAuthorizationView,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ImagebedSettingsUpdate {
    pub enabled: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ImagebedCompressionUpdate {
    pub enabled: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ResetImagebedAuthorization {
    pub password: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct IssuedImagebedAuthorization {
    pub token: String,
    pub authorization: ImagebedAuthorizationView,
}

#[derive(Debug, Clone)]
pub struct NewImagePublication {
    pub id: String,
    pub owner_id: String,
    pub node_id: String,
    pub node_version_id: String,
    pub slug: String,
    pub extension: String,
    pub representation: String,
    pub mime_type: String,
    pub size_bytes: i64,
    pub checksum_sha256: String,
    pub expires_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct ImagebedUploadInput {
    pub name: String,
    pub mime_type: String,
    pub extension: String,
    pub size_bytes: i64,
    pub checksum_sha256: Option<String>,
    pub source_path: PathBuf,
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImagebedUploadView {
    pub id: String,
    pub name: String,
    pub content_type: String,
    pub size_bytes: i64,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub slug: String,
    pub extension: String,
    pub expires_at: Option<DateTime<Utc>>,
    pub deduplicated: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImagebedImageView {
    pub id: String,
    pub node_id: String,
    pub name: String,
    pub content_type: String,
    pub size_bytes: i64,
    pub slug: String,
    pub extension: String,
    pub created_at: DateTime<Utc>,
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone)]
pub struct StoredImagebedRequest {
    pub checksum_sha256: String,
    pub response_json: String,
}

#[derive(Debug, Clone)]
pub struct StoredImagePublication {
    pub id: String,
    pub owner_id: String,
    pub node_id: String,
    pub node_name: String,
    pub slug: String,
    pub extension: String,
    pub mime_type: String,
    pub size_bytes: i64,
    pub checksum_sha256: String,
    pub storage_id: String,
    pub storage_key: String,
    pub expires_at: Option<DateTime<Utc>>,
    pub status: String,
    pub created_at: DateTime<Utc>,
}

pub struct OpenedPublicImage {
    pub content_type: String,
    pub name: String,
    pub range_start: u64,
    pub range_len: u64,
    pub total_size: u64,
    pub etag: String,
    pub reader: crate::ports::ByteReader,
}

#[derive(Debug, Clone)]
pub struct AuthContext {
    pub user: User,
}

#[derive(Debug, Clone)]
pub struct AuthResult {
    pub token: String,
    pub user: User,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InitializeOwner {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionView {
    pub id: String,
    pub client_name: String,
    pub created_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub current: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SecurityEventView {
    pub id: String,
    pub kind: String,
    pub client_name: String,
    pub metadata: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChangePasswordInput {
    pub current_password: String,
    pub new_password: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CurrentPasswordInput {
    pub current_password: String,
}

#[derive(Debug, Clone)]
pub struct NewUpload {
    pub parent_id: Option<String>,
    pub name: String,
    pub size_bytes: i64,
    pub mime_type: String,
    pub chunk_size: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadLookupInput {
    pub parent_id: Option<String>,
    pub name: String,
    pub size_bytes: i64,
    #[serde(default)]
    pub mime_type: Option<String>,
    pub checksum_sha256: String,
}

#[derive(Debug, Clone)]
pub struct NewBlob {
    pub id: String,
    pub storage_id: String,
    pub storage_key: String,
    pub size_bytes: i64,
    pub checksum_sha256: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageBackend {
    Local,
    S3,
}

impl StorageBackend {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::S3 => "s3",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct S3StorageSettings {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: String,
    pub access_key: String,
    pub secret_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageSettings {
    pub backend: StorageBackend,
    #[serde(default)]
    pub s3: Option<S3StorageSettings>,
}

impl Default for StorageSettings {
    fn default() -> Self {
        Self {
            backend: StorageBackend::Local,
            s3: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct StoredStorageSettings {
    pub settings: StorageSettings,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageSettingsSource {
    Database,
    Environment,
    Default,
}

#[derive(Debug, Clone, Serialize)]
pub struct S3StorageSettingsView {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: String,
    pub access_key: String,
    pub secret_key_configured: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct StorageSettingsView {
    pub backend: StorageBackend,
    pub s3: Option<S3StorageSettingsView>,
    pub source: StorageSettingsSource,
    pub updated_at: Option<DateTime<Utc>>,
    pub has_s3_objects: bool,
}

impl StorageSettingsView {
    pub fn from_settings(
        settings: &StorageSettings,
        source: StorageSettingsSource,
        updated_at: Option<DateTime<Utc>>,
        has_s3_objects: bool,
    ) -> Self {
        Self {
            backend: settings.backend,
            s3: settings.s3.as_ref().map(|s3| S3StorageSettingsView {
                endpoint: s3.endpoint.clone(),
                region: s3.region.clone(),
                bucket: s3.bucket.clone(),
                prefix: s3.prefix.clone(),
                access_key: s3.access_key.clone(),
                secret_key_configured: !s3.secret_key.is_empty(),
            }),
            source,
            updated_at,
            has_s3_objects,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct S3StorageSettingsUpdate {
    pub endpoint: String,
    #[serde(default)]
    pub region: Option<String>,
    pub bucket: String,
    #[serde(default)]
    pub prefix: Option<String>,
    pub access_key: String,
    #[serde(default)]
    pub secret_key: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StorageSettingsUpdate {
    pub backend: StorageBackend,
    #[serde(default)]
    pub s3: Option<S3StorageSettingsUpdate>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UploadFinalizeResult {
    pub node: Node,
    pub blob_reused: bool,
    pub overwritten: bool,
    pub renamed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct UploadCheck {
    pub name_conflict: Option<Node>,
    pub content_duplicate: Option<Node>,
    pub suggested_name: Option<String>,
    pub overwrite_target: Option<Node>,
    pub checksum_sha256: String,
    pub size_bytes: i64,
}

#[derive(Debug, Clone)]
pub struct StoredObject {
    pub size_bytes: i64,
    pub checksum_sha256: String,
}

#[derive(Debug, Clone)]
pub struct StoredUserAvatar {
    pub owner_id: String,
    pub storage_id: String,
    pub storage_key: String,
    pub mime_type: String,
    pub size_bytes: i64,
    pub updated_at: DateTime<Utc>,
}

impl StoredUserAvatar {
    pub fn locator(&self) -> BlobLocator {
        BlobLocator::new(self.storage_id.clone(), self.storage_key.clone())
    }
}

#[derive(Debug, Clone)]
pub struct OpenedAvatar {
    pub mime_type: String,
    pub bytes: Vec<u8>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateLink {
    #[serde(default)]
    pub node_id: Option<String>,
    #[serde(default)]
    pub node_ids: Option<Vec<String>>,
    #[serde(default)]
    pub collection_id: Option<String>,
    pub password: Option<String>,
    pub expires_at: Option<DateTime<Utc>>,
    pub max_views: Option<i64>,
    pub max_downloads: Option<i64>,
    pub permissions: Option<Vec<String>>,
    #[serde(default)]
    pub upload: Option<UploadPolicyInput>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UploadPolicyInput {
    #[serde(default)]
    pub allowed_extensions: Option<Vec<String>>,
    pub max_files: Option<i64>,
    pub max_file_size: Option<i64>,
    pub max_total_size: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct UnlockGrant {
    pub token: String,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
pub struct VaultGrant {
    pub token: String,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
pub struct VaultStatus {
    pub configured: bool,
    pub unlocked: bool,
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicLinkView {
    pub token: String,
    pub file_name: String,
    pub size_bytes: i64,
    pub mime_type: String,
    pub locked: bool,
    pub expires_at: Option<DateTime<Utc>>,
    pub permissions: Vec<String>,
    pub kind: String,
    pub items: Vec<PublicShareItem>,
    pub upload: Option<PublicUploadPolicyView>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicShareItem {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub size_bytes: i64,
    pub mime_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_id: Option<String>,
    #[serde(default)]
    pub has_motion: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicUploadPolicyView {
    pub allowed_extensions: Vec<String>,
    pub max_files: Option<i64>,
    pub max_file_size: Option<i64>,
    pub max_total_size: Option<i64>,
    pub uploaded_files: i64,
    pub uploaded_bytes: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicUploadResult {
    pub name: String,
    pub size_bytes: i64,
}

pub struct OpenedFile {
    pub node: Node,
    pub range_start: u64,
    pub range_len: u64,
    pub total_size: u64,
    pub content_type: String,
    pub etag: String,
    pub cacheable: bool,
    pub reader: crate::ports::ByteReader,
}

#[derive(Debug, Clone, Serialize)]
pub struct NodeVersionView {
    pub id: String,
    pub node_id: String,
    pub version: i64,
    pub size_bytes: i64,
    pub mime_type: String,
    pub created_at: DateTime<Utc>,
    pub current: bool,
    pub published: bool,
}

#[derive(Debug, Clone)]
pub struct VersionFileInfo {
    pub version: NodeVersionView,
    pub file: FileInfo,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CollectionInput {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CollectionUpdateInput {
    pub name: Option<String>,
    pub description: Option<String>,
    #[serde(default)]
    pub cover_asset_id: Option<String>,
    #[serde(default)]
    pub clear_cover: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MediaUpdateInput {
    pub favorite: Option<bool>,
    pub archived: Option<bool>,
    pub capture_time: Option<String>,
    #[serde(default)]
    pub reset_capture_time: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentInput {
    pub parent_id: Option<String>,
    pub name: String,
    pub language: Option<String>,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairDeviceInput {
    pub code: String,
    pub name: String,
    pub platform: String,
    pub app_version: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeviceSession {
    pub token: String,
    pub device: Device,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncProfileInput {
    pub name: String,
    pub scope_type: String,
    pub scope_id: Option<String>,
    pub direction: String,
    pub delete_policy: String,
    pub conflict_policy: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncMutation {
    pub mutation_id: String,
    pub operation: String,
    pub node_id: String,
    pub parent_id: Option<String>,
    pub name: Option<String>,
    pub base_version: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum SyncApplyResult {
    Applied { node: Node },
    Conflict { message: String, node: Option<Node> },
    Duplicate { node: Option<Node> },
    Rejected { code: String, message: String },
}

#[derive(Debug, Clone, Serialize)]
pub struct SyncDelta {
    pub cursor: i64,
    pub changes: Vec<SyncChange>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SyncBootstrap {
    pub cursor: i64,
    pub nodes: Vec<Node>,
    pub collections: Vec<Collection>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CleanupReport {
    pub expired_uploads: u64,
    pub expired_upload_ids: Vec<String>,
    pub expired_links: u64,
    pub expired_grants: u64,
    pub expired_migration_copies: u64,
    pub removed_versions: u64,
    pub purged_trash_nodes: u64,
    pub removed_blobs: u64,
    pub removed_changes: u64,
    pub removed_events: u64,
    pub removed_sync_mutations: u64,
    pub orphan_object_keys: Vec<BlobLocator>,
    #[serde(skip)]
    pub garbage_object_keys: Vec<BlobLocator>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageObjectKind {
    Blob,
    Derivative,
    Avatar,
}

impl StorageObjectKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Blob => "blob",
            Self::Derivative => "derivative",
            Self::Avatar => "avatar",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "blob" => Some(Self::Blob),
            "derivative" => Some(Self::Derivative),
            "avatar" => Some(Self::Avatar),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct StorageObjectRecord {
    pub kind: StorageObjectKind,
    pub id: String,
    pub storage_id: String,
    pub storage_key: String,
    pub size_bytes: i64,
    pub checksum_sha256: Option<String>,
}

impl StorageObjectRecord {
    pub fn locator(&self) -> BlobLocator {
        BlobLocator::new(self.storage_id.clone(), self.storage_key.clone())
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct StorageUsageCategory {
    pub category: String,
    pub bytes: i64,
    pub objects: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct StorageUsageBackend {
    pub storage_id: String,
    pub bytes: i64,
    pub objects: i64,
    pub categories: Vec<StorageUsageCategory>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StorageUsageView {
    pub generated_at: DateTime<Utc>,
    pub total_bytes: i64,
    pub total_objects: i64,
    pub backends: Vec<StorageUsageBackend>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StorageIssue {
    pub kind: String,
    pub object_kind: Option<StorageObjectKind>,
    pub object_id: Option<String>,
    pub storage_id: Option<String>,
    pub storage_key: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct StorageCheckReport {
    pub generated_at: DateTime<Utc>,
    pub checked_objects: i64,
    pub verified_checksums: bool,
    pub healthy_objects: i64,
    pub missing_objects: i64,
    pub size_mismatches: i64,
    pub checksum_mismatches: i64,
    pub issues: Vec<StorageIssue>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StorageMigrationReport {
    pub generated_at: DateTime<Utc>,
    pub target_storage_id: String,
    pub attempted_objects: i64,
    pub migrated_objects: i64,
    pub migrated_bytes: i64,
    pub skipped_objects: i64,
    pub failed_objects: i64,
    pub failures: Vec<StorageIssue>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StorageMigrationJob {
    pub id: String,
    pub target_storage_id: String,
    pub state: String,
    pub total_objects: i64,
    pub processed_objects: i64,
    pub migrated_objects: i64,
    pub migrated_bytes: i64,
    pub skipped_objects: i64,
    pub failed_objects: i64,
    pub cancel_requested: bool,
    pub last_error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
    pub failures: Vec<StorageIssue>,
}

#[derive(Debug, Clone)]
pub struct StorageMigrationItem {
    pub job_id: String,
    pub object_kind: StorageObjectKind,
    pub object_id: String,
    pub storage_id: String,
    pub storage_key: String,
    pub size_bytes: i64,
    pub checksum_sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaRebuildReport {
    pub queued_assets: i64,
    pub removed_derivatives: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BackupDestination {
    #[default]
    Local,
    S3,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupRemoteSettings {
    pub endpoint: String,
    #[serde(default)]
    pub region: String,
    pub bucket: String,
    #[serde(default)]
    pub prefix: String,
    pub access_key: String,
    pub secret_key: String,
}

impl std::fmt::Debug for BackupRemoteSettings {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("BackupRemoteSettings")
            .field("endpoint", &self.endpoint)
            .field("region", &self.region)
            .field("bucket", &self.bucket)
            .field("prefix", &self.prefix)
            .field("access_key", &"<redacted>")
            .field("secret_key", &"<redacted>")
            .finish()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct BackupRemoteSettingsView {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: String,
    pub access_key: String,
    pub secret_key_configured: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct BackupSettingsView {
    pub enabled: bool,
    pub interval_hours: u32,
    pub retention_count: u32,
    pub destination: BackupDestination,
    pub local_directory: Option<String>,
    pub s3: Option<BackupRemoteSettingsView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupSettings {
    pub enabled: bool,
    pub interval_hours: u32,
    pub retention_count: u32,
    #[serde(default)]
    pub destination: BackupDestination,
    #[serde(default)]
    pub local_directory: Option<String>,
    #[serde(default)]
    pub s3: Option<BackupRemoteSettings>,
}

impl Default for BackupSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            interval_hours: 24,
            retention_count: 7,
            destination: BackupDestination::Local,
            local_directory: None,
            s3: None,
        }
    }
}

impl BackupSettings {
    pub fn view(&self) -> BackupSettingsView {
        BackupSettingsView {
            enabled: self.enabled,
            interval_hours: self.interval_hours,
            retention_count: self.retention_count,
            destination: self.destination,
            local_directory: self.local_directory.clone(),
            s3: self.s3.as_ref().map(|settings| BackupRemoteSettingsView {
                endpoint: settings.endpoint.clone(),
                region: settings.region.clone(),
                bucket: settings.bucket.clone(),
                prefix: settings.prefix.clone(),
                access_key: settings.access_key.clone(),
                secret_key_configured: !settings.secret_key.trim().is_empty(),
            }),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BackupRuntimeState {
    pub last_attempt_at: Option<DateTime<Utc>>,
    pub last_success_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupDatabaseFile {
    pub path: String,
    pub size_bytes: i64,
    pub checksum_sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupObjectManifest {
    pub kind: StorageObjectKind,
    pub id: String,
    pub storage_id: String,
    pub storage_key: String,
    pub size_bytes: i64,
    pub checksum_sha256: Option<String>,
    pub backup_path: String,
    pub verified: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupManifest {
    pub format_version: u32,
    pub id: String,
    pub created_at: DateTime<Utc>,
    pub instance_id: Option<String>,
    pub database: BackupDatabaseFile,
    pub object_count: i64,
    pub object_bytes: i64,
    pub objects: Vec<BackupObjectManifest>,
    pub excluded_rebuildable_objects: i64,
    pub excluded_rebuildable_bytes: i64,
}

#[derive(Debug, Clone)]
pub struct DatabaseBackupSnapshot {
    pub objects: Vec<StorageObjectRecord>,
    pub instance_id: Option<String>,
    pub excluded_rebuildable_objects: i64,
    pub excluded_rebuildable_bytes: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct BackupSummary {
    pub id: String,
    pub created_at: DateTime<Utc>,
    pub database_bytes: i64,
    pub object_count: i64,
    pub object_bytes: i64,
    pub total_bytes: i64,
}

impl From<&BackupManifest> for BackupSummary {
    fn from(manifest: &BackupManifest) -> Self {
        Self {
            id: manifest.id.clone(),
            created_at: manifest.created_at,
            database_bytes: manifest.database.size_bytes,
            object_count: manifest.object_count,
            object_bytes: manifest.object_bytes,
            total_bytes: manifest.database.size_bytes + manifest.object_bytes,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct BackupStatusView {
    pub settings: BackupSettingsView,
    pub directory: String,
    pub default_directory: String,
    pub runtime: BackupRuntimeState,
    pub scan_error: Option<String>,
    pub backups: Vec<BackupSummary>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BackupVerification {
    pub id: String,
    pub valid: bool,
    pub database_ok: bool,
    pub objects_ok: bool,
    pub checked_objects: i64,
    pub missing_objects: i64,
    pub checksum_mismatches: i64,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ServerEvent {
    pub seq: i64,
    pub kind: String,
    pub aggregate_id: String,
    pub payload: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct MediaProcessingJob {
    pub job_id: String,
    pub lease_token: String,
    pub asset_id: String,
    pub owner_id: String,
    pub primary_file_id: String,
    pub node_version_id: String,
    pub asset_kind: String,
    pub name: String,
    pub mime_type: String,
    pub motion_node_id: Option<String>,
    pub attempt: i64,
}

#[derive(Debug, Clone)]
pub struct NewJob {
    pub kind: String,
    pub payload: String,
    pub dedupe_key: Option<String>,
    pub input_version: Option<String>,
    pub max_attempts: i64,
    pub run_after: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct ClaimedJob {
    pub id: String,
    pub kind: String,
    pub payload: String,
    pub lease_token: String,
    pub attempt: i64,
    pub max_attempts: i64,
    pub input_version: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct JobRecord {
    pub id: String,
    pub kind: String,
    pub payload: String,
    pub state: String,
    pub attempts: i64,
    pub max_attempts: i64,
    pub progress: i64,
    pub run_after: DateTime<Utc>,
    pub lease_expires_at: Option<DateTime<Utc>>,
    pub input_version: Option<String>,
    pub dedupe_key: Option<String>,
    pub last_error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone)]
pub struct MotionSourceInput {
    pub path: PathBuf,
    pub mime_type: String,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct MediaProcessInput {
    pub work_dir: PathBuf,
    pub source_path: PathBuf,
    pub name: String,
    pub mime_type: String,
    pub motion_source: Option<MotionSourceInput>,
}

#[derive(Debug, Clone)]
pub struct MediaCompressionInput {
    pub work_dir: PathBuf,
    pub source_path: PathBuf,
    pub name: String,
    pub mime_type: String,
}

#[derive(Debug, Clone)]
pub struct MediaCompressionOutput {
    pub path: PathBuf,
    pub mime_type: String,
    pub extension: String,
}

#[derive(Debug, Clone)]
pub struct ProcessedDerivative {
    pub profile: String,
    pub path: PathBuf,
    pub mime_type: String,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub duration_ms: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct MediaProcessOutput {
    pub status: String,
    pub error: Option<String>,
    pub subtype: Option<String>,
    pub motion_source: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub motion_duration_ms: Option<i64>,
    pub metadata_status: String,
    pub metadata_error: Option<String>,
    pub metadata: MediaMetadata,
    pub derivatives: Vec<ProcessedDerivative>,
}

impl MediaProcessOutput {
    pub fn ready() -> Self {
        Self {
            status: "ready".to_string(),
            error: None,
            subtype: None,
            motion_source: None,
            width: None,
            height: None,
            motion_duration_ms: None,
            metadata_status: "unsupported".to_string(),
            metadata_error: None,
            metadata: MediaMetadata::default(),
            derivatives: Vec::new(),
        }
    }

    pub fn unsupported(message: impl Into<String>) -> Self {
        Self {
            status: "unsupported".to_string(),
            error: Some(message.into()),
            subtype: None,
            motion_source: None,
            width: None,
            height: None,
            motion_duration_ms: None,
            metadata_status: "unsupported".to_string(),
            metadata_error: None,
            metadata: MediaMetadata::default(),
            derivatives: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct CompletedDerivative {
    pub profile: String,
    pub storage_id: String,
    pub storage_key: String,
    pub mime_type: String,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub duration_ms: Option<i64>,
    pub size_bytes: i64,
    pub checksum_sha256: String,
}

#[derive(Debug, Clone)]
pub struct CompletedMediaProcessing {
    pub asset_id: String,
    pub job_id: String,
    pub lease_token: String,
    pub owner_id: String,
    pub node_id: String,
    pub node_version_id: String,
    pub attempt: i64,
    pub status: String,
    pub error: Option<String>,
    pub subtype: Option<String>,
    pub motion_source: Option<String>,
    pub motion_node_id: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub motion_duration_ms: Option<i64>,
    pub metadata_status: String,
    pub metadata_error: Option<String>,
    pub metadata: MediaMetadata,
    pub derivatives: Vec<CompletedDerivative>,
}

#[derive(Debug, Clone)]
pub struct MediaJobFailure {
    pub job_id: String,
    pub lease_token: String,
    pub retryable: bool,
    pub asset_id: String,
    pub node_version_id: String,
    pub attempt: i64,
    pub status: String,
    pub error: String,
}

#[derive(Debug, Clone)]
pub struct StoredDerivative {
    pub id: String,
    pub storage_id: String,
    pub storage_key: String,
    pub mime_type: String,
    pub size_bytes: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TimelineBucket {
    pub period: String,
    pub count: i64,
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaPage {
    pub items: Vec<MediaAsset>,
    pub next_cursor: Option<String>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaMapCluster {
    pub id: String,
    pub latitude: f64,
    pub longitude: f64,
    pub count: usize,
    pub min_latitude: f64,
    pub min_longitude: f64,
    pub max_latitude: f64,
    pub max_longitude: f64,
    pub cover: MediaAsset,
}

#[derive(Debug, Clone)]
pub struct MediaMapBucket {
    pub row: i64,
    pub col: i64,
    pub count: usize,
    pub latitude: f64,
    pub longitude: f64,
    pub min_latitude: f64,
    pub max_latitude: f64,
    pub min_longitude: f64,
    pub max_longitude: f64,
    pub cover_id: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaStackGroup {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub cover: MediaAsset,
    pub items: Vec<MediaAsset>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaDuplicateGroup {
    pub id: String,
    pub checksum_sha256: String,
    pub size_bytes: i64,
    pub reclaimable_bytes: i64,
    pub items: Vec<MediaDuplicateItem>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaMemoryGroup {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub items: Vec<MediaAsset>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AccessLinksView {
    pub items: Vec<AccessLinkView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AccessLinkView {
    #[serde(flatten)]
    pub link: AccessLink,
    pub locked: bool,
    #[serde(default)]
    pub target_count: i64,
}

impl From<AccessLink> for AccessLinkView {
    fn from(link: AccessLink) -> Self {
        let locked = link.password_hash.is_some();
        Self {
            link,
            locked,
            target_count: 1,
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct DirectoryPage {
    pub after: Option<String>,
    pub sort: String,
    pub descending: bool,
    pub limit: i64,
}

#[derive(serde::Serialize)]
pub struct DirectoryResult {
    pub items: Vec<Node>,
    pub has_more: bool,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BatchNodeResult {
    pub source_id: String,
    pub success: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<Node>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<BatchNodeError>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BatchNodeError {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ArchiveEntry {
    pub node_id: String,
    pub path: String,
    pub kind: rdrive_domain::NodeKind,
}

#[derive(Debug, Clone, Serialize)]
pub struct ArchiveManifest {
    pub filename: String,
    pub entries: Vec<ArchiveEntry>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LocatedNode {
    #[serde(flatten)]
    pub node: Node,
    pub path: String,
    pub favorited: bool,
}

#[derive(Debug, Clone)]
pub struct NodeCursorPage {
    pub items: Vec<Node>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LocatedNodePage {
    pub items: Vec<LocatedNode>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetReference {
    pub node_id: String,
    pub path: String,
    pub version: i64,
    pub role: String,
}
#[derive(Debug, Serialize)]
pub struct AssetReferences {
    pub asset_id: String,
    pub revision: String,
    pub references: Vec<AssetReference>,
}
#[derive(Debug, Deserialize)]
pub struct AssetTrash {
    pub asset_id: String,
    pub revision: String,
    pub node_ids: Vec<String>,
}
#[derive(Debug, Deserialize)]
pub struct DeviceAssetInput {
    #[serde(default)]
    pub library_id: String,
    pub local_asset_id: String,
    pub asset_id: Option<String>,
    pub motion_asset_id: Option<String>,
    pub source_album: Option<String>,
    pub original_name: Option<String>,
    pub source_modified_at: Option<String>,
    pub checksum_sha256: String,
    pub size_bytes: i64,
    #[serde(default)]
    pub live_photo: bool,
}

#[derive(Debug, Serialize)]
pub struct DeviceAssetStatus {
    pub local_asset_id: String,
    pub asset_id: Option<String>,
    pub motion_asset_id: Option<String>,
    pub status: String,
}
#[derive(Debug, Serialize)]
pub struct SnapshotPage {
    pub snapshot_id: String,
    pub high_water: i64,
    pub expires_at: DateTime<Utc>,
    pub next_cursor: Option<String>,
    pub has_more: bool,
    pub nodes: Vec<Node>,
    pub collections: Vec<Collection>,
    pub members: Vec<serde_json::Value>,
}
