use std::path::{Component, Path, PathBuf};

use super::*;

const BACKUP_FORMAT_VERSION: u32 = 1;
const MAX_REPORTED_ISSUES: usize = 500;

enum BackupTarget {
    Local(PathBuf),
    Remote(Arc<dyn crate::BackupStorage>),
}

impl DriveService {
    pub async fn storage_usage(&self) -> Result<crate::models::StorageUsageView, AppError> {
        self.reload_storage_settings().await?;
        self.store.storage_usage(self.clock.now()).await
    }

    pub async fn check_storage(
        &self,
        verify_checksums: bool,
    ) -> Result<crate::models::StorageCheckReport, AppError> {
        self.reload_storage_settings().await?;
        let objects = self.store.storage_objects().await?;
        let mut report = crate::models::StorageCheckReport {
            generated_at: self.clock.now(),
            checked_objects: objects.len() as i64,
            verified_checksums: verify_checksums,
            healthy_objects: 0,
            missing_objects: 0,
            size_mismatches: 0,
            checksum_mismatches: 0,
            issues: Vec::new(),
        };
        for object in &objects {
            let locator = object.locator();
            let actual_size = match self.blobs.object_size(&locator).await {
                Ok(size) => size,
                Err(AppError::NotFound(_)) => {
                    report.missing_objects += 1;
                    push_issue(
                        &mut report.issues,
                        crate::models::StorageIssue {
                            kind: "missing".to_string(),
                            object_kind: Some(object.kind),
                            object_id: Some(object.id.clone()),
                            storage_id: Some(object.storage_id.clone()),
                            storage_key: Some(object.storage_key.clone()),
                            message: "物理对象不存在".to_string(),
                        },
                    );
                    continue;
                }
                Err(error) => {
                    push_issue(
                        &mut report.issues,
                        crate::models::StorageIssue {
                            kind: "unreadable".to_string(),
                            object_kind: Some(object.kind),
                            object_id: Some(object.id.clone()),
                            storage_id: Some(object.storage_id.clone()),
                            storage_key: Some(object.storage_key.clone()),
                            message: error.to_string(),
                        },
                    );
                    continue;
                }
            };
            let expected_size = u64::try_from(object.size_bytes).unwrap_or(0);
            if actual_size != expected_size {
                report.size_mismatches += 1;
                push_issue(
                    &mut report.issues,
                    crate::models::StorageIssue {
                        kind: "size_mismatch".to_string(),
                        object_kind: Some(object.kind),
                        object_id: Some(object.id.clone()),
                        storage_id: Some(object.storage_id.clone()),
                        storage_key: Some(object.storage_key.clone()),
                        message: format!(
                            "对象大小不一致：记录 {expected_size}，实际 {actual_size}"
                        ),
                    },
                );
                continue;
            }
            if verify_checksums && let Some(expected) = object.checksum_sha256.as_deref() {
                match self.object_checksum(&locator, actual_size).await {
                    Ok(actual) if actual == expected => {}
                    Ok(actual) => {
                        report.checksum_mismatches += 1;
                        push_issue(
                            &mut report.issues,
                            crate::models::StorageIssue {
                                kind: "checksum_mismatch".to_string(),
                                object_kind: Some(object.kind),
                                object_id: Some(object.id.clone()),
                                storage_id: Some(object.storage_id.clone()),
                                storage_key: Some(object.storage_key.clone()),
                                message: format!(
                                    "对象校验值不一致：记录 {expected}，实际 {actual}"
                                ),
                            },
                        );
                        continue;
                    }
                    Err(error) => {
                        push_issue(
                            &mut report.issues,
                            crate::models::StorageIssue {
                                kind: "unreadable".to_string(),
                                object_kind: Some(object.kind),
                                object_id: Some(object.id.clone()),
                                storage_id: Some(object.storage_id.clone()),
                                storage_key: Some(object.storage_key.clone()),
                                message: error.to_string(),
                            },
                        );
                        continue;
                    }
                }
            }
            report.healthy_objects += 1;
        }
        Ok(report)
    }

    pub async fn migrate_storage(&self) -> Result<crate::models::StorageMigrationReport, AppError> {
        let _guard = self
            .migration_lock
            .try_lock()
            .map_err(|_| AppError::Conflict("已有存储迁移任务正在运行".to_string()))?;
        self.reload_storage_settings().await?;
        let target_storage_id = self.blobs.default_storage_id().to_string();
        let objects = self.store.storage_objects().await?;
        let mut report = crate::models::StorageMigrationReport {
            generated_at: self.clock.now(),
            target_storage_id: target_storage_id.clone(),
            attempted_objects: 0,
            migrated_objects: 0,
            migrated_bytes: 0,
            skipped_objects: 0,
            failed_objects: 0,
            failures: Vec::new(),
        };
        for object in &objects {
            if object.storage_id == target_storage_id {
                report.skipped_objects += 1;
                continue;
            }
            report.attempted_objects += 1;
            match self
                .migrate_storage_object(object, &target_storage_id)
                .await
            {
                Ok(true) => {
                    report.migrated_objects += 1;
                    report.migrated_bytes += object.size_bytes;
                }
                Ok(false) => {
                    report.failed_objects += 1;
                    push_issue(
                        &mut report.failures,
                        crate::models::StorageIssue {
                            kind: "locator_changed".to_string(),
                            object_kind: Some(object.kind),
                            object_id: Some(object.id.clone()),
                            storage_id: Some(object.storage_id.clone()),
                            storage_key: Some(object.storage_key.clone()),
                            message: "对象定位在迁移期间发生变化，未切换引用".to_string(),
                        },
                    );
                }
                Err(error) => {
                    report.failed_objects += 1;
                    push_issue(
                        &mut report.failures,
                        crate::models::StorageIssue {
                            kind: "migration_failed".to_string(),
                            object_kind: Some(object.kind),
                            object_id: Some(object.id.clone()),
                            storage_id: Some(object.storage_id.clone()),
                            storage_key: Some(object.storage_key.clone()),
                            message: error.to_string(),
                        },
                    );
                }
            }
        }
        Ok(report)
    }

    pub async fn start_storage_migration(
        &self,
    ) -> Result<crate::models::StorageMigrationJob, AppError> {
        self.reload_storage_settings().await?;
        let target = self.blobs.default_storage_id().to_string();
        self.store
            .create_storage_migration(&target, self.clock.now())
            .await
    }

    pub async fn latest_storage_migration(
        &self,
    ) -> Result<Option<crate::models::StorageMigrationJob>, AppError> {
        self.store.latest_storage_migration().await
    }

    pub async fn cancel_storage_migration(
        &self,
        job_id: &str,
    ) -> Result<crate::models::StorageMigrationJob, AppError> {
        self.store
            .cancel_storage_migration(job_id, self.clock.now())
            .await
    }

    pub async fn retry_storage_migration(
        &self,
        job_id: &str,
    ) -> Result<crate::models::StorageMigrationJob, AppError> {
        self.reload_storage_settings().await?;
        let target = self.blobs.default_storage_id().to_string();
        self.store
            .retry_storage_migration(job_id, &target, self.clock.now())
            .await
    }

    pub async fn process_next_storage_migration(&self) -> Result<bool, AppError> {
        let Ok(_guard) = self.migration_lock.try_lock() else {
            return Ok(false);
        };
        self.reload_storage_settings().await?;
        let Some(job) = self.store.claim_storage_migration(self.clock.now()).await? else {
            return Ok(false);
        };
        let target_storage_id = job.target_storage_id.clone();
        loop {
            if self
                .store
                .storage_migration_cancel_requested(&job.id)
                .await?
            {
                self.store
                    .finish_storage_migration(
                        &job.id,
                        "cancelled",
                        Some("迁移已由用户取消"),
                        self.clock.now(),
                    )
                    .await?;
                return Ok(true);
            }
            let Some(item) = self.store.next_storage_migration_item(&job.id).await? else {
                break;
            };
            let current = self
                .store
                .storage_object(item.object_kind, &item.object_id)
                .await?;
            let outcome = match current {
                None => Err(AppError::NotFound("迁移对象已不存在".to_string())),
                Some(current) if current.storage_id == target_storage_id => {
                    if item.storage_id == target_storage_id
                        && item.storage_key == current.storage_key
                    {
                        Ok("skipped")
                    } else {
                        Ok("migrated")
                    }
                }
                Some(current)
                    if current.storage_id != item.storage_id
                        || current.storage_key != item.storage_key =>
                {
                    Err(AppError::Conflict(
                        "对象定位在迁移期间发生变化，未切换引用".to_string(),
                    ))
                }
                Some(current) => match self
                    .migrate_storage_object(&current, &target_storage_id)
                    .await
                {
                    Ok(true) => Ok("migrated"),
                    Ok(false) => Err(AppError::Conflict(
                        "对象定位在迁移期间发生变化，未切换引用".to_string(),
                    )),
                    Err(error) => Err(error),
                },
            };
            let now = self.clock.now();
            match outcome {
                Ok(state) => {
                    self.store
                        .finish_storage_migration_item(
                            &job.id,
                            &item,
                            state,
                            None,
                            if state == "migrated" {
                                item.size_bytes
                            } else {
                                0
                            },
                            now,
                        )
                        .await?;
                }
                Err(error) => {
                    self.store
                        .finish_storage_migration_item(
                            &job.id,
                            &item,
                            "failed",
                            Some(&error.to_string()),
                            0,
                            now,
                        )
                        .await?;
                }
            }
        }
        let latest = self.store.latest_storage_migration().await?;
        let failed = latest
            .as_ref()
            .filter(|current| current.id == job.id)
            .is_some_and(|current| current.failed_objects > 0);
        self.store
            .finish_storage_migration(
                &job.id,
                if failed { "failed" } else { "completed" },
                failed.then_some("部分对象迁移失败，可重试失败项"),
                self.clock.now(),
            )
            .await?;
        Ok(true)
    }

    async fn migrate_storage_object(
        &self,
        object: &crate::models::StorageObjectRecord,
        target_storage_id: &str,
    ) -> Result<bool, AppError> {
        let source = object.locator();
        let target_key = migrated_object_key(object);
        let target = BlobLocator::new(target_storage_id, target_key);
        let workspace = tempfile::tempdir()
            .map_err(|error| AppError::Internal(format!("创建迁移临时目录失败: {error}")))?;
        let source_path = workspace.path().join("source.bin");
        self.blobs.copy_to_path(&source, &source_path).await?;
        let (source_size, source_checksum) = checksum_file(&source_path).await?;
        if source_size != u64::try_from(object.size_bytes).unwrap_or(u64::MAX) {
            return Err(AppError::Conflict(
                "源对象大小与数据库记录不一致".to_string(),
            ));
        }
        if let Some(expected) = object.checksum_sha256.as_deref()
            && expected != source_checksum
        {
            return Err(AppError::Conflict(
                "源对象校验值与数据库记录不一致".to_string(),
            ));
        }
        let stored = self.blobs.put_file(&target, &source_path).await?;
        if stored.size_bytes != object.size_bytes || stored.checksum_sha256 != source_checksum {
            let _ = self.blobs.delete(&target).await;
            return Err(AppError::Internal(
                "目标对象校验失败，已撤销本次副本".to_string(),
            ));
        }
        let switched = self
            .store
            .switch_storage_object(object, &target, self.clock.now())
            .await?;
        if !switched {
            let current = self.store.storage_object(object.kind, &object.id).await?;
            if current
                .as_ref()
                .is_some_and(|current| current.locator() == target)
            {
                return Ok(true);
            }
            if let Err(error) = self.blobs.delete(&target).await {
                tracing::warn!(
                    %error,
                    storage_id = %target.storage_id,
                    storage_key = %target.key,
                    "清理未切换引用的迁移副本失败"
                );
            }
        }
        Ok(switched)
    }

    pub async fn rebuild_media_derivatives(
        &self,
    ) -> Result<crate::models::MediaRebuildReport, AppError> {
        self.store.rebuild_media_derivatives(self.clock.now()).await
    }

    pub async fn backup_status(&self) -> Result<crate::models::BackupStatusView, AppError> {
        let settings = self.store.backup_settings().await?;
        let mut scan_error = None;
        let mut backups = match self.backup_target(&settings).await {
            Ok(target) => match self.scan_backups(&target).await {
                Ok(backups) => backups,
                Err(error) => {
                    scan_error = Some(error.to_string());
                    Vec::new()
                }
            },
            Err(error) => {
                scan_error = Some(error.to_string());
                Vec::new()
            }
        };
        backups.sort_by_key(|backup| Reverse(backup.created_at));
        Ok(crate::models::BackupStatusView {
            settings: settings.view(),
            directory: backup_location(&settings, &self.backup_directory),
            default_directory: self.backup_directory.to_string_lossy().to_string(),
            runtime: self.store.backup_runtime_state().await?,
            scan_error,
            backups,
        })
    }

    pub async fn update_backup_settings(
        &self,
        mut settings: crate::models::BackupSettings,
    ) -> Result<crate::models::BackupStatusView, AppError> {
        let _guard = self
            .backup_lock
            .try_lock()
            .map_err(|_| AppError::Conflict("备份任务运行期间不能修改备份设置".to_string()))?;
        if !(1..=168).contains(&settings.interval_hours) {
            return Err(AppError::BadRequest(
                "自动备份间隔必须在 1 到 168 小时之间".to_string(),
            ));
        }
        if !(1..=30).contains(&settings.retention_count) {
            return Err(AppError::BadRequest(
                "备份保留份数必须在 1 到 30 之间".to_string(),
            ));
        }
        match settings.destination {
            crate::models::BackupDestination::Local => {
                settings.s3 = self.store.backup_settings().await?.s3;
                settings.local_directory = settings.local_directory.and_then(|directory| {
                    let directory = directory.trim().to_string();
                    (!directory.is_empty()).then_some(directory)
                });
                if settings.local_directory.as_ref().is_some_and(|directory| {
                    directory.chars().count() > 1024 || directory.chars().any(char::is_control)
                }) {
                    return Err(AppError::BadRequest("本地备份目录格式无效".to_string()));
                }
            }
            crate::models::BackupDestination::S3 => {
                let remote = settings.s3.as_mut().ok_or_else(|| {
                    AppError::BadRequest("选择远程备份时必须填写 S3 配置".to_string())
                })?;
                remote.endpoint = remote.endpoint.trim().to_string();
                remote.region = remote.region.trim().to_string();
                remote.bucket = remote.bucket.trim().to_string();
                remote.prefix = remote.prefix.trim().trim_matches('/').to_string();
                remote.access_key = remote.access_key.trim().to_string();
                if remote.endpoint.is_empty()
                    || remote.bucket.is_empty()
                    || remote.access_key.is_empty()
                {
                    return Err(AppError::BadRequest(
                        "远程备份的 Endpoint、Bucket 和 Access Key 不能为空".to_string(),
                    ));
                }
                if remote.secret_key.trim().is_empty() {
                    let previous = self.store.backup_settings().await?.s3;
                    if let Some(previous) = previous.filter(|previous| {
                        previous.endpoint == remote.endpoint
                            && previous.bucket == remote.bucket
                            && previous.access_key == remote.access_key
                    }) {
                        remote.secret_key = previous.secret_key;
                    } else {
                        return Err(AppError::BadRequest(
                            "远程备份的 Secret Key 不能为空".to_string(),
                        ));
                    }
                }
            }
        }
        let _ = self.backup_target(&settings).await?;
        self.store
            .save_backup_settings(&settings, self.clock.now())
            .await?;
        self.backup_status().await
    }

    async fn backup_target(
        &self,
        settings: &crate::models::BackupSettings,
    ) -> Result<BackupTarget, AppError> {
        match settings.destination {
            crate::models::BackupDestination::Local => {
                let directory = settings
                    .local_directory
                    .as_deref()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| self.backup_directory.clone());
                if directory.as_os_str().is_empty() {
                    return Err(AppError::BadRequest("本地备份目录不能为空".to_string()));
                }
                Ok(BackupTarget::Local(directory))
            }
            crate::models::BackupDestination::S3 => {
                let remote = settings
                    .s3
                    .as_ref()
                    .ok_or_else(|| AppError::BadRequest("尚未配置远程备份存储".to_string()))?;
                let factory = self
                    .backup_storage_factory
                    .as_ref()
                    .ok_or_else(|| AppError::Internal("当前实例未启用远程备份存储".to_string()))?;
                Ok(BackupTarget::Remote(factory.create(remote).await?))
            }
        }
    }

    pub async fn create_backup(&self) -> Result<crate::models::BackupSummary, AppError> {
        let _guard = self
            .backup_lock
            .try_lock()
            .map_err(|_| AppError::Conflict("已有备份任务正在运行".to_string()))?;
        self.create_backup_inner().await
    }

    pub async fn run_due_backup(&self) -> Result<bool, AppError> {
        let Ok(_guard) = self.backup_lock.try_lock() else {
            return Ok(false);
        };
        let settings = self.store.backup_settings().await?;
        if !settings.enabled {
            return Ok(false);
        }
        let now = self.clock.now();
        let state = self.store.backup_runtime_state().await?;
        if state.last_attempt_at.is_some_and(|last| {
            now < last + chrono::Duration::hours(i64::from(settings.interval_hours))
        }) {
            return Ok(false);
        }
        self.create_backup_inner().await?;
        Ok(true)
    }

    async fn create_backup_inner(&self) -> Result<crate::models::BackupSummary, AppError> {
        let now = self.clock.now();
        let mut state = self.store.backup_runtime_state().await?;
        state.last_attempt_at = Some(now);
        state.last_error = None;
        self.store.save_backup_runtime_state(&state, now).await?;
        match self.write_backup(now).await {
            Ok((summary, manifest)) => {
                state.last_success_at = Some(now);
                self.store.save_backup_runtime_state(&state, now).await?;
                self.prune_backups(&manifest.id).await?;
                Ok(summary)
            }
            Err(error) => {
                state.last_error = Some(error.to_string());
                let _ = self
                    .store
                    .save_backup_runtime_state(&state, self.clock.now())
                    .await;
                Err(error)
            }
        }
    }

    async fn write_backup(
        &self,
        now: DateTime<Utc>,
    ) -> Result<(crate::models::BackupSummary, crate::models::BackupManifest), AppError> {
        let settings = self.store.backup_settings().await?;
        let target = self.backup_target(&settings).await?;
        let working_directory = match &target {
            BackupTarget::Local(directory) => directory.clone(),
            BackupTarget::Remote(_) => self.backup_directory.clone(),
        };
        tokio::fs::create_dir_all(&working_directory)
            .await
            .map_err(|error| AppError::Internal(format!("创建备份目录失败: {error}")))?;

        let uuid = Uuid::now_v7().simple().to_string();
        let id = format!(
            "{}-{}",
            now.format("%Y%m%dT%H%M%SZ"),
            &uuid[uuid.len() - 8..]
        );
        let staging = working_directory.join(format!(".staging-{id}"));
        let final_directory = working_directory.join(&id);
        if matches!(&target, BackupTarget::Local(_)) && final_directory.exists() {
            return Err(AppError::Conflict("备份目录已存在".to_string()));
        }
        if let Err(error) = tokio::fs::create_dir_all(&staging).await {
            return Err(AppError::Internal(format!("创建备份暂存目录失败: {error}")));
        }
        restrict_backup_permissions(&staging, true).await?;
        let result = async {
            let pin_expiry = now + chrono::Duration::hours(24);
            let protected: Vec<_> = self
                .store
                .storage_objects()
                .await?
                .into_iter()
                .filter(|object| object.kind != crate::models::StorageObjectKind::Derivative)
                .collect();
            self.store
                .pin_backup_objects(&id, &protected, pin_expiry, now)
                .await?;
            let database_path = staging.join("rdrive.db");
            let snapshot = self
                .store
                .backup_database(database_path.clone(), now)
                .await?;
            let (database_size, database_checksum) = checksum_file(&database_path).await?;
            let mut objects = Vec::with_capacity(snapshot.objects.len());
            self.store
                .pin_backup_objects(&id, &snapshot.objects, pin_expiry, now)
                .await?;
            let mut object_bytes = 0_i64;
            for (index, object) in snapshot.objects.into_iter().enumerate() {
                if index > 0 && index % 32 == 0 {
                    self.store
                        .refresh_backup_pins(&id, self.clock.now() + chrono::Duration::hours(24))
                        .await?;
                }
                let filename = format!(
                    "objects/{}/{}.blob",
                    object.kind.as_str(),
                    safe_file_stem(&object.id)
                );
                let destination = safe_join(&staging, &filename)?;
                self.blobs
                    .copy_to_path(&object.locator(), &destination)
                    .await?;
                restrict_backup_permissions(&destination, false).await?;
                let (actual_size, actual_checksum) = checksum_file(&destination).await?;
                if actual_size != u64::try_from(object.size_bytes).unwrap_or(u64::MAX) {
                    return Err(AppError::Conflict(format!(
                        "备份对象 {} 大小不一致",
                        object.id
                    )));
                }
                if let Some(expected) = object.checksum_sha256.as_deref()
                    && expected != actual_checksum
                {
                    return Err(AppError::Conflict(format!(
                        "备份对象 {} 校验值不一致",
                        object.id
                    )));
                }
                object_bytes += object.size_bytes;
                objects.push(crate::models::BackupObjectManifest {
                    kind: object.kind,
                    id: object.id,
                    storage_id: object.storage_id,
                    storage_key: object.storage_key,
                    size_bytes: object.size_bytes,
                    checksum_sha256: Some(actual_checksum),
                    backup_path: filename,
                    verified: true,
                });
            }
            let manifest = crate::models::BackupManifest {
                format_version: BACKUP_FORMAT_VERSION,
                id: id.clone(),
                created_at: now,
                schema_version: snapshot.schema_version,
                instance_id: snapshot.instance_id,
                database: crate::models::BackupDatabaseFile {
                    path: "rdrive.db".to_string(),
                    size_bytes: i64::try_from(database_size)
                        .map_err(|_| AppError::Internal("数据库备份过大".to_string()))?,
                    checksum_sha256: database_checksum,
                },
                object_count: objects.len() as i64,
                object_bytes,
                objects,
                excluded_rebuildable_objects: snapshot.excluded_rebuildable_objects,
                excluded_rebuildable_bytes: snapshot.excluded_rebuildable_bytes,
            };
            let manifest_bytes = serde_json::to_vec_pretty(&manifest)
                .map_err(|error| AppError::Internal(format!("写入备份清单失败: {error}")))?;
            let manifest_path = staging.join("manifest.json");
            tokio::fs::write(&manifest_path, manifest_bytes)
                .await
                .map_err(|error| AppError::Internal(format!("写入备份清单失败: {error}")))?;
            restrict_backup_permissions(&manifest_path, false).await?;
            if let Ok(file) = tokio::fs::File::open(&manifest_path).await {
                let _ = file.sync_all().await;
            }
            match &target {
                BackupTarget::Local(_) => {
                    tokio::fs::rename(&staging, &final_directory)
                        .await
                        .map_err(|error| {
                            AppError::Internal(format!("提交备份目录失败: {error}"))
                        })?;
                }
                BackupTarget::Remote(storage) => {
                    let database_destination = staging.join(&manifest.database.path);
                    storage
                        .put_file(
                            &format!("{id}/{}", manifest.database.path),
                            &database_destination,
                        )
                        .await?;
                    for object in &manifest.objects {
                        let source = safe_join(&staging, &object.backup_path)?;
                        storage
                            .put_file(&format!("{id}/{}", object.backup_path), &source)
                            .await?;
                    }
                    storage
                        .put_file(&format!("{id}/manifest.json"), &manifest_path)
                        .await?;
                    tokio::fs::remove_dir_all(&staging).await.map_err(|error| {
                        AppError::Internal(format!("清理远程备份暂存目录失败: {error}"))
                    })?;
                }
            }
            Ok((crate::models::BackupSummary::from(&manifest), manifest))
        }
        .await;
        if let Err(error) = self.store.release_backup_pins(&id).await {
            tracing::warn!(%error, backup_id = %id, "释放备份对象保留锁失败");
        }
        if result.is_err() {
            let _ = tokio::fs::remove_dir_all(&staging).await;
        }
        result
    }

    async fn scan_backups(
        &self,
        target: &BackupTarget,
    ) -> Result<Vec<crate::models::BackupSummary>, AppError> {
        let mut backups = Vec::new();
        let directory = match target {
            BackupTarget::Local(directory) => directory,
            BackupTarget::Remote(storage) => {
                let files = storage.list("").await?;
                let mut ids = std::collections::BTreeSet::new();
                for file in files {
                    if let Some((id, remainder)) = file.key.split_once('/')
                        && remainder == "manifest.json"
                        && validate_backup_id(id).is_ok()
                    {
                        ids.insert(id.to_string());
                    }
                }
                for id in ids {
                    if let Ok(manifest) = read_remote_backup_manifest(storage, &id).await
                        && manifest.id == id
                    {
                        backups.push(crate::models::BackupSummary::from(&manifest));
                    }
                }
                return Ok(backups);
            }
        };
        let mut entries = match tokio::fs::read_dir(directory).await {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(backups),
            Err(error) => {
                return Err(AppError::Internal(format!("读取备份目录失败: {error}")));
            }
        };
        while let Some(entry) = entries
            .next_entry()
            .await
            .map_err(|error| AppError::Internal(format!("读取备份目录失败: {error}")))?
        {
            if !entry
                .file_type()
                .await
                .map_err(|error| AppError::Internal(format!("读取备份条目失败: {error}")))?
                .is_dir()
            {
                continue;
            }
            if let Ok(manifest) = read_backup_manifest(&entry.path()).await
                && validate_backup_id(&manifest.id).is_ok()
                && entry.file_name() == manifest.id.as_str()
            {
                backups.push(crate::models::BackupSummary::from(&manifest));
            }
        }
        Ok(backups)
    }

    async fn prune_backups(&self, newest_id: &str) -> Result<(), AppError> {
        let settings = self.store.backup_settings().await?;
        let target = self.backup_target(&settings).await?;
        let mut backups = self.scan_backups(&target).await?;
        backups.sort_by(|left, right| {
            right
                .created_at
                .cmp(&left.created_at)
                .then_with(|| (right.id == newest_id).cmp(&(left.id == newest_id)))
                .then_with(|| right.id.cmp(&left.id))
        });
        let keep = settings.retention_count as usize;
        if backups.len() <= keep {
            return Ok(());
        }
        for backup in backups.into_iter().skip(keep) {
            if backup.id == newest_id {
                continue;
            }
            match &target {
                BackupTarget::Local(directory) => {
                    let path = safe_join(directory, &backup.id)?;
                    if path.is_dir()
                        && let Err(error) = tokio::fs::remove_dir_all(&path).await
                    {
                        tracing::warn!(%error, backup_id = %backup.id, "清理超出保留策略的备份失败");
                    }
                }
                BackupTarget::Remote(storage) => {
                    if let Err(error) = storage.delete_prefix(&format!("{}/", backup.id)).await {
                        tracing::warn!(%error, backup_id = %backup.id, "清理远程存量备份失败");
                    }
                }
            }
        }
        Ok(())
    }

    pub async fn verify_backup(
        &self,
        id: &str,
    ) -> Result<crate::models::BackupVerification, AppError> {
        validate_backup_id(id)?;
        let settings = self.store.backup_settings().await?;
        let target = self.backup_target(&settings).await?;
        match target {
            BackupTarget::Local(directory) => {
                let directory = safe_join(&directory, id)?;
                self.verify_backup_directory(id, &directory).await
            }
            BackupTarget::Remote(storage) => {
                let temporary = tempfile::tempdir().map_err(|error| {
                    AppError::Internal(format!("创建远程备份校验目录失败: {error}"))
                })?;
                download_remote_bundle(&storage, id, temporary.path()).await?;
                self.verify_backup_directory(id, temporary.path()).await
            }
        }
    }

    async fn verify_backup_directory(
        &self,
        id: &str,
        directory: &Path,
    ) -> Result<crate::models::BackupVerification, AppError> {
        let manifest = read_backup_manifest(directory).await?;
        if manifest.id != id || manifest.format_version != BACKUP_FORMAT_VERSION {
            return Err(AppError::BadRequest("备份清单与目录不匹配".to_string()));
        }

        let mut database_ok = true;
        let mut objects_ok = true;
        let mut missing_objects = 0_i64;
        let mut checksum_mismatches = 0_i64;
        let mut messages = Vec::new();
        let database_path = safe_join(directory, &manifest.database.path)?;
        match checksum_file(&database_path).await {
            Ok((size, checksum))
                if size == u64::try_from(manifest.database.size_bytes).unwrap_or(u64::MAX)
                    && checksum == manifest.database.checksum_sha256 => {}
            Ok(_) => {
                database_ok = false;
                messages.push("数据库备份大小或校验值不一致".to_string());
            }
            Err(error) => {
                database_ok = false;
                messages.push(format!("数据库备份不可读：{error}"));
            }
        }
        if database_ok
            && let Err(error) = self
                .store
                .verify_database_backup(database_path.clone())
                .await
        {
            database_ok = false;
            messages.push(format!("数据库结构与完整性校验失败：{error}"));
        }

        for object in &manifest.objects {
            let path = match safe_join(directory, &object.backup_path) {
                Ok(path) => path,
                Err(error) => {
                    objects_ok = false;
                    checksum_mismatches += 1;
                    messages.push(error.to_string());
                    continue;
                }
            };
            match checksum_file(&path).await {
                Ok((size, checksum))
                    if size == u64::try_from(object.size_bytes).unwrap_or(u64::MAX)
                        && object
                            .checksum_sha256
                            .as_deref()
                            .is_none_or(|expected| expected == checksum) => {}
                Ok(_) => {
                    objects_ok = false;
                    checksum_mismatches += 1;
                    messages.push(format!("对象 {} 大小或校验值不一致", object.id));
                }
                Err(error) => {
                    objects_ok = false;
                    missing_objects += 1;
                    messages.push(format!("对象 {} 不可读：{error}", object.id));
                }
            }
        }
        let valid = database_ok && objects_ok;
        Ok(crate::models::BackupVerification {
            id: id.to_string(),
            valid,
            database_ok,
            objects_ok,
            checked_objects: manifest.objects.len() as i64,
            missing_objects,
            checksum_mismatches,
            message: (!messages.is_empty()).then(|| messages.join("；")),
        })
    }

    async fn object_checksum(&self, locator: &BlobLocator, size: u64) -> Result<String, AppError> {
        let mut reader = self.blobs.open(locator, 0, size).await?;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0_u8; 256 * 1024];
        loop {
            let count = reader
                .read(&mut buffer)
                .await
                .map_err(|error| AppError::Internal(format!("读取存储对象校验流失败: {error}")))?;
            if count == 0 {
                break;
            }
            hasher.update(&buffer[..count]);
        }
        Ok(hex::encode(hasher.finalize()))
    }
}

fn backup_location(settings: &crate::models::BackupSettings, default_directory: &Path) -> String {
    match settings.destination {
        crate::models::BackupDestination::Local => settings
            .local_directory
            .as_deref()
            .map(PathBuf::from)
            .unwrap_or_else(|| default_directory.to_path_buf())
            .to_string_lossy()
            .to_string(),
        crate::models::BackupDestination::S3 => {
            let bucket = settings
                .s3
                .as_ref()
                .map(|remote| remote.bucket.as_str())
                .unwrap_or("");
            let prefix = settings
                .s3
                .as_ref()
                .map(|remote| remote.prefix.trim_matches('/'))
                .unwrap_or("");
            if prefix.is_empty() {
                format!("s3://{bucket}")
            } else {
                format!("s3://{bucket}/{prefix}")
            }
        }
    }
}

async fn read_remote_backup_manifest(
    storage: &Arc<dyn crate::BackupStorage>,
    id: &str,
) -> Result<crate::models::BackupManifest, AppError> {
    let temporary = tempfile::tempdir()
        .map_err(|error| AppError::Internal(format!("创建远程清单暂存目录失败: {error}")))?;
    let path = temporary.path().join("manifest.json");
    storage
        .copy_to_path(&format!("{id}/manifest.json"), &path)
        .await?;
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|error| AppError::Internal(format!("读取远程备份清单失败: {error}")))?;
    serde_json::from_slice(&bytes)
        .map_err(|error| AppError::BadRequest(format!("远程备份清单格式无效: {error}")))
}

async fn download_remote_bundle(
    storage: &Arc<dyn crate::BackupStorage>,
    id: &str,
    destination: &Path,
) -> Result<(), AppError> {
    validate_backup_id(id)?;
    let manifest = read_remote_backup_manifest(storage, id).await?;
    if manifest.id != id || manifest.format_version != BACKUP_FORMAT_VERSION {
        return Err(AppError::BadRequest("远程备份清单与标识不匹配".to_string()));
    }
    tokio::fs::create_dir_all(destination)
        .await
        .map_err(|error| AppError::Internal(format!("创建远程备份下载目录失败: {error}")))?;
    let manifest_path = safe_join(destination, "manifest.json")?;
    storage
        .copy_to_path(&format!("{id}/manifest.json"), &manifest_path)
        .await?;
    let database_path = safe_join(destination, &manifest.database.path)?;
    if let Some(parent) = database_path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|error| AppError::Internal(format!("创建数据库下载目录失败: {error}")))?;
    }
    storage
        .copy_to_path(&format!("{id}/{}", manifest.database.path), &database_path)
        .await?;
    for object in &manifest.objects {
        let path = safe_join(destination, &object.backup_path)?;
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|error| AppError::Internal(format!("创建对象下载目录失败: {error}")))?;
        }
        storage
            .copy_to_path(&format!("{id}/{}", object.backup_path), &path)
            .await?;
    }
    Ok(())
}

async fn checksum_file(path: &Path) -> Result<(u64, String), AppError> {
    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|error| AppError::NotFound(format!("备份文件不可读: {error}")))?;
    let mut hasher = Sha256::new();
    let mut total = 0_u64;
    let mut buffer = vec![0_u8; 256 * 1024];
    loop {
        let count = file
            .read(&mut buffer)
            .await
            .map_err(|error| AppError::Internal(format!("读取备份文件失败: {error}")))?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
        total += count as u64;
    }
    Ok((total, hex::encode(hasher.finalize())))
}

async fn read_backup_manifest(directory: &Path) -> Result<crate::models::BackupManifest, AppError> {
    let path = safe_join(directory, "manifest.json")?;
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|error| AppError::NotFound(format!("读取备份清单失败: {error}")))?;
    serde_json::from_slice(&bytes)
        .map_err(|error| AppError::BadRequest(format!("备份清单格式无效: {error}")))
}

fn migrated_object_key(object: &crate::models::StorageObjectRecord) -> String {
    format!(
        "migrated/{}/{}.bin",
        object.kind.as_str(),
        safe_file_stem(&object.id)
    )
}

fn safe_file_stem(value: &str) -> String {
    if !value.is_empty()
        && value.len() <= 128
        && value
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
    {
        value.to_string()
    } else {
        hex::encode(Sha256::digest(value.as_bytes()))[..32].to_string()
    }
}

fn validate_backup_id(id: &str) -> Result<(), AppError> {
    if id.is_empty()
        || id.len() > 80
        || !id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
    {
        return Err(AppError::BadRequest("备份标识无效".to_string()));
    }
    Ok(())
}

fn safe_join(root: &Path, relative: &str) -> Result<PathBuf, AppError> {
    let relative = Path::new(relative);
    if relative.is_absolute()
        || relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(AppError::BadRequest("备份清单包含非法路径".to_string()));
    }
    Ok(root.join(relative))
}

fn push_issue(issues: &mut Vec<crate::models::StorageIssue>, issue: crate::models::StorageIssue) {
    if issues.len() < MAX_REPORTED_ISSUES {
        issues.push(issue);
    }
}

async fn restrict_backup_permissions(path: &Path, directory: bool) -> Result<(), AppError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tokio::fs::set_permissions(
            path,
            std::fs::Permissions::from_mode(if directory { 0o700 } else { 0o600 }),
        )
        .await
        .map_err(|error| AppError::Internal(format!("设置备份权限失败: {error}")))?;
    }
    #[cfg(not(unix))]
    let _ = (path, directory);
    Ok(())
}
