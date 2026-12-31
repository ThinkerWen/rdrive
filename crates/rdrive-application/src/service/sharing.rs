use super::*;

const MAX_SHARE_TARGETS: usize = 200;

struct PublicAccess {
    link: AccessLink,
    unlocked: bool,
}

impl DriveService {
    pub async fn create_link(
        &self,
        owner_id: &str,
        input: CreateLink,
    ) -> Result<AccessLink, AppError> {
        let now = self.clock.now();
        if let Some(expires_at) = input.expires_at
            && expires_at <= now
        {
            return Err(AppError::BadRequest("过期时间必须晚于当前时间".to_string()));
        }
        if input.max_views.is_some_and(|value| value <= 0)
            || input.max_downloads.is_some_and(|value| value <= 0)
        {
            return Err(AppError::BadRequest("访问次数上限必须大于零".to_string()));
        }

        let mut target_node_id = None;
        let mut collection_id = None;
        let target_name;
        let kind;
        let mut target_ids = Vec::new();
        let mut upload_max_files = None;
        let mut upload_max_file_size = None;
        let mut upload_max_total_size = None;
        let mut upload_allowed_extensions = None;
        let permissions;

        if let Some(collection_id_value) = input.collection_id {
            if input.node_id.is_some()
                || input.node_ids.as_ref().is_some_and(|ids| !ids.is_empty())
                || input.upload.is_some()
            {
                return Err(AppError::BadRequest(
                    "相册分享不能同时指定文件或上传策略".to_string(),
                ));
            }
            let collection = self
                .store
                .get_collection(owner_id, &collection_id_value)
                .await?;
            collection_id = Some(collection.id.clone());
            target_name = collection.name;
            kind = "collection".to_string();
            permissions = normalize_permissions(input.permissions);
        } else {
            let mut ids = Vec::new();
            if let Some(node_id) = input.node_id {
                ids.push(node_id);
            }
            if let Some(node_ids) = input.node_ids {
                ids.extend(node_ids);
            }
            let mut unique = Vec::new();
            for id in ids {
                if !id.trim().is_empty() && !unique.contains(&id) {
                    unique.push(id);
                }
            }
            if unique.is_empty() {
                return Err(AppError::BadRequest(
                    "请指定要分享的文件、文件夹或相册".to_string(),
                ));
            }
            if unique.len() > MAX_SHARE_TARGETS {
                return Err(AppError::BadRequest(format!(
                    "一次最多分享 {MAX_SHARE_TARGETS} 个目标"
                )));
            }

            let mut nodes = Vec::with_capacity(unique.len());
            for node_id in &unique {
                let node = self.get_node(owner_id, NodeSpace::Default, node_id).await?;
                if !self.store.node_visible(owner_id, &node.id).await? {
                    return Err(AppError::NotFound("要分享的文件不存在".to_string()));
                }
                nodes.push(node);
            }

            if input.upload.is_some() {
                if nodes.len() != 1 {
                    return Err(AppError::BadRequest(
                        "收集链接只能指定一个目标文件夹".to_string(),
                    ));
                }
                let node = &nodes[0];
                if node.kind != NodeKind::Folder {
                    return Err(AppError::BadRequest(
                        "收集链接的目标必须是文件夹".to_string(),
                    ));
                }
                let normalized = normalize_upload_policy(input.upload.unwrap_or_default())?;
                upload_max_files = normalized.max_files;
                upload_max_file_size = normalized.max_file_size;
                upload_max_total_size = normalized.max_total_size;
                upload_allowed_extensions = normalized
                    .allowed_extensions
                    .map(|extensions| extensions.join(","));
                target_node_id = Some(node.id.clone());
                target_name = node.name.clone();
                kind = "upload".to_string();
                permissions = vec!["upload".to_string()];
            } else if nodes.len() == 1 {
                let node = &nodes[0];
                target_node_id = Some(node.id.clone());
                target_name = node.name.clone();
                kind = match node.kind {
                    NodeKind::Folder => "folder".to_string(),
                    NodeKind::File => "file".to_string(),
                };
                permissions = normalize_permissions(input.permissions);
            } else {
                target_ids = unique;
                target_name = format!("{} 项", nodes.len());
                kind = "multi".to_string();
                permissions = normalize_permissions(input.permissions);
            }
        }

        let password_hash = self.hash_share_password(input.password.as_deref()).await?;
        let token = self.unique_share_token().await?;
        let link = AccessLink {
            id: new_id(),
            token,
            owner_id: owner_id.to_string(),
            target_node_id,
            target_name,
            capabilities: permissions.join(","),
            password_hash,
            expires_at: input.expires_at,
            max_views: input.max_views,
            max_downloads: input.max_downloads,
            view_count: 0,
            download_count: 0,
            status: "active".to_string(),
            created_at: now,
            last_accessed_at: None,
            kind,
            collection_id,
            upload_max_files,
            upload_max_file_size,
            upload_max_total_size,
            upload_allowed_extensions,
            upload_count: 0,
            upload_bytes: 0,
        };
        self.store.insert_access_link(&link).await?;
        if !target_ids.is_empty() {
            self.store
                .insert_access_link_targets(&link.id, &target_ids, now)
                .await?;
        }
        Ok(link)
    }

    pub(crate) async fn unique_share_token(&self) -> Result<String, AppError> {
        for _ in 0..8 {
            let token: String = Alphanumeric
                .sample_iter(&mut OsRng)
                .take(10)
                .map(char::from)
                .collect();
            if self.store.access_link(&token).await?.is_none() {
                return Ok(token);
            }
        }
        Err(AppError::Internal("无法生成唯一分享短链".to_string()))
    }

    pub async fn list_links(&self, owner_id: &str) -> Result<Vec<AccessLink>, AppError> {
        self.store.list_access_links(owner_id).await
    }

    pub async fn share_target_count(&self, link: &AccessLink) -> Result<i64, AppError> {
        if link.kind == "multi" {
            self.store.share_link_target_count(&link.id).await
        } else {
            Ok(1)
        }
    }

    pub async fn revoke_link(&self, owner_id: &str, link_id: &str) -> Result<(), AppError> {
        self.store
            .revoke_access_link(owner_id, link_id, self.clock.now())
            .await
    }

    pub async fn update_link_password(
        &self,
        owner_id: &str,
        link_id: &str,
        password: Option<String>,
    ) -> Result<AccessLink, AppError> {
        let password_hash = self.hash_share_password(password.as_deref()).await?;
        let now = self.clock.now();
        self.store
            .update_access_link_password(owner_id, link_id, password_hash.as_deref(), now)
            .await
    }

    pub(crate) async fn hash_share_password(
        &self,
        password: Option<&str>,
    ) -> Result<Option<String>, AppError> {
        match password.filter(|value| !value.is_empty()) {
            Some(value) => {
                if value.chars().count() > 256 {
                    return Err(AppError::BadRequest(
                        "访问密码长度不能超过 256 个字符".to_string(),
                    ));
                }
                Ok(Some(self.hasher.hash(value).await?))
            }
            None => Ok(None),
        }
    }

    pub async fn public_link_info(&self, token: &str) -> Result<PublicLinkView, AppError> {
        self.public_link_info_for(token, None).await
    }

    pub async fn public_link_info_for(
        &self,
        token: &str,
        grant: Option<&str>,
    ) -> Result<PublicLinkView, AppError> {
        let now = self.clock.now();
        let access = self.resolve_public_link(token, grant, now).await?;
        let locked = access.link.password_hash.is_some() && !access.unlocked;
        if !locked
            && access.link.password_hash.is_none()
            && !self.store.increment_link_view(&access.link.id, now).await?
        {
            return Err(AppError::Gone("访问次数已用尽".to_string()));
        }

        let link = access.link;
        let mut view = link_view(link.clone(), locked);
        view.kind = link.kind.clone();
        if locked {
            return Ok(view);
        }
        if link.kind == "upload" {
            view.upload = Some(upload_policy_view(&link));
            return Ok(view);
        }

        let items = match link.kind.as_str() {
            "file" => {
                let file = self
                    .visible_file_info(&link, link.target_node_id.as_deref())
                    .await?;
                view.size_bytes = file.blob.size_bytes;
                view.mime_type = file.node.mime_type.clone();
                vec![
                    self.public_file_item(&file.node, file.blob.size_bytes)
                        .await?,
                ]
            }
            "folder" => {
                let folder_id = link
                    .target_node_id
                    .as_deref()
                    .ok_or_else(|| AppError::NotFound("分享的文件夹不存在".to_string()))?;
                self.ensure_visible_folder(&link.owner_id, folder_id)
                    .await?;
                self.store
                    .public_folder_items(&link.owner_id, folder_id)
                    .await?
            }
            "multi" => self.store.share_link_targets(&link.id).await?,
            "collection" => {
                let collection_id = link
                    .collection_id
                    .as_deref()
                    .ok_or_else(|| AppError::NotFound("分享的相册不存在".to_string()))?;
                self.store
                    .public_collection_items(&link.owner_id, collection_id)
                    .await?
            }
            _ => Vec::new(),
        };
        view.size_bytes = items
            .iter()
            .filter(|item| item.kind == "file")
            .map(|item| item.size_bytes)
            .sum();
        view.items = items;
        Ok(view)
    }

    pub async fn public_link_items(
        &self,
        token: &str,
        grant: Option<&str>,
        node_id: Option<&str>,
    ) -> Result<Vec<PublicShareItem>, AppError> {
        let now = self.clock.now();
        let access = self.resolve_public_link(token, grant, now).await?;
        if access.link.password_hash.is_some() && !access.unlocked {
            return Err(AppError::Unauthorized);
        }
        let link = access.link;
        if !has_capability(&link, "preview") || link.kind == "upload" {
            return Err(AppError::Forbidden("该链接未授予浏览权限".to_string()));
        }

        if let Some(node_id) = node_id {
            if !self.public_node_accessible(&link, node_id).await? {
                return Err(AppError::NotFound("分享的文件不存在".to_string()));
            }
            let node = self
                .store
                .get_node(&link.owner_id, node_id, false)
                .await?
                .filter(|node| node.space == NodeSpace::Default)
                .ok_or_else(|| AppError::NotFound("分享的文件不存在".to_string()))?;
            if node.kind != NodeKind::Folder {
                return Err(AppError::BadRequest("该分享项不是文件夹".to_string()));
            }
            return self
                .store
                .public_folder_items(&link.owner_id, node_id)
                .await;
        }

        match link.kind.as_str() {
            "file" => {
                let file = self
                    .visible_file_info(&link, link.target_node_id.as_deref())
                    .await?;
                Ok(vec![
                    self.public_file_item(&file.node, file.blob.size_bytes)
                        .await?,
                ])
            }
            "folder" => {
                let folder_id = link
                    .target_node_id
                    .as_deref()
                    .ok_or_else(|| AppError::NotFound("分享的文件夹不存在".to_string()))?;
                self.ensure_visible_folder(&link.owner_id, folder_id)
                    .await?;
                self.store
                    .public_folder_items(&link.owner_id, folder_id)
                    .await
            }
            "multi" => self.store.share_link_targets(&link.id).await,
            "collection" => {
                let collection_id = link
                    .collection_id
                    .as_deref()
                    .ok_or_else(|| AppError::NotFound("分享的相册不存在".to_string()))?;
                self.store
                    .public_collection_items(&link.owner_id, collection_id)
                    .await
            }
            _ => Ok(Vec::new()),
        }
    }

    pub async fn public_upload_policy(
        &self,
        token: &str,
        grant: Option<&str>,
    ) -> Result<PublicUploadPolicyView, AppError> {
        let access = self
            .resolve_public_link(token, grant, self.clock.now())
            .await?;
        if access.link.password_hash.is_some() && !access.unlocked {
            return Err(AppError::Unauthorized);
        }
        self.ensure_upload_link(&access.link).await?;
        Ok(upload_policy_view(&access.link))
    }

    pub async fn public_upload_file(
        &self,
        token: &str,
        grant: Option<&str>,
        name: &str,
        mime_type: &str,
        size_bytes: i64,
        stream: ChunkStream,
    ) -> Result<PublicUploadResult, AppError> {
        let now = self.clock.now();
        let access = self.resolve_public_link(token, grant, now).await?;
        if access.link.password_hash.is_some() && !access.unlocked {
            return Err(AppError::Unauthorized);
        }
        let link = access.link;
        self.ensure_upload_link(&link).await?;
        if size_bytes <= 0 {
            return Err(AppError::BadRequest("上传文件不能为空".to_string()));
        }
        let clean = clean_name(name);
        if !upload_extension_allowed(&clean, &link) {
            return Err(AppError::BadRequest("该文件类型不允许上传".to_string()));
        }
        if link
            .upload_max_file_size
            .is_some_and(|limit| size_bytes > limit)
        {
            return Err(AppError::PayloadTooLarge(
                "文件超过收集链接的单文件大小限制".to_string(),
            ));
        }
        if !self
            .store
            .reserve_link_upload(&link.id, size_bytes, now)
            .await?
        {
            return Err(AppError::QuotaExceeded(
                "收集链接上传配额已用尽".to_string(),
            ));
        }

        let mut session_id = None;
        let result = async {
            let folder_id = link
                .target_node_id
                .as_deref()
                .ok_or_else(|| AppError::NotFound("收集链接的目标目录不存在".to_string()))?;
            let session = self
                .initialize_upload(
                    &link.owner_id,
                    NodeSpace::Default,
                    NewUpload {
                        parent_id: Some(folder_id.to_string()),
                        name: clean.clone(),
                        size_bytes,
                        mime_type: mime_type.to_string(),
                        chunk_size: None,
                    },
                )
                .await?;
            session_id = Some(session.id.clone());
            self.stage_public_upload_stream(
                &link.owner_id,
                NodeSpace::Default,
                &session.id,
                stream,
            )
            .await?;

            let current = self
                .resolve_public_link(token, grant, self.clock.now())
                .await?;
            if current.link.password_hash.is_some() && !current.unlocked {
                return Err(AppError::Unauthorized);
            }
            self.ensure_upload_link(&current.link).await?;
            self.complete_upload(
                &link.owner_id,
                NodeSpace::Default,
                &session.id,
                UploadConflictPolicy::KeepBoth,
            )
            .await
        }
        .await;

        match result {
            Ok(_) => Ok(PublicUploadResult {
                name: clean,
                size_bytes,
            }),
            Err(error) => {
                if let Some(session_id) = session_id {
                    let _ = self
                        .cancel_upload(&link.owner_id, NodeSpace::Default, &session_id)
                        .await;
                }
                let _ = self.store.release_link_upload(&link.id, size_bytes).await;
                Err(error)
            }
        }
    }

    pub async fn unlock_link(&self, token: &str, password: &str) -> Result<UnlockGrant, AppError> {
        let now = self.clock.now();
        let link = self.active_link(token, now).await?;
        let hash = link
            .password_hash
            .as_deref()
            .ok_or_else(|| AppError::BadRequest("该链接不需要密码".to_string()))?;
        if !self.hasher.verify(password, hash).await? {
            return Err(AppError::Forbidden("访问密码错误".to_string()));
        }
        if !self.store.increment_link_view(&link.id, now).await? {
            return Err(AppError::Gone("访问次数已用尽".to_string()));
        }
        let grant_token = random_token(32);
        let expires_at = now + Duration::minutes(self.config.grant_ttl_minutes);
        self.store
            .create_access_grant(
                &new_id(),
                &link.id,
                &token_hash(&grant_token),
                expires_at,
                now,
            )
            .await?;
        Ok(UnlockGrant {
            token: grant_token,
            expires_at,
        })
    }

    pub async fn open_public_file(
        &self,
        token: &str,
        grant: Option<&str>,
        range: Option<(u64, Option<u64>)>,
    ) -> Result<OpenedFile, AppError> {
        let now = self.clock.now();
        let access = self.resolve_public_link(token, grant, now).await?;
        if access.link.password_hash.is_some() && !access.unlocked {
            return Err(AppError::Unauthorized);
        }
        let link = access.link;
        let node_id = link
            .target_node_id
            .clone()
            .ok_or_else(|| AppError::NotFound("分享的文件不存在".to_string()))?;
        self.open_public_node_with_link(&link, &node_id, range, true)
            .await
    }

    pub async fn open_public_node(
        &self,
        token: &str,
        grant: Option<&str>,
        node_id: &str,
        range: Option<(u64, Option<u64>)>,
    ) -> Result<OpenedFile, AppError> {
        let access = self
            .resolve_public_link(token, grant, self.clock.now())
            .await?;
        if access.link.password_hash.is_some() && !access.unlocked {
            return Err(AppError::Unauthorized);
        }
        self.open_public_node_with_link(&access.link, node_id, range, true)
            .await
    }

    pub async fn open_public_node_preview(
        &self,
        token: &str,
        grant: Option<&str>,
        node_id: &str,
        range: Option<(u64, Option<u64>)>,
    ) -> Result<OpenedFile, AppError> {
        let access = self
            .resolve_public_link(token, grant, self.clock.now())
            .await?;
        if access.link.password_hash.is_some() && !access.unlocked {
            return Err(AppError::Unauthorized);
        }
        self.open_public_node_with_link(&access.link, node_id, range, false)
            .await
    }

    async fn public_file_item(&self, node: &Node, size: i64) -> Result<PublicShareItem, AppError> {
        let mut item = share_item_from_node(node, size);
        if node.mime_type.starts_with("image/") {
            item.has_motion = self
                .store
                .get_derivative(
                    &node.owner_id,
                    NodeSpace::Default,
                    &node.id,
                    "motion_preview",
                )
                .await?
                .is_some();
        }
        Ok(item)
    }

    pub async fn open_public_motion(
        &self,
        token: &str,
        grant: Option<&str>,
        node_id: &str,
        range: Option<(u64, Option<u64>)>,
    ) -> Result<OpenedFile, AppError> {
        let access = self
            .resolve_public_link(token, grant, self.clock.now())
            .await?;
        let link = &access.link;
        if link.password_hash.is_some() && !access.unlocked {
            return Err(AppError::Unauthorized);
        }
        self.authorize_public_node(link, node_id, "preview").await?;
        self.open_derivative(
            &link.owner_id,
            NodeSpace::Default,
            node_id,
            "motion_preview",
            range,
        )
        .await
    }

    async fn authorize_public_node(
        &self,
        link: &AccessLink,
        node_id: &str,
        capability: &str,
    ) -> Result<(), AppError> {
        if !has_capability(link, capability) {
            return Err(AppError::Forbidden("该链接未授予访问权限".to_string()));
        }
        if !self.public_node_accessible(link, node_id).await? {
            return Err(AppError::NotFound("分享的文件不存在".to_string()));
        }
        Ok(())
    }

    async fn open_public_node_with_link(
        &self,
        link: &AccessLink,
        node_id: &str,
        range: Option<(u64, Option<u64>)>,
        count_download: bool,
    ) -> Result<OpenedFile, AppError> {
        let capability = if count_download {
            "download"
        } else {
            "preview"
        };
        self.authorize_public_node(link, node_id, capability)
            .await?;
        let file = self
            .visible_file_info(link, Some(node_id))
            .await
            .map_err(|_| AppError::NotFound("分享的文件不存在".to_string()))?;
        if count_download
            && !self
                .store
                .increment_link_download(&link.id, self.clock.now())
                .await?
        {
            return Err(AppError::Gone("下载次数已用尽".to_string()));
        }
        self.open_blob_file(file, range).await
    }

    async fn resolve_public_link(
        &self,
        token: &str,
        grant: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<PublicAccess, AppError> {
        let link = self.active_link(token, now).await?;
        let unlocked = match link.password_hash.as_deref() {
            None => true,
            Some(_) => match grant {
                Some(grant) => {
                    self.store
                        .validate_access_grant(&link.id, &token_hash(grant), now)
                        .await?
                }
                None => false,
            },
        };
        Ok(PublicAccess { link, unlocked })
    }

    async fn ensure_upload_link(&self, link: &AccessLink) -> Result<(), AppError> {
        if link.kind != "upload" || !has_capability(link, "upload") {
            return Err(AppError::Forbidden("该链接不是文件收集链接".to_string()));
        }
        let folder_id = link
            .target_node_id
            .as_deref()
            .ok_or_else(|| AppError::NotFound("收集链接的目标目录不存在".to_string()))?;
        self.ensure_visible_folder(&link.owner_id, folder_id).await
    }

    async fn ensure_visible_folder(&self, owner_id: &str, folder_id: &str) -> Result<(), AppError> {
        if !self.store.node_visible(owner_id, folder_id).await? {
            return Err(AppError::NotFound("分享的文件夹不存在".to_string()));
        }
        let node = self
            .store
            .get_node(owner_id, folder_id, false)
            .await?
            .filter(|node| node.space == NodeSpace::Default)
            .ok_or_else(|| AppError::NotFound("分享的文件夹不存在".to_string()))?;
        if node.kind != NodeKind::Folder {
            return Err(AppError::NotFound("分享的文件夹不存在".to_string()));
        }
        Ok(())
    }

    async fn visible_file_info(
        &self,
        link: &AccessLink,
        node_id: Option<&str>,
    ) -> Result<rdrive_domain::FileInfo, AppError> {
        let node_id = node_id.ok_or_else(|| AppError::NotFound("分享的文件不存在".to_string()))?;
        if !self.store.node_visible(&link.owner_id, node_id).await? {
            return Err(AppError::NotFound("分享的文件不存在".to_string()));
        }
        let file = self
            .store
            .get_file_info(&link.owner_id, node_id, false)
            .await?
            .ok_or_else(|| AppError::NotFound("分享的文件不存在".to_string()))?;
        if file.node.space != NodeSpace::Default || file.node.kind != NodeKind::File {
            return Err(AppError::NotFound("分享的文件不存在".to_string()));
        }
        Ok(file)
    }

    async fn public_node_accessible(
        &self,
        link: &AccessLink,
        node_id: &str,
    ) -> Result<bool, AppError> {
        if !self.store.node_visible(&link.owner_id, node_id).await? {
            return Ok(false);
        }
        match link.kind.as_str() {
            "file" => Ok(link.target_node_id.as_deref() == Some(node_id)),
            "folder" | "upload" => {
                let folder_id = link.target_node_id.as_deref().unwrap_or_default();
                if folder_id.is_empty() {
                    return Ok(false);
                }
                self.store
                    .node_in_shared_folder(&link.owner_id, node_id, folder_id, true)
                    .await
            }
            "multi" => {
                let targets = self.store.share_link_targets(&link.id).await?;
                if targets.iter().any(|target| target.id == node_id) {
                    return Ok(true);
                }
                for target in targets.into_iter().filter(|target| target.kind == "folder") {
                    if self
                        .store
                        .node_in_shared_folder(&link.owner_id, node_id, &target.id, true)
                        .await?
                    {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            "collection" => {
                let collection_id = link.collection_id.as_deref().unwrap_or_default();
                if collection_id.is_empty() {
                    return Ok(false);
                }
                self.store
                    .node_visible_in_collection(&link.owner_id, collection_id, node_id)
                    .await
            }
            _ => Ok(false),
        }
    }

    async fn stage_public_upload_stream(
        &self,
        owner_id: &str,
        space: NodeSpace,
        session_id: &str,
        mut stream: ChunkStream,
    ) -> Result<(), AppError> {
        let upload = self.upload_session(owner_id, space, session_id).await?;
        let chunk_size = usize::try_from(upload.chunk_size)
            .map_err(|_| AppError::Internal("上传分片大小无效".to_string()))?;
        if chunk_size == 0 {
            return Err(AppError::Internal("上传分片大小无效".to_string()));
        }
        let mut buffer = bytes::BytesMut::with_capacity(chunk_size);
        let mut part_no = 1_i64;
        let mut received = 0_i64;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk
                .map_err(|error| AppError::BadRequest(format!("读取上传文件失败: {error}")))?;
            received = received.saturating_add(chunk.len() as i64);
            if received > upload.size_bytes {
                return Err(AppError::BadRequest(
                    "上传内容超过声明的文件大小".to_string(),
                ));
            }
            buffer.extend_from_slice(&chunk);
            while part_no <= upload.part_count {
                let expected = if part_no == upload.part_count {
                    upload.size_bytes - (upload.part_count - 1) * upload.chunk_size
                } else {
                    upload.chunk_size
                } as usize;
                if buffer.len() < expected {
                    break;
                }
                let part = buffer.split_to(expected).freeze();
                let part_stream: ChunkStream = Box::pin(stream::iter(vec![Ok(part)]));
                self.stage_part(owner_id, space, session_id, part_no, part_stream)
                    .await?;
                part_no += 1;
            }
        }
        if received != upload.size_bytes || part_no <= upload.part_count || !buffer.is_empty() {
            return Err(AppError::BadRequest("上传内容大小与声明不一致".to_string()));
        }
        Ok(())
    }

    pub(crate) async fn active_link(
        &self,
        token: &str,
        now: DateTime<Utc>,
    ) -> Result<AccessLink, AppError> {
        let link = self
            .store
            .access_link(token)
            .await?
            .ok_or_else(|| AppError::NotFound("访问链接不存在".to_string()))?;
        if link.status != "active" {
            return Err(AppError::Gone("访问链接已失效".to_string()));
        }
        if link.expires_at.is_some_and(|expires_at| expires_at <= now) {
            return Err(AppError::Gone("访问链接已过期".to_string()));
        }
        Ok(link)
    }
}

fn has_capability(link: &AccessLink, capability: &str) -> bool {
    link.capabilities
        .split(',')
        .any(|value| value.trim() == capability)
}

fn share_item_from_node(node: &Node, size_bytes: i64) -> PublicShareItem {
    PublicShareItem {
        id: node.id.clone(),
        name: node.name.clone(),
        kind: match node.kind {
            NodeKind::Folder => "folder".to_string(),
            NodeKind::File => "file".to_string(),
        },
        size_bytes,
        mime_type: node.mime_type.clone(),
        asset_id: None,
        has_motion: false,
    }
}

fn upload_policy_view(link: &AccessLink) -> PublicUploadPolicyView {
    PublicUploadPolicyView {
        allowed_extensions: link
            .upload_allowed_extensions
            .as_deref()
            .unwrap_or_default()
            .split(',')
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
            .collect(),
        max_files: link.upload_max_files,
        max_file_size: link.upload_max_file_size,
        max_total_size: link.upload_max_total_size,
        uploaded_files: link.upload_count,
        uploaded_bytes: link.upload_bytes,
    }
}

fn normalize_upload_policy(input: UploadPolicyInput) -> Result<UploadPolicyInput, AppError> {
    for (label, value) in [
        ("文件数量上限", input.max_files),
        ("单文件大小上限", input.max_file_size),
        ("总容量上限", input.max_total_size),
    ] {
        if value.is_some_and(|value| value <= 0) {
            return Err(AppError::BadRequest(format!("{label}必须大于零")));
        }
    }
    let mut extensions = Vec::new();
    for raw in input.allowed_extensions.unwrap_or_default() {
        let extension = raw.trim().trim_start_matches('.').to_ascii_lowercase();
        if extension.is_empty() {
            continue;
        }
        if extension.len() > 16
            || !extension
                .chars()
                .all(|character| character.is_ascii_alphanumeric())
        {
            return Err(AppError::BadRequest(format!("扩展名 {raw} 格式无效")));
        }
        if !extensions.contains(&extension) {
            extensions.push(extension);
        }
    }
    if extensions.len() > 64 {
        return Err(AppError::BadRequest("允许的扩展名最多 64 个".to_string()));
    }
    Ok(UploadPolicyInput {
        allowed_extensions: (!extensions.is_empty()).then_some(extensions),
        max_files: input.max_files,
        max_file_size: input.max_file_size,
        max_total_size: input.max_total_size,
    })
}

fn upload_extension_allowed(name: &str, link: &AccessLink) -> bool {
    let Some(allowed) = link
        .upload_allowed_extensions
        .as_deref()
        .filter(|value| !value.is_empty())
    else {
        return true;
    };
    name.rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .is_some_and(|extension| allowed.split(',').any(|value| value == extension))
}
