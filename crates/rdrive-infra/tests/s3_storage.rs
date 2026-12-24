use std::sync::Arc;

use bytes::Bytes;
use futures_util::stream;
use minio::s3::{
    MinioClientBuilder,
    creds::StaticProvider,
    http::BaseUrl,
    types::{BucketName, Region, S3Api},
};
use rdrive_application::{BlobStore, ChunkStream};
use rdrive_domain::BlobLocator;
use rdrive_infra::{LocalBlobStore, S3BlobStore, S3BlobStoreConfig};
use tokio::io::AsyncReadExt;

fn test_config() -> Option<S3BlobStoreConfig> {
    let endpoint = std::env::var("RDRIVE_TEST_S3_ENDPOINT").ok()?;
    Some(S3BlobStoreConfig {
        endpoint,
        region: std::env::var("RDRIVE_TEST_S3_REGION").unwrap_or_else(|_| "us-east-1".to_string()),
        bucket: std::env::var("RDRIVE_TEST_S3_BUCKET")
            .unwrap_or_else(|_| "rdrive-test".to_string()),
        prefix: std::env::var("RDRIVE_TEST_S3_PREFIX")
            .unwrap_or_else(|_| "integration".to_string()),
        access_key: std::env::var("RDRIVE_TEST_S3_ACCESS_KEY")
            .unwrap_or_else(|_| "minioadmin".to_string()),
        secret_key: std::env::var("RDRIVE_TEST_S3_SECRET_KEY")
            .unwrap_or_else(|_| "minioadmin".to_string()),
    })
}

async fn ensure_bucket(config: &S3BlobStoreConfig) {
    let mut base_url: BaseUrl = config.endpoint.parse().unwrap();
    base_url.region = Region::new(config.region.clone()).unwrap();
    let client = MinioClientBuilder::new(base_url)
        .provider(Some(StaticProvider::new(
            &config.access_key,
            &config.secret_key,
            None,
        )))
        .build()
        .unwrap();
    let bucket = BucketName::new(config.bucket.clone()).unwrap();
    let exists = client
        .bucket_exists(bucket.clone())
        .unwrap()
        .build()
        .send()
        .await
        .unwrap();
    if !exists.exists() {
        client
            .create_bucket(bucket)
            .unwrap()
            .build()
            .send()
            .await
            .unwrap();
    }
}

fn chunk_stream(bytes: &'static [u8]) -> ChunkStream {
    Box::pin(stream::iter(vec![Ok(Bytes::from_static(bytes))]))
}

#[tokio::test]
async fn s3_round_trip_upload_range_copy_and_delete() {
    let Some(config) = test_config() else {
        return;
    };
    ensure_bucket(&config).await;
    let directory = tempfile::tempdir().unwrap();
    let local = Arc::new(
        LocalBlobStore::new(directory.path().join("objects"))
            .await
            .unwrap(),
    );
    let store = S3BlobStore::new(config, local).unwrap();
    let suffix = uuid::Uuid::now_v7();

    let bytes_locator = BlobLocator::new("s3", format!("blobs/{suffix}-bytes"));
    let stored = store
        .put_bytes(&bytes_locator, Bytes::from_static(b"hello world"))
        .await
        .unwrap();
    assert_eq!(stored.size_bytes, 11);
    assert_eq!(stored.checksum_sha256.len(), 64);
    let mut range = store.open(&bytes_locator, 6, 5).await.unwrap();
    let mut range_bytes = Vec::new();
    range.read_to_end(&mut range_bytes).await.unwrap();
    assert_eq!(range_bytes, b"world");

    let session_id = format!("session-{suffix}");
    store
        .write_part(&session_id, 1, chunk_stream(b"hello "), 32)
        .await
        .unwrap();
    store
        .write_part(&session_id, 2, chunk_stream(b"world"), 32)
        .await
        .unwrap();
    let assembled_locator = BlobLocator::new("s3", format!("blobs/{suffix}-assembled"));
    let assembled = store
        .assemble_upload(&session_id, &[1, 2], &assembled_locator)
        .await
        .unwrap();
    assert_eq!(assembled.size_bytes, 11);
    let mut assembled_reader = store.open(&assembled_locator, 0, 11).await.unwrap();
    let mut assembled_bytes = Vec::new();
    assembled_reader
        .read_to_end(&mut assembled_bytes)
        .await
        .unwrap();
    assert_eq!(assembled_bytes, b"hello world");

    let copied = directory.path().join("downloaded.bin");
    store
        .copy_to_path(&assembled_locator, &copied)
        .await
        .unwrap();
    assert_eq!(tokio::fs::read(&copied).await.unwrap(), b"hello world");

    let source = directory.path().join("derivative.bin");
    tokio::fs::write(&source, b"derivative-data").await.unwrap();
    let file_locator = BlobLocator::new("s3", format!("derivatives/{suffix}.bin"));
    let file_stored = store.put_file(&file_locator, &source).await.unwrap();
    assert_eq!(file_stored.size_bytes, 15);
    let mut file_reader = store.open(&file_locator, 0, 15).await.unwrap();
    let mut file_bytes = Vec::new();
    file_reader.read_to_end(&mut file_bytes).await.unwrap();
    assert_eq!(file_bytes, b"derivative-data");

    let empty_locator = BlobLocator::new("s3", format!("blobs/{suffix}-empty"));
    store.put_bytes(&empty_locator, Bytes::new()).await.unwrap();
    let mut empty = store.open(&empty_locator, 0, 0).await.unwrap();
    let mut empty_bytes = Vec::new();
    empty.read_to_end(&mut empty_bytes).await.unwrap();
    assert!(empty_bytes.is_empty());

    for locator in [
        &bytes_locator,
        &assembled_locator,
        &file_locator,
        &empty_locator,
    ] {
        store.delete(locator).await.unwrap();
        store.delete(locator).await.unwrap();
    }
    store.discard_upload(&session_id).await.unwrap();
}

#[tokio::test]
async fn s3_large_file_multipart_when_enabled() {
    if std::env::var("RDRIVE_TEST_S3_LARGE").ok().as_deref() != Some("1") {
        return;
    }
    let Some(config) = test_config() else {
        return;
    };
    ensure_bucket(&config).await;
    let directory = tempfile::tempdir().unwrap();
    let local = Arc::new(
        LocalBlobStore::new(directory.path().join("objects"))
            .await
            .unwrap(),
    );
    let store = S3BlobStore::new(config, local).unwrap();
    let size = 66 * 1024 * 1024_u64;
    let source = directory.path().join("large.bin");
    let file = std::fs::File::create(&source).unwrap();
    file.set_len(size).unwrap();
    drop(file);

    let locator = BlobLocator::new("s3", format!("blobs/{}-large", uuid::Uuid::now_v7()));
    let stored = store.put_file(&locator, &source).await.unwrap();
    assert_eq!(stored.size_bytes, size as i64);
    let mut range = store.open(&locator, size - 4, 4).await.unwrap();
    let mut tail = Vec::new();
    range.read_to_end(&mut tail).await.unwrap();
    assert_eq!(tail, vec![0_u8; 4]);
    store.delete(&locator).await.unwrap();
}
