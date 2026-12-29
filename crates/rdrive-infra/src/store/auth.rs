use super::*;

impl SqliteStore {
    pub(crate) async fn create_initial_user(&self, user: &User) -> Result<User, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
            .fetch_one(&mut *tx)
            .await
            .map_err(database_error)?;
        if count > 0 {
            return Err(AppError::Conflict("系统已经初始化".to_string()));
        }
        sqlx::query(
            "INSERT INTO users(id, username, password_hash, quota_bytes, used_bytes, reserved_bytes, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&user.id)
        .bind(&user.username)
        .bind(&user.password_hash)
        .bind(user.quota_bytes)
        .bind(user.used_bytes)
        .bind(user.reserved_bytes)
        .bind(user.created_at)
        .execute(&mut *tx)
        .await
        .map_err(|error| map_write_error(error, "用户名已存在"))?;
        sqlx::query(
            "INSERT INTO sync_sequences(owner_id, current_seq, min_retained_seq) VALUES (?, 0, 0)",
        )
        .bind(&user.id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok(user.clone())
    }

    pub(crate) async fn user_by_username(&self, username: &str) -> Result<Option<User>, AppError> {
        let row = sqlx::query(
            "SELECT u.*,
                    (SELECT a.updated_at FROM user_avatars a WHERE a.owner_id = u.id)
                        AS avatar_updated_at
             FROM users u
             WHERE u.username = ?",
        )
        .bind(username)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        row.as_ref()
            .map(row_to_user)
            .transpose()
            .map_err(database_error)
    }

    pub(crate) async fn user_by_id(&self, user_id: &str) -> Result<Option<User>, AppError> {
        let row = sqlx::query(
            "SELECT u.*,
                    (SELECT a.updated_at FROM user_avatars a WHERE a.owner_id = u.id)
                        AS avatar_updated_at
             FROM users u
             WHERE u.id = ?",
        )
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        row.as_ref()
            .map(row_to_user)
            .transpose()
            .map_err(database_error)
    }

    pub(crate) async fn user_avatar(
        &self,
        owner_id: &str,
    ) -> Result<Option<StoredUserAvatar>, AppError> {
        let row = sqlx::query(
            "SELECT owner_id, storage_id, storage_key, mime_type, size_bytes, updated_at
             FROM user_avatars
             WHERE owner_id = ?",
        )
        .bind(owner_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        row.as_ref()
            .map(row_to_user_avatar)
            .transpose()
            .map_err(database_error)
    }

    pub(crate) async fn replace_user_avatar(
        &self,
        avatar: &StoredUserAvatar,
    ) -> Result<Option<StoredUserAvatar>, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let previous = sqlx::query(
            "SELECT owner_id, storage_id, storage_key, mime_type, size_bytes, updated_at
             FROM user_avatars
             WHERE owner_id = ?",
        )
        .bind(&avatar.owner_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?
        .as_ref()
        .map(row_to_user_avatar)
        .transpose()
        .map_err(database_error)?;
        sqlx::query(
            "INSERT INTO user_avatars(
                 owner_id, storage_id, storage_key, mime_type, size_bytes, updated_at
             ) VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(owner_id) DO UPDATE SET
                 storage_id = excluded.storage_id,
                 storage_key = excluded.storage_key,
                 mime_type = excluded.mime_type,
                 size_bytes = excluded.size_bytes,
                 updated_at = excluded.updated_at",
        )
        .bind(&avatar.owner_id)
        .bind(&avatar.storage_id)
        .bind(&avatar.storage_key)
        .bind(&avatar.mime_type)
        .bind(avatar.size_bytes)
        .bind(avatar.updated_at)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok(previous)
    }

    pub(crate) async fn delete_user_avatar(
        &self,
        owner_id: &str,
    ) -> Result<Option<StoredUserAvatar>, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let previous = sqlx::query(
            "SELECT owner_id, storage_id, storage_key, mime_type, size_bytes, updated_at
             FROM user_avatars
             WHERE owner_id = ?",
        )
        .bind(owner_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?
        .as_ref()
        .map(row_to_user_avatar)
        .transpose()
        .map_err(database_error)?;
        sqlx::query("DELETE FROM user_avatars WHERE owner_id = ?")
            .bind(owner_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok(previous)
    }

    pub(crate) async fn insert_session(
        &self,
        session_id: &str,
        user_id: &str,
        token_hash: &str,
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        sqlx::query(
            "INSERT INTO sessions(id, user_id, token_hash, expires_at, created_at, last_seen_at)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(session_id)
        .bind(user_id)
        .bind(token_hash)
        .bind(expires_at)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(|error| map_write_error(error, "会话冲突"))?;
        Ok(())
    }

    pub(crate) async fn user_by_session(
        &self,
        token_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<User>, AppError> {
        let row = sqlx::query(
            "SELECT u.*,
                    (SELECT a.updated_at FROM user_avatars a WHERE a.owner_id = u.id)
                        AS avatar_updated_at
             FROM sessions s
             JOIN users u ON u.id = s.user_id
             WHERE s.token_hash = ? AND s.expires_at > ?",
        )
        .bind(token_hash)
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        if row.is_some() {
            sqlx::query("UPDATE sessions SET last_seen_at = ? WHERE token_hash = ?")
                .bind(now)
                .bind(token_hash)
                .execute(&self.pool)
                .await
                .map_err(database_error)?;
        }
        row.as_ref()
            .map(row_to_user)
            .transpose()
            .map_err(database_error)
    }

    pub(crate) async fn session_active(
        &self,
        owner_id: &str,
        hash: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM sessions WHERE token_hash=? AND user_id=? AND expires_at>?)",
        )
        .bind(hash)
        .bind(owner_id)
        .bind(now)
        .fetch_one(&self.pool)
        .await
        .map_err(database_error)
    }

    pub(crate) async fn delete_session(&self, token_hash: &str) -> Result<(), AppError> {
        sqlx::query("DELETE FROM sessions WHERE token_hash = ?")
            .bind(token_hash)
            .execute(&self.pool)
            .await
            .map_err(database_error)?;
        Ok(())
    }

    pub(crate) async fn insert_api_token(&self, token: &ApiTokenRecord) -> Result<(), AppError> {
        sqlx::query(
            "INSERT INTO api_tokens(
                id, owner_id, name, purpose, key_id, token_hash, display_prefix,
                display_suffix, scopes, created_at, last_used_at, expires_at, revoked_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&token.id)
        .bind(&token.owner_id)
        .bind(&token.name)
        .bind(&token.purpose)
        .bind(&token.key_id)
        .bind(&token.token_hash)
        .bind(&token.display_prefix)
        .bind(&token.display_suffix)
        .bind(&token.scopes)
        .bind(token.created_at)
        .bind(token.last_used_at)
        .bind(token.expires_at)
        .bind(token.revoked_at)
        .execute(&self.pool)
        .await
        .map_err(|error| map_write_error(error, "访问令牌标识冲突"))?;
        Ok(())
    }

    pub(crate) async fn revoke_api_tokens(
        &self,
        owner_id: &str,
        purpose: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        sqlx::query(
            "UPDATE api_tokens SET revoked_at = ?
             WHERE owner_id = ? AND purpose = ? AND revoked_at IS NULL",
        )
        .bind(now)
        .bind(owner_id)
        .bind(purpose)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(())
    }

    pub(crate) async fn active_api_token(
        &self,
        owner_id: &str,
        purpose: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<ApiTokenRecord>, AppError> {
        let row = sqlx::query(
            "SELECT * FROM api_tokens
             WHERE owner_id = ? AND purpose = ? AND revoked_at IS NULL
               AND (expires_at IS NULL OR expires_at > ?)
             ORDER BY created_at DESC, id DESC
             LIMIT 1",
        )
        .bind(owner_id)
        .bind(purpose)
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        row.as_ref()
            .map(row_to_api_token)
            .transpose()
            .map_err(database_error)
    }

    pub(crate) async fn api_token_by_key_id(
        &self,
        key_id: &str,
    ) -> Result<Option<ApiTokenRecord>, AppError> {
        let row = sqlx::query("SELECT * FROM api_tokens WHERE key_id = ?")
            .bind(key_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(database_error)?;
        row.as_ref()
            .map(row_to_api_token)
            .transpose()
            .map_err(database_error)
    }

    pub(crate) async fn touch_api_token(
        &self,
        token_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let threshold = now - chrono::Duration::minutes(1);
        sqlx::query(
            "UPDATE api_tokens SET last_used_at = ?
             WHERE id = ? AND (last_used_at IS NULL OR last_used_at <= ?)",
        )
        .bind(now)
        .bind(token_id)
        .bind(threshold)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(())
    }
}
