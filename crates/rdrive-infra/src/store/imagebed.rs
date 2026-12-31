use super::*;

impl SqliteStore {
    pub(crate) async fn insert_image_publication(
        &self,
        publication: &NewImagePublication,
    ) -> Result<bool, AppError> {
        let result = sqlx::query(
            "INSERT INTO image_publications(
                id, owner_id, node_id, node_version_id, slug, extension, representation,
                mime_type, size_bytes, checksum_sha256, status, expires_at, revoked_at, created_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'active', ?, NULL, ?)
             ON CONFLICT(slug) DO NOTHING",
        )
        .bind(&publication.id)
        .bind(&publication.owner_id)
        .bind(&publication.node_id)
        .bind(&publication.node_version_id)
        .bind(&publication.slug)
        .bind(&publication.extension)
        .bind(&publication.representation)
        .bind(&publication.mime_type)
        .bind(publication.size_bytes)
        .bind(&publication.checksum_sha256)
        .bind(publication.expires_at)
        .bind(publication.created_at)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(result.rows_affected() == 1)
    }

    pub(crate) async fn image_publication_by_slug(
        &self,
        slug: &str,
        extension: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<StoredImagePublication>, AppError> {
        let _ = now;
        let row = sqlx::query(
            "SELECT p.id, p.owner_id, p.node_id, n.name AS node_name, p.slug, p.extension,
                    p.mime_type, p.size_bytes, p.checksum_sha256, b.storage_id, b.storage_key,
                    p.expires_at, p.status, p.created_at
             FROM image_publications p
             JOIN nodes n ON n.id = p.node_id AND n.owner_id = p.owner_id
             JOIN node_versions v ON v.id = p.node_version_id AND v.node_id = p.node_id
             JOIN blobs b ON b.id = v.blob_id
             WHERE p.slug = ? AND p.extension = ? AND n.in_trash = 0",
        )
        .bind(slug)
        .bind(extension)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        row.as_ref()
            .map(row_to_image_publication)
            .transpose()
            .map_err(database_error)
    }

    pub(crate) async fn image_publication_by_id(
        &self,
        owner_id: &str,
        id: &str,
    ) -> Result<Option<StoredImagePublication>, AppError> {
        let row = sqlx::query(
            "SELECT p.id, p.owner_id, p.node_id, n.name AS node_name, p.slug, p.extension,
                    p.mime_type, p.size_bytes, p.checksum_sha256, b.storage_id, b.storage_key,
                    p.expires_at, p.status, p.created_at
             FROM image_publications p
             JOIN nodes n ON n.id = p.node_id AND n.owner_id = p.owner_id
             JOIN node_versions v ON v.id = p.node_version_id AND v.node_id = p.node_id
             JOIN blobs b ON b.id = v.blob_id
             WHERE p.id = ? AND p.owner_id = ?",
        )
        .bind(id)
        .bind(owner_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        row.as_ref()
            .map(row_to_image_publication)
            .transpose()
            .map_err(database_error)
    }

    pub(crate) async fn list_image_publications(
        &self,
        owner_id: &str,
        now: DateTime<Utc>,
    ) -> Result<Vec<StoredImagePublication>, AppError> {
        let rows = sqlx::query(
            "SELECT p.id, p.owner_id, p.node_id, n.name AS node_name, p.slug, p.extension,
                    p.mime_type, p.size_bytes, p.checksum_sha256, b.storage_id, b.storage_key,
                    p.expires_at, p.status, p.created_at
             FROM image_publications p
             JOIN nodes n ON n.id = p.node_id AND n.owner_id = p.owner_id
             JOIN node_versions v ON v.id = p.node_version_id AND v.node_id = p.node_id
             JOIN blobs b ON b.id = v.blob_id
             WHERE p.owner_id = ?
               AND p.status = 'active'
               AND p.revoked_at IS NULL
               AND n.in_trash = 0
               AND (p.expires_at IS NULL OR p.expires_at > ?)
             ORDER BY p.created_at DESC",
        )
        .bind(owner_id)
        .bind(now)
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        rows.iter()
            .map(row_to_image_publication)
            .collect::<Result<Vec<_>, _>>()
            .map_err(database_error)
    }

    pub(crate) async fn imagebed_request(
        &self,
        owner_id: &str,
        idempotency_key: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<StoredImagebedRequest>, AppError> {
        let row = sqlx::query(
            "SELECT request_hash AS checksum_sha256, result_json AS response_json
             FROM request_results
             WHERE owner_id = ? AND request_id = ? AND expires_at > ?",
        )
        .bind(owner_id)
        .bind(idempotency_key)
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        row.map(|row| {
            Ok(StoredImagebedRequest {
                checksum_sha256: row.try_get("checksum_sha256").map_err(database_error)?,
                response_json: row.try_get("response_json").map_err(database_error)?,
            })
        })
        .transpose()
    }

    pub(crate) async fn save_imagebed_request(
        &self,
        owner_id: &str,
        idempotency_key: &str,
        checksum_sha256: &str,
        response_json: &str,
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        let result = sqlx::query(
            "INSERT INTO request_results(
                owner_id, request_id, request_hash, result_json, expires_at, created_at
             ) VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(owner_id, request_id) DO NOTHING",
        )
        .bind(owner_id)
        .bind(idempotency_key)
        .bind(checksum_sha256)
        .bind(response_json)
        .bind(expires_at)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(result.rows_affected() == 1)
    }
}
