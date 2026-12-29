use std::{fmt, path::Path, sync::Arc};

use async_trait::async_trait;
use bytes::Bytes;
use futures_util::StreamExt;
use minio::s3::{
    MinioClient, MinioClientBuilder,
    builders::ObjectContent,
    creds::StaticProvider,
    error::{Error as MinioError, S3ServerError},
    http::BaseUrl,
    types::{BucketName, ObjectKey, Region, S3Api, ToStream, minio_error_response::MinioErrorCode},
};
use rdrive_application::{BlobStore, ByteReader, ChunkStream, S3StorageSettings, StoredObject};
use rdrive_domain::{AppError, BlobLocator};
use sha2::{Digest, Sha256};
use tokio::{
    fs,
    io::{AsyncReadExt, AsyncWriteExt},
};
use tokio_util::io::StreamReader;

use crate::storage::{LocalBlobStore, validate_relative_key};

pub const S3_STORAGE_ID: &str = "s3";

#[derive(Clone)]
pub struct S3BlobStoreConfig {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: String,
    pub access_key: String,
    pub secret_key: String,
}

impl fmt::Debug for S3BlobStoreConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("S3BlobStoreConfig")
            .field("endpoint", &self.endpoint)
            .field("region", &self.region)
            .field("bucket", &self.bucket)
            .field("prefix", &self.prefix)
            .field("access_key", &"<redacted>")
            .field("secret_key", &"<redacted>")
            .finish()
    }
}

impl From<&S3StorageSettings> for S3BlobStoreConfig {
    fn from(settings: &S3StorageSettings) -> Self {
        Self {
            endpoint: settings.endpoint.clone(),
            region: settings.region.clone(),
            bucket: settings.bucket.clone(),
            prefix: settings.prefix.clone(),
            access_key: settings.access_key.clone(),
            secret_key: settings.secret_key.clone(),
        }
    }
}

pub struct S3BlobStore {
    client: MinioClient,
    bucket: BucketName,
    prefix: String,
    staging: Arc<LocalBlobStore>,
}

impl S3BlobStore {
    pub fn new(config: S3BlobStoreConfig, staging: Arc<LocalBlobStore>) -> Result<Self, AppError> {
        let endpoint = config.endpoint.trim();
        if endpoint.is_empty() {
            return Err(AppError::Internal("S3 Endpoint 不能为空".to_string()));
        }
        if config.access_key.trim().is_empty() || config.secret_key.trim().is_empty() {
            return Err(AppError::Internal(
                "S3 Access Key 和 Secret Key 不能为空".to_string(),
            ));
        }
        let mut base_url: BaseUrl = endpoint
            .parse()
            .map_err(|error| AppError::Internal(format!("S3 Endpoint 无效: {error}")))?;
        let region_value = if config.region.trim().is_empty() {
            "us-east-1"
        } else {
            config.region.trim()
        };
        base_url.region = Region::new(region_value)
            .map_err(|error| AppError::Internal(format!("S3 Region 无效: {error}")))?;
        let bucket = BucketName::new(config.bucket.trim())
            .map_err(|error| AppError::Internal(format!("S3 Bucket 无效: {error}")))?;
        let provider =
            StaticProvider::new(config.access_key.as_str(), config.secret_key.as_str(), None);
        let client = MinioClientBuilder::new(base_url)
            .provider(Some(provider))
            .app_info(Some((
                "rdrive".to_string(),
                env!("CARGO_PKG_VERSION").to_string(),
            )))
            .build()
            .map_err(|error| AppError::Internal(format!("初始化 S3 客户端失败: {error}")))?;
        Ok(Self {
            client,
            bucket,
            prefix: normalize_prefix(&config.prefix)?,
            staging,
        })
    }

    fn checked_locator<'a>(&self, locator: &'a BlobLocator) -> Result<&'a str, AppError> {
        if locator.storage_id != S3_STORAGE_ID {
            return Err(AppError::Internal(format!(
                "S3 存储无法访问后端 {}",
                locator.storage_id
            )));
        }
        validate_relative_key(&locator.key)?;
        Ok(locator.key.as_str())
    }

    fn object_key(&self, locator: &BlobLocator) -> Result<ObjectKey, AppError> {
        let key = self.checked_locator(locator)?;
        let full_key = if self.prefix.is_empty() {
            key.to_string()
        } else {
            format!("{}/{}", self.prefix, key)
        };
        ObjectKey::new(full_key)
            .map_err(|error| AppError::Internal(format!("S3 Key 无效: {error}")))
    }

    pub async fn list_keys(&self, relative_prefix: &str) -> Result<Vec<(String, u64)>, AppError> {
        let relative_prefix = relative_prefix.trim_matches('/');
        if !relative_prefix.is_empty() {
            validate_relative_key(relative_prefix)?;
        }
        let full_prefix = match (self.prefix.is_empty(), relative_prefix.is_empty()) {
            (true, true) => String::new(),
            (true, false) => format!("{relative_prefix}/"),
            (false, true) => format!("{}/", self.prefix),
            (false, false) => format!("{}/{relative_prefix}/", self.prefix),
        };
        let mut stream = self
            .client
            .list_objects(self.bucket.clone())
            .map_err(|error| s3_error(error.into()))?
            .prefix(full_prefix)
            .recursive(true)
            .build()
            .to_stream()
            .await;
        let mut keys = Vec::new();
        while let Some(page) = stream.next().await {
            let page = page.map_err(s3_error)?;
            for entry in page.contents {
                let key = if self.prefix.is_empty() {
                    entry.name.clone()
                } else {
                    entry
                        .name
                        .strip_prefix(&format!("{}/", self.prefix))
                        .unwrap_or(&entry.name)
                        .to_string()
                };
                keys.push((key, entry.size.unwrap_or(0)));
            }
        }
        Ok(keys)
    }

    async fn upload_file(
        &self,
        target: &BlobLocator,
        source: &Path,
        expected_size: u64,
    ) -> Result<(), AppError> {
        let response = self
            .client
            .put_object_content(
                self.bucket.clone(),
                self.object_key(target)?,
                ObjectContent::from(source),
            )
            .map_err(|error| s3_error(error.into()))?
            .build()
            .send()
            .await
            .map_err(s3_error)?;
        if response.object_size() != expected_size {
            let _ = self.delete(target).await;
            return Err(AppError::Internal(
                "S3 上传完成后的对象大小不一致".to_string(),
            ));
        }
        Ok(())
    }
}

#[async_trait]
impl BlobStore for S3BlobStore {
    fn default_storage_id(&self) -> &str {
        S3_STORAGE_ID
    }

    async fn write_part(
        &self,
        session_id: &str,
        part_no: i64,
        stream: ChunkStream,
        max_bytes: u64,
    ) -> Result<StoredObject, AppError> {
        self.staging
            .write_part(session_id, part_no, stream, max_bytes)
            .await
    }

    async fn assemble_upload(
        &self,
        session_id: &str,
        part_numbers: &[i64],
        target: &BlobLocator,
    ) -> Result<StoredObject, AppError> {
        self.checked_locator(target)?;
        let temporary = self.staging.temporary_upload_path(session_id)?;
        let stored = match self
            .staging
            .assemble_parts_to_path(session_id, part_numbers, &temporary)
            .await
        {
            Ok(stored) => stored,
            Err(error) => {
                let _ = fs::remove_file(&temporary).await;
                return Err(error);
            }
        };
        let size = u64::try_from(stored.size_bytes)
            .map_err(|_| AppError::Internal("合并后的对象大小无效".to_string()))?;
        let uploaded = self.upload_file(target, &temporary, size).await;
        let _ = fs::remove_file(&temporary).await;
        uploaded?;
        Ok(stored)
    }

    async fn checksum_upload(
        &self,
        session_id: &str,
        part_numbers: &[i64],
    ) -> Result<StoredObject, AppError> {
        self.staging.checksum_upload(session_id, part_numbers).await
    }

    async fn put_bytes(
        &self,
        target: &BlobLocator,
        bytes: Bytes,
    ) -> Result<StoredObject, AppError> {
        let digest = Sha256::digest(&bytes);
        let size = u64::try_from(bytes.len())
            .map_err(|_| AppError::PayloadTooLarge("对象过大".to_string()))?;
        let response = self
            .client
            .put_object_content(
                self.bucket.clone(),
                self.object_key(target)?,
                ObjectContent::from(bytes),
            )
            .map_err(|error| s3_error(error.into()))?
            .build()
            .send()
            .await
            .map_err(s3_error)?;
        if response.object_size() != size {
            let _ = self.delete(target).await;
            return Err(AppError::Internal(
                "S3 上传完成后的对象大小不一致".to_string(),
            ));
        }
        Ok(StoredObject {
            size_bytes: i64::try_from(size)
                .map_err(|_| AppError::PayloadTooLarge("对象过大".to_string()))?,
            checksum_sha256: hex::encode(digest),
        })
    }

    async fn copy_to_path(&self, source: &BlobLocator, target: &Path) -> Result<(), AppError> {
        let response = self
            .client
            .get_object(self.bucket.clone(), self.object_key(source)?)
            .map_err(|error| s3_error(error.into()))?
            .build()
            .send()
            .await
            .map_err(s3_error)?;
        let content = response.content().map_err(s3_error)?;
        let (mut stream, _) = content
            .to_stream()
            .await
            .map_err(|error| AppError::Internal(format!("读取 S3 对象流失败: {error}")))?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).await.map_err(io_error)?;
        }
        let temporary = target.with_extension(format!("s3-{}", uuid::Uuid::now_v7()));
        let downloaded = async {
            let mut output = fs::File::create(&temporary).await.map_err(io_error)?;
            while let Some(chunk) = stream.next().await {
                let chunk = chunk
                    .map_err(|error| AppError::Internal(format!("读取 S3 对象流失败: {error}")))?;
                output.write_all(&chunk).await.map_err(io_error)?;
            }
            output.flush().await.map_err(io_error)?;
            output.sync_all().await.map_err(io_error)?;
            drop(output);
            fs::rename(&temporary, target).await.map_err(io_error)?;
            Ok(())
        }
        .await;
        if downloaded.is_err() {
            let _ = fs::remove_file(&temporary).await;
        }
        downloaded
    }

    async fn put_file(
        &self,
        target: &BlobLocator,
        source: &Path,
    ) -> Result<StoredObject, AppError> {
        let (size, checksum_sha256) = checksum_file(source).await?;
        self.upload_file(target, source, size).await?;
        Ok(StoredObject {
            size_bytes: i64::try_from(size)
                .map_err(|_| AppError::PayloadTooLarge("对象过大".to_string()))?,
            checksum_sha256,
        })
    }

    async fn open(
        &self,
        source: &BlobLocator,
        offset: u64,
        length: u64,
    ) -> Result<ByteReader, AppError> {
        let _ = self.checked_locator(source)?;
        if length == 0 {
            return Ok(Box::pin(tokio::io::empty()));
        }
        let response = self
            .client
            .get_object(self.bucket.clone(), self.object_key(source)?)
            .map_err(|error| s3_error(error.into()))?
            .offset(Some(offset))
            .length(Some(length))
            .build()
            .send()
            .await
            .map_err(s3_error)?;
        let content = response.content().map_err(s3_error)?;
        let (stream, _) = content
            .to_stream()
            .await
            .map_err(|error| AppError::Internal(format!("打开 S3 对象流失败: {error}")))?;
        Ok(Box::pin(StreamReader::new(stream).take(length)))
    }

    async fn object_size(&self, source: &BlobLocator) -> Result<u64, AppError> {
        let response = self
            .client
            .stat_object(self.bucket.clone(), self.object_key(source)?)
            .map_err(|error| s3_error(error.into()))?
            .build()
            .send()
            .await
            .map_err(s3_error)?;
        response
            .size()
            .map_err(|error| AppError::Internal(format!("读取 S3 对象大小失败: {error}")))
    }

    async fn delete(&self, target: &BlobLocator) -> Result<(), AppError> {
        let result = self
            .client
            .delete_object(self.bucket.clone(), self.object_key(target)?)
            .map_err(|error| s3_error(error.into()))?
            .build()
            .send()
            .await;
        match result {
            Ok(_) => Ok(()),
            Err(error) if is_missing_object(&error) => Ok(()),
            Err(error) => Err(s3_error(error)),
        }
    }

    async fn discard_upload(&self, session_id: &str) -> Result<(), AppError> {
        self.staging.discard_upload(session_id).await
    }
}

fn normalize_prefix(prefix: &str) -> Result<String, AppError> {
    let trimmed = prefix.trim().trim_matches('/');
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    validate_relative_key(trimmed)?;
    Ok(trimmed.to_string())
}

async fn checksum_file(source: &Path) -> Result<(u64, String), AppError> {
    let mut input = fs::File::open(source).await.map_err(io_error)?;
    let mut hasher = Sha256::new();
    let mut total = 0_u64;
    let mut buffer = vec![0_u8; 256 * 1024];
    loop {
        let count = input.read(&mut buffer).await.map_err(io_error)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
        total = total.saturating_add(count as u64);
    }
    Ok((total, hex::encode(hasher.finalize())))
}

fn is_not_found(error: &MinioError) -> bool {
    matches!(
        error,
        MinioError::S3Server(S3ServerError::S3Error(response))
            if matches!(
                response.code(),
                MinioErrorCode::NoSuchKey
                    | MinioErrorCode::NoSuchBucket
                    | MinioErrorCode::ResourceNotFound
            )
    )
}

fn is_missing_object(error: &MinioError) -> bool {
    matches!(
        error,
        MinioError::S3Server(S3ServerError::S3Error(response))
            if response.code() == MinioErrorCode::NoSuchKey
    )
}

fn s3_error(error: MinioError) -> AppError {
    if is_not_found(&error) {
        return AppError::NotFound("S3 物理对象不存在".to_string());
    }
    match error {
        MinioError::S3Server(S3ServerError::S3Error(response))
            if response.code() == MinioErrorCode::AccessDenied =>
        {
            AppError::Internal("S3 访问被拒绝，请检查凭据和存储桶权限".to_string())
        }
        other => AppError::Internal(format!("S3 操作失败: {other}")),
    }
}

fn io_error(error: std::io::Error) -> AppError {
    AppError::Internal(format!("S3 本地暂存 I/O 失败: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_is_normalized_and_unsafe_segments_are_rejected() {
        assert_eq!(normalize_prefix("").unwrap(), "");
        assert_eq!(
            normalize_prefix("/tenant/rdrive/").unwrap(),
            "tenant/rdrive"
        );
        assert!(normalize_prefix("tenant//rdrive").is_err());
        assert!(normalize_prefix("../escape").is_err());
    }

    #[test]
    fn debug_output_redacts_credentials() {
        let config = S3BlobStoreConfig {
            endpoint: "http://127.0.0.1:9000".to_string(),
            region: "us-east-1".to_string(),
            bucket: "rdrive".to_string(),
            prefix: "objects".to_string(),
            access_key: "access-value".to_string(),
            secret_key: "secret-value".to_string(),
        };
        let output = format!("{config:?}");
        assert!(!output.contains("access-value"));
        assert!(!output.contains("secret-value"));
        assert!(output.contains("<redacted>"));
    }
}
