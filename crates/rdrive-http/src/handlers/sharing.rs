use crate::*;

pub(crate) async fn create_link(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<CreateLink>,
) -> ApiResult<Json<AccessLinkView>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    Ok(Json(
        state.service.create_link(&owner_id, input).await?.into(),
    ))
}

pub(crate) async fn list_links(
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
    Ok(Json(link.into()))
}

pub(crate) async fn public_link_info(
    State(state): State<HttpState>,
    Path(token): Path<String>,
) -> ApiResult<Json<rdrive_application::PublicLinkView>> {
    Ok(Json(state.service.public_link_info(&token).await?))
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

pub(crate) async fn public_content(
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
