export interface User {
  id: string
  username: string
  quota_bytes: number
  used_bytes: number
  reserved_bytes: number
  created_at: string
  avatar_updated_at?: string | null
}

export interface Node {
  id: string
  owner_id: string
  parent_id: string | null
  space: 'default' | 'private'
  name: string
  mime_type: string
  kind: 'folder' | 'file'
  size_bytes: number
  current_version_id: string | null
  version: number
  change_seq: number
  in_trash: boolean
  created_at: string
  updated_at: string
}

export interface LocatedNode extends Node {
  path: string
  favorited: boolean
}

export interface NodeVersion {
  id: string
  node_id: string
  version: number
  size_bytes: number
  mime_type: string
  created_at: string
  current: boolean
  published: boolean
}

export interface UploadSession {
  id: string
  parent_id: string | null
  space: 'default' | 'private'
  name: string
  mime_type: string
  size_bytes: number
  chunk_size: number
  part_count: number
  state: string
  result_node_id?: string | null
  checksum_sha256?: string | null
  expires_at: string
}

export interface UploadPart {
  session_id: string
  part_no: number
  size_bytes: number
  checksum_sha256: string
  received_at: string
}

export type UploadConflictPolicy = 'strict' | 'keep_both' | 'overwrite' | 'reuse' | 'skip'

export interface UploadCheck {
  name_conflict: Node | null
  content_duplicate: Node | null
  suggested_name: string | null
  overwrite_target: Node | null
  checksum_sha256: string
  size_bytes: number
}

export interface UploadFinalizeResult {
  node: Node
  blob_reused: boolean
  overwritten: boolean
  renamed: boolean
}

export interface AccessLink {
  id: string
  token: string
  target_node_id: string | null
  target_name: string
  capabilities: string
  locked: boolean
  kind: 'file' | 'folder' | 'multi' | 'collection' | 'upload'
  expires_at: string | null
  max_views: number | null
  max_downloads: number | null
  view_count: number
  download_count: number
  status: string
  created_at: string
  target_count: number
  collection_id?: string | null
  upload_max_files?: number | null
  upload_max_file_size?: number | null
  upload_max_total_size?: number | null
  upload_allowed_extensions?: string | null
  upload_count?: number
  upload_bytes?: number
}

export interface MediaAsset {
  id: string
  asset_id: string
  primary_node_id: string
  primary_file_id: string
  asset_kind: 'photo' | 'video' | 'music'
  capture_time: string | null
  created_at: string
  name: string
  size_bytes: number
  mime_type: string
  subtype: 'live_photo' | 'motion_photo' | null
  motion_node_id: string | null
  width: number | null
  height: number | null
  motion_duration_ms: number | null
  processing_status: 'pending' | 'processing' | 'ready' | 'failed' | 'unsupported'
  processing_error?: string | null
  metadata_status: 'pending' | 'ready' | 'failed' | 'unsupported'
  metadata?: MediaMetadataSummary | null
  available_profiles: string[]
  favorite: boolean
  archived: boolean
  capture_time_manual: boolean
}

export interface AssetReference {
  node_id: string
  path: string
  version: number
  role: 'original' | 'motion' | string
}

export interface AssetReferences {
  asset_id: string
  revision: string
  references: AssetReference[]
}

export interface MediaPage {
  items: MediaAsset[]
  next_cursor: string | null
  has_more: boolean
}

export interface MediaMetadataSummary {
  width?: number
  height?: number
  duration_ms?: number
  bitrate?: number
  format?: string
  video_codec?: string
  audio_codec?: string
  make?: string
  model?: string
  lens_model?: string
  creator?: string
  captured_at?: string
  captured_at_local?: string
  timezone?: string
  latitude?: number
  longitude?: number
  title?: string
  artist?: string
  album?: string
}

export interface MediaMetadata {
  width?: number
  height?: number
  duration_ms?: number
  bitrate?: number
  format?: string
  format_long_name?: string
  video_codec?: string
  video_codec_long?: string
  video_bitrate?: number
  frame_rate?: number
  pixel_format?: string
  color_space?: string
  color_transfer?: string
  color_primaries?: string
  profile?: string
  level?: number
  rotation?: number
  audio_codec?: string
  audio_codec_long?: string
  audio_bitrate?: number
  sample_rate?: number
  channels?: number
  channel_layout?: string
  orientation?: number
  make?: string
  model?: string
  lens_make?: string
  lens_model?: string
  lens_serial?: string
  camera_serial?: string
  creator?: string
  copyright?: string
  software?: string
  description?: string
  comment?: string
  captured_at?: string
  captured_at_local?: string
  timezone?: string
  exposure_time_seconds?: number
  exposure_time_text?: string
  f_number?: number
  iso?: number
  focal_length_mm?: number
  focal_length_35mm?: number
  exposure_bias_ev?: number
  flash?: string
  metering_mode?: string
  white_balance?: string
  exposure_program?: string
  latitude?: number
  longitude?: number
  altitude_m?: number
  gps_iso6709?: string
  title?: string
  artist?: string
  album?: string
  album_artist?: string
  composer?: string
  genre?: string
  track_number?: number
  disc_number?: number
  extra?: Record<string, unknown>
}

export interface MediaMetadataView {
  node_id: string
  node_version_id: string
  status: 'pending' | 'ready' | 'failed' | 'unsupported'
  error?: string | null
  metadata?: MediaMetadata | null
  extracted_at?: string | null
}

export interface Collection {
  id: string
  name: string
  description: string
  item_count: number
  cover_asset_id: string | null
  cover_node_id: string | null
  created_at: string
  updated_at: string
}

export interface Document {
  node: Node
  language: string
  content: string
  etag: string
}

export interface Device {
  id: string
  name: string
  platform: string
  app_version: string
  status: string
  last_seen_at: string | null
  created_at: string
}

export interface PublicLinkInfo {
  token: string
  file_name: string
  size_bytes: number
  mime_type: string
  locked: boolean
  expires_at: string | null
  permissions: string[]
  kind: 'file' | 'folder' | 'multi' | 'collection' | 'upload'
  items: PublicShareItem[]
  upload: PublicUploadPolicy | null
}

export interface PublicShareItem {
  has_motion?: boolean
  id: string
  name: string
  kind: 'file' | 'folder'
  size_bytes: number
  mime_type: string
  asset_id?: string | null
}

export interface PublicUploadPolicy {
  allowed_extensions: string[]
  max_files: number | null
  max_file_size: number | null
  max_total_size: number | null
  uploaded_files: number
  uploaded_bytes: number
}

export interface CleanupReport {
  expired_uploads: number
  expired_links: number
  expired_grants: number
  removed_versions: number
  removed_blobs: number
  removed_changes: number
  removed_sync_mutations: number
}

export interface VaultStatus {
  configured: boolean
  unlocked: boolean
  expires_at: string | null
}

export interface SessionView {
  id: string
  client_name: string
  created_at: string
  last_seen_at: string
  expires_at: string
  current: boolean
}

export interface SecurityEventView {
  id: string
  kind: string
  client_name: string
  metadata: Record<string, unknown>
  created_at: string
}

export type StorageBackend = 'local' | 's3'

export interface S3StorageSettingsView {
  endpoint: string
  region: string
  bucket: string
  prefix: string
  access_key: string
  secret_key_configured: boolean
}

export interface StorageSettingsView {
  backend: StorageBackend
  s3: S3StorageSettingsView | null
  source: 'database' | 'environment' | 'default'
  updated_at: string | null
  has_s3_objects: boolean
}

export interface ImagebedAuthorizationView {
  configured: boolean
  display_prefix: string
  display_suffix: string
  scopes: string[]
  created_at: string | null
  last_used_at: string | null
  expires_at: string | null
}

export interface ImagebedSettingsView {
  enabled: boolean
  compression_enabled: boolean
  public_base_url: string | null
  max_upload_bytes: number
  defaults: ImagebedOverrides
  overrides: ImagebedOverrides
  upload_scope: string
  authorization: ImagebedAuthorizationView
}

interface ImagebedOverrides {
  public_base_url: string | null
  max_imagebed_bytes: number | null
}

export interface IssuedImagebedAuthorization {
  token: string
  authorization: ImagebedAuthorizationView
}

export interface ImagebedImageView {
  id: string
  node_id: string
  name: string
  content_type: string
  size_bytes: number
  slug: string
  extension: string
  url: string
  markdown: string
  created_at: string
  expires_at: string | null
}

export interface ImagebedUploadResponse {
  id: string
  name: string
  content_type: string
  size_bytes: number
  width: number | null
  height: number | null
  slug: string
  extension: string
  url: string
  markdown: string
  expires_at: string | null
  deduplicated: boolean
}
