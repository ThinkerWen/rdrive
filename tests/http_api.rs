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
        AppConfig {
            backup_directory: directory.join("backups"),
            ..AppConfig::default()
        },
    ));
    build_router(
        service,
        HttpOptions {
            web_dir: directory.join("missing-web"),
            ..HttpOptions::default()
        },
    )
}

#[tokio::test]
async fn public_collection_upload_route_accepts_multipart_and_enforces_policy() {
    let app = app().await;
    let auth = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/initialize")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"username": "publicupload", "password": "correct-horse"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let auth = json(auth).await;
    let bearer = format!("Bearer {}", auth["token"].as_str().unwrap());

    let folder = app
        .clone()
        .oneshot(
            Request::post("/api/v1/nodes/folders")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"name": "Inbox", "parent_id": null}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(folder.status(), StatusCode::OK);
    let folder_id = json(folder).await["id"].as_str().unwrap().to_string();

    let share = app
        .clone()
        .oneshot(
            Request::post("/api/v1/shares")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "node_id": folder_id,
                        "upload": {
                            "allowed_extensions": ["txt"],
                            "max_files": 1,
                            "max_file_size": 5,
                            "max_total_size": 5
                        }
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(share.status(), StatusCode::OK);
    let share = json(share).await;
    assert_eq!(share["kind"], "upload");
    let token = share["token"].as_str().unwrap();

    let boundary = "----rdrivepublicboundary";
    let body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"note.txt\"\r\nContent-Type: text/plain\r\n\r\nhello\r\n--{boundary}--\r\n"
    );
    let response = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/public/links/{token}/upload"))
                .header(
                    header::CONTENT_TYPE,
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let uploaded = json(response).await;
    assert_eq!(uploaded["name"], "note.txt");
    assert_eq!(uploaded["size_bytes"], 5);

    let policy = app
        .clone()
        .oneshot(
            Request::get(format!("/api/v1/public/links/{token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(policy.status(), StatusCode::OK);
    let policy = json(policy).await;
    assert_eq!(policy["upload"]["uploaded_files"], 1);
    assert_eq!(policy["upload"]["uploaded_bytes"], 5);

    let forbidden = app
        .oneshot(
            Request::get(format!("/api/v1/public/links/{token}/items"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn storage_operations_and_backup_routes_expose_reports() {
    let app = app().await;
    let auth = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/initialize")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"username": "operations", "password": "correct-horse"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let auth = json(auth).await;
    let bearer = format!("Bearer {}", auth["token"].as_str().unwrap());

    let usage = app
        .clone()
        .oneshot(
            Request::get("/api/v1/admin/maintenance/storage/usage")
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(usage.status(), StatusCode::OK);
    let usage = json(usage).await;
    assert!(usage["backends"].is_array());

    let check = app
        .clone()
        .oneshot(
            Request::post("/api/v1/admin/maintenance/storage/check")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({"verify_checksums": true}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(check.status(), StatusCode::OK);
    assert_eq!(json(check).await["missing_objects"], 0);

    let queued = app
        .clone()
        .oneshot(
            Request::post("/api/v1/admin/maintenance/storage/migrations")
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(queued.status(), StatusCode::OK);
    let job_id = json(queued).await["id"].as_str().unwrap().to_string();
    let latest = app
        .clone()
        .oneshot(
            Request::get("/api/v1/admin/maintenance/storage/migrations/latest")
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(latest.status(), StatusCode::OK);
    assert_eq!(json(latest).await["id"], job_id);
    let cancelled = app
        .clone()
        .oneshot(
            Request::post(format!(
                "/api/v1/admin/maintenance/storage/migrations/{job_id}/cancel"
            ))
            .header(header::AUTHORIZATION, &bearer)
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cancelled.status(), StatusCode::OK);
    assert_eq!(json(cancelled).await["state"], "cancelled");

    let settings = app
        .clone()
        .oneshot(
            Request::put("/api/v1/admin/maintenance/backups/settings")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"enabled": false, "interval_hours": 12, "retention_count": 3})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(settings.status(), StatusCode::OK);
    assert_eq!(json(settings).await["settings"]["interval_hours"], 12);

    let created = app
        .clone()
        .oneshot(
            Request::post("/api/v1/admin/maintenance/backups")
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::OK);
    let id = json(created).await["id"].as_str().unwrap().to_string();

    let verified = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/admin/maintenance/backups/{id}/verify"))
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(verified.status(), StatusCode::OK);
    assert_eq!(json(verified).await["valid"], true);

    let migrated = app
        .clone()
        .oneshot(
            Request::post("/api/v1/admin/maintenance/storage/migrate")
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(migrated.status(), StatusCode::OK);
    assert_eq!(json(migrated).await["failed_objects"], 0);

    let rebuilt = app
        .oneshot(
            Request::post("/api/v1/admin/maintenance/media/rebuild")
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(rebuilt.status(), StatusCode::OK);
    assert_eq!(json(rebuilt).await["queued_assets"], 0);
}

async fn json(response: axum::response::Response) -> Value {
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn timeline_requires_authentication_and_rejects_invalid_filters() {
    let app = app().await;
    let anonymous = app
        .clone()
        .oneshot(
            Request::get("/api/v1/media/timeline")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
    let auth = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/initialize")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"username":"timelineowner","password":"correct-horse"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let session = json(auth).await;
    let bearer = format!("Bearer {}", session["token"].as_str().unwrap());
    for query in ["month=2026-00", "kind=unknown", "tz=Unknown%2FTimezone"] {
        let response = app
            .clone()
            .oneshot(
                Request::get(format!("/api/v1/media/timeline?{query}"))
                    .header(header::AUTHORIZATION, &bearer)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }
    let response = app
        .oneshot(
            Request::get("/api/v1/media/timeline?month=2024-02")
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        json(response).await,
        json!({"items":[], "tz":"UTC", "kind":"photo"})
    );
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
                .uri(format!("/api/v1/uploads/{upload_id}/parts"))
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let parts = json(response).await;
    assert_eq!(parts.as_array().unwrap().len(), 1);
    assert_eq!(parts[0]["part_no"], 1);
    assert_eq!(parts[0]["size_bytes"], 11);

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
    assert_eq!(share["locked"], true);
    let share_token = share["token"].as_str().unwrap();
    let share_id = share["id"].as_str().unwrap().to_string();
    assert_eq!(share_token.len(), 10);
    assert!(
        share_token
            .chars()
            .all(|character| character.is_ascii_alphanumeric())
    );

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
                .header("x-rdrive-grant", &grant)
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
                .uri("/api/v1/shares")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let shares = json(response).await;
    assert_eq!(shares["items"][0]["locked"], true);
    assert!(shares["items"][0].get("password_hash").is_none());

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!("/api/v1/shares/{share_id}/password"))
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({"password": "reset-secret"}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let updated = json(response).await;
    assert_eq!(updated["locked"], true);
    assert!(updated.get("password_hash").is_none());

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/public/links/{share_token}/content"))
                .header("x-rdrive-grant", &grant)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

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
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/api/v1/public/links/{share_token}/unlock"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({"password": "reset-secret"}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let reset_grant = json(response).await["grant"].as_str().unwrap().to_string();

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/public/links/{share_token}/content"))
                .header("x-rdrive-grant", reset_grant)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!("/api/v1/shares/{share_id}/password"))
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({"password": null}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json(response).await["locked"], false);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/public/links/{share_token}/content"))
                .body(Body::empty())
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
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/documents")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "parent_id": null,
                        "name": "代码高亮示例",
                        "language": "typescript",
                        "content": "export const ok = true"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let unicode_document = json(response).await;
    let unicode_document_id = unicode_document["node"]["id"].as_str().unwrap();
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/nodes/{unicode_document_id}/content"))
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let disposition = response.headers()[header::CONTENT_DISPOSITION]
        .to_str()
        .unwrap()
        .to_string();
    assert!(disposition.is_ascii());
    assert!(disposition.contains("filename=\"download.ts\""));
    assert!(disposition.contains("filename*=UTF-8''%E4%BB%A3%E7%A0%81"));
    let bytes = to_bytes(response.into_body(), 1024).await.unwrap();
    assert_eq!(&bytes[..], b"export const ok = true");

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

#[tokio::test]
async fn version_routes_list_download_restore_and_delete_history() {
    let app = app().await;
    let response = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/initialize")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"username":"version-http-owner","password":"correct-horse"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let auth = json(response).await;
    let token = auth["token"].as_str().unwrap().to_string();
    let bearer = format!("Bearer {token}");

    async fn upload_file(
        app: &axum::Router,
        bearer: &str,
        content: &'static str,
        policy: Option<&str>,
    ) -> Value {
        let response = app
            .clone()
            .oneshot(
                Request::post("/api/v1/uploads")
                    .header(header::AUTHORIZATION, bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({
                            "parent_id": null,
                            "name": "history.txt",
                            "size_bytes": content.len(),
                            "mime_type": if content.starts_with('{') {
                                "application/json"
                            } else {
                                "text/plain"
                            }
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
        let response = app
            .clone()
            .oneshot(
                Request::put(format!("/api/v1/uploads/{upload_id}/parts/1"))
                    .header(header::AUTHORIZATION, bearer)
                    .body(Body::from(content))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let uri = policy.map_or_else(
            || format!("/api/v1/uploads/{upload_id}/complete"),
            |policy| format!("/api/v1/uploads/{upload_id}/complete?policy={policy}"),
        );
        let response = app
            .clone()
            .oneshot(
                Request::post(uri)
                    .header(header::AUTHORIZATION, bearer)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        json(response).await
    }

    let first = upload_file(&app, &bearer, "first version", None).await;
    let node_id = first["node"]["id"].as_str().unwrap().to_string();
    let version_one = first["node"]["current_version_id"]
        .as_str()
        .unwrap()
        .to_string();
    let second = upload_file(&app, &bearer, "{\"version\":2}", Some("overwrite")).await;
    let version_two = second["node"]["current_version_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(second["node"]["version"], 2);

    let response = app
        .clone()
        .oneshot(
            Request::get(format!("/api/v1/nodes/{node_id}/versions"))
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let versions = json(response).await;
    assert_eq!(versions["items"].as_array().unwrap().len(), 2);
    assert_eq!(versions["items"][0]["id"], version_two);
    assert_eq!(versions["items"][0]["mime_type"], "application/json");
    assert_eq!(versions["items"][1]["id"], version_one);
    assert_eq!(versions["items"][1]["mime_type"], "text/plain");

    let response = app
        .clone()
        .oneshot(
            Request::get(format!(
                "/api/v1/nodes/{node_id}/versions/{version_one}/content"
            ))
            .header(header::AUTHORIZATION, &bearer)
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "text/plain");
    assert_eq!(
        response.headers()["etag"].to_str().unwrap(),
        format!("\"{version_one}\"")
    );
    assert_eq!(
        to_bytes(response.into_body(), 1024).await.unwrap().as_ref(),
        b"first version"
    );

    let response = app
        .clone()
        .oneshot(
            Request::post(format!(
                "/api/v1/nodes/{node_id}/versions/{version_one}/restore"
            ))
            .header(header::AUTHORIZATION, &bearer)
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let restored = json(response).await;
    assert_eq!(restored["version"], 3);
    let current_version = restored["current_version_id"].as_str().unwrap();

    let response = app
        .clone()
        .oneshot(
            Request::delete(format!(
                "/api/v1/nodes/{node_id}/versions/{current_version}"
            ))
            .header(header::AUTHORIZATION, &bearer)
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);

    let response = app
        .clone()
        .oneshot(
            Request::delete(format!("/api/v1/nodes/{node_id}/versions/{version_two}"))
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json(response).await, json!({"deleted": true}));
}

#[tokio::test]
async fn storage_settings_api_switches_backend_without_exposing_secret() {
    let app = app().await;
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/auth/initialize")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"username": "settings-owner", "password": "correct-horse"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let token = json(response).await["token"].as_str().unwrap().to_string();

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/admin/settings/storage")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/admin/settings/storage")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let initial = json(response).await;
    assert_eq!(initial["backend"], "local");
    assert_eq!(initial["source"], "default");
    assert!(initial["s3"].is_null());

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri("/api/v1/admin/settings/storage")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "backend": "s3",
                        "s3": {
                            "endpoint": "http://127.0.0.1:1/",
                            "region": "us-east-1",
                            "bucket": "rdrive",
                            "prefix": "/objects/",
                            "access_key": "access-value",
                            "secret_key": "secret-value"
                        }
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let updated = json(response).await;
    assert_eq!(updated["backend"], "s3");
    assert_eq!(updated["source"], "database");
    assert_eq!(updated["s3"]["endpoint"], "http://127.0.0.1:1");
    assert_eq!(updated["s3"]["prefix"], "objects");
    assert_eq!(updated["s3"]["secret_key_configured"], true);
    assert!(!updated.to_string().contains("secret-value"));

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri("/api/v1/admin/settings/storage")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "backend": "s3",
                        "s3": {
                            "endpoint": "http://127.0.0.1:1",
                            "region": "us-east-1",
                            "bucket": "rdrive",
                            "prefix": "objects",
                            "access_key": "access-value"
                        }
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json(response).await["s3"]["secret_key_configured"], true);

    let upload_body = json!({
        "parent_id": null,
        "name": "settings-s3.txt",
        "size_bytes": 5,
        "mime_type": "text/plain"
    });
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/uploads")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(upload_body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json(response).await["state"], "initialized");

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri("/api/v1/admin/settings/storage")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"backend": "local", "s3": null}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let local = json(response).await;
    assert_eq!(local["backend"], "local");
    assert_eq!(local["s3"]["bucket"], "rdrive");
    assert_eq!(local["s3"]["secret_key_configured"], true);

    let response = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/uploads")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(upload_body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json(response).await["state"], "initialized");
}

#[tokio::test]
async fn upload_parts_requires_auth_and_isolates_spaces() {
    let app = app().await;
    let response = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/initialize")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"username": "partsowner", "password": "correct-horse"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let auth = json(response).await;
    let token = auth["token"].as_str().unwrap().to_string();
    let bearer = format!("Bearer {token}");

    let response = app
        .clone()
        .oneshot(
            Request::post("/api/v1/uploads")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "parent_id": null,
                        "name": "parts.txt",
                        "size_bytes": 5,
                        "mime_type": "text/plain"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let upload_id = json(response).await["id"].as_str().unwrap().to_string();

    let response = app
        .clone()
        .oneshot(
            Request::get(format!("/api/v1/uploads/{upload_id}/parts"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = app
        .clone()
        .oneshot(
            Request::get("/api/v1/uploads/missing-session/parts")
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    let response = app
        .clone()
        .oneshot(
            Request::get(format!("/api/v1/vault/uploads/{upload_id}/parts"))
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = app
        .clone()
        .oneshot(
            Request::post("/api/v1/vault/setup")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"password": "vault-secret-123"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let vault_token = json(response).await["token"].as_str().unwrap().to_string();

    let response = app
        .clone()
        .oneshot(
            Request::get(format!("/api/v1/vault/uploads/{upload_id}/parts"))
                .header(header::AUTHORIZATION, &bearer)
                .header("x-vault-token", &vault_token)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    let response = app
        .clone()
        .oneshot(
            Request::post("/api/v1/vault/uploads")
                .header(header::AUTHORIZATION, &bearer)
                .header("x-vault-token", &vault_token)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "parent_id": null,
                        "name": "secret.txt",
                        "size_bytes": 5,
                        "mime_type": "text/plain"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let vault_upload_id = json(response).await["id"].as_str().unwrap().to_string();

    let response = app
        .clone()
        .oneshot(
            Request::get(format!("/api/v1/uploads/{vault_upload_id}/parts"))
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    let response = app
        .clone()
        .oneshot(
            Request::put(format!("/api/v1/uploads/{upload_id}/parts/1"))
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::from("hello"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let response = app
        .clone()
        .oneshot(
            Request::get(format!("/api/v1/uploads/{upload_id}/parts"))
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let parts = json(response).await;
    assert_eq!(parts.as_array().unwrap().len(), 1);
    assert_eq!(parts[0]["part_no"], 1);
    assert_eq!(parts[0]["size_bytes"], 5);

    let response = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/uploads/{upload_id}/complete"))
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let response = app
        .oneshot(
            Request::get(format!("/api/v1/uploads/{upload_id}/parts"))
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn batch_copy_endpoint_returns_item_results_and_preserves_names() {
    let app = app().await;
    let auth = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/initialize")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"username":"batchowner","password":"correct-horse"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let session = json(auth).await;
    let bearer = format!("Bearer {}", session["token"].as_str().unwrap());
    let folder_response = app
        .clone()
        .oneshot(
            Request::post("/api/v1/nodes/folders")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({"name":"Album"}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let folder = json(folder_response).await;
    let folder_id = folder["id"].as_str().unwrap();
    let response = app
        .clone()
        .oneshot(
            Request::post("/api/v1/nodes/batch/copy")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"ids":[folder_id], "parent_id":null}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = json(response).await;
    assert_eq!(body["items"][0]["source_id"], folder_id);
    assert_eq!(body["items"][0]["success"], true);
    assert_eq!(body["items"][0]["node"]["name"], "Album (copy 1)");
}

#[tokio::test]
async fn archive_download_streams_a_valid_zip_with_directory_entries() {
    let app = app().await;
    let auth = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/initialize")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"username":"archiveowner","password":"correct-horse"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let session = json(auth).await;
    let bearer = format!("Bearer {}", session["token"].as_str().unwrap());
    let root_response = app
        .clone()
        .oneshot(
            Request::post("/api/v1/nodes/folders")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({"name":"Album"}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let root = json(root_response).await;
    let root_id = root["id"].as_str().unwrap();
    app.clone()
        .oneshot(
            Request::post("/api/v1/nodes/folders")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"name":"Empty","parent_id":root_id}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let document_response = app
        .clone()
        .oneshot(
            Request::post("/api/v1/documents")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"parent_id":root_id, "name":"note.txt", "content":"hello archive"})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(document_response.status(), StatusCode::OK);
    let response = app
        .oneshot(
            Request::post("/api/v1/nodes/archive/download")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({"ids":[root_id]}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "application/zip");
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    #[allow(deprecated)]
    let archive = async_zip::base::read::mem::ZipFileReader::new(bytes.to_vec())
        .await
        .unwrap();
    let mut names = archive
        .file()
        .entries()
        .iter()
        .map(|entry| entry.filename().as_str().unwrap().to_string())
        .collect::<Vec<_>>();
    names.sort();
    assert_eq!(names, vec!["Album/", "Album/Empty/", "Album/note.txt.md"]);
    use futures_util::AsyncReadExt as _;
    let note_index = archive
        .file()
        .entries()
        .iter()
        .position(|entry| entry.filename().as_str().unwrap() == "Album/note.txt.md")
        .unwrap();
    let mut note = archive.reader_with_entry(note_index).await.unwrap();
    let mut content = Vec::new();
    note.read_to_end(&mut content).await.unwrap();
    assert_eq!(content, b"hello archive");
}

#[tokio::test]
async fn node_library_endpoints_expose_search_favorites_and_recent_access() {
    let app = app().await;
    let auth = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/initialize")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"username":"libraryowner","password":"correct-horse"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let session = json(auth).await;
    let bearer = format!("Bearer {}", session["token"].as_str().unwrap());
    let document = app
        .clone()
        .oneshot(
            Request::post("/api/v1/documents")
                .header(header::AUTHORIZATION, &bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"name":"quarterly-plan", "content":"plan"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let document = json(document).await;
    let node_id = document["node"]["id"].as_str().unwrap();
    let search = app
        .clone()
        .oneshot(
            Request::get("/api/v1/nodes/search?q=quarterly")
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let search = json(search).await;
    assert_eq!(search["items"][0]["id"], node_id);
    assert_eq!(search["items"][0]["path"], "quarterly-plan.md");
    assert!(search["next_cursor"].is_null());

    for name in ["quarterly-second", "quarterly-third"] {
        let created = app
            .clone()
            .oneshot(
                Request::post("/api/v1/documents")
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({"name": name, "content": "plan"}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(created.status(), StatusCode::OK);
    }
    let first_page = app
        .clone()
        .oneshot(
            Request::get("/api/v1/nodes/search?q=quarterly&limit=1")
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let first_page = json(first_page).await;
    let cursor = first_page["next_cursor"].as_str().unwrap();
    let second_page = app
        .clone()
        .oneshot(
            Request::get(format!(
                "/api/v1/nodes/search?q=quarterly&limit=1&cursor={cursor}"
            ))
            .header(header::AUTHORIZATION, &bearer)
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    let second_page = json(second_page).await;
    assert_ne!(first_page["items"][0]["id"], second_page["items"][0]["id"]);

    let favorite = app
        .clone()
        .oneshot(
            Request::put(format!("/api/v1/nodes/{node_id}/favorite"))
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(favorite.status(), StatusCode::OK);
    let favorites = app
        .clone()
        .oneshot(
            Request::get("/api/v1/nodes/favorites")
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(json(favorites).await["items"][0]["id"], node_id);

    let content = app
        .clone()
        .oneshot(
            Request::get(format!("/api/v1/nodes/{node_id}/content"))
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(content.status(), StatusCode::OK);
    let recent = app
        .clone()
        .oneshot(
            Request::get("/api/v1/nodes/recent?view=accessed")
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(json(recent).await["items"][0]["id"], node_id);

    let removed = app
        .oneshot(
            Request::delete(format!("/api/v1/nodes/{node_id}/favorite"))
                .header(header::AUTHORIZATION, &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(removed.status(), StatusCode::OK);
}

#[tokio::test]
async fn account_security_manages_sessions_passwords_vault_and_audit_history() {
    let app = app().await;
    let initialized = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/initialize")
                .header(header::CONTENT_TYPE, "application/json")
                .header(
                    header::USER_AGENT,
                    "Mozilla/5.0 (Macintosh; Intel Mac OS X 14_0) Chrome/120.0 Safari/537.36",
                )
                .body(Body::from(
                    json!({"username":"securityowner","password":"initial-password"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(initialized.status(), StatusCode::OK);
    let first = json(initialized).await["token"]
        .as_str()
        .unwrap()
        .to_string();

    let second_response = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .header(
                    header::USER_AGENT,
                    "Mozilla/5.0 (X11; Linux x86_64) Firefox/120.0",
                )
                .body(Body::from(
                    json!({"username":"securityowner","password":"initial-password"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(second_response.status(), StatusCode::OK);
    let second = json(second_response).await["token"]
        .as_str()
        .unwrap()
        .to_string();

    let sessions = app
        .clone()
        .oneshot(
            Request::get("/api/v1/auth/sessions")
                .header(header::AUTHORIZATION, format!("Bearer {first}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let sessions = json(sessions).await;
    assert_eq!(sessions["items"].as_array().unwrap().len(), 2);
    assert_eq!(sessions["items"][0]["current"], true);
    assert_eq!(sessions["items"][0]["client_name"], "Chrome · macOS");
    assert_eq!(sessions["items"][1]["client_name"], "Firefox · Linux");
    assert!(!sessions.to_string().contains("token_hash"));

    let enabled_imagebed = app
        .clone()
        .oneshot(
            Request::put("/api/v1/admin/settings/imagebed")
                .header(header::AUTHORIZATION, format!("Bearer {first}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({"enabled":true}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(enabled_imagebed.status(), StatusCode::OK);
    let imagebed_authorization = app
        .clone()
        .oneshot(
            Request::post("/api/v1/admin/settings/imagebed/authorization")
                .header(header::AUTHORIZATION, format!("Bearer {first}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"password":"initial-password"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(imagebed_authorization.status(), StatusCode::OK);
    assert!(
        json(imagebed_authorization).await["authorization"]["configured"]
            .as_bool()
            .unwrap()
    );

    let wrong_password = app
        .clone()
        .oneshot(
            Request::put("/api/v1/auth/password")
                .header(header::AUTHORIZATION, format!("Bearer {first}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "current_password":"wrong-password",
                        "new_password":"replacement-password"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(wrong_password.status(), StatusCode::FORBIDDEN);

    let changed = app
        .clone()
        .oneshot(
            Request::put("/api/v1/auth/password")
                .header(header::AUTHORIZATION, format!("Bearer {first}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "current_password":"initial-password",
                        "new_password":"replacement-password"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(changed.status(), StatusCode::NO_CONTENT);
    let second_identity = app
        .clone()
        .oneshot(
            Request::get("/api/v1/auth/me")
                .header(header::AUTHORIZATION, format!("Bearer {second}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(second_identity.status(), StatusCode::UNAUTHORIZED);
    let first_identity = app
        .clone()
        .oneshot(
            Request::get("/api/v1/auth/me")
                .header(header::AUTHORIZATION, format!("Bearer {first}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(first_identity.status(), StatusCode::OK);
    let imagebed_after_change = app
        .clone()
        .oneshot(
            Request::get("/api/v1/admin/settings/imagebed")
                .header(header::AUTHORIZATION, format!("Bearer {first}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(imagebed_after_change.status(), StatusCode::OK);
    assert_eq!(
        json(imagebed_after_change).await["authorization"]["configured"],
        false
    );

    let old_login = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"username":"securityowner","password":"initial-password"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(old_login.status(), StatusCode::UNAUTHORIZED);
    let new_login = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::USER_AGENT, "Mozilla/5.0 (iPhone) Safari/605.1")
                .body(Body::from(
                    json!({"username":"securityowner","password":"replacement-password"})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(new_login.status(), StatusCode::OK);
    let third = json(new_login).await["token"].as_str().unwrap().to_string();

    let revoke_wrong = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/sessions/revoke-others")
                .header(header::AUTHORIZATION, format!("Bearer {first}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"current_password":"not-the-password"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(revoke_wrong.status(), StatusCode::FORBIDDEN);
    let revoked = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/sessions/revoke-others")
                .header(header::AUTHORIZATION, format!("Bearer {first}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"current_password":"replacement-password"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(revoked.status(), StatusCode::OK);
    assert_eq!(json(revoked).await["revoked"], 1);
    let revoked_identity = app
        .clone()
        .oneshot(
            Request::get("/api/v1/auth/me")
                .header(header::AUTHORIZATION, format!("Bearer {third}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(revoked_identity.status(), StatusCode::UNAUTHORIZED);

    let vault_setup = app
        .clone()
        .oneshot(
            Request::post("/api/v1/vault/setup")
                .header(header::AUTHORIZATION, format!("Bearer {first}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"password":"vault-password-one"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(vault_setup.status(), StatusCode::OK);
    let old_vault_grant = json(vault_setup).await["token"]
        .as_str()
        .unwrap()
        .to_string();
    let vault_changed = app
        .clone()
        .oneshot(
            Request::put("/api/v1/vault/password")
                .header(header::AUTHORIZATION, format!("Bearer {first}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "current_password":"vault-password-one",
                        "new_password":"vault-password-two"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(vault_changed.status(), StatusCode::NO_CONTENT);
    let old_grant_status = app
        .clone()
        .oneshot(
            Request::get("/api/v1/vault/status")
                .header(header::AUTHORIZATION, format!("Bearer {first}"))
                .header("x-vault-token", &old_vault_grant)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(json(old_grant_status).await["unlocked"], false);
    let old_vault_password = app
        .clone()
        .oneshot(
            Request::post("/api/v1/vault/unlock")
                .header(header::AUTHORIZATION, format!("Bearer {first}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"password":"vault-password-one"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(old_vault_password.status(), StatusCode::FORBIDDEN);
    let new_vault_password = app
        .clone()
        .oneshot(
            Request::post("/api/v1/vault/unlock")
                .header(header::AUTHORIZATION, format!("Bearer {first}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"password":"vault-password-two"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(new_vault_password.status(), StatusCode::OK);

    let events = app
        .oneshot(
            Request::get("/api/v1/auth/security-events?limit=100")
                .header(header::AUTHORIZATION, format!("Bearer {first}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(events.status(), StatusCode::OK);
    let events = json(events).await;
    let kinds = events["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|event| event["kind"].as_str())
        .collect::<Vec<_>>();
    for expected in [
        "login_failed",
        "password_change_failed",
        "password_changed",
        "sessions_revoked",
        "vault_password_changed",
        "vault_unlock_failed",
        "vault_unlocked",
    ] {
        assert!(
            kinds.contains(&expected),
            "missing security event {expected}"
        );
    }
    let serialized = events.to_string();
    for secret in [
        "initial-password",
        "replacement-password",
        "vault-password-one",
        "vault-password-two",
        &first,
    ] {
        assert!(!serialized.contains(secret));
    }
}
