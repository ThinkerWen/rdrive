use crate::*;

pub(crate) async fn list_nodes(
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
pub(crate) struct FolderInput {
    pub(crate) parent_id: Option<String>,
    pub(crate) name: String,
}

pub(crate) async fn create_folder(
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

pub(crate) async fn create_node(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<FolderInput>,
) -> ApiResult<Json<Node>> {
    create_folder(State(state), headers, Json(input)).await
}

pub(crate) async fn get_node(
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
pub(crate) struct UpdateNodeInput {
    pub(crate) name: Option<String>,
    #[serde(default, deserialize_with = "explicit_parent")]
    pub(crate) parent_id: Option<Option<String>>,
}

pub(crate) fn explicit_parent<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(input).map(Some)
}

pub(crate) async fn update_node(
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

pub(crate) async fn trash_node(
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

pub(crate) async fn batch_trash(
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

pub(crate) async fn list_trash(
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

pub(crate) async fn restore_trash(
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

pub(crate) async fn purge_trash(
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

pub(crate) async fn empty_trash(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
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

pub(crate) async fn node_content(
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

pub(crate) async fn node_metadata(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<MediaMetadataView>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    Ok(Json(
        state.service.get_media_metadata(&owner_id, &id).await?,
    ))
}

pub(crate) async fn node_derivative(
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
