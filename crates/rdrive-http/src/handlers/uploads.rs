use crate::*;

#[derive(Deserialize, Default)]
pub(crate) struct CompleteUploadQuery {
    #[serde(default)]
    pub(crate) policy: Option<UploadConflictPolicy>,
    pub(crate) expected_id: Option<String>,
    pub(crate) expected_version: Option<i64>,
}

impl CompleteUploadQuery {
    pub(crate) fn expected(&self) -> Result<Option<(&str, i64)>, AppError> {
        match (self.expected_id.as_deref(), self.expected_version) {
            (None, None) => Ok(None),
            (Some(id), Some(version)) if !id.is_empty() && version > 0 => Ok(Some((id, version))),
            _ => Err(AppError::BadRequest("需要同时提供目标 ID 和版本".into())),
        }
    }
}

pub(crate) async fn initialize_upload(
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

pub(crate) async fn get_upload(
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

pub(crate) async fn list_upload_parts(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Vec<rdrive_domain::UploadPart>>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    Ok(Json(
        state
            .service
            .upload_parts(&owner_id, NodeSpace::Default, &id)
            .await?,
    ))
}

pub(crate) async fn upload_part(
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

pub(crate) async fn check_upload(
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

pub(crate) async fn preflight_upload(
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
pub(crate) struct UploadPlanInput {
    parent_id: Option<String>,
    name: String,
    size_bytes: i64,
    mime_type: Option<String>,
    checksum_sha256: String,
    chunk_size: Option<i64>,
}

pub(crate) async fn upload_plan(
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

pub(crate) async fn instant_upload(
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

pub(crate) async fn complete_upload(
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

pub(crate) async fn cancel_upload(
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
