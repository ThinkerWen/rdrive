use std::{sync::Arc, time::Duration};

use anyhow::Context;
use rdrive::{ServerConfig, assemble, init_tracing};
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    init_tracing();
    let config = ServerConfig::from_env().context("读取 rdrive 配置失败")?;
    let bind = config.bind;
    let app = assemble(config).await.context("初始化 rdrive 失败")?;
    let listener = TcpListener::bind(bind)
        .await
        .with_context(|| format!("无法监听 {bind}"))?;
    let media_service = Arc::clone(&app.service);
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(3));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            match media_service.process_pending_media(8).await {
                Ok(0) => {}
                Ok(count) => tracing::debug!(count, "媒体预处理任务完成"),
                Err(error) => tracing::warn!(%error, "媒体预处理轮询失败"),
            }
        }
    });
    let backup_service = Arc::clone(&app.service);
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(60));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            match backup_service.run_due_backup().await {
                Ok(false) => {}
                Ok(true) => tracing::info!("定时备份已完成"),
                Err(error) => tracing::warn!(%error, "定时备份失败"),
            }
        }
    });
    tracing::info!(%bind, web_dir = %app.config.web_dir.display(), "rdrive 已启动");
    axum::serve(listener, app.router)
        .with_graceful_shutdown(rdrive::shutdown_signal())
        .await
        .context("HTTP 服务异常退出")?;
    Ok(())
}
