PRAGMA foreign_keys = ON;

-- 合并后的完整 schema（schema_version = 13）。

CREATE TABLE IF NOT EXISTS users (
    id TEXT PRIMARY KEY,
    username TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    quota_bytes INTEGER NOT NULL CHECK (quota_bytes >= 0),
    used_bytes INTEGER NOT NULL DEFAULT 0 CHECK (used_bytes >= 0),
    reserved_bytes INTEGER NOT NULL DEFAULT 0 CHECK (reserved_bytes >= 0),
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sessions (
    id TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    token_hash TEXT NOT NULL UNIQUE,
    expires_at TEXT NOT NULL,
    created_at TEXT NOT NULL,
    last_seen_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS sessions_user_idx ON sessions(user_id);
CREATE INDEX IF NOT EXISTS sessions_expiry_idx ON sessions(expires_at);

CREATE TABLE IF NOT EXISTS blobs (
    id TEXT PRIMARY KEY,
    storage_key TEXT NOT NULL UNIQUE,
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    checksum_sha256 TEXT NOT NULL,
    ref_count INTEGER NOT NULL DEFAULT 0 CHECK (ref_count >= 0),
    state TEXT NOT NULL DEFAULT 'active',
    created_at TEXT NOT NULL,
    owner_id TEXT REFERENCES users(id) ON DELETE CASCADE,
    space TEXT NOT NULL DEFAULT 'default' CHECK (space IN ('default', 'private')),
    storage_id TEXT NOT NULL DEFAULT 'local'
);
CREATE INDEX IF NOT EXISTS blobs_zero_ref_idx ON blobs(ref_count, created_at);
CREATE INDEX IF NOT EXISTS blobs_owner_space_content_idx
    ON blobs(owner_id, space, checksum_sha256, size_bytes, state);
CREATE INDEX IF NOT EXISTS blobs_storage_idx ON blobs(storage_id, storage_key);
CREATE INDEX IF NOT EXISTS blobs_owner_space_storage_content_idx
    ON blobs(owner_id, space, storage_id, checksum_sha256, size_bytes, state);

CREATE TABLE IF NOT EXISTS files (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    space TEXT NOT NULL DEFAULT 'default' CHECK (space IN ('default', 'private')),
    blob_id TEXT NOT NULL REFERENCES blobs(id),
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    mime_type TEXT NOT NULL DEFAULT 'application/octet-stream',
    name TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE(owner_id, space, blob_id)
);
CREATE INDEX IF NOT EXISTS files_owner_space_idx ON files(owner_id, space);
CREATE INDEX IF NOT EXISTS files_blob_idx ON files(blob_id);

CREATE TABLE IF NOT EXISTS nodes (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    parent_id TEXT REFERENCES nodes(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    name_key TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('folder', 'file')),
    size_bytes INTEGER NOT NULL DEFAULT 0 CHECK (size_bytes >= 0),
    mime_type TEXT NOT NULL DEFAULT 'application/octet-stream',
    current_version_id TEXT,
    version INTEGER NOT NULL DEFAULT 1,
    change_seq INTEGER NOT NULL DEFAULT 0,
    in_trash INTEGER NOT NULL DEFAULT 0 CHECK (in_trash IN (0, 1)),
    trashed_at TEXT,
    trash_root_id TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    space TEXT NOT NULL DEFAULT 'default' CHECK (space IN ('default', 'private')),
    file_id TEXT REFERENCES files(id)
);
CREATE UNIQUE INDEX IF NOT EXISTS nodes_active_name
    ON nodes(owner_id, space, COALESCE(parent_id, ''), name_key)
    WHERE in_trash = 0;
CREATE INDEX IF NOT EXISTS nodes_owner_parent_idx
    ON nodes(owner_id, parent_id, in_trash, kind);
CREATE INDEX IF NOT EXISTS nodes_trash_idx
    ON nodes(owner_id, in_trash, trash_root_id);
CREATE INDEX IF NOT EXISTS nodes_space_parent_idx
    ON nodes(owner_id, space, parent_id, in_trash, kind);
CREATE INDEX IF NOT EXISTS nodes_space_trash_idx
    ON nodes(owner_id, space, in_trash, trash_root_id);
CREATE INDEX IF NOT EXISTS nodes_file_idx ON nodes(file_id);
CREATE INDEX IF NOT EXISTS nodes_owner_file_idx ON nodes(owner_id, file_id);

CREATE TABLE IF NOT EXISTS node_versions (
    id TEXT PRIMARY KEY,
    node_id TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    version INTEGER NOT NULL,
    blob_id TEXT NOT NULL REFERENCES blobs(id),
    created_at TEXT NOT NULL,
    UNIQUE(node_id, version)
);
CREATE INDEX IF NOT EXISTS node_versions_blob_idx ON node_versions(blob_id);

CREATE TABLE IF NOT EXISTS upload_sessions (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    parent_id TEXT,
    name TEXT NOT NULL,
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    mime_type TEXT NOT NULL,
    chunk_size INTEGER NOT NULL CHECK (chunk_size > 0),
    part_count INTEGER NOT NULL CHECK (part_count > 0),
    state TEXT NOT NULL,
    reserved_bytes INTEGER NOT NULL DEFAULT 0 CHECK (reserved_bytes >= 0),
    result_node_id TEXT,
    expires_at TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    space TEXT NOT NULL DEFAULT 'default' CHECK (space IN ('default', 'private')),
    checksum_sha256 TEXT,
    storage_id TEXT NOT NULL DEFAULT 'local'
);
CREATE INDEX IF NOT EXISTS uploads_owner_idx ON upload_sessions(owner_id, state);
CREATE INDEX IF NOT EXISTS uploads_expiry_idx ON upload_sessions(state, expires_at);

CREATE TABLE IF NOT EXISTS upload_parts (
    session_id TEXT NOT NULL REFERENCES upload_sessions(id) ON DELETE CASCADE,
    part_no INTEGER NOT NULL,
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    checksum_sha256 TEXT NOT NULL,
    received_at TEXT NOT NULL,
    PRIMARY KEY(session_id, part_no)
);

CREATE TABLE IF NOT EXISTS access_links (
    id TEXT PRIMARY KEY,
    token TEXT NOT NULL UNIQUE,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    target_node_id TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    target_name TEXT NOT NULL,
    capabilities TEXT NOT NULL,
    password_hash TEXT,
    expires_at TEXT,
    max_views INTEGER,
    max_downloads INTEGER,
    view_count INTEGER NOT NULL DEFAULT 0,
    download_count INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL DEFAULT 'active',
    created_at TEXT NOT NULL,
    last_accessed_at TEXT
);
CREATE INDEX IF NOT EXISTS links_owner_idx ON access_links(owner_id, created_at);

CREATE TABLE IF NOT EXISTS access_grants (
    id TEXT PRIMARY KEY,
    link_id TEXT NOT NULL REFERENCES access_links(id) ON DELETE CASCADE,
    token_hash TEXT NOT NULL UNIQUE,
    expires_at TEXT NOT NULL,
    created_at TEXT NOT NULL,
    revoked_at TEXT
);
CREATE INDEX IF NOT EXISTS grants_link_idx ON access_grants(link_id, expires_at);

CREATE TABLE IF NOT EXISTS media_assets (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    file_id TEXT NOT NULL UNIQUE REFERENCES files(id) ON DELETE CASCADE,
    asset_kind TEXT NOT NULL,
    capture_time TEXT,
    created_at TEXT NOT NULL,
    subtype TEXT,
    motion_file_id TEXT REFERENCES files(id) ON DELETE SET NULL,
    motion_source TEXT,
    width INTEGER,
    height INTEGER,
    motion_duration_ms INTEGER,
    processing_status TEXT NOT NULL DEFAULT 'pending',
    processing_error TEXT,
    processing_attempts INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT
);
CREATE INDEX IF NOT EXISTS media_owner_kind_idx ON media_assets(owner_id, asset_kind, created_at);

CREATE TABLE IF NOT EXISTS media_derivatives (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    asset_id TEXT NOT NULL REFERENCES media_assets(id) ON DELETE CASCADE,
    profile TEXT NOT NULL,
    storage_id TEXT NOT NULL DEFAULT 'local',
    storage_key TEXT NOT NULL UNIQUE,
    mime_type TEXT NOT NULL,
    width INTEGER,
    height INTEGER,
    duration_ms INTEGER,
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    status TEXT NOT NULL DEFAULT 'ready',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE(asset_id, profile)
);
CREATE INDEX IF NOT EXISTS media_derivatives_asset_idx ON media_derivatives(asset_id, status);
CREATE INDEX IF NOT EXISTS media_derivatives_storage_idx ON media_derivatives(storage_id, storage_key);

CREATE TABLE IF NOT EXISTS media_metadata (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    asset_id TEXT NOT NULL UNIQUE REFERENCES media_assets(id) ON DELETE CASCADE,
    status TEXT NOT NULL CHECK (status IN ('pending', 'ready', 'failed', 'unsupported')),
    error TEXT,
    metadata_json TEXT NOT NULL DEFAULT '{}',
    extracted_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS media_metadata_asset_idx ON media_metadata(asset_id, status);

CREATE TABLE IF NOT EXISTS collections (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS collections_owner_name
    ON collections(owner_id, lower(name));

CREATE TABLE IF NOT EXISTS collection_items (
    collection_id TEXT NOT NULL REFERENCES collections(id) ON DELETE CASCADE,
    node_id TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    added_at TEXT NOT NULL,
    PRIMARY KEY(collection_id, node_id)
);

CREATE TABLE IF NOT EXISTS devices (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    platform TEXT NOT NULL,
    app_version TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'active',
    last_seen_at TEXT,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS devices_owner_idx ON devices(owner_id, status);

CREATE TABLE IF NOT EXISTS device_credentials (
    id TEXT PRIMARY KEY,
    device_id TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
    token_hash TEXT NOT NULL UNIQUE,
    created_at TEXT NOT NULL,
    revoked_at TEXT
);

CREATE TABLE IF NOT EXISTS device_pairings (
    code_hash TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    expires_at TEXT NOT NULL,
    consumed_at TEXT,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS pairings_expiry_idx ON device_pairings(expires_at);

CREATE TABLE IF NOT EXISTS sync_profiles (
    id TEXT PRIMARY KEY,
    device_id TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    scope_type TEXT NOT NULL,
    scope_id TEXT,
    direction TEXT NOT NULL,
    delete_policy TEXT NOT NULL,
    conflict_policy TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS sync_profiles_device_idx ON sync_profiles(device_id);

CREATE TABLE IF NOT EXISTS sync_sequences (
    owner_id TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    current_seq INTEGER NOT NULL DEFAULT 0,
    min_retained_seq INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS sync_changes (
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    operation TEXT NOT NULL,
    version INTEGER NOT NULL,
    snapshot TEXT,
    changed_at TEXT NOT NULL,
    PRIMARY KEY(owner_id, seq)
);
CREATE INDEX IF NOT EXISTS sync_changes_entity_idx
    ON sync_changes(owner_id, entity_type, entity_id, seq);

CREATE TABLE IF NOT EXISTS sync_mutations (
    device_id TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
    mutation_id TEXT NOT NULL,
    result_json TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY(device_id, mutation_id)
);

CREATE TABLE IF NOT EXISTS jobs (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    payload TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'queued',
    attempts INTEGER NOT NULL DEFAULT 0,
    run_after TEXT NOT NULL,
    locked_at TEXT,
    last_error TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS jobs_claim_idx ON jobs(state, run_after);

CREATE TABLE IF NOT EXISTS outbox_events (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    aggregate_id TEXT NOT NULL,
    payload TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'pending',
    attempts INTEGER NOT NULL DEFAULT 0,
    available_at TEXT NOT NULL,
    created_at TEXT NOT NULL,
    processed_at TEXT
);
CREATE INDEX IF NOT EXISTS outbox_claim_idx ON outbox_events(state, available_at);

CREATE TABLE IF NOT EXISTS vault_settings (
    owner_id TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    password_hash TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS vault_grants (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    token_hash TEXT NOT NULL UNIQUE,
    expires_at TEXT NOT NULL,
    created_at TEXT NOT NULL,
    revoked_at TEXT
);
CREATE INDEX IF NOT EXISTS vault_grants_owner_idx
    ON vault_grants(owner_id, revoked_at, expires_at);

CREATE TABLE IF NOT EXISTS app_settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS api_tokens (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    purpose TEXT NOT NULL,
    key_id TEXT NOT NULL UNIQUE,
    token_hash TEXT NOT NULL UNIQUE,
    display_prefix TEXT NOT NULL,
    display_suffix TEXT NOT NULL,
    scopes TEXT NOT NULL,
    created_at TEXT NOT NULL,
    last_used_at TEXT,
    expires_at TEXT,
    revoked_at TEXT
);
CREATE INDEX IF NOT EXISTS api_tokens_owner_purpose_idx
    ON api_tokens(owner_id, purpose, revoked_at, created_at);

CREATE TABLE IF NOT EXISTS image_publications (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    node_id TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    node_version_id TEXT NOT NULL REFERENCES node_versions(id) ON DELETE CASCADE,
    slug TEXT NOT NULL UNIQUE,
    extension TEXT NOT NULL,
    representation TEXT NOT NULL DEFAULT 'original',
    mime_type TEXT NOT NULL,
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    checksum_sha256 TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'active',
    expires_at TEXT,
    revoked_at TEXT,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS image_publications_owner_idx
    ON image_publications(owner_id, created_at);
CREATE INDEX IF NOT EXISTS image_publications_node_idx
    ON image_publications(node_id);

CREATE TABLE IF NOT EXISTS imagebed_requests (
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    idempotency_key TEXT NOT NULL,
    checksum_sha256 TEXT NOT NULL,
    response_json TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY(owner_id, idempotency_key)
);
CREATE INDEX IF NOT EXISTS imagebed_requests_expiry_idx
    ON imagebed_requests(expires_at);

CREATE TABLE IF NOT EXISTS live_photo_groups (
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    image_node_id TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    motion_node_id TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (owner_id, image_node_id, motion_node_id)
);
CREATE INDEX IF NOT EXISTS live_photo_groups_image_idx
    ON live_photo_groups(owner_id, image_node_id);
CREATE INDEX IF NOT EXISTS live_photo_groups_motion_idx
    ON live_photo_groups(owner_id, motion_node_id);

CREATE TABLE IF NOT EXISTS user_avatars (
    owner_id TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    storage_id TEXT NOT NULL,
    storage_key TEXT NOT NULL UNIQUE,
    mime_type TEXT NOT NULL,
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS schema_meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
INSERT OR IGNORE INTO schema_meta(key, value) VALUES ('schema_version', '13');
