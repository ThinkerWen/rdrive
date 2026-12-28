use std::{convert::Infallible, path::PathBuf, sync::Arc, time::Duration};

use axum::{
    Json, Router,
    body::Body,
    extract::{DefaultBodyLimit, Multipart, Path, Query, Request, State},
    http::{
        HeaderMap, HeaderName, HeaderValue, StatusCode,
        header::{
            ACCEPT_RANGES, AUTHORIZATION, CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH,
            CONTENT_RANGE, CONTENT_TYPE, COOKIE, IF_MATCH, RANGE, SET_COOKIE, WWW_AUTHENTICATE,
        },
    },
    middleware::{self, Next},
    response::{
        IntoResponse, Response,
        sse::{Event, KeepAlive, Sse},
    },
    routing::{delete, get, get_service, post, put},
};
use bytes::Bytes;
use chrono::{DateTime, Utc};
use futures_util::{StreamExt, stream};
use rdrive_application::{
    AccessLinkView, ChunkStream, CollectionInput, CreateLink, DeviceSession, DocumentInput,
    DriveService, InitializeOwner, LoginRequest, NewUpload, PairDeviceInput, StorageSettingsUpdate,
    StorageSettingsView, SyncMutation, SyncProfileInput, UploadCheck, UploadFinalizeResult,
    UploadLookupInput,
};
use rdrive_domain::{
    AppError, Collection, Device, Document, MediaAsset, MediaMetadataView, MediaSearchFilter, Node,
    NodeKind, NodeSpace, UploadConflictPolicy,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_util::io::ReaderStream;
use tower::{Layer, ServiceExt};
use tower_http::{
    cors::{AllowOrigin, Any, CorsLayer},
    services::{ServeDir, ServeFile},
    trace::TraceLayer,
};

mod imagebed;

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
struct HttpState {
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
        .route("/auth/avatar", get(get_avatar).delete(delete_avatar))
        .route("/nodes", get(list_nodes).post(create_node))
        .route("/nodes/folders", post(create_folder))
        .route("/nodes/batch/trash", post(batch_trash))
        .route(
            "/nodes/{id}",
            get(get_node).patch(update_node).delete(trash_node),
        )
        .route("/nodes/{id}/content", get(node_content))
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
        .route("/uploads/{id}/parts/{part_no}", put(upload_part))
        .route("/uploads/{id}/check", post(check_upload))
        .route("/uploads/{id}/complete", post(complete_upload))
        .route("/shares", get(list_links).post(create_link))
        .route("/shares/{id}", delete(revoke_link))
        .route("/shares/{id}/password", put(update_link_password))
        .route("/media", get(list_media))
        .route("/media/timeline", get(media_timeline))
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
        .route(
            "/vault/uploads/{id}/parts/{part_no}",
            put(vault_upload_part),
        )
        .route("/vault/uploads/{id}/check", post(vault_check_upload))
        .route("/vault/uploads/{id}/complete", post(vault_complete_upload))
        .route("/public/links/{token}", get(public_link_info))
        .route("/public/links/{token}/unlock", post(public_unlock))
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
            "/admin/settings/imagebed/authorization",
            post(imagebed::reset_imagebed_authorization),
        )
        .route("/imagebed/images", get(imagebed::list_images))
        .route("/imagebed/images/{id}", delete(imagebed::delete_image))
        .route("/picgo/heartbeat", post(imagebed::picgo_heartbeat))
        .route("/admin/maintenance/cleanup", post(run_cleanup))
        .layer(DefaultBodyLimit::max(50 * 1024 * 1024 + 1024 * 1024))
        .with_state(state.clone());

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

type ApiResult<T> = Result<T, ApiError>;

#[derive(Serialize)]
struct HealthView {
    status: &'static str,
    version: &'static str,
    instance_id: String,
}

async fn health(State(state): State<HttpState>) -> ApiResult<Json<HealthView>> {
    Ok(Json(HealthView {
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
        instance_id: state.service.instance_id().await?,
    }))
}

async fn upload_limits(
    State(state): State<HttpState>,
    mut request: Request,
    next: Next,
) -> ApiResult<Response> {
    let site = state.service.site_settings().await?;
    let limit = if request.method() == axum::http::Method::PUT {
        site.max_avatar_bytes
    } else {
        site.max_imagebed_bytes
    };
    request.extensions_mut().insert(site);
    let body_limit = usize::try_from(limit)
        .unwrap_or(0)
        .saturating_add(1024 * 1024);
    let Ok(response) = DefaultBodyLimit::max(body_limit)
        .layer(next)
        .oneshot(request)
        .await;
    Ok(response)
}

async fn public_site(State(state): State<HttpState>) -> ApiResult<Json<Value>> {
    Ok(Json(
        json!({ "title": state.service.site_settings().await?.title }),
    ))
}

fn site_settings_view(
    state: &HttpState,
    overrides: rdrive_application::SiteSettingsUpdate,
) -> Json<Value> {
    let defaults = rdrive_application::SiteOverrides::default().resolve(state.service.config());
    Json(json!({
        "defaults": {
            "title": defaults.title,
            "default_chunk_size": defaults.default_chunk_size,
            "max_part_size": defaults.max_part_size,
            "max_media_bytes": defaults.max_media_bytes,
        },
        "overrides": overrides,
    }))
}

async fn get_site_settings(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    authenticate_user(&state, &headers).await?;
    Ok(site_settings_view(
        &state,
        state.service.site_overrides().await?.site_update(),
    ))
}

async fn update_site_settings(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<rdrive_application::SiteSettingsUpdate>,
) -> ApiResult<Json<Value>> {
    authenticate_user(&state, &headers).await?;
    let overrides = state.service.update_site_settings(input).await?;
    Ok(site_settings_view(&state, overrides))
}

async fn capabilities(State(state): State<HttpState>) -> ApiResult<Json<Value>> {
    let config = state.service.site_settings().await?;
    Ok(Json(json!({
        "instance_id": state.service.instance_id().await?,
        "sync_protocol_version": 1,
        "sync_protocol_versions":[1,2],
        "pagination":{"nodes":true,"media":true,"cursor":"v1"},
        "media_references":true,
        "device_assets":true,
        "realtime_events":{"transport":"sse","path":"/api/v1/events","resume":"last-event-id"},
        "api_version": "v1",
        "server_version": env!("CARGO_PKG_VERSION"),
        "features": {
            "uploads": [
                "multipart",
                "resumable",
                "streaming",
                "dedup",
                "conflict_policy"
            ],
            "shares": ["password", "expiry", "limits"],
            "gallery": ["collections", "media", "photo", "video", "music"],
            "documents": ["text", "etag"],
            "sync": ["device_pairing", "bootstrap", "delta", "offline_mutations"],
            "media": [
                "pagination",
                "remote_reconcile",
                "upload_plan",
                "live_photo_grouping",
                "timeline_search",
                "map_clusters",
                "stacks",
                "duplicate_groups",
                "memories"
            ],
            "workspace": ["files", "gallery", "videos", "music", "snippets"],
            "vault": ["independent_password", "session_grants", "isolated_space"],
            "imagebed": [
                "feature_toggle",
                "scoped_api_token",
                "multipart_upload",
                "idempotency",
                "immutable_short_links",
                "picgo_compatibility"
            ],
            "account": ["avatar"]
        },
        "limits": {
            "default_chunk_size": config.default_chunk_size,
            "max_part_size": config.max_part_size,
            "max_imagebed_bytes": config.max_imagebed_bytes,
            "max_avatar_bytes": config.max_avatar_bytes,
            "max_media_bytes": config.max_media_bytes,
            "default_quota_bytes": state.service.config().default_quota_bytes,
            "max_document_bytes": state.service.config().max_document_bytes
        }
    })))
}

async fn initialize(
    State(state): State<HttpState>,
    Json(input): Json<InitializeOwner>,
) -> ApiResult<Response> {
    let auth = state.service.initialize_owner(input).await?;
    session_response(&state, auth)
}

async fn login(
    State(state): State<HttpState>,
    Json(input): Json<LoginRequest>,
) -> ApiResult<Response> {
    let auth = state.service.login(input).await?;
    session_response(&state, auth)
}

fn session_response(
    state: &HttpState,
    auth: rdrive_application::AuthResult,
) -> ApiResult<Response> {
    let max_age = (auth.expires_at - Utc::now()).num_seconds().max(0);
    let cookie = build_cookie(
        "rdrive_session",
        &auth.token,
        "/",
        max_age,
        state.cookie_secure,
    );
    let mut response = Json(json!({
        "token": auth.token,
        "expires_at": auth.expires_at,
        "user": auth.user,
    }))
    .into_response();
    response.headers_mut().insert(
        SET_COOKIE,
        HeaderValue::from_str(&cookie)
            .map_err(|_| AppError::Internal("无法生成会话 Cookie".to_string()))?,
    );
    Ok(response)
}

async fn logout(State(state): State<HttpState>, headers: HeaderMap) -> ApiResult<Response> {
    if let Some(token) = bearer_token(&headers).or_else(|| cookie_value(&headers, "rdrive_session"))
    {
        state.service.logout(&token).await?;
    }
    let cookie = build_cookie("rdrive_session", "", "/", 0, state.cookie_secure);
    let vault_cookie = build_cookie(VAULT_COOKIE, "", VAULT_PATH, 0, state.cookie_secure);
    let mut response = StatusCode::NO_CONTENT.into_response();
    response.headers_mut().insert(
        SET_COOKIE,
        HeaderValue::from_str(&cookie)
            .map_err(|_| AppError::Internal("无法清理会话 Cookie".to_string()))?,
    );
    response.headers_mut().append(
        SET_COOKIE,
        HeaderValue::from_str(&vault_cookie)
            .map_err(|_| AppError::Internal("无法清理私密空间 Cookie".to_string()))?,
    );
    Ok(response)
}

async fn me(State(state): State<HttpState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let identity = authenticate_owner(&state, &headers).await?;
    if let Some(user) = identity.user {
        Ok(Json(json!({ "kind": "user", "user": user })))
    } else {
        Ok(Json(json!({
            "kind": "device",
            "device": identity.device
        })))
    }
}

async fn get_avatar(State(state): State<HttpState>, headers: HeaderMap) -> ApiResult<Response> {
    let user = authenticate_user(&state, &headers).await?;
    let avatar = state.service.user_avatar(&user.id).await?;
    let size = avatar.bytes.len();
    let mut response = Response::new(Body::from(avatar.bytes));
    let response_headers = response.headers_mut();
    response_headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_str(&avatar.mime_type)
            .map_err(|_| AppError::Internal("无法构造头像响应".to_string()))?,
    );
    response_headers.insert(
        CONTENT_LENGTH,
        HeaderValue::from_str(&size.to_string())
            .map_err(|_| AppError::Internal("无法构造头像响应".to_string()))?,
    );
    response_headers.insert(
        CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=300, must-revalidate"),
    );
    response_headers.insert(
        HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    Ok(response)
}

async fn upload_avatar(
    State(state): State<HttpState>,
    axum::Extension(site): axum::Extension<rdrive_application::SiteSettings>,
    headers: HeaderMap,
    multipart: Multipart,
) -> ApiResult<Json<Value>> {
    let user = authenticate_user(&state, &headers).await?;
    let bytes = read_avatar_multipart(multipart, site.max_avatar_bytes).await?;
    let user = state.service.update_avatar(&user.id, bytes).await?;
    Ok(Json(json!({ "user": user })))
}

async fn delete_avatar(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let user = authenticate_user(&state, &headers).await?;
    let user = state.service.delete_avatar(&user.id).await?;
    Ok(Json(json!({ "user": user })))
}

async fn read_avatar_multipart(mut multipart: Multipart, max_bytes: i64) -> ApiResult<Bytes> {
    let mut uploaded: Option<Vec<u8>> = None;
    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|error| AppError::BadRequest(format!("解析头像表单失败: {error}")))?
    {
        let field_name = field.name().unwrap_or_default().to_string();
        if field_name != "file" {
            continue;
        }
        if uploaded.is_some() {
            return Err(AppError::BadRequest("一次只能上传一个头像文件".to_string()).into());
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = field
            .chunk()
            .await
            .map_err(|error| AppError::BadRequest(format!("读取头像失败: {error}")))?
        {
            if bytes.len().saturating_add(chunk.len()) as i64 > max_bytes {
                return Err(AppError::PayloadTooLarge("头像文件超过大小限制".to_string()).into());
            }
            bytes.extend_from_slice(&chunk);
        }
        uploaded = Some(bytes);
    }
    let bytes = uploaded.ok_or_else(|| AppError::BadRequest("缺少 file 字段".to_string()))?;
    if bytes.is_empty() {
        return Err(AppError::BadRequest("头像文件不能为空".to_string()).into());
    }
    Ok(Bytes::from(bytes))
}

#[derive(Deserialize)]
struct NodeQuery {
    parent_id: Option<String>,
    kind: Option<String>,
    q: Option<String>,
    sort: Option<String>,
    order: Option<String>,
    limit: Option<i64>,
    cursor: Option<String>,
}

#[derive(Serialize)]
struct Items<T> {
    items: Vec<T>,
}

async fn list_nodes(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Query(query): Query<NodeQuery>,
) -> ApiResult<Json<Value>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let kind = match query.kind.as_deref() {
        Some(value) => Some(
            NodeKind::parse(value)
                .ok_or_else(|| AppError::BadRequest("无效的节点类型".to_string()))?,
        ),
        None => None,
    };
    if query.limit.is_some()
        || query.cursor.is_some()
        || query.sort.is_some()
        || query.order.is_some()
    {
        let descending = match query.order.as_deref().unwrap_or("asc") {
            "asc" => false,
            "desc" => true,
            _ => return Err(AppError::BadRequest("无效的排序方向".into()).into()),
        };
        let page = rdrive_application::DirectoryPage {
            after: query.cursor,
            sort: query.sort.unwrap_or_else(|| "name".into()),
            descending,
            limit: query.limit.unwrap_or(100),
        };
        return Ok(Json(json!(
            state
                .service
                .nodes_page(
                    &owner_id,
                    NodeSpace::Default,
                    query.parent_id.as_deref(),
                    kind,
                    query.q.as_deref(),
                    page
                )
                .await?
        )));
    }
    let items = state
        .service
        .list_nodes(
            &owner_id,
            NodeSpace::Default,
            query.parent_id.as_deref(),
            kind,
            query.q.as_deref(),
        )
        .await?;
    Ok(Json(json!({ "items":items })))
}

#[derive(Deserialize)]
struct FolderInput {
    parent_id: Option<String>,
    name: String,
}

async fn create_folder(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<FolderInput>,
) -> ApiResult<Json<Node>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    Ok(Json(
        state
            .service
            .create_folder(
                &owner_id,
                NodeSpace::Default,
                input.parent_id.as_deref(),
                &input.name,
            )
            .await?,
    ))
}

async fn create_node(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<FolderInput>,
) -> ApiResult<Json<Node>> {
    create_folder(State(state), headers, Json(input)).await
}

async fn get_node(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Node>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let node = state
        .service
        .get_node(&owner_id, NodeSpace::Default, &id)
        .await?;
    if node.in_trash {
        return Err(AppError::NotFound("文件或文件夹不存在".into()).into());
    }
    Ok(Json(node))
}

#[derive(Deserialize)]
struct UpdateNodeInput {
    name: Option<String>,
    #[serde(default, deserialize_with = "explicit_parent")]
    parent_id: Option<Option<String>>,
}

fn explicit_parent<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(input).map(Some)
}

async fn update_node(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(input): Json<UpdateNodeInput>,
) -> ApiResult<Json<Node>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    Ok(Json(
        state
            .service
            .update_node(
                &owner_id,
                NodeSpace::Default,
                &id,
                input.name.as_deref(),
                input.parent_id.as_ref().map(|id| id.as_deref()),
            )
            .await?,
    ))
}

async fn trash_node(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Items<Node>>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let items = state
        .service
        .trash_nodes(&owner_id, NodeSpace::Default, &[id])
        .await?;
    Ok(Json(Items { items }))
}

#[derive(Deserialize)]
struct IdsInput {
    ids: Vec<String>,
}

async fn batch_trash(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<IdsInput>,
) -> ApiResult<Json<Items<Node>>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let items = state
        .service
        .trash_nodes(&owner_id, NodeSpace::Default, &input.ids)
        .await?;
    Ok(Json(Items { items }))
}

async fn list_trash(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Items<Node>>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    Ok(Json(Items {
        items: state
            .service
            .list_trash(&owner_id, NodeSpace::Default)
            .await?,
    }))
}

#[derive(Deserialize)]
struct EventsQuery {
    after: Option<i64>,
}

async fn server_events(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Query(query): Query<EventsQuery>,
) -> ApiResult<Response> {
    let token = session_token(&headers)?;
    let user = state.service.authenticate_session(&token).await?;
    let last_event_id = headers
        .get("last-event-id")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<i64>().ok());
    let after = match last_event_id.or(query.after) {
        Some(after) => after.max(0),
        None => state.service.latest_event_seq(&user.id).await?,
    };
    let service = Arc::clone(&state.service);
    let owner_id = user.id;
    let stream = stream::unfold(
        (service, owner_id, token, after),
        |(service, owner_id, token, cursor)| async move {
            loop {
                let batch = service.events_after(&owner_id, cursor, 1).await;
                if !matches!(service.session_active(&owner_id, &token).await, Ok(true)) {
                    return None;
                }
                match batch {
                    Ok(events) => {
                        if let Some(event) = events.into_iter().next() {
                            let data =
                                serde_json::to_string(&event).unwrap_or_else(|_| "{}".to_string());
                            let sse = Event::default().id(event.seq.to_string()).data(data);
                            return Some((
                                Ok::<Event, Infallible>(sse),
                                (service, owner_id, token, event.seq),
                            ));
                        }
                    }
                    Err(error) => {
                        tracing::warn!(%error, "读取实时事件失败");
                    }
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        },
    );
    let mut response = Sse::new(stream)
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(15))
                .text("keep-alive"),
        )
        .into_response();
    response
        .headers_mut()
        .insert("x-accel-buffering", HeaderValue::from_static("no"));
    Ok(response)
}

async fn restore_trash(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<IdsInput>,
) -> ApiResult<Json<Items<Node>>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let items = state
        .service
        .restore_nodes(&owner_id, NodeSpace::Default, &input.ids)
        .await?;
    Ok(Json(Items { items }))
}

async fn purge_trash(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<IdsInput>,
) -> ApiResult<Json<Value>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let _ = state
        .service
        .purge_nodes(&owner_id, NodeSpace::Default, &input.ids)
        .await?;
    Ok(Json(json!({ "purged": input.ids.len() })))
}

async fn empty_trash(State(state): State<HttpState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let ids = state
        .service
        .list_trash(&owner_id, NodeSpace::Default)
        .await?
        .into_iter()
        .map(|node| node.id)
        .collect::<Vec<_>>();
    if !ids.is_empty() {
        let _ = state
            .service
            .purge_nodes(&owner_id, NodeSpace::Default, &ids)
            .await?;
    }
    Ok(Json(json!({ "purged": ids.len() })))
}

#[derive(Deserialize)]
struct UploadInput {
    parent_id: Option<String>,
    name: String,
    size_bytes: i64,
    mime_type: Option<String>,
    chunk_size: Option<i64>,
}

#[derive(Deserialize, Default)]
struct CompleteUploadQuery {
    #[serde(default)]
    policy: Option<UploadConflictPolicy>,
    expected_id: Option<String>,
    expected_version: Option<i64>,
}
impl CompleteUploadQuery {
    fn expected(&self) -> Result<Option<(&str, i64)>, AppError> {
        match (self.expected_id.as_deref(), self.expected_version) {
            (None, None) => Ok(None),
            (Some(id), Some(version)) if !id.is_empty() && version > 0 => Ok(Some((id, version))),
            _ => Err(AppError::BadRequest("需要同时提供目标 ID 和版本".into())),
        }
    }
}

async fn initialize_upload(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<UploadInput>,
) -> ApiResult<Json<rdrive_domain::UploadSession>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let upload = state
        .service
        .initialize_upload(
            &owner_id,
            NodeSpace::Default,
            NewUpload {
                parent_id: input.parent_id,
                name: input.name,
                size_bytes: input.size_bytes,
                mime_type: input.mime_type.unwrap_or_default(),
                chunk_size: input.chunk_size,
            },
        )
        .await?;
    Ok(Json(upload))
}

async fn get_upload(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<rdrive_domain::UploadSession>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    Ok(Json(
        state
            .service
            .upload_session(&owner_id, NodeSpace::Default, &id)
            .await?,
    ))
}

async fn upload_part(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path((id, part_no)): Path<(String, i64)>,
    body: Body,
) -> ApiResult<Json<rdrive_domain::UploadPart>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let stream: ChunkStream = Box::pin(
        body.into_data_stream()
            .map(|result| result.map_err(|error| std::io::Error::other(error.to_string()))),
    );
    Ok(Json(
        state
            .service
            .stage_part(&owner_id, NodeSpace::Default, &id, part_no, stream)
            .await?,
    ))
}

async fn check_upload(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<UploadCheck>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    Ok(Json(
        state
            .service
            .check_upload(&owner_id, NodeSpace::Default, &id)
            .await?,
    ))
}

async fn preflight_upload(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<UploadLookupInput>,
) -> ApiResult<Json<UploadCheck>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    Ok(Json(
        state
            .service
            .preflight_upload(&owner_id, NodeSpace::Default, input)
            .await?,
    ))
}

#[derive(Deserialize)]
struct UploadPlanInput {
    parent_id: Option<String>,
    name: String,
    size_bytes: i64,
    mime_type: Option<String>,
    checksum_sha256: String,
    chunk_size: Option<i64>,
}

async fn upload_plan(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<UploadPlanInput>,
) -> ApiResult<Json<Value>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let mime_type = input
        .mime_type
        .clone()
        .unwrap_or_else(|| "application/octet-stream".to_string());
    let check = state
        .service
        .preflight_upload(
            &owner_id,
            NodeSpace::Default,
            UploadLookupInput {
                parent_id: input.parent_id.clone(),
                name: input.name.clone(),
                size_bytes: input.size_bytes,
                mime_type: Some(mime_type.clone()),
                checksum_sha256: input.checksum_sha256,
            },
        )
        .await?;
    if check.content_duplicate.is_some() {
        return Ok(Json(json!({
            "mode": "reuse",
            "check": check
        })));
    }
    let session = state
        .service
        .initialize_upload(
            &owner_id,
            NodeSpace::Default,
            NewUpload {
                parent_id: input.parent_id,
                name: input.name,
                size_bytes: input.size_bytes,
                mime_type,
                chunk_size: input.chunk_size,
            },
        )
        .await?;
    Ok(Json(json!({
        "mode": "upload",
        "check": check,
        "upload_session": session
    })))
}

async fn instant_upload(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Query(query): Query<CompleteUploadQuery>,
    Json(input): Json<UploadLookupInput>,
) -> ApiResult<Json<UploadFinalizeResult>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let result = state
        .service
        .instant_upload_checked(
            &owner_id,
            NodeSpace::Default,
            input,
            query.policy.unwrap_or_default(),
            query.expected()?,
        )
        .await?;
    let service = Arc::clone(&state.service);
    tokio::spawn(async move {
        if let Err(error) = service.process_pending_media(8).await {
            tracing::warn!(%error, "触发媒体预处理失败");
        }
    });
    Ok(Json(result))
}

async fn complete_upload(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<CompleteUploadQuery>,
) -> ApiResult<Json<UploadFinalizeResult>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let result = state
        .service
        .complete_upload_checked(
            &owner_id,
            NodeSpace::Default,
            &id,
            query.policy.unwrap_or_default(),
            query.expected()?,
        )
        .await?;
    let service = Arc::clone(&state.service);
    tokio::spawn(async move {
        if let Err(error) = service.process_pending_media(8).await {
            tracing::warn!(%error, "触发媒体预处理失败");
        }
    });
    Ok(Json(result))
}

async fn cancel_upload(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    state
        .service
        .cancel_upload(&owner_id, NodeSpace::Default, &id)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn node_content(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let range = parse_range(headers.get(RANGE))?;
    let opened = state
        .service
        .open_file(&owner_id, NodeSpace::Default, &id, range)
        .await?;
    Ok(file_response(opened, true))
}

async fn node_metadata(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<MediaMetadataView>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    Ok(Json(
        state.service.get_media_metadata(&owner_id, &id).await?,
    ))
}

async fn node_derivative(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path((id, profile)): Path<(String, String)>,
) -> ApiResult<Response> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let range = parse_range(headers.get(RANGE))?;
    let opened = state
        .service
        .open_derivative(&owner_id, NodeSpace::Default, &id, &profile, range)
        .await?;
    Ok(file_response(opened, false))
}

async fn create_link(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<CreateLink>,
) -> ApiResult<Json<AccessLinkView>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    Ok(Json(
        state.service.create_link(&owner_id, input).await?.into(),
    ))
}

async fn list_links(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Items<AccessLinkView>>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let items = state
        .service
        .list_links(&owner_id)
        .await?
        .into_iter()
        .map(AccessLinkView::from)
        .collect();
    Ok(Json(Items { items }))
}

async fn revoke_link(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    state.service.revoke_link(&owner_id, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct UpdateLinkPasswordInput {
    password: Option<String>,
}

async fn update_link_password(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(input): Json<UpdateLinkPasswordInput>,
) -> ApiResult<Json<AccessLinkView>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let link = state
        .service
        .update_link_password(&owner_id, &id, input.password)
        .await?;
    Ok(Json(link.into()))
}

async fn public_link_info(
    State(state): State<HttpState>,
    Path(token): Path<String>,
) -> ApiResult<Json<rdrive_application::PublicLinkView>> {
    Ok(Json(state.service.public_link_info(&token).await?))
}

#[derive(Deserialize)]
struct UnlockInput {
    password: String,
}

async fn public_unlock(
    State(state): State<HttpState>,
    Path(token): Path<String>,
    Json(input): Json<UnlockInput>,
) -> ApiResult<Response> {
    let grant = state.service.unlock_link(&token, &input.password).await?;
    let max_age = (grant.expires_at - Utc::now()).num_seconds().max(0);
    let cookie_name = grant_cookie_name(&token);
    let cookie = build_cookie(
        &cookie_name,
        &grant.token,
        &format!("/api/v1/public/links/{token}"),
        max_age,
        state.cookie_secure,
    );
    let mut response = Json(json!({
        "grant": grant.token,
        "expires_at": grant.expires_at
    }))
    .into_response();
    response.headers_mut().insert(
        SET_COOKIE,
        HeaderValue::from_str(&cookie)
            .map_err(|_| AppError::Internal("无法生成分享访问 Cookie".to_string()))?,
    );
    Ok(response)
}

async fn public_content(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(token): Path<String>,
) -> ApiResult<Response> {
    let grant = headers
        .get("x-rdrive-grant")
        .and_then(|value| value.to_str().ok())
        .map(ToOwned::to_owned)
        .or_else(|| cookie_value(&headers, &grant_cookie_name(&token)));
    let range = parse_range(headers.get(RANGE))?;
    let opened = state
        .service
        .open_public_file(&token, grant.as_deref(), range)
        .await?;
    Ok(file_response(opened, true))
}

async fn media_references(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(asset): Path<String>,
) -> ApiResult<Json<rdrive_application::AssetReferences>> {
    let owner = authenticate_owner(&state, &headers).await?;
    Ok(Json(
        state
            .service
            .asset_references(&owner.owner_id, &asset)
            .await?,
    ))
}
#[derive(Deserialize)]
struct AssetBatch {
    items: Vec<rdrive_application::AssetTrash>,
}
async fn trash_assets(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<AssetBatch>,
) -> ApiResult<Json<Value>> {
    let owner = authenticate_owner(&state, &headers).await?;
    if input.items.is_empty() || input.items.len() > 200 {
        return Err(AppError::BadRequest("每批允许 1 至 200 项".into()).into());
    }
    let mut results = Vec::new();
    for item in input.items {
        match state.service.trash_asset(&owner.owner_id,&item).await{
            Ok(nodes)=>results.push(json!({"asset_id":item.asset_id,"status":"applied","nodes":nodes})),
            Err(error)=>results.push(json!({"asset_id":item.asset_id,"status":"rejected","code":error.code(),"message":error.to_string()})),
        }
    }
    Ok(Json(json!({"results":results})))
}
async fn change_member(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path((collection, asset)): Path<(String, String)>,
    method: axum::http::Method,
) -> ApiResult<StatusCode> {
    let owner = authenticate_owner(&state, &headers).await?;
    state
        .service
        .collection_asset(
            &owner.owner_id,
            &collection,
            &asset,
            method == axum::http::Method::PUT,
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct TimelineQuery {
    kind: Option<String>,
    tz: Option<String>,
    month: Option<String>,
}

async fn media_timeline(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Query(query): Query<TimelineQuery>,
) -> ApiResult<Json<Value>> {
    let owner = authenticate_owner(&state, &headers).await?;
    let kind = query.kind.as_deref().unwrap_or("photo");
    let timezone = query.tz.as_deref().unwrap_or("UTC");
    let items = state
        .service
        .media_timeline(&owner.owner_id, kind, timezone, query.month.as_deref())
        .await?;
    Ok(Json(json!({"items":items, "tz":timezone, "kind":kind})))
}

async fn list_media(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Query(query): Query<MediaQuery>,
) -> ApiResult<Json<Value>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let has_filter = query
        .q
        .as_deref()
        .is_some_and(|value| !value.trim().is_empty())
        || query.from.is_some()
        || query.to.is_some()
        || query.has_location.unwrap_or(false);
    if query.limit.is_some() || has_filter || query.cursor.is_some() {
        let cursor = query.cursor.as_deref();
        let keyset = cursor.is_none_or(|key| key.starts_with("v1."));
        let offset = if keyset {
            0
        } else {
            cursor
                .and_then(|key| key.parse::<i64>().ok())
                .filter(|v| *v >= 0)
                .ok_or_else(|| AppError::BadRequest("无效的媒体游标".into()))?
        };
        let filter = MediaSearchFilter {
            asset_kind: query
                .kind
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned),
            query: query
                .q
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned),
            from: parse_media_time(query.from.as_deref(), "from")?,
            to: parse_media_time(query.to.as_deref(), "to")?,
            has_location: query.has_location.unwrap_or(false),
        };
        let page = state
            .service
            .media_cursor_page(
                &owner_id,
                &filter,
                offset,
                cursor.filter(|_| keyset),
                query.limit.unwrap_or(200),
                keyset,
            )
            .await?;
        Ok(Json(json!(page)))
    } else {
        let items = state
            .service
            .list_media(&owner_id, query.kind.as_deref())
            .await?;
        Ok(Json(json!({ "items": items })))
    }
}

#[derive(Deserialize)]
struct MediaQuery {
    kind: Option<String>,
    limit: Option<i64>,
    cursor: Option<String>,
    q: Option<String>,
    from: Option<String>,
    to: Option<String>,
    has_location: Option<bool>,
}

fn parse_media_time(raw: Option<&str>, field: &str) -> Result<Option<DateTime<Utc>>, AppError> {
    let Some(value) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    DateTime::parse_from_rfc3339(value)
        .map(|value| Some(value.with_timezone(&Utc)))
        .map_err(|_| AppError::BadRequest(format!("无效的 {field} 时间参数")))
}

#[derive(Deserialize)]
struct MediaMapQuery {
    bbox: Option<String>,
    zoom: Option<u8>,
}

async fn media_map(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Query(query): Query<MediaMapQuery>,
) -> ApiResult<Json<Value>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let bbox = match query.bbox.as_deref().map(str::trim) {
        Some(raw) if !raw.is_empty() => {
            let values = raw
                .split(',')
                .map(|part| part.trim().parse::<f64>())
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| AppError::BadRequest("无效的 bbox 参数".to_string()))?;
            if values.len() != 4
                || values.iter().any(|value| !value.is_finite())
                || values[0] > values[2]
                || values[1] > values[3]
            {
                return Err(AppError::BadRequest("无效的 bbox 参数".to_string()).into());
            }
            Some((values[0], values[1], values[2], values[3]))
        }
        _ => None,
    };
    let clusters = state
        .service
        .media_map_clusters(&owner_id, query.zoom.unwrap_or(3), bbox)
        .await?;
    Ok(Json(json!({ "clusters": clusters })))
}

async fn media_stacks(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let stacks = state.service.media_stacks(&owner_id).await?;
    Ok(Json(json!({ "items": stacks })))
}

async fn media_memories(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let items = state.service.media_memories(&owner_id).await?;
    Ok(Json(json!({ "items": items })))
}

async fn media_duplicates(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let items = state.service.media_duplicates(&owner_id).await?;
    Ok(Json(json!({ "items": items })))
}

#[derive(Deserialize)]
struct ReconcileMediaInput {
    node_ids: Vec<String>,
}

async fn reconcile_media(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<ReconcileMediaInput>,
) -> ApiResult<Json<Value>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let (active_ids, missing_ids) = state
        .service
        .reconcile_media(&owner_id, &input.node_ids)
        .await?;
    Ok(Json(json!({
        "active_ids": active_ids,
        "missing_ids": missing_ids
    })))
}

#[derive(Deserialize)]
struct LivePhotoGroupInput {
    image_node_id: String,
    motion_node_id: String,
}

async fn finalize_live_photo(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<LivePhotoGroupInput>,
) -> ApiResult<StatusCode> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    state
        .service
        .finalize_live_photo_group(&owner_id, &input.image_node_id, &input.motion_node_id)
        .await?;
    let service = Arc::clone(&state.service);
    tokio::spawn(async move {
        if let Err(error) = service.process_pending_media(8).await {
            tracing::warn!(%error, "触发实况照片媒体处理失败");
        }
    });
    Ok(StatusCode::NO_CONTENT)
}

async fn list_collections(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Items<Collection>>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    Ok(Json(Items {
        items: state.service.list_collections(&owner_id).await?,
    }))
}

async fn create_collection(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<CollectionInput>,
) -> ApiResult<Json<Collection>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    Ok(Json(
        state.service.create_collection(&owner_id, input).await?,
    ))
}

#[derive(Deserialize)]
struct NodeIdInput {
    node_id: String,
}

async fn add_collection_item(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(input): Json<NodeIdInput>,
) -> ApiResult<StatusCode> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    state
        .service
        .add_collection_item(&owner_id, &id, &input.node_id)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_collection_item(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path((id, node_id)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    state
        .service
        .remove_collection_item(&owner_id, &id, &node_id)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_collection_items(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Items<MediaAsset>>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    Ok(Json(Items {
        items: state.service.list_collection_items(&owner_id, &id).await?,
    }))
}

async fn list_documents(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Items<Node>>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    Ok(Json(Items {
        items: state.service.list_snippets(&owner_id).await?,
    }))
}

async fn create_document(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<DocumentInput>,
) -> ApiResult<Response> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    document_response(state.service.create_document(&owner_id, input).await?)
}

async fn get_document(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let document = state.service.get_document(&owner_id, &id).await?;
    document_response(document)
}

#[derive(Deserialize)]
struct DocumentSaveInput {
    content: String,
}

async fn save_document(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(input): Json<DocumentSaveInput>,
) -> ApiResult<Response> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let expected = headers.get(IF_MATCH).and_then(|value| value.to_str().ok());
    let document = state
        .service
        .save_document(&owner_id, &id, &input.content, expected)
        .await?;
    document_response(document)
}

fn document_response(document: Document) -> ApiResult<Response> {
    let etag = format!("\"{}\"", document.etag);
    let mut response = Json(document).into_response();
    response.headers_mut().insert(
        "etag",
        HeaderValue::from_str(&etag)
            .map_err(|_| AppError::Internal("无法生成 ETag".to_string()))?,
    );
    Ok(response)
}

async fn create_pairing_code(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let owner_id = authenticate_user(&state, &headers).await?.id;
    let (code, expires_at) = state.service.create_pairing_code(&owner_id).await?;
    Ok(Json(json!({ "code": code, "expires_at": expires_at })))
}

async fn pair_device(
    State(state): State<HttpState>,
    Json(input): Json<PairDeviceInput>,
) -> ApiResult<Json<DeviceSession>> {
    Ok(Json(state.service.pair_device(input).await?))
}

#[derive(Deserialize)]
struct RegisterDeviceInput {
    name: String,
    platform: String,
    app_version: String,
}

async fn register_device(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<RegisterDeviceInput>,
) -> ApiResult<Json<DeviceSession>> {
    let owner_id = authenticate_user(&state, &headers).await?.id;
    Ok(Json(
        state
            .service
            .register_device(&owner_id, input.name, input.platform, input.app_version)
            .await?,
    ))
}

async fn list_devices(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Items<Device>>> {
    let owner_id = authenticate_user(&state, &headers).await?.id;
    Ok(Json(Items {
        items: state.service.list_devices(&owner_id).await?,
    }))
}

async fn revoke_device(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let owner_id = authenticate_user(&state, &headers).await?.id;
    state.service.revoke_device(&owner_id, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct BootstrapQuery {
    protocol: Option<u8>,
    snapshot_id: Option<String>,
    cursor: Option<String>,
    limit: Option<i64>,
}

async fn sync_bootstrap(
    State(state): State<HttpState>,
    Query(query): Query<BootstrapQuery>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let device = authenticate_device(&state, &headers).await?;
    let v2 = SyncProtocol {
        protocol: query.protocol,
    }
    .v2()?;
    if v2 {
        let page = state
            .service
            .sync_bootstrap_page(
                &device,
                query.snapshot_id.as_deref(),
                query.cursor.as_deref(),
                query.limit.unwrap_or(200),
            )
            .await?;
        return Ok(Json(json!(page)));
    }
    Ok(Json(json!(state.service.sync_bootstrap(&device).await?)))
}

#[derive(Deserialize)]
struct DeviceAssetsInput {
    assets: Vec<rdrive_application::DeviceAssetInput>,
}

async fn reconcile_device_assets(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<DeviceAssetsInput>,
) -> ApiResult<Json<Value>> {
    let device = authenticate_device(&state, &headers).await?;
    let results = state
        .service
        .reconcile_device_assets(&device, &input.assets)
        .await?;
    Ok(Json(json!({ "results": results })))
}

#[derive(Deserialize)]
struct DeltaQuery {
    after: i64,
    limit: Option<i64>,
}

async fn sync_delta(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Query(query): Query<DeltaQuery>,
) -> ApiResult<Json<rdrive_application::SyncDelta>> {
    let device = authenticate_device(&state, &headers).await?;
    Ok(Json(
        state
            .service
            .sync_delta(&device, query.after, query.limit.unwrap_or(200))
            .await?,
    ))
}

#[derive(Deserialize)]
struct SyncProtocol {
    protocol: Option<u8>,
}
impl SyncProtocol {
    fn v2(&self) -> Result<bool, AppError> {
        match self.protocol.unwrap_or(1) {
            1 => Ok(false),
            2 => Ok(true),
            _ => Err(AppError::BadRequest("不支持的同步协议".into())),
        }
    }
}

#[derive(Deserialize)]
struct MutationsInput {
    mutations: Vec<SyncMutation>,
}

async fn sync_mutations(
    State(state): State<HttpState>,
    Query(protocol): Query<SyncProtocol>,
    headers: HeaderMap,
    Json(input): Json<MutationsInput>,
) -> ApiResult<Json<Value>> {
    let device = authenticate_device(&state, &headers).await?;
    if protocol.v2()? {
        let results = state
            .service
            .sync_results(&device, &input.mutations, true)
            .await?;
        let output = results
            .into_iter()
            .zip(&input.mutations)
            .map(|((result, replayed), input)| {
                let mut item = json!(result);
                item["mutation_id"] = json!(input.mutation_id);
                item["replayed"] = json!(replayed);
                item
            })
            .collect::<Vec<_>>();
        return Ok(Json(json!({"results":output})));
    }
    let results = state
        .service
        .apply_sync_mutations(&device, &input.mutations)
        .await?;
    Ok(Json(json!({ "results": results })))
}

async fn create_sync_profile(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<SyncProfileInput>,
) -> ApiResult<Json<rdrive_domain::SyncProfile>> {
    let device = authenticate_device(&state, &headers).await?;
    Ok(Json(
        state.service.create_sync_profile(&device, input).await?,
    ))
}

async fn list_sync_profiles(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Items<rdrive_domain::SyncProfile>>> {
    let device = authenticate_device(&state, &headers).await?;
    Ok(Json(Items {
        items: state.service.list_sync_profiles(&device).await?,
    }))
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
        .setup_vault(&owner_id, &input.password)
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
        .unlock_vault(&owner_id, &input.password)
        .await?;
    vault_grant_response(&state, grant)
}

async fn vault_lock(State(state): State<HttpState>, headers: HeaderMap) -> ApiResult<Response> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    state.service.lock_vault(&owner_id).await?;
    let cookie = build_cookie(VAULT_COOKIE, "", VAULT_PATH, 0, state.cookie_secure);
    let mut response = StatusCode::NO_CONTENT.into_response();
    response.headers_mut().insert(
        SET_COOKIE,
        HeaderValue::from_str(&cookie)
            .map_err(|_| AppError::Internal("无法清理私密空间 Cookie".to_string()))?,
    );
    Ok(response)
}

async fn vault_list_nodes(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Query(query): Query<NodeQuery>,
) -> ApiResult<Json<Value>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    require_vault(&state, &headers, &owner_id).await?;
    let kind = match query.kind.as_deref() {
        Some(value) => Some(
            NodeKind::parse(value)
                .ok_or_else(|| AppError::BadRequest("无效的节点类型".to_string()))?,
        ),
        None => None,
    };
    if query.limit.is_some()
        || query.cursor.is_some()
        || query.sort.is_some()
        || query.order.is_some()
    {
        let descending = match query.order.as_deref().unwrap_or("asc") {
            "asc" => false,
            "desc" => true,
            _ => return Err(AppError::BadRequest("无效的排序方向".into()).into()),
        };
        let page = rdrive_application::DirectoryPage {
            after: query.cursor,
            sort: query.sort.unwrap_or_else(|| "name".into()),
            descending,
            limit: query.limit.unwrap_or(100),
        };
        return Ok(Json(json!(
            state
                .service
                .nodes_page(
                    &owner_id,
                    NodeSpace::Private,
                    query.parent_id.as_deref(),
                    kind,
                    query.q.as_deref(),
                    page
                )
                .await?
        )));
    }
    let items = state
        .service
        .list_nodes(
            &owner_id,
            NodeSpace::Private,
            query.parent_id.as_deref(),
            kind,
            query.q.as_deref(),
        )
        .await?;
    Ok(Json(json!({ "items":items })))
}

async fn vault_create_folder(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<FolderInput>,
) -> ApiResult<Json<Node>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    require_vault(&state, &headers, &owner_id).await?;
    Ok(Json(
        state
            .service
            .create_folder(
                &owner_id,
                NodeSpace::Private,
                input.parent_id.as_deref(),
                &input.name,
            )
            .await?,
    ))
}

async fn vault_update_node(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(input): Json<UpdateNodeInput>,
) -> ApiResult<Json<Node>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    require_vault(&state, &headers, &owner_id).await?;
    Ok(Json(
        state
            .service
            .update_node(
                &owner_id,
                NodeSpace::Private,
                &id,
                input.name.as_deref(),
                input.parent_id.as_ref().map(|id| id.as_deref()),
            )
            .await?,
    ))
}

async fn vault_trash_node(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Items<Node>>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    require_vault(&state, &headers, &owner_id).await?;
    let items = state
        .service
        .trash_nodes(&owner_id, NodeSpace::Private, &[id])
        .await?;
    Ok(Json(Items { items }))
}

async fn vault_batch_trash(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<IdsInput>,
) -> ApiResult<Json<Items<Node>>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    require_vault(&state, &headers, &owner_id).await?;
    let items = state
        .service
        .trash_nodes(&owner_id, NodeSpace::Private, &input.ids)
        .await?;
    Ok(Json(Items { items }))
}

async fn vault_node_content(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    require_vault(&state, &headers, &owner_id).await?;
    let range = parse_range(headers.get(RANGE))?;
    let opened = state
        .service
        .open_file(&owner_id, NodeSpace::Private, &id, range)
        .await?;
    Ok(file_response(opened, true))
}

async fn vault_list_trash(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Items<Node>>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    require_vault(&state, &headers, &owner_id).await?;
    Ok(Json(Items {
        items: state
            .service
            .list_trash(&owner_id, NodeSpace::Private)
            .await?,
    }))
}

async fn vault_restore_trash(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<IdsInput>,
) -> ApiResult<Json<Items<Node>>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    require_vault(&state, &headers, &owner_id).await?;
    let items = state
        .service
        .restore_nodes(&owner_id, NodeSpace::Private, &input.ids)
        .await?;
    Ok(Json(Items { items }))
}

async fn vault_purge_trash(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<IdsInput>,
) -> ApiResult<Json<Value>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    require_vault(&state, &headers, &owner_id).await?;
    let _ = state
        .service
        .purge_nodes(&owner_id, NodeSpace::Private, &input.ids)
        .await?;
    Ok(Json(json!({ "purged": input.ids.len() })))
}

async fn vault_empty_trash(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    require_vault(&state, &headers, &owner_id).await?;
    let ids = state
        .service
        .list_trash(&owner_id, NodeSpace::Private)
        .await?
        .into_iter()
        .map(|node| node.id)
        .collect::<Vec<_>>();
    if !ids.is_empty() {
        let _ = state
            .service
            .purge_nodes(&owner_id, NodeSpace::Private, &ids)
            .await?;
    }
    Ok(Json(json!({ "purged": ids.len() })))
}

async fn vault_initialize_upload(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<UploadInput>,
) -> ApiResult<Json<rdrive_domain::UploadSession>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    require_vault(&state, &headers, &owner_id).await?;
    let upload = state
        .service
        .initialize_upload(
            &owner_id,
            NodeSpace::Private,
            NewUpload {
                parent_id: input.parent_id,
                name: input.name,
                size_bytes: input.size_bytes,
                mime_type: input.mime_type.unwrap_or_default(),
                chunk_size: input.chunk_size,
            },
        )
        .await?;
    Ok(Json(upload))
}

async fn vault_get_upload(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<rdrive_domain::UploadSession>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    require_vault(&state, &headers, &owner_id).await?;
    Ok(Json(
        state
            .service
            .upload_session(&owner_id, NodeSpace::Private, &id)
            .await?,
    ))
}

async fn vault_upload_part(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path((id, part_no)): Path<(String, i64)>,
    body: Body,
) -> ApiResult<Json<rdrive_domain::UploadPart>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    require_vault(&state, &headers, &owner_id).await?;
    let stream: ChunkStream = Box::pin(
        body.into_data_stream()
            .map(|result| result.map_err(|error| std::io::Error::other(error.to_string()))),
    );
    Ok(Json(
        state
            .service
            .stage_part(&owner_id, NodeSpace::Private, &id, part_no, stream)
            .await?,
    ))
}

async fn vault_check_upload(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<UploadCheck>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    require_vault(&state, &headers, &owner_id).await?;
    Ok(Json(
        state
            .service
            .check_upload(&owner_id, NodeSpace::Private, &id)
            .await?,
    ))
}

async fn vault_preflight_upload(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<UploadLookupInput>,
) -> ApiResult<Json<UploadCheck>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    require_vault(&state, &headers, &owner_id).await?;
    Ok(Json(
        state
            .service
            .preflight_upload(&owner_id, NodeSpace::Private, input)
            .await?,
    ))
}

async fn vault_instant_upload(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Query(query): Query<CompleteUploadQuery>,
    Json(input): Json<UploadLookupInput>,
) -> ApiResult<Json<UploadFinalizeResult>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    require_vault(&state, &headers, &owner_id).await?;
    Ok(Json(
        state
            .service
            .instant_upload_checked(
                &owner_id,
                NodeSpace::Private,
                input,
                query.policy.unwrap_or_default(),
                query.expected()?,
            )
            .await?,
    ))
}

async fn vault_complete_upload(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<CompleteUploadQuery>,
) -> ApiResult<Json<UploadFinalizeResult>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    require_vault(&state, &headers, &owner_id).await?;
    Ok(Json(
        state
            .service
            .complete_upload_checked(
                &owner_id,
                NodeSpace::Private,
                &id,
                query.policy.unwrap_or_default(),
                query.expected()?,
            )
            .await?,
    ))
}

async fn vault_cancel_upload(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    require_vault(&state, &headers, &owner_id).await?;
    state
        .service
        .cancel_upload(&owner_id, NodeSpace::Private, &id)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn run_cleanup(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<rdrive_application::CleanupReport>> {
    let _ = authenticate_user(&state, &headers).await?;
    Ok(Json(state.service.cleanup().await?))
}

#[derive(Deserialize)]
struct JobsQuery {
    state: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
}

async fn list_jobs(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Query(query): Query<JobsQuery>,
) -> ApiResult<Json<Vec<rdrive_application::JobRecord>>> {
    authenticate_user(&state, &headers).await?;
    Ok(Json(
        state
            .service
            .list_jobs(
                query.state.as_deref(),
                query.limit.unwrap_or(50),
                query.offset.unwrap_or(0),
            )
            .await?,
    ))
}

async fn retry_job(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    authenticate_user(&state, &headers).await?;
    if !state.service.retry_job(&id).await? {
        return Err(AppError::NotFound("任务不存在或当前状态不可重试".to_string()).into());
    }
    Ok(Json(json!({ "ok": true })))
}

async fn get_storage_settings(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<StorageSettingsView>> {
    let _ = authenticate_user(&state, &headers).await?;
    Ok(Json(state.service.storage_settings().await?))
}

async fn update_storage_settings(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<StorageSettingsUpdate>,
) -> ApiResult<Json<StorageSettingsView>> {
    let _ = authenticate_user(&state, &headers).await?;
    Ok(Json(state.service.update_storage_settings(input).await?))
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
    let mut response = Response::builder()
        .status(status)
        .header(CONTENT_TYPE, content_type)
        .header(CONTENT_LENGTH, opened.range_len.to_string())
        .header(ACCEPT_RANGES, "bytes")
        .header(CACHE_CONTROL, "private, no-store")
        .header("etag", format!("\"{}\"", opened.node.id));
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
