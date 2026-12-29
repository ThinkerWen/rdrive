use crate::*;

pub(crate) async fn vault_list_nodes(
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

pub(crate) async fn vault_create_folder(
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

pub(crate) async fn vault_update_node(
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

pub(crate) async fn vault_trash_node(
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

pub(crate) async fn vault_batch_trash(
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

pub(crate) async fn vault_node_content(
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

pub(crate) async fn vault_list_trash(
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

pub(crate) async fn vault_restore_trash(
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

pub(crate) async fn vault_purge_trash(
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

pub(crate) async fn vault_empty_trash(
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

pub(crate) async fn vault_initialize_upload(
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

pub(crate) async fn vault_get_upload(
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

pub(crate) async fn vault_list_upload_parts(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Vec<rdrive_domain::UploadPart>>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    require_vault(&state, &headers, &owner_id).await?;
    Ok(Json(
        state
            .service
            .upload_parts(&owner_id, NodeSpace::Private, &id)
            .await?,
    ))
}

pub(crate) async fn vault_upload_part(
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

pub(crate) async fn vault_check_upload(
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

pub(crate) async fn vault_preflight_upload(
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

pub(crate) async fn vault_instant_upload(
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

pub(crate) async fn vault_complete_upload(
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

pub(crate) async fn vault_cancel_upload(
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
