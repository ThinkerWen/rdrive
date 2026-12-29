use crate::*;

#[derive(Deserialize)]
pub(crate) struct BootstrapQuery {
    protocol: Option<u8>,
    snapshot_id: Option<String>,
    cursor: Option<String>,
    limit: Option<i64>,
}

pub(crate) async fn sync_bootstrap(
    State(state): State<HttpState>,
    Query(query): Query<BootstrapQuery>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let device = authenticate_device(&state, &headers).await?;
    let v2 = SyncProtocol {
        protocol: query.protocol,
    }
    .v2()?;
    if v2 {
        let page = state
            .service
            .sync_bootstrap_page(
                &device,
                query.snapshot_id.as_deref(),
                query.cursor.as_deref(),
                query.limit.unwrap_or(200),
            )
            .await?;
        return Ok(Json(json!(page)));
    }
    Ok(Json(json!(state.service.sync_bootstrap(&device).await?)))
}

#[derive(Deserialize)]
pub(crate) struct DeviceAssetsInput {
    assets: Vec<rdrive_application::DeviceAssetInput>,
}

pub(crate) async fn reconcile_device_assets(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<DeviceAssetsInput>,
) -> ApiResult<Json<Value>> {
    let device = authenticate_device(&state, &headers).await?;
    let results = state
        .service
        .reconcile_device_assets(&device, &input.assets)
        .await?;
    Ok(Json(json!({ "results": results })))
}

#[derive(Deserialize)]
pub(crate) struct DeltaQuery {
    after: i64,
    limit: Option<i64>,
}

pub(crate) async fn sync_delta(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Query(query): Query<DeltaQuery>,
) -> ApiResult<Json<rdrive_application::SyncDelta>> {
    let device = authenticate_device(&state, &headers).await?;
    Ok(Json(
        state
            .service
            .sync_delta(&device, query.after, query.limit.unwrap_or(200))
            .await?,
    ))
}

#[derive(Deserialize)]
pub(crate) struct SyncProtocol {
    protocol: Option<u8>,
}

impl SyncProtocol {
    fn v2(&self) -> Result<bool, AppError> {
        match self.protocol.unwrap_or(1) {
            1 => Ok(false),
            2 => Ok(true),
            _ => Err(AppError::BadRequest("不支持的同步协议".into())),
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct MutationsInput {
    mutations: Vec<SyncMutation>,
}

pub(crate) async fn sync_mutations(
    State(state): State<HttpState>,
    Query(protocol): Query<SyncProtocol>,
    headers: HeaderMap,
    Json(input): Json<MutationsInput>,
) -> ApiResult<Json<Value>> {
    let device = authenticate_device(&state, &headers).await?;
    if protocol.v2()? {
        let results = state
            .service
            .sync_results(&device, &input.mutations, true)
            .await?;
        let output = results
            .into_iter()
            .zip(&input.mutations)
            .map(|((result, replayed), input)| {
                let mut item = json!(result);
                item["mutation_id"] = json!(input.mutation_id);
                item["replayed"] = json!(replayed);
                item
            })
            .collect::<Vec<_>>();
        return Ok(Json(json!({"results":output})));
    }
    let results = state
        .service
        .apply_sync_mutations(&device, &input.mutations)
        .await?;
    Ok(Json(json!({ "results": results })))
}

pub(crate) async fn create_sync_profile(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<SyncProfileInput>,
) -> ApiResult<Json<rdrive_domain::SyncProfile>> {
    let device = authenticate_device(&state, &headers).await?;
    Ok(Json(
        state.service.create_sync_profile(&device, input).await?,
    ))
}

pub(crate) async fn list_sync_profiles(
    State(state): State<HttpState>,
    headers: HeaderMap,
) -> ApiResult<Json<Items<rdrive_domain::SyncProfile>>> {
    let device = authenticate_device(&state, &headers).await?;
    Ok(Json(Items {
        items: state.service.list_sync_profiles(&device).await?,
    }))
}
