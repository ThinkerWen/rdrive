use tokio::io::AsyncWriteExt;

use crate::*;

const PUBLIC_UPLOAD_HARD_LIMIT: i64 = 16 * 1024 * 1024 * 1024;

pub(crate) async fn create_link(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<CreateLink>,
) -> ApiResult<Json<AccessLinkView>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let link = state.service.create_link(&owner_id, input).await?;
    Ok(Json(link_view(&state, link).await?))
}

pub(crate) async fn list_links(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Items<AccessLinkView>>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let mut items = Vec::new();
    for link in state.service.list_links(&owner_id).await? {
        items.push(link_view(&state, link).await?);
    }
    Ok(Json(Items { items }))
}

pub(crate) async fn revoke_link(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    state.service.revoke_link(&owner_id, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub(crate) struct UpdateLinkPasswordInput {
    password: Option<String>,
}

pub(crate) async fn update_link_password(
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
    Ok(Json(link_view(&state, link).await?))
}

async fn link_view(
    state: &HttpState,
    link: rdrive_domain::AccessLink,
) -> ApiResult<AccessLinkView> {
    let target_count = state.service.share_target_count(&link).await?;
    let mut view = AccessLinkView::from(link);
    view.target_count = target_count;
    Ok(view)
}

pub(crate) async fn public_link_info(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(token): Path<String>,
) -> ApiResult<Json<rdrive_application::PublicLinkView>> {
    let grant = public_grant(&headers, &token);
    Ok(Json(
        state
            .service
            .public_link_info_for(&token, grant.as_deref())
            .await?,
    ))
}

pub(crate) async fn public_unlock(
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

#[derive(Deserialize)]
pub(crate) struct PublicItemsQuery {
    node_id: Option<String>,
}

pub(crate) async fn public_items(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(token): Path<String>,
    Query(query): Query<PublicItemsQuery>,
) -> ApiResult<Json<Items<rdrive_application::PublicShareItem>>> {
    let grant = public_grant(&headers, &token);
    let items = state
        .service
        .public_link_items(&token, grant.as_deref(), query.node_id.as_deref())
        .await?;
    Ok(Json(Items { items }))
}

pub(crate) async fn public_content(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(token): Path<String>,
) -> ApiResult<Response> {
    let grant = public_grant(&headers, &token);
    let range = parse_range(headers.get(RANGE))?;
    let opened = state
        .service
        .open_public_file(&token, grant.as_deref(), range)
        .await?;
    Ok(file_response(opened, true))
}

#[derive(Deserialize)]
pub(crate) struct PublicContentQuery {
    download: Option<bool>,
}

#[derive(Deserialize)]
pub(crate) struct MotionQuery {
    #[serde(default)]
    animated: bool,
}

pub(crate) async fn public_motion(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path((token, node_id)): Path<(String, String)>,
    Query(query): Query<MotionQuery>,
) -> ApiResult<Response> {
    let grant = public_grant(&headers, &token);
    let range = if query.animated {
        None
    } else {
        parse_range(headers.get(RANGE))?
    };
    let opened = state
        .service
        .open_public_motion(&token, grant.as_deref(), &node_id, range)
        .await?;
    if query.animated {
        return motion_animation(opened).await;
    }
    Ok(file_response(opened, false))
}

async fn motion_animation(mut opened: rdrive_application::OpenedFile) -> ApiResult<Response> {
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    let _permit = SLOTS
        .try_acquire()
        .map_err(|_| AppError::Conflict("动态预览繁忙".into()))?;
    let tool = std::env::var_os("RDRIVE_FFMPEG").unwrap_or_else(|| "ffmpeg".into());
    // APNG needs seekable output so the encoder can write the final frame count.
    let directory =
        tempfile::tempdir().map_err(|_| AppError::Internal("无法暂存动态预览".into()))?;
    let path = directory.path().join("motion.apng");
    let mut child = tokio::process::Command::new(tool)
        .args([
            "-v",
            "error",
            "-nostdin",
            "-protocol_whitelist",
            "pipe",
            "-f",
            "mov",
            "-i",
            "pipe:0",
            "-an",
            "-t",
            "6",
            "-vf",
            "fps=12,scale=480:480:force_original_aspect_ratio=decrease",
            "-threads",
            "1",
            "-plays",
            "1",
            "-f",
            "apng",
        ])
        .arg(&path)
        .kill_on_drop(true)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|_| AppError::Internal("无法启动动态预览".into()))?;
    let mut input = child.stdin.take().unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(12), async {
        let send = async {
            let _ = tokio::io::copy(&mut opened.reader, &mut input).await;
            drop(input);
        };
        let (_, output) = tokio::join!(send, child.wait());
        output
    })
    .await
    .ok()
    .and_then(Result::ok)
    .filter(|status| status.success())
    .ok_or_else(|| AppError::Internal("动态预览转换失败".into()))?;
    let bytes = tokio::fs::read(path)
        .await
        .map_err(|_| AppError::Internal("无法读取动态预览".into()))?;
    Ok((
        [
            (CONTENT_TYPE, "image/apng"),
            (CACHE_CONTROL, "private, no-store"),
        ],
        bytes,
    )
        .into_response())
}

pub(crate) async fn public_item_content(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path((token, node_id)): Path<(String, String)>,
    Query(query): Query<PublicContentQuery>,
) -> ApiResult<Response> {
    let grant = public_grant(&headers, &token);
    let range = parse_range(headers.get(RANGE))?;
    let download = query.download.unwrap_or(false);
    let opened = if download {
        state
            .service
            .open_public_node(&token, grant.as_deref(), &node_id, range)
            .await?
    } else {
        state
            .service
            .open_public_node_preview(&token, grant.as_deref(), &node_id, range)
            .await?
    };
    Ok(file_response(opened, download))
}

struct StagedPublicUpload {
    _temp: tempfile::TempDir,
    file: tokio::fs::File,
    name: String,
    mime_type: String,
    size_bytes: i64,
}

pub(crate) async fn public_upload(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(token): Path<String>,
    mut multipart: Multipart,
) -> ApiResult<Json<rdrive_application::PublicUploadResult>> {
    let grant = public_grant(&headers, &token);
    let policy = state
        .service
        .public_upload_policy(&token, grant.as_deref())
        .await?;
    if policy
        .max_files
        .is_some_and(|limit| policy.uploaded_files >= limit)
    {
        return Err(AppError::QuotaExceeded("收集链接上传数量已用尽".to_string()).into());
    }
    let mut max_bytes = policy.max_file_size.unwrap_or(PUBLIC_UPLOAD_HARD_LIMIT);
    if let Some(total_limit) = policy.max_total_size {
        let remaining = total_limit.saturating_sub(policy.uploaded_bytes);
        if remaining <= 0 {
            return Err(AppError::QuotaExceeded("收集链接上传容量已用尽".to_string()).into());
        }
        max_bytes = max_bytes.min(remaining);
    }
    if max_bytes <= 0 {
        return Err(AppError::QuotaExceeded("收集链接上传容量已用尽".to_string()).into());
    }

    let staged = parse_public_upload(&mut multipart, max_bytes).await?;
    let size_bytes = staged.size_bytes;
    let name = staged.name;
    let mime_type = staged.mime_type;
    let stream: ChunkStream = Box::pin(ReaderStream::new(staged.file));
    let result = state
        .service
        .public_upload_file(
            &token,
            grant.as_deref(),
            &name,
            &mime_type,
            size_bytes,
            stream,
        )
        .await?;
    drop(staged._temp);
    Ok(Json(result))
}

async fn parse_public_upload(
    multipart: &mut Multipart,
    max_bytes: i64,
) -> ApiResult<StagedPublicUpload> {
    let temp = tempfile::tempdir()
        .map_err(|error| AppError::Internal(format!("创建上传暂存目录失败: {error}")))?;
    let path = temp.path().join("upload.part");
    let mut output = None;
    let mut name = None;
    let mut mime_type = None;
    let mut size_bytes = 0_i64;

    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|error| AppError::BadRequest(format!("解析上传表单失败: {error}")))?
    {
        if field.name() != Some("file") {
            while field
                .chunk()
                .await
                .map_err(|error| AppError::BadRequest(format!("读取上传表单失败: {error}")))?
                .is_some()
            {}
            continue;
        }
        if output.is_some() {
            return Err(AppError::BadRequest("一次只能上传一个文件".to_string()).into());
        }
        let original_name = field
            .file_name()
            .map(ToOwned::to_owned)
            .ok_or_else(|| AppError::BadRequest("上传文件缺少文件名".to_string()))?;
        let field_mime = field.content_type().unwrap_or_default().to_string();
        let mut file = tokio::fs::File::create(&path)
            .await
            .map_err(|error| AppError::Internal(format!("创建上传暂存文件失败: {error}")))?;
        while let Some(chunk) = field
            .chunk()
            .await
            .map_err(|error| AppError::BadRequest(format!("读取上传文件失败: {error}")))?
        {
            size_bytes = size_bytes.saturating_add(chunk.len() as i64);
            if size_bytes > max_bytes {
                return Err(
                    AppError::PayloadTooLarge("文件超过收集链接上传大小限制".to_string()).into(),
                );
            }
            file.write_all(&chunk)
                .await
                .map_err(|error| AppError::Internal(format!("写入上传暂存文件失败: {error}")))?;
        }
        file.flush()
            .await
            .map_err(|error| AppError::Internal(format!("刷新上传暂存文件失败: {error}")))?;
        drop(file);
        name = Some(original_name);
        mime_type = Some(field_mime);
        output = Some(());
    }

    if output.is_none() {
        return Err(AppError::BadRequest("表单缺少 file 文件字段".to_string()).into());
    }
    if size_bytes <= 0 {
        return Err(AppError::BadRequest("上传文件不能为空".to_string()).into());
    }
    let file = tokio::fs::File::open(&path)
        .await
        .map_err(|error| AppError::Internal(format!("打开上传暂存文件失败: {error}")))?;
    Ok(StagedPublicUpload {
        _temp: temp,
        file,
        name: name.unwrap_or_else(|| "upload".to_string()),
        mime_type: mime_type.unwrap_or_default(),
        size_bytes,
    })
}

fn public_grant(headers: &HeaderMap, token: &str) -> Option<String> {
    headers
        .get("x-rdrive-grant")
        .and_then(|value| value.to_str().ok())
        .map(ToOwned::to_owned)
        .or_else(|| cookie_value(headers, &grant_cookie_name(token)))
}
