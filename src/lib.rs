use std::{net::SocketAddr, path::PathBuf, sync::Arc};

use axum::Router;
use rdrive_application::{
    AppConfig, BlobStore, DriveService, DriveStore, S3StorageSettings, StorageBackend,
    StorageSettings, StorageSettingsSource,
};
use rdrive_http::{HttpOptions, build_router};
use rdrive_infra::{
    Argon2PasswordHasher, LocalBlobStore, LocalMediaProcessor, S3BlobStoreConfig, SqliteStore,
    StorageRouter, SystemClock,
};

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub bind: SocketAddr,
    pub database_path: PathBuf,
    pub storage_path: PathBuf,
    pub storage: StorageConfig,
    pub storage_source: StorageSettingsSource,
    pub web_dir: PathBuf,
    pub cookie_secure: bool,
    pub cors_origin: Option<String>,
    pub maintenance_interval_seconds: u64,
    pub app: AppConfig,
}

#[derive(Debug, Clone)]
pub enum StorageConfig {
    Local,
    S3(S3BlobStoreConfig),
}

impl ServerConfig {
    pub fn from_env() -> anyhow::Result<Self> {
        dotenvy::dotenv().ok();
        let data_dir = std::env::var("RDRIVE_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("data"));
        let bind = std::env::var("RDRIVE_BIND")
            .unwrap_or_else(|_| "127.0.0.1:2778".to_string())
            .parse()?;
        let database_path = std::env::var("RDRIVE_DATABASE_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|_| data_dir.join("rdrive.db"));
        let storage_path = std::env::var("RDRIVE_STORAGE_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|_| data_dir.join("objects"));
        let storage_backend = std::env::var("RDRIVE_STORAGE_BACKEND")
            .unwrap_or_else(|_| "local".to_string())
            .trim()
            .to_ascii_lowercase();
        let storage_source = if std::env::var("RDRIVE_STORAGE_BACKEND")
            .ok()
            .is_some_and(|value| !value.trim().is_empty())
        {
            StorageSettingsSource::Environment
        } else {
            StorageSettingsSource::Default
        };
        let storage = match storage_backend.as_str() {
            "" | "local" => StorageConfig::Local,
            "s3" => StorageConfig::S3(S3BlobStoreConfig {
                endpoint: required_env("RDRIVE_S3_ENDPOINT")?,
                region: std::env::var("RDRIVE_S3_REGION")
                    .ok()
                    .filter(|value| !value.trim().is_empty())
                    .unwrap_or_else(|| "us-east-1".to_string()),
                bucket: required_env("RDRIVE_S3_BUCKET")?,
                prefix: std::env::var("RDRIVE_S3_PREFIX").unwrap_or_default(),
                access_key: required_env("RDRIVE_S3_ACCESS_KEY")?,
                secret_key: required_env("RDRIVE_S3_SECRET_KEY")?,
            }),
            other => {
                anyhow::bail!("不支持的 RDRIVE_STORAGE_BACKEND: {other}，可选值为 local 或 s3")
            }
        };
        let web_dir = std::env::var("RDRIVE_WEB_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("web/dist"));
        let backup_directory = std::env::var("RDRIVE_BACKUP_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| data_dir.join("backups"));
        let mut app = AppConfig {
            backup_directory,
            ..AppConfig::default()
        };
        if let Ok(value) = std::env::var("RDRIVE_DEFAULT_QUOTA_BYTES") {
            app.default_quota_bytes = value.parse()?;
        }
        if let Ok(value) = std::env::var("RDRIVE_MAX_PART_BYTES") {
            app.max_part_size = value.parse()?;
        }
        if let Ok(value) = std::env::var("RDRIVE_DEFAULT_CHUNK_BYTES") {
            app.default_chunk_size = value.parse()?;
        }
        if let Ok(value) = std::env::var("RDRIVE_MAX_IMAGEBED_BYTES") {
            app.max_imagebed_bytes = value.parse()?;
        }
        if let Ok(value) = std::env::var("RDRIVE_MAX_AVATAR_BYTES") {
            app.max_avatar_bytes = value.parse()?;
        }
        app.public_base_url = std::env::var("RDRIVE_PUBLIC_BASE_URL")
            .ok()
            .map(|value| value.trim().trim_end_matches('/').to_string())
            .filter(|value| !value.is_empty());
        Ok(Self {
            bind,
            database_path,
            storage_path,
            storage,
            storage_source,
            web_dir,
            cookie_secure: env_bool("RDRIVE_COOKIE_SECURE", false),
            cors_origin: std::env::var("RDRIVE_CORS_ORIGIN")
                .ok()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty()),
            maintenance_interval_seconds: std::env::var("RDRIVE_MAINTENANCE_INTERVAL_SECONDS")
                .ok()
                .and_then(|value| value.parse().ok())
                .unwrap_or(3600),
            app,
        })
    }
}

pub struct AssembledApp {
    pub config: ServerConfig,
    pub service: Arc<DriveService>,
    pub router: Router,
}

pub async fn assemble(config: ServerConfig) -> anyhow::Result<AssembledApp> {
    let store = Arc::new(SqliteStore::connect(&config.database_path).await?);
    let fallback_storage = storage_settings_from_config(&config.storage);
    let applied_storage = store
        .storage_settings()
        .await?
        .map(|record| record.settings)
        .unwrap_or_else(|| fallback_storage.clone());
    let local_blobs = Arc::new(LocalBlobStore::new(&config.storage_path).await?);
    let blobs: Arc<dyn BlobStore> =
        Arc::new(StorageRouter::from_settings(local_blobs, &applied_storage)?);
    let service = Arc::new(
        DriveService::new(
            store,
            blobs,
            Arc::new(Argon2PasswordHasher),
            Arc::new(SystemClock),
            Arc::new(LocalMediaProcessor::new()),
            config.app.clone(),
        )
        .with_storage_settings(applied_storage, fallback_storage, config.storage_source)
        .with_backup_storage_factory(Arc::new(rdrive_infra::S3BackupStorageFactory)),
    );
    let router = build_router(
        Arc::clone(&service),
        HttpOptions {
            web_dir: config.web_dir.clone(),
            cookie_secure: config.cookie_secure,
            cors_origin: config.cors_origin.clone(),
        },
    );
    Ok(AssembledApp {
        config,
        service,
        router,
    })
}

fn storage_settings_from_config(config: &StorageConfig) -> StorageSettings {
    match config {
        StorageConfig::Local => StorageSettings::default(),
        StorageConfig::S3(config) => StorageSettings {
            backend: StorageBackend::S3,
            s3: Some(S3StorageSettings {
                endpoint: config.endpoint.clone(),
                region: config.region.clone(),
                bucket: config.bucket.clone(),
                prefix: config.prefix.clone(),
                access_key: config.access_key.clone(),
                secret_key: config.secret_key.clone(),
            }),
        },
    }
}

pub fn init_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "rdrive=info,tower_http=info".into());
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
}

fn env_bool(name: &str, default: bool) -> bool {
    std::env::var(name)
        .ok()
        .map(|value| matches!(value.to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(default)
}

fn required_env(name: &str) -> anyhow::Result<String> {
    match std::env::var(name) {
        Ok(value) if !value.trim().is_empty() => Ok(value.trim().to_string()),
        Ok(_) => anyhow::bail!("{name} 不能为空"),
        Err(std::env::VarError::NotPresent) => anyhow::bail!("缺少必填环境变量 {name}"),
        Err(error) => Err(error.into()),
    }
}

pub async fn shutdown_signal() {
    let interrupt = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut signal) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            signal.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = interrupt => {}
        _ = terminate => {}
    }
    tracing::info!("正在优雅退出");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s3_config_debug_redacts_secret_values() {
        let config = S3BlobStoreConfig {
            endpoint: "http://127.0.0.1:9000".to_string(),
            region: "us-east-1".to_string(),
            bucket: "rdrive".to_string(),
            prefix: "objects".to_string(),
            access_key: "access-value".to_string(),
            secret_key: "secret-value".to_string(),
        };
        let debug = format!(
            "{:?}",
            ServerConfig {
                bind: "127.0.0.1:2778".parse().unwrap(),
                database_path: PathBuf::from("rdrive.db"),
                storage_path: PathBuf::from("objects"),
                storage: StorageConfig::S3(config),
                storage_source: StorageSettingsSource::Environment,
                web_dir: PathBuf::from("web/dist"),
                cookie_secure: false,
                cors_origin: None,
                maintenance_interval_seconds: 3600,
                app: AppConfig::default(),
            }
        );
        assert!(!debug.contains("access-value"));
        assert!(!debug.contains("secret-value"));
        assert!(debug.contains("<redacted>"));
    }
}
