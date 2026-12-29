use super::*;

impl DriveService {
    pub async fn cleanup(&self) -> Result<CleanupReport, AppError> {
        self.reload_storage_settings().await?;
        let retention_days = self.site_settings().await?.trash_retention_days;
        let mut report = self.store.cleanup(self.clock.now(), retention_days).await?;
        let locators = report.orphan_object_keys.clone();
        let mut deleted = Vec::with_capacity(locators.len());
        for locator in &locators {
            match self.blobs.delete(locator).await {
                Ok(()) => deleted.push(locator.clone()),
                Err(error) => {
                    tracing::warn!(%error, storage_id = %locator.storage_id, key = %locator.key, "删除孤立对象失败")
                }
            }
        }
        report.removed_blobs = self.store.confirm_blob_deletions(&deleted).await?;
        let garbage = report.garbage_object_keys.clone();
        let mut deleted_garbage = Vec::with_capacity(garbage.len());
        for locator in &garbage {
            match self.blobs.delete(locator).await {
                Ok(()) => deleted_garbage.push(locator.clone()),
                Err(error) => {
                    tracing::warn!(%error, storage_id = %locator.storage_id, key = %locator.key, "回收迁移旧副本失败")
                }
            }
        }
        report.expired_migration_copies = self.store.confirm_storage_gc(&deleted_garbage).await?;
        for session_id in &report.expired_upload_ids {
            if let Err(error) = self.blobs.discard_upload(session_id).await {
                tracing::warn!(%error, %session_id, "清理过期上传暂存失败");
            }
        }
        report.orphan_object_keys.clear();
        report.garbage_object_keys.clear();
        report.expired_upload_ids.clear();
        Ok(report)
    }

    pub async fn list_jobs(
        &self,
        state: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<crate::models::JobRecord>, AppError> {
        self.store.list_jobs(state, limit, offset).await
    }

    pub async fn retry_job(&self, job_id: &str) -> Result<bool, AppError> {
        self.store.retry_job(job_id, self.clock.now()).await
    }

    pub async fn latest_event_seq(&self, owner_id: &str) -> Result<i64, AppError> {
        self.store.latest_event_seq(owner_id).await
    }

    pub async fn events_after(
        &self,
        owner_id: &str,
        after: i64,
        limit: i64,
    ) -> Result<Vec<crate::models::ServerEvent>, AppError> {
        self.store.events_after(owner_id, after, limit).await
    }
}
