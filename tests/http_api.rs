use std::sync::Arc;

use axum::{
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode, header},
};
use rdrive_application::{AppConfig, DriveService};
use rdrive_http::{HttpOptions, build_router};
use rdrive_infra::{
    Argon2PasswordHasher, LocalBlobStore, LocalMediaProcessor, SqliteStore, SystemClock,
};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn app() -> axum::Router {
    let directory = tempfile::tempdir().unwrap().keep();
    let store = SqliteStore::connect(directory.join("rdrive.db"))
        .await
        .unwrap();
    let blobs = LocalBlobStore::new(directory.join("objects"))
        .await
        .unwrap();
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

#[tokio::test]
async fn http_transport_supports_stream_range_share_and_etag() {
    let app = app().await;
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/auth/initialize")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"username": "httpowner", "password": "correct-horse"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let auth = json(response).await;
    let token = auth["token"].as_str().unwrap().to_string();

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/uploads")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "parent_id": null,
                        "name": "stream.txt",
                        "size_bytes": 11,
                        "mime_type": "text/plain"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let upload = json(response).await;
    let upload_id = upload["id"].as_str().unwrap();
    assert_eq!(upload["part_count"], 1);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!("/api/v1/uploads/{upload_id}/parts/1"))
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::from("hello world"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/api/v1/uploads/{upload_id}/check"))
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let check = json(response).await;
    assert!(check["name_conflict"].is_null());
    assert!(check["content_duplicate"].is_null());
    assert_eq!(check["checksum_sha256"].as_str().unwrap().len(), 64);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/api/v1/uploads/{upload_id}/complete"))
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let completed = json(response).await;
    assert_eq!(completed["blob_reused"], false);
    let node_id = completed["node"]["id"].as_str().unwrap();

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/nodes/{node_id}/content"))
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::RANGE, "bytes=0-4")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(response.headers()["content-range"], "bytes 0-4/11");
    let bytes = to_bytes(response.into_body(), 1024).await.unwrap();
    assert_eq!(&bytes[..], b"hello");

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/shares")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "node_id": node_id,
                        "password": "shared-secret",
                        "expires_at": null,
                        "max_views": 10,
                        "max_downloads": 10,
                        "permissions": ["preview", "download"]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let share = json(response).await;
    assert!(share.get("password_hash").is_none());
    let share_token = share["token"].as_str().unwrap();

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/api/v1/public/links/{share_token}/unlock"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({"password": "shared-secret"}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let grant = json(response).await["grant"].as_str().unwrap().to_string();

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/public/links/{share_token}/content"))
                .header("x-rdrive-grant", grant)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = to_bytes(response.into_body(), 1024).await.unwrap();
    assert_eq!(&bytes[..], b"hello world");

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/documents")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"parent_id": null, "name": "doc", "content": "one"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let etag = response.headers()["etag"].to_str().unwrap().to_string();
    let document = json(response).await;
    let document_id = document["node"]["id"].as_str().unwrap();

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!("/api/v1/documents/{document_id}"))
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::IF_MATCH, &etag)
                .body(Body::from(json!({"content": "two"}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let response = app
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!("/api/v1/documents/{document_id}"))
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::IF_MATCH, etag)
                .body(Body::from(json!({"content": "stale"}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::PRECONDITION_FAILED);
    assert_eq!(json(response).await["error"]["code"], "precondition_failed");
}
