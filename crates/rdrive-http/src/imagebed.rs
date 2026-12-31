use axum::{
    Json,
    body::Body,
    extract::{Multipart, Path, State},
    http::{
        HeaderMap, HeaderName, HeaderValue, StatusCode,
        header::{
            ACCEPT_RANGES, CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_RANGE,
            CONTENT_TYPE, ETAG, HOST, IF_NONE_MATCH, ORIGIN, RANGE,
        },
    },
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Utc};
use rdrive_application::{
    ImagebedCompressionUpdate, ImagebedImageView, ImagebedSettingsUpdate, ImagebedSettingsView,
    ImagebedUploadInput, ImagebedUploadView, IssuedImagebedAuthorization,
    ResetImagebedAuthorization,
};
use rdrive_domain::AppError;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio_util::io::ReaderStream;

use super::{ApiResult, HttpState, authenticate_user, bearer_token, parse_range};

const IMMUTABLE_CACHE: &str = "public, max-age=31536000, immutable";
const INLINE: &str = "inline";

#[derive(Serialize)]
pub(super) struct ImagebedUploadResponse {
    id: String,
    name: String,
    content_type: String,
    size_bytes: i64,
    width: Option<i64>,
    height: Option<i64>,
    slug: String,
    extension: String,
    url: String,
    markdown: String,
    expires_at: Option<DateTime<Utc>>,
    deduplicated: bool,
}

struct StagedFile {
    name: String,
    mime_type: String,
    extension: String,
    size_bytes: i64,
    checksum_sha256: String,
    path: std::path::PathBuf,
}

struct StagedUpload {
    _temp: tempfile::TempDir,
    files: Vec<StagedFile>,
    expires_at: Option<DateTime<Utc>>,
}

pub(super) async fn get_imagebed_settings(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<ImagebedSettingsView>> {
    let user = authenticate_user(&state, &headers).await?;
    Ok(Json(state.service.imagebed_settings(&user.id).await?))
}

pub(super) async fn update_imagebed_settings(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<ImagebedSettingsUpdate>,
) -> ApiResult<Json<ImagebedSettingsView>> {
    let user = authenticate_user(&state, &headers).await?;
    Ok(Json(
        state
            .service
            .update_imagebed_settings(&user.id, input)
            .await?,
    ))
}

pub(super) async fn update_imagebed_overrides(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<rdrive_application::ImagebedOverrides>,
) -> ApiResult<Json<ImagebedSettingsView>> {
    let user = authenticate_user(&state, &headers).await?;
    Ok(Json(
        state
            .service
            .update_imagebed_overrides(&user.id, input)
            .await?,
    ))
}

pub(super) async fn update_imagebed_compression(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<ImagebedCompressionUpdate>,
) -> ApiResult<Json<ImagebedSettingsView>> {
    let user = authenticate_user(&state, &headers).await?;
    Ok(Json(
        state
            .service
            .update_imagebed_compression(&user.id, input)
            .await?,
    ))
}

pub(super) async fn reset_imagebed_authorization(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<ResetImagebedAuthorization>,
) -> ApiResult<Json<IssuedImagebedAuthorization>> {
    let user = authenticate_user(&state, &headers).await?;
    Ok(Json(
        state
            .service
            .reset_imagebed_authorization(&user.id, input)
            .await?,
    ))
}

pub(super) async fn imagebed_upload(
    State(state): State<HttpState>,
    axum::Extension(site): axum::Extension<rdrive_application::SiteSettings>,
    headers: HeaderMap,
    multipart: Multipart,
) -> ApiResult<(StatusCode, Json<ImagebedUploadResponse>)> {
    let owner_id = authenticate_imagebed(&state, &headers).await?;
    upload_from_multipart(&state, &site, &headers, &owner_id, multipart).await
}

async fn upload_from_multipart(
    state: &HttpState,
    site: &rdrive_application::SiteSettings,
    headers: &HeaderMap,
    owner_id: &str,
    multipart: Multipart,
) -> ApiResult<(StatusCode, Json<ImagebedUploadResponse>)> {
    let idempotency_key = idempotency_key(headers)?;
    let staged = parse_upload(multipart, &["file"], site.max_imagebed_bytes).await?;
    if staged.files.len() != 1 {
        return Err(AppError::BadRequest("一次只能上传一张图片".to_string()).into());
    }
    let expires_at = staged.expires_at;
    let file = staged
        .files
        .into_iter()
        .next()
        .ok_or_else(|| AppError::BadRequest("缺少 file 字段".to_string()))?;
    let uploaded = state
        .service
        .upload_imagebed(
            owner_id,
            ImagebedUploadInput {
                name: file.name,
                mime_type: file.mime_type,
                extension: file.extension,
                size_bytes: file.size_bytes,
                checksum_sha256: Some(file.checksum_sha256),
                source_path: file.path,
                expires_at,
            },
            idempotency_key.as_deref(),
        )
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(image_response(site, headers, uploaded)),
    ))
}

pub(super) async fn picgo_upload(
    State(state): State<HttpState>,
    axum::Extension(site): axum::Extension<rdrive_application::SiteSettings>,
    headers: HeaderMap,
    multipart: Multipart,
) -> ApiResult<Response> {
    if headers.contains_key(ORIGIN) {
        return Err(AppError::Forbidden("PicGo 兼容入口不接受浏览器跨域请求".to_string()).into());
    }
    let owner_id = authenticate_imagebed(&state, &headers).await?;
    let idempotency_key = idempotency_key(&headers)?;
    let staged = parse_upload(multipart, &["files", "file"], site.max_imagebed_bytes).await?;
    let base = public_base_url(&site, &headers);
    let mut urls = Vec::new();
    let mut items = Vec::new();
    let mut last_error: Option<AppError> = None;
    for (index, file) in staged.files.into_iter().enumerate() {
        let original_name = file.name.clone();
        let file_idempotency_key = idempotency_key.as_ref().map(|key| format!("{key}:{index}"));
        let result = state
            .service
            .upload_imagebed(
                &owner_id,
                ImagebedUploadInput {
                    name: file.name,
                    mime_type: file.mime_type,
                    extension: file.extension,
                    size_bytes: file.size_bytes,
                    checksum_sha256: Some(file.checksum_sha256),
                    source_path: file.path,
                    expires_at: None,
                },
                file_idempotency_key.as_deref(),
            )
            .await;
        match result {
            Ok(uploaded) => {
                let url = image_url(&base, &uploaded);
                urls.push(url.clone());
                items.push(json!({
                    "imgUrl": url,
                    "fileName": uploaded.name,
                    "type": "rdrive",
                    "contentType": uploaded.content_type,
                    "size": uploaded.size_bytes,
                    "width": uploaded.width,
                    "height": uploaded.height,
                    "extname": format!(".{}", uploaded.extension)
                }));
            }
            Err(error) => {
                items.push(json!({
                    "fileName": original_name,
                    "error": error.to_string()
                }));
                last_error = Some(error);
            }
        }
    }
    let success = !urls.is_empty();
    let status = if success {
        StatusCode::OK
    } else {
        error_status(
            last_error
                .as_ref()
                .unwrap_or(&AppError::Internal("上传失败".to_string())),
        )
    };
    let message = last_error.map(|error| error.to_string());
    Ok((
        status,
        Json(json!({
            "success": success,
            "result": urls,
            "items": items,
            "message": message
        })),
    )
        .into_response())
}

pub(super) async fn picgo_heartbeat(State(state): State<HttpState>) -> ApiResult<Json<Value>> {
    if !state.service.imagebed_enabled().await? {
        return Err(AppError::Forbidden("图床功能未开启".to_string()).into());
    }
    Ok(Json(json!({ "success": true, "result": "alive" })))
}

pub(super) async fn list_images(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let user = authenticate_user(&state, &headers).await?;
    let items = state.service.list_imagebed_images(&user.id).await?;
    let base = public_base_url(&state.service.site_settings().await?, &headers);
    Ok(Json(json!({
        "items": items
            .into_iter()
            .map(|image| image_view_response(&base, image))
            .collect::<Vec<_>>()
    })))
}

pub(super) async fn browser_upload(
    State(state): State<HttpState>,
    axum::Extension(site): axum::Extension<rdrive_application::SiteSettings>,
    headers: HeaderMap,
    multipart: Multipart,
) -> ApiResult<(StatusCode, Json<ImagebedUploadResponse>)> {
    let user = authenticate_user(&state, &headers).await?;
    upload_from_multipart(&state, &site, &headers, &user.id, multipart).await
}

pub(super) async fn delete_image(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(publication_id): Path<String>,
) -> ApiResult<StatusCode> {
    let user = authenticate_user(&state, &headers).await?;
    state
        .service
        .delete_imagebed_image(&user.id, &publication_id)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn public_image(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(filename): Path<String>,
) -> ApiResult<Response> {
    let (slug, extension) = filename
        .rsplit_once('.')
        .filter(|(slug, extension)| !slug.is_empty() && !extension.is_empty())
        .ok_or_else(|| AppError::NotFound("图片不存在".to_string()))?;
    let range = parse_range(headers.get(RANGE))?;
    let opened = state
        .service
        .open_public_image(slug, extension, range)
        .await?;
    let etag = format!("\"{}\"", opened.etag);
    if headers
        .get(IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value == etag)
    {
        let mut response = StatusCode::NOT_MODIFIED.into_response();
        response.headers_mut().insert(
            ETAG,
            HeaderValue::from_str(&etag).unwrap_or(HeaderValue::from_static("\"0\"")),
        );
        response
            .headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static(IMMUTABLE_CACHE));
        return Ok(response);
    }
    let end = opened.range_start + opened.range_len.saturating_sub(1);
    let partial = opened.range_start > 0 || opened.range_len < opened.total_size;
    let status = if partial {
        StatusCode::PARTIAL_CONTENT
    } else {
        StatusCode::OK
    };
    let mut response = Response::builder()
        .status(status)
        .header(
            CONTENT_TYPE,
            HeaderValue::from_str(&opened.content_type)
                .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
        )
        .header(CONTENT_LENGTH, opened.range_len.to_string())
        .header(ACCEPT_RANGES, "bytes")
        .header(CACHE_CONTROL, IMMUTABLE_CACHE)
        .header(CONTENT_DISPOSITION, INLINE)
        .header(
            HeaderName::from_static("x-content-type-options"),
            HeaderValue::from_static("nosniff"),
        )
        .header(
            ETAG,
            HeaderValue::from_str(&etag).unwrap_or(HeaderValue::from_static("\"0\"")),
        )
        .body(Body::from_stream(ReaderStream::new(opened.reader)))
        .map_err(|_| AppError::Internal("无法构造图片响应".to_string()))?;
    if partial {
        response.headers_mut().insert(
            CONTENT_RANGE,
            HeaderValue::from_str(&format!(
                "bytes {}-{}/{}",
                opened.range_start, end, opened.total_size
            ))
            .map_err(|_| AppError::Internal("无法构造图片范围响应".to_string()))?,
        );
    }
    let _ = opened.name;
    Ok(response)
}

async fn authenticate_imagebed(state: &HttpState, headers: &HeaderMap) -> ApiResult<String> {
    let token = bearer_token(headers).ok_or(AppError::Unauthorized)?;
    Ok(state.service.authenticate_imagebed_token(&token).await?)
}

async fn parse_upload(
    mut multipart: Multipart,
    fields: &[&str],
    max_bytes: i64,
) -> ApiResult<StagedUpload> {
    let temp = tempfile::tempdir()
        .map_err(|error| AppError::Internal(format!("创建图片暂存目录失败: {error}")))?;
    let mut files = Vec::new();
    let mut expires_at = None;
    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|error| AppError::BadRequest(format!("解析图片表单失败: {error}")))?
    {
        let field_name = field.name().unwrap_or_default().to_string();
        if field_name == "expires_at" {
            let value = field
                .text()
                .await
                .map_err(|error| AppError::BadRequest(format!("读取过期时间失败: {error}")))?;
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                expires_at = Some(
                    DateTime::parse_from_rfc3339(trimmed)
                        .map_err(|_| {
                            AppError::BadRequest("expires_at 必须是 RFC3339 时间".to_string())
                        })?
                        .with_timezone(&Utc),
                );
            }
            continue;
        }
        if !fields.contains(&field_name.as_str()) {
            let _ = field.bytes().await;
            continue;
        }
        let original_name = field
            .file_name()
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| "image".to_string());
        let path = temp.path().join(format!("upload-{}.part", files.len()));
        let mut output = tokio::fs::File::create(&path)
            .await
            .map_err(|error| AppError::Internal(format!("创建图片暂存文件失败: {error}")))?;
        let mut head = Vec::with_capacity(64);
        let mut total = 0_i64;
        let mut hasher = Sha256::new();
        while let Some(chunk) = field
            .chunk()
            .await
            .map_err(|error| AppError::BadRequest(format!("读取图片失败: {error}")))?
        {
            total = total.saturating_add(chunk.len() as i64);
            if total > max_bytes {
                return Err(
                    AppError::PayloadTooLarge("图片超过图床上传大小限制".to_string()).into(),
                );
            }
            if head.len() < 64 {
                let remaining = 64 - head.len();
                head.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
            }
            hasher.update(&chunk);
            output
                .write_all(&chunk)
                .await
                .map_err(|error| AppError::Internal(format!("写入图片暂存文件失败: {error}")))?;
        }
        output
            .flush()
            .await
            .map_err(|error| AppError::Internal(format!("刷新图片暂存文件失败: {error}")))?;
        if total == 0 {
            return Err(AppError::BadRequest("图片文件不能为空".to_string()).into());
        }
        let (mime_type, extension) = detect_image_format(&head)?;
        files.push(StagedFile {
            name: normalized_name(&original_name, extension),
            mime_type: mime_type.to_string(),
            extension: extension.to_string(),
            size_bytes: total,
            checksum_sha256: hex::encode(hasher.finalize()),
            path,
        });
    }
    if files.is_empty() {
        return Err(
            AppError::BadRequest(format!("表单缺少 {} 图片字段", fields.join(" 或 "))).into(),
        );
    }
    Ok(StagedUpload {
        _temp: temp,
        files,
        expires_at,
    })
}

fn normalized_name(name: &str, extension: &str) -> String {
    let filename = name
        .rsplit(['/', '\\'])
        .next()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or("image");
    let stem = filename
        .rsplit_once('.')
        .map(|(stem, _)| stem)
        .filter(|stem| !stem.trim().is_empty())
        .unwrap_or(filename);
    format!("{stem}.{extension}")
}

fn detect_image_format(head: &[u8]) -> ApiResult<(&'static str, &'static str)> {
    if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Ok(("image/png", "png"));
    }
    if head.starts_with(&[0xff, 0xd8, 0xff]) {
        return Ok(("image/jpeg", "jpg"));
    }
    if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        return Ok(("image/gif", "gif"));
    }
    if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        return Ok(("image/webp", "webp"));
    }
    if head.len() >= 12
        && &head[4..8] == b"ftyp"
        && head[8..head.len().min(64)]
            .as_chunks::<4>()
            .0
            .iter()
            .any(|brand| brand == b"avif" || brand == b"avis")
    {
        return Ok(("image/avif", "avif"));
    }
    Err(AppError::BadRequest(
        "仅支持 PNG、JPEG、GIF、WebP 与 AVIF 图片，SVG 默认禁止上传".to_string(),
    )
    .into())
}

fn image_response(
    site: &rdrive_application::SiteSettings,
    headers: &HeaderMap,
    uploaded: ImagebedUploadView,
) -> ImagebedUploadResponse {
    let base = public_base_url(site, headers);
    let url = image_url(&base, &uploaded);
    ImagebedUploadResponse {
        id: uploaded.id,
        name: uploaded.name.clone(),
        content_type: uploaded.content_type,
        size_bytes: uploaded.size_bytes,
        width: uploaded.width,
        height: uploaded.height,
        slug: uploaded.slug.clone(),
        extension: uploaded.extension.clone(),
        markdown: format!(
            "![{}]({})",
            uploaded.name.replace('[', "\\[").replace(']', "\\]"),
            url
        ),
        url,
        expires_at: uploaded.expires_at,
        deduplicated: uploaded.deduplicated,
    }
}

fn image_view_response(base: &str, image: ImagebedImageView) -> Value {
    let url = format!(
        "{}/i/{}.{}",
        base.trim_end_matches('/'),
        image.slug,
        image.extension
    );
    json!({
        "id": image.id,
        "node_id": image.node_id,
        "name": image.name,
        "content_type": image.content_type,
        "size_bytes": image.size_bytes,
        "slug": image.slug,
        "extension": image.extension,
        "url": url,
        "markdown": format!(
            "![{}]({})",
            image.name.replace('[', "\\[").replace(']', "\\]"),
            url
        ),
        "created_at": image.created_at,
        "expires_at": image.expires_at,
    })
}

fn idempotency_key(headers: &HeaderMap) -> ApiResult<Option<String>> {
    let Some(value) = headers.get("idempotency-key") else {
        return Ok(None);
    };
    let value = value
        .to_str()
        .map_err(|_| AppError::BadRequest("Idempotency-Key 头无效".to_string()))?
        .trim();
    if value.is_empty() {
        return Ok(None);
    }
    if value.len() > 128 {
        return Err(AppError::BadRequest("Idempotency-Key 不能超过 128 个字符".to_string()).into());
    }
    Ok(Some(value.to_string()))
}

fn image_url(base: &str, uploaded: &ImagebedUploadView) -> String {
    format!(
        "{}/i/{}.{}",
        base.trim_end_matches('/'),
        uploaded.slug,
        uploaded.extension
    )
}

fn public_base_url(site: &rdrive_application::SiteSettings, headers: &HeaderMap) -> String {
    if let Some(base) = site
        .public_base_url
        .as_deref()
        .filter(|value| !value.is_empty())
    {
        return base.trim_end_matches('/').to_string();
    }
    let proto = headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(',').next())
        .map(str::trim)
        .filter(|value| matches!(*value, "http" | "https"))
        .unwrap_or("http");
    let host = headers
        .get(HOST)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("localhost:2778");
    format!("{proto}://{host}")
}

fn error_status(error: &AppError) -> StatusCode {
    match error {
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
    }
}
