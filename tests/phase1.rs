use std::sync::Arc;

use bytes::Bytes;
use futures_util::stream;
use rdrive_application::{
    AppConfig, AssetTrash, ChunkStream, CollectionInput, DeviceAssetInput, DirectoryPage,
    DriveService, InitializeOwner, NewUpload, SyncApplyResult, SyncMutation,
};
use rdrive_domain::{AppError, LOCAL_STORAGE_ID, NodeSpace, UploadConflictPolicy};
use rdrive_infra::{
    Argon2PasswordHasher, LocalBlobStore, LocalMediaProcessor, SqliteStore, StorageRouter,
    SystemClock,
};
use sha2::{Digest, Sha256};

struct TestContext {
    service: DriveService,
    store: Arc<SqliteStore>,
    path: std::path::PathBuf,
    _directory: tempfile::TempDir,
}

async fn context() -> TestContext {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("rdrive.db");
    let store = Arc::new(SqliteStore::connect(&path).await.unwrap());
    let local = Arc::new(
        LocalBlobStore::new(directory.path().join("objects"))
            .await
            .unwrap(),
    );
    let blobs = StorageRouter::new(local, LOCAL_STORAGE_ID, Vec::new()).unwrap();
    let service = DriveService::new(
        store.clone(),
        Arc::new(blobs),
        Arc::new(Argon2PasswordHasher),
        Arc::new(SystemClock),
        Arc::new(LocalMediaProcessor::new()),
        AppConfig {
            default_quota_bytes: 512 * 1024 * 1024,
            ..AppConfig::default()
        },
    );
    TestContext {
        service,
        store,
        path,
        _directory: directory,
    }
}

async fn owner(service: &DriveService) -> String {
    service
        .initialize_owner(InitializeOwner {
            username: "owner".to_string(),
            password: "correct-horse".to_string(),
        })
        .await
        .unwrap()
        .user
        .id
}

fn stream(bytes: &'static [u8]) -> ChunkStream {
    Box::pin(stream::iter(vec![Ok(Bytes::from_static(bytes))]))
}

async fn upload(
    service: &DriveService,
    owner_id: &str,
    parent_id: Option<&str>,
    name: &str,
    mime: &str,
    bytes: &'static [u8],
    policy: UploadConflictPolicy,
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
        .stage_part(owner_id, NodeSpace::Default, &session.id, 1, stream(bytes))
        .await
        .unwrap();
    service
        .complete_upload(owner_id, NodeSpace::Default, &session.id, policy)
        .await
        .unwrap()
        .node
}

#[tokio::test]
async fn directory_listing_is_complete_and_keyset_pagination_has_no_gaps() {
    let ctx = context().await;
    let owner_id = owner(&ctx.service).await;
    let mut expected = Vec::new();
    for index in 0..1005 {
        let node = ctx
            .service
            .create_folder(
                &owner_id,
                NodeSpace::Default,
                None,
                &format!("folder-{index:04}"),
            )
            .await
            .unwrap();
        expected.push(node.id);
    }
    ctx.service
        .create_folder(&owner_id, NodeSpace::Default, None, ".hidden")
        .await
        .unwrap();

    let all = ctx
        .service
        .list_nodes(&owner_id, NodeSpace::Default, None, None, None)
        .await
        .unwrap();
    assert_eq!(all.len(), 1005, "legacy listing must not silently truncate");

    let mut seen = std::collections::HashSet::new();
    let mut cursor = None;
    loop {
        let page = ctx
            .service
            .nodes_page(
                &owner_id,
                NodeSpace::Default,
                None,
                None,
                None,
                DirectoryPage {
                    after: cursor,
                    sort: "name".to_string(),
                    descending: false,
                    limit: 64,
                },
            )
            .await
            .unwrap();
        assert!(page.items.len() <= 64);
        for node in &page.items {
            assert!(seen.insert(node.id.clone()), "duplicate node in pagination");
            assert!(!node.name.starts_with('.'));
        }
        if page.has_more {
            cursor = page.next_cursor;
            assert!(cursor.is_some());
        } else {
            assert!(page.next_cursor.is_none());
            break;
        }
    }
    assert_eq!(seen.len(), expected.len());
    for id in expected {
        assert!(seen.contains(&id));
    }

    let invalid = ctx
        .service
        .nodes_page(
            &owner_id,
            NodeSpace::Default,
            None,
            None,
            None,
            DirectoryPage {
                after: Some("v1.invalid".to_string()),
                sort: "name".to_string(),
                descending: false,
                limit: 10,
            },
        )
        .await;
    assert!(matches!(invalid, Err(AppError::BadRequest(_))));
}

#[tokio::test]
async fn timeline_matches_visible_assets_and_local_day_boundaries() {
    let ctx = context().await;
    let owner_id = owner(&ctx.service).await;
    for (name, bytes) in [
        ("before.jpg", b"before".as_slice()),
        ("during.jpg", b"during".as_slice()),
        ("after.jpg", b"after".as_slice()),
        ("copy.jpg", b"during".as_slice()),
    ] {
        upload(
            &ctx.service,
            &owner_id,
            None,
            name,
            "image/jpeg",
            bytes,
            UploadConflictPolicy::Strict,
        )
        .await;
    }
    sqlx::query(
        "UPDATE media_assets SET capture_time = CASE (SELECT name FROM files WHERE id=media_assets.file_id)
         WHEN 'before.jpg' THEN '2025-03-01T04:59:59Z'
         WHEN 'during.jpg' THEN '2025-03-09T05:00:00+00:00'
         ELSE '2025-03-10T04:00:00+00:00' END",
    ).execute(ctx.store.pool()).await.unwrap();
    let zone = "America/New_York";
    let months = ctx
        .service
        .media_timeline(&owner_id, "photo", zone, None)
        .await
        .unwrap();
    assert_eq!(
        months
            .iter()
            .map(|item| (item.period.as_str(), item.count))
            .collect::<Vec<_>>(),
        [("2025-03", 2), ("2025-02", 1)]
    );
    let days = ctx
        .service
        .media_timeline(&owner_id, "photo", zone, Some("2025-03"))
        .await
        .unwrap();
    assert_eq!(days.len(), 2);
    assert_eq!(days[1].period, "2025-03-09");
    assert_eq!(days[1].to + chrono::Duration::nanoseconds(1), days[0].from);
    assert_eq!(days[0].from - days[1].from, chrono::Duration::hours(23));
    for bucket in days.iter().chain(&months) {
        let filter = rdrive_domain::MediaSearchFilter {
            asset_kind: Some("photo".into()),
            from: Some(bucket.from),
            to: Some(bucket.to),
            ..Default::default()
        };
        let page = ctx
            .service
            .media_cursor_page(&owner_id, &filter, 0, None, 100, true)
            .await
            .unwrap();
        assert_eq!(page.items.len() as i64, bucket.count);
    }
    assert!(
        ctx.service
            .media_timeline(&owner_id, "video", zone, None)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        ctx.service
            .media_timeline("another-owner", "photo", zone, None)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        ctx.service
            .media_timeline(&owner_id, "photo", "Unknown/Zone", None)
            .await
            .is_err()
    );
    assert!(
        ctx.service
            .media_timeline(&owner_id, "photo", zone, Some("2025-13"))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn media_cursor_keeps_ties_and_ignores_reference_timestamp_changes() {
    let ctx = context().await;
    let owner_id = owner(&ctx.service).await;
    for (name, bytes) in [
        ("first.jpg", b"first".as_slice()),
        ("second.jpg", b"second".as_slice()),
        ("third.jpg", b"third".as_slice()),
    ] {
        upload(
            &ctx.service,
            &owner_id,
            None,
            name,
            "image/jpeg",
            bytes,
            UploadConflictPolicy::Strict,
        )
        .await;
    }
    sqlx::query("UPDATE media_assets SET capture_time = NULL, created_at = '2025-01-01T00:00:00Z'")
        .execute(ctx.store.pool())
        .await
        .unwrap();
    let filter = rdrive_domain::MediaSearchFilter::default();
    let mut expected: Vec<String> = sqlx::query_scalar("SELECT id FROM media_assets ORDER BY id")
        .fetch_all(ctx.store.pool())
        .await
        .unwrap();
    assert_eq!(expected.len(), 3);
    let mut cursor = None;
    while let Some(expected_id) = expected.pop() {
        let page = ctx
            .service
            .media_cursor_page(&owner_id, &filter, 0, cursor.as_deref(), 1, true)
            .await
            .unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].asset_id, expected_id);
        assert_eq!(page.has_more, !expected.is_empty());
        cursor = page.next_cursor;
        sqlx::query("UPDATE nodes SET created_at='2099-01-01T00:00:00Z' WHERE kind='file'")
            .execute(ctx.store.pool())
            .await
            .unwrap();
    }
    assert!(cursor.is_none());
}

#[tokio::test]
async fn asset_collection_removal_and_selected_reference_trash() {
    let ctx = context().await;
    let owner_id = owner(&ctx.service).await;
    let first = upload(
        &ctx.service,
        &owner_id,
        None,
        "first.jpg",
        "image/jpeg",
        b"identical-image",
        UploadConflictPolicy::Strict,
    )
    .await;
    let second = upload(
        &ctx.service,
        &owner_id,
        None,
        "second.jpg",
        "image/jpeg",
        b"identical-image",
        UploadConflictPolicy::Strict,
    )
    .await;
    assert_ne!(first.id, second.id);

    let media = ctx
        .service
        .list_media(&owner_id, Some("photo"))
        .await
        .unwrap();
    assert_eq!(media.len(), 1, "deduplicated content is one media asset");
    let asset_id = media[0].id.clone();
    let references = ctx
        .service
        .asset_references(&owner_id, &asset_id)
        .await
        .unwrap();
    assert_eq!(references.references.len(), 2);
    assert!(
        references
            .references
            .iter()
            .all(|item| item.role == "original")
    );

    let collection = ctx
        .service
        .create_collection(
            &owner_id,
            CollectionInput {
                name: "Trip".to_string(),
                description: String::new(),
            },
        )
        .await
        .unwrap();
    ctx.service
        .collection_asset(&owner_id, &collection.id, &asset_id, true)
        .await
        .unwrap();
    assert_eq!(
        ctx.service
            .list_collection_items(&owner_id, &collection.id)
            .await
            .unwrap()
            .len(),
        1
    );

    let stale = ctx
        .service
        .trash_asset(
            &owner_id,
            &AssetTrash {
                asset_id: asset_id.clone(),
                revision: "stale".to_string(),
                node_ids: vec![first.id.clone()],
            },
        )
        .await;
    assert!(matches!(stale, Err(AppError::Conflict(_))));

    ctx.service
        .trash_asset(
            &owner_id,
            &AssetTrash {
                asset_id: asset_id.clone(),
                revision: references.revision.clone(),
                node_ids: vec![first.id.clone()],
            },
        )
        .await
        .unwrap();
    let remaining = ctx
        .service
        .asset_references(&owner_id, &asset_id)
        .await
        .unwrap();
    assert_eq!(remaining.references.len(), 1);
    assert_eq!(remaining.references[0].node_id, second.id);
    assert_eq!(
        ctx.service
            .list_collection_items(&owner_id, &collection.id)
            .await
            .unwrap()
            .len(),
        1,
        "collection membership survives while another visible reference exists"
    );

    ctx.service
        .trash_asset(
            &owner_id,
            &AssetTrash {
                asset_id: asset_id.clone(),
                revision: remaining.revision,
                node_ids: vec![second.id.clone()],
            },
        )
        .await
        .unwrap();
    assert!(matches!(
        ctx.service.asset_references(&owner_id, &asset_id).await,
        Err(AppError::NotFound(_))
    ));
    assert!(
        ctx.service
            .list_collection_items(&owner_id, &collection.id)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn sync_snapshot_is_frozen_paginated_and_expires() {
    let ctx = context().await;
    let owner_id = owner(&ctx.service).await;
    let mut folder_ids = Vec::new();
    for index in 0..203 {
        let name = format!("snapshot-{index}");
        folder_ids.push(
            ctx.service
                .create_folder(&owner_id, NodeSpace::Default, None, &name)
                .await
                .unwrap()
                .id,
        );
    }
    let image = upload(
        &ctx.service,
        &owner_id,
        None,
        "photo.jpg",
        "image/jpeg",
        b"snapshot-photo",
        UploadConflictPolicy::Strict,
    )
    .await;
    let asset_id = ctx.service.list_media(&owner_id, None).await.unwrap()[0]
        .id
        .clone();
    let collection = ctx
        .service
        .create_collection(
            &owner_id,
            CollectionInput {
                name: "Snapshot".to_string(),
                description: String::new(),
            },
        )
        .await
        .unwrap();
    ctx.service
        .collection_asset(&owner_id, &collection.id, &asset_id, true)
        .await
        .unwrap();

    let session = ctx
        .service
        .register_device(
            &owner_id,
            "Pixel".to_string(),
            "android".to_string(),
            "0.3.0".to_string(),
        )
        .await
        .unwrap();
    let device = ctx
        .service
        .authenticate_device(&session.token)
        .await
        .unwrap();
    let first = ctx
        .service
        .sync_bootstrap_page(&device, None, None, 37)
        .await
        .unwrap();
    assert!(first.has_more);
    let snapshot_id = first.snapshot_id.clone();
    let high_water = first.high_water;
    let mut node_ids = std::collections::HashSet::new();
    let mut collection_count = 0;
    let mut member_count = 0;
    let mut page = first;

    let after_snapshot = ctx
        .service
        .create_folder(
            &owner_id,
            NodeSpace::Default,
            None,
            "created-during-snapshot",
        )
        .await
        .unwrap();
    ctx.service
        .update_node(
            &owner_id,
            NodeSpace::Default,
            &folder_ids[0],
            Some("renamed-during-snapshot"),
            None,
        )
        .await
        .unwrap();

    loop {
        for node in &page.nodes {
            assert!(node_ids.insert(node.id.clone()));
            assert_ne!(node.name, "created-during-snapshot");
            assert_ne!(node.name, "renamed-during-snapshot");
        }
        collection_count += page.collections.len();
        member_count += page.members.len();
        if let Some(cursor) = page.next_cursor.clone() {
            page = ctx
                .service
                .sync_bootstrap_page(&device, Some(&snapshot_id), Some(&cursor), 37)
                .await
                .unwrap();
        } else {
            break;
        }
    }
    assert_eq!(node_ids.len(), folder_ids.len() + 1);
    assert!(folder_ids.iter().all(|id| node_ids.contains(id)));
    assert!(node_ids.contains(&image.id));
    assert_eq!(collection_count, 1);
    assert_eq!(member_count, 1);
    assert!(!node_ids.contains(&after_snapshot.id));

    let delta = ctx
        .service
        .sync_delta(&device, high_water, 200)
        .await
        .unwrap();
    assert!(delta.cursor > high_water);
    assert!(
        delta
            .changes
            .iter()
            .any(|change| change.entity_id == after_snapshot.id)
    );

    let wrong_cursor = ctx
        .service
        .sync_bootstrap_page(&device, Some(&snapshot_id), Some("v2.other.0"), 2)
        .await;
    assert!(matches!(wrong_cursor, Err(AppError::BadRequest(_))));

    let references = ctx
        .service
        .asset_references(&owner_id, &asset_id)
        .await
        .unwrap();
    ctx.service
        .trash_asset(
            &owner_id,
            &AssetTrash {
                asset_id,
                revision: references.revision,
                node_ids: vec![image.id],
            },
        )
        .await
        .unwrap();
    let refreshed = ctx
        .service
        .sync_bootstrap_page(&device, None, None, 500)
        .await
        .unwrap();
    assert_eq!(refreshed.collections[0].item_count, 0);
    assert!(refreshed.members.is_empty());

    let other_store = SqliteStore::connect(&ctx.path).await.unwrap();
    sqlx::query("UPDATE sync_snapshots SET expires_at = ? WHERE id = ?")
        .bind(chrono::Utc::now() - chrono::Duration::hours(1))
        .bind(&refreshed.snapshot_id)
        .execute(other_store.pool())
        .await
        .unwrap();
    let expired = ctx
        .service
        .sync_bootstrap_page(
            &device,
            Some(&refreshed.snapshot_id),
            Some("v2.missing.0"),
            2,
        )
        .await;
    assert!(matches!(expired, Err(AppError::ResyncRequired(_))));
}

#[tokio::test]
async fn restore_original_info_matches_current_bytes_and_excludes_trash() {
    let ctx = context().await;
    let owner_id = owner(&ctx.service).await;
    let bytes = b"restore-photo";
    let node = upload(
        &ctx.service,
        &owner_id,
        None,
        "restore.jpg",
        "image/jpeg",
        bytes,
        UploadConflictPolicy::Strict,
    )
    .await;
    let original = ctx
        .service
        .original_info(&owner_id, &node.id)
        .await
        .unwrap();
    assert_eq!(original.blob.size_bytes, bytes.len() as i64);
    assert_eq!(
        original.blob.checksum_sha256,
        hex::encode(Sha256::digest(bytes))
    );
    assert!(
        ctx.service
            .original_info("another-owner", &node.id)
            .await
            .is_err()
    );
    ctx.service
        .trash_nodes(
            &owner_id,
            NodeSpace::Default,
            std::slice::from_ref(&node.id),
        )
        .await
        .unwrap();
    assert!(
        ctx.service
            .original_info(&owner_id, &node.id)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn device_assets_are_deduplicated_by_content_and_report_cloud_missing() {
    let ctx = context().await;
    let owner_id = owner(&ctx.service).await;
    let bytes: &'static [u8] = b"device-asset-photo";
    upload(
        &ctx.service,
        &owner_id,
        None,
        "photo.jpg",
        "image/jpeg",
        bytes,
        UploadConflictPolicy::Strict,
    )
    .await;
    let asset = ctx.service.list_media(&owner_id, None).await.unwrap()[0]
        .id
        .clone();
    let checksum = hex::encode(Sha256::digest(bytes));
    let input = |local_asset_id: &str| DeviceAssetInput {
        library_id: "library-1".to_string(),
        local_asset_id: local_asset_id.to_string(),
        asset_id: None,
        motion_asset_id: None,
        source_album: Some("Camera".to_string()),
        original_name: Some("IMG_0001.jpg".to_string()),
        source_modified_at: None,
        checksum_sha256: checksum.clone(),
        size_bytes: bytes.len() as i64,
        live_photo: false,
    };

    let first_session = ctx
        .service
        .register_device(
            &owner_id,
            "Phone A".to_string(),
            "android".to_string(),
            "0.3.0".to_string(),
        )
        .await
        .unwrap();
    let first_device = ctx
        .service
        .authenticate_device(&first_session.token)
        .await
        .unwrap();
    let status = ctx
        .service
        .reconcile_device_assets(&first_device, &[input("local-a")])
        .await
        .unwrap();
    assert_eq!(status[0].status, "uploaded");
    assert_eq!(status[0].asset_id.as_deref(), Some(asset.as_str()));

    let second_session = ctx
        .service
        .register_device(
            &owner_id,
            "Phone B".to_string(),
            "android".to_string(),
            "0.3.0".to_string(),
        )
        .await
        .unwrap();
    let second_device = ctx
        .service
        .authenticate_device(&second_session.token)
        .await
        .unwrap();
    let status = ctx
        .service
        .reconcile_device_assets(&second_device, &[input("local-b")])
        .await
        .unwrap();
    assert_eq!(status[0].status, "uploaded");
    assert_eq!(status[0].asset_id.as_deref(), Some(asset.as_str()));
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM device_assets WHERE asset_id = ?")
        .bind(&asset)
        .fetch_one(ctx.store.pool())
        .await
        .unwrap();
    assert_eq!(rows, 2, "each device keeps its own source mapping");

    let references = ctx
        .service
        .asset_references(&owner_id, &asset)
        .await
        .unwrap();
    ctx.service
        .trash_asset(
            &owner_id,
            &AssetTrash {
                asset_id: asset.clone(),
                revision: references.revision,
                node_ids: references
                    .references
                    .iter()
                    .map(|item| item.node_id.clone())
                    .collect(),
            },
        )
        .await
        .unwrap();
    let status = ctx
        .service
        .reconcile_device_assets(&first_device, &[input("local-a")])
        .await
        .unwrap();
    assert_eq!(status[0].status, "cloud_missing");
    assert!(status[0].asset_id.is_none());

    let unknown = DeviceAssetInput {
        checksum_sha256: "0".repeat(64),
        local_asset_id: "unknown".to_string(),
        ..input("unused")
    };
    let status = ctx
        .service
        .reconcile_device_assets(&first_device, &[unknown])
        .await
        .unwrap();
    assert_eq!(status[0].status, "pending");
}

#[tokio::test]
async fn protocol_two_mutations_replay_original_result_and_guard_key_reuse() {
    let ctx = context().await;
    let owner_id = owner(&ctx.service).await;
    let session = ctx
        .service
        .register_device(
            &owner_id,
            "Sync Phone".to_string(),
            "android".to_string(),
            "0.3.0".to_string(),
        )
        .await
        .unwrap();
    let device = ctx
        .service
        .authenticate_device(&session.token)
        .await
        .unwrap();
    let mutation = SyncMutation {
        mutation_id: "m-1".to_string(),
        operation: "create_folder".to_string(),
        node_id: "client-node-1".to_string(),
        parent_id: None,
        name: Some("Offline Folder".to_string()),
        base_version: None,
    };
    let results = ctx
        .service
        .sync_results(&device, std::slice::from_ref(&mutation), true)
        .await
        .unwrap();
    assert!(matches!(results[0].0, SyncApplyResult::Applied { .. }));
    assert!(!results[0].1);

    let replay = ctx
        .service
        .sync_results(&device, std::slice::from_ref(&mutation), true)
        .await
        .unwrap();
    match &replay[0].0 {
        SyncApplyResult::Applied { node } => assert_eq!(node.id, "client-node-1"),
        other => panic!("expected applied replay, got {other:?}"),
    }
    assert!(replay[0].1);

    let reused = SyncMutation {
        mutation_id: "m-1".to_string(),
        name: Some("Different".to_string()),
        ..mutation
    };
    let rejected = ctx
        .service
        .sync_results(&device, &[reused], true)
        .await
        .unwrap();
    assert!(matches!(
        &rejected[0].0,
        SyncApplyResult::Rejected { code, .. } if code == "idempotency_key_reused"
    ));
    assert!(!rejected[0].1);
}
