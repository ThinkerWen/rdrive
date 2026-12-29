use std::{sync::Arc, time::Duration};

use rdrive_application::{CleanupReport, DriveService};
use rdrive_domain::AppError;

pub struct MaintenanceWorker {
    service: Arc<DriveService>,
}

impl MaintenanceWorker {
    pub fn new(service: Arc<DriveService>) -> Self {
        Self { service }
    }

    pub async fn run_once(&self) -> Result<CleanupReport, AppError> {
        self.service.cleanup().await
    }

    pub async fn run_forever<F>(&self, interval: Duration, shutdown: F)
    where
        F: std::future::Future<Output = ()> + Send,
    {
        tokio::pin!(shutdown);
        let mut ticker = tokio::time::interval(interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    if let Err(error) = self.service.process_pending_media(16).await {
                        tracing::error!(%error, "媒体预处理任务失败");
                    }
                    match self.run_once().await {
                        Ok(report) => {
                            tracing::debug!(
                                expired_uploads = report.expired_uploads,
                                removed_blobs = report.removed_blobs,
                                removed_changes = report.removed_changes,
                                removed_sync_mutations = report.removed_sync_mutations,
                                "维护任务完成"
                            );
                        }
                        Err(error) => tracing::error!(%error, "维护任务失败"),
                    }
                }
                _ = &mut shutdown => break,
            }
        }
    }
}
