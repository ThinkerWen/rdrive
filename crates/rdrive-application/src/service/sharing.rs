use super::*;

impl DriveService {
    pub async fn create_link(
        &self,
        owner_id: &str,
        input: CreateLink,
    ) -> Result<AccessLink, AppError> {
        let node = self
            .get_node(owner_id, NodeSpace::Default, &input.node_id)
            .await?;
        if node.kind != NodeKind::File {
            return Err(AppError::BadRequest("当前版本仅支持分享文件".to_string()));
        }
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
        let permissions = normalize_permissions(input.permissions);
        let password_hash = self.hash_share_password(input.password.as_deref()).await?;
        let token = self.unique_share_token().await?;
        let link = AccessLink {
            id: new_id(),
            token,
            owner_id: owner_id.to_string(),
            target_node_id: node.id,
            target_name: node.name,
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
        };
        self.store.insert_access_link(&link).await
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
        let now = self.clock.now();
        let link = self.active_link(token, now).await?;
        let locked = link.password_hash.is_some();
        if !locked && !self.store.increment_link_view(&link.id, now).await? {
            return Err(AppError::Gone("访问次数已用尽".to_string()));
        }
        let file = self
            .store
            .get_file_info(&link.owner_id, &link.target_node_id, true)
            .await?
            .ok_or_else(|| AppError::NotFound("分享的文件不存在".to_string()))?;
        if file.node.space != NodeSpace::Default {
            return Err(AppError::NotFound("分享的文件不存在".to_string()));
        }
        let mut view = link_view(link, locked);
        view.size_bytes = file.blob.size_bytes;
        view.mime_type = file.node.mime_type;
        Ok(view)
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
        let link = self.active_link(token, now).await?;
        if link.password_hash.is_some() {
            let grant = grant.ok_or(AppError::Unauthorized)?;
            if !self
                .store
                .validate_access_grant(&link.id, &token_hash(grant), now)
                .await?
            {
                return Err(AppError::Unauthorized);
            }
        }
        if link.capabilities.split(',').all(|item| item != "download") {
            return Err(AppError::Forbidden("该链接未授予下载权限".to_string()));
        }
        if !self.store.increment_link_download(&link.id, now).await? {
            return Err(AppError::Gone("下载次数已用尽".to_string()));
        }
        let file = self
            .store
            .get_file_info(&link.owner_id, &link.target_node_id, true)
            .await?
            .ok_or_else(|| AppError::NotFound("分享的文件不存在".to_string()))?;
        if file.node.space != NodeSpace::Default {
            return Err(AppError::NotFound("分享的文件不存在".to_string()));
        }
        self.open_blob_file(file, range).await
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
