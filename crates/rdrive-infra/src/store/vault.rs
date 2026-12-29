use super::*;

impl SqliteStore {
    pub(crate) async fn vault_password_hash(
        &self,
        owner_id: &str,
    ) -> Result<Option<String>, AppError> {
        sqlx::query_scalar("SELECT password_hash FROM vault_settings WHERE owner_id = ?")
            .bind(owner_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(database_error)
    }

    pub(crate) async fn create_vault_password(
        &self,
        owner_id: &str,
        password_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        sqlx::query(
            "INSERT INTO vault_settings(owner_id, password_hash, created_at, updated_at)
             VALUES (?, ?, ?, ?)",
        )
        .bind(owner_id)
        .bind(password_hash)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(|error| map_write_error(error, "私密空间已经初始化"))?;
        Ok(())
    }

    pub(crate) async fn change_vault_password(
        &self,
        owner_id: &str,
        password_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let updated = sqlx::query(
            "UPDATE vault_settings SET password_hash = ?, updated_at = ? WHERE owner_id = ?",
        )
        .bind(password_hash)
        .bind(now)
        .bind(owner_id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        if updated.rows_affected() == 0 {
            return Ok(false);
        }
        sqlx::query(
            "UPDATE vault_grants SET revoked_at = ? WHERE owner_id = ? AND revoked_at IS NULL",
        )
        .bind(now)
        .bind(owner_id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok(true)
    }

    pub(crate) async fn insert_vault_grant(
        &self,
        grant_id: &str,
        owner_id: &str,
        token_hash: &str,
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        sqlx::query(
            "INSERT INTO vault_grants(id, owner_id, token_hash, expires_at, created_at)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(grant_id)
        .bind(owner_id)
        .bind(token_hash)
        .bind(expires_at)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(())
    }

    pub(crate) async fn vault_grant_expiry(
        &self,
        owner_id: &str,
        token_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<DateTime<Utc>>, AppError> {
        sqlx::query_scalar(
            "SELECT expires_at FROM vault_grants
             WHERE owner_id = ? AND token_hash = ? AND revoked_at IS NULL AND expires_at > ?",
        )
        .bind(owner_id)
        .bind(token_hash)
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)
    }

    pub(crate) async fn revoke_vault_grants(
        &self,
        owner_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        sqlx::query(
            "UPDATE vault_grants SET revoked_at = ? WHERE owner_id = ? AND revoked_at IS NULL",
        )
        .bind(now)
        .bind(owner_id)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(())
    }
}
