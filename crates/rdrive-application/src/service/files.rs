use super::*;

impl DriveService {
    pub async fn list_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        parent_id: Option<&str>,
        kind: Option<NodeKind>,
        query: Option<&str>,
    ) -> Result<Vec<Node>, AppError> {
        let mut nodes = self
            .store
            .list_nodes(owner_id, space, parent_id, kind, query, false, None)
            .await?;
        nodes.retain(|node| !node.name.starts_with('.'));
        Ok(nodes)
    }

    pub async fn nodes_page(
        &self,
        owner_id: &str,
        space: NodeSpace,
        parent_id: Option<&str>,
        kind: Option<NodeKind>,
        query: Option<&str>,
        mut page: crate::DirectoryPage,
    ) -> Result<crate::DirectoryResult, AppError> {
        page.limit = page.limit.clamp(1, 500);
        let mut items = self
            .store
            .list_nodes(
                owner_id,
                space,
                parent_id,
                kind.clone(),
                query,
                false,
                Some(&page),
            )
            .await?;
        let has_more = items.len() > page.limit as usize;
        items.truncate(page.limit as usize);
        let next_cursor = if has_more {
            let node = items.last().expect("positive page size");
            let key = match page.sort.as_str() {
                "created_at" => node
                    .created_at
                    .to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true),
                "updated_at" => node
                    .updated_at
                    .to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true),
                "size" => node.size_bytes.to_string(),
                _ => rdrive_domain::name_key(&node.name),
            };
            let scope = format!(
                "{:?}",
                (
                    owner_id,
                    space,
                    parent_id,
                    kind,
                    query,
                    &page.sort,
                    page.descending
                )
            );
            let data = serde_json::json!([
                hex::encode(Sha256::digest(scope)),
                i64::from(node.kind == NodeKind::File),
                key,
                node.id
            ]);
            Some(format!("v1.{}", hex::encode(data.to_string())))
        } else {
            None
        };
        Ok(crate::DirectoryResult {
            items,
            has_more,
            next_cursor,
        })
    }

    pub async fn list_snippets(&self, owner_id: &str) -> Result<Vec<Node>, AppError> {
        let mut nodes = self
            .store
            .list_nodes(
                owner_id,
                NodeSpace::Default,
                None,
                Some(NodeKind::File),
                None,
                true,
                None,
            )
            .await?;
        nodes.retain(|node| !node.name.starts_with('.'));
        Ok(nodes)
    }

    pub async fn get_node(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
    ) -> Result<Node, AppError> {
        let node = self
            .store
            .get_node(owner_id, node_id, false)
            .await?
            .ok_or_else(|| AppError::NotFound("节点不存在".to_string()))?;
        if node.space != space {
            return Err(AppError::NotFound("节点不存在".to_string()));
        }
        Ok(node)
    }

    pub async fn set_favorite(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        favorite: bool,
    ) -> Result<crate::LocatedNode, AppError> {
        let node = self.get_node(owner_id, space, node_id).await?;
        let Some(path) = self.store.node_path(owner_id, node_id, space).await? else {
            return Err(AppError::NotFound("节点不存在".to_string()));
        };
        self.store
            .set_favorite(owner_id, node_id, self.clock.now(), favorite)
            .await?;
        Ok(crate::LocatedNode {
            node,
            path,
            favorited: favorite,
        })
    }

    pub async fn list_favorites(
        &self,
        owner_id: &str,
        space: NodeSpace,
        limit: usize,
    ) -> Result<Vec<crate::LocatedNode>, AppError> {
        let limit = i64::try_from(limit.clamp(1, 200)).unwrap_or(200);
        let nodes = self
            .store
            .list_favorite_nodes(owner_id, space, limit)
            .await?;
        self.locate_nodes(owner_id, space, nodes, Some(true)).await
    }

    pub async fn list_favorites_page(
        &self,
        owner_id: &str,
        space: NodeSpace,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<crate::LocatedNodePage, AppError> {
        let limit = i64::try_from(limit.clamp(1, 200)).unwrap_or(200);
        let page = self
            .store
            .list_favorite_nodes_page(owner_id, space, limit, cursor)
            .await?;
        let items = self
            .locate_nodes(owner_id, space, page.items, Some(true))
            .await?;
        Ok(crate::LocatedNodePage {
            items,
            next_cursor: page.next_cursor,
        })
    }

    pub async fn list_recent_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        uploaded: bool,
        limit: usize,
    ) -> Result<Vec<crate::LocatedNode>, AppError> {
        let limit = i64::try_from(limit.clamp(1, 200)).unwrap_or(200);
        let nodes = if uploaded {
            self.store
                .list_recent_uploaded_nodes(owner_id, space, limit)
                .await?
        } else {
            self.store
                .list_recent_accessed_nodes(owner_id, space, limit)
                .await?
        };
        self.locate_nodes(owner_id, space, nodes, None).await
    }

    pub async fn list_recent_nodes_page(
        &self,
        owner_id: &str,
        space: NodeSpace,
        uploaded: bool,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<crate::LocatedNodePage, AppError> {
        let limit = i64::try_from(limit.clamp(1, 200)).unwrap_or(200);
        let page = if uploaded {
            self.store
                .list_recent_uploaded_nodes_page(owner_id, space, limit, cursor)
                .await?
        } else {
            self.store
                .list_recent_accessed_nodes_page(owner_id, space, limit, cursor)
                .await?
        };
        let items = self.locate_nodes(owner_id, space, page.items, None).await?;
        Ok(crate::LocatedNodePage {
            items,
            next_cursor: page.next_cursor,
        })
    }

    pub async fn search_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        query: &str,
        limit: usize,
    ) -> Result<Vec<crate::LocatedNode>, AppError> {
        let query = query.trim();
        if query.is_empty() {
            return Err(AppError::BadRequest("搜索关键词不能为空".to_string()));
        }
        if query.chars().count() > 200 {
            return Err(AppError::BadRequest(
                "搜索关键词不能超过 200 个字符".to_string(),
            ));
        }
        let limit = i64::try_from(limit.clamp(1, 200)).unwrap_or(200);
        let nodes = self
            .store
            .search_nodes(owner_id, space, query, limit)
            .await?;
        self.locate_nodes(owner_id, space, nodes, None).await
    }

    pub async fn search_nodes_page(
        &self,
        owner_id: &str,
        space: NodeSpace,
        query: &str,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<crate::LocatedNodePage, AppError> {
        let query = query.trim();
        if query.is_empty() {
            return Err(AppError::BadRequest("搜索关键词不能为空".to_string()));
        }
        if query.chars().count() > 200 {
            return Err(AppError::BadRequest(
                "搜索关键词不能超过 200 个字符".to_string(),
            ));
        }
        let limit = i64::try_from(limit.clamp(1, 200)).unwrap_or(200);
        let page = self
            .store
            .search_nodes_page(owner_id, space, query, limit, cursor)
            .await?;
        let items = self.locate_nodes(owner_id, space, page.items, None).await?;
        Ok(crate::LocatedNodePage {
            items,
            next_cursor: page.next_cursor,
        })
    }

    async fn locate_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        nodes: Vec<Node>,
        favorited: Option<bool>,
    ) -> Result<Vec<crate::LocatedNode>, AppError> {
        let mut located = Vec::with_capacity(nodes.len());
        for node in nodes {
            let Some(path) = self.store.node_path(owner_id, &node.id, space).await? else {
                continue;
            };
            let is_favorite = match favorited {
                Some(value) => value,
                None => self.store.is_favorite(owner_id, &node.id).await?,
            };
            located.push(crate::LocatedNode {
                node,
                path,
                favorited: is_favorite,
            });
        }
        Ok(located)
    }

    pub async fn create_folder(
        &self,
        owner_id: &str,
        space: NodeSpace,
        parent_id: Option<&str>,
        name: &str,
    ) -> Result<Node, AppError> {
        self.store
            .create_folder(
                owner_id,
                space,
                &new_id(),
                parent_id,
                &clean_name(name),
                self.clock.now(),
            )
            .await
    }

    pub async fn update_node(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        name: Option<&str>,
        parent_id: Option<Option<&str>>,
    ) -> Result<Node, AppError> {
        if name.is_none() && parent_id.is_none() {
            return self.get_node(owner_id, space, node_id).await;
        }
        self.store
            .update_node(owner_id, space, node_id, name, parent_id, self.clock.now())
            .await
    }

    pub async fn rename_node(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        name: &str,
    ) -> Result<Node, AppError> {
        self.update_node(owner_id, space, node_id, Some(name), None)
            .await
    }

    pub async fn move_node(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        parent_id: Option<&str>,
    ) -> Result<Node, AppError> {
        self.update_node(owner_id, space, node_id, None, Some(parent_id))
            .await
    }

    pub async fn copy_node(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        parent_id: Option<&str>,
    ) -> Result<Node, AppError> {
        self.store
            .copy_node(owner_id, space, node_id, parent_id, self.clock.now())
            .await
    }

    pub async fn batch_move_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_ids: &[String],
        parent_id: Option<&str>,
    ) -> Result<Vec<crate::BatchNodeResult>, AppError> {
        validate_batch_node_ids(node_ids)?;
        let mut results = Vec::with_capacity(node_ids.len());
        for node_id in node_ids {
            let outcome = self.move_node(owner_id, space, node_id, parent_id).await;
            results.push(batch_node_result(node_id, outcome));
        }
        Ok(results)
    }

    pub async fn batch_copy_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_ids: &[String],
        parent_id: Option<&str>,
    ) -> Result<Vec<crate::BatchNodeResult>, AppError> {
        validate_batch_node_ids(node_ids)?;
        let mut results = Vec::with_capacity(node_ids.len());
        for node_id in node_ids {
            let outcome = self.copy_node(owner_id, space, node_id, parent_id).await;
            results.push(batch_node_result(node_id, outcome));
        }
        Ok(results)
    }

    pub async fn archive_manifest(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_ids: &[String],
    ) -> Result<crate::ArchiveManifest, AppError> {
        validate_batch_node_ids(node_ids)?;
        let selected = node_ids.iter().collect::<std::collections::HashSet<_>>();
        let mut plans = Vec::with_capacity(node_ids.len());
        let mut total_nodes = 0usize;
        for node_id in node_ids {
            let root = self.get_node(owner_id, space, node_id).await?;
            if root.name.starts_with('.') {
                return Err(AppError::NotFound("节点不存在".to_string()));
            }
            let subtree = self
                .store
                .list_subtree_nodes(owner_id, space, node_id)
                .await?;
            total_nodes = total_nodes.saturating_add(subtree.len());
            if total_nodes > 10_000 {
                return Err(AppError::BadRequest(
                    "单个压缩包最多包含 10000 个项目".to_string(),
                ));
            }
            if subtree
                .iter()
                .any(|node| node.id != root.id && selected.contains(&node.id))
            {
                return Err(AppError::BadRequest(
                    "打包列表不能同时包含父目录和其中的项目".to_string(),
                ));
            }
            plans.push((root.id, subtree));
        }

        let mut used_paths = std::collections::HashSet::new();
        let mut entries = Vec::new();
        let mut first_path = None;
        for (root_id, subtree) in plans {
            let mut node_paths = std::collections::HashMap::new();
            for node in subtree {
                let candidate = if node.id == root_id {
                    archive_segment(&node.name)
                } else {
                    let parent = node
                        .parent_id
                        .as_deref()
                        .and_then(|parent| node_paths.get(parent))
                        .ok_or_else(|| {
                            AppError::Internal("目录树缺少父节点，无法生成压缩包".to_string())
                        })?;
                    format!("{parent}/{}", archive_segment(&node.name))
                };
                let path =
                    unique_archive_path(&mut used_paths, &candidate, node.kind == NodeKind::File);
                if first_path.is_none() {
                    first_path = Some(path.clone());
                }
                node_paths.insert(node.id.clone(), path.clone());
                entries.push(crate::ArchiveEntry {
                    node_id: node.id,
                    path,
                    kind: node.kind,
                });
            }
        }
        let filename = if node_ids.len() == 1 {
            let root = first_path
                .as_deref()
                .and_then(|path| path.split('/').next())
                .unwrap_or("archive");
            format!("{root}.zip")
        } else {
            "RDrive-archive.zip".to_string()
        };
        Ok(crate::ArchiveManifest { filename, entries })
    }

    pub async fn trash_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_ids: &[String],
    ) -> Result<Vec<Node>, AppError> {
        if node_ids.is_empty() {
            return Err(AppError::BadRequest("至少选择一个节点".to_string()));
        }
        self.store
            .trash_nodes(owner_id, space, node_ids, self.clock.now())
            .await
    }

    pub async fn list_trash(
        &self,
        owner_id: &str,
        space: NodeSpace,
    ) -> Result<Vec<Node>, AppError> {
        self.store.list_trash(owner_id, space).await
    }

    pub async fn restore_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_ids: &[String],
    ) -> Result<Vec<Node>, AppError> {
        if node_ids.is_empty() {
            return Err(AppError::BadRequest("至少选择一个节点".to_string()));
        }
        self.store
            .restore_nodes(owner_id, space, node_ids, self.clock.now())
            .await
    }

    pub async fn purge_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_ids: &[String],
    ) -> Result<Vec<String>, AppError> {
        if node_ids.is_empty() {
            return Err(AppError::BadRequest("至少选择一个节点".to_string()));
        }
        self.store
            .purge_nodes(owner_id, space, node_ids, self.clock.now())
            .await
    }

    pub async fn original_info(
        &self,
        owner_id: &str,
        node_id: &str,
    ) -> Result<rdrive_domain::FileInfo, AppError> {
        if !self.store.node_visible(owner_id, node_id).await? {
            return Err(AppError::NotFound("文件不存在".to_string()));
        }
        self.store
            .get_file_info(owner_id, node_id, false)
            .await?
            .filter(|file| file.node.space == NodeSpace::Default)
            .ok_or_else(|| AppError::NotFound("文件不存在".to_string()))
    }

    pub async fn open_file(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        range: Option<(u64, Option<u64>)>,
    ) -> Result<OpenedFile, AppError> {
        let file = self
            .store
            .get_file_info(owner_id, node_id, false)
            .await?
            .ok_or_else(|| AppError::NotFound("文件不存在".to_string()))?;
        if file.node.space != space {
            return Err(AppError::NotFound("文件不存在".to_string()));
        }
        let node_id = file.node.id.clone();
        let opened = self.open_blob_file(file, range).await?;
        let _ = self
            .store
            .touch_recent_access(owner_id, &node_id, self.clock.now())
            .await;
        Ok(opened)
    }

    pub async fn list_file_versions(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
    ) -> Result<Vec<crate::NodeVersionView>, AppError> {
        let _ = self.store.prune_file_history(self.clock.now()).await?;
        let node = self.get_node(owner_id, space, node_id).await?;
        if node.kind != NodeKind::File {
            return Err(AppError::NotFound("文件不存在".to_string()));
        }
        self.store
            .list_node_versions(owner_id, space, node_id)
            .await
    }

    pub async fn open_file_version(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        version_id: &str,
        range: Option<(u64, Option<u64>)>,
    ) -> Result<OpenedFile, AppError> {
        let version = self
            .store
            .get_node_version(owner_id, space, node_id, version_id)
            .await?
            .ok_or_else(|| AppError::NotFound("历史版本不存在".to_string()))?;
        let opened = self.open_blob_file(version.file, range).await?;
        let _ = self
            .store
            .touch_recent_access(owner_id, node_id, self.clock.now())
            .await;
        Ok(opened)
    }

    pub async fn restore_file_version(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        version_id: &str,
    ) -> Result<Node, AppError> {
        self.store
            .restore_node_version(owner_id, space, node_id, version_id, self.clock.now())
            .await
    }

    pub async fn delete_file_version(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        version_id: &str,
    ) -> Result<(), AppError> {
        self.store
            .delete_node_version(owner_id, space, node_id, version_id, self.clock.now())
            .await
    }

    pub(crate) async fn open_blob_file(
        &self,
        file: rdrive_domain::FileInfo,
        range: Option<(u64, Option<u64>)>,
    ) -> Result<OpenedFile, AppError> {
        let size = u64::try_from(file.blob.size_bytes)
            .map_err(|_| AppError::Internal("对象大小无效".to_string()))?;
        let (start, end) = resolve_range(range, size)?;
        let len = end.saturating_sub(start);
        let reader = self.blobs.open(&file.blob.locator(), start, len).await?;
        let etag = file
            .node
            .current_version_id
            .clone()
            .unwrap_or_else(|| file.node.id.clone());
        Ok(OpenedFile {
            content_type: file.node.mime_type.clone(),
            node: file.node,
            range_start: start,
            range_len: len,
            total_size: size,
            etag,
            cacheable: false,
            reader,
        })
    }

    pub async fn open_derivative(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        profile: &str,
        range: Option<(u64, Option<u64>)>,
    ) -> Result<OpenedFile, AppError> {
        if !matches!(
            profile,
            "preview_web" | "thumb_sm" | "thumb_md" | "motion_preview" | "motion_poster"
        ) {
            return Err(AppError::BadRequest("未知的派生资源类型".to_string()));
        }
        let file = self
            .store
            .get_file_info(owner_id, node_id, false)
            .await?
            .ok_or_else(|| AppError::NotFound("文件不存在".to_string()))?;
        if file.node.space != space {
            return Err(AppError::NotFound("文件不存在".to_string()));
        }
        let derivative = self
            .store
            .get_derivative(owner_id, space, node_id, profile)
            .await?
            .ok_or_else(|| AppError::NotFound("派生资源尚未生成".to_string()))?;
        let size = u64::try_from(derivative.size_bytes)
            .map_err(|_| AppError::Internal("派生对象大小无效".to_string()))?;
        let (start, end) = resolve_range(range, size)?;
        let len = end.saturating_sub(start);
        let etag = derivative.id.clone();
        let locator = BlobLocator::new(
            derivative.storage_id.clone(),
            derivative.storage_key.clone(),
        );
        let reader = self.blobs.open(&locator, start, len).await?;
        Ok(OpenedFile {
            content_type: derivative.mime_type,
            node: file.node,
            range_start: start,
            range_len: len,
            total_size: size,
            etag,
            cacheable: true,
            reader,
        })
    }
}

fn validate_batch_node_ids(node_ids: &[String]) -> Result<(), AppError> {
    if node_ids.is_empty() {
        return Err(AppError::BadRequest("至少选择一个节点".to_string()));
    }
    if node_ids.len() > 200 {
        return Err(AppError::BadRequest("单次最多操作 200 个节点".to_string()));
    }
    let unique = node_ids.iter().collect::<std::collections::HashSet<_>>();
    if unique.len() != node_ids.len() {
        return Err(AppError::BadRequest("节点 ID 不能重复".to_string()));
    }
    Ok(())
}

fn batch_node_result(source_id: &str, outcome: Result<Node, AppError>) -> crate::BatchNodeResult {
    match outcome {
        Ok(node) => crate::BatchNodeResult {
            source_id: source_id.to_string(),
            success: true,
            node: Some(node),
            error: None,
        },
        Err(error) => crate::BatchNodeResult {
            source_id: source_id.to_string(),
            success: false,
            node: None,
            error: Some(crate::BatchNodeError {
                code: error.code().to_string(),
                message: error.to_string(),
            }),
        },
    }
}

fn archive_segment(name: &str) -> String {
    if name == "." || name == ".." {
        return "_".to_string();
    }
    let cleaned = name
        .chars()
        .map(|character| {
            if character == '/' || character == '\\' || character.is_control() {
                '_'
            } else {
                character
            }
        })
        .collect::<String>();
    if cleaned.is_empty() {
        "_".to_string()
    } else {
        cleaned
    }
}

fn unique_archive_path(
    used: &mut std::collections::HashSet<String>,
    candidate: &str,
    is_file: bool,
) -> String {
    if used.insert(candidate.to_lowercase()) {
        return candidate.to_string();
    }
    for number in 2..=10_000 {
        let (directory, name) = candidate
            .rsplit_once('/')
            .map_or((None, candidate), |(directory, name)| {
                (Some(directory), name)
            });
        let (stem, extension) = if is_file {
            name.rsplit_once('.')
                .filter(|(stem, extension)| !stem.is_empty() && !extension.is_empty())
                .map_or((name, None), |(stem, extension)| (stem, Some(extension)))
        } else {
            (name, None)
        };
        let renamed = format!(
            "{stem} ({number}){}",
            extension.map_or(String::new(), |value| format!(".{value}"))
        );
        let path = directory.map_or(renamed.clone(), |directory| {
            format!("{directory}/{renamed}")
        });
        if used.insert(path.to_lowercase()) {
            return path;
        }
    }
    format!("{candidate}-{}", uuid::Uuid::now_v7())
}
