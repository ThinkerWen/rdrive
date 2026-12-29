use crate::*;

pub(crate) async fn run_cleanup(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<rdrive_application::CleanupReport>> {
    let _ = authenticate_user(&state, &headers).await?;
    Ok(Json(state.service.cleanup().await?))
}

#[derive(Deserialize)]
pub(crate) struct JobsQuery {
    state: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
}

pub(crate) async fn list_jobs(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Query(query): Query<JobsQuery>,
) -> ApiResult<Json<Vec<rdrive_application::JobRecord>>> {
    authenticate_user(&state, &headers).await?;
    Ok(Json(
        state
            .service
            .list_jobs(
                query.state.as_deref(),
                query.limit.unwrap_or(50),
                query.offset.unwrap_or(0),
            )
            .await?,
    ))
}

pub(crate) async fn retry_job(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    authenticate_user(&state, &headers).await?;
    if !state.service.retry_job(&id).await? {
        return Err(AppError::NotFound("任务不存在或当前状态不可重试".to_string()).into());
    }
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn get_storage_settings(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<StorageSettingsView>> {
    let _ = authenticate_user(&state, &headers).await?;
    Ok(Json(state.service.storage_settings().await?))
}

pub(crate) async fn update_storage_settings(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<StorageSettingsUpdate>,
) -> ApiResult<Json<StorageSettingsView>> {
    let _ = authenticate_user(&state, &headers).await?;
    Ok(Json(state.service.update_storage_settings(input).await?))
}
