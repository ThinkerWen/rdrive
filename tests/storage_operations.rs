use std::sync::Arc;

use bytes::Bytes;
use futures_util::stream;
use rdrive_application::{
    AppConfig, AuthResult, BackupSettings, ChunkStream, DriveService, InitializeOwner, NewUpload,
    StorageObjectKind,
};
use rdrive_domain::{NodeSpace, UploadConflictPolicy};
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
        })
        .await
        .unwrap();
    let first = service.create_backup().await.unwrap();
    let second = service.create_backup().await.unwrap();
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
        let queue_tables: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='storage_gc_queue'",
        )
        .fetch_one(&mut connection)
        .await
        .unwrap();
        assert_eq!(version, "23", "restored schema version");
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
        })
        .await
        .unwrap();
    assert!(service.run_due_backup().await.unwrap());
    assert!(!service.run_due_backup().await.unwrap());
    assert_eq!(service.backup_status().await.unwrap().backups.len(), 1);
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
