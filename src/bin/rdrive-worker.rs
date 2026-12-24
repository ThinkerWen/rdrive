use std::{sync::Arc, time::Duration};

use anyhow::Context;
use rdrive::{ServerConfig, assemble, init_tracing};
use rdrive_jobs::MaintenanceWorker;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    init_tracing();
    let config = ServerConfig::from_env().context("读取 rdrive 配置失败")?;
    let interval = Duration::from_secs(config.maintenance_interval_seconds.max(5));
    let app = assemble(config).await.context("初始化维护任务失败")?;
    let worker = Arc::new(MaintenanceWorker::new(Arc::clone(&app.service)));
    tracing::info!(?interval, "rdrive 维护任务已启动");
    worker
        .run_forever(interval, async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await;
    Ok(())
}
