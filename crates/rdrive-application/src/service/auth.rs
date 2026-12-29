use super::*;

impl DriveService {
    pub async fn initialize_owner(&self, input: InitializeOwner) -> Result<AuthResult, AppError> {
        if self.store.has_users().await? {
            return Err(AppError::Conflict("系统已经初始化".to_string()));
        }
        let username = validate_username(&input.username)?;
        validate_password(&input.password)?;
        let now = self.clock.now();
        let user = User {
            id: new_id(),
            username,
            password_hash: self.hasher.hash(&input.password).await?,
            quota_bytes: self.config.default_quota_bytes,
            used_bytes: 0,
            reserved_bytes: 0,
            created_at: now,
            avatar_updated_at: None,
        };
        let user = self.store.create_initial_user(&user).await?;
        self.issue_session(&user, now).await
    }

    pub async fn login(&self, input: LoginRequest) -> Result<AuthResult, AppError> {
        let user = self
            .store
            .user_by_username(input.username.trim())
            .await?
            .ok_or(AppError::Unauthorized)?;
        if !self
            .hasher
            .verify(&input.password, &user.password_hash)
            .await?
        {
            return Err(AppError::Unauthorized);
        }
        self.issue_session(&user, self.clock.now()).await
    }

    pub(crate) async fn issue_session(
        &self,
        user: &User,
        now: DateTime<Utc>,
    ) -> Result<AuthResult, AppError> {
        let token = random_token(32);
        let token_hash = token_hash(&token);
        let expires_at = now + Duration::hours(self.config.session_ttl_hours);
        self.store
            .insert_session(&new_id(), &user.id, &token_hash, expires_at, now)
            .await?;
        Ok(AuthResult {
            token,
            user: user.clone(),
            expires_at,
        })
    }

    pub async fn authenticate_session(&self, token: &str) -> Result<User, AppError> {
        self.store
            .user_by_session(&token_hash(token), self.clock.now())
            .await?
            .ok_or(AppError::Unauthorized)
    }

    pub async fn session_active(&self, owner_id: &str, token: &str) -> Result<bool, AppError> {
        self.store
            .session_active(owner_id, &token_hash(token), self.clock.now())
            .await
    }

    pub async fn logout(&self, token: &str) -> Result<(), AppError> {
        let hash = token_hash(token);
        let now = self.clock.now();
        if let Some(user) = self.store.user_by_session(&hash, now).await? {
            self.store.revoke_vault_grants(&user.id, now).await?;
        }
        self.store.delete_session(&hash).await
    }

    pub async fn user_avatar(&self, owner_id: &str) -> Result<OpenedAvatar, AppError> {
        let avatar = self
            .store
            .user_avatar(owner_id)
            .await?
            .ok_or_else(|| AppError::NotFound("未设置头像".to_string()))?;
        let size = u64::try_from(avatar.size_bytes)
            .map_err(|_| AppError::Internal("头像大小无效".to_string()))?;
        let mut reader = self.blobs.open(&avatar.locator(), 0, size).await?;
        let mut bytes = Vec::with_capacity(avatar.size_bytes.max(0) as usize);
        reader
            .read_to_end(&mut bytes)
            .await
            .map_err(|error| AppError::Internal(format!("读取头像失败: {error}")))?;
        Ok(OpenedAvatar {
            mime_type: avatar.mime_type,
            bytes,
            updated_at: avatar.updated_at,
        })
    }

    pub async fn update_avatar(&self, owner_id: &str, bytes: Bytes) -> Result<User, AppError> {
        if bytes.is_empty() {
            return Err(AppError::BadRequest("头像文件不能为空".to_string()));
        }
        if bytes.len() as i64 > self.site_settings().await?.max_avatar_bytes {
            return Err(AppError::PayloadTooLarge("头像文件超过大小限制".into()));
        }
        let (mime_type, extension) = detect_avatar_format(&bytes).ok_or_else(|| {
            AppError::BadRequest("仅支持 PNG、JPEG、GIF 与 WebP 头像图片".to_string())
        })?;
        let now = self.clock.now();
        let storage_id = self.blobs.default_storage_id().to_string();
        let storage_key = format!("avatars/{owner_id}/{}.{}", Uuid::now_v7(), extension);
        let target = BlobLocator::new(storage_id.clone(), storage_key.clone());
        let stored = self.blobs.put_bytes(&target, bytes).await?;
        let avatar = StoredUserAvatar {
            owner_id: owner_id.to_string(),
            storage_id,
            storage_key,
            mime_type: mime_type.to_string(),
            size_bytes: stored.size_bytes,
            updated_at: now,
        };
        let previous = match self.store.replace_user_avatar(&avatar).await {
            Ok(previous) => previous,
            Err(error) => {
                let _ = self.blobs.delete(&target).await;
                return Err(error);
            }
        };
        if let Some(previous) = previous {
            let _ = self.blobs.delete(&previous.locator()).await;
        }
        self.store
            .user_by_id(owner_id)
            .await?
            .ok_or_else(|| AppError::NotFound("用户不存在".to_string()))
    }

    pub async fn delete_avatar(&self, owner_id: &str) -> Result<User, AppError> {
        if let Some(previous) = self.store.delete_user_avatar(owner_id).await? {
            let _ = self.blobs.delete(&previous.locator()).await;
        }
        self.store
            .user_by_id(owner_id)
            .await?
            .ok_or_else(|| AppError::NotFound("用户不存在".to_string()))
    }
}
