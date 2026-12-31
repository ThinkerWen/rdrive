use super::*;

impl SqliteStore {
    pub(crate) async fn site_overrides(
        &self,
    ) -> Result<rdrive_application::SiteOverrides, AppError> {
        let value: Option<String> =
            sqlx::query_scalar("SELECT value FROM app_settings WHERE key = 'site'")
                .fetch_optional(&self.pool)
                .await
                .map_err(database_error)?;
        value
            .map(|raw| serde_json::from_str(&raw))
            .transpose()
            .map(Option::unwrap_or_default)
            .map_err(|error| AppError::Internal(format!("解析站点设置失败: {error}")))
    }

    pub(crate) async fn patch_site_overrides(
        &self,
        settings: serde_json::Value,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        sqlx::query("INSERT INTO schema_meta(key, value, updated_at) VALUES ('setting/site', ?, ?)
            ON CONFLICT(key) DO UPDATE SET value = json_patch(schema_meta.value, excluded.value), updated_at = excluded.updated_at")
            .bind(settings.to_string()).bind(now).execute(&self.pool).await.map_err(database_error)?;
        Ok(())
    }

    pub(crate) async fn has_users(&self) -> Result<bool, AppError> {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
            .fetch_one(&self.pool)
            .await
            .map_err(database_error)?;
        Ok(count > 0)
    }

    pub(crate) async fn storage_settings(&self) -> Result<Option<StoredStorageSettings>, AppError> {
        let row = sqlx::query("SELECT value, updated_at FROM app_settings WHERE key = 'storage'")
            .fetch_optional(&self.pool)
            .await
            .map_err(database_error)?;
        row.map(|row| {
            let value: String = row.try_get("value").map_err(database_error)?;
            let settings = serde_json::from_str::<StorageSettings>(&value)
                .map_err(|error| AppError::Internal(format!("解析存储配置失败: {error}")))?;
            let updated_at: DateTime<Utc> = row.try_get("updated_at").map_err(database_error)?;
            Ok(StoredStorageSettings {
                settings,
                updated_at,
            })
        })
        .transpose()
    }

    pub(crate) async fn save_storage_settings(
        &self,
        settings: &StorageSettings,
        now: DateTime<Utc>,
    ) -> Result<StoredStorageSettings, AppError> {
        let value = serde_json::to_string(settings)
            .map_err(|error| AppError::Internal(format!("序列化存储配置失败: {error}")))?;
        sqlx::query(
            "INSERT INTO schema_meta(key, value, updated_at)
             VALUES ('setting/storage', ?, ?)
             ON CONFLICT(key) DO UPDATE SET
                 value = excluded.value,
                 updated_at = excluded.updated_at",
        )
        .bind(&value)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(StoredStorageSettings {
            settings: settings.clone(),
            updated_at: now,
        })
    }

    pub(crate) async fn storage_has_objects(&self, storage_id: &str) -> Result<bool, AppError> {
        let exists: i64 = sqlx::query_scalar(
            "SELECT CASE
                 WHEN EXISTS (SELECT 1 FROM blobs WHERE storage_id = ?)
                   OR EXISTS (SELECT 1 FROM media_derivatives WHERE storage_id = ?)
                   OR EXISTS (SELECT 1 FROM user_avatars WHERE storage_id = ?)
                 THEN 1 ELSE 0 END",
        )
        .bind(storage_id)
        .bind(storage_id)
        .bind(storage_id)
        .fetch_one(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(exists > 0)
    }

    async fn imagebed_config_values(&self) -> Result<(bool, bool), AppError> {
        let value: Option<String> =
            sqlx::query_scalar("SELECT value FROM app_settings WHERE key = 'imagebed'")
                .fetch_optional(&self.pool)
                .await
                .map_err(database_error)?;
        let Some(value) = value else {
            return Ok((false, true));
        };
        let value = serde_json::from_str::<serde_json::Value>(&value)
            .map_err(|error| AppError::Internal(format!("解析图床设置失败: {error}")))?;
        let enabled = value
            .get("enabled")
            .and_then(serde_json::Value::as_bool)
            .or_else(|| value.as_bool())
            .unwrap_or(false);
        let compression_enabled = value
            .get("compress_images")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true);
        Ok((enabled, compression_enabled))
    }

    async fn save_imagebed_config_values(
        &self,
        enabled: bool,
        compression_enabled: bool,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let value = serde_json::json!({
            "enabled": enabled,
            "compress_images": compression_enabled,
        })
        .to_string();
        sqlx::query(
            "INSERT INTO schema_meta(key, value, updated_at)
             VALUES ('setting/imagebed', ?, ?)
             ON CONFLICT(key) DO UPDATE SET
                 value = excluded.value,
                 updated_at = excluded.updated_at",
        )
        .bind(value)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(())
    }

    pub(crate) async fn imagebed_enabled(&self) -> Result<bool, AppError> {
        Ok(self.imagebed_config_values().await?.0)
    }

    pub(crate) async fn imagebed_compression_enabled(&self) -> Result<bool, AppError> {
        Ok(self.imagebed_config_values().await?.1)
    }

    pub(crate) async fn save_imagebed_enabled(
        &self,
        enabled: bool,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let compression_enabled = self.imagebed_compression_enabled().await?;
        self.save_imagebed_config_values(enabled, compression_enabled, now)
            .await
    }

    pub(crate) async fn save_imagebed_compression_enabled(
        &self,
        enabled: bool,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let imagebed_enabled = self.imagebed_enabled().await?;
        self.save_imagebed_config_values(imagebed_enabled, enabled, now)
            .await
    }

    pub(crate) async fn instance_id(&self) -> Result<Option<String>, AppError> {
        sqlx::query_scalar("SELECT value FROM app_settings WHERE key = 'instance_id'")
            .fetch_optional(&self.pool)
            .await
            .map_err(database_error)
    }

    pub(crate) async fn save_instance_id(
        &self,
        instance_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        sqlx::query(
            "INSERT INTO schema_meta(key, value, updated_at)
             VALUES ('setting/instance_id', ?, ?)
             ON CONFLICT(key) DO NOTHING",
        )
        .bind(instance_id)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(())
    }
}
