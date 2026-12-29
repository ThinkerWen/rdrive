use crate::*;

pub(crate) async fn initialize(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<InitializeOwner>,
) -> ApiResult<Response> {
    let auth = state
        .service
        .initialize_owner_with_client(input, &client_name_from_headers(&headers))
        .await?;
    session_response(&state, auth)
}

pub(crate) async fn login(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<LoginRequest>,
) -> ApiResult<Response> {
    let auth = state
        .service
        .login_with_client(input, &client_name_from_headers(&headers))
        .await?;
    session_response(&state, auth)
}

pub(crate) fn session_response(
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

pub(crate) async fn logout(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    if let Some(token) = bearer_token(&headers).or_else(|| cookie_value(&headers, "rdrive_session"))
    {
        state
            .service
            .logout_with_client(&token, &client_name_from_headers(&headers))
            .await?;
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

pub(crate) async fn change_password(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<ChangePasswordInput>,
) -> ApiResult<StatusCode> {
    let user = authenticate_user(&state, &headers).await?;
    let token = session_token(&headers)?;
    state
        .service
        .change_password(
            &user.id,
            &token,
            &input.current_password,
            &input.new_password,
            &client_name_from_headers(&headers),
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn list_sessions(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Items<rdrive_application::SessionView>>> {
    let user = authenticate_user(&state, &headers).await?;
    let token = session_token(&headers)?;
    Ok(Json(Items {
        items: state.service.list_sessions(&user.id, &token).await?,
    }))
}

pub(crate) async fn revoke_session(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let user = authenticate_user(&state, &headers).await?;
    state
        .service
        .revoke_session(&user.id, &id, &client_name_from_headers(&headers))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn revoke_other_sessions(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<CurrentPasswordInput>,
) -> ApiResult<Json<Value>> {
    let user = authenticate_user(&state, &headers).await?;
    let token = session_token(&headers)?;
    let revoked = state
        .service
        .revoke_other_sessions(
            &user.id,
            &token,
            &input.current_password,
            &client_name_from_headers(&headers),
        )
        .await?;
    Ok(Json(json!({ "revoked": revoked })))
}

#[derive(Deserialize)]
pub(crate) struct SecurityEventsQuery {
    limit: Option<i64>,
}

pub(crate) async fn list_security_events(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Query(query): Query<SecurityEventsQuery>,
) -> ApiResult<Json<Items<rdrive_application::SecurityEventView>>> {
    let user = authenticate_user(&state, &headers).await?;
    Ok(Json(Items {
        items: state
            .service
            .security_events(&user.id, query.limit.unwrap_or(50))
            .await?,
    }))
}

pub(crate) async fn me(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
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

pub(crate) async fn get_avatar(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Response> {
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

pub(crate) async fn upload_avatar(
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

pub(crate) async fn delete_avatar(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let user = authenticate_user(&state, &headers).await?;
    let user = state.service.delete_avatar(&user.id).await?;
    Ok(Json(json!({ "user": user })))
}

pub(crate) async fn read_avatar_multipart(
    mut multipart: Multipart,
    max_bytes: i64,
) -> ApiResult<Bytes> {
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
