use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashMap, HashSet},
    io::SeekFrom,
    sync::{Arc, RwLock},
};

use bytes::Bytes;
use chrono::{DateTime, Datelike, Duration, Utc};
use rand::{
    RngCore,
    distributions::{Alphanumeric, Distribution},
    rngs::OsRng,
};
use rdrive_domain::{
    AccessLink, AppError, BlobLocator, Collection, Device, Document, MediaAsset, MediaMetadataView,
    MediaSearchFilter, Node, NodeKind, NodeSpace, SyncProfile, UploadConflictPolicy, UploadPart,
    UploadSession, User, clean_name, is_text_mime, media_kind,
};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;
use uuid::Uuid;

use crate::models::{
    ApiTokenRecord, AppConfig, AuthResult, CleanupReport, CollectionInput, CompletedDerivative,
    CompletedMediaProcessing, CreateLink, DeviceSession, DocumentInput, ImagebedAuthorizationView,
    ImagebedImageView, ImagebedSettingsUpdate, ImagebedSettingsView, ImagebedUploadInput,
    ImagebedUploadView, InitializeOwner, IssuedImagebedAuthorization, LoginRequest,
    MediaDuplicateGroup, MediaMapCluster, MediaMemoryGroup, MediaPage, MediaProcessInput,
    MediaStackGroup, MotionSourceInput, NewBlob, NewImagePublication, NewUpload, OpenedAvatar,
    OpenedFile, OpenedPublicImage, PairDeviceInput, PublicLinkView, ResetImagebedAuthorization,
    S3StorageSettings, S3StorageSettingsUpdate, StorageBackend, StorageSettings,
    StorageSettingsSource, StorageSettingsUpdate, StorageSettingsView, StoredUserAvatar,
    SyncApplyResult, SyncBootstrap, SyncDelta, SyncMutation, SyncProfileInput, UnlockGrant,
    UploadCheck, UploadFinalizeResult, UploadLookupInput, VaultGrant, VaultStatus,
};
use crate::ports::{BlobStore, Clock, DriveStore, MediaProcessor, PasswordHasher};

const IMAGEBED_PURPOSE: &str = "imagebed";
const IMAGEBED_UPLOAD_SCOPE: &str = "imagebed:upload";

fn split_media_stem(name: &str) -> (&str, String) {
    match name.rsplit_once('.') {
        Some((stem, extension)) => (stem, extension.to_lowercase()),
        None => (name, String::new()),
    }
}

fn is_raw_extension(extension: &str) -> bool {
    matches!(
        extension,
        "3fr"
            | "ari"
            | "arw"
            | "bay"
            | "cr2"
            | "cr3"
            | "crw"
            | "dcr"
            | "dng"
            | "erf"
            | "fff"
            | "iiq"
            | "k25"
            | "kdc"
            | "mef"
            | "mos"
            | "mrw"
            | "nef"
            | "nrw"
            | "orf"
            | "pef"
            | "raf"
            | "raw"
            | "rw2"
            | "rwl"
            | "sr2"
            | "srf"
            | "srw"
            | "x3f"
    )
}

fn is_standard_photo_extension(extension: &str) -> bool {
    matches!(
        extension,
        "jpg" | "jpeg" | "png" | "heic" | "heif" | "webp" | "tif" | "tiff"
    )
}

fn detect_avatar_format(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(("image/png", "png"));
    }
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return Some(("image/jpeg", "jpg"));
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some(("image/gif", "gif"));
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(("image/webp", "webp"));
    }
    None
}

pub struct DriveService {
    store: Arc<dyn DriveStore>,
    blobs: Arc<dyn BlobStore>,
    hasher: Arc<dyn PasswordHasher>,
    clock: Arc<dyn Clock>,
    media: Arc<dyn MediaProcessor>,
    config: AppConfig,
    applied_storage: RwLock<StorageSettings>,
    fallback_storage: StorageSettings,
    fallback_storage_source: StorageSettingsSource,
}

impl DriveService {
    pub fn new(
        store: Arc<dyn DriveStore>,
        blobs: Arc<dyn BlobStore>,
        hasher: Arc<dyn PasswordHasher>,
        clock: Arc<dyn Clock>,
        media: Arc<dyn MediaProcessor>,
        config: AppConfig,
    ) -> Self {
        Self {
            store,
            blobs,
            hasher,
            clock,
            media,
            config,
            applied_storage: RwLock::new(StorageSettings::default()),
            fallback_storage: StorageSettings::default(),
            fallback_storage_source: StorageSettingsSource::Default,
        }
    }

    pub fn with_storage_settings(
        mut self,
        applied: StorageSettings,
        fallback: StorageSettings,
        fallback_source: StorageSettingsSource,
    ) -> Self {
        self.applied_storage = RwLock::new(applied);
        self.fallback_storage = fallback;
        self.fallback_storage_source = fallback_source;
        self
    }

    pub fn config(&self) -> &AppConfig {
        &self.config
    }

    pub async fn site_overrides(&self) -> Result<crate::SiteOverrides, AppError> {
        self.store.site_overrides().await
    }

    pub async fn site_settings(&self) -> Result<crate::SiteSettings, AppError> {
        Ok(self.site_overrides().await?.resolve(&self.config))
    }

    pub async fn update_site_settings(
        &self,
        mut input: crate::SiteSettingsUpdate,
    ) -> Result<crate::SiteSettingsUpdate, AppError> {
        input.validate(&self.config)?;
        self.store
            .patch_site_overrides(serde_json::json!(input), self.clock.now())
            .await?;
        Ok(input)
    }

    pub async fn instance_id(&self) -> Result<String, AppError> {
        if let Some(instance_id) = self.store.instance_id().await? {
            return Ok(instance_id);
        }
        let candidate = format!("srv_{}", Uuid::now_v7());
        self.store
            .save_instance_id(&candidate, self.clock.now())
            .await?;
        self.store
            .instance_id()
            .await?
            .ok_or_else(|| AppError::Internal("无法读取服务器实例标识".to_string()))
    }

    pub async fn imagebed_enabled(&self) -> Result<bool, AppError> {
        self.store.imagebed_enabled().await
    }

    pub async fn storage_settings(&self) -> Result<StorageSettingsView, AppError> {
        self.reload_storage_settings().await?;
        let has_s3_objects = self.store.storage_has_objects("s3").await?;
        match self.store.storage_settings().await? {
            Some(record) => Ok(StorageSettingsView::from_settings(
                &record.settings,
                StorageSettingsSource::Database,
                Some(record.updated_at),
                has_s3_objects,
            )),
            None => Ok(StorageSettingsView::from_settings(
                &self.fallback_storage,
                self.fallback_storage_source,
                None,
                has_s3_objects,
            )),
        }
    }

    pub async fn update_storage_settings(
        &self,
        input: StorageSettingsUpdate,
    ) -> Result<StorageSettingsView, AppError> {
        let existing = match self.store.storage_settings().await? {
            Some(record) => record.settings,
            None => self.applied_storage()?,
        };
        let candidate = build_storage_settings(&existing, input)?;
        let has_s3_objects = self.store.storage_has_objects("s3").await?;
        if candidate.backend == StorageBackend::S3
            && has_s3_objects
            && let (Some(previous), Some(next)) = (existing.s3.as_ref(), candidate.s3.as_ref())
            && (previous.endpoint != next.endpoint
                || previous.bucket != next.bucket
                || previous.prefix != next.prefix)
        {
            return Err(AppError::BadRequest(
                "已有 S3 对象，暂不支持直接更换 Endpoint、Bucket 或 Prefix".to_string(),
            ));
        }
        let previous_applied = self.applied_storage()?;
        if let Err(error) = self.blobs.apply_storage_settings(&candidate).await {
            return Err(match error {
                AppError::Internal(message) => AppError::BadRequest(message),
                other => other,
            });
        }
        let record = match self
            .store
            .save_storage_settings(&candidate, self.clock.now())
            .await
        {
            Ok(record) => record,
            Err(error) => {
                let _ = self.blobs.apply_storage_settings(&previous_applied).await;
                return Err(error);
            }
        };
        *self
            .applied_storage
            .write()
            .map_err(|_| AppError::Internal("存储配置锁已损坏".to_string()))? = candidate;
        Ok(StorageSettingsView::from_settings(
            &record.settings,
            StorageSettingsSource::Database,
            Some(record.updated_at),
            has_s3_objects,
        ))
    }

    fn applied_storage(&self) -> Result<StorageSettings, AppError> {
        self.applied_storage
            .read()
            .map(|settings| settings.clone())
            .map_err(|_| AppError::Internal("存储配置锁已损坏".to_string()))
    }

    async fn reload_storage_settings(&self) -> Result<(), AppError> {
        let Some(record) = self.store.storage_settings().await? else {
            return Ok(());
        };
        if self.applied_storage()? == record.settings {
            return Ok(());
        }
        self.blobs.apply_storage_settings(&record.settings).await?;
        *self
            .applied_storage
            .write()
            .map_err(|_| AppError::Internal("存储配置锁已损坏".to_string()))? = record.settings;
        Ok(())
    }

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

    async fn issue_session(&self, user: &User, now: DateTime<Utc>) -> Result<AuthResult, AppError> {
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

    pub async fn authenticate_imagebed_token(&self, token: &str) -> Result<String, AppError> {
        if !self.store.imagebed_enabled().await? {
            return Err(AppError::Forbidden("图床功能未开启".to_string()));
        }
        if let Ok(user) = self.authenticate_session(token).await {
            return Ok(user.id);
        }
        let Some(rest) = token.strip_prefix("rdi_img_") else {
            return Err(AppError::Unauthorized);
        };
        let Some((key_id, secret)) = rest.split_once('_') else {
            return Err(AppError::Unauthorized);
        };
        if key_id.is_empty() || secret.is_empty() {
            return Err(AppError::Unauthorized);
        }
        let now = self.clock.now();
        let Some(record) = self.store.api_token_by_key_id(key_id).await? else {
            return Err(AppError::Unauthorized);
        };
        if record.purpose != IMAGEBED_PURPOSE
            || record.revoked_at.is_some()
            || record
                .expires_at
                .is_some_and(|expires_at| expires_at <= now)
            || record.token_hash != token_hash(token)
            || !record
                .scopes
                .split(',')
                .any(|scope| scope.trim() == IMAGEBED_UPLOAD_SCOPE)
        {
            return Err(AppError::Unauthorized);
        }
        self.store.touch_api_token(&record.id, now).await?;
        Ok(record.owner_id)
    }

    pub async fn imagebed_settings(
        &self,
        owner_id: &str,
    ) -> Result<ImagebedSettingsView, AppError> {
        let enabled = self.store.imagebed_enabled().await?;
        let token = self
            .store
            .active_api_token(owner_id, IMAGEBED_PURPOSE, self.clock.now())
            .await?;
        let overrides = self.site_overrides().await?;
        let site = overrides.resolve(&self.config);
        Ok(ImagebedSettingsView {
            enabled,
            public_base_url: site.public_base_url,
            max_upload_bytes: site.max_imagebed_bytes,
            defaults: crate::ImagebedOverrides {
                public_base_url: self.config.public_base_url.clone(),
                max_imagebed_bytes: Some(self.config.max_imagebed_bytes),
            },
            overrides: crate::ImagebedOverrides {
                public_base_url: overrides.public_base_url,
                max_imagebed_bytes: overrides.max_imagebed_bytes,
            },
            upload_scope: IMAGEBED_UPLOAD_SCOPE,
            authorization: token
                .as_ref()
                .map(imagebed_authorization_view)
                .unwrap_or_else(empty_imagebed_authorization_view),
        })
    }

    pub async fn update_imagebed_settings(
        &self,
        owner_id: &str,
        input: ImagebedSettingsUpdate,
    ) -> Result<ImagebedSettingsView, AppError> {
        self.store
            .save_imagebed_enabled(input.enabled, self.clock.now())
            .await?;
        self.imagebed_settings(owner_id).await
    }

    pub async fn update_imagebed_overrides(
        &self,
        owner_id: &str,
        mut input: crate::ImagebedOverrides,
    ) -> Result<ImagebedSettingsView, AppError> {
        input.validate()?;
        self.store
            .patch_site_overrides(serde_json::json!(input), self.clock.now())
            .await?;
        self.imagebed_settings(owner_id).await
    }

    pub async fn reset_imagebed_authorization(
        &self,
        owner_id: &str,
        input: ResetImagebedAuthorization,
    ) -> Result<IssuedImagebedAuthorization, AppError> {
        if !self.store.imagebed_enabled().await? {
            return Err(AppError::Forbidden("图床功能未开启".to_string()));
        }
        let user = self
            .store
            .user_by_id(owner_id)
            .await?
            .ok_or(AppError::Unauthorized)?;
        if !self
            .hasher
            .verify(&input.password, &user.password_hash)
            .await?
        {
            return Err(AppError::Forbidden("当前密码不正确".to_string()));
        }
        let now = self.clock.now();
        let key_id = random_alphanumeric(16);
        let secret = random_alphanumeric(48);
        let token = format!("rdi_img_{key_id}_{secret}");
        let record = ApiTokenRecord {
            id: new_id(),
            owner_id: owner_id.to_string(),
            name: "PicGo 图床".to_string(),
            purpose: IMAGEBED_PURPOSE.to_string(),
            key_id,
            token_hash: token_hash(&token),
            display_prefix: format!("rdi_img_{}", &token[8..24]),
            display_suffix: token[token.len().saturating_sub(4)..].to_string(),
            scopes: IMAGEBED_UPLOAD_SCOPE.to_string(),
            created_at: now,
            last_used_at: None,
            expires_at: None,
            revoked_at: None,
        };
        self.store
            .revoke_api_tokens(owner_id, IMAGEBED_PURPOSE, now)
            .await?;
        self.store.insert_api_token(&record).await?;
        Ok(IssuedImagebedAuthorization {
            token,
            authorization: imagebed_authorization_view(&record),
        })
    }

    pub async fn vault_status(
        &self,
        owner_id: &str,
        token: Option<&str>,
    ) -> Result<VaultStatus, AppError> {
        let configured = self.store.vault_password_hash(owner_id).await?.is_some();
        let expires_at = match token.filter(|value| !value.is_empty()) {
            Some(token) => {
                self.store
                    .vault_grant_expiry(owner_id, &token_hash(token), self.clock.now())
                    .await?
            }
            None => None,
        };
        Ok(VaultStatus {
            configured,
            unlocked: expires_at.is_some(),
            expires_at,
        })
    }

    pub async fn setup_vault(
        &self,
        owner_id: &str,
        password: &str,
    ) -> Result<VaultGrant, AppError> {
        if self.store.vault_password_hash(owner_id).await?.is_some() {
            return Err(AppError::Conflict("私密空间已经初始化".to_string()));
        }
        validate_password(password)?;
        let now = self.clock.now();
        let password_hash = self.hasher.hash(password).await?;
        self.store
            .create_vault_password(owner_id, &password_hash, now)
            .await?;
        self.issue_vault_grant(owner_id, now).await
    }

    pub async fn unlock_vault(
        &self,
        owner_id: &str,
        password: &str,
    ) -> Result<VaultGrant, AppError> {
        let hash = self
            .store
            .vault_password_hash(owner_id)
            .await?
            .ok_or_else(|| AppError::Conflict("私密空间尚未初始化".to_string()))?;
        if !self.hasher.verify(password, &hash).await? {
            return Err(AppError::Forbidden("私密空间密码错误".to_string()));
        }
        self.issue_vault_grant(owner_id, self.clock.now()).await
    }

    pub async fn lock_vault(&self, owner_id: &str) -> Result<(), AppError> {
        self.store
            .revoke_vault_grants(owner_id, self.clock.now())
            .await
    }

    async fn issue_vault_grant(
        &self,
        owner_id: &str,
        now: DateTime<Utc>,
    ) -> Result<VaultGrant, AppError> {
        let token = random_token(32);
        let expires_at = now + Duration::minutes(self.config.vault_grant_ttl_minutes);
        self.store
            .insert_vault_grant(&new_id(), owner_id, &token_hash(&token), expires_at, now)
            .await?;
        Ok(VaultGrant { token, expires_at })
    }

    pub async fn authenticate_vault(&self, owner_id: &str, token: &str) -> Result<(), AppError> {
        self.store
            .vault_grant_expiry(owner_id, &token_hash(token), self.clock.now())
            .await?
            .map(|_| ())
            .ok_or(AppError::Unauthorized)
    }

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

    pub async fn initialize_upload(
        &self,
        owner_id: &str,
        space: NodeSpace,
        input: NewUpload,
    ) -> Result<UploadSession, AppError> {
        self.create_upload_session(owner_id, space, input, true)
            .await
    }

    async fn create_upload_session(
        &self,
        owner_id: &str,
        space: NodeSpace,
        input: NewUpload,
        enforce_media_limit: bool,
    ) -> Result<UploadSession, AppError> {
        self.reload_storage_settings().await?;
        if input.size_bytes < 0 {
            return Err(AppError::BadRequest("文件大小不能为负数".to_string()));
        }
        let site = self.site_settings().await?;
        let mime_type = normalize_upload_mime(&input.name, &input.mime_type);
        if enforce_media_limit {
            validate_media_size(
                &input.name,
                &mime_type,
                input.size_bytes,
                site.max_media_bytes,
            )?;
        }
        if site.max_part_size < 64 * 1024 {
            return Err(AppError::Internal("分片大小配置无效".into()));
        }
        let chunk_size = input
            .chunk_size
            .unwrap_or(site.default_chunk_size)
            .clamp(64 * 1024, site.max_part_size);
        let part_count = if input.size_bytes == 0 {
            1
        } else {
            (input.size_bytes - 1) / chunk_size + 1
        };
        if part_count > 100_000 {
            return Err(AppError::BadRequest("分片数量过多".to_string()));
        }
        let now = self.clock.now();
        let upload = UploadSession {
            id: new_id(),
            owner_id: owner_id.to_string(),
            parent_id: input.parent_id,
            space,
            storage_id: self.blobs.default_storage_id().to_string(),
            name: clean_name(&input.name),
            size_bytes: input.size_bytes,
            mime_type,
            chunk_size,
            part_count,
            state: "initialized".to_string(),
            reserved_bytes: input.size_bytes,
            result_node_id: None,
            checksum_sha256: None,
            expires_at: now + Duration::hours(self.config.upload_ttl_hours),
            created_at: now,
            updated_at: now,
        };
        self.store.create_upload(&upload).await
    }

    pub async fn upload_session(
        &self,
        owner_id: &str,
        space: NodeSpace,
        session_id: &str,
    ) -> Result<UploadSession, AppError> {
        let upload = self
            .store
            .get_upload(owner_id, session_id)
            .await?
            .ok_or_else(|| AppError::NotFound("上传会话不存在".to_string()))?;
        if upload.space != space {
            return Err(AppError::NotFound("上传会话不存在".to_string()));
        }
        Ok(upload)
    }

    pub async fn stage_part(
        &self,
        owner_id: &str,
        space: NodeSpace,
        session_id: &str,
        part_no: i64,
        stream: crate::ports::ChunkStream,
    ) -> Result<UploadPart, AppError> {
        let upload = self.upload_session(owner_id, space, session_id).await?;
        if upload.state != "initialized" {
            return Err(AppError::Conflict("上传会话当前不可写".to_string()));
        }
        let now = self.clock.now();
        if upload.expires_at <= now {
            return Err(AppError::Gone("上传会话已过期".to_string()));
        }
        if part_no < 1 || part_no > upload.part_count {
            return Err(AppError::BadRequest("分片编号超出范围".to_string()));
        }
        let max = u64::try_from(upload.chunk_size)
            .map_err(|_| AppError::Internal("分片大小配置无效".to_string()))?;
        let stored = self
            .blobs
            .write_part(session_id, part_no, stream, max)
            .await?;
        if stored.size_bytes > upload.chunk_size {
            self.blobs.discard_upload(session_id).await?;
            return Err(AppError::PayloadTooLarge(
                "分片超过会话分片大小".to_string(),
            ));
        }
        let part = UploadPart {
            session_id: session_id.to_string(),
            part_no,
            size_bytes: stored.size_bytes,
            checksum_sha256: stored.checksum_sha256,
            received_at: now,
        };
        if let Err(error) = self.store.save_upload_part(&part).await {
            let _ = self.blobs.discard_upload(session_id).await;
            return Err(error);
        }
        Ok(part)
    }

    pub async fn check_upload(
        &self,
        owner_id: &str,
        space: NodeSpace,
        session_id: &str,
    ) -> Result<UploadCheck, AppError> {
        let upload = self.upload_session(owner_id, space, session_id).await?;
        if upload.state != "initialized" {
            return Err(AppError::Conflict("上传会话当前不可检测".to_string()));
        }
        let now = self.clock.now();
        if upload.expires_at <= now {
            return Err(AppError::Gone("上传会话已过期".to_string()));
        }
        let parts = self.store.list_upload_parts(session_id).await?;
        let numbers = validate_upload_parts(&upload, &parts)?;
        let stored = self.blobs.checksum_upload(session_id, &numbers).await?;
        if stored.size_bytes != upload.size_bytes {
            return Err(AppError::BadRequest("分片总大小与声明不一致".to_string()));
        }
        self.store
            .set_upload_checksum(owner_id, session_id, &stored.checksum_sha256, now)
            .await?;
        self.store
            .check_upload_conflicts(
                owner_id,
                space,
                upload.parent_id.as_deref(),
                &upload.name,
                upload.size_bytes,
                &stored.checksum_sha256,
            )
            .await
    }

    pub async fn preflight_upload(
        &self,
        owner_id: &str,
        space: NodeSpace,
        input: UploadLookupInput,
    ) -> Result<UploadCheck, AppError> {
        if input.size_bytes < 0 {
            return Err(AppError::BadRequest("文件大小无效".to_string()));
        }
        let max = self.site_settings().await?.max_media_bytes;
        validate_media_size(
            &input.name,
            input.mime_type.as_deref().unwrap_or_default(),
            input.size_bytes,
            max,
        )?;
        let checksum = normalize_checksum(&input.checksum_sha256)?;
        self.store
            .check_upload_conflicts(
                owner_id,
                space,
                input.parent_id.as_deref(),
                &clean_name(&input.name),
                input.size_bytes,
                &checksum,
            )
            .await
    }

    pub async fn instant_upload(
        &self,
        owner_id: &str,
        space: NodeSpace,
        input: UploadLookupInput,
        policy: UploadConflictPolicy,
    ) -> Result<UploadFinalizeResult, AppError> {
        self.instant_upload_checked(owner_id, space, input, policy, None)
            .await
    }

    pub async fn instant_upload_checked(
        &self,
        owner_id: &str,
        space: NodeSpace,
        input: UploadLookupInput,
        policy: UploadConflictPolicy,
        expected: Option<(&str, i64)>,
    ) -> Result<UploadFinalizeResult, AppError> {
        if input.size_bytes <= 0 {
            return Err(AppError::BadRequest("文件大小无效".to_string()));
        }
        let max = self.site_settings().await?.max_media_bytes;
        validate_media_size(
            &input.name,
            input.mime_type.as_deref().unwrap_or_default(),
            input.size_bytes,
            max,
        )?;
        let checksum = normalize_checksum(&input.checksum_sha256)?;
        self.store
            .finalize_reference(
                owner_id,
                space,
                input.parent_id.as_deref(),
                &clean_name(&input.name),
                input.size_bytes,
                &checksum,
                policy,
                expected,
                self.clock.now(),
                max,
            )
            .await
    }

    pub async fn complete_upload(
        &self,
        owner_id: &str,
        space: NodeSpace,
        session_id: &str,
        policy: UploadConflictPolicy,
    ) -> Result<UploadFinalizeResult, AppError> {
        self.complete_upload_checked(owner_id, space, session_id, policy, None)
            .await
    }

    pub async fn complete_upload_checked(
        &self,
        owner_id: &str,
        space: NodeSpace,
        session_id: &str,
        policy: UploadConflictPolicy,
        expected: Option<(&str, i64)>,
    ) -> Result<UploadFinalizeResult, AppError> {
        let upload = self.upload_session(owner_id, space, session_id).await?;
        if upload.state == "completed" {
            if let Some(node_id) = upload.result_node_id
                && let Some(node) = self.store.get_node(owner_id, &node_id, false).await?
                && node.space == space
            {
                return Ok(UploadFinalizeResult {
                    renamed: node.name != upload.name,
                    node,
                    blob_reused: false,
                    overwritten: false,
                });
            }
            return Err(AppError::Conflict("上传已完成但结果不可用".to_string()));
        }
        if upload.state != "initialized" {
            return Err(AppError::Conflict("上传会话当前不可完成".to_string()));
        }
        if upload.expires_at <= self.clock.now() {
            return Err(AppError::Gone("上传会话已过期".to_string()));
        }

        let parts = self.store.list_upload_parts(session_id).await?;
        let numbers = validate_upload_parts(&upload, &parts)?;

        let blob_id = new_id();
        let storage_key = format!("blobs/{blob_id}");
        let target = BlobLocator::new(upload.storage_id.clone(), storage_key.clone());
        let stored = self
            .blobs
            .assemble_upload(session_id, &numbers, &target)
            .await?;
        if stored.size_bytes != upload.size_bytes {
            let _ = self.blobs.delete(&target).await;
            return Err(AppError::Internal("合并后的对象大小不一致".to_string()));
        }
        let blob = NewBlob {
            id: blob_id,
            storage_id: upload.storage_id,
            storage_key,
            size_bytes: stored.size_bytes,
            checksum_sha256: stored.checksum_sha256,
        };
        let result = self
            .store
            .finalize_upload(
                owner_id,
                session_id,
                &blob,
                policy,
                expected,
                self.clock.now(),
            )
            .await;
        match result {
            Ok(result) => {
                if result.blob_reused
                    && let Err(error) = self.blobs.delete(&target).await
                {
                    tracing::warn!(%error, key = %target.key, "删除重复合并对象失败");
                }
                if let Err(error) = self.blobs.discard_upload(session_id).await {
                    tracing::warn!(%error, %session_id, "清理已完成上传暂存失败");
                }
                Ok(result)
            }
            Err(error) => {
                let _ = self.blobs.delete(&target).await;
                Err(error)
            }
        }
    }

    pub async fn upload_imagebed(
        &self,
        owner_id: &str,
        input: ImagebedUploadInput,
        idempotency_key: Option<&str>,
    ) -> Result<ImagebedUploadView, AppError> {
        if !self.store.imagebed_enabled().await? {
            return Err(AppError::Forbidden("图床功能未开启".to_string()));
        }
        if input.size_bytes <= 0 {
            return Err(AppError::BadRequest("图片文件不能为空".to_string()));
        }
        if input.size_bytes > self.site_settings().await?.max_imagebed_bytes {
            return Err(AppError::PayloadTooLarge("图片超过图床上传大小限制".into()));
        }
        let now = self.clock.now();
        if input.expires_at.is_some_and(|expires_at| expires_at <= now) {
            return Err(AppError::BadRequest(
                "图片过期时间必须晚于当前时间".to_string(),
            ));
        }
        let extension = input.extension.trim().to_ascii_lowercase();
        if !matches!(
            extension.as_str(),
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif"
        ) {
            return Err(AppError::BadRequest("不支持的图床图片格式".to_string()));
        }
        if let (Some(key), Some(checksum)) = (
            idempotency_key.filter(|value| !value.trim().is_empty()),
            input.checksum_sha256.as_deref(),
        ) && let Some(previous) = self.store.imagebed_request(owner_id, key, now).await?
        {
            if previous.checksum_sha256 != checksum {
                return Err(AppError::Conflict(
                    "相同的 Idempotency-Key 不能用于不同图片".to_string(),
                ));
            }
            return serde_json::from_str(&previous.response_json)
                .map_err(|error| AppError::Internal(format!("解析幂等上传结果失败: {error}")));
        }
        let source_size = tokio::fs::metadata(&input.source_path)
            .await
            .map_err(|error| AppError::Internal(format!("读取图片暂存文件失败: {error}")))?
            .len();
        if source_size != input.size_bytes as u64 {
            return Err(AppError::BadRequest("图片暂存大小不一致".to_string()));
        }
        let folder = self.ensure_imagebed_folder(owner_id, now).await?;
        let session = self
            .create_upload_session(
                owner_id,
                NodeSpace::Default,
                NewUpload {
                    parent_id: Some(folder.id),
                    name: input.name,
                    size_bytes: input.size_bytes,
                    mime_type: input.mime_type,
                    chunk_size: None,
                },
                false,
            )
            .await?;
        let upload_result = async {
            for part_no in 1..=session.part_count {
                let offset = (part_no - 1) * session.chunk_size;
                let part_len = (input.size_bytes - offset).min(session.chunk_size);
                let mut file =
                    tokio::fs::File::open(&input.source_path)
                        .await
                        .map_err(|error| {
                            AppError::Internal(format!("打开图片暂存文件失败: {error}"))
                        })?;
                file.seek(SeekFrom::Start(offset as u64))
                    .await
                    .map_err(|error| {
                        AppError::Internal(format!("定位图片暂存文件失败: {error}"))
                    })?;
                let stream: crate::ports::ChunkStream =
                    Box::pin(ReaderStream::new(file.take(part_len as u64)));
                self.stage_part(owner_id, NodeSpace::Default, &session.id, part_no, stream)
                    .await?;
            }
            self.complete_upload(
                owner_id,
                NodeSpace::Default,
                &session.id,
                UploadConflictPolicy::KeepBoth,
            )
            .await
        }
        .await;
        let completed = match upload_result {
            Ok(completed) => completed,
            Err(error) => {
                let _ = self
                    .cancel_upload(owner_id, NodeSpace::Default, &session.id)
                    .await;
                return Err(error);
            }
        };
        let version_id = completed
            .node
            .current_version_id
            .clone()
            .ok_or_else(|| AppError::Internal("图片文件缺少版本记录".to_string()))?;
        let checksum_sha256 = self
            .store
            .get_file_info(owner_id, &completed.node.id, false)
            .await?
            .ok_or_else(|| AppError::Internal("图片文件内容不可用".to_string()))?
            .blob
            .checksum_sha256;
        for _ in 0..12 {
            let slug = random_alphanumeric(10);
            let publication = NewImagePublication {
                id: new_id(),
                owner_id: owner_id.to_string(),
                node_id: completed.node.id.clone(),
                node_version_id: version_id.clone(),
                slug: slug.clone(),
                extension: extension.clone(),
                representation: "original".to_string(),
                mime_type: completed.node.mime_type.clone(),
                size_bytes: completed.node.size_bytes,
                checksum_sha256: checksum_sha256.clone(),
                expires_at: input.expires_at,
                created_at: now,
            };
            if self.store.insert_image_publication(&publication).await? {
                let view = ImagebedUploadView {
                    id: publication.id,
                    name: completed.node.name,
                    content_type: completed.node.mime_type,
                    size_bytes: completed.node.size_bytes,
                    width: None,
                    height: None,
                    slug,
                    extension,
                    expires_at: input.expires_at,
                    deduplicated: completed.blob_reused,
                };
                if let (Some(key), Some(checksum)) = (
                    idempotency_key.filter(|value| !value.trim().is_empty()),
                    input.checksum_sha256.as_deref(),
                ) {
                    let response_json = serde_json::to_string(&view).map_err(|error| {
                        AppError::Internal(format!("序列化上传结果失败: {error}"))
                    })?;
                    self.store
                        .save_imagebed_request(
                            owner_id,
                            key,
                            checksum,
                            &response_json,
                            now + Duration::hours(24),
                            now,
                        )
                        .await?;
                }
                return Ok(view);
            }
        }
        let _ = self
            .trash_nodes(
                owner_id,
                NodeSpace::Default,
                std::slice::from_ref(&completed.node.id),
            )
            .await;
        let _ = self
            .purge_nodes(
                owner_id,
                NodeSpace::Default,
                std::slice::from_ref(&completed.node.id),
            )
            .await;
        Err(AppError::Internal("无法生成唯一图片短链".to_string()))
    }

    async fn ensure_imagebed_folder(
        &self,
        owner_id: &str,
        now: DateTime<Utc>,
    ) -> Result<Node, AppError> {
        if let Some(folder) = self.find_root_folder(owner_id, ".图床").await? {
            return Ok(folder);
        }
        match self
            .store
            .create_folder(owner_id, NodeSpace::Default, &new_id(), None, ".图床", now)
            .await
        {
            Ok(folder) => Ok(folder),
            Err(AppError::Conflict(_)) => self
                .find_root_folder(owner_id, ".图床")
                .await?
                .ok_or_else(|| AppError::Conflict("无法创建图床目录".to_string())),
            Err(error) => Err(error),
        }
    }

    async fn find_root_folder(&self, owner_id: &str, name: &str) -> Result<Option<Node>, AppError> {
        Ok(self
            .store
            .list_nodes(
                owner_id,
                NodeSpace::Default,
                None,
                Some(NodeKind::Folder),
                Some(name),
                false,
                None,
            )
            .await?
            .into_iter()
            .find(|node| node.parent_id.is_none() && node.name == name))
    }

    pub async fn cancel_upload(
        &self,
        owner_id: &str,
        space: NodeSpace,
        session_id: &str,
    ) -> Result<(), AppError> {
        let Some(upload) = self.store.get_upload(owner_id, session_id).await? else {
            return Ok(());
        };
        if upload.space != space {
            return Ok(());
        }
        let result = self
            .store
            .cancel_upload(owner_id, session_id, self.clock.now())
            .await?;
        if result.is_some() {
            self.blobs.discard_upload(session_id).await?;
        }
        Ok(())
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
        self.open_blob_file(file, range).await
    }

    async fn open_blob_file(
        &self,
        file: rdrive_domain::FileInfo,
        range: Option<(u64, Option<u64>)>,
    ) -> Result<OpenedFile, AppError> {
        let size = u64::try_from(file.blob.size_bytes)
            .map_err(|_| AppError::Internal("对象大小无效".to_string()))?;
        let (start, end) = resolve_range(range, size)?;
        let len = end.saturating_sub(start);
        let reader = self.blobs.open(&file.blob.locator(), start, len).await?;
        Ok(OpenedFile {
            content_type: file.node.mime_type.clone(),
            node: file.node,
            range_start: start,
            range_len: len,
            total_size: size,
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
            reader,
        })
    }

    pub async fn open_public_image(
        &self,
        slug: &str,
        extension: &str,
        range: Option<(u64, Option<u64>)>,
    ) -> Result<OpenedPublicImage, AppError> {
        if !self.store.imagebed_enabled().await? {
            return Err(AppError::NotFound("图片不存在".to_string()));
        }
        let now = self.clock.now();
        let publication = self
            .store
            .image_publication_by_slug(slug, extension, now)
            .await?
            .ok_or_else(|| AppError::NotFound("图片不存在".to_string()))?;
        if publication.status != "active"
            || publication
                .expires_at
                .is_some_and(|expires_at| expires_at <= now)
        {
            return Err(AppError::Gone("图片已失效".to_string()));
        }
        let size = u64::try_from(publication.size_bytes)
            .map_err(|_| AppError::Internal("图片大小无效".to_string()))?;
        let (start, end) = resolve_range(range, size)?;
        let len = end.saturating_sub(start);
        let locator = BlobLocator::new(publication.storage_id, publication.storage_key);
        let reader = self.blobs.open(&locator, start, len).await?;
        Ok(OpenedPublicImage {
            content_type: publication.mime_type,
            name: format!("{}.{}", publication.slug, publication.extension),
            range_start: start,
            range_len: len,
            total_size: size,
            etag: publication.checksum_sha256,
            reader,
        })
    }

    pub async fn list_imagebed_images(
        &self,
        owner_id: &str,
    ) -> Result<Vec<ImagebedImageView>, AppError> {
        if !self.store.imagebed_enabled().await? {
            return Err(AppError::Forbidden("图床功能未开启".to_string()));
        }
        let now = self.clock.now();
        Ok(self
            .store
            .list_image_publications(owner_id, now)
            .await?
            .into_iter()
            .map(|publication| ImagebedImageView {
                id: publication.id,
                node_id: publication.node_id,
                name: publication.node_name,
                content_type: publication.mime_type,
                size_bytes: publication.size_bytes,
                slug: publication.slug,
                extension: publication.extension,
                created_at: publication.created_at,
                expires_at: publication.expires_at,
            })
            .collect())
    }

    pub async fn delete_imagebed_image(
        &self,
        owner_id: &str,
        publication_id: &str,
    ) -> Result<(), AppError> {
        if !self.store.imagebed_enabled().await? {
            return Err(AppError::Forbidden("图床功能未开启".to_string()));
        }
        let publication = self
            .store
            .image_publication_by_id(owner_id, publication_id)
            .await?
            .ok_or_else(|| AppError::NotFound("图片不存在".to_string()))?;
        self.trash_nodes(
            owner_id,
            NodeSpace::Default,
            std::slice::from_ref(&publication.node_id),
        )
        .await?;
        Ok(())
    }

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

    async fn unique_share_token(&self) -> Result<String, AppError> {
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

    async fn hash_share_password(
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

    async fn active_link(&self, token: &str, now: DateTime<Utc>) -> Result<AccessLink, AppError> {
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

    pub async fn list_media(
        &self,
        owner_id: &str,
        asset_kind: Option<&str>,
    ) -> Result<Vec<MediaAsset>, AppError> {
        let filter = MediaSearchFilter {
            asset_kind: asset_kind
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned),
            ..Default::default()
        };
        self.store.list_media(owner_id, &filter).await
    }

    pub async fn media_timeline(
        &self,
        owner_id: &str,
        kind: &str,
        timezone: &str,
        month: Option<&str>,
    ) -> Result<Vec<crate::TimelineBucket>, AppError> {
        if !matches!(kind, "photo" | "video" | "music") {
            return Err(AppError::BadRequest("无效的媒体类型".into()));
        }
        self.store
            .media_timeline(owner_id, kind, timezone, month)
            .await
    }

    pub async fn list_media_page(
        &self,
        owner_id: &str,
        asset_kind: Option<&str>,
        offset: i64,
        limit: i64,
    ) -> Result<MediaPage, AppError> {
        let filter = MediaSearchFilter {
            asset_kind: asset_kind
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned),
            ..Default::default()
        };
        self.search_media_page(owner_id, &filter, offset, limit)
            .await
    }

    pub async fn search_media_page(
        &self,
        owner_id: &str,
        filter: &MediaSearchFilter,
        offset: i64,
        limit: i64,
    ) -> Result<MediaPage, AppError> {
        self.media_cursor_page(owner_id, filter, offset, None, limit, false)
            .await
    }

    pub async fn media_cursor_page(
        &self,
        owner_id: &str,
        filter: &MediaSearchFilter,
        offset: i64,
        after: Option<&str>,
        limit: i64,
        keyset: bool,
    ) -> Result<MediaPage, AppError> {
        let offset = offset.max(0);
        let limit = limit.clamp(1, 200);
        let (items, has_more, cursor) = self
            .store
            .list_media_page(owner_id, filter, offset, after, limit)
            .await?;
        let next_cursor = if keyset {
            if has_more { cursor } else { None }
        } else {
            has_more.then(|| (offset + items.len() as i64).to_string())
        };
        Ok(MediaPage {
            items,
            next_cursor,
            has_more,
        })
    }

    pub async fn media_map_clusters(
        &self,
        owner_id: &str,
        zoom: u8,
        bbox: Option<(f64, f64, f64, f64)>,
    ) -> Result<Vec<MediaMapCluster>, AppError> {
        let filter = MediaSearchFilter::default();
        let items = self.store.list_media(owner_id, &filter).await?;
        let zoom = zoom.clamp(0, 20);
        let cell = 360.0 / 2f64.powi(i32::from(zoom) + 2);
        type GeoBucket = HashMap<(i64, i64), Vec<(f64, f64, MediaAsset)>>;
        let mut buckets: GeoBucket = HashMap::new();
        for item in items {
            let Some(metadata) = item.metadata.as_ref() else {
                continue;
            };
            let (Some(latitude), Some(longitude)) = (metadata.latitude, metadata.longitude) else {
                continue;
            };
            if !latitude.is_finite()
                || !longitude.is_finite()
                || latitude.abs() > 90.0
                || longitude.abs() > 180.0
                || (latitude == 0.0 && longitude == 0.0)
            {
                continue;
            }
            if let Some((min_lon, min_lat, max_lon, max_lat)) = bbox
                && (longitude < min_lon
                    || longitude > max_lon
                    || latitude < min_lat
                    || latitude > max_lat)
            {
                continue;
            }
            let key = (
                ((latitude + 90.0) / cell).floor() as i64,
                ((longitude + 180.0) / cell).floor() as i64,
            );
            buckets
                .entry(key)
                .or_default()
                .push((latitude, longitude, item));
        }
        let mut clusters = Vec::with_capacity(buckets.len());
        for ((row, col), mut points) in buckets {
            points.sort_by(|left, right| {
                let left_time = left.2.capture_time.unwrap_or(left.2.created_at);
                let right_time = right.2.capture_time.unwrap_or(right.2.created_at);
                right_time.cmp(&left_time)
            });
            let count = points.len();
            let latitude = points.iter().map(|point| point.0).sum::<f64>() / count as f64;
            let longitude = points.iter().map(|point| point.1).sum::<f64>() / count as f64;
            let min_latitude = points
                .iter()
                .map(|point| point.0)
                .fold(f64::INFINITY, f64::min);
            let max_latitude = points
                .iter()
                .map(|point| point.0)
                .fold(f64::NEG_INFINITY, f64::max);
            let min_longitude = points
                .iter()
                .map(|point| point.1)
                .fold(f64::INFINITY, f64::min);
            let max_longitude = points
                .iter()
                .map(|point| point.1)
                .fold(f64::NEG_INFINITY, f64::max);
            let cover = points.remove(0).2;
            clusters.push(MediaMapCluster {
                id: format!("{row}:{col}"),
                latitude,
                longitude,
                count,
                min_latitude,
                min_longitude,
                max_latitude,
                max_longitude,
                cover,
            });
        }
        clusters.sort_by(|left, right| {
            right
                .count
                .cmp(&left.count)
                .then_with(|| left.id.cmp(&right.id))
        });
        Ok(clusters)
    }

    pub async fn media_stacks(&self, owner_id: &str) -> Result<Vec<MediaStackGroup>, AppError> {
        let filter = MediaSearchFilter::default();
        let items = self.store.list_media(owner_id, &filter).await?;
        let mut images: Vec<MediaAsset> = items
            .into_iter()
            .filter(|item| item.asset_kind == "photo" || item.mime_type.starts_with("image/"))
            .collect();
        images.sort_by(|left, right| {
            let left_time = left.capture_time.unwrap_or(left.created_at);
            let right_time = right.capture_time.unwrap_or(right.created_at);
            right_time.cmp(&left_time)
        });
        let mut stacks = Vec::new();
        let mut used = HashSet::new();

        let mut by_stem: BTreeMap<String, Vec<MediaAsset>> = BTreeMap::new();
        for item in &images {
            let (stem, extension) = split_media_stem(&item.name);
            if is_raw_extension(&extension) || is_standard_photo_extension(&extension) {
                by_stem
                    .entry(stem.to_lowercase())
                    .or_default()
                    .push(item.clone());
            }
        }
        let mut raw_stacks: Vec<(DateTime<Utc>, MediaStackGroup)> = Vec::new();
        for (_, members) in by_stem {
            if members.len() < 2 {
                continue;
            }
            if !members
                .iter()
                .any(|item| is_raw_extension(&split_media_stem(&item.name).1))
            {
                continue;
            }
            for item in &members {
                used.insert(item.id.clone());
            }
            let mut ordered = members;
            ordered.sort_by(|left, right| {
                let left_raw = is_raw_extension(&split_media_stem(&left.name).1);
                let right_raw = is_raw_extension(&split_media_stem(&right.name).1);
                left_raw
                    .cmp(&right_raw)
                    .then_with(|| left.name.cmp(&right.name))
            });
            let cover = ordered[0].clone();
            let latest = ordered
                .iter()
                .map(|item| item.capture_time.unwrap_or(item.created_at))
                .max()
                .unwrap_or_else(Utc::now);
            let stem = split_media_stem(&cover.name).0;
            raw_stacks.push((
                latest,
                MediaStackGroup {
                    id: format!("raw:{}", stem.to_lowercase()),
                    kind: "raw".to_string(),
                    title: format!("{stem} · {} 个版本", ordered.len()),
                    cover,
                    items: ordered,
                },
            ));
        }
        raw_stacks.sort_by_key(|entry| Reverse(entry.0));
        stacks.extend(raw_stacks.into_iter().map(|(_, stack)| stack));

        let mut burst_members: Vec<MediaAsset> = Vec::new();
        let flush_burst = |members: &mut Vec<MediaAsset>, stacks: &mut Vec<MediaStackGroup>| {
            if members.len() < 3 {
                members.clear();
                return;
            }
            let mut ordered = std::mem::take(members);
            ordered.sort_by_key(|item| Reverse(item.capture_time));
            let cover = ordered[0].clone();
            let when = cover.capture_time.unwrap_or(cover.created_at);
            stacks.push(MediaStackGroup {
                id: format!("burst:{}", cover.id),
                kind: "burst".to_string(),
                title: format!(
                    "连拍 · {}月{}日 · {} 张",
                    when.month(),
                    when.day(),
                    ordered.len()
                ),
                cover,
                items: ordered,
            });
        };
        for item in images {
            if used.contains(&item.id) {
                flush_burst(&mut burst_members, &mut stacks);
                continue;
            }
            let Some(capture) = item.capture_time else {
                flush_burst(&mut burst_members, &mut stacks);
                continue;
            };
            let same_burst = burst_members.last().is_some_and(|previous| {
                let previous_time = previous.capture_time.unwrap_or(previous.created_at);
                let close = (previous_time - capture).num_milliseconds().abs() <= 2500;
                let same_model = previous
                    .metadata
                    .as_ref()
                    .and_then(|metadata| metadata.model.as_deref())
                    == item
                        .metadata
                        .as_ref()
                        .and_then(|metadata| metadata.model.as_deref());
                close && same_model
            });
            if !same_burst && !burst_members.is_empty() {
                flush_burst(&mut burst_members, &mut stacks);
            }
            burst_members.push(item);
        }
        flush_burst(&mut burst_members, &mut stacks);
        stacks.truncate(120);
        Ok(stacks)
    }

    pub async fn media_memories(&self, owner_id: &str) -> Result<Vec<MediaMemoryGroup>, AppError> {
        let filter = MediaSearchFilter::default();
        let items = self.store.list_media(owner_id, &filter).await?;
        let now = self.clock.now();
        let today = now.date_naive();
        let mut groups: Vec<MediaMemoryGroup> = Vec::new();
        let mut by_year_day: BTreeMap<(i32, u32, u32), Vec<MediaAsset>> = BTreeMap::new();
        let mut by_month: BTreeMap<(i32, u32), Vec<MediaAsset>> = BTreeMap::new();
        for item in items {
            let date = item.capture_time.unwrap_or(item.created_at).date_naive();
            if date.year() >= today.year() {
                continue;
            }
            by_year_day
                .entry((date.year(), date.month(), date.day()))
                .or_default()
                .push(item.clone());
            by_month
                .entry((date.year(), date.month()))
                .or_default()
                .push(item);
        }
        for ((year, month, day), mut items) in by_year_day {
            if month != today.month() || day != today.day() {
                continue;
            }
            items.sort_by(|left, right| {
                let left_time = left.capture_time.unwrap_or(left.created_at);
                let right_time = right.capture_time.unwrap_or(right.created_at);
                right_time.cmp(&left_time)
            });
            let age = today.year() - year;
            groups.push(MediaMemoryGroup {
                id: format!("today-{year}-{month}-{day}"),
                title: format!("{age} 年前的今天"),
                subtitle: format!("{year}年{month}月{day}日 · {} 项", items.len()),
                items,
            });
        }
        let mut months: Vec<((i32, u32), Vec<MediaAsset>)> = by_month
            .into_iter()
            .filter(|(_, items)| items.len() >= 3)
            .collect();
        months.sort_by_key(|entry| Reverse(entry.0));
        for ((year, month), mut items) in months.into_iter().take(8) {
            items.sort_by(|left, right| {
                let left_time = left.capture_time.unwrap_or(left.created_at);
                let right_time = right.capture_time.unwrap_or(right.created_at);
                right_time.cmp(&left_time)
            });
            let count = items.len();
            items.truncate(40);
            groups.push(MediaMemoryGroup {
                id: format!("month-{year}-{month}"),
                title: format!("{year}年{month}月"),
                subtitle: format!("{count} 项回忆"),
                items,
            });
        }
        Ok(groups)
    }

    pub async fn media_duplicates(
        &self,
        owner_id: &str,
    ) -> Result<Vec<MediaDuplicateGroup>, AppError> {
        let rows = self.store.list_duplicate_media_items(owner_id).await?;
        let mut grouped: BTreeMap<String, Vec<rdrive_domain::MediaDuplicateItem>> = BTreeMap::new();
        for row in rows {
            grouped.entry(row.file_id.clone()).or_default().push(row);
        }
        Ok(grouped
            .into_iter()
            .filter(|(_, items)| items.len() > 1)
            .map(|(file_id, items)| {
                let size_bytes = items.first().map(|item| item.size_bytes).unwrap_or(0);
                let checksum_sha256 = items
                    .first()
                    .map(|item| item.checksum_sha256.clone())
                    .unwrap_or_default();
                let reclaimable_bytes = size_bytes * (items.len() as i64 - 1);
                MediaDuplicateGroup {
                    id: file_id,
                    checksum_sha256,
                    size_bytes,
                    reclaimable_bytes,
                    items,
                }
            })
            .collect())
    }

    pub async fn reconcile_media(
        &self,
        owner_id: &str,
        node_ids: &[String],
    ) -> Result<(Vec<String>, Vec<String>), AppError> {
        let mut unique = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for node_id in node_ids {
            let node_id = node_id.trim();
            if !node_id.is_empty() && seen.insert(node_id.to_string()) {
                unique.push(node_id.to_string());
            }
        }
        self.store.media_node_statuses(owner_id, &unique).await
    }

    pub async fn get_media_metadata(
        &self,
        owner_id: &str,
        node_id: &str,
    ) -> Result<MediaMetadataView, AppError> {
        self.store
            .get_media_metadata(owner_id, node_id)
            .await?
            .ok_or_else(|| AppError::NotFound("媒体文件不存在".to_string()))
    }

    pub async fn finalize_live_photo_group(
        &self,
        owner_id: &str,
        image_node_id: &str,
        motion_node_id: &str,
    ) -> Result<(), AppError> {
        self.store
            .finalize_live_photo_group(owner_id, image_node_id, motion_node_id, self.clock.now())
            .await
    }

    pub async fn process_pending_media(&self, limit: i64) -> Result<usize, AppError> {
        self.reload_storage_settings().await?;
        let jobs = self.store.claim_media_jobs(limit, self.clock.now()).await?;
        let mut completed = 0;
        for job in jobs {
            let store = Arc::clone(&self.store);
            let clock = Arc::clone(&self.clock);
            let job_id = job.job_id.clone();
            let lease_token = job.lease_token.clone();
            let (cancel_tx, mut cancel_rx) = tokio::sync::oneshot::channel::<()>();
            let heartbeat = tokio::spawn(async move {
                let mut interval = tokio::time::interval(std::time::Duration::from_secs(300));
                interval.tick().await;
                loop {
                    tokio::select! {
                        _ = interval.tick() => {
                            match store
                                .renew_job_lease(
                                    &job_id,
                                    &lease_token,
                                    900,
                                    clock.now(),
                                )
                                .await
                            {
                                Ok(true) => {}
                                Ok(false) => break,
                                Err(error) => {
                                    tracing::warn!(%error, %job_id, "媒体任务续租失败");
                                }
                            }
                        }
                        _ = &mut cancel_rx => break,
                    }
                }
            });
            let outcome = self.process_media_job(&job).await;
            let _ = cancel_tx.send(());
            let _ = heartbeat.await;
            match outcome {
                Ok(()) => completed += 1,
                Err(error) => {
                    tracing::warn!(%error, asset_id = %job.asset_id, "媒体处理失败");
                    let _ = self
                        .store
                        .fail_media_processing(
                            &crate::models::MediaJobFailure {
                                job_id: job.job_id.clone(),
                                lease_token: job.lease_token.clone(),
                                retryable: matches!(error, AppError::Internal(_)),
                                asset_id: job.asset_id.clone(),
                                node_version_id: job.node_version_id.clone(),
                                attempt: job.attempt,
                                status: "failed".to_string(),
                                error: error.to_string(),
                            },
                            self.clock.now(),
                        )
                        .await;
                    completed += 1;
                }
            }
        }
        Ok(completed)
    }

    async fn process_media_job(
        &self,
        job: &crate::models::MediaProcessingJob,
    ) -> Result<(), AppError> {
        let file = self
            .store
            .get_file_info(&job.owner_id, &job.primary_file_id, false)
            .await?
            .ok_or_else(|| AppError::NotFound("待处理的媒体文件不存在".to_string()))?;
        if file.node.space != NodeSpace::Default {
            return Err(AppError::NotFound("待处理的媒体文件不存在".to_string()));
        }
        let workspace = tempfile::tempdir()
            .map_err(|error| AppError::Internal(format!("创建媒体处理目录失败: {error}")))?;
        let work_dir = workspace.path().to_path_buf();
        let extension = media_file_extension(&file.node.name, &file.node.mime_type);
        let source_path = work_dir.join(format!("source.{extension}"));
        self.blobs
            .copy_to_path(&file.blob.locator(), &source_path)
            .await?;

        let motion_node = if let Some(motion_node_id) = &job.motion_node_id {
            self.store
                .get_node(&job.owner_id, motion_node_id, false)
                .await?
        } else if job.mime_type.to_lowercase().starts_with("image/") {
            self.store
                .find_live_photo_motion(&job.owner_id, &job.primary_file_id, &file.node.name)
                .await?
        } else {
            None
        };
        let motion_source = if let Some(node) = motion_node.as_ref() {
            let info = self
                .store
                .get_file_info(&job.owner_id, &node.id, false)
                .await?
                .ok_or_else(|| AppError::NotFound("实况动态文件不存在".to_string()))?;
            let extension = media_file_extension(&info.node.name, &info.node.mime_type);
            let motion_path = work_dir.join(format!("motion-source.{extension}"));
            self.blobs
                .copy_to_path(&info.blob.locator(), &motion_path)
                .await?;
            Some(MotionSourceInput {
                path: motion_path,
                mime_type: info.node.mime_type.clone(),
                name: info.node.name.clone(),
            })
        } else {
            None
        };

        let result = self
            .media
            .process(MediaProcessInput {
                work_dir: work_dir.clone(),
                source_path,
                name: file.node.name.clone(),
                mime_type: file.node.mime_type.clone(),
                motion_source,
            })
            .await?;

        let mut derivatives: Vec<CompletedDerivative> =
            Vec::with_capacity(result.derivatives.len());
        let storage_id = self.blobs.default_storage_id().to_string();
        let mut uploaded_objects: Vec<BlobLocator> = Vec::with_capacity(result.derivatives.len());
        for derivative in result.derivatives {
            let storage_key = format!("derivatives/{}/{}.bin", job.owner_id, new_id());
            let locator = BlobLocator::new(storage_id.clone(), storage_key.clone());
            let stored = match self.blobs.put_file(&locator, &derivative.path).await {
                Ok(stored) => stored,
                Err(error) => {
                    for uploaded in &uploaded_objects {
                        let _ = self.blobs.delete(uploaded).await;
                    }
                    return Err(error);
                }
            };
            uploaded_objects.push(locator);
            derivatives.push(CompletedDerivative {
                profile: derivative.profile,
                storage_id: storage_id.clone(),
                storage_key,
                mime_type: derivative.mime_type,
                width: derivative.width,
                height: derivative.height,
                duration_ms: derivative.duration_ms,
                size_bytes: stored.size_bytes,
                checksum_sha256: stored.checksum_sha256,
            });
        }

        let has_motion = derivatives
            .iter()
            .any(|derivative| derivative.profile == "motion_preview");
        let completed = CompletedMediaProcessing {
            asset_id: job.asset_id.clone(),
            job_id: job.job_id.clone(),
            lease_token: job.lease_token.clone(),
            owner_id: job.owner_id.clone(),
            node_id: job.primary_file_id.clone(),
            node_version_id: job.node_version_id.clone(),
            attempt: job.attempt,
            status: result.status,
            error: result.error,
            subtype: has_motion.then_some(result.subtype).flatten(),
            motion_source: has_motion.then_some(result.motion_source).flatten(),
            motion_node_id: has_motion
                .then(|| motion_node.map(|node| node.id))
                .flatten(),
            width: result.width,
            height: result.height,
            motion_duration_ms: has_motion.then_some(result.motion_duration_ms).flatten(),
            metadata_status: result.metadata_status,
            metadata_error: result.metadata_error,
            metadata: result.metadata,
            derivatives,
        };
        let applied = match self
            .store
            .complete_media_processing(&completed, self.clock.now())
            .await
        {
            Ok(applied) => applied,
            Err(error) => {
                for locator in &uploaded_objects {
                    let _ = self.blobs.delete(locator).await;
                }
                return Err(error);
            }
        };
        if !applied {
            for locator in &uploaded_objects {
                let _ = self.blobs.delete(locator).await;
            }
        }
        Ok(())
    }

    pub async fn list_collections(&self, owner_id: &str) -> Result<Vec<Collection>, AppError> {
        self.store.list_collections(owner_id).await
    }

    pub async fn create_collection(
        &self,
        owner_id: &str,
        input: CollectionInput,
    ) -> Result<Collection, AppError> {
        let name = clean_collection_name(&input.name)?;
        let description = input
            .description
            .trim()
            .chars()
            .take(500)
            .collect::<String>();
        self.store
            .create_collection(owner_id, &new_id(), &name, &description, self.clock.now())
            .await
    }

    pub async fn asset_references(
        &self,
        owner: &str,
        asset: &str,
    ) -> Result<crate::AssetReferences, AppError> {
        self.store.asset_references(owner, asset).await
    }
    pub async fn trash_asset(
        &self,
        owner: &str,
        input: &crate::AssetTrash,
    ) -> Result<Vec<Node>, AppError> {
        self.store.trash_asset(owner, input, self.clock.now()).await
    }
    pub async fn collection_asset(
        &self,
        owner: &str,
        collection: &str,
        asset: &str,
        add: bool,
    ) -> Result<(), AppError> {
        self.store
            .collection_asset(owner, collection, asset, add, self.clock.now())
            .await
    }

    pub async fn add_collection_item(
        &self,
        owner_id: &str,
        collection_id: &str,
        node_id: &str,
    ) -> Result<(), AppError> {
        self.store
            .add_collection_item(owner_id, collection_id, node_id, self.clock.now())
            .await
    }

    pub async fn remove_collection_item(
        &self,
        owner_id: &str,
        collection_id: &str,
        node_id: &str,
    ) -> Result<(), AppError> {
        self.store
            .remove_collection_item(owner_id, collection_id, node_id, self.clock.now())
            .await
    }

    pub async fn list_collection_items(
        &self,
        owner_id: &str,
        collection_id: &str,
    ) -> Result<Vec<MediaAsset>, AppError> {
        self.store
            .list_collection_items(owner_id, collection_id)
            .await
    }

    pub async fn create_document(
        &self,
        owner_id: &str,
        input: DocumentInput,
    ) -> Result<Document, AppError> {
        self.ensure_document_size(&input.content)?;
        let (name, mime_type, language) = document_metadata(&input.name, input.language.as_deref());
        let blob = self
            .write_document_blob(input.content.as_bytes().to_vec())
            .await?;
        let node = self
            .store
            .create_document_file(
                owner_id,
                &new_id(),
                input.parent_id.as_deref(),
                &clean_name(&name),
                &mime_type,
                &blob,
                self.clock.now(),
            )
            .await;
        match node {
            Ok(node) => Ok(Document {
                node,
                language,
                content: input.content,
                etag: blob.checksum_sha256,
            }),
            Err(error) => {
                let target = BlobLocator::new(blob.storage_id.clone(), blob.storage_key.clone());
                let _ = self.blobs.delete(&target).await;
                Err(error)
            }
        }
    }

    pub async fn get_document(&self, owner_id: &str, node_id: &str) -> Result<Document, AppError> {
        let file = self
            .store
            .get_file_info(owner_id, node_id, false)
            .await?
            .ok_or_else(|| AppError::NotFound("文档不存在".to_string()))?;
        if file.node.space != NodeSpace::Default {
            return Err(AppError::NotFound("文档不存在".to_string()));
        }
        if !is_text_mime(&file.node.mime_type) {
            return Err(AppError::BadRequest("该文件不是文本文档".to_string()));
        }
        let mut reader = self
            .blobs
            .open(&file.blob.locator(), 0, file.blob.size_bytes as u64)
            .await?;
        let mut content = String::new();
        reader
            .read_to_string(&mut content)
            .await
            .map_err(|error| AppError::Internal(format!("读取文档失败: {error}")))?;
        let language = language_for(&file.node.name, &file.node.mime_type);
        Ok(Document {
            node: file.node,
            language,
            content,
            etag: file.blob.checksum_sha256,
        })
    }

    pub async fn save_document(
        &self,
        owner_id: &str,
        node_id: &str,
        content: &str,
        expected_etag: Option<&str>,
    ) -> Result<Document, AppError> {
        self.ensure_document_size(content)?;
        let current = self.get_document(owner_id, node_id).await?;
        if let Some(expected) = expected_etag
            && expected.trim_matches('"') != current.etag
        {
            return Err(AppError::PreconditionFailed(
                "文档已被其他客户端修改".to_string(),
            ));
        }
        let blob = self
            .write_document_blob(content.as_bytes().to_vec())
            .await?;
        let node = self
            .store
            .replace_file_version(
                owner_id,
                node_id,
                current.node.version,
                &current.node.mime_type,
                &blob,
                self.clock.now(),
            )
            .await;
        match node {
            Ok(node) => Ok(Document {
                language: language_for(&node.name, &node.mime_type),
                node,
                content: content.to_string(),
                etag: blob.checksum_sha256,
            }),
            Err(error) => {
                let target = BlobLocator::new(blob.storage_id.clone(), blob.storage_key.clone());
                let _ = self.blobs.delete(&target).await;
                Err(error)
            }
        }
    }

    async fn write_document_blob(&self, bytes: Vec<u8>) -> Result<NewBlob, AppError> {
        self.reload_storage_settings().await?;
        let id = new_id();
        let storage_key = format!("blobs/{id}");
        let storage_id = self.blobs.default_storage_id().to_string();
        let target = BlobLocator::new(storage_id.clone(), storage_key.clone());
        let stored = self.blobs.put_bytes(&target, Bytes::from(bytes)).await?;
        Ok(NewBlob {
            id,
            storage_id,
            storage_key,
            size_bytes: stored.size_bytes,
            checksum_sha256: stored.checksum_sha256,
        })
    }

    fn ensure_document_size(&self, content: &str) -> Result<(), AppError> {
        if content.len() as i64 > self.config.max_document_bytes {
            return Err(AppError::PayloadTooLarge("文档超过大小限制".to_string()));
        }
        Ok(())
    }

    pub async fn create_pairing_code(
        &self,
        owner_id: &str,
    ) -> Result<(String, DateTime<Utc>), AppError> {
        let now = self.clock.now();
        let code = random_code(8);
        let expires_at = now + Duration::minutes(self.config.pairing_ttl_minutes);
        self.store
            .create_pairing(owner_id, &token_hash(&code), expires_at, now)
            .await?;
        Ok((code, expires_at))
    }

    pub async fn list_devices(&self, owner_id: &str) -> Result<Vec<Device>, AppError> {
        self.store.list_devices(owner_id).await
    }

    pub async fn pair_device(&self, input: PairDeviceInput) -> Result<DeviceSession, AppError> {
        let now = self.clock.now();
        let device_id = new_id();
        let token = random_token(32);
        let device = Device {
            id: device_id.clone(),
            owner_id: String::new(),
            name: clean_name(&input.name),
            platform: input.platform.trim().chars().take(64).collect(),
            app_version: input.app_version.trim().chars().take(64).collect(),
            status: "active".to_string(),
            last_seen_at: Some(now),
            created_at: now,
        };
        let owner_id = self
            .store
            .exchange_pairing(
                &token_hash(&input.code.trim().to_uppercase()),
                &device,
                &new_id(),
                &token_hash(&token),
                now,
            )
            .await?
            .ok_or(AppError::Unauthorized)?;
        Ok(DeviceSession {
            token,
            device: Device { owner_id, ..device },
        })
    }

    pub async fn register_device(
        &self,
        owner_id: &str,
        name: String,
        platform: String,
        app_version: String,
    ) -> Result<DeviceSession, AppError> {
        let (code, _) = self.create_pairing_code(owner_id).await?;
        self.pair_device(PairDeviceInput {
            code,
            name,
            platform,
            app_version,
        })
        .await
    }

    pub async fn authenticate_device(&self, token: &str) -> Result<Device, AppError> {
        self.store
            .device_by_credential(&token_hash(token), self.clock.now())
            .await?
            .ok_or(AppError::Unauthorized)
    }

    pub async fn create_sync_profile(
        &self,
        device: &Device,
        input: SyncProfileInput,
    ) -> Result<SyncProfile, AppError> {
        let name = clean_collection_name(&input.name)?;
        let profile = SyncProfile {
            id: new_id(),
            device_id: device.id.clone(),
            name,
            scope_type: input.scope_type,
            scope_id: input.scope_id,
            direction: input.direction,
            delete_policy: input.delete_policy,
            conflict_policy: input.conflict_policy,
            enabled: input.enabled,
            created_at: self.clock.now(),
        };
        self.store.create_sync_profile(&profile).await
    }

    pub async fn list_sync_profiles(&self, device: &Device) -> Result<Vec<SyncProfile>, AppError> {
        self.store
            .list_sync_profiles(&device.owner_id, &device.id)
            .await
    }

    pub async fn revoke_device(&self, owner_id: &str, device_id: &str) -> Result<(), AppError> {
        self.store
            .revoke_device(owner_id, device_id, self.clock.now())
            .await
    }

    pub async fn sync_bootstrap(&self, device: &Device) -> Result<SyncBootstrap, AppError> {
        let (cursor, nodes, collections) =
            self.store.sync_bootstrap_snapshot(&device.owner_id).await?;
        Ok(SyncBootstrap {
            cursor,
            nodes,
            collections,
        })
    }

    pub async fn sync_bootstrap_page(
        &self,
        device: &Device,
        snapshot_id: Option<&str>,
        cursor: Option<&str>,
        limit: i64,
    ) -> Result<crate::SnapshotPage, AppError> {
        self.store
            .sync_snapshot_page(
                &device.owner_id,
                &device.id,
                snapshot_id,
                cursor,
                limit.clamp(1, 500),
                self.clock.now(),
            )
            .await
    }

    pub async fn sync_delta(
        &self,
        device: &Device,
        after: i64,
        limit: i64,
    ) -> Result<SyncDelta, AppError> {
        if after < 0 {
            return Err(AppError::BadRequest("同步游标无效".to_string()));
        }
        let limit = limit.clamp(1, 1000);
        let (changes, high_water) = self
            .store
            .sync_changes(&device.owner_id, after, limit + 1)
            .await?
            .ok_or_else(|| AppError::ResyncRequired("同步游标已过期".to_string()))?;
        let has_more = changes.len() as i64 > limit;
        let changes = changes.into_iter().take(limit as usize).collect::<Vec<_>>();
        let cursor = if has_more {
            changes.last().map_or(after, |change| change.seq)
        } else {
            high_water
        };
        Ok(SyncDelta {
            cursor,
            changes,
            has_more,
        })
    }

    pub async fn apply_sync_mutations(
        &self,
        device: &Device,
        mutations: &[SyncMutation],
    ) -> Result<Vec<SyncApplyResult>, AppError> {
        Ok(self
            .sync_results(device, mutations, false)
            .await?
            .into_iter()
            .map(|(result, _)| result)
            .collect())
    }

    pub async fn sync_results(
        &self,
        device: &Device,
        mutations: &[SyncMutation],
        v2: bool,
    ) -> Result<Vec<(SyncApplyResult, bool)>, AppError> {
        if mutations.len() > 200 {
            return Err(AppError::BadRequest(
                "单批同步命令不能超过 200 条".to_string(),
            ));
        }
        let now = self.clock.now();
        for mutation in mutations {
            if mutation.mutation_id.trim().is_empty() {
                return Err(AppError::BadRequest("mutation_id 不能为空".to_string()));
            }
        }
        let mut results = Vec::with_capacity(mutations.len());
        for mutation in mutations {
            results.push(
                self.store
                    .apply_sync_mutation(&device.owner_id, &device.id, mutation, v2, now)
                    .await?,
            );
        }
        Ok(results)
    }

    pub async fn reconcile_device_assets(
        &self,
        device: &Device,
        assets: &[crate::DeviceAssetInput],
    ) -> Result<Vec<crate::DeviceAssetStatus>, AppError> {
        if assets.len() > 500 {
            return Err(AppError::BadRequest(
                "单次设备资产核对不能超过 500 条".to_string(),
            ));
        }
        for asset in assets {
            if asset.local_asset_id.trim().is_empty() {
                return Err(AppError::BadRequest("local_asset_id 不能为空".to_string()));
            }
            if asset.checksum_sha256.len() != 64
                || !asset
                    .checksum_sha256
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit())
            {
                return Err(AppError::BadRequest(
                    "checksum_sha256 必须是 64 位十六进制字符串".to_string(),
                ));
            }
            if asset.size_bytes < 0 {
                return Err(AppError::BadRequest("size_bytes 不能为负数".to_string()));
            }
        }
        self.store
            .reconcile_device_assets(&device.owner_id, &device.id, assets, self.clock.now())
            .await
    }

    pub async fn cleanup(&self) -> Result<CleanupReport, AppError> {
        self.reload_storage_settings().await?;
        let mut report = self.store.cleanup(self.clock.now()).await?;
        let locators = report.orphan_object_keys.clone();
        let mut deleted = Vec::with_capacity(locators.len());
        for locator in &locators {
            match self.blobs.delete(locator).await {
                Ok(()) => deleted.push(locator.clone()),
                Err(error) => {
                    tracing::warn!(%error, storage_id = %locator.storage_id, key = %locator.key, "删除孤立对象失败")
                }
            }
        }
        report.removed_blobs = self.store.confirm_blob_deletions(&deleted).await?;
        for session_id in &report.expired_upload_ids {
            if let Err(error) = self.blobs.discard_upload(session_id).await {
                tracing::warn!(%error, %session_id, "清理过期上传暂存失败");
            }
        }
        report.orphan_object_keys.clear();
        report.expired_upload_ids.clear();
        Ok(report)
    }

    pub async fn list_jobs(
        &self,
        state: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<crate::models::JobRecord>, AppError> {
        self.store.list_jobs(state, limit, offset).await
    }

    pub async fn retry_job(&self, job_id: &str) -> Result<bool, AppError> {
        self.store.retry_job(job_id, self.clock.now()).await
    }

    pub async fn latest_event_seq(&self, owner_id: &str) -> Result<i64, AppError> {
        self.store.latest_event_seq(owner_id).await
    }

    pub async fn events_after(
        &self,
        owner_id: &str,
        after: i64,
        limit: i64,
    ) -> Result<Vec<crate::models::ServerEvent>, AppError> {
        self.store.events_after(owner_id, after, limit).await
    }
}

fn normalize_checksum(raw: &str) -> Result<String, AppError> {
    let checksum = raw.trim().to_ascii_lowercase();
    if checksum.len() != 64 || !checksum.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(AppError::BadRequest("SHA-256 校验值格式无效".to_string()));
    }
    Ok(checksum)
}

fn validate_upload_parts(
    upload: &UploadSession,
    parts: &[UploadPart],
) -> Result<Vec<i64>, AppError> {
    if parts.len() as i64 != upload.part_count {
        return Err(AppError::Conflict("仍有分片未上传".to_string()));
    }
    let mut numbers = parts.iter().map(|part| part.part_no).collect::<Vec<_>>();
    numbers.sort_unstable();
    numbers.dedup();
    if numbers.len() as i64 != upload.part_count
        || numbers.first().copied() != Some(1)
        || numbers.last().copied() != Some(upload.part_count)
    {
        return Err(AppError::Conflict("分片不完整".to_string()));
    }
    if parts.iter().map(|part| part.size_bytes).sum::<i64>() != upload.size_bytes {
        return Err(AppError::BadRequest("分片总大小与声明不一致".to_string()));
    }
    for part in parts {
        let is_last = part.part_no == upload.part_count;
        if !is_last && part.size_bytes != upload.chunk_size {
            return Err(AppError::BadRequest("非末尾分片大小不正确".to_string()));
        }
    }
    Ok(numbers)
}

fn validate_media_size(name: &str, mime: &str, size: i64, max: i64) -> Result<(), AppError> {
    if max > 0
        && size > max
        && (media_kind(&mime.trim().to_ascii_lowercase()).is_some()
            || mime_from_filename(name).and_then(media_kind).is_some())
    {
        return Err(AppError::PayloadTooLarge(format!(
            "媒体文件超过单文件上传上限（{max} 字节）"
        )));
    }
    Ok(())
}

fn normalize_upload_mime(name: &str, supplied: &str) -> String {
    let supplied = supplied.trim().to_lowercase();
    if (supplied.is_empty() || supplied == "application/octet-stream")
        && let Some(inferred) = mime_from_filename(name)
    {
        return inferred.to_string();
    }
    match supplied.as_str() {
        "image/heic-sequence" => "image/heic".to_string(),
        "image/heif-sequence" => "image/heif".to_string(),
        "" | "application/octet-stream" => "application/octet-stream".to_string(),
        _ => supplied,
    }
}

fn mime_from_filename(name: &str) -> Option<&'static str> {
    let base_name = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(name)
        .to_lowercase();
    match base_name.as_str() {
        "dockerfile" | "makefile" | "gnumakefile" | ".gitignore" | ".dockerignore"
        | ".editorconfig" | ".env" | "license" => return Some("text/plain"),
        "readme" => return Some("text/markdown"),
        _ => {}
    }
    let extension = base_name.rsplit_once('.')?.1.to_lowercase();
    match extension.as_str() {
        "md" | "markdown" | "mdx" => Some("text/markdown"),
        "csv" => Some("text/csv"),
        "tsv" => Some("text/tab-separated-values"),
        "txt" | "log" => Some("text/plain"),
        "json" | "jsonc" => Some("application/json"),
        "yaml" | "yml" => Some("application/yaml"),
        "toml" => Some("application/toml"),
        "xml" => Some("application/xml"),
        "html" | "htm" | "xhtml" => Some("text/html"),
        "css" => Some("text/css"),
        "js" | "jsx" | "mjs" | "cjs" => Some("text/javascript"),
        "ts" | "tsx" | "mts" | "cts" => Some("text/typescript"),
        "rs" => Some("text/x-rust"),
        "py" | "pyw" => Some("text/x-python"),
        "sql" => Some("application/sql"),
        "sh" | "bash" | "zsh" => Some("text/x-shellscript"),
        "go" | "java" | "kt" | "kts" | "swift" | "c" | "h" | "cc" | "cpp" | "cxx" | "hpp"
        | "cs" | "rb" | "php" | "scss" | "less" | "diff" | "patch" => Some("text/plain"),
        "heic" => Some("image/heic"),
        "heif" => Some("image/heif"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "png" => Some("image/png"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        "avif" => Some("image/avif"),
        "svg" => Some("image/svg+xml"),
        "bmp" => Some("image/bmp"),
        "tif" | "tiff" => Some("image/tiff"),
        "mov" => Some("video/quicktime"),
        "mp4" | "m4v" => Some("video/mp4"),
        "webm" => Some("video/webm"),
        "mkv" => Some("video/x-matroska"),
        "avi" => Some("video/x-msvideo"),
        "mp3" => Some("audio/mpeg"),
        "m4a" => Some("audio/mp4"),
        "aac" => Some("audio/aac"),
        "flac" => Some("audio/flac"),
        "wav" => Some("audio/wav"),
        "ogg" => Some("audio/ogg"),
        "opus" => Some("audio/opus"),
        _ => None,
    }
}

fn media_file_extension(name: &str, mime_type: &str) -> String {
    if let Some((_, extension)) = name.rsplit_once('.') {
        let lowered = extension.to_lowercase();
        if !lowered.is_empty()
            && lowered.len() <= 8
            && lowered
                .chars()
                .all(|character| character.is_ascii_alphanumeric())
        {
            return lowered;
        }
    }
    match mime_type.to_lowercase().as_str() {
        "image/heic" => "heic",
        "image/heif" => "heif",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/png" => "png",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "video/quicktime" | "video/mov" => "mov",
        "video/mp4" => "mp4",
        "video/webm" => "webm",
        "audio/mpeg" => "mp3",
        "audio/mp4" => "m4a",
        _ => "bin",
    }
    .to_string()
}

fn link_view(link: AccessLink, locked: bool) -> PublicLinkView {
    let permissions = link
        .capabilities
        .split(',')
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    PublicLinkView {
        token: link.token,
        file_name: link.target_name,
        size_bytes: 0,
        mime_type: String::new(),
        locked,
        expires_at: link.expires_at,
        permissions,
    }
}

fn normalize_permissions(input: Option<Vec<String>>) -> Vec<String> {
    let mut result = Vec::new();
    for permission in input.unwrap_or_else(|| vec!["preview".to_string(), "download".to_string()]) {
        let value = permission.trim().to_lowercase();
        if (value == "preview" || value == "download") && !result.contains(&value) {
            result.push(value);
        }
    }
    if result.is_empty() {
        result.push("preview".to_string());
    }
    result
}

fn resolve_range(range: Option<(u64, Option<u64>)>, size: u64) -> Result<(u64, u64), AppError> {
    let Some((start, requested_end)) = range else {
        return Ok((0, size));
    };
    if start >= size && size > 0 {
        return Err(AppError::BadRequest("Range 起点超出文件大小".to_string()));
    }
    let end = requested_end
        .map(|value| value.saturating_add(1).min(size))
        .unwrap_or(size);
    if end < start {
        return Err(AppError::BadRequest("Range 无效".to_string()));
    }
    Ok((start, end))
}

fn validate_username(value: &str) -> Result<String, AppError> {
    let value = value.trim();
    let valid = (3..=64).contains(&value.len())
        && value
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "_-".contains(character));
    if !valid {
        return Err(AppError::BadRequest(
            "用户名需为 3-64 位字母、数字、下划线或连字符".to_string(),
        ));
    }
    Ok(value.to_string())
}

fn validate_password(value: &str) -> Result<(), AppError> {
    if value.chars().count() < 8 || value.len() > 256 {
        return Err(AppError::BadRequest(
            "密码长度需为 8-256 个字符".to_string(),
        ));
    }
    Ok(())
}

fn clean_collection_name(value: &str) -> Result<String, AppError> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > 100 {
        return Err(AppError::BadRequest("名称需为 1-100 个字符".to_string()));
    }
    Ok(value.to_string())
}

fn document_metadata(name: &str, language: Option<&str>) -> (String, String, String) {
    let lower = name.to_lowercase();
    let (extension, mime, inferred) = if lower.ends_with(".md") || lower.ends_with(".markdown") {
        ("md", "text/markdown", "markdown")
    } else if lower.ends_with(".json") {
        ("json", "application/json", "json")
    } else if lower.ends_with(".csv") {
        ("csv", "text/csv", "csv")
    } else if lower.ends_with(".tsv") {
        ("tsv", "text/tab-separated-values", "csv")
    } else if lower.ends_with(".toml") {
        ("toml", "text/plain", "toml")
    } else if lower.ends_with(".yaml") || lower.ends_with(".yml") {
        ("yaml", "text/plain", "yaml")
    } else if lower.ends_with(".rs") {
        ("rs", "text/plain", "rust")
    } else if lower.ends_with(".ts") || lower.ends_with(".tsx") {
        ("ts", "text/plain", "typescript")
    } else if lower.ends_with(".js") || lower.ends_with(".jsx") {
        ("js", "text/plain", "javascript")
    } else if lower.ends_with(".py") {
        ("py", "text/plain", "python")
    } else {
        match language
            .unwrap_or("markdown")
            .trim()
            .to_lowercase()
            .as_str()
        {
            "rust" | "rs" => ("rs", "text/plain", "rust"),
            "typescript" | "ts" => ("ts", "text/plain", "typescript"),
            "javascript" | "js" => ("js", "text/plain", "javascript"),
            "python" | "py" => ("py", "text/plain", "python"),
            "json" => ("json", "application/json", "json"),
            "csv" => ("csv", "text/csv", "csv"),
            "tsv" => ("tsv", "text/tab-separated-values", "csv"),
            "toml" => ("toml", "text/plain", "toml"),
            "yaml" | "yml" => ("yaml", "text/plain", "yaml"),
            "text" | "plaintext" => ("txt", "text/plain", "text"),
            _ => ("md", "text/markdown", "markdown"),
        }
    };
    let name = if name.to_lowercase().ends_with(&format!(".{extension}")) {
        name.to_string()
    } else {
        format!("{name}.{extension}")
    };
    let language = language
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(inferred)
        .to_lowercase();
    (name, mime.to_string(), language)
}

fn language_for(name: &str, mime: &str) -> String {
    let lower = name.to_lowercase();
    if lower.ends_with(".md") || lower.ends_with(".markdown") {
        "markdown".to_string()
    } else if lower.ends_with(".json") || mime == "application/json" {
        "json".to_string()
    } else if lower.ends_with(".csv")
        || lower.ends_with(".tsv")
        || mime == "text/csv"
        || mime == "text/tab-separated-values"
    {
        "csv".to_string()
    } else if lower.ends_with(".rs") {
        "rust".to_string()
    } else if lower.ends_with(".ts") || lower.ends_with(".tsx") {
        "typescript".to_string()
    } else if lower.ends_with(".js") || lower.ends_with(".jsx") {
        "javascript".to_string()
    } else if lower.ends_with(".py") {
        "python".to_string()
    } else if lower.ends_with(".toml") {
        "toml".to_string()
    } else if lower.ends_with(".yaml") || lower.ends_with(".yml") {
        "yaml".to_string()
    } else {
        "text".to_string()
    }
}

fn token_hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

fn build_storage_settings(
    existing: &StorageSettings,
    input: StorageSettingsUpdate,
) -> Result<StorageSettings, AppError> {
    match input.backend {
        StorageBackend::Local => Ok(StorageSettings {
            backend: StorageBackend::Local,
            s3: existing.s3.clone(),
        }),
        StorageBackend::S3 => {
            let update = input.s3.ok_or_else(|| {
                AppError::BadRequest("选择 S3 存储时必须填写 S3 配置".to_string())
            })?;
            let previous_secret = existing
                .s3
                .as_ref()
                .map(|s3| s3.secret_key.as_str())
                .unwrap_or_default();
            let s3 = normalized_s3_settings(&update, previous_secret)?;
            Ok(StorageSettings {
                backend: StorageBackend::S3,
                s3: Some(s3),
            })
        }
    }
}

fn normalized_s3_settings(
    update: &S3StorageSettingsUpdate,
    previous_secret: &str,
) -> Result<S3StorageSettings, AppError> {
    let endpoint = update.endpoint.trim().trim_end_matches('/').to_string();
    if endpoint.is_empty() {
        return Err(AppError::BadRequest("S3 Endpoint 不能为空".to_string()));
    }
    if !endpoint.starts_with("http://") && !endpoint.starts_with("https://") {
        return Err(AppError::BadRequest(
            "S3 Endpoint 必须以 http:// 或 https:// 开头".to_string(),
        ));
    }
    let region = update
        .region
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("us-east-1")
        .to_string();
    let bucket = update.bucket.trim().to_string();
    if bucket.is_empty() {
        return Err(AppError::BadRequest("S3 Bucket 不能为空".to_string()));
    }
    let prefix = update
        .prefix
        .as_deref()
        .map(str::trim)
        .unwrap_or_default()
        .trim_matches('/')
        .to_string();
    let access_key = update.access_key.trim().to_string();
    if access_key.is_empty() {
        return Err(AppError::BadRequest("S3 Access Key 不能为空".to_string()));
    }
    let secret_key = update
        .secret_key
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(previous_secret)
        .to_string();
    if secret_key.is_empty() {
        return Err(AppError::BadRequest("S3 Secret Key 不能为空".to_string()));
    }
    Ok(S3StorageSettings {
        endpoint,
        region,
        bucket,
        prefix,
        access_key,
        secret_key,
    })
}

fn new_id() -> String {
    Uuid::now_v7().to_string()
}

fn random_token(bytes: usize) -> String {
    let mut buffer = vec![0_u8; bytes];
    OsRng.fill_bytes(&mut buffer);
    hex::encode(buffer)
}

fn random_alphanumeric(length: usize) -> String {
    Alphanumeric
        .sample_iter(&mut OsRng)
        .take(length)
        .map(char::from)
        .collect()
}

fn imagebed_authorization_view(record: &ApiTokenRecord) -> ImagebedAuthorizationView {
    ImagebedAuthorizationView {
        configured: true,
        display_prefix: record.display_prefix.clone(),
        display_suffix: record.display_suffix.clone(),
        scopes: record
            .scopes
            .split(',')
            .map(str::trim)
            .filter(|scope| !scope.is_empty())
            .map(ToOwned::to_owned)
            .collect(),
        created_at: Some(record.created_at),
        last_used_at: record.last_used_at,
        expires_at: record.expires_at,
    }
}

fn empty_imagebed_authorization_view() -> ImagebedAuthorizationView {
    ImagebedAuthorizationView {
        configured: false,
        display_prefix: String::new(),
        display_suffix: String::new(),
        scopes: vec![IMAGEBED_UPLOAD_SCOPE.to_string()],
        created_at: None,
        last_used_at: None,
        expires_at: None,
    }
}

fn random_code(length: usize) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut result = String::with_capacity(length);
    while result.len() < length {
        let mut byte = [0_u8; 1];
        OsRng.fill_bytes(&mut byte);
        if let Some(character) = ALPHABET.get(byte[0] as usize % ALPHABET.len()) {
            result.push(*character as char);
        }
    }
    result
}
