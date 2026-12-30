use crate::*;
use futures_util::AsyncWriteExt as _;
use tokio::io::AsyncReadExt as _;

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

pub(crate) async fn list_favorites(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Query(query): Query<RecentQuery>,
) -> ApiResult<Json<Value>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let page = state
        .service
        .list_favorites_page(
            &owner_id,
            NodeSpace::Default,
            query.limit.unwrap_or(50),
            query.cursor.as_deref(),
        )
        .await?;
    Ok(Json(json!(page)))
}

pub(crate) async fn list_recent_nodes(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Query(query): Query<RecentQuery>,
) -> ApiResult<Json<Value>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let uploaded = match query.view.as_deref().unwrap_or("accessed") {
        "accessed" => false,
        "uploaded" => true,
        _ => return Err(AppError::BadRequest("无效的最近项目视图".into()).into()),
    };
    let page = state
        .service
        .list_recent_nodes_page(
            &owner_id,
            NodeSpace::Default,
            uploaded,
            query.limit.unwrap_or(50),
            query.cursor.as_deref(),
        )
        .await?;
    Ok(Json(json!(page)))
}

pub(crate) async fn search_nodes(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Query(query): Query<SearchQuery>,
) -> ApiResult<Json<Value>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let page = state
        .service
        .search_nodes_page(
            &owner_id,
            NodeSpace::Default,
            &query.q,
            query.limit.unwrap_or(50),
            query.cursor.as_deref(),
        )
        .await?;
    Ok(Json(
        json!({ "items": page.items, "next_cursor": page.next_cursor, "query": query.q.trim() }),
    ))
}

pub(crate) async fn favorite_node(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<rdrive_application::LocatedNode>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    Ok(Json(
        state
            .service
            .set_favorite(&owner_id, NodeSpace::Default, &id, true)
            .await?,
    ))
}

pub(crate) async fn unfavorite_node(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<rdrive_application::LocatedNode>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    Ok(Json(
        state
            .service
            .set_favorite(&owner_id, NodeSpace::Default, &id, false)
            .await?,
    ))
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

#[derive(Deserialize)]
pub(crate) struct BatchNodeInput {
    pub(crate) ids: Vec<String>,
    pub(crate) parent_id: Option<String>,
}

pub(crate) async fn batch_copy_nodes(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<BatchNodeInput>,
) -> ApiResult<Json<Value>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let items = state
        .service
        .batch_copy_nodes(
            &owner_id,
            NodeSpace::Default,
            &input.ids,
            input.parent_id.as_deref(),
        )
        .await?;
    Ok(Json(json!({ "items": items })))
}

pub(crate) async fn batch_move_nodes(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<BatchNodeInput>,
) -> ApiResult<Json<Value>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let items = state
        .service
        .batch_move_nodes(
            &owner_id,
            NodeSpace::Default,
            &input.ids,
            input.parent_id.as_deref(),
        )
        .await?;
    Ok(Json(json!({ "items": items })))
}

pub(crate) async fn download_archive(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(input): Json<IdsInput>,
) -> ApiResult<Response> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let manifest = state
        .service
        .archive_manifest(&owner_id, NodeSpace::Default, &input.ids)
        .await?;
    let (writer, reader) = tokio::io::duplex(64 * 1024);
    let service = std::sync::Arc::clone(&state.service);
    let archive_owner = owner_id;
    tokio::spawn(async move {
        if let Err(error) = write_archive(service, archive_owner, manifest.entries, writer).await {
            tracing::warn!(%error, "streaming ZIP download ended early");
        }
    });
    let content_disposition =
        HeaderValue::from_str(&content_disposition_value(true, &manifest.filename))
            .unwrap_or_else(|_| HeaderValue::from_static("attachment"));
    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, "application/zip")
        .header(CACHE_CONTROL, "private, no-store")
        .header(CONTENT_DISPOSITION, content_disposition)
        .body(Body::from_stream(ReaderStream::new(reader)))
        .map_err(|error| AppError::Internal(format!("无法构造压缩包响应: {error}")).into())
}

async fn write_archive(
    service: std::sync::Arc<DriveService>,
    owner_id: String,
    entries: Vec<rdrive_application::ArchiveEntry>,
    writer: tokio::io::DuplexStream,
) -> Result<(), AppError> {
    let mut archive = async_zip::base::write::ZipFileWriter::with_tokio(writer);
    for entry in entries {
        let filename = if entry.kind == NodeKind::Folder {
            format!("{}/", entry.path)
        } else {
            entry.path
        };
        let options =
            async_zip::ZipEntryBuilder::new(filename.into(), async_zip::Compression::Deflate);
        let mut archived = archive
            .write_entry_stream(options)
            .await
            .map_err(|error| AppError::Internal(format!("写入压缩包失败: {error}")))?;
        if entry.kind == NodeKind::File {
            let mut opened = service
                .open_file(&owner_id, NodeSpace::Default, &entry.node_id, None)
                .await?;
            let mut buffer = vec![0u8; 64 * 1024];
            loop {
                let read =
                    opened.reader.read(&mut buffer).await.map_err(|error| {
                        AppError::Internal(format!("读取文件内容失败: {error}"))
                    })?;
                if read == 0 {
                    break;
                }
                archived
                    .write_all(&buffer[..read])
                    .await
                    .map_err(|error| AppError::Internal(format!("写入文件内容失败: {error}")))?;
            }
        }
        archived
            .close()
            .await
            .map_err(|error| AppError::Internal(format!("完成文件压缩失败: {error}")))?;
    }
    archive
        .close()
        .await
        .map_err(|error| AppError::Internal(format!("完成压缩包失败: {error}")))?;
    Ok(())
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

pub(crate) async fn original_info(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let file = state.service.original_info(&owner_id, &id).await?;
    Ok(Json(json!({
        "node_id": file.node.id,
        "version_id": file.node.current_version_id,
        "name": file.node.name,
        "mime_type": file.node.mime_type,
        "size_bytes": file.blob.size_bytes,
        "checksum_sha256": file.blob.checksum_sha256,
    })))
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

pub(crate) async fn list_node_versions(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Items<rdrive_application::NodeVersionView>>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let items = state
        .service
        .list_file_versions(&owner_id, NodeSpace::Default, &id)
        .await?;
    Ok(Json(Items { items }))
}

pub(crate) async fn node_version_content(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path((id, version_id)): Path<(String, String)>,
) -> ApiResult<Response> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    let range = parse_range(headers.get(RANGE))?;
    let opened = state
        .service
        .open_file_version(&owner_id, NodeSpace::Default, &id, &version_id, range)
        .await?;
    Ok(file_response(opened, true))
}

pub(crate) async fn restore_node_version(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path((id, version_id)): Path<(String, String)>,
) -> ApiResult<Json<Node>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    Ok(Json(
        state
            .service
            .restore_file_version(&owner_id, NodeSpace::Default, &id, &version_id)
            .await?,
    ))
}

pub(crate) async fn delete_node_version(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Path((id, version_id)): Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    let owner_id = authenticate_owner(&state, &headers).await?.owner_id;
    state
        .service
        .delete_file_version(&owner_id, NodeSpace::Default, &id, &version_id)
        .await?;
    Ok(Json(json!({ "deleted": true })))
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
