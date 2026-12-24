use std::path::{Component, Path, PathBuf};

use async_trait::async_trait;
use bytes::Bytes;
use futures_util::StreamExt;
use rdrive_application::{BlobStore, ByteReader, ChunkStream, StoredObject};
use rdrive_domain::AppError;
use sha2::{Digest, Sha256};
use tokio::{
    fs,
    io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt},
};

pub struct LocalBlobStore {
    root: PathBuf,
}

impl LocalBlobStore {
    pub async fn new(root: impl Into<PathBuf>) -> Result<Self, AppError> {
        let root = root.into();
        fs::create_dir_all(root.join("blobs"))
            .await
            .map_err(io_error)?;
        fs::create_dir_all(root.join("staging"))
            .await
            .map_err(io_error)?;
        Ok(Self { root })
    }

    fn checked_path(&self, key: &str) -> Result<PathBuf, AppError> {
        let path = Path::new(key);
        if path.is_absolute()
            || path
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
        {
            return Err(AppError::Internal("非法存储对象键".to_string()));
        }
        Ok(self.root.join(path))
    }

    fn upload_dir(&self, session_id: &str) -> Result<PathBuf, AppError> {
        if session_id.is_empty()
            || !session_id
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '-')
        {
            return Err(AppError::BadRequest("上传会话标识无效".to_string()));
        }
        Ok(self.root.join("staging").join(session_id))
    }
}

#[async_trait]
impl BlobStore for LocalBlobStore {
    async fn write_part(
        &self,
        session_id: &str,
        part_no: i64,
        mut stream: ChunkStream,
        max_bytes: u64,
    ) -> Result<StoredObject, AppError> {
        let directory = self.upload_dir(session_id)?;
        fs::create_dir_all(&directory).await.map_err(io_error)?;
        let target = directory.join(format!("{part_no}.part"));
        let temporary = directory.join(format!("{part_no}.tmp"));
        let mut file = fs::File::create(&temporary).await.map_err(io_error)?;
        let mut hasher = Sha256::new();
        let mut size = 0_u64;
        while let Some(chunk) = stream.next().await {
            let chunk =
                chunk.map_err(|error| AppError::BadRequest(format!("读取上传流失败: {error}")))?;
            size = size.saturating_add(chunk.len() as u64);
            if size > max_bytes {
                let _ = fs::remove_file(&temporary).await;
                return Err(AppError::PayloadTooLarge("分片超过大小限制".to_string()));
            }
            hasher.update(&chunk);
            file.write_all(&chunk).await.map_err(io_error)?;
        }
        file.flush().await.map_err(io_error)?;
        file.sync_all().await.map_err(io_error)?;
        drop(file);
        fs::rename(&temporary, &target).await.map_err(io_error)?;
        Ok(StoredObject {
            size_bytes: i64::try_from(size)
                .map_err(|_| AppError::PayloadTooLarge("分片过大".to_string()))?,
            checksum_sha256: hex::encode(hasher.finalize()),
        })
    }

    async fn assemble_upload(
        &self,
        session_id: &str,
        part_numbers: &[i64],
        target_key: &str,
    ) -> Result<StoredObject, AppError> {
        let directory = self.upload_dir(session_id)?;
        let target = self.checked_path(target_key)?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).await.map_err(io_error)?;
        }
        let temporary = target.with_extension("assembling");
        let mut output = fs::File::create(&temporary).await.map_err(io_error)?;
        let mut hasher = Sha256::new();
        let mut total = 0_u64;
        for part_no in part_numbers {
            let mut part = fs::File::open(directory.join(format!("{part_no}.part")))
                .await
                .map_err(|error| {
                    AppError::Conflict(format!("分片 {part_no} 暂存文件缺失: {error}"))
                })?;
            let mut buffer = vec![0_u8; 256 * 1024];
            loop {
                let count = part.read(&mut buffer).await.map_err(io_error)?;
                if count == 0 {
                    break;
                }
                hasher.update(&buffer[..count]);
                output.write_all(&buffer[..count]).await.map_err(io_error)?;
                total = total.saturating_add(count as u64);
            }
        }
        output.flush().await.map_err(io_error)?;
        output.sync_all().await.map_err(io_error)?;
        drop(output);
        fs::rename(&temporary, &target).await.map_err(io_error)?;
        Ok(StoredObject {
            size_bytes: i64::try_from(total)
                .map_err(|_| AppError::PayloadTooLarge("对象过大".to_string()))?,
            checksum_sha256: hex::encode(hasher.finalize()),
        })
    }

    async fn checksum_upload(
        &self,
        session_id: &str,
        part_numbers: &[i64],
    ) -> Result<StoredObject, AppError> {
        let directory = self.upload_dir(session_id)?;
        let mut hasher = Sha256::new();
        let mut total = 0_u64;
        let mut buffer = vec![0_u8; 256 * 1024];
        for part_no in part_numbers {
            let mut part = fs::File::open(directory.join(format!("{part_no}.part")))
                .await
                .map_err(|error| {
                    AppError::Conflict(format!("分片 {part_no} 暂存文件缺失: {error}"))
                })?;
            loop {
                let count = part.read(&mut buffer).await.map_err(io_error)?;
                if count == 0 {
                    break;
                }
                hasher.update(&buffer[..count]);
                total = total.saturating_add(count as u64);
            }
        }
        Ok(StoredObject {
            size_bytes: i64::try_from(total)
                .map_err(|_| AppError::PayloadTooLarge("对象过大".to_string()))?,
            checksum_sha256: hex::encode(hasher.finalize()),
        })
    }

    async fn put_bytes(&self, target_key: &str, bytes: Bytes) -> Result<StoredObject, AppError> {
        let target = self.checked_path(target_key)?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).await.map_err(io_error)?;
        }
        let temporary = target.with_extension(format!("tmp-{}", uuid::Uuid::now_v7()));
        let mut file = fs::File::create(&temporary).await.map_err(io_error)?;
        file.write_all(&bytes).await.map_err(io_error)?;
        file.flush().await.map_err(io_error)?;
        file.sync_all().await.map_err(io_error)?;
        drop(file);
        fs::rename(&temporary, &target).await.map_err(io_error)?;
        let digest = Sha256::digest(&bytes);
        Ok(StoredObject {
            size_bytes: i64::try_from(bytes.len())
                .map_err(|_| AppError::PayloadTooLarge("对象过大".to_string()))?,
            checksum_sha256: hex::encode(digest),
        })
    }

    async fn copy_to_path(&self, storage_key: &str, target: &Path) -> Result<(), AppError> {
        let source = self.checked_path(storage_key)?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).await.map_err(io_error)?;
        }
        fs::copy(&source, target).await.map_err(io_error)?;
        Ok(())
    }

    async fn put_file(&self, target_key: &str, source: &Path) -> Result<StoredObject, AppError> {
        let target = self.checked_path(target_key)?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).await.map_err(io_error)?;
        }
        let temporary = target.with_extension(format!("tmp-{}", uuid::Uuid::now_v7()));
        let mut input = fs::File::open(source).await.map_err(io_error)?;
        let mut output = fs::File::create(&temporary).await.map_err(io_error)?;
        let mut hasher = Sha256::new();
        let mut total = 0_u64;
        let mut buffer = vec![0_u8; 256 * 1024];
        loop {
            let count = input.read(&mut buffer).await.map_err(io_error)?;
            if count == 0 {
                break;
            }
            hasher.update(&buffer[..count]);
            output.write_all(&buffer[..count]).await.map_err(io_error)?;
            total = total.saturating_add(count as u64);
        }
        output.flush().await.map_err(io_error)?;
        output.sync_all().await.map_err(io_error)?;
        drop(output);
        fs::rename(&temporary, &target).await.map_err(io_error)?;
        Ok(StoredObject {
            size_bytes: i64::try_from(total)
                .map_err(|_| AppError::PayloadTooLarge("派生对象过大".to_string()))?,
            checksum_sha256: hex::encode(hasher.finalize()),
        })
    }

    async fn open(
        &self,
        storage_key: &str,
        offset: u64,
        length: u64,
    ) -> Result<ByteReader, AppError> {
        let path = self.checked_path(storage_key)?;
        let mut file = fs::File::open(&path).await.map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                AppError::NotFound("物理对象不存在".to_string())
            } else {
                io_error(error)
            }
        })?;
        file.seek(std::io::SeekFrom::Start(offset))
            .await
            .map_err(io_error)?;
        Ok(Box::pin(file.take(length)))
    }

    async fn delete(&self, storage_key: &str) -> Result<(), AppError> {
        let path = self.checked_path(storage_key)?;
        match fs::remove_file(path).await {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(io_error(error)),
        }
    }

    async fn discard_upload(&self, session_id: &str) -> Result<(), AppError> {
        let directory = self.upload_dir(session_id)?;
        match fs::remove_dir_all(directory).await {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(io_error(error)),
        }
    }
}

fn io_error(error: std::io::Error) -> AppError {
    AppError::Internal(format!("本地存储 I/O 失败: {error}"))
}
