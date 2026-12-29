use crate::*;

pub(crate) async fn run_cleanup(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<rdrive_application::CleanupReport>> {
    let _ = authenticate_user(&state, &headers).await?;
    Ok(Json(state.service.cleanup().await?))
}

#[derive(Default, Deserialize)]
pub(crate) struct StorageCheckInput {
    #[serde(default)]
    verify_checksums: bool,
}

pub(crate) async fn storage_usage(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<rdrive_application::StorageUsageView>> {
    let _ = authenticate_user(&state, &headers).await?;
    Ok(Json(state.service.storage_usage().await?))
}

pub(crate) async fn check_storage(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<StorageCheckInput>,
) -> ApiResult<Json<rdrive_application::StorageCheckReport>> {
    let _ = authenticate_user(&state, &headers).await?;
    Ok(Json(
        state.service.check_storage(input.verify_checksums).await?,
    ))
}

pub(crate) async fn migrate_storage(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<rdrive_application::StorageMigrationReport>> {
    let _ = authenticate_user(&state, &headers).await?;
    Ok(Json(state.service.migrate_storage().await?))
}

pub(crate) async fn start_storage_migration(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<rdrive_application::StorageMigrationJob>> {
    let _ = authenticate_user(&state, &headers).await?;
    Ok(Json(state.service.start_storage_migration().await?))
}

pub(crate) async fn latest_storage_migration(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Option<rdrive_application::StorageMigrationJob>>> {
    let _ = authenticate_user(&state, &headers).await?;
    Ok(Json(state.service.latest_storage_migration().await?))
}

pub(crate) async fn cancel_storage_migration(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<rdrive_application::StorageMigrationJob>> {
    let _ = authenticate_user(&state, &headers).await?;
    Ok(Json(state.service.cancel_storage_migration(&id).await?))
}

pub(crate) async fn retry_storage_migration(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<rdrive_application::StorageMigrationJob>> {
    let _ = authenticate_user(&state, &headers).await?;
    Ok(Json(state.service.retry_storage_migration(&id).await?))
}

pub(crate) async fn rebuild_media(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<rdrive_application::MediaRebuildReport>> {
    let _ = authenticate_user(&state, &headers).await?;
    Ok(Json(state.service.rebuild_media_derivatives().await?))
}

pub(crate) async fn list_backups(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<rdrive_application::BackupStatusView>> {
    let _ = authenticate_user(&state, &headers).await?;
    Ok(Json(state.service.backup_status().await?))
}

pub(crate) async fn update_backup_settings(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(settings): Json<rdrive_application::BackupSettings>,
) -> ApiResult<Json<rdrive_application::BackupStatusView>> {
    let _ = authenticate_user(&state, &headers).await?;
    Ok(Json(state.service.update_backup_settings(settings).await?))
}

pub(crate) async fn create_backup(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<rdrive_application::BackupSummary>> {
    let _ = authenticate_user(&state, &headers).await?;
    Ok(Json(state.service.create_backup().await?))
}

pub(crate) async fn verify_backup(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<rdrive_application::BackupVerification>> {
    let _ = authenticate_user(&state, &headers).await?;
    Ok(Json(state.service.verify_backup(&id).await?))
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
