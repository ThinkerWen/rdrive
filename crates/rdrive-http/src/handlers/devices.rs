use crate::*;

pub(crate) async fn create_pairing_code(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let owner_id = authenticate_user(&state, &headers).await?.id;
    let (code, expires_at) = state.service.create_pairing_code(&owner_id).await?;
    Ok(Json(json!({ "code": code, "expires_at": expires_at })))
}

pub(crate) async fn pair_device(
    State(state): State<HttpState>,
    Json(input): Json<PairDeviceInput>,
) -> ApiResult<Json<DeviceSession>> {
    Ok(Json(state.service.pair_device(input).await?))
}

#[derive(Deserialize)]
pub(crate) struct RegisterDeviceInput {
    name: String,
    platform: String,
    app_version: String,
}

pub(crate) async fn register_device(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<RegisterDeviceInput>,
) -> ApiResult<Json<DeviceSession>> {
    let owner_id = authenticate_user(&state, &headers).await?.id;
    Ok(Json(
        state
            .service
            .register_device(&owner_id, input.name, input.platform, input.app_version)
            .await?,
    ))
}

pub(crate) async fn list_devices(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Items<Device>>> {
    let owner_id = authenticate_user(&state, &headers).await?.id;
    Ok(Json(Items {
        items: state.service.list_devices(&owner_id).await?,
    }))
}

pub(crate) async fn revoke_device(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let owner_id = authenticate_user(&state, &headers).await?.id;
    state.service.revoke_device(&owner_id, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}
