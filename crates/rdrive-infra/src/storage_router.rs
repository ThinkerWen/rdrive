use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, RwLock},
};

use async_trait::async_trait;
use bytes::Bytes;
use rdrive_application::{
    BlobStore, ByteReader, ChunkStream, StorageBackend, StorageSettings, StoredObject,
};
use rdrive_domain::{AppError, BlobLocator, LOCAL_STORAGE_ID};

use crate::s3_storage::{S3_STORAGE_ID, S3BlobStore, S3BlobStoreConfig};
use crate::storage::LocalBlobStore;

pub struct StorageRouter {
    local: Arc<LocalBlobStore>,
    state: RwLock<RouterState>,
}

struct RouterState {
    default_storage_id: &'static str,
    backends: HashMap<String, Arc<dyn BlobStore>>,
}

impl StorageRouter {
    pub fn new(
        local: Arc<LocalBlobStore>,
        default_storage_id: impl Into<String>,
        backends: Vec<(String, Arc<dyn BlobStore>)>,
    ) -> Result<Self, AppError> {
        let default_storage_id = default_storage_id.into();
        validate_storage_id(&default_storage_id)?;
        let mut registry: HashMap<String, Arc<dyn BlobStore>> = HashMap::new();
        registry.insert(
            LOCAL_STORAGE_ID.to_string(),
            Arc::clone(&local) as Arc<dyn BlobStore>,
        );
        for (storage_id, backend) in backends {
            validate_storage_id(&storage_id)?;
            if storage_id == LOCAL_STORAGE_ID {
                return Err(AppError::Internal("本地存储后端标识不能被覆盖".to_string()));
            }
            if storage_id != backend.default_storage_id() {
                return Err(AppError::Internal(format!(
                    "存储后端标识不一致: router={storage_id}, backend={}",
                    backend.default_storage_id()
                )));
            }
            if registry.insert(storage_id.clone(), backend).is_some() {
                return Err(AppError::Internal(format!(
                    "存储后端标识重复: {storage_id}"
                )));
            }
        }
        if !registry.contains_key(&default_storage_id) {
            return Err(AppError::Internal(format!(
                "默认存储后端未注册: {default_storage_id}"
            )));
        }
        let default_storage_id = match default_storage_id.as_str() {
            LOCAL_STORAGE_ID => LOCAL_STORAGE_ID,
            S3_STORAGE_ID => S3_STORAGE_ID,
            other => {
                return Err(AppError::Internal(format!("不支持的默认存储后端: {other}")));
            }
        };
        Ok(Self {
            local,
            state: RwLock::new(RouterState {
                default_storage_id,
                backends: registry,
            }),
        })
    }

    pub fn from_settings(
        local: Arc<LocalBlobStore>,
        settings: &StorageSettings,
    ) -> Result<Self, AppError> {
        let router = Self::new(local, LOCAL_STORAGE_ID, Vec::new())?;
        router.apply_settings(settings)?;
        Ok(router)
    }

    pub fn apply_settings(&self, settings: &StorageSettings) -> Result<(), AppError> {
        let mut state = self
            .state
            .write()
            .map_err(|_| AppError::Internal("存储路由锁已损坏".to_string()))?;
        if let Some(s3_settings) = settings.s3.as_ref() {
            let s3 = Arc::new(S3BlobStore::new(
                S3BlobStoreConfig::from(s3_settings),
                Arc::clone(&self.local),
            )?);
            state
                .backends
                .insert(S3_STORAGE_ID.to_string(), s3 as Arc<dyn BlobStore>);
        }
        let next_default = match settings.backend {
            StorageBackend::Local => LOCAL_STORAGE_ID,
            StorageBackend::S3 => {
                if !state.backends.contains_key(S3_STORAGE_ID) {
                    return Err(AppError::BadRequest("尚未配置 S3 存储".to_string()));
                }
                S3_STORAGE_ID
            }
        };
        state.default_storage_id = next_default;
        Ok(())
    }

    fn backend(&self, locator: &BlobLocator) -> Result<Arc<dyn BlobStore>, AppError> {
        self.state
            .read()
            .map_err(|_| AppError::Internal("存储路由锁已损坏".to_string()))?
            .backends
            .get(&locator.storage_id)
            .cloned()
            .ok_or_else(|| AppError::Internal(format!("未知存储后端: {}", locator.storage_id)))
    }
}

#[async_trait]
impl BlobStore for StorageRouter {
    fn default_storage_id(&self) -> &str {
        self.state
            .read()
            .map(|state| state.default_storage_id)
            .unwrap_or(LOCAL_STORAGE_ID)
    }

    async fn apply_storage_settings(&self, settings: &StorageSettings) -> Result<(), AppError> {
        self.apply_settings(settings)
    }

    async fn write_part(
        &self,
        session_id: &str,
        part_no: i64,
        stream: ChunkStream,
        max_bytes: u64,
    ) -> Result<StoredObject, AppError> {
        self.local
            .write_part(session_id, part_no, stream, max_bytes)
            .await
    }

    async fn assemble_upload(
        &self,
        session_id: &str,
        part_numbers: &[i64],
        target: &BlobLocator,
    ) -> Result<StoredObject, AppError> {
        self.backend(target)?
            .assemble_upload(session_id, part_numbers, target)
            .await
    }

    async fn checksum_upload(
        &self,
        session_id: &str,
        part_numbers: &[i64],
    ) -> Result<StoredObject, AppError> {
        self.local.checksum_upload(session_id, part_numbers).await
    }

    async fn put_bytes(
        &self,
        target: &BlobLocator,
        bytes: Bytes,
    ) -> Result<StoredObject, AppError> {
        self.backend(target)?.put_bytes(target, bytes).await
    }

    async fn copy_to_path(&self, source: &BlobLocator, target: &Path) -> Result<(), AppError> {
        self.backend(source)?.copy_to_path(source, target).await
    }

    async fn put_file(
        &self,
        target: &BlobLocator,
        source: &Path,
    ) -> Result<StoredObject, AppError> {
        self.backend(target)?.put_file(target, source).await
    }

    async fn open(
        &self,
        source: &BlobLocator,
        offset: u64,
        length: u64,
    ) -> Result<ByteReader, AppError> {
        self.backend(source)?.open(source, offset, length).await
    }

    async fn object_size(&self, source: &BlobLocator) -> Result<u64, AppError> {
        self.backend(source)?.object_size(source).await
    }

    async fn delete(&self, target: &BlobLocator) -> Result<(), AppError> {
        self.backend(target)?.delete(target).await
    }

    async fn discard_upload(&self, session_id: &str) -> Result<(), AppError> {
        self.local.discard_upload(session_id).await
    }
}

fn validate_storage_id(storage_id: &str) -> Result<(), AppError> {
    if storage_id.is_empty()
        || !storage_id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
    {
        return Err(AppError::Internal(format!(
            "存储后端标识无效: {storage_id}"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rdrive_application::S3StorageSettings;

    #[tokio::test]
    async fn router_routes_local_locator_and_rejects_unknown_backend() {
        let directory = tempfile::tempdir().unwrap();
        let local = Arc::new(
            LocalBlobStore::new(directory.path().join("objects"))
                .await
                .unwrap(),
        );
        let router = StorageRouter::new(local, LOCAL_STORAGE_ID, Vec::new()).unwrap();
        let locator = BlobLocator::local("blobs/example");
        router
            .put_bytes(&locator, Bytes::from_static(b"hello"))
            .await
            .unwrap();
        let mut reader = router.open(&locator, 1, 3).await.unwrap();
        let mut bytes = Vec::new();
        tokio::io::AsyncReadExt::read_to_end(&mut reader, &mut bytes)
            .await
            .unwrap();
        assert_eq!(bytes, b"ell");
        assert!(matches!(
            router
                .open(&BlobLocator::new("missing", "blobs/example"), 0, 1)
                .await,
            Err(AppError::Internal(_))
        ));
    }

    #[tokio::test]
    async fn router_keeps_legacy_local_objects_readable_when_s3_is_default() {
        let directory = tempfile::tempdir().unwrap();
        let local = Arc::new(
            LocalBlobStore::new(directory.path().join("objects"))
                .await
                .unwrap(),
        );
        let legacy_locator = BlobLocator::local("blobs/legacy");
        local
            .put_bytes(&legacy_locator, Bytes::from_static(b"legacy-local"))
            .await
            .unwrap();
        let s3 = Arc::new(
            S3BlobStore::new(
                S3BlobStoreConfig {
                    endpoint: "http://127.0.0.1:1".to_string(),
                    region: "us-east-1".to_string(),
                    bucket: "rdrive".to_string(),
                    prefix: "objects".to_string(),
                    access_key: "test".to_string(),
                    secret_key: "test".to_string(),
                },
                Arc::clone(&local),
            )
            .unwrap(),
        );
        let router = StorageRouter::new(
            local,
            S3_STORAGE_ID,
            vec![(S3_STORAGE_ID.to_string(), s3 as Arc<dyn BlobStore>)],
        )
        .unwrap();
        assert_eq!(router.default_storage_id(), S3_STORAGE_ID);
        let mut reader = router.open(&legacy_locator, 0, 12).await.unwrap();
        let mut bytes = Vec::new();
        tokio::io::AsyncReadExt::read_to_end(&mut reader, &mut bytes)
            .await
            .unwrap();
        assert_eq!(bytes, b"legacy-local");
    }

    #[test]
    fn router_validates_default_backend_registration() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let local = Arc::new(
            runtime
                .block_on(LocalBlobStore::new(directory.path().join("objects")))
                .unwrap(),
        );
        assert!(StorageRouter::new(local, "s3", Vec::new()).is_err());
    }

    #[tokio::test]
    async fn router_switches_default_backend_and_keeps_local_objects_readable() {
        let directory = tempfile::tempdir().unwrap();
        let local = Arc::new(
            LocalBlobStore::new(directory.path().join("objects"))
                .await
                .unwrap(),
        );
        let locator = BlobLocator::local("blobs/local-before-switch");
        local
            .put_bytes(&locator, Bytes::from_static(b"local-object"))
            .await
            .unwrap();
        let router = StorageRouter::new(local, LOCAL_STORAGE_ID, Vec::new()).unwrap();
        let s3 = S3StorageSettings {
            endpoint: "http://127.0.0.1:1".to_string(),
            region: "us-east-1".to_string(),
            bucket: "rdrive".to_string(),
            prefix: "objects".to_string(),
            access_key: "access".to_string(),
            secret_key: "secret".to_string(),
        };
        router
            .apply_settings(&StorageSettings {
                backend: StorageBackend::S3,
                s3: Some(s3.clone()),
            })
            .unwrap();
        assert_eq!(router.default_storage_id(), S3_STORAGE_ID);
        let mut reader = router.open(&locator, 0, 12).await.unwrap();
        let mut bytes = Vec::new();
        tokio::io::AsyncReadExt::read_to_end(&mut reader, &mut bytes)
            .await
            .unwrap();
        assert_eq!(bytes, b"local-object");

        router
            .apply_settings(&StorageSettings {
                backend: StorageBackend::Local,
                s3: Some(s3),
            })
            .unwrap();
        assert_eq!(router.default_storage_id(), LOCAL_STORAGE_ID);
    }
}
