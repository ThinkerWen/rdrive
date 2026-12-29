use crate::*;

pub(crate) async fn list_documents(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Items<Node>>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    Ok(Json(Items {
        items: state.service.list_snippets(&owner_id).await?,
    }))
}

pub(crate) async fn create_document(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<DocumentInput>,
) -> ApiResult<Response> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    document_response(state.service.create_document(&owner_id, input).await?)
}

pub(crate) async fn get_document(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let document = state.service.get_document(&owner_id, &id).await?;
    document_response(document)
}

#[derive(Deserialize)]
pub(crate) struct DocumentSaveInput {
    content: String,
}

pub(crate) async fn save_document(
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

pub(crate) fn document_response(document: Document) -> ApiResult<Response> {
    let etag = format!("\"{}\"", document.etag);
    let mut response = Json(document).into_response();
    response.headers_mut().insert(
        "etag",
        HeaderValue::from_str(&etag)
            .map_err(|_| AppError::Internal("无法生成 ETag".to_string()))?,
    );
    Ok(response)
}
