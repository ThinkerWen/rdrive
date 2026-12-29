use crate::*;

pub(crate) async fn media_references(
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
pub(crate) struct AssetBatch {
    items: Vec<rdrive_application::AssetTrash>,
}

pub(crate) async fn trash_assets(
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

pub(crate) async fn change_member(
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
pub(crate) struct TimelineQuery {
    kind: Option<String>,
    tz: Option<String>,
    month: Option<String>,
}

pub(crate) async fn media_timeline(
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

pub(crate) async fn list_media(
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
        || query.has_location.unwrap_or(false)
        || query.archived.unwrap_or(false)
        || query.favorite.unwrap_or(false);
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
            archived_only: query.archived.unwrap_or(false),
            favorite_only: query.favorite.unwrap_or(false),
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
pub(crate) struct MediaQuery {
    kind: Option<String>,
    limit: Option<i64>,
    cursor: Option<String>,
    q: Option<String>,
    from: Option<String>,
    to: Option<String>,
    has_location: Option<bool>,
    archived: Option<bool>,
    favorite: Option<bool>,
}

pub(crate) async fn update_media(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(asset_id): Path<String>,
    Json(input): Json<MediaUpdateInput>,
) -> ApiResult<StatusCode> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    state
        .service
        .update_media(&owner_id, &asset_id, input)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) fn parse_media_time(
    raw: Option<&str>,
    field: &str,
) -> Result<Option<DateTime<Utc>>, AppError> {
    let Some(value) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    DateTime::parse_from_rfc3339(value)
        .map(|value| Some(value.with_timezone(&Utc)))
        .map_err(|_| AppError::BadRequest(format!("无效的 {field} 时间参数")))
}

#[derive(Deserialize)]
pub(crate) struct MediaMapQuery {
    bbox: Option<String>,
    zoom: Option<u8>,
}

pub(crate) async fn media_map(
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

pub(crate) async fn media_stacks(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let stacks = state.service.media_stacks(&owner_id).await?;
    Ok(Json(json!({ "items": stacks })))
}

pub(crate) async fn media_memories(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let items = state.service.media_memories(&owner_id).await?;
    Ok(Json(json!({ "items": items })))
}

pub(crate) async fn media_duplicates(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let items = state.service.media_duplicates(&owner_id).await?;
    Ok(Json(json!({ "items": items })))
}

#[derive(Deserialize)]
pub(crate) struct ReconcileMediaInput {
    node_ids: Vec<String>,
}

pub(crate) async fn reconcile_media(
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
pub(crate) struct LivePhotoGroupInput {
    image_node_id: String,
    motion_node_id: String,
}

pub(crate) async fn finalize_live_photo(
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
