use std::{convert::Infallible, path::PathBuf, sync::Arc, time::Duration};

mod handlers;
mod imagebed;

use handlers::prelude::*;
use handlers::{
    admin::*, auth::*, collections::*, devices::*, documents::*, events::*, files::*, media::*,
    sharing::*, site::*, sync::*, uploads::*, vault::*,
};

#[derive(Clone)]
pub struct HttpOptions {
    pub web_dir: PathBuf,
    pub cookie_secure: bool,
    pub cors_origin: Option<String>,
}

impl Default for HttpOptions {
    fn default() -> Self {
        Self {
            web_dir: PathBuf::from("web/dist"),
            cookie_secure: false,
            cors_origin: None,
        }
    }
}

#[derive(Clone)]
pub(crate) struct HttpState {
    service: Arc<DriveService>,
    cookie_secure: bool,
}

const VAULT_COOKIE: &str = "rdrive_vault";
const VAULT_PATH: &str = "/api/v1/vault";

pub fn build_router(service: Arc<DriveService>, options: HttpOptions) -> Router {
    let state = HttpState {
        service: Arc::clone(&service),
        cookie_secure: options.cookie_secure,
    };
    let image_uploads = Router::new()
        .route("/imagebed/upload", post(imagebed::imagebed_upload))
        .route("/imagebed/images", post(imagebed::browser_upload))
        .route("/picgo/upload", post(imagebed::picgo_upload))
        .route("/auth/avatar", axum::routing::put(upload_avatar))
        .layer(middleware::from_fn_with_state(state.clone(), upload_limits));
    let api = Router::new()
        .merge(image_uploads)
        .route("/site", get(public_site))
        .route(
            "/admin/settings/site",
            get(get_site_settings).put(update_site_settings),
        )
        .route("/admin/jobs", get(list_jobs))
        .route("/admin/jobs/{id}/retry", post(retry_job))
        .route("/health", get(health))
        .route("/capabilities", get(capabilities))
        .route("/events", get(server_events))
        .route("/auth/initialize", post(initialize))
        .route("/auth/login", post(login))
        .route("/auth/logout", post(logout))
        .route("/auth/me", get(me))
        .route("/auth/password", axum::routing::put(change_password))
        .route("/auth/sessions", get(list_sessions))
        .route("/auth/sessions/revoke-others", post(revoke_other_sessions))
        .route("/auth/sessions/{id}", delete(revoke_session))
        .route("/auth/security-events", get(list_security_events))
        .route("/auth/avatar", get(get_avatar).delete(delete_avatar))
        .route("/nodes", get(list_nodes).post(create_node))
        .route("/nodes/folders", post(create_folder))
        .route("/nodes/favorites", get(list_favorites))
        .route("/nodes/recent", get(list_recent_nodes))
        .route("/nodes/search", get(search_nodes))
        .route("/nodes/archive/download", post(download_archive))
        .route("/nodes/batch/copy", post(batch_copy_nodes))
        .route("/nodes/batch/move", post(batch_move_nodes))
        .route("/nodes/batch/trash", post(batch_trash))
        .route(
            "/nodes/{id}",
            get(get_node).patch(update_node).delete(trash_node),
        )
        .route(
            "/nodes/{id}/favorite",
            put(favorite_node).delete(unfavorite_node),
        )
        .route("/nodes/{id}/content", get(node_content))
        .route("/nodes/{id}/original-info", get(original_info))
        .route("/nodes/{id}/versions", get(list_node_versions))
        .route(
            "/nodes/{id}/versions/{version_id}/content",
            get(node_version_content),
        )
        .route(
            "/nodes/{id}/versions/{version_id}/restore",
            post(restore_node_version),
        )
        .route(
            "/nodes/{id}/versions/{version_id}",
            delete(delete_node_version),
        )
        .route("/nodes/{id}/metadata", get(node_metadata))
        .route("/nodes/{id}/derivatives/{profile}", get(node_derivative))
        .route("/trash", get(list_trash).delete(empty_trash))
        .route("/trash/restore", post(restore_trash))
        .route("/trash/purge", post(purge_trash))
        .route("/uploads", post(initialize_upload))
        .route("/uploads/preflight", post(preflight_upload))
        .route("/uploads/plan", post(upload_plan))
        .route("/uploads/instant", post(instant_upload))
        .route("/uploads/{id}", get(get_upload).delete(cancel_upload))
        .route("/uploads/{id}/parts", get(list_upload_parts))
        .route("/uploads/{id}/parts/{part_no}", put(upload_part))
        .route("/uploads/{id}/check", post(check_upload))
        .route("/uploads/{id}/complete", post(complete_upload))
        .route("/shares", get(list_links).post(create_link))
        .route("/shares/{id}", delete(revoke_link))
        .route("/shares/{id}/password", put(update_link_password))
        .route("/media", get(list_media))
        .route("/media/timeline", get(media_timeline))
        .route("/media/{asset_id}", patch(update_media))
        .route("/media/{asset_id}/references", get(media_references))
        .route("/media/batch/trash", post(trash_assets))
        .route(
            "/collections/{id}/assets/{asset_id}",
            put(change_member).delete(change_member),
        )
        .route("/media/map", get(media_map))
        .route("/media/stacks", get(media_stacks))
        .route("/media/duplicates", get(media_duplicates))
        .route("/media/memories", get(media_memories))
        .route("/media/reconcile", post(reconcile_media))
        .route("/media/live-photo/finalize", post(finalize_live_photo))
        .route(
            "/collections",
            get(list_collections).post(create_collection),
        )
        .route(
            "/collections/{id}",
            patch(update_collection).delete(delete_collection),
        )
        .route(
            "/collections/{id}/items",
            get(list_collection_items).post(add_collection_item),
        )
        .route(
            "/collections/{id}/items/{node_id}",
            delete(remove_collection_item),
        )
        .route("/documents", get(list_documents).post(create_document))
        .route("/documents/{id}", get(get_document).put(save_document))
        .route("/devices", get(list_devices))
        .route("/devices/pairing-codes", post(create_pairing_code))
        .route("/devices/pair", post(pair_device))
        .route("/devices/register", post(register_device))
        .route("/devices/assets/reconcile", post(reconcile_device_assets))
        .route("/devices/{id}", delete(revoke_device))
        .route("/devices/sync/bootstrap", get(sync_bootstrap))
        .route("/devices/sync/delta", get(sync_delta))
        .route("/devices/sync/mutations", post(sync_mutations))
        .route(
            "/devices/sync/profiles",
            get(list_sync_profiles).post(create_sync_profile),
        )
        .route("/vault/status", get(vault_status))
        .route("/vault/setup", post(vault_setup))
        .route("/vault/unlock", post(vault_unlock))
        .route("/vault/lock", post(vault_lock))
        .route("/vault/password", axum::routing::put(change_vault_password))
        .route("/vault/nodes", get(vault_list_nodes))
        .route("/vault/nodes/folders", post(vault_create_folder))
        .route("/vault/nodes/batch/trash", post(vault_batch_trash))
        .route(
            "/vault/nodes/{id}",
            axum::routing::patch(vault_update_node).delete(vault_trash_node),
        )
        .route("/vault/nodes/{id}/content", get(vault_node_content))
        .route(
            "/vault/trash",
            get(vault_list_trash).delete(vault_empty_trash),
        )
        .route("/vault/trash/restore", post(vault_restore_trash))
        .route("/vault/trash/purge", post(vault_purge_trash))
        .route("/vault/uploads", post(vault_initialize_upload))
        .route("/vault/uploads/preflight", post(vault_preflight_upload))
        .route("/vault/uploads/instant", post(vault_instant_upload))
        .route(
            "/vault/uploads/{id}",
            get(vault_get_upload).delete(vault_cancel_upload),
        )
        .route("/vault/uploads/{id}/parts", get(vault_list_upload_parts))
        .route(
            "/vault/uploads/{id}/parts/{part_no}",
            put(vault_upload_part),
        )
        .route("/vault/uploads/{id}/check", post(vault_check_upload))
        .route("/vault/uploads/{id}/complete", post(vault_complete_upload))
        .route("/public/links/{token}", get(public_link_info))
        .route("/public/links/{token}/unlock", post(public_unlock))
        .route("/public/links/{token}/items", get(public_items))
        .route(
            "/public/links/{token}/items/{node_id}/content",
            get(public_item_content),
        )
        .route(
            "/public/links/{token}/items/{node_id}/motion",
            get(public_motion),
        )
        .route("/public/links/{token}/content", get(public_content))
        .route(
            "/admin/settings/storage",
            get(get_storage_settings).put(update_storage_settings),
        )
        .route(
            "/admin/settings/imagebed",
            get(imagebed::get_imagebed_settings).put(imagebed::update_imagebed_settings),
        )
        .route(
            "/admin/settings/imagebed/config",
            put(imagebed::update_imagebed_overrides),
        )
        .route(
            "/admin/settings/imagebed/compression",
            put(imagebed::update_imagebed_compression),
        )
        .route(
            "/admin/settings/imagebed/authorization",
            post(imagebed::reset_imagebed_authorization),
        )
        .route("/imagebed/images", get(imagebed::list_images))
        .route("/imagebed/images/{id}", delete(imagebed::delete_image))
        .route("/picgo/heartbeat", post(imagebed::picgo_heartbeat))
        .route("/admin/maintenance/cleanup", post(run_cleanup))
        .route("/admin/maintenance/storage/usage", get(storage_usage))
        .route("/admin/maintenance/storage/check", post(check_storage))
        .route("/admin/maintenance/storage/migrate", post(migrate_storage))
        .route(
            "/admin/maintenance/storage/migrations",
            post(start_storage_migration),
        )
        .route(
            "/admin/maintenance/storage/migrations/latest",
            get(latest_storage_migration),
        )
        .route(
            "/admin/maintenance/storage/migrations/{id}/cancel",
            post(cancel_storage_migration),
        )
        .route(
            "/admin/maintenance/storage/migrations/{id}/retry",
            post(retry_storage_migration),
        )
        .route("/admin/maintenance/media/rebuild", post(rebuild_media))
        .route(
            "/admin/maintenance/backups",
            get(list_backups).post(create_backup),
        )
        .route(
            "/admin/maintenance/backups/settings",
            put(update_backup_settings),
        )
        .route(
            "/admin/maintenance/backups/{id}/verify",
            post(verify_backup),
        )
        .layer(DefaultBodyLimit::max(50 * 1024 * 1024 + 1024 * 1024));
    let public_upload_routes = Router::new()
        .route("/public/links/{token}/upload", post(public_upload))
        .layer(DefaultBodyLimit::disable());
    let api = api.merge(public_upload_routes).with_state(state.clone());

    let index = options.web_dir.join("index.html");
    let page = get_service(ServeFile::new(index.clone()));
    let mut workspace = Router::new();
    for path in [
        "/files",
        "/files/{id}",
        "/gallery",
        "/videos",
        "/music",
        "/snippets",
        "/imagebed",
        "/vault",
        "/shares",
        "/trash",
        "/devices",
        "/settings",
        "/s/{token}",
    ] {
        workspace = workspace
            .route(path, page.clone())
            .route(&format!("{path}/"), page.clone());
    }
    let static_files = ServeDir::new(&options.web_dir).not_found_service(ServeFile::new(index));
    let public_images = Router::new()
        .route("/i/{filename}", get(imagebed::public_image))
        .with_state(state);
    let router = Router::new()
        .nest("/api/v1", api)
        .merge(public_images)
        .merge(workspace)
        .fallback_service(static_files)
        .layer(middleware::from_fn(web_cache_headers))
        .layer(TraceLayer::new_for_http());

    let cors = if let Some(origin) = options.cors_origin {
        if let Ok(origin) = HeaderValue::from_str(&origin) {
            CorsLayer::new()
                .allow_origin(AllowOrigin::exact(origin))
                .allow_credentials(true)
                .allow_methods(Any)
                .allow_headers(Any)
        } else {
            CorsLayer::new().allow_methods(Any).allow_headers(Any)
        }
    } else {
        CorsLayer::new().allow_methods(Any).allow_headers(Any)
    };
    router.layer(cors)
}

async fn web_cache_headers(request: Request, next: Next) -> Response {
    let path = request.uri().path().to_string();
    let mut response = next.run(request).await;
    if path.starts_with("/api/") || path.starts_with("/i/") {
        return response;
    }
    let cache_control = if path.starts_with("/assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache, no-store, must-revalidate"
    };
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static(cache_control));
    response
}

pub struct ApiError(pub AppError);

impl From<AppError> for ApiError {
    fn from(value: AppError) -> Self {
        Self(value)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match &self.0 {
            AppError::BadRequest(_) => StatusCode::BAD_REQUEST,
            AppError::Unauthorized => StatusCode::UNAUTHORIZED,
            AppError::Forbidden(_) => StatusCode::FORBIDDEN,
            AppError::NotFound(_) => StatusCode::NOT_FOUND,
            AppError::Conflict(_) => StatusCode::CONFLICT,
            AppError::Gone(_) => StatusCode::GONE,
            AppError::PayloadTooLarge(_) => StatusCode::PAYLOAD_TOO_LARGE,
            AppError::QuotaExceeded(_) => StatusCode::INSUFFICIENT_STORAGE,
            AppError::PreconditionFailed(_) => StatusCode::PRECONDITION_FAILED,
            AppError::ResyncRequired(_) => StatusCode::GONE,
            AppError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        let mut response = (
            status,
            Json(json!({
                "error": {
                    "code": self.0.code(),
                    "message": self.0.to_string(),
                }
            })),
        )
            .into_response();
        if status == StatusCode::UNAUTHORIZED {
            response.headers_mut().insert(
                WWW_AUTHENTICATE,
                HeaderValue::from_static("Bearer realm=\"rdrive\""),
            );
        }
        response
    }
}

pub(crate) type ApiResult<T> = Result<T, ApiError>;

#[derive(Deserialize)]
pub(crate) struct NodeQuery {
    parent_id: Option<String>,
    kind: Option<String>,
    q: Option<String>,
    sort: Option<String>,
    order: Option<String>,
    limit: Option<i64>,
    cursor: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct RecentQuery {
    view: Option<String>,
    limit: Option<usize>,
    cursor: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct SearchQuery {
    q: String,
    limit: Option<usize>,
    cursor: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct Items<T> {
    items: Vec<T>,
}

#[derive(Deserialize)]
pub(crate) struct IdsInput {
    ids: Vec<String>,
}

#[derive(Deserialize)]
pub(crate) struct UploadInput {
    parent_id: Option<String>,
    name: String,
    size_bytes: i64,
    mime_type: Option<String>,
    chunk_size: Option<i64>,
}

#[derive(Deserialize)]
pub(crate) struct UnlockInput {
    password: String,
}

fn vault_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get("x-vault-token")
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| cookie_value(headers, VAULT_COOKIE))
}

async fn require_vault(state: &HttpState, headers: &HeaderMap, owner_id: &str) -> ApiResult<()> {
    let token = vault_token(headers).ok_or(AppError::Unauthorized)?;
    state.service.authenticate_vault(owner_id, &token).await?;
    Ok(())
}

fn vault_grant_response(
    state: &HttpState,
    grant: rdrive_application::VaultGrant,
) -> ApiResult<Response> {
    let max_age = (grant.expires_at - Utc::now()).num_seconds().max(0);
    let cookie = build_cookie(
        VAULT_COOKIE,
        &grant.token,
        VAULT_PATH,
        max_age,
        state.cookie_secure,
    );
    let mut response = Json(json!({
        "token": grant.token,
        "expires_at": grant.expires_at
    }))
    .into_response();
    response.headers_mut().insert(
        SET_COOKIE,
        HeaderValue::from_str(&cookie)
            .map_err(|_| AppError::Internal("无法生成私密空间凭证 Cookie".to_string()))?,
    );
    Ok(response)
}

async fn vault_status(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<rdrive_application::VaultStatus>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let token = vault_token(&headers);
    Ok(Json(
        state
            .service
            .vault_status(&owner_id, token.as_deref())
            .await?,
    ))
}

async fn vault_setup(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<UnlockInput>,
) -> ApiResult<Response> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let grant = state
        .service
        .setup_vault_with_client(
            &owner_id,
            &input.password,
            &client_name_from_headers(&headers),
        )
        .await?;
    vault_grant_response(&state, grant)
}

async fn vault_unlock(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<UnlockInput>,
) -> ApiResult<Response> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let grant = state
        .service
        .unlock_vault_with_client(
            &owner_id,
            &input.password,
            &client_name_from_headers(&headers),
        )
        .await?;
    vault_grant_response(&state, grant)
}

async fn vault_lock(State(state): State<HttpState>, headers: HeaderMap) -> ApiResult<Response> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    state
        .service
        .lock_vault_with_client(&owner_id, &client_name_from_headers(&headers))
        .await?;
    let cookie = build_cookie(VAULT_COOKIE, "", VAULT_PATH, 0, state.cookie_secure);
    let mut response = StatusCode::NO_CONTENT.into_response();
    response.headers_mut().insert(
        SET_COOKIE,
        HeaderValue::from_str(&cookie)
            .map_err(|_| AppError::Internal("无法清理私密空间 Cookie".to_string()))?,
    );
    Ok(response)
}

async fn change_vault_password(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<rdrive_application::ChangePasswordInput>,
) -> ApiResult<Response> {
    let user = authenticate_user(&state, &headers).await?;
    state
        .service
        .change_vault_password(
            &user.id,
            &input.current_password,
            &input.new_password,
            &client_name_from_headers(&headers),
        )
        .await?;
    let cookie = build_cookie(VAULT_COOKIE, "", VAULT_PATH, 0, state.cookie_secure);
    let mut response = StatusCode::NO_CONTENT.into_response();
    response.headers_mut().insert(
        SET_COOKIE,
        HeaderValue::from_str(&cookie)
            .map_err(|_| AppError::Internal("无法清理私密空间 Cookie".to_string()))?,
    );
    Ok(response)
}

struct OwnerIdentity {
    owner_id: String,
    user: Option<rdrive_domain::User>,
    device: Option<Device>,
}

async fn authenticate_owner(state: &HttpState, headers: &HeaderMap) -> ApiResult<OwnerIdentity> {
    if let Some(token) = bearer_token(headers) {
        if let Ok(device) = state.service.authenticate_device(&token).await {
            return Ok(OwnerIdentity {
                owner_id: device.owner_id.clone(),
                user: None,
                device: Some(device),
            });
        }
        if let Ok(user) = state.service.authenticate_session(&token).await {
            return Ok(OwnerIdentity {
                owner_id: user.id.clone(),
                user: Some(user),
                device: None,
            });
        }
        return Err(AppError::Unauthorized.into());
    }
    let token = cookie_value(headers, "rdrive_session").ok_or(AppError::Unauthorized)?;
    let user = state.service.authenticate_session(&token).await?;
    Ok(OwnerIdentity {
        owner_id: user.id.clone(),
        user: Some(user),
        device: None,
    })
}

async fn authenticate_device(state: &HttpState, headers: &HeaderMap) -> ApiResult<Device> {
    let token = bearer_token(headers).ok_or(AppError::Unauthorized)?;
    Ok(state.service.authenticate_device(&token).await?)
}

async fn authenticate_user(
    state: &HttpState,
    headers: &HeaderMap,
) -> ApiResult<rdrive_domain::User> {
    let token = session_token(headers)?;
    Ok(state.service.authenticate_session(&token).await?)
}

fn session_token(headers: &HeaderMap) -> ApiResult<String> {
    bearer_token(headers)
        .or_else(|| cookie_value(headers, "rdrive_session"))
        .ok_or_else(|| AppError::Unauthorized.into())
}

fn bearer_token(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then(|| token.trim().to_string())
        .filter(|token| !token.is_empty())
}

fn client_name_from_headers(headers: &HeaderMap) -> String {
    if let Some(value) = headers
        .get("x-rdrive-client")
        .and_then(|value| value.to_str().ok())
    {
        return value.trim().to_string();
    }
    let user_agent = headers
        .get(axum::http::header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("Unknown client");
    friendly_client_name(user_agent)
}

fn friendly_client_name(user_agent: &str) -> String {
    if user_agent.contains("RDrive Android") {
        return "RDrive Android".to_string();
    }
    if user_agent.contains("Dart/") {
        return "RDrive mobile client".to_string();
    }
    let browser = if user_agent.contains("Edg/") {
        "Edge"
    } else if user_agent.contains("Chrome/") {
        "Chrome"
    } else if user_agent.contains("Firefox/") {
        "Firefox"
    } else if user_agent.contains("Safari/") {
        "Safari"
    } else {
        ""
    };
    let platform = if user_agent.contains("Android") {
        "Android"
    } else if user_agent.contains("iPhone") || user_agent.contains("iPad") {
        "iOS"
    } else if user_agent.contains("Windows") {
        "Windows"
    } else if user_agent.contains("Macintosh") || user_agent.contains("Mac OS X") {
        "macOS"
    } else if user_agent.contains("Linux") {
        "Linux"
    } else {
        ""
    };
    match (browser, platform) {
        ("", "") => user_agent.to_string(),
        (browser, "") => browser.to_string(),
        ("", platform) => platform.to_string(),
        (browser, platform) => format!("{browser} · {platform}"),
    }
}

fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    for value in headers.get_all(COOKIE) {
        let Ok(value) = value.to_str() else {
            continue;
        };
        for item in value.split(';') {
            let Some((key, value)) = item.trim().split_once('=') else {
                continue;
            };
            if key == name && !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

fn build_cookie(name: &str, value: &str, path: &str, max_age: i64, secure: bool) -> String {
    format!(
        "{name}={value}; Path={path}; HttpOnly; SameSite=Lax; Max-Age={max_age}{}",
        if secure { "; Secure" } else { "" }
    )
}

fn grant_cookie_name(token: &str) -> String {
    let prefix = &token[..token.len().min(16)];
    format!("rdrive_share_{prefix}")
}

fn parse_range(value: Option<&HeaderValue>) -> Result<Option<(u64, Option<u64>)>, ApiError> {
    let Some(value) = value else {
        return Ok(None);
    };
    let value = value
        .to_str()
        .map_err(|_| AppError::BadRequest("Range 头无效".to_string()))?;
    let bytes = value
        .strip_prefix("bytes=")
        .ok_or_else(|| AppError::BadRequest("仅支持 bytes Range".to_string()))?;
    if bytes.contains(',') {
        return Err(AppError::BadRequest("不支持多段 Range".to_string()).into());
    }
    let (start, end) = bytes
        .split_once('-')
        .ok_or_else(|| AppError::BadRequest("Range 格式无效".to_string()))?;
    if start.is_empty() {
        return Err(AppError::BadRequest("不支持后缀 Range".to_string()).into());
    }
    let start = start
        .parse::<u64>()
        .map_err(|_| AppError::BadRequest("Range 起点无效".to_string()))?;
    let end = if end.is_empty() {
        None
    } else {
        Some(
            end.parse::<u64>()
                .map_err(|_| AppError::BadRequest("Range 终点无效".to_string()))?,
        )
    };
    Ok(Some((start, end)))
}

fn file_response(opened: rdrive_application::OpenedFile, attachment: bool) -> Response {
    let end = opened.range_start + opened.range_len.saturating_sub(1);
    let partial = opened.range_start > 0 || opened.range_len < opened.total_size;
    let status = if partial {
        StatusCode::PARTIAL_CONTENT
    } else {
        StatusCode::OK
    };
    let stream = ReaderStream::new(opened.reader);
    let content_type = HeaderValue::from_str(&opened.content_type)
        .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));
    let content_disposition =
        HeaderValue::from_str(&content_disposition_value(attachment, &opened.node.name))
            .unwrap_or_else(|_| {
                HeaderValue::from_static(if attachment { "attachment" } else { "inline" })
            });
    let cache_control = if opened.cacheable {
        "private, max-age=3600"
    } else {
        "private, no-store"
    };
    let mut response = Response::builder()
        .status(status)
        .header(CONTENT_TYPE, content_type)
        .header(CONTENT_LENGTH, opened.range_len.to_string())
        .header(ACCEPT_RANGES, "bytes")
        .header(CACHE_CONTROL, cache_control)
        .header("etag", format!("\"{}\"", opened.etag));
    if partial {
        response = response.header(
            CONTENT_RANGE,
            format!("bytes {}-{}/{}", opened.range_start, end, opened.total_size),
        );
    }
    response = response.header(CONTENT_DISPOSITION, content_disposition);
    response
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error":{"code":"internal_error","message":"无法构造文件响应"}})),
            )
                .into_response()
        })
}

fn content_disposition_value(attachment: bool, name: &str) -> String {
    let disposition = if attachment { "attachment" } else { "inline" };
    let clean = name
        .chars()
        .map(|character| {
            if character == '"' || character == '\\' || character == '/' || character.is_control() {
                '_'
            } else {
                character
            }
        })
        .collect::<String>();
    if clean.is_ascii() {
        return format!("{disposition}; filename=\"{clean}\"");
    }
    format!(
        "{disposition}; filename=\"{}\"; filename*=UTF-8''{}",
        ascii_fallback_filename(&clean),
        percent_encode_filename(&clean)
    )
}

fn ascii_fallback_filename(name: &str) -> String {
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension))
            if !stem.is_empty()
                && !extension.is_empty()
                && extension.len() <= 16
                && extension
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric()) =>
        {
            (stem, Some(extension))
        }
        _ => (name, None),
    };
    let mut safe_stem = String::new();
    let mut previous_underscore = false;
    for character in stem.chars() {
        let safe = if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
            character
        } else {
            '_'
        };
        if safe == '_' {
            if !previous_underscore {
                safe_stem.push('_');
            }
            previous_underscore = true;
        } else {
            safe_stem.push(safe);
            previous_underscore = false;
        }
    }
    let safe_stem = safe_stem.trim_matches('_');
    let stem = if safe_stem.is_empty() {
        "download"
    } else {
        safe_stem
    };
    match extension {
        Some(extension) => format!("{stem}.{extension}"),
        None => stem.to_string(),
    }
}

fn percent_encode_filename(name: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(name.len() * 3);
    for &byte in name.as_bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'!' | b'#' | b'$' | b'&' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'
            )
        {
            encoded.push(byte as char);
        } else {
            encoded.push('%');
            encoded.push(HEX[(byte >> 4) as usize] as char);
            encoded.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
    encoded
}
