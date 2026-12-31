use std::sync::Arc;

use bytes::Bytes;
use futures_util::stream;
use rdrive_application::{
    AppConfig, AuthResult, BackupDestination, BackupRemoteSettings, BackupSettings, BackupStorage,
    BackupStorageFactory, BackupStoredFile, ChunkStream, DriveService, InitializeOwner, NewUpload,
    StorageObjectKind,
};
use rdrive_domain::{AppError, NodeSpace, UploadConflictPolicy};
use rdrive_infra::{
    Argon2PasswordHasher, LocalBlobStore, LocalMediaProcessor, SqliteStore, restore_bundle,
    verify_bundle,
};
use tokio::io::AsyncReadExt;

async fn service_at(
    directory: &std::path::Path,
) -> (Arc<DriveService>, Arc<SqliteStore>, AuthResult) {
    let store = Arc::new(
        SqliteStore::connect(directory.join("rdrive.db"))
            .await
            .unwrap(),
    );
    let blobs = Arc::new(
        LocalBlobStore::new(directory.join("objects"))
            .await
            .unwrap(),
    );
    let service = Arc::new(DriveService::new(
        store.clone(),
        blobs,
        Arc::new(Argon2PasswordHasher),
        Arc::new(rdrive_infra::SystemClock),
        Arc::new(LocalMediaProcessor::new()),
        AppConfig {
            backup_directory: directory.join("backups"),
            ..AppConfig::default()
        },
    ));
    let auth = service
        .initialize_owner(InitializeOwner {
            username: "operations-owner".to_string(),
            password: "correct-horse".to_string(),
        })
        .await
        .unwrap();
    (service, store, auth)
}

struct MirrorBackupFactory {
    root: std::path::PathBuf,
}

struct MirrorBackupStorage {
    root: std::path::PathBuf,
}

#[async_trait::async_trait]
impl BackupStorageFactory for MirrorBackupFactory {
    async fn create(
        &self,
        _settings: &BackupRemoteSettings,
    ) -> Result<Arc<dyn BackupStorage>, AppError> {
        Ok(Arc::new(MirrorBackupStorage {
            root: self.root.clone(),
        }))
    }
}

fn collect_mirror_files(
    root: &std::path::Path,
    current: &std::path::Path,
    files: &mut Vec<BackupStoredFile>,
) {
    for entry in std::fs::read_dir(current).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.is_dir() {
            collect_mirror_files(root, &path, files);
        } else {
            files.push(BackupStoredFile {
                key: path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/"),
                size_bytes: entry.metadata().unwrap().len(),
            });
        }
    }
}

#[async_trait::async_trait]
impl BackupStorage for MirrorBackupStorage {
    async fn put_file(&self, key: &str, source: &std::path::Path) -> Result<(), AppError> {
        let target = self.root.join(key);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::copy(source, target).unwrap();
        Ok(())
    }

    async fn copy_to_path(&self, key: &str, target: &std::path::Path) -> Result<(), AppError> {
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::copy(self.root.join(key), target).unwrap();
        Ok(())
    }

    async fn delete_prefix(&self, prefix: &str) -> Result<(), AppError> {
        let mut files = Vec::new();
        if self.root.exists() {
            collect_mirror_files(&self.root, &self.root, &mut files);
        }
        for file in files {
            if file.key.starts_with(prefix) {
                std::fs::remove_file(self.root.join(file.key)).unwrap();
            }
        }
        Ok(())
    }

    async fn list(&self, prefix: &str) -> Result<Vec<BackupStoredFile>, AppError> {
        let mut files = Vec::new();
        if self.root.exists() {
            collect_mirror_files(&self.root, &self.root, &mut files);
        }
        files.retain(|file| file.key.starts_with(prefix));
        Ok(files)
    }
}

async fn service_at_with_factory(
    directory: &std::path::Path,
    factory: Arc<dyn BackupStorageFactory>,
) -> (Arc<DriveService>, Arc<SqliteStore>, AuthResult) {
    let store = Arc::new(
        SqliteStore::connect(directory.join("rdrive.db"))
            .await
            .unwrap(),
    );
    let blobs = Arc::new(
        LocalBlobStore::new(directory.join("objects"))
            .await
            .unwrap(),
    );
    let service = Arc::new(
        DriveService::new(
            store.clone(),
            blobs,
            Arc::new(Argon2PasswordHasher),
            Arc::new(rdrive_infra::SystemClock),
            Arc::new(LocalMediaProcessor::new()),
            AppConfig {
                backup_directory: directory.join("backups"),
                ..AppConfig::default()
            },
        )
        .with_backup_storage_factory(factory),
    );
    let auth = service
        .initialize_owner(InitializeOwner {
            username: "remote-backup-owner".to_string(),
            password: "correct-horse".to_string(),
        })
        .await
        .unwrap();
    (service, store, auth)
}

fn chunks(bytes: Vec<u8>) -> ChunkStream {
    Box::pin(stream::iter(vec![Ok(Bytes::from(bytes))]))
}

async fn upload(
    service: &DriveService,
    owner_id: &str,
    name: &str,
    content: &[u8],
) -> rdrive_domain::Node {
    let upload = service
        .initialize_upload(
            owner_id,
            NodeSpace::Default,
            NewUpload {
                parent_id: None,
                name: name.to_string(),
                size_bytes: content.len() as i64,
                mime_type: "text/plain".to_string(),
                chunk_size: None,
            },
        )
        .await
        .unwrap();
    service
        .stage_part(
            owner_id,
            NodeSpace::Default,
            &upload.id,
            1,
            chunks(content.to_vec()),
        )
        .await
        .unwrap();
    service
        .complete_upload(
            owner_id,
            NodeSpace::Default,
            &upload.id,
            UploadConflictPolicy::Strict,
        )
        .await
        .unwrap()
        .node
}

#[tokio::test]
async fn storage_usage_and_integrity_check_report_missing_objects() {
    let directory = tempfile::tempdir().unwrap();
    let (service, store, auth) = service_at(directory.path()).await;
    upload(&service, &auth.user.id, "usage.txt", b"usage content").await;

    let usage = service.storage_usage().await.unwrap();
    assert!(usage.total_bytes >= 13);
    assert!(usage.backends.iter().any(|backend| {
        backend.storage_id == "local"
            && backend
                .categories
                .iter()
                .any(|category| category.category == "current_content" && category.bytes >= 13)
    }));

    let report = service.check_storage(true).await.unwrap();
    assert_eq!(report.checked_objects, 1);
    assert_eq!(report.healthy_objects, 1);
    assert_eq!(report.missing_objects, 0);

    let storage_key: String = sqlx::query_scalar("SELECT storage_key FROM blobs LIMIT 1")
        .fetch_one(store.pool())
        .await
        .unwrap();
    std::fs::remove_file(directory.path().join("objects").join(storage_key)).unwrap();
    let report = service.check_storage(false).await.unwrap();
    assert_eq!(report.missing_objects, 1);
    assert_eq!(report.healthy_objects, 0);
    assert!(report.issues.iter().all(|issue| issue.kind == "missing"));

    let migration = service.migrate_storage().await.unwrap();
    assert_eq!(migration.target_storage_id, "local");
    assert_eq!(migration.migrated_objects, 0);
}

#[tokio::test]
async fn backup_bundle_verifies_restores_and_rebuilds_media_indexes() {
    let directory = tempfile::tempdir().unwrap();
    let (service, _store, auth) = service_at(directory.path()).await;
    let uploaded = upload(
        &service,
        &auth.user.id,
        "backup.txt",
        b"content stored in the backup",
    )
    .await;
    service
        .update_backup_settings(BackupSettings {
            enabled: false,
            interval_hours: 24,
            retention_count: 1,
            ..BackupSettings::default()
        })
        .await
        .unwrap();
    let first = service.create_backup().await.unwrap();
    let unrelated = directory.path().join("backups/unrelated");
    std::fs::create_dir(&unrelated).unwrap();
    let original = directory.path().join("backups").join(&first.id);
    std::fs::copy(
        original.join("manifest.json"),
        unrelated.join("manifest.json"),
    )
    .unwrap();
    assert_eq!(service.backup_status().await.unwrap().backups.len(), 1);
    let second = service.create_backup().await.unwrap();
    assert!(unrelated.join("manifest.json").exists());
    let remaining_pins: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM backup_object_pins")
        .fetch_one(_store.pool())
        .await
        .unwrap();
    assert_eq!(remaining_pins, 0);
    let status = service.backup_status().await.unwrap();
    assert_eq!(status.backups.len(), 1);
    assert_eq!(status.backups[0].id, second.id);
    assert_ne!(first.id, second.id);

    let verification = service.verify_backup(&second.id).await.unwrap();
    assert!(verification.valid);
    assert!(verification.database_ok);
    assert!(verification.objects_ok);
    assert_eq!(verification.missing_objects, 0);
    assert_eq!(verification.checksum_mismatches, 0);

    let bundle = directory.path().join("backups").join(&second.id);
    let bundle_report = verify_bundle(&bundle).await.unwrap();
    assert_eq!(bundle_report.object_count, 1);

    let restored_directory = directory.path().join("restored");
    restore_bundle(&bundle, &restored_directory).await.unwrap();
    {
        use sqlx::Connection;
        let mut connection = sqlx::SqliteConnection::connect(&format!(
            "sqlite://{}",
            restored_directory.join("rdrive.db").to_string_lossy()
        ))
        .await
        .unwrap();
        let version: String =
            sqlx::query_scalar("SELECT value FROM schema_meta WHERE key = 'schema_version'")
                .fetch_one(&mut connection)
                .await
                .unwrap();
        let old_settings: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM app_settings WHERE key IN ('backup_settings', 'backup_state')",
        )
        .fetch_one(&mut connection)
        .await
        .unwrap();
        assert_eq!(old_settings, 0);
        let queue_tables: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='storage_gc_queue'",
        )
        .fetch_one(&mut connection)
        .await
        .unwrap();
        assert_eq!(version, "25", "restored schema version");
        assert_eq!(queue_tables, 1, "restored GC queue");
    }
    let restored_store = SqliteStore::connect(restored_directory.join("rdrive.db"))
        .await
        .unwrap();
    let restored_blobs = LocalBlobStore::new(restored_directory.join("objects"))
        .await
        .unwrap();
    let restored_service = DriveService::new(
        Arc::new(restored_store),
        Arc::new(restored_blobs),
        Arc::new(Argon2PasswordHasher),
        Arc::new(rdrive_infra::SystemClock),
        Arc::new(LocalMediaProcessor::new()),
        AppConfig {
            backup_directory: restored_directory.join("backups"),
            ..AppConfig::default()
        },
    );
    let nodes = restored_service
        .list_nodes(&auth.user.id, NodeSpace::Default, None, None, None)
        .await
        .unwrap();
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].id, uploaded.id);
    let opened = restored_service
        .open_file(&auth.user.id, NodeSpace::Default, &nodes[0].id, None)
        .await
        .unwrap();
    let mut content = Vec::new();
    let mut reader = opened.reader;
    reader.read_to_end(&mut content).await.unwrap();
    assert_eq!(content, b"content stored in the backup");

    let manifest: rdrive_application::BackupManifest =
        serde_json::from_slice(&std::fs::read(bundle.join("manifest.json")).unwrap()).unwrap();
    assert!(
        manifest
            .objects
            .iter()
            .all(|object| object.kind != StorageObjectKind::Derivative)
    );
    let corrupted = bundle.join(&manifest.objects[0].backup_path);
    let mut bytes = std::fs::read(&corrupted).unwrap();
    bytes[0] ^= 0xff;
    std::fs::write(&corrupted, bytes).unwrap();
    let verification = service.verify_backup(&second.id).await.unwrap();
    assert!(!verification.valid);
    assert!(!verification.objects_ok);
    assert!(verification.checksum_mismatches >= 1);
}

#[tokio::test]
async fn scheduled_backup_is_idempotent_within_its_interval() {
    let directory = tempfile::tempdir().unwrap();
    let (service, _store, _auth) = service_at(directory.path()).await;
    service
        .update_backup_settings(BackupSettings {
            enabled: true,
            interval_hours: 1,
            retention_count: 2,
            ..BackupSettings::default()
        })
        .await
        .unwrap();
    assert!(service.run_due_backup().await.unwrap());
    assert!(!service.run_due_backup().await.unwrap());
    assert_eq!(service.backup_status().await.unwrap().backups.len(), 1);
}

#[tokio::test]
async fn remote_backup_uses_selected_s3_destination_and_verifies() {
    let directory = tempfile::tempdir().unwrap();
    let remote = directory.path().join("remote-backups");
    let (service, _store, auth) = service_at_with_factory(
        directory.path(),
        Arc::new(MirrorBackupFactory {
            root: remote.join("rdrive-backups"),
        }),
    )
    .await;

    upload(&service, &auth.user.id, "remote.txt", b"remote backup").await;

    let status = service
        .update_backup_settings(BackupSettings {
            enabled: false,
            interval_hours: 24,
            retention_count: 2,
            destination: BackupDestination::S3,
            local_directory: None,
            s3: Some(BackupRemoteSettings {
                endpoint: "https://example.invalid".to_string(),
                region: "us-east-1".to_string(),
                bucket: "backup-bucket".to_string(),
                prefix: "rdrive-backups".to_string(),
                access_key: "access".to_string(),
                secret_key: "secret".to_string(),
            }),
        })
        .await
        .unwrap();

    assert_eq!(status.settings.destination, BackupDestination::S3);
    assert_eq!(status.directory, "s3://backup-bucket/rdrive-backups");
    assert!(status.settings.s3.as_ref().unwrap().secret_key_configured);
    let local = service
        .update_backup_settings(BackupSettings::default())
        .await
        .unwrap();
    assert!(local.settings.s3.unwrap().secret_key_configured);
    service
        .update_backup_settings(BackupSettings {
            destination: BackupDestination::S3,
            s3: Some(BackupRemoteSettings {
                endpoint: status.settings.s3.as_ref().unwrap().endpoint.clone(),
                region: "us-east-1".into(),
                bucket: "backup-bucket".into(),
                prefix: "rdrive-backups".into(),
                access_key: status.settings.s3.unwrap().access_key,
                secret_key: String::new(),
            }),
            ..BackupSettings::default()
        })
        .await
        .unwrap();

    let backup = service.create_backup().await.unwrap();
    let remote_bundle = remote.join("rdrive-backups").join(&backup.id);
    assert!(remote_bundle.join("manifest.json").is_file());
    assert!(remote_bundle.join("rdrive.db").is_file());
    assert!(remote_bundle.join("objects").is_dir());

    let listed = service.backup_status().await.unwrap();
    assert!(listed.backups.iter().any(|item| item.id == backup.id));

    let verification = service.verify_backup(&backup.id).await.unwrap();
    assert!(verification.valid);
}

#[tokio::test]
async fn local_backup_uses_custom_directory() {
    let directory = tempfile::tempdir().unwrap();
    let custom = directory.path().join("custom-backups");
    let (service, _store, auth) = service_at(directory.path()).await;
    upload(&service, &auth.user.id, "custom.txt", b"custom backup").await;

    let status = service
        .update_backup_settings(BackupSettings {
            enabled: false,
            interval_hours: 24,
            retention_count: 2,
            destination: BackupDestination::Local,
            local_directory: Some(custom.to_string_lossy().into_owned()),
            s3: None,
        })
        .await
        .unwrap();
    assert_eq!(
        std::path::PathBuf::from(&status.directory),
        custom.canonicalize().unwrap_or_else(|_| custom.clone())
    );

    let backup = service.create_backup().await.unwrap();
    assert!(custom.join(&backup.id).join("manifest.json").is_file());
    assert!(service.verify_backup(&backup.id).await.unwrap().valid);
}

struct FailingBackupStorage;

#[async_trait::async_trait]
impl BackupStorage for FailingBackupStorage {
    async fn put_file(&self, _key: &str, _source: &std::path::Path) -> Result<(), AppError> {
        Err(AppError::Internal("remote backend unavailable".to_string()))
    }

    async fn copy_to_path(&self, _key: &str, _target: &std::path::Path) -> Result<(), AppError> {
        Err(AppError::Internal("remote backend unavailable".to_string()))
    }

    async fn delete_prefix(&self, _prefix: &str) -> Result<(), AppError> {
        Err(AppError::Internal("remote backend unavailable".to_string()))
    }

    async fn list(&self, _prefix: &str) -> Result<Vec<BackupStoredFile>, AppError> {
        Err(AppError::Internal("remote backend unavailable".to_string()))
    }
}

struct FailingBackupFactory;

#[async_trait::async_trait]
impl BackupStorageFactory for FailingBackupFactory {
    async fn create(
        &self,
        _settings: &BackupRemoteSettings,
    ) -> Result<Arc<dyn BackupStorage>, AppError> {
        Ok(Arc::new(FailingBackupStorage))
    }
}

#[tokio::test]
async fn backup_status_degrades_gracefully_when_remote_listing_fails() {
    let directory = tempfile::tempdir().unwrap();
    let (service, _store, _auth) =
        service_at_with_factory(directory.path(), Arc::new(FailingBackupFactory)).await;

    service
        .update_backup_settings(BackupSettings {
            enabled: false,
            interval_hours: 24,
            retention_count: 2,
            destination: BackupDestination::S3,
            local_directory: None,
            s3: Some(BackupRemoteSettings {
                endpoint: "https://example.invalid".to_string(),
                region: "us-east-1".to_string(),
                bucket: "unreachable-bucket".to_string(),
                prefix: "rdrive-backups".to_string(),
                access_key: "access".to_string(),
                secret_key: "secret".to_string(),
            }),
        })
        .await
        .unwrap();

    let status = service.backup_status().await.unwrap();
    assert_eq!(status.settings.destination, BackupDestination::S3);
    assert_eq!(status.directory, "s3://unreachable-bucket/rdrive-backups");
    assert!(status.scan_error.is_some());
    assert!(status.backups.is_empty());
}

#[tokio::test]
async fn trash_is_purged_after_the_default_seven_day_retention() {
    let directory = tempfile::tempdir().unwrap();
    let (service, store, auth) = service_at(directory.path()).await;
    let node = upload(&service, &auth.user.id, "old.txt", b"old trash").await;
    service
        .trash_nodes(
            &auth.user.id,
            NodeSpace::Default,
            std::slice::from_ref(&node.id),
        )
        .await
        .unwrap();
    let trashed_at: String = sqlx::query_scalar("SELECT trashed_at FROM nodes WHERE id = ?")
        .bind(&node.id)
        .fetch_one(store.pool())
        .await
        .unwrap();
    let old_time = chrono::DateTime::parse_from_rfc3339(&trashed_at)
        .unwrap()
        .with_timezone(&chrono::Utc)
        - chrono::Duration::days(8);
    sqlx::query("UPDATE nodes SET trashed_at = ? WHERE id = ?")
        .bind(old_time)
        .bind(&node.id)
        .execute(store.pool())
        .await
        .unwrap();
    let report = service.cleanup().await.unwrap();
    assert_eq!(report.purged_trash_nodes, 1);
    let existing: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM nodes WHERE id = ?")
        .bind(&node.id)
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(existing, 0);
}

#[tokio::test]
async fn cleanup_prunes_expired_and_revoked_device_sync_mutations() {
    let directory = tempfile::tempdir().unwrap();
    let (service, store, auth) = service_at(directory.path()).await;
    let now = chrono::Utc::now();
    let recent = now.to_rfc3339();
    let expired = (now - chrono::Duration::days(31)).to_rfc3339();
    for (id, status) in [("active-device", "active"), ("revoked-device", "revoked")] {
        sqlx::query(
            "INSERT INTO devices(id, owner_id, name, platform, app_version, status, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(&auth.user.id)
        .bind("Phone")
        .bind("android")
        .bind("0.4.0")
        .bind(status)
        .bind(&recent)
        .execute(store.pool())
        .await
        .unwrap();
    }
    for (device_id, mutation_id, created_at) in [
        ("active-device", "old-mutation", expired.as_str()),
        ("active-device", "new-mutation", recent.as_str()),
        ("revoked-device", "revoked-mutation", recent.as_str()),
    ] {
        sqlx::query(
            "INSERT INTO request_results(device_id, request_id, result_json, created_at, request_hash)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(device_id)
        .bind(mutation_id)
        .bind("{}")
        .bind(created_at)
        .bind("hash")
        .execute(store.pool())
        .await
        .unwrap();
    }

    let report = service.cleanup().await.unwrap();
    assert_eq!(report.removed_sync_mutations, 2);
    let remaining: Vec<String> =
        sqlx::query_scalar("SELECT request_id FROM request_results WHERE device_id IS NOT NULL")
            .fetch_all(store.pool())
            .await
            .unwrap();
    assert_eq!(remaining, vec!["new-mutation".to_string()]);
}

#[tokio::test]
async fn storage_migration_jobs_run_in_background_and_can_be_cancelled() {
    let directory = tempfile::tempdir().unwrap();
    let (service, _store, auth) = service_at(directory.path()).await;
    upload(&service, &auth.user.id, "migration.txt", b"migration").await;
    let job = service.start_storage_migration().await.unwrap();
    assert_eq!(job.state, "queued");
    assert_eq!(job.total_objects, 1);
    assert!(service.process_next_storage_migration().await.unwrap());
    let completed = service.latest_storage_migration().await.unwrap().unwrap();
    assert_eq!(completed.id, job.id);
    assert_eq!(completed.state, "completed");
    assert_eq!(completed.processed_objects, 1);
    assert_eq!(completed.skipped_objects, 1);

    let queued = service.start_storage_migration().await.unwrap();
    let cancelled = service.cancel_storage_migration(&queued.id).await.unwrap();
    assert_eq!(cancelled.state, "cancelled");
    assert!(cancelled.cancel_requested);
    assert!(!service.process_next_storage_migration().await.unwrap());
}

#[tokio::test]
async fn media_rebuild_marks_derivatives_for_gc_and_requeues_processing() {
    let directory = tempfile::tempdir().unwrap();
    let (service, store, auth) = service_at(directory.path()).await;
    let content = b"\x89PNG\r\n\x1a\nplaceholder";
    let upload = service
        .initialize_upload(
            &auth.user.id,
            NodeSpace::Default,
            NewUpload {
                parent_id: None,
                name: "photo.png".to_string(),
                size_bytes: content.len() as i64,
                mime_type: "image/png".to_string(),
                chunk_size: None,
            },
        )
        .await
        .unwrap();
    service
        .stage_part(
            &auth.user.id,
            NodeSpace::Default,
            &upload.id,
            1,
            chunks(content.to_vec()),
        )
        .await
        .unwrap();
    service
        .complete_upload(
            &auth.user.id,
            NodeSpace::Default,
            &upload.id,
            UploadConflictPolicy::Strict,
        )
        .await
        .unwrap();
    let photo: String = sqlx::query_scalar("SELECT id FROM nodes WHERE name = 'photo.png'")
        .fetch_one(store.pool())
        .await
        .unwrap();
    service
        .trash_nodes(
            &auth.user.id,
            NodeSpace::Default,
            std::slice::from_ref(&photo),
        )
        .await
        .unwrap();
    for _ in 0..3 {
        assert_eq!(service.process_pending_media(8).await.unwrap(), 0);
    }
    let cancelled: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM jobs WHERE kind = 'media_process' AND state = 'cancelled'",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert!(cancelled <= 1);
    service
        .restore_nodes(&auth.user.id, NodeSpace::Default, &[photo])
        .await
        .unwrap();
    let asset_id: String = sqlx::query_scalar("SELECT id FROM media_assets WHERE owner_id = ?")
        .bind(&auth.user.id)
        .fetch_one(store.pool())
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO media_derivatives(
            id, owner_id, asset_id, profile, storage_id, storage_key, mime_type,
            size_bytes, status, created_at, updated_at
         ) VALUES ('derivative-1', ?, ?, 'thumbnail', 'local',
                   'derivatives/test/thumbnail.bin', 'image/webp', 4, 'ready', ?, ?)",
    )
    .bind(&auth.user.id)
    .bind(&asset_id)
    .bind("2026-01-01T00:00:00Z")
    .bind("2026-01-01T00:00:00Z")
    .execute(store.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO blobs(
            id, storage_key, size_bytes, checksum_sha256, ref_count, state,
            created_at, owner_id, space, storage_id
         ) VALUES ('derivative-blob-1', 'derivatives/test/thumbnail.bin', 4,
                   'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
                   1, 'derivative', '2026-01-01T00:00:00Z', ?, 'default', 'local')",
    )
    .bind(&auth.user.id)
    .execute(store.pool())
    .await
    .unwrap();
    let report = service.rebuild_media_derivatives().await.unwrap();
    assert_eq!(report.queued_assets, 1);
    assert_eq!(report.removed_derivatives, 1);
    let derivative_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM media_derivatives")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(derivative_count, 0);
    let state: String =
        sqlx::query_scalar("SELECT state FROM blobs WHERE id = 'derivative-blob-1'")
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(state, "deleting");
    let queued_jobs: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM jobs
         WHERE kind = 'media_process' AND state IN ('queued', 'running', 'retry_wait')",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(queued_jobs, 1);
}
