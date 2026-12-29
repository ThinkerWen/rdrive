use crate::*;

pub(crate) async fn list_collections(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Items<Collection>>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    Ok(Json(Items {
        items: state.service.list_collections(&owner_id).await?,
    }))
}

pub(crate) async fn create_collection(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<CollectionInput>,
) -> ApiResult<Json<Collection>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    Ok(Json(
        state.service.create_collection(&owner_id, input).await?,
    ))
}

pub(crate) async fn update_collection(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(input): Json<CollectionUpdateInput>,
) -> ApiResult<Json<Collection>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    Ok(Json(
        state
            .service
            .update_collection(&owner_id, &id, input)
            .await?,
    ))
}

pub(crate) async fn delete_collection(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    state.service.delete_collection(&owner_id, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub(crate) struct NodeIdInput {
    node_id: String,
}

pub(crate) async fn add_collection_item(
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

pub(crate) async fn remove_collection_item(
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

pub(crate) async fn list_collection_items(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Items<MediaAsset>>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    Ok(Json(Items {
        items: state.service.list_collection_items(&owner_id, &id).await?,
    }))
}
