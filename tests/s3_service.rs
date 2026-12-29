use std::sync::Arc;

use bytes::Bytes;
use futures_util::stream;
use rdrive_application::{
    AppConfig, ChunkStream, CreateLink, DocumentInput, DriveService, InitializeOwner, NewUpload,
    S3StorageSettingsUpdate, StorageBackend, StorageSettings, StorageSettingsSource,
    StorageSettingsUpdate,
};
use rdrive_domain::{LOCAL_STORAGE_ID, NodeSpace, UploadConflictPolicy};
use rdrive_infra::{
    Argon2PasswordHasher, LocalBlobStore, LocalMediaProcessor, S3BlobStoreConfig, SqliteStore,
    StorageRouter, SystemClock,
};
use tokio::io::AsyncReadExt;

fn s3_config() -> Option<S3BlobStoreConfig> {
    let endpoint = std::env::var("RDRIVE_TEST_S3_ENDPOINT").ok()?;
    Some(S3BlobStoreConfig {
        endpoint,
        region: std::env::var("RDRIVE_TEST_S3_REGION").unwrap_or_else(|_| "us-east-1".to_string()),
        bucket: std::env::var("RDRIVE_TEST_S3_BUCKET")
            .unwrap_or_else(|_| "rdrive-test".to_string()),
        prefix: std::env::var("RDRIVE_TEST_S3_PREFIX")
            .unwrap_or_else(|_| "service-integration".to_string()),
        access_key: std::env::var("RDRIVE_TEST_S3_ACCESS_KEY")
            .unwrap_or_else(|_| "minioadmin".to_string()),
        secret_key: std::env::var("RDRIVE_TEST_S3_SECRET_KEY")
            .unwrap_or_else(|_| "minioadmin".to_string()),
    })
}

fn chunks(bytes: &'static [u8]) -> ChunkStream {
    Box::pin(stream::iter(vec![Ok(Bytes::from_static(bytes))]))
}

#[tokio::test]
async fn service_uploads_documents_and_shares_through_s3() {
    let Some(config) = s3_config() else {
        return;
    };
    let directory = tempfile::tempdir().unwrap();
    let store = SqliteStore::connect(directory.path().join("rdrive.db"))
        .await
        .unwrap();
    let local = Arc::new(
        LocalBlobStore::new(directory.path().join("objects"))
            .await
            .unwrap(),
    );
    let blobs = Arc::new(StorageRouter::new(local, LOCAL_STORAGE_ID, Vec::new()).unwrap());
    let service = DriveService::new(
        Arc::new(store),
        blobs,
        Arc::new(Argon2PasswordHasher),
        Arc::new(SystemClock),
        Arc::new(LocalMediaProcessor::new()),
        AppConfig::default(),
    )
    .with_storage_settings(
        StorageSettings::default(),
        StorageSettings::default(),
        StorageSettingsSource::Default,
    );
    let auth = service
        .initialize_owner(InitializeOwner {
            username: "s3-owner".to_string(),
            password: "correct-horse".to_string(),
        })
        .await
        .unwrap();
    service
        .update_storage_settings(StorageSettingsUpdate {
            backend: StorageBackend::S3,
            s3: Some(S3StorageSettingsUpdate {
                endpoint: config.endpoint,
                region: Some(config.region),
                bucket: config.bucket,
                prefix: Some(config.prefix),
                access_key: config.access_key,
                secret_key: Some(config.secret_key),
            }),
        })
        .await
        .unwrap();
    let upload = service
        .initialize_upload(
            &auth.user.id,
            NodeSpace::Default,
            NewUpload {
                parent_id: None,
                name: "stored-in-s3.txt".to_string(),
                size_bytes: 11,
                mime_type: "text/plain".to_string(),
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
            chunks(b"hello world"),
        )
        .await
        .unwrap();
    let completed = service
        .complete_upload(
            &auth.user.id,
            NodeSpace::Default,
            &upload.id,
            UploadConflictPolicy::Strict,
        )
        .await
        .unwrap();
    assert!(!completed.blob_reused);

    let mut opened = service
        .open_file(
            &auth.user.id,
            NodeSpace::Default,
            &completed.node.id,
            Some((6, Some(10))),
        )
        .await
        .unwrap();
    let mut range = Vec::new();
    opened.reader.read_to_end(&mut range).await.unwrap();
    assert_eq!(range, b"world");

    let link = service
        .create_link(
            &auth.user.id,
            CreateLink {
                node_id: Some(completed.node.id.clone()),
                node_ids: None,
                collection_id: None,
                password: None,
                expires_at: None,
                max_views: None,
                max_downloads: None,
                permissions: None,
                upload: None,
            },
        )
        .await
        .unwrap();
    let mut shared = service
        .open_public_file(&link.token, None, None)
        .await
        .unwrap();
    let mut shared_bytes = Vec::new();
    shared.reader.read_to_end(&mut shared_bytes).await.unwrap();
    assert_eq!(shared_bytes, b"hello world");

    let document = service
        .create_document(
            &auth.user.id,
            DocumentInput {
                parent_id: None,
                name: "s3-note".to_string(),
                language: None,
                content: "# stored in s3".to_string(),
            },
        )
        .await
        .unwrap();
    let loaded = service
        .get_document(&auth.user.id, &document.node.id)
        .await
        .unwrap();
    assert_eq!(loaded.content, "# stored in s3");

    let local_blob_count = std::fs::read_dir(directory.path().join("objects/blobs"))
        .unwrap()
        .count();
    assert_eq!(local_blob_count, 0);
}

#[tokio::test]
async fn service_migrates_objects_between_local_and_real_s3_with_verification() {
    let Some(config) = s3_config() else {
        return;
    };
    let directory = tempfile::tempdir().unwrap();
    let store = SqliteStore::connect(directory.path().join("rdrive.db"))
        .await
        .unwrap();
    let local = Arc::new(
        LocalBlobStore::new(directory.path().join("objects"))
            .await
            .unwrap(),
    );
    let blobs = Arc::new(StorageRouter::new(local, LOCAL_STORAGE_ID, Vec::new()).unwrap());
    let service = Arc::new(
        DriveService::new(
            Arc::new(store),
            blobs,
            Arc::new(Argon2PasswordHasher),
            Arc::new(SystemClock),
            Arc::new(LocalMediaProcessor::new()),
            AppConfig::default(),
        )
        .with_storage_settings(
            StorageSettings::default(),
            StorageSettings::default(),
            StorageSettingsSource::Default,
        ),
    );
    let auth = service
        .initialize_owner(InitializeOwner {
            username: "migration-owner".to_string(),
            password: "correct-horse".to_string(),
        })
        .await
        .unwrap();
    let upload = service
        .initialize_upload(
            &auth.user.id,
            NodeSpace::Default,
            NewUpload {
                parent_id: None,
                name: "migration.txt".to_string(),
                size_bytes: 16,
                mime_type: "text/plain".to_string(),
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
            chunks(b"local-to-s3-data"),
        )
        .await
        .unwrap();
    let node = service
        .complete_upload(
            &auth.user.id,
            NodeSpace::Default,
            &upload.id,
            UploadConflictPolicy::Strict,
        )
        .await
        .unwrap()
        .node;

    service
        .update_storage_settings(StorageSettingsUpdate {
            backend: StorageBackend::S3,
            s3: Some(S3StorageSettingsUpdate {
                endpoint: config.endpoint,
                region: Some(config.region),
                bucket: config.bucket,
                prefix: Some(config.prefix),
                access_key: config.access_key,
                secret_key: Some(config.secret_key),
            }),
        })
        .await
        .unwrap();
    let to_s3 = service.migrate_storage().await.unwrap();
    assert_eq!(to_s3.migrated_objects, 1);
    assert_eq!(to_s3.failed_objects, 0);
    assert_eq!(
        service.check_storage(true).await.unwrap().healthy_objects,
        1
    );

    service
        .update_storage_settings(StorageSettingsUpdate {
            backend: StorageBackend::Local,
            s3: None,
        })
        .await
        .unwrap();
    let to_local = service.migrate_storage().await.unwrap();
    assert_eq!(to_local.migrated_objects, 1);
    assert_eq!(to_local.failed_objects, 0);
    let opened = service
        .open_file(&auth.user.id, NodeSpace::Default, &node.id, None)
        .await
        .unwrap();
    let mut content = Vec::new();
    let mut reader = opened.reader;
    reader.read_to_end(&mut content).await.unwrap();
    assert_eq!(content, b"local-to-s3-data");
}
