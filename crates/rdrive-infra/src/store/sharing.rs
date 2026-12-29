use super::*;

impl SqliteStore {
    pub(crate) async fn insert_access_link(
        &self,
        link: &AccessLink,
    ) -> Result<AccessLink, AppError> {
        sqlx::query(
            "INSERT INTO access_links(
                id, token, owner_id, target_node_id, target_name, capabilities, password_hash,
                expires_at, max_views, max_downloads, view_count, download_count, status,
                created_at, last_accessed_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&link.id)
        .bind(&link.token)
        .bind(&link.owner_id)
        .bind(&link.target_node_id)
        .bind(&link.target_name)
        .bind(&link.capabilities)
        .bind(&link.password_hash)
        .bind(link.expires_at)
        .bind(link.max_views)
        .bind(link.max_downloads)
        .bind(link.view_count)
        .bind(link.download_count)
        .bind(&link.status)
        .bind(link.created_at)
        .bind(link.last_accessed_at)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(link.clone())
    }

    pub(crate) async fn list_access_links(
        &self,
        owner_id: &str,
    ) -> Result<Vec<AccessLink>, AppError> {
        let rows = sqlx::query(
            "SELECT * FROM access_links WHERE owner_id = ? ORDER BY created_at DESC, id",
        )
        .bind(owner_id)
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        rows.iter()
            .map(row_to_link)
            .collect::<Result<_, _>>()
            .map_err(database_error)
    }

    pub(crate) async fn access_link(&self, token: &str) -> Result<Option<AccessLink>, AppError> {
        let row = sqlx::query("SELECT * FROM access_links WHERE token = ?")
            .bind(token)
            .fetch_optional(&self.pool)
            .await
            .map_err(database_error)?;
        row.as_ref()
            .map(row_to_link)
            .transpose()
            .map_err(database_error)
    }

    pub(crate) async fn revoke_access_link(
        &self,
        owner_id: &str,
        link_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let result = sqlx::query(
            "UPDATE access_links SET status = 'revoked', last_accessed_at = COALESCE(last_accessed_at, ?)
             WHERE id = ? AND owner_id = ?",
        )
        .bind(now)
        .bind(link_id)
        .bind(owner_id)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound("访问链接不存在".to_string()));
        }
        Ok(())
    }

    pub(crate) async fn update_access_link_password(
        &self,
        owner_id: &str,
        link_id: &str,
        password_hash: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<AccessLink, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let row = sqlx::query(
            "UPDATE access_links SET password_hash = ?
             WHERE id = ? AND owner_id = ? AND status = 'active'
               AND (expires_at IS NULL OR expires_at > ?)
             RETURNING *",
        )
        .bind(password_hash)
        .bind(link_id)
        .bind(owner_id)
        .bind(now)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?
        .ok_or_else(|| AppError::NotFound("访问链接不存在或已失效".to_string()))?;
        sqlx::query(
            "UPDATE access_grants SET revoked_at = ?
             WHERE link_id = ? AND revoked_at IS NULL",
        )
        .bind(now)
        .bind(link_id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        let link = row_to_link(&row).map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok(link)
    }

    pub(crate) async fn increment_link_view(
        &self,
        link_id: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        let result = sqlx::query(
            "UPDATE access_links
             SET view_count = view_count + 1, last_accessed_at = ?
             WHERE id = ? AND status = 'active'
               AND (max_views IS NULL OR view_count < max_views)",
        )
        .bind(now)
        .bind(link_id)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(result.rows_affected() == 1)
    }

    pub(crate) async fn increment_link_download(
        &self,
        link_id: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        let result = sqlx::query(
            "UPDATE access_links
             SET download_count = download_count + 1, last_accessed_at = ?
             WHERE id = ? AND status = 'active'
               AND (max_downloads IS NULL OR download_count < max_downloads)",
        )
        .bind(now)
        .bind(link_id)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(result.rows_affected() == 1)
    }

    pub(crate) async fn create_access_grant(
        &self,
        grant_id: &str,
        link_id: &str,
        token_hash: &str,
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        sqlx::query(
            "INSERT INTO access_grants(id, link_id, token_hash, expires_at, created_at)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(grant_id)
        .bind(link_id)
        .bind(token_hash)
        .bind(expires_at)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(())
    }

    pub(crate) async fn validate_access_grant(
        &self,
        link_id: &str,
        token_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        let found: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM access_grants
             WHERE link_id = ? AND token_hash = ? AND revoked_at IS NULL AND expires_at > ?",
        )
        .bind(link_id)
        .bind(token_hash)
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(found.is_some())
    }
}
