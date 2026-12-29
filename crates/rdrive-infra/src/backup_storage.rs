use std::{path::Path, sync::Arc};

use async_trait::async_trait;
use rdrive_application::{
    BackupRemoteSettings, BackupStorage, BackupStorageFactory, BackupStoredFile, BlobStore,
};
use rdrive_domain::{AppError, BlobLocator};
use tokio::io::AsyncWriteExt;

use crate::{LocalBlobStore, S3_STORAGE_ID, S3BlobStore, S3BlobStoreConfig};

pub struct S3BackupStorageFactory;

impl Default for S3BackupStorageFactory {
    fn default() -> Self {
        Self
    }
}

#[async_trait]
impl BackupStorageFactory for S3BackupStorageFactory {
    async fn create(
        &self,
        settings: &BackupRemoteSettings,
    ) -> Result<Arc<dyn BackupStorage>, AppError> {
        let staging_path = std::env::temp_dir().join("rdrive-backup-s3-staging");
        let staging = Arc::new(LocalBlobStore::new(staging_path).await?);
        let store = S3BlobStore::new(
            S3BlobStoreConfig {
                endpoint: settings.endpoint.clone(),
                region: settings.region.clone(),
                bucket: settings.bucket.clone(),
                prefix: settings.prefix.clone(),
                access_key: settings.access_key.clone(),
                secret_key: settings.secret_key.clone(),
            },
            staging,
        )?;
        Ok(Arc::new(S3BackupStorage { store }))
    }
}

struct S3BackupStorage {
    store: S3BlobStore,
}

impl S3BackupStorage {
    fn locator(key: &str) -> BlobLocator {
        BlobLocator::new(S3_STORAGE_ID, key)
    }
}

#[async_trait]
impl BackupStorage for S3BackupStorage {
    async fn put_file(&self, key: &str, source: &Path) -> Result<(), AppError> {
        self.store.put_file(&Self::locator(key), source).await?;
        Ok(())
    }

    async fn copy_to_path(&self, key: &str, target: &Path) -> Result<(), AppError> {
        let locator = Self::locator(key);
        let size = self.store.object_size(&locator).await?;
        let mut reader = self.store.open(&locator, 0, size).await?;
        let mut output = tokio::fs::File::create(target)
            .await
            .map_err(|error| AppError::Internal(format!("创建远程备份下载文件失败: {error}")))?;
        tokio::io::copy(&mut reader, &mut output)
            .await
            .map_err(|error| AppError::Internal(format!("下载远程备份失败: {error}")))?;
        output
            .flush()
            .await
            .map_err(|error| AppError::Internal(format!("刷新远程备份文件失败: {error}")))?;
        Ok(())
    }

    async fn delete_prefix(&self, prefix: &str) -> Result<(), AppError> {
        for (key, _) in self.store.list_keys(prefix).await? {
            self.store.delete(&Self::locator(&key)).await?;
        }
        Ok(())
    }

    async fn list(&self, prefix: &str) -> Result<Vec<BackupStoredFile>, AppError> {
        Ok(self
            .store
            .list_keys(prefix)
            .await?
            .into_iter()
            .map(|(key, size_bytes)| BackupStoredFile { key, size_bytes })
            .collect())
    }
}
