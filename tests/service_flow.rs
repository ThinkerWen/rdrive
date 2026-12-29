use std::sync::Arc;

use bytes::Bytes;
use futures_util::stream;
use rdrive_application::{
    AppConfig, ChunkStream, CollectionInput, CreateLink, DocumentInput, DriveService, DriveStore,
    ImagebedSettingsUpdate, ImagebedUploadInput, InitializeOwner, LoginRequest, NewUpload,
    PairDeviceInput, S3StorageSettingsUpdate, StorageBackend, StorageSettingsUpdate,
    SyncApplyResult, SyncMutation, UploadLookupInput,
};
use rdrive_domain::{AppError, LOCAL_STORAGE_ID, NodeKind, NodeSpace, UploadConflictPolicy};
use rdrive_infra::{
    Argon2PasswordHasher, LocalBlobStore, LocalMediaProcessor, SqliteStore, StorageRouter,
    SystemClock,
};
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;

async fn test_service(quota_bytes: i64) -> (DriveService, tempfile::TempDir) {
    let directory = tempfile::tempdir().unwrap();
    let store = SqliteStore::connect(directory.path().join("rdrive.db"))
        .await
        .unwrap();
    let blobs = LocalBlobStore::new(directory.path().join("objects"))
        .await
        .unwrap();
    let config = AppConfig {
        default_quota_bytes: quota_bytes,
        ..AppConfig::default()
    };
    let service = DriveService::new(
        Arc::new(store),
        Arc::new(blobs),
        Arc::new(Argon2PasswordHasher),
        Arc::new(SystemClock),
        Arc::new(LocalMediaProcessor::new()),
        config,
    );
    (service, directory)
}

fn chunks(bytes: &'static [u8]) -> ChunkStream {
    Box::pin(stream::iter(vec![Ok(Bytes::from_static(bytes))]))
}

async fn upload(
    service: &DriveService,
    owner_id: &str,
    parent_id: Option<&str>,
    name: &str,
    mime: &str,
    bytes: &'static [u8],
) -> rdrive_domain::Node {
    let session = service
        .initialize_upload(
            owner_id,
            NodeSpace::Default,
            NewUpload {
                parent_id: parent_id.map(ToOwned::to_owned),
                name: name.to_string(),
                size_bytes: bytes.len() as i64,
                mime_type: mime.to_string(),
                chunk_size: None,
            },
        )
        .await
        .unwrap();
    service
        .stage_part(owner_id, NodeSpace::Default, &session.id, 1, chunks(bytes))
        .await
        .unwrap();
    service
        .complete_upload(
            owner_id,
            NodeSpace::Default,
            &session.id,
            UploadConflictPolicy::Strict,
        )
        .await
        .unwrap()
        .node
}

async fn upload_owned(
    service: &DriveService,
    owner_id: &str,
    parent_id: Option<&str>,
    name: &str,
    mime: &str,
    bytes: Vec<u8>,
    policy: UploadConflictPolicy,
) -> rdrive_domain::Node {
    let size_bytes = bytes.len() as i64;
    let session = service
        .initialize_upload(
            owner_id,
            NodeSpace::Default,
            NewUpload {
                parent_id: parent_id.map(ToOwned::to_owned),
                name: name.to_string(),
                size_bytes,
                mime_type: mime.to_string(),
                chunk_size: None,
            },
        )
        .await
        .unwrap();
    let stream: ChunkStream = Box::pin(stream::iter(vec![Ok(Bytes::from(bytes))]));
    service
        .stage_part(owner_id, NodeSpace::Default, &session.id, 1, stream)
        .await
        .unwrap();
    service
        .complete_upload(owner_id, NodeSpace::Default, &session.id, policy)
        .await
        .unwrap()
        .node
}

#[tokio::test]
async fn complete_vertical_flow_preserves_invariants() {
    let (service, _directory) = test_service(10_000).await;
    let auth = service
        .initialize_owner(InitializeOwner {
            username: "owner".to_string(),
            password: "correct-horse".to_string(),
        })
        .await
        .unwrap();
    assert!(matches!(
        service
            .initialize_owner(InitializeOwner {
                username: "second".to_string(),
                password: "correct-horse".to_string(),
            })
            .await,
        Err(AppError::Conflict(_))
    ));
    assert!(matches!(
        service
            .login(LoginRequest {
                username: "owner".to_string(),
                password: "wrong-password".to_string(),
            })
            .await,
        Err(AppError::Unauthorized)
    ));

    let folder = service
        .create_folder(&auth.user.id, NodeSpace::Default, None, "Projects")
        .await
        .unwrap();
    assert_eq!(folder.kind, NodeKind::Folder);
    assert!(matches!(
        service
            .create_folder(&auth.user.id, NodeSpace::Default, None, "projects")
            .await,
        Err(AppError::Conflict(_))
    ));

    let file = upload(
        &service,
        &auth.user.id,
        Some(&folder.id),
        "hello.txt",
        "text/plain",
        b"hello world",
    )
    .await;
    let session = service
        .initialize_upload(
            &auth.user.id,
            NodeSpace::Default,
            NewUpload {
                parent_id: Some(folder.id.clone()),
                name: "idempotent.bin".to_string(),
                size_bytes: 3,
                mime_type: "application/octet-stream".to_string(),
                chunk_size: None,
            },
        )
        .await
        .unwrap();
    service
        .stage_part(
            &auth.user.id,
            NodeSpace::Default,
            &session.id,
            1,
            chunks(b"abc"),
        )
        .await
        .unwrap();
    let first = service
        .complete_upload(
            &auth.user.id,
            NodeSpace::Default,
            &session.id,
            UploadConflictPolicy::Strict,
        )
        .await
        .unwrap()
        .node;
    let second = service
        .complete_upload(
            &auth.user.id,
            NodeSpace::Default,
            &session.id,
            UploadConflictPolicy::Strict,
        )
        .await
        .unwrap()
        .node;
    assert_eq!(first.id, second.id);
    assert!(matches!(
        service
            .initialize_upload(
                &auth.user.id,
                NodeSpace::Default,
                NewUpload {
                    parent_id: None,
                    name: "too-large.bin".to_string(),
                    size_bytes: 20_000,
                    mime_type: "application/octet-stream".to_string(),
                    chunk_size: None,
                }
            )
            .await,
        Err(AppError::QuotaExceeded(_))
    ));

    let mut opened = service
        .open_file(
            &auth.user.id,
            NodeSpace::Default,
            &file.id,
            Some((2, Some(4))),
        )
        .await
        .unwrap();
    let mut ranged = Vec::new();
    opened.reader.read_to_end(&mut ranged).await.unwrap();
    assert_eq!(ranged, b"llo");
    assert_eq!(opened.range_len, 3);

    let link = service
        .create_link(
            &auth.user.id,
            CreateLink {
                node_id: file.id.clone(),
                password: Some("share-secret".to_string()),
                expires_at: None,
                max_views: Some(20),
                max_downloads: Some(20),
                permissions: None,
            },
        )
        .await
        .unwrap();
    let public = service.public_link_info(&link.token).await.unwrap();
    assert!(public.locked);
    assert!(matches!(
        service.unlock_link(&link.token, "bad").await,
        Err(AppError::Forbidden(_))
    ));
    let grant = service
        .unlock_link(&link.token, "share-secret")
        .await
        .unwrap();
    let mut response = service
        .open_public_file(&link.token, Some(&grant.token), None)
        .await
        .unwrap();
    let mut downloaded = Vec::new();
    response.reader.read_to_end(&mut downloaded).await.unwrap();
    assert_eq!(downloaded, b"hello world");

    let document = service
        .create_document(
            &auth.user.id,
            DocumentInput {
                parent_id: None,
                name: "notes".to_string(),
                language: None,
                content: "# first".to_string(),
            },
        )
        .await
        .unwrap();
    assert_eq!(document.node.name, "notes.md");
    assert_eq!(document.node.mime_type, "text/markdown");
    let saved = service
        .save_document(
            &auth.user.id,
            &document.node.id,
            "# second",
            Some(&document.etag),
        )
        .await
        .unwrap();
    assert_ne!(document.etag, saved.etag);
    assert!(matches!(
        service
            .save_document(
                &auth.user.id,
                &document.node.id,
                "stale",
                Some(&document.etag)
            )
            .await,
        Err(AppError::PreconditionFailed(_))
    ));

    let csv = service
        .create_document(
            &auth.user.id,
            DocumentInput {
                parent_id: None,
                name: "metrics".to_string(),
                language: Some("csv".to_string()),
                content: "name,value\napi,42".to_string(),
            },
        )
        .await
        .unwrap();
    assert_eq!(csv.node.name, "metrics.csv");
    assert_eq!(csv.node.mime_type, "text/csv");
    assert_eq!(csv.language, "csv");
    let loaded_csv = service
        .get_document(&auth.user.id, &csv.node.id)
        .await
        .unwrap();
    assert_eq!(loaded_csv.language, "csv");
    assert_eq!(loaded_csv.content, "name,value\napi,42");

    let uploaded_markdown = upload(
        &service,
        &auth.user.id,
        None,
        "uploaded-notes.md",
        "application/octet-stream",
        b"# uploaded",
    )
    .await;
    assert_eq!(uploaded_markdown.mime_type, "text/markdown");

    let photo = upload(
        &service,
        &auth.user.id,
        None,
        "photo.png",
        "image/png",
        b"not-a-real-png",
    )
    .await;
    let media = service
        .list_media(&auth.user.id, Some("photo"))
        .await
        .unwrap();
    assert_eq!(media.len(), 1);
    let collection = service
        .create_collection(
            &auth.user.id,
            CollectionInput {
                name: "Favorites".to_string(),
                description: String::new(),
            },
        )
        .await
        .unwrap();
    service
        .add_collection_item(&auth.user.id, &collection.id, &photo.id)
        .await
        .unwrap();
    assert_eq!(
        service
            .list_collection_items(&auth.user.id, &collection.id)
            .await
            .unwrap()
            .len(),
        1
    );
    service
        .remove_collection_item(&auth.user.id, &collection.id, &photo.id)
        .await
        .unwrap();
    assert!(
        service
            .get_node(&auth.user.id, NodeSpace::Default, &photo.id)
            .await
            .is_ok()
    );

    service
        .trash_nodes(
            &auth.user.id,
            NodeSpace::Default,
            std::slice::from_ref(&file.id),
        )
        .await
        .unwrap();
    assert_eq!(
        service
            .list_trash(&auth.user.id, NodeSpace::Default)
            .await
            .unwrap()
            .len(),
        1
    );
    service
        .restore_nodes(
            &auth.user.id,
            NodeSpace::Default,
            std::slice::from_ref(&file.id),
        )
        .await
        .unwrap();
    assert!(
        service
            .get_node(&auth.user.id, NodeSpace::Default, &file.id)
            .await
            .is_ok()
    );

    let (code, _) = service.create_pairing_code(&auth.user.id).await.unwrap();
    let paired = service
        .pair_device(PairDeviceInput {
            code,
            name: "Test Phone".to_string(),
            platform: "android".to_string(),
            app_version: "0.2.0".to_string(),
        })
        .await
        .unwrap();
    let device = service.authenticate_device(&paired.token).await.unwrap();
    let bootstrap = service.sync_bootstrap(&device).await.unwrap();
    let mutation = SyncMutation {
        mutation_id: "mutation-1".to_string(),
        operation: "create_folder".to_string(),
        node_id: "3d0f2f5c-client-folder".to_string(),
        parent_id: None,
        name: Some("从手机创建".to_string()),
        base_version: None,
    };
    assert!(matches!(
        service
            .apply_sync_mutations(&device, std::slice::from_ref(&mutation))
            .await
            .unwrap()[0],
        SyncApplyResult::Applied { .. }
    ));
    assert!(matches!(
        service
            .apply_sync_mutations(&device, std::slice::from_ref(&mutation))
            .await
            .unwrap()[0],
        SyncApplyResult::Duplicate { .. }
    ));
    let delta = service
        .sync_delta(&device, bootstrap.cursor, 100)
        .await
        .unwrap();
    assert!(
        delta
            .changes
            .iter()
            .any(|change| change.entity_id == mutation.node_id)
    );
    service
        .revoke_device(&auth.user.id, &device.id)
        .await
        .unwrap();
    assert!(matches!(
        service.authenticate_device(&paired.token).await,
        Err(AppError::Unauthorized)
    ));

    service.logout(&auth.token).await.unwrap();
    assert!(matches!(
        service.authenticate_session(&auth.token).await,
        Err(AppError::Unauthorized)
    ));
}

#[tokio::test]
async fn uploading_motion_file_requeues_paired_photo_for_processing() {
    let (service, _directory) = test_service(10_000_000).await;
    let auth = service
        .initialize_owner(InitializeOwner {
            username: "pair-owner".to_string(),
            password: "correct-horse".to_string(),
        })
        .await
        .unwrap();
    let photo = upload(
        &service,
        &auth.user.id,
        None,
        "IMG_2001.jpg",
        "image/jpeg",
        b"not-a-real-jpeg",
    )
    .await;
    service.process_pending_media(8).await.unwrap();
    let media = service
        .list_media(&auth.user.id, Some("photo"))
        .await
        .unwrap();
    assert_eq!(media.len(), 1);
    assert_eq!(media[0].processing_status, "ready");

    upload(
        &service,
        &auth.user.id,
        None,
        "IMG_2001.MOV",
        "video/quicktime",
        b"not-a-real-mov",
    )
    .await;
    let media = service
        .list_media(&auth.user.id, Some("photo"))
        .await
        .unwrap();
    assert_eq!(media[0].primary_file_id, photo.id);
    assert_eq!(media[0].processing_status, "pending");
}

#[tokio::test]
async fn media_metadata_is_replayed_and_invalidated_on_overwrite() {
    let (service, _directory) = test_service(10_000_000).await;
    let auth = service
        .initialize_owner(InitializeOwner {
            username: "meta-owner".to_string(),
            password: "correct-horse".to_string(),
        })
        .await
        .unwrap();
    let encoded: String = include_str!("../crates/rdrive-infra/tests/fixtures/exif-meta.jpg.hex")
        .split_whitespace()
        .collect();
    let fixture = hex::decode(encoded).unwrap();
    let node = upload_owned(
        &service,
        &auth.user.id,
        None,
        "meta.jpg",
        "image/jpeg",
        fixture.clone(),
        UploadConflictPolicy::Strict,
    )
    .await;
    let original_version = node.current_version_id.clone().unwrap();

    let pending = service
        .list_media(&auth.user.id, Some("photo"))
        .await
        .unwrap();
    assert_eq!(pending[0].processing_status, "pending");
    assert_eq!(pending[0].metadata_status, "pending");
    assert!(pending[0].metadata.is_none());

    service.process_pending_media(8).await.unwrap();
    let media = service
        .list_media(&auth.user.id, Some("photo"))
        .await
        .unwrap();
    let asset = &media[0];
    assert_eq!(asset.processing_status, "ready");
    assert_eq!(asset.metadata_status, "ready");
    assert_eq!(
        asset.capture_time.as_ref().map(|value| value.to_rfc3339()),
        Some("2026-03-18T01:42:11+00:00".to_string())
    );
    let summary = asset.metadata.as_ref().expect("metadata summary");
    assert_eq!(summary.make.as_deref(), Some("Apple"));
    assert_eq!(summary.model.as_deref(), Some("iPhone 15 Pro"));
    assert_eq!(summary.creator.as_deref(), Some("Test Creator"));
    assert_eq!(
        summary.captured_at_local.as_deref(),
        Some("2026-03-18 09:42:11")
    );
    assert_eq!(summary.timezone.as_deref(), Some("+08:00"));
    assert!((summary.latitude.unwrap() - 31.236_761).abs() < 0.000_01);

    let detail = service
        .get_media_metadata(&auth.user.id, &node.id)
        .await
        .unwrap();
    assert_eq!(detail.status, "ready");
    assert_eq!(detail.node_version_id, original_version);
    let metadata = detail.metadata.expect("full metadata");
    assert_eq!(metadata.model.as_deref(), Some("iPhone 15 Pro"));
    assert_eq!(metadata.exposure_time_text.as_deref(), Some("1/250 s"));
    assert_eq!(metadata.iso, Some(64));

    let mut updated = fixture;
    let from = b"iPhone 15 Pro";
    let to = b"iPhone 15 Max";
    let position = updated
        .windows(from.len())
        .position(|window| window == from)
        .expect("model bytes");
    updated[position..position + from.len()].copy_from_slice(to);

    let replaced = upload_owned(
        &service,
        &auth.user.id,
        None,
        "meta.jpg",
        "image/jpeg",
        updated,
        UploadConflictPolicy::Overwrite,
    )
    .await;
    let current_version = replaced.current_version_id.clone().unwrap();
    assert_ne!(current_version, original_version);
    assert_eq!(replaced.id, node.id);

    let pending = service
        .list_media(&auth.user.id, Some("photo"))
        .await
        .unwrap();
    assert_eq!(pending[0].processing_status, "pending");
    assert_eq!(pending[0].metadata_status, "pending");
    assert!(pending[0].metadata.is_none());
    assert!(pending[0].capture_time.is_none());
    let pending_detail = service
        .get_media_metadata(&auth.user.id, &node.id)
        .await
        .unwrap();
    assert_eq!(pending_detail.status, "pending");
    assert!(pending_detail.metadata.is_none());
    assert_eq!(pending_detail.node_version_id, current_version);

    service.process_pending_media(8).await.unwrap();
    let media = service
        .list_media(&auth.user.id, Some("photo"))
        .await
        .unwrap();
    assert_eq!(media[0].metadata_status, "ready");
    assert_eq!(
        media[0]
            .metadata
            .as_ref()
            .and_then(|summary| summary.model.as_deref()),
        Some("iPhone 15 Max")
    );
    let detail = service
        .get_media_metadata(&auth.user.id, &node.id)
        .await
        .unwrap();
    assert_eq!(detail.node_version_id, current_version);
    assert_eq!(
        detail
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.model.as_deref()),
        Some("iPhone 15 Max")
    );
}

#[tokio::test]
async fn document_versions_respect_quota_without_losing_content() {
    let (service, _directory) = test_service(20).await;
    let auth = service
        .initialize_owner(InitializeOwner {
            username: "quotaowner".to_string(),
            password: "correct-horse".to_string(),
        })
        .await
        .unwrap();
    let document = service
        .create_document(
            &auth.user.id,
            DocumentInput {
                parent_id: None,
                name: "small".to_string(),
                language: None,
                content: "12345".to_string(),
            },
        )
        .await
        .unwrap();
    let rejected = service
        .save_document(
            &auth.user.id,
            &document.node.id,
            &"x".repeat(30),
            Some(&document.etag),
        )
        .await;
    assert!(matches!(rejected, Err(AppError::QuotaExceeded(_))));
    let current = service
        .get_document(&auth.user.id, &document.node.id)
        .await
        .unwrap();
    assert_eq!(current.content, "12345");
    assert_eq!(current.etag, document.etag);
}

#[tokio::test]
async fn vault_is_isolated_and_music_is_classified() {
    let (service, _directory) = test_service(1_000_000).await;
    let auth = service
        .initialize_owner(InitializeOwner {
            username: "vaultowner".to_string(),
            password: "correct-horse".to_string(),
        })
        .await
        .unwrap();
    let owner = &auth.user.id;

    let status = service.vault_status(owner, None).await.unwrap();
    assert!(!status.configured);
    assert!(!status.unlocked);

    let grant = service.setup_vault(owner, "vault-secret").await.unwrap();
    service
        .authenticate_vault(owner, &grant.token)
        .await
        .unwrap();
    assert!(matches!(
        service.setup_vault(owner, "another-secret").await,
        Err(AppError::Conflict(_))
    ));
    assert!(matches!(
        service.unlock_vault(owner, "wrong-secret").await,
        Err(AppError::Forbidden(_))
    ));

    let session = service
        .initialize_upload(
            owner,
            NodeSpace::Private,
            NewUpload {
                parent_id: None,
                name: "secret.mp3".to_string(),
                size_bytes: 8,
                mime_type: "audio/mpeg".to_string(),
                chunk_size: None,
            },
        )
        .await
        .unwrap();
    service
        .stage_part(
            owner,
            NodeSpace::Private,
            &session.id,
            1,
            chunks(b"secret-a"),
        )
        .await
        .unwrap();
    let private_file = service
        .complete_upload(
            owner,
            NodeSpace::Private,
            &session.id,
            UploadConflictPolicy::Strict,
        )
        .await
        .unwrap()
        .node;
    assert_eq!(private_file.space, NodeSpace::Private);

    assert!(
        service
            .list_nodes(owner, NodeSpace::Default, None, None, None)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        service
            .open_file(owner, NodeSpace::Default, &private_file.id, None)
            .await,
        Err(AppError::NotFound(_))
    ));
    assert_eq!(
        service
            .list_nodes(owner, NodeSpace::Private, None, None, None)
            .await
            .unwrap()
            .len(),
        1
    );
    let mut opened = service
        .open_file(owner, NodeSpace::Private, &private_file.id, None)
        .await
        .unwrap();
    let mut bytes = Vec::new();
    opened.reader.read_to_end(&mut bytes).await.unwrap();
    assert_eq!(bytes, b"secret-a");
    assert!(
        service
            .list_media(owner, Some("music"))
            .await
            .unwrap()
            .is_empty()
    );

    let audio = upload(
        &service,
        owner,
        None,
        "track.mp3",
        "audio/mpeg",
        b"ID3-track",
    )
    .await;
    let music = service.list_media(owner, Some("music")).await.unwrap();
    assert_eq!(music.len(), 1);
    assert_eq!(music[0].primary_file_id, audio.id);
    assert_eq!(music[0].asset_kind, "music");

    let collection = service
        .create_collection(
            owner,
            CollectionInput {
                name: "公共集合".to_string(),
                description: String::new(),
            },
        )
        .await
        .unwrap();
    assert!(matches!(
        service
            .add_collection_item(owner, &collection.id, &private_file.id)
            .await,
        Err(AppError::BadRequest(_))
    ));
    assert!(matches!(
        service
            .create_link(
                owner,
                CreateLink {
                    node_id: private_file.id.clone(),
                    password: None,
                    expires_at: None,
                    max_views: None,
                    max_downloads: None,
                    permissions: None,
                }
            )
            .await,
        Err(AppError::NotFound(_))
    ));

    service
        .trash_nodes(
            owner,
            NodeSpace::Private,
            std::slice::from_ref(&private_file.id),
        )
        .await
        .unwrap();
    assert!(
        service
            .list_trash(owner, NodeSpace::Default)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        service
            .list_trash(owner, NodeSpace::Private)
            .await
            .unwrap()
            .len(),
        1
    );

    let (code, _) = service.create_pairing_code(owner).await.unwrap();
    let paired = service
        .pair_device(PairDeviceInput {
            code,
            name: "Vault Test Phone".to_string(),
            platform: "android".to_string(),
            app_version: "0.2.0".to_string(),
        })
        .await
        .unwrap();
    let device = service.authenticate_device(&paired.token).await.unwrap();
    let bootstrap = service.sync_bootstrap(&device).await.unwrap();
    assert!(
        bootstrap
            .nodes
            .iter()
            .all(|node| node.space == NodeSpace::Default && node.id != private_file.id)
    );

    service.lock_vault(owner).await.unwrap();
    assert!(matches!(
        service.authenticate_vault(owner, &grant.token).await,
        Err(AppError::Unauthorized)
    ));
}

#[tokio::test]
async fn storage_settings_block_relocating_existing_s3_objects() {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(
        SqliteStore::connect(directory.path().join("rdrive.db"))
            .await
            .unwrap(),
    );
    let local = Arc::new(
        LocalBlobStore::new(directory.path().join("objects"))
            .await
            .unwrap(),
    );
    let blobs = Arc::new(StorageRouter::new(local, LOCAL_STORAGE_ID, Vec::new()).unwrap());
    let service_store: Arc<dyn DriveStore> = store.clone();
    let service = DriveService::new(
        service_store,
        blobs,
        Arc::new(Argon2PasswordHasher),
        Arc::new(SystemClock),
        Arc::new(LocalMediaProcessor::new()),
        AppConfig::default(),
    );
    service
        .initialize_owner(InitializeOwner {
            username: "storage-owner".to_string(),
            password: "correct-horse".to_string(),
        })
        .await
        .unwrap();
    let s3_update = |bucket: &str, secret_key: Option<&str>| StorageSettingsUpdate {
        backend: StorageBackend::S3,
        s3: Some(S3StorageSettingsUpdate {
            endpoint: "http://127.0.0.1:1".to_string(),
            region: Some("us-east-1".to_string()),
            bucket: bucket.to_string(),
            prefix: Some("objects".to_string()),
            access_key: "access".to_string(),
            secret_key: secret_key.map(ToOwned::to_owned),
        }),
    };
    service
        .update_storage_settings(s3_update("rdrive", Some("secret")))
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO blobs(
             id, storage_id, storage_key, size_bytes, checksum_sha256,
             ref_count, state, created_at
         ) VALUES ('existing-s3', 's3', 'blobs/existing', 0, ?, 0, 'active', ?)",
    )
    .bind("0".repeat(64))
    .bind(chrono::Utc::now())
    .execute(store.pool())
    .await
    .unwrap();

    let blocked = service
        .update_storage_settings(s3_update("other-bucket", Some("secret")))
        .await
        .unwrap_err();
    assert!(matches!(blocked, AppError::BadRequest(_)));
    assert!(blocked.to_string().contains("Endpoint"));

    let rotated = service
        .update_storage_settings(s3_update("rdrive", None))
        .await
        .unwrap();
    assert_eq!(rotated.backend, StorageBackend::S3);
    assert!(
        rotated
            .s3
            .as_ref()
            .is_some_and(|settings| settings.secret_key_configured)
    );
}

fn blob_file_count(directory: &tempfile::TempDir) -> usize {
    std::fs::read_dir(directory.path().join("objects/blobs"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .count()
}

#[tokio::test]
async fn upload_dedup_reuses_blob_and_counts_unique_content_once() {
    let (service, directory) = test_service(1_000_000).await;
    let auth = service
        .initialize_owner(InitializeOwner {
            username: "dedup-owner".to_string(),
            password: "correct-horse".to_string(),
        })
        .await
        .unwrap();
    let owner = &auth.user.id;
    let content = b"same-content";

    let first = upload(&service, owner, None, "first.txt", "text/plain", content).await;
    let session = service
        .initialize_upload(
            owner,
            NodeSpace::Default,
            NewUpload {
                parent_id: None,
                name: "second.txt".to_string(),
                size_bytes: content.len() as i64,
                mime_type: "text/plain".to_string(),
                chunk_size: None,
            },
        )
        .await
        .unwrap();
    service
        .stage_part(owner, NodeSpace::Default, &session.id, 1, chunks(content))
        .await
        .unwrap();
    let check = service
        .check_upload(owner, NodeSpace::Default, &session.id)
        .await
        .unwrap();
    assert!(check.name_conflict.is_none());
    assert_eq!(
        check
            .content_duplicate
            .as_ref()
            .map(|node| node.id.as_str()),
        Some(first.id.as_str())
    );
    assert!(check.overwrite_target.is_none());
    assert_eq!(check.checksum_sha256.len(), 64);

    let completed = service
        .complete_upload(
            owner,
            NodeSpace::Default,
            &session.id,
            UploadConflictPolicy::Strict,
        )
        .await
        .unwrap();
    assert!(completed.blob_reused);
    assert!(!completed.overwritten);
    assert!(!completed.renamed);
    assert_eq!(completed.node.name, "second.txt");
    assert_ne!(completed.node.id, first.id);
    assert_eq!(blob_file_count(&directory), 1);
    let user = service.authenticate_session(&auth.token).await.unwrap();
    assert_eq!(user.used_bytes, content.len() as i64);
}

#[tokio::test]
async fn instant_upload_references_existing_content_without_uploading_again() {
    let (service, directory) = test_service(1_000_000).await;
    let auth = service
        .initialize_owner(InitializeOwner {
            username: "instant-owner".to_string(),
            password: "correct-horse".to_string(),
        })
        .await
        .unwrap();
    let owner = &auth.user.id;
    let content = b"shared-instant-content";
    let first = upload(&service, owner, None, "first.txt", "text/plain", content).await;
    let checksum = hex::encode(Sha256::digest(content));
    let input = UploadLookupInput {
        parent_id: None,
        name: "reference.txt".to_string(),
        size_bytes: content.len() as i64,
        mime_type: Some("text/plain".to_string()),
        checksum_sha256: checksum.clone(),
    };
    let preflight = service
        .preflight_upload(owner, NodeSpace::Default, input.clone())
        .await
        .unwrap();
    assert_eq!(
        preflight
            .content_duplicate
            .as_ref()
            .map(|node| node.id.as_str()),
        Some(first.id.as_str())
    );

    let referenced = service
        .instant_upload(
            owner,
            NodeSpace::Default,
            input,
            UploadConflictPolicy::Strict,
        )
        .await
        .unwrap();
    assert!(referenced.blob_reused);
    assert!(!referenced.overwritten);
    assert_ne!(referenced.node.id, first.id);
    assert_eq!(referenced.node.name, "reference.txt");
    assert_eq!(blob_file_count(&directory), 1);
    let user = service.authenticate_session(&auth.token).await.unwrap();
    assert_eq!(user.used_bytes, content.len() as i64);

    service
        .trash_nodes(owner, NodeSpace::Default, std::slice::from_ref(&first.id))
        .await
        .unwrap();
    service
        .purge_nodes(owner, NodeSpace::Default, std::slice::from_ref(&first.id))
        .await
        .unwrap();
    assert_eq!(blob_file_count(&directory), 1);
    let remaining = service
        .get_node(owner, NodeSpace::Default, &referenced.node.id)
        .await
        .unwrap();
    assert_eq!(remaining.name, "reference.txt");
}

#[tokio::test]
async fn auto_backup_reuse_policy_keeps_single_reference_in_same_directory() {
    let (service, directory) = test_service(1_000_000).await;
    let auth = service
        .initialize_owner(InitializeOwner {
            username: "backup-reuse-owner".to_string(),
            password: "correct-horse".to_string(),
        })
        .await
        .unwrap();
    let owner = &auth.user.id;
    let content = b"backup-photo-content";
    let first = upload(&service, owner, None, "IMG_0001.jpg", "image/jpeg", content).await;
    let checksum = hex::encode(Sha256::digest(content));
    let input = UploadLookupInput {
        parent_id: None,
        name: "IMG_0001.jpg".to_string(),
        size_bytes: content.len() as i64,
        mime_type: Some("image/jpeg".to_string()),
        checksum_sha256: checksum.clone(),
    };
    let reused = service
        .instant_upload(
            owner,
            NodeSpace::Default,
            input,
            UploadConflictPolicy::Reuse,
        )
        .await
        .unwrap();
    assert!(reused.blob_reused);
    assert_eq!(reused.node.id, first.id);
    assert!(!reused.renamed);
    assert_eq!(
        service
            .list_nodes(owner, NodeSpace::Default, None, None, None)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        service
            .list_media(owner, Some("photo"))
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(blob_file_count(&directory), 1);

    let folder = service
        .create_folder(owner, NodeSpace::Default, None, "相册")
        .await
        .unwrap();
    let referenced = service
        .instant_upload(
            owner,
            NodeSpace::Default,
            UploadLookupInput {
                parent_id: Some(folder.id.clone()),
                name: "album.jpg".to_string(),
                size_bytes: content.len() as i64,
                mime_type: Some("image/jpeg".to_string()),
                checksum_sha256: checksum.clone(),
            },
            UploadConflictPolicy::Reuse,
        )
        .await
        .unwrap();
    assert_ne!(referenced.node.id, first.id);
    assert_eq!(
        referenced.node.parent_id.as_deref(),
        Some(folder.id.as_str())
    );
    assert_eq!(blob_file_count(&directory), 1);
    assert_eq!(
        service
            .list_media(owner, Some("photo"))
            .await
            .unwrap()
            .len(),
        1
    );

    let changed = b"backup-photo-changed";
    let changed_node = upload_owned(
        &service,
        owner,
        None,
        "IMG_0001.jpg",
        "image/jpeg",
        changed.to_vec(),
        UploadConflictPolicy::KeepBoth,
    )
    .await;
    assert_eq!(changed_node.name, "IMG_0001 (1).jpg");
    let repeated = service
        .instant_upload(
            owner,
            NodeSpace::Default,
            UploadLookupInput {
                parent_id: None,
                name: "IMG_0001.jpg".to_string(),
                size_bytes: changed.len() as i64,
                mime_type: Some("image/jpeg".to_string()),
                checksum_sha256: hex::encode(Sha256::digest(changed)),
            },
            UploadConflictPolicy::Reuse,
        )
        .await
        .unwrap();
    assert_eq!(repeated.node.id, changed_node.id);
    let root_names = service
        .list_nodes(owner, NodeSpace::Default, None, Some(NodeKind::File), None)
        .await
        .unwrap()
        .into_iter()
        .map(|node| node.name)
        .collect::<Vec<_>>();
    assert_eq!(root_names.len(), 2);
    assert!(root_names.contains(&"IMG_0001.jpg".to_string()));
    assert!(root_names.contains(&"IMG_0001 (1).jpg".to_string()));
}

#[tokio::test]
async fn reuse_policy_regular_upload_reuses_existing_node_without_extra_reference() {
    let (service, directory) = test_service(1_000_000).await;
    let auth = service
        .initialize_owner(InitializeOwner {
            username: "regular-reuse-owner".to_string(),
            password: "correct-horse".to_string(),
        })
        .await
        .unwrap();
    let owner = &auth.user.id;
    let content = b"regular-reuse-content";
    let first = upload(&service, owner, None, "same.jpg", "image/jpeg", content).await;
    let session = service
        .initialize_upload(
            owner,
            NodeSpace::Default,
            NewUpload {
                parent_id: None,
                name: "same.jpg".to_string(),
                size_bytes: content.len() as i64,
                mime_type: "image/jpeg".to_string(),
                chunk_size: None,
            },
        )
        .await
        .unwrap();
    service
        .stage_part(owner, NodeSpace::Default, &session.id, 1, chunks(content))
        .await
        .unwrap();
    let completed = service
        .complete_upload(
            owner,
            NodeSpace::Default,
            &session.id,
            UploadConflictPolicy::Reuse,
        )
        .await
        .unwrap();
    assert!(completed.blob_reused);
    assert_eq!(completed.node.id, first.id);
    assert_eq!(blob_file_count(&directory), 1);
    assert_eq!(
        service
            .list_nodes(owner, NodeSpace::Default, None, None, None)
            .await
            .unwrap()
            .len(),
        1
    );
    let repeated = service
        .complete_upload(
            owner,
            NodeSpace::Default,
            &session.id,
            UploadConflictPolicy::Reuse,
        )
        .await
        .unwrap();
    assert_eq!(repeated.node.id, first.id);
}

#[tokio::test]
async fn imagebed_uploads_stay_in_hidden_folder_and_out_of_media_album() {
    let (service, directory) = test_service(1_000_000).await;
    let auth = service
        .initialize_owner(InitializeOwner {
            username: "imagebed-hidden-owner".to_string(),
            password: "correct-horse".to_string(),
        })
        .await
        .unwrap();
    let owner = &auth.user.id;
    service
        .update_imagebed_settings(owner, ImagebedSettingsUpdate { enabled: true })
        .await
        .unwrap();
    let imagebed_bytes = b"imagebed-png-content".to_vec();
    let source = directory.path().join("pixel.png");
    std::fs::write(&source, &imagebed_bytes).unwrap();
    let checksum = hex::encode(Sha256::digest(&imagebed_bytes));
    let uploaded = service
        .upload_imagebed(
            owner,
            ImagebedUploadInput {
                name: "pixel.png".to_string(),
                mime_type: "image/png".to_string(),
                extension: "png".to_string(),
                size_bytes: imagebed_bytes.len() as i64,
                checksum_sha256: Some(checksum.clone()),
                source_path: source,
                expires_at: None,
            },
            None,
        )
        .await
        .unwrap();
    assert_eq!(uploaded.name, "pixel.png");

    let images = service.list_imagebed_images(owner).await.unwrap();
    assert_eq!(images.len(), 1);
    let imagebed_node = service
        .get_node(owner, NodeSpace::Default, &images[0].node_id)
        .await
        .unwrap();
    let folder = service
        .get_node(
            owner,
            NodeSpace::Default,
            imagebed_node.parent_id.as_deref().unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(folder.name, ".图床");
    assert!(
        service
            .list_nodes(owner, NodeSpace::Default, None, None, None)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        service
            .list_media(owner, Some("photo"))
            .await
            .unwrap()
            .is_empty()
    );

    let normal = upload(
        &service,
        owner,
        None,
        "normal.png",
        "image/png",
        b"normal-image-content",
    )
    .await;
    let media = service.list_media(owner, Some("photo")).await.unwrap();
    assert_eq!(media.len(), 1);
    assert_eq!(media[0].primary_file_id, normal.id);
    let root_nodes = service
        .list_nodes(owner, NodeSpace::Default, None, None, None)
        .await
        .unwrap();
    assert_eq!(root_nodes.len(), 1);
    assert_eq!(root_nodes[0].id, normal.id);

    let shared = upload_owned(
        &service,
        owner,
        None,
        "shared.png",
        "image/png",
        imagebed_bytes,
        UploadConflictPolicy::Strict,
    )
    .await;
    let media = service.list_media(owner, Some("photo")).await.unwrap();
    assert_eq!(media.len(), 2);
    let shared_media = media
        .iter()
        .find(|asset| asset.name == "shared.png")
        .expect("normal upload of imagebed content should appear in album");
    assert_eq!(shared_media.primary_file_id, shared.id);
    assert_eq!(blob_file_count(&directory), 2);
}

#[tokio::test]
async fn upload_conflict_policies_handle_rename_and_overwrite() {
    let (service, directory) = test_service(1_000_000).await;
    let auth = service
        .initialize_owner(InitializeOwner {
            username: "conflict-owner".to_string(),
            password: "correct-horse".to_string(),
        })
        .await
        .unwrap();
    let owner = &auth.user.id;
    let original = upload(&service, owner, None, "report.txt", "text/plain", b"alpha").await;

    let session = service
        .initialize_upload(
            owner,
            NodeSpace::Default,
            NewUpload {
                parent_id: None,
                name: "report.txt".to_string(),
                size_bytes: 5,
                mime_type: "text/plain".to_string(),
                chunk_size: None,
            },
        )
        .await
        .unwrap();
    service
        .stage_part(owner, NodeSpace::Default, &session.id, 1, chunks(b"bravo"))
        .await
        .unwrap();
    let check = service
        .check_upload(owner, NodeSpace::Default, &session.id)
        .await
        .unwrap();
    assert_eq!(
        check.name_conflict.as_ref().map(|node| node.id.as_str()),
        Some(original.id.as_str())
    );
    assert_eq!(check.suggested_name.as_deref(), Some("report (1).txt"));
    assert_eq!(
        check.overwrite_target.as_ref().map(|node| node.id.as_str()),
        Some(original.id.as_str())
    );
    assert!(check.content_duplicate.is_none());

    assert!(matches!(
        service
            .complete_upload(
                owner,
                NodeSpace::Default,
                &session.id,
                UploadConflictPolicy::Strict
            )
            .await,
        Err(AppError::Conflict(_))
    ));
    let kept = service
        .complete_upload(
            owner,
            NodeSpace::Default,
            &session.id,
            UploadConflictPolicy::KeepBoth,
        )
        .await
        .unwrap();
    assert!(kept.renamed);
    assert!(!kept.overwritten);
    assert!(!kept.blob_reused);
    assert_eq!(kept.node.name, "report (1).txt");
    assert_ne!(kept.node.id, original.id);

    let overwrite_session = service
        .initialize_upload(
            owner,
            NodeSpace::Default,
            NewUpload {
                parent_id: None,
                name: "report.txt".to_string(),
                size_bytes: 7,
                mime_type: "text/plain".to_string(),
                chunk_size: None,
            },
        )
        .await
        .unwrap();
    service
        .stage_part(
            owner,
            NodeSpace::Default,
            &overwrite_session.id,
            1,
            chunks(b"charlie"),
        )
        .await
        .unwrap();
    let second_check = service
        .check_upload(owner, NodeSpace::Default, &overwrite_session.id)
        .await
        .unwrap();
    assert_eq!(
        second_check.suggested_name.as_deref(),
        Some("report (2).txt")
    );
    let overwritten = service
        .complete_upload(
            owner,
            NodeSpace::Default,
            &overwrite_session.id,
            UploadConflictPolicy::Overwrite,
        )
        .await
        .unwrap();
    assert!(overwritten.overwritten);
    assert!(!overwritten.renamed);
    assert!(!overwritten.blob_reused);
    assert_eq!(overwritten.node.id, original.id);
    assert_eq!(overwritten.node.version, 2);
    assert_eq!(overwritten.node.name, "report.txt");

    let mut opened = service
        .open_file(owner, NodeSpace::Default, &original.id, None)
        .await
        .unwrap();
    let mut bytes = Vec::new();
    opened.reader.read_to_end(&mut bytes).await.unwrap();
    assert_eq!(bytes, b"charlie");

    let same_content = service
        .initialize_upload(
            owner,
            NodeSpace::Default,
            NewUpload {
                parent_id: None,
                name: "report.txt".to_string(),
                size_bytes: 7,
                mime_type: "text/plain".to_string(),
                chunk_size: None,
            },
        )
        .await
        .unwrap();
    service
        .stage_part(
            owner,
            NodeSpace::Default,
            &same_content.id,
            1,
            chunks(b"charlie"),
        )
        .await
        .unwrap();
    let same_check = service
        .check_upload(owner, NodeSpace::Default, &same_content.id)
        .await
        .unwrap();
    assert_eq!(
        same_check
            .content_duplicate
            .as_ref()
            .map(|node| node.id.as_str()),
        Some(original.id.as_str())
    );
    let reuse_overwrite = service
        .complete_upload(
            owner,
            NodeSpace::Default,
            &same_content.id,
            UploadConflictPolicy::Overwrite,
        )
        .await
        .unwrap();
    assert!(reuse_overwrite.blob_reused);
    assert!(reuse_overwrite.overwritten);
    assert_eq!(reuse_overwrite.node.version, 3);
    assert_eq!(blob_file_count(&directory), 3);

    let nodes = service
        .list_nodes(owner, NodeSpace::Default, None, None, None)
        .await
        .unwrap();
    assert_eq!(nodes.len(), 2);
    let user = service.authenticate_session(&auth.token).await.unwrap();
    assert_eq!(user.used_bytes, 12);
}

#[tokio::test]
async fn overwrite_never_replaces_a_folder() {
    let (service, _directory) = test_service(1_000_000).await;
    let auth = service
        .initialize_owner(InitializeOwner {
            username: "folder-owner".to_string(),
            password: "correct-horse".to_string(),
        })
        .await
        .unwrap();
    let owner = &auth.user.id;
    service
        .create_folder(owner, NodeSpace::Default, None, "blocked")
        .await
        .unwrap();
    let session = service
        .initialize_upload(
            owner,
            NodeSpace::Default,
            NewUpload {
                parent_id: None,
                name: "blocked".to_string(),
                size_bytes: 4,
                mime_type: "text/plain".to_string(),
                chunk_size: None,
            },
        )
        .await
        .unwrap();
    service
        .stage_part(owner, NodeSpace::Default, &session.id, 1, chunks(b"data"))
        .await
        .unwrap();
    let check = service
        .check_upload(owner, NodeSpace::Default, &session.id)
        .await
        .unwrap();
    assert!(check.name_conflict.is_some());
    assert!(check.overwrite_target.is_none());
    assert_eq!(check.suggested_name.as_deref(), Some("blocked (1)"));
    assert!(matches!(
        service
            .complete_upload(
                owner,
                NodeSpace::Default,
                &session.id,
                UploadConflictPolicy::Overwrite
            )
            .await,
        Err(AppError::Conflict(_))
    ));
    let kept = service
        .complete_upload(
            owner,
            NodeSpace::Default,
            &session.id,
            UploadConflictPolicy::KeepBoth,
        )
        .await
        .unwrap();
    assert!(kept.renamed);
    assert_eq!(kept.node.name, "blocked (1)");
}

#[tokio::test]
async fn dedup_never_crosses_private_and_default_spaces() {
    let (service, directory) = test_service(1_000_000).await;
    let auth = service
        .initialize_owner(InitializeOwner {
            username: "space-owner".to_string(),
            password: "correct-horse".to_string(),
        })
        .await
        .unwrap();
    let owner = &auth.user.id;
    let public = upload(&service, owner, None, "public.txt", "text/plain", b"bridge").await;

    let private_session = service
        .initialize_upload(
            owner,
            NodeSpace::Private,
            NewUpload {
                parent_id: None,
                name: "vault-copy.txt".to_string(),
                size_bytes: 6,
                mime_type: "text/plain".to_string(),
                chunk_size: None,
            },
        )
        .await
        .unwrap();
    service
        .stage_part(
            owner,
            NodeSpace::Private,
            &private_session.id,
            1,
            chunks(b"bridge"),
        )
        .await
        .unwrap();
    let private_check = service
        .check_upload(owner, NodeSpace::Private, &private_session.id)
        .await
        .unwrap();
    assert!(private_check.content_duplicate.is_none());
    let private_file = service
        .complete_upload(
            owner,
            NodeSpace::Private,
            &private_session.id,
            UploadConflictPolicy::Strict,
        )
        .await
        .unwrap();
    assert!(!private_file.blob_reused);
    assert_eq!(blob_file_count(&directory), 2);

    let private_duplicate = service
        .initialize_upload(
            owner,
            NodeSpace::Private,
            NewUpload {
                parent_id: None,
                name: "vault-copy-2.txt".to_string(),
                size_bytes: 6,
                mime_type: "text/plain".to_string(),
                chunk_size: None,
            },
        )
        .await
        .unwrap();
    service
        .stage_part(
            owner,
            NodeSpace::Private,
            &private_duplicate.id,
            1,
            chunks(b"bridge"),
        )
        .await
        .unwrap();
    let duplicate_check = service
        .check_upload(owner, NodeSpace::Private, &private_duplicate.id)
        .await
        .unwrap();
    assert_eq!(
        duplicate_check
            .content_duplicate
            .as_ref()
            .map(|node| node.id.as_str()),
        Some(private_file.node.id.as_str())
    );
    let reused = service
        .complete_upload(
            owner,
            NodeSpace::Private,
            &private_duplicate.id,
            UploadConflictPolicy::KeepBoth,
        )
        .await
        .unwrap();
    assert!(reused.blob_reused);
    assert_eq!(blob_file_count(&directory), 2);

    let default_duplicate = service
        .initialize_upload(
            owner,
            NodeSpace::Default,
            NewUpload {
                parent_id: None,
                name: "public-copy.txt".to_string(),
                size_bytes: 6,
                mime_type: "text/plain".to_string(),
                chunk_size: None,
            },
        )
        .await
        .unwrap();
    service
        .stage_part(
            owner,
            NodeSpace::Default,
            &default_duplicate.id,
            1,
            chunks(b"bridge"),
        )
        .await
        .unwrap();
    let default_check = service
        .check_upload(owner, NodeSpace::Default, &default_duplicate.id)
        .await
        .unwrap();
    assert_eq!(
        default_check
            .content_duplicate
            .as_ref()
            .map(|node| node.id.as_str()),
        Some(public.id.as_str())
    );
}

#[tokio::test]
async fn batch_copy_reuses_content_and_move_reports_item_conflicts() {
    let (service, directory) = test_service(10_000).await;
    let auth = service
        .initialize_owner(InitializeOwner {
            username: "owner".to_string(),
            password: "correct-horse".to_string(),
        })
        .await
        .unwrap();
    let owner = auth.user.id.as_str();
    let source = service
        .create_folder(owner, NodeSpace::Default, None, "Photos")
        .await
        .unwrap();
    let nested = service
        .create_folder(owner, NodeSpace::Default, Some(&source.id), "Summer")
        .await
        .unwrap();
    let original = upload(
        &service,
        owner,
        Some(&nested.id),
        "cover.jpg",
        "image/jpeg",
        b"same-image-bytes",
    )
    .await;

    let first = service
        .batch_copy_nodes(
            owner,
            NodeSpace::Default,
            std::slice::from_ref(&source.id),
            None,
        )
        .await
        .unwrap();
    assert!(first[0].success);
    let first_copy = first[0].node.as_ref().unwrap();
    assert_eq!(first_copy.name, "Photos (copy 1)");
    assert_ne!(first_copy.id, source.id);
    let copied_nested = service
        .list_nodes(owner, NodeSpace::Default, Some(&first_copy.id), None, None)
        .await
        .unwrap();
    assert_eq!(copied_nested.len(), 1);
    assert_ne!(copied_nested[0].id, nested.id);
    let copied_file = service
        .list_nodes(
            owner,
            NodeSpace::Default,
            Some(&copied_nested[0].id),
            None,
            None,
        )
        .await
        .unwrap();
    assert_eq!(copied_file.len(), 1);
    assert_ne!(copied_file[0].id, original.id);
    assert_eq!(blob_file_count(&directory), 1);
    let mut opened = service
        .open_file(owner, NodeSpace::Default, &copied_file[0].id, None)
        .await
        .unwrap();
    let mut copied_bytes = Vec::new();
    opened.reader.read_to_end(&mut copied_bytes).await.unwrap();
    assert_eq!(copied_bytes, b"same-image-bytes");

    let second = service
        .batch_copy_nodes(
            owner,
            NodeSpace::Default,
            std::slice::from_ref(&source.id),
            None,
        )
        .await
        .unwrap();
    assert_eq!(second[0].node.as_ref().unwrap().name, "Photos (copy 2)");

    let destination = service
        .create_folder(owner, NodeSpace::Default, None, "Archive")
        .await
        .unwrap();
    let moved = service
        .batch_move_nodes(
            owner,
            NodeSpace::Default,
            std::slice::from_ref(&nested.id),
            Some(&destination.id),
        )
        .await
        .unwrap();
    assert!(moved[0].success);
    assert_eq!(
        moved[0].node.as_ref().unwrap().parent_id.as_deref(),
        Some(destination.id.as_str())
    );

    let rejected = service
        .batch_copy_nodes(
            owner,
            NodeSpace::Default,
            std::slice::from_ref(&source.id),
            Some(&source.id),
        )
        .await
        .unwrap();
    assert!(!rejected[0].success);
    assert_eq!(rejected[0].error.as_ref().unwrap().code, "bad_request");
}

#[tokio::test]
async fn archive_manifest_keeps_tree_paths_and_excludes_hidden_subtrees() {
    let (service, _directory) = test_service(10_000).await;
    let auth = service
        .initialize_owner(InitializeOwner {
            username: "owner".to_string(),
            password: "correct-horse".to_string(),
        })
        .await
        .unwrap();
    let owner = auth.user.id.as_str();
    let root = service
        .create_folder(owner, NodeSpace::Default, None, "Trip")
        .await
        .unwrap();
    let empty = service
        .create_folder(owner, NodeSpace::Default, Some(&root.id), "Empty")
        .await
        .unwrap();
    let nested = service
        .create_folder(owner, NodeSpace::Default, Some(&root.id), "Photos")
        .await
        .unwrap();
    let file = upload(
        &service,
        owner,
        Some(&nested.id),
        "cover.jpg",
        "image/jpeg",
        b"cover",
    )
    .await;
    let hidden = service
        .create_folder(owner, NodeSpace::Default, Some(&root.id), ".图床")
        .await
        .unwrap();
    upload(
        &service,
        owner,
        Some(&hidden.id),
        "private.jpg",
        "image/jpeg",
        b"private",
    )
    .await;

    let archive = service
        .archive_manifest(owner, NodeSpace::Default, std::slice::from_ref(&root.id))
        .await
        .unwrap();
    assert_eq!(archive.filename, "Trip.zip");
    let paths = archive
        .entries
        .iter()
        .map(|entry| entry.path.as_str())
        .collect::<Vec<_>>();
    assert!(paths.contains(&"Trip"));
    assert!(paths.contains(&"Trip/Empty"));
    assert!(paths.contains(&"Trip/Photos/cover.jpg"));
    assert!(!paths.iter().any(|path| path.contains(".图床")));
    assert!(
        archive
            .entries
            .iter()
            .any(|entry| entry.node_id == empty.id)
    );
    assert!(archive.entries.iter().any(|entry| entry.node_id == file.id));

    let nested_archive = service
        .archive_manifest(
            owner,
            NodeSpace::Default,
            &[root.id.clone(), nested.id.clone()],
        )
        .await;
    assert!(matches!(nested_archive, Err(AppError::BadRequest(_))));
}
