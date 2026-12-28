use std::sync::Arc;

use axum::{
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode, header},
};
use rdrive_application::{AppConfig, DriveService};
use rdrive_domain::LOCAL_STORAGE_ID;
use rdrive_http::{HttpOptions, build_router};
use rdrive_infra::{
    Argon2PasswordHasher, LocalBlobStore, LocalMediaProcessor, SqliteStore, StorageRouter,
    SystemClock,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tower::ServiceExt;

async fn app() -> axum::Router {
    let directory = tempfile::tempdir().unwrap().keep();
    let store = SqliteStore::connect(directory.join("rdrive.db"))
        .await
        .unwrap();
    let local = Arc::new(
        LocalBlobStore::new(directory.join("objects"))
            .await
            .unwrap(),
    );
    let blobs = StorageRouter::new(local, LOCAL_STORAGE_ID, Vec::new()).unwrap();
    let service = Arc::new(DriveService::new(
        Arc::new(store),
        Arc::new(blobs),
        Arc::new(Argon2PasswordHasher),
        Arc::new(SystemClock),
        Arc::new(LocalMediaProcessor::new()),
        AppConfig::default(),
    ));
    build_router(
        service,
        HttpOptions {
            web_dir: directory.join("missing-web"),
            ..HttpOptions::default()
        },
    )
}

async fn json(response: axum::response::Response) -> Value {
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

async fn request(
    app: &axum::Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> axum::response::Response {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let body = if let Some(value) = body {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
        Body::from(value.to_string())
    } else {
        Body::empty()
    };
    app.clone()
        .oneshot(builder.body(body).unwrap())
        .await
        .unwrap()
}

async fn initialize(app: &axum::Router) -> String {
    let response = request(
        app,
        Method::POST,
        "/api/v1/auth/initialize",
        None,
        Some(json!({"username": "sync-owner", "password": "correct-horse"})),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    json(response).await["token"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn site_settings_apply_to_new_uploads_and_reset_to_deployment_values() {
    let app = app().await;
    let path = "/api/v1/admin/settings/site";
    let public = "/api/v1/site";
    let title = json(request(&app, Method::GET, public, None, None).await).await;
    assert_eq!(title, json!({"title":"RDrive"}));
    for method in [Method::GET, Method::PUT] {
        let response = request(&app, method, path, None, Some(json!({}))).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }
    let session = initialize(&app).await;
    let token = Some(session.as_str());
    let initial = json(request(&app, Method::GET, path, token, None).await).await;
    let input = json!({
        "title": "  私人云盘 & 相册  ",
        "default_chunk_size": 131072,
        "max_part_size": 262144,
        "max_media_bytes": 200000
    });
    let response = request(&app, Method::PUT, path, token, Some(input)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let saved = json(response).await;
    assert_eq!(saved["overrides"]["max_media_bytes"], 200000);
    assert_eq!(
        json(request(&app, Method::GET, public, None, None).await).await,
        json!({"title":"私人云盘 & 相册"})
    );
    for invalid in [
        json!({"title":"  "}),
        json!({"icon":"https://example.com"}),
        json!({"default_chunk_size":65535}),
        json!({"max_part_size":65536}),
        json!({"max_avatar_bytes":-1}),
        json!({"max_media_bytes":-1}),
    ] {
        let response = request(&app, Method::PUT, path, token, Some(invalid)).await;
        assert!(response.status().is_client_error());
    }
    assert_eq!(
        json(request(&app, Method::GET, path, token, None).await).await,
        saved
    );
    let limits = json(request(&app, Method::GET, "/api/v1/capabilities", None, None).await).await;
    for key in ["default_chunk_size", "max_part_size", "max_media_bytes"] {
        assert_eq!(limits["limits"][key], saved["overrides"][key]);
    }
    let upload = |name: &str, chunk: Option<i64>| {
        json!({
            "name": name, "size_bytes": 300000, "mime_type":"text/plain", "chunk_size":chunk
        })
    };
    for (name, mime) in [
        ("photo.JPG", "application/octet-stream"),
        ("track", "audio/mpeg"),
        ("clip.mp4", "text/plain"),
    ] {
        let mut body = upload(name, None);
        body["mime_type"] = json!(mime);
        let blocked = request(&app, Method::POST, "/api/v1/uploads", token, Some(body)).await;
        assert_eq!(blocked.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }
    let first = json(
        request(
            &app,
            Method::POST,
            "/api/v1/uploads",
            token,
            Some(upload("one.txt", None)),
        )
        .await,
    )
    .await;
    assert_eq!(first["chunk_size"], 131072);
    let second = json(
        request(
            &app,
            Method::POST,
            "/api/v1/uploads",
            token,
            Some(upload("two.txt", Some(500000))),
        )
        .await,
    )
    .await;
    assert_eq!(second["chunk_size"], 262144);
    let smaller = json!({"default_chunk_size":65536, "max_part_size":65536});
    let result = request(&app, Method::PUT, path, token, Some(smaller)).await;
    assert_eq!(result.status(), StatusCode::OK);
    let part = Request::builder()
        .method(Method::PUT)
        .uri(format!(
            "/api/v1/uploads/{}/parts/1",
            first["id"].as_str().unwrap()
        ))
        .header(header::AUTHORIZATION, format!("Bearer {session}"))
        .body(Body::from(vec![0; 131072]))
        .unwrap();
    assert_eq!(
        app.clone().oneshot(part).await.unwrap().status(),
        StatusCode::OK
    );
    let reset = request(&app, Method::PUT, path, token, Some(json!({}))).await;
    assert_eq!(json(reset).await, initial);
    let unlimited = request(
        &app,
        Method::POST,
        "/api/v1/uploads",
        token,
        Some(upload("clip.mp4", None)),
    )
    .await;
    assert_eq!(unlimited.status(), StatusCode::OK);
    assert_eq!(
        json(request(&app, Method::GET, public, None, None).await).await,
        title
    );
}

async fn upload_file(
    app: &axum::Router,
    token: &str,
    name: &str,
    mime_type: &str,
    bytes: &[u8],
) -> Value {
    let response = request(
        app,
        Method::POST,
        "/api/v1/uploads",
        Some(token),
        Some(json!({
            "parent_id": null,
            "name": name,
            "size_bytes": bytes.len(),
            "mime_type": mime_type
        })),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let session = json(response).await;
    let upload_id = session["id"].as_str().unwrap();

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!("/api/v1/uploads/{upload_id}/parts/1"))
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::from(bytes.to_vec()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let response = request(
        app,
        Method::POST,
        &format!("/api/v1/uploads/{upload_id}/complete"),
        Some(token),
        None,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    json(response).await
}

#[tokio::test]
async fn phase4_media_search_stacks_duplicates_and_discovery_endpoints_work() {
    let app = app().await;
    let token = initialize(&app).await;
    upload_file(&app, &token, "IMG_1001.JPG", "image/jpeg", b"jpeg-preview").await;
    upload_file(
        &app,
        &token,
        "IMG_1001.DNG",
        "image/x-adobe-dng",
        b"raw-negative",
    )
    .await;
    upload_file(&app, &token, "duplicate-a.jpg", "image/jpeg", b"same-bytes").await;
    upload_file(&app, &token, "duplicate-b.jpg", "image/jpeg", b"same-bytes").await;

    let search = json(
        request(
            &app,
            Method::GET,
            "/api/v1/media?q=img_1001&limit=10",
            Some(&token),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(search["items"].as_array().unwrap().len(), 2);
    assert_eq!(search["has_more"], false);

    let location_only = json(
        request(
            &app,
            Method::GET,
            "/api/v1/media?has_location=true&limit=10",
            Some(&token),
            None,
        )
        .await,
    )
    .await;
    assert!(location_only["items"].as_array().unwrap().is_empty());

    let stacks = json(
        request(
            &app,
            Method::GET,
            "/api/v1/media/stacks",
            Some(&token),
            None,
        )
        .await,
    )
    .await;
    let raw_stack = stacks["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|stack| stack["kind"] == "raw")
        .expect("RAW+JPEG stack");
    assert_eq!(raw_stack["items"].as_array().unwrap().len(), 2);

    let duplicates = json(
        request(
            &app,
            Method::GET,
            "/api/v1/media/duplicates",
            Some(&token),
            None,
        )
        .await,
    )
    .await;
    let groups = duplicates["items"].as_array().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0]["items"].as_array().unwrap().len(), 2);
    assert!(groups[0]["reclaimable_bytes"].as_i64().unwrap() > 0);

    let alias_search = json(
        request(
            &app,
            Method::GET,
            "/api/v1/media?q=duplicate-b&limit=10",
            Some(&token),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(alias_search["items"].as_array().unwrap().len(), 1);

    let map = json(
        request(
            &app,
            Method::GET,
            "/api/v1/media/map?zoom=5",
            Some(&token),
            None,
        )
        .await,
    )
    .await;
    assert!(map["clusters"].as_array().unwrap().is_empty());

    let memories = json(
        request(
            &app,
            Method::GET,
            "/api/v1/media/memories",
            Some(&token),
            None,
        )
        .await,
    )
    .await;
    assert!(memories["items"].is_array());
}

#[tokio::test]
async fn instance_id_is_stable_and_media_support_pagination_reconcile_and_device_register() {
    let app = app().await;
    let health = json(request(&app, Method::GET, "/api/v1/health", None, None).await).await;
    let instance_id = health["instance_id"].as_str().unwrap().to_string();
    assert!(instance_id.starts_with("srv_"));
    let capabilities =
        json(request(&app, Method::GET, "/api/v1/capabilities", None, None).await).await;
    assert_eq!(capabilities["instance_id"], instance_id);
    assert_eq!(capabilities["sync_protocol_version"], 1);

    let token = initialize(&app).await;
    let first = upload_file(&app, &token, "one.jpg", "image/jpeg", b"one").await;
    let second = upload_file(&app, &token, "two.jpg", "image/jpeg", b"two").await;
    let third = upload_file(&app, &token, "three.jpg", "image/jpeg", b"three").await;
    let first_id = first["node"]["id"].as_str().unwrap();
    let second_id = second["node"]["id"].as_str().unwrap();

    let response = request(
        &app,
        Method::GET,
        "/api/v1/media?limit=2",
        Some(&token),
        None,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let page = json(response).await;
    assert_eq!(page["items"].as_array().unwrap().len(), 2);
    assert_eq!(page["has_more"], true);
    let cursor = page["next_cursor"].as_str().unwrap();
    let next = json(
        request(
            &app,
            Method::GET,
            &format!("/api/v1/media?limit=2&cursor={cursor}"),
            Some(&token),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(next["items"].as_array().unwrap().len(), 1);
    assert_eq!(next["has_more"], false);
    assert!(third["node"]["id"].is_string());

    let response = request(
        &app,
        Method::DELETE,
        &format!("/api/v1/nodes/{second_id}"),
        Some(&token),
        None,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let reconciled = json(
        request(
            &app,
            Method::POST,
            "/api/v1/media/reconcile",
            Some(&token),
            Some(json!({"node_ids": [first_id, second_id]})),
        )
        .await,
    )
    .await;
    assert_eq!(reconciled["active_ids"], json!([first_id]));
    assert_eq!(reconciled["missing_ids"], json!([second_id]));

    let response = request(
        &app,
        Method::POST,
        "/api/v1/devices/register",
        Some(&token),
        Some(json!({
            "name": "Pixel 9",
            "platform": "android",
            "app_version": "0.2.0"
        })),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let session = json(response).await;
    let device_token = session["token"].as_str().unwrap();
    let me = json(
        request(
            &app,
            Method::GET,
            "/api/v1/auth/me",
            Some(device_token),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(me["kind"], "device");
}

#[tokio::test]
async fn upload_plan_reuses_content_and_live_photo_finalize_links_image_and_motion() {
    let app = app().await;
    let token = initialize(&app).await;
    let content = b"planned-content";
    let checksum = hex::encode(Sha256::digest(content));
    let plan_body = json!({
        "parent_id": null,
        "name": "plan.jpg",
        "size_bytes": content.len(),
        "mime_type": "image/jpeg",
        "checksum_sha256": checksum
    });
    let response = request(
        &app,
        Method::POST,
        "/api/v1/uploads/plan",
        Some(&token),
        Some(plan_body.clone()),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let plan = json(response).await;
    assert_eq!(plan["mode"], "upload");
    let upload_id = plan["upload_session"]["id"].as_str().unwrap().to_string();
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!("/api/v1/uploads/{upload_id}/parts/1"))
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::from(content.to_vec()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let response = request(
        &app,
        Method::POST,
        &format!("/api/v1/uploads/{upload_id}/complete"),
        Some(&token),
        None,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let reused = json(
        request(
            &app,
            Method::POST,
            "/api/v1/uploads/plan",
            Some(&token),
            Some(json!({
                "parent_id": null,
                "name": "plan-copy.jpg",
                "size_bytes": content.len(),
                "mime_type": "image/jpeg",
                "checksum_sha256": checksum
            })),
        )
        .await,
    )
    .await;
    assert_eq!(reused["mode"], "reuse");

    let image = upload_file(&app, &token, "live.HEIC", "image/heic", b"image-part").await;
    let motion = upload_file(&app, &token, "live.MOV", "video/quicktime", b"motion-part").await;
    let image_id = image["node"]["id"].as_str().unwrap();
    let motion_id = motion["node"]["id"].as_str().unwrap();
    let response = request(
        &app,
        Method::POST,
        "/api/v1/media/live-photo/finalize",
        Some(&token),
        Some(json!({
            "image_node_id": image_id,
            "motion_node_id": motion_id
        })),
    )
    .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let response = request(
        &app,
        Method::POST,
        "/api/v1/media/live-photo/finalize",
        Some(&token),
        Some(json!({
            "image_node_id": image_id,
            "motion_node_id": image_id
        })),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}
