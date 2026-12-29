use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    Folder,
    File,
}

impl NodeKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::File => "file",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "folder" => Some(Self::Folder),
            "file" => Some(Self::File),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct User {
    pub id: String,
    pub username: String,
    #[serde(skip_serializing)]
    pub password_hash: String,
    pub quota_bytes: i64,
    pub used_bytes: i64,
    pub reserved_bytes: i64,
    pub created_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_updated_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NodeSpace {
    #[default]
    Default,
    Private,
}

impl NodeSpace {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Private => "private",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "default" => Some(Self::Default),
            "private" => Some(Self::Private),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UploadConflictPolicy {
    #[default]
    Strict,
    KeepBoth,
    Overwrite,
    Reuse,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Node {
    pub id: String,
    pub owner_id: String,
    pub parent_id: Option<String>,
    #[serde(default)]
    pub space: NodeSpace,
    pub name: String,
    pub kind: NodeKind,
    pub size_bytes: i64,
    pub mime_type: String,
    pub current_version_id: Option<String>,
    pub version: i64,
    pub change_seq: i64,
    pub in_trash: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

pub const LOCAL_STORAGE_ID: &str = "local";

pub fn local_storage_id() -> String {
    LOCAL_STORAGE_ID.to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct BlobLocator {
    pub storage_id: String,
    pub key: String,
}

impl BlobLocator {
    pub fn new(storage_id: impl Into<String>, key: impl Into<String>) -> Self {
        Self {
            storage_id: storage_id.into(),
            key: key.into(),
        }
    }

    pub fn local(key: impl Into<String>) -> Self {
        Self::new(LOCAL_STORAGE_ID, key)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Blob {
    pub id: String,
    #[serde(default = "local_storage_id", skip_serializing)]
    pub storage_id: String,
    pub storage_key: String,
    pub size_bytes: i64,
    pub checksum_sha256: String,
    pub ref_count: i64,
    pub state: String,
}

impl Blob {
    pub fn locator(&self) -> BlobLocator {
        BlobLocator::new(self.storage_id.clone(), self.storage_key.clone())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileInfo {
    pub node: Node,
    pub blob: Blob,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadSession {
    pub id: String,
    pub owner_id: String,
    pub parent_id: Option<String>,
    #[serde(default)]
    pub space: NodeSpace,
    #[serde(default = "local_storage_id", skip_serializing)]
    pub storage_id: String,
    pub name: String,
    pub size_bytes: i64,
    pub mime_type: String,
    pub chunk_size: i64,
    pub part_count: i64,
    pub state: String,
    pub reserved_bytes: i64,
    pub result_node_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checksum_sha256: Option<String>,
    pub expires_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadPart {
    pub session_id: String,
    pub part_no: i64,
    pub size_bytes: i64,
    pub checksum_sha256: String,
    pub received_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccessLink {
    pub id: String,
    pub token: String,
    pub owner_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_node_id: Option<String>,
    pub target_name: String,
    pub capabilities: String,
    #[serde(skip_serializing)]
    pub password_hash: Option<String>,
    pub expires_at: Option<DateTime<Utc>>,
    pub max_views: Option<i64>,
    pub max_downloads: Option<i64>,
    pub view_count: i64,
    pub download_count: i64,
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub last_accessed_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collection_id: Option<String>,
    #[serde(default)]
    pub upload_max_files: Option<i64>,
    #[serde(default)]
    pub upload_max_file_size: Option<i64>,
    #[serde(default)]
    pub upload_max_total_size: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upload_allowed_extensions: Option<String>,
    #[serde(default)]
    pub upload_count: i64,
    #[serde(default)]
    pub upload_bytes: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicLinkInfo {
    pub token: String,
    pub file_name: String,
    pub size_bytes: i64,
    pub mime_type: String,
    pub locked: bool,
    pub expires_at: Option<DateTime<Utc>>,
    pub capabilities: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaAsset {
    pub id: String,
    #[serde(default)]
    pub asset_id: String,
    #[serde(default)]
    pub primary_node_id: String,
    pub owner_id: String,
    pub primary_file_id: String,
    pub asset_kind: String,
    pub capture_time: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub name: String,
    pub size_bytes: i64,
    pub mime_type: String,
    #[serde(default)]
    pub subtype: Option<String>,
    #[serde(default)]
    pub motion_node_id: Option<String>,
    #[serde(default)]
    pub width: Option<i64>,
    #[serde(default)]
    pub height: Option<i64>,
    #[serde(default)]
    pub motion_duration_ms: Option<i64>,
    #[serde(default)]
    pub processing_status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub processing_error: Option<String>,
    #[serde(default)]
    pub metadata_status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<MediaMetadataSummary>,
    #[serde(default)]
    pub available_profiles: Vec<String>,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub capture_time_manual: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MediaMetadataSummary {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bitrate: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_codec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_codec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub make: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lens_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creator: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captured_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captured_at_local: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latitude: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub longitude: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct MediaSearchFilter {
    pub asset_kind: Option<String>,
    pub query: Option<String>,
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    pub has_location: bool,
    pub archived_only: bool,
    pub favorite_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaDuplicateItem {
    pub file_id: String,
    pub checksum_sha256: String,
    pub node_id: String,
    pub parent_id: Option<String>,
    pub name: String,
    pub size_bytes: i64,
    pub mime_type: String,
    pub created_at: DateTime<Utc>,
}

impl MediaMetadataSummary {
    pub fn is_empty(&self) -> bool {
        self.width.is_none()
            && self.height.is_none()
            && self.duration_ms.is_none()
            && self.bitrate.is_none()
            && self.format.is_none()
            && self.video_codec.is_none()
            && self.audio_codec.is_none()
            && self.make.is_none()
            && self.model.is_none()
            && self.lens_model.is_none()
            && self.creator.is_none()
            && self.captured_at.is_none()
            && self.captured_at_local.is_none()
            && self.timezone.is_none()
            && self.latitude.is_none()
            && self.longitude.is_none()
            && self.title.is_none()
            && self.artist.is_none()
            && self.album.is_none()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MediaMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bitrate: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format_long_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_codec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_codec_long: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_bitrate: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_rate: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixel_format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_space: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_transfer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_primaries: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_codec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_codec_long: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_bitrate: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channels: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_layout: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orientation: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub make: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lens_make: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lens_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lens_serial: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_serial: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creator: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copyright: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub software: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captured_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captured_at_local: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exposure_time_seconds: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exposure_time_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub f_number: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iso: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focal_length_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focal_length_35mm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exposure_bias_ev: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metering_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub white_balance: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exposure_program: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latitude: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub longitude: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub altitude_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gps_iso6709: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genre: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_number: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disc_number: Option<i64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl MediaMetadata {
    pub fn has_data(&self) -> bool {
        self != &Self::default()
    }

    pub fn summary(&self) -> MediaMetadataSummary {
        MediaMetadataSummary {
            width: self.width,
            height: self.height,
            duration_ms: self.duration_ms,
            bitrate: self.bitrate,
            format: self.format.clone(),
            video_codec: self.video_codec.clone(),
            audio_codec: self.audio_codec.clone(),
            make: self.make.clone(),
            model: self.model.clone(),
            lens_model: self.lens_model.clone(),
            creator: self.creator.clone(),
            captured_at: self.captured_at,
            captured_at_local: self.captured_at_local.clone(),
            timezone: self.timezone.clone(),
            latitude: self.latitude,
            longitude: self.longitude,
            title: self.title.clone(),
            artist: self.artist.clone(),
            album: self.album.clone(),
        }
    }

    pub fn fill_missing(&mut self, other: MediaMetadata) {
        macro_rules! fill {
            ($field:ident) => {
                if self.$field.is_none() {
                    self.$field = other.$field;
                }
            };
        }
        fill!(width);
        fill!(height);
        fill!(duration_ms);
        fill!(bitrate);
        fill!(format);
        fill!(format_long_name);
        fill!(video_codec);
        fill!(video_codec_long);
        fill!(video_bitrate);
        fill!(frame_rate);
        fill!(pixel_format);
        fill!(color_space);
        fill!(color_transfer);
        fill!(color_primaries);
        fill!(profile);
        fill!(level);
        fill!(rotation);
        fill!(audio_codec);
        fill!(audio_codec_long);
        fill!(audio_bitrate);
        fill!(sample_rate);
        fill!(channels);
        fill!(channel_layout);
        fill!(orientation);
        fill!(make);
        fill!(model);
        fill!(lens_make);
        fill!(lens_model);
        fill!(lens_serial);
        fill!(camera_serial);
        fill!(creator);
        fill!(copyright);
        fill!(software);
        fill!(description);
        fill!(comment);
        fill!(captured_at);
        fill!(captured_at_local);
        fill!(timezone);
        fill!(exposure_time_seconds);
        fill!(exposure_time_text);
        fill!(f_number);
        fill!(iso);
        fill!(focal_length_mm);
        fill!(focal_length_35mm);
        fill!(exposure_bias_ev);
        fill!(flash);
        fill!(metering_mode);
        fill!(white_balance);
        fill!(exposure_program);
        fill!(latitude);
        fill!(longitude);
        fill!(altitude_m);
        fill!(gps_iso6709);
        fill!(title);
        fill!(artist);
        fill!(album);
        fill!(album_artist);
        fill!(composer);
        fill!(genre);
        fill!(track_number);
        fill!(disc_number);
        for (key, value) in other.extra {
            self.extra.entry(key).or_insert(value);
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaMetadataView {
    pub node_id: String,
    pub node_version_id: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<MediaMetadata>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extracted_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Collection {
    pub id: String,
    pub owner_id: String,
    pub name: String,
    pub description: String,
    pub item_count: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_asset_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_node_id: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncChange {
    pub seq: i64,
    pub entity_type: String,
    pub entity_id: String,
    pub operation: String,
    pub version: i64,
    pub snapshot: Option<serde_json::Value>,
    pub changed_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub owner_id: String,
    pub name: String,
    pub platform: String,
    pub app_version: String,
    pub status: String,
    pub last_seen_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncProfile {
    pub id: String,
    pub device_id: String,
    pub name: String,
    pub scope_type: String,
    pub scope_id: Option<String>,
    pub direction: String,
    pub delete_policy: String,
    pub conflict_policy: String,
    pub enabled: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Document {
    pub node: Node,
    pub language: String,
    pub content: String,
    pub etag: String,
}

#[derive(Debug, Error)]
pub enum AppError {
    #[error("{0}")]
    BadRequest(String),
    #[error("authentication required")]
    Unauthorized,
    #[error("{0}")]
    Forbidden(String),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    Gone(String),
    #[error("{0}")]
    PayloadTooLarge(String),
    #[error("{0}")]
    QuotaExceeded(String),
    #[error("{0}")]
    PreconditionFailed(String),
    #[error("{0}")]
    ResyncRequired(String),
    #[error("{0}")]
    Internal(String),
}

impl AppError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::BadRequest(_) => "bad_request",
            Self::Unauthorized => "unauthorized",
            Self::Forbidden(_) => "forbidden",
            Self::NotFound(_) => "not_found",
            Self::Conflict(_) => "conflict",
            Self::Gone(_) => "gone",
            Self::PayloadTooLarge(_) => "payload_too_large",
            Self::QuotaExceeded(_) => "quota_exceeded",
            Self::PreconditionFailed(_) => "precondition_failed",
            Self::ResyncRequired(_) => "resync_required",
            Self::Internal(_) => "internal_error",
        }
    }
}

pub fn clean_name(name: &str) -> String {
    let cleaned = name
        .trim()
        .replace(['/', '\\', '\0'], "_")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut result: String = cleaned.chars().take(255).collect();
    if result.is_empty() {
        result = "untitled".to_string();
    }
    result
}

pub fn name_key(name: &str) -> String {
    name.trim().to_lowercase()
}

pub fn is_media_mime(mime: &str) -> bool {
    mime.starts_with("image/") || mime.starts_with("video/") || mime.starts_with("audio/")
}

pub fn media_kind(mime: &str) -> Option<&'static str> {
    if mime.starts_with("image/") {
        Some("photo")
    } else if mime.starts_with("video/") {
        Some("video")
    } else if mime.starts_with("audio/") {
        Some("music")
    } else {
        None
    }
}

pub fn is_text_mime(mime: &str) -> bool {
    mime.starts_with("text/")
        || matches!(
            mime,
            "application/json"
                | "application/xml"
                | "application/yaml"
                | "application/x-yaml"
                | "application/toml"
                | "application/x-toml"
                | "application/javascript"
                | "application/x-javascript"
                | "application/typescript"
                | "application/x-typescript"
                | "application/sql"
                | "application/x-sh"
                | "application/x-shellscript"
                | "application/x-python-code"
                | "application/x-rust"
                | "application/x-httpd-php"
        )
}

pub fn default_extension(mime: &str) -> &'static str {
    match mime {
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "video/mp4" => "mp4",
        "text/plain" => "txt",
        "text/markdown" => "md",
        "application/json" => "json",
        _ => "bin",
    }
}
