use super::*;

impl DriveService {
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
}
