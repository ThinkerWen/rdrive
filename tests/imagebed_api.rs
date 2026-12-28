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

fn multipart(field: &str, filename: &str, bytes: &[u8]) -> (String, Vec<u8>) {
    let boundary = "----rdrive-test-boundary";
    let mut body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"; filename=\"{filename}\"\r\nContent-Type: image/png\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

fn png_fixture() -> Vec<u8> {
    hex::decode(
        "89504e470d0a1a0a0000000d49484452000000010000000108060000001f15c489\
         0000000d49444154789c6360000000020001e221bc330000000049454e44ae426082",
    )
    .unwrap()
}

#[tokio::test]
async fn imagebed_token_upload_idempotency_and_public_short_link() {
    let app = app().await;
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/auth/initialize")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"username": "imageowner", "password": "correct-horse"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let session = json(response).await["token"].as_str().unwrap().to_string();

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/admin/settings/imagebed")
                .header(header::AUTHORIZATION, format!("Bearer {session}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json(response).await["enabled"], false);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri("/api/v1/admin/settings/imagebed")
                .header(header::AUTHORIZATION, format!("Bearer {session}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({"enabled": true}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json(response).await["enabled"], true);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/admin/settings/imagebed/authorization")
                .header(header::AUTHORIZATION, format!("Bearer {session}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({"password": "correct-horse"}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let issued = json(response).await;
    let api_token = issued["token"].as_str().unwrap().to_string();
    assert!(api_token.starts_with("rdi_img_"));

    let settings = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/admin/settings/imagebed")
                .header(header::AUTHORIZATION, format!("Bearer {session}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let settings = json(settings).await;
    assert_eq!(settings["enabled"], true);
    assert_eq!(settings["authorization"]["configured"], true);
    assert!(settings["authorization"].get("token").is_none());

    let png = png_fixture();
    let (content_type, body) = multipart("file", "pixel.png", &png);
    let upload_request = || {
        Request::builder()
            .method(Method::POST)
            .uri("/api/v1/imagebed/upload")
            .header(header::AUTHORIZATION, format!("Bearer {api_token}"))
            .header(header::CONTENT_TYPE, &content_type)
            .header("Idempotency-Key", "imagebed-retry-1")
            .body(Body::from(body.clone()))
            .unwrap()
    };
    let configure = |limit: usize| {
        Request::builder()
            .method(Method::PUT)
            .uri("/api/v1/admin/settings/imagebed/config")
            .header(header::AUTHORIZATION, format!("Bearer {session}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "public_base_url": "https://images.example.com/",
                    "max_imagebed_bytes": limit
                })
                .to_string(),
            ))
            .unwrap()
    };
    let result = app.clone().oneshot(configure(png.len() - 1)).await.unwrap();
    assert_eq!(result.status(), StatusCode::OK);
    let rejected = app.clone().oneshot(upload_request()).await.unwrap();
    assert_eq!(rejected.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let result = app
        .clone()
        .oneshot(configure(6 * 1024 * 1024))
        .await
        .unwrap();
    assert_eq!(result.status(), StatusCode::OK);
    let site_update = Request::builder()
        .method(Method::PUT)
        .uri("/api/v1/admin/settings/site")
        .header(header::AUTHORIZATION, format!("Bearer {session}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({"max_media_bytes":1}).to_string()))
        .unwrap();
    assert_eq!(
        app.clone().oneshot(site_update).await.unwrap().status(),
        StatusCode::OK
    );
    let response = app.clone().oneshot(upload_request()).await.unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    let uploaded = json(response).await;
    let url = uploaded["url"].as_str().unwrap().to_string();
    assert!(url.starts_with("https://images.example.com/i/"));
    let slug = uploaded["slug"].as_str().unwrap().to_string();
    let extension = uploaded["extension"].as_str().unwrap();
    assert_eq!(extension, "png");
    assert_eq!(slug.len(), 10);
    assert!(url.ends_with(&format!("/i/{slug}.png")));

    let retried = app.clone().oneshot(upload_request()).await.unwrap();
    assert_eq!(retried.status(), StatusCode::CREATED);
    let retried = json(retried).await;
    assert_eq!(retried["url"], uploaded["url"]);
    assert_eq!(retried["id"], uploaded["id"]);

    let mut different_png = png.clone();
    different_png.push(0);
    let (content_type, body) = multipart("file", "different.png", &different_png);
    let conflict = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/imagebed/upload")
                .header(header::AUTHORIZATION, format!("Bearer {api_token}"))
                .header(header::CONTENT_TYPE, &content_type)
                .header("Idempotency-Key", "imagebed-retry-1")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(conflict.status(), StatusCode::CONFLICT);

    let public = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/i/{slug}.png"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(public.status(), StatusCode::OK);
    assert_eq!(public.headers()[header::CONTENT_TYPE], "image/png");
    assert_eq!(
        public.headers()[header::CACHE_CONTROL],
        "public, max-age=31536000, immutable"
    );
    assert_eq!(public.headers()[header::CONTENT_DISPOSITION], "inline");
    assert_eq!(public.headers()["x-content-type-options"], "nosniff");
    assert_eq!(
        &to_bytes(public.into_body(), 1024).await.unwrap()[..],
        &png[..]
    );

    let missing_extension = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/i/{slug}.webp"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing_extension.status(), StatusCode::NOT_FOUND);

    let (picgo_content_type, picgo_body) = multipart("files", "from-picgo.png", &png);
    let picgo = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/picgo/upload")
                .header(header::AUTHORIZATION, format!("Bearer {api_token}"))
                .header(header::CONTENT_TYPE, &picgo_content_type)
                .body(Body::from(picgo_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(picgo.status(), StatusCode::OK);
    let picgo = json(picgo).await;
    assert_eq!(picgo["success"], true);
    assert_eq!(picgo["result"].as_array().unwrap().len(), 1);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/admin/settings/imagebed/authorization")
                .header(header::AUTHORIZATION, format!("Bearer {session}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({"password": "correct-horse"}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let replacement = json(response).await["token"].as_str().unwrap().to_string();
    assert_ne!(replacement, api_token);

    let (content_type, body) = multipart("file", "after-reset.png", &png);
    let denied = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/imagebed/upload")
                .header(header::AUTHORIZATION, format!("Bearer {api_token}"))
                .header(header::CONTENT_TYPE, &content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);

    let mut large_png = vec![0_u8; 4 * 1024 * 1024 + 123];
    large_png[..8].copy_from_slice(&png[..8]);
    let (content_type, body) = multipart("file", "session-login.png", &large_png);
    let session_login = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/imagebed/upload")
                .header(header::AUTHORIZATION, format!("Bearer {session}"))
                .header(header::CONTENT_TYPE, &content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(session_login.status(), StatusCode::CREATED);
    assert_eq!(
        json(session_login).await["size_bytes"],
        large_png.len() as i64
    );
}

#[tokio::test]
async fn imagebed_feature_toggle_defaults_off_and_gates_upload_and_public_links() {
    let app = app().await;
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/auth/initialize")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"username": "toggleowner", "password": "correct-horse"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let session = json(response).await["token"].as_str().unwrap().to_string();

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/admin/settings/imagebed")
                .header(header::AUTHORIZATION, format!("Bearer {session}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json(response).await["enabled"], false);

    let png = png_fixture();
    let (content_type, body) = multipart("file", "off.png", &png);
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/imagebed/images")
                .header(header::AUTHORIZATION, format!("Bearer {session}"))
                .header(header::CONTENT_TYPE, &content_type)
                .body(Body::from(body.clone()))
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
                .uri("/api/v1/admin/settings/imagebed/authorization")
                .header(header::AUTHORIZATION, format!("Bearer {session}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({"password": "correct-horse"}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri("/api/v1/admin/settings/imagebed")
                .header(header::AUTHORIZATION, format!("Bearer {session}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({"enabled": true}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json(response).await["enabled"], true);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/admin/settings/imagebed/authorization")
                .header(header::AUTHORIZATION, format!("Bearer {session}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({"password": "correct-horse"}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let api_token = json(response).await["token"].as_str().unwrap().to_string();

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/imagebed/images")
                .header(header::AUTHORIZATION, format!("Bearer {session}"))
                .header(header::CONTENT_TYPE, &content_type)
                .body(Body::from(body.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    let uploaded = json(response).await;
    let publication_id = uploaded["id"].as_str().unwrap().to_string();
    let url = uploaded["url"].as_str().unwrap().to_string();
    let slug = uploaded["slug"].as_str().unwrap().to_string();
    let extension = uploaded["extension"].as_str().unwrap().to_string();
    let public_path = format!("/i/{slug}.{extension}");

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/imagebed/images")
                .header(header::AUTHORIZATION, format!("Bearer {session}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let listed = json(response).await;
    assert_eq!(listed["items"].as_array().unwrap().len(), 1);
    assert_eq!(listed["items"][0]["url"], url);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri("/api/v1/admin/settings/imagebed")
                .header(header::AUTHORIZATION, format!("Bearer {session}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({"enabled": false}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json(response).await["enabled"], false);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(public_path.clone())
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/imagebed/upload")
                .header(header::AUTHORIZATION, format!("Bearer {api_token}"))
                .header(header::CONTENT_TYPE, &content_type)
                .body(Body::from(body.clone()))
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
                .uri("/api/v1/picgo/upload")
                .header(header::AUTHORIZATION, format!("Bearer {api_token}"))
                .header(header::CONTENT_TYPE, &content_type)
                .body(Body::from(body.clone()))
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
                .uri("/api/v1/picgo/heartbeat")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/imagebed/images")
                .header(header::AUTHORIZATION, format!("Bearer {session}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri("/api/v1/admin/settings/imagebed")
                .header(header::AUTHORIZATION, format!("Bearer {session}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({"enabled": true}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(public_path.clone())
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
                .method(Method::DELETE)
                .uri(format!("/api/v1/imagebed/images/{publication_id}"))
                .header(header::AUTHORIZATION, format!("Bearer {session}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(public_path.clone())
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/imagebed/images")
                .header(header::AUTHORIZATION, format!("Bearer {session}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json(response).await["items"].as_array().unwrap().len(), 0);
}
