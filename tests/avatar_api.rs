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

async fn initialize(app: &axum::Router) -> String {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/auth/initialize")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"username": "avatar-owner", "password": "correct-horse"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    json(response).await["token"].as_str().unwrap().to_string()
}

fn avatar_request(token: &str, bytes: &[u8], content_type: &str) -> Request<Body> {
    let boundary = "----rdrive-avatar-boundary";
    let mut body = Vec::new();
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"avatar\"\r\nContent-Type: {content_type}\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    Request::builder()
        .method(Method::PUT)
        .uri("/api/v1/auth/avatar")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(body))
        .unwrap()
}

#[tokio::test]
async fn avatar_limit_is_not_editable_in_site_settings() {
    let app = app().await;
    let token = initialize(&app).await;
    let image = b"\x89PNG\r\n\x1a\nrdrive-avatar-test";
    let request = Request::builder()
        .method(Method::PUT)
        .uri("/api/v1/admin/settings/site")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({"max_avatar_bytes":8}).to_string()))
        .unwrap();
    assert_eq!(
        app.clone().oneshot(request).await.unwrap().status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let response = app
        .oneshot(avatar_request(&token, image, "image/png"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn avatar_is_isolated_from_drive_files_and_media() {
    let app = app().await;
    let token = initialize(&app).await;
    let image = b"\x89PNG\r\n\x1a\nrdrive-avatar-test";

    let response = app
        .clone()
        .oneshot(avatar_request(&token, image, "image/png"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let uploaded = json(response).await;
    assert!(uploaded["user"]["avatar_updated_at"].is_string());

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/auth/avatar")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "image/png");
    let bytes = to_bytes(response.into_body(), 1024).await.unwrap();
    assert_eq!(&bytes[..], image);

    let nodes = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/nodes")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(nodes.status(), StatusCode::OK);
    assert_eq!(json(nodes).await["items"].as_array().unwrap().len(), 0);

    let media = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/media")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(media.status(), StatusCode::OK);
    assert_eq!(json(media).await["items"].as_array().unwrap().len(), 0);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri("/api/v1/auth/avatar")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(json(response).await["user"]["avatar_updated_at"].is_null());

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/auth/avatar")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn avatar_rejects_unsupported_content() {
    let app = app().await;
    let token = initialize(&app).await;
    let response = app
        .oneshot(avatar_request(&token, b"not an image", "image/png"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}
