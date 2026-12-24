use std::{net::SocketAddr, path::PathBuf, sync::Arc};

use axum::Router;
use rdrive_application::{AppConfig, DriveService};
use rdrive_http::{HttpOptions, build_router};
use rdrive_infra::{
    Argon2PasswordHasher, LocalBlobStore, LocalMediaProcessor, SqliteStore, SystemClock,
};

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub bind: SocketAddr,
    pub database_path: PathBuf,
    pub storage_path: PathBuf,
    pub web_dir: PathBuf,
    pub cookie_secure: bool,
    pub cors_origin: Option<String>,
    pub maintenance_interval_seconds: u64,
    pub app: AppConfig,
}

impl ServerConfig {
    pub fn from_env() -> anyhow::Result<Self> {
        dotenvy::dotenv().ok();
        let data_dir = std::env::var("RDRIVE_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("data"));
        let bind = std::env::var("RDRIVE_BIND")
            .unwrap_or_else(|_| "127.0.0.1:7331".to_string())
            .parse()?;
        let database_path = std::env::var("RDRIVE_DATABASE_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|_| data_dir.join("rdrive.db"));
        let storage_path = std::env::var("RDRIVE_STORAGE_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|_| data_dir.join("objects"));
        let web_dir = std::env::var("RDRIVE_WEB_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("web/dist"));
        let mut app = AppConfig::default();
        if let Ok(value) = std::env::var("RDRIVE_DEFAULT_QUOTA_BYTES") {
            app.default_quota_bytes = value.parse()?;
        }
        if let Ok(value) = std::env::var("RDRIVE_MAX_PART_BYTES") {
            app.max_part_size = value.parse()?;
        }
        if let Ok(value) = std::env::var("RDRIVE_DEFAULT_CHUNK_BYTES") {
            app.default_chunk_size = value.parse()?;
        }
        Ok(Self {
            bind,
            database_path,
            storage_path,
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
    let blobs = Arc::new(LocalBlobStore::new(&config.storage_path).await?);
    let service = Arc::new(DriveService::new(
        store,
        blobs,
        Arc::new(Argon2PasswordHasher),
        Arc::new(SystemClock),
        Arc::new(LocalMediaProcessor::new()),
        config.app.clone(),
    ));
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
