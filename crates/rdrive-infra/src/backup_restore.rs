use std::{
    path::{Component, Path, PathBuf},
    time::Duration,
};

use rdrive_application::{BackupManifest, BackupStorageFactory, StorageObjectKind};
use rdrive_domain::AppError;
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use tokio::io::AsyncReadExt;

#[derive(Debug, Clone, Serialize)]
pub struct BundleReport {
    pub id: String,
    pub object_count: i64,
    pub database_bytes: i64,
    pub object_bytes: i64,
}

pub async fn verify_bundle(source: &Path) -> Result<BundleReport, AppError> {
    let manifest = load_and_verify_bundle(source).await?;
    Ok(report(&manifest))
}

pub async fn verify_remote_bundle(
    database: &Path,
    backup_id: &str,
) -> Result<BundleReport, AppError> {
    let temporary = tempfile::tempdir()
        .map_err(|error| AppError::Internal(format!("创建远程备份校验目录失败: {error}")))?;
    download_remote_bundle(database, backup_id, temporary.path()).await?;
    verify_bundle(temporary.path()).await
}

pub async fn restore_remote_bundle(
    database: &Path,
    backup_id: &str,
    destination: &Path,
) -> Result<BundleReport, AppError> {
    let temporary = tempfile::tempdir()
        .map_err(|error| AppError::Internal(format!("创建远程备份下载目录失败: {error}")))?;
    download_remote_bundle(database, backup_id, temporary.path()).await?;
    restore_bundle(temporary.path(), destination).await
}

async fn download_remote_bundle(
    database: &Path,
    backup_id: &str,
    destination: &Path,
) -> Result<(), AppError> {
    if backup_id.is_empty()
        || backup_id.len() > 128
        || !backup_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(AppError::BadRequest("备份标识格式无效".to_string()));
    }
    let options = SqliteConnectOptions::new()
        .filename(database)
        .create_if_missing(false)
        .read_only(true)
        .busy_timeout(Duration::from_secs(8));
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .map_err(database_error)?;
    let raw: Option<String> =
        sqlx::query_scalar("SELECT value FROM app_settings WHERE key = 'backup_settings'")
            .fetch_optional(&pool)
            .await
            .map_err(database_error)?;
    pool.close().await;
    let settings: rdrive_application::BackupSettings = serde_json::from_str(
        &raw.ok_or_else(|| AppError::NotFound("数据库中没有远程备份设置".to_string()))?,
    )
    .map_err(|error| AppError::BadRequest(format!("解析备份设置失败: {error}")))?;
    if settings.destination != rdrive_application::BackupDestination::S3 {
        return Err(AppError::BadRequest(
            "当前备份目标不是远程 S3 存储".to_string(),
        ));
    }
    let remote = settings
        .s3
        .as_ref()
        .ok_or_else(|| AppError::BadRequest("远程备份配置不完整".to_string()))?;
    let storage = crate::backup_storage::S3BackupStorageFactory
        .create(remote)
        .await?;
    tokio::fs::create_dir_all(destination)
        .await
        .map_err(|error| AppError::Internal(format!("创建远程备份目录失败: {error}")))?;
    let manifest_path = safe_join(destination, "manifest.json")?;
    storage
        .copy_to_path(&format!("{backup_id}/manifest.json"), &manifest_path)
        .await?;
    let bytes = tokio::fs::read(&manifest_path)
        .await
        .map_err(|error| AppError::Internal(format!("读取远程清单失败: {error}")))?;
    let manifest: BackupManifest = serde_json::from_slice(&bytes)
        .map_err(|error| AppError::BadRequest(format!("远程备份清单格式无效: {error}")))?;
    if manifest.id != backup_id || manifest.format_version != 1 {
        return Err(AppError::BadRequest("远程备份清单与标识不匹配".to_string()));
    }
    let database_path = safe_join(destination, &manifest.database.path)?;
    if let Some(parent) = database_path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|error| AppError::Internal(format!("创建下载目录失败: {error}")))?;
    }
    storage
        .copy_to_path(
            &format!("{backup_id}/{}", manifest.database.path),
            &database_path,
        )
        .await?;
    for object in &manifest.objects {
        let path = safe_join(destination, &object.backup_path)?;
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|error| AppError::Internal(format!("创建下载目录失败: {error}")))?;
        }
        storage
            .copy_to_path(&format!("{backup_id}/{}", object.backup_path), &path)
            .await?;
    }
    Ok(())
}

pub async fn restore_bundle(source: &Path, destination: &Path) -> Result<BundleReport, AppError> {
    let manifest = load_and_verify_bundle(source).await?;
    if destination.exists() {
        return Err(AppError::Conflict(
            "恢复目标已存在，请选择一个全新的空目录".to_string(),
        ));
    }
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    tokio::fs::create_dir_all(parent)
        .await
        .map_err(|error| AppError::Internal(format!("创建恢复父目录失败: {error}")))?;
    let staging = parent.join(format!(".rdrive-restore-{}", uuid::Uuid::now_v7()));
    tokio::fs::create_dir_all(staging.join("objects"))
        .await
        .map_err(|error| AppError::Internal(format!("创建恢复暂存目录失败: {error}")))?;
    restrict_directory(&staging).await?;

    let result = async {
        let source_database = safe_join(source, &manifest.database.path)?;
        let restored_database = staging.join("rdrive.db");
        tokio::fs::copy(&source_database, &restored_database)
            .await
            .map_err(|error| AppError::Internal(format!("复制数据库备份失败: {error}")))?;
        restrict_file(&restored_database).await?;
        let (database_size, database_checksum) = checksum_file(&restored_database).await?;
        if database_size != u64::try_from(manifest.database.size_bytes).unwrap_or(u64::MAX)
            || database_checksum != manifest.database.checksum_sha256
        {
            return Err(AppError::Conflict("恢复副本数据库校验失败".to_string()));
        }
        crate::schema::verify(&restored_database).await?;

        let mut object_rewrites = Vec::with_capacity(manifest.objects.len());
        for object in &manifest.objects {
            let source_object = safe_join(source, &object.backup_path)?;
            let restored_key = restored_object_key(object.kind, &object.id);
            let destination_object = safe_join(&staging.join("objects"), &restored_key)?;
            if let Some(parent) = destination_object.parent() {
                tokio::fs::create_dir_all(parent).await.map_err(|error| {
                    AppError::Internal(format!("创建恢复对象目录失败: {error}"))
                })?;
                restrict_directory(parent).await?;
            }
            tokio::fs::copy(&source_object, &destination_object)
                .await
                .map_err(|error| AppError::Internal(format!("复制备份对象失败: {error}")))?;
            restrict_file(&destination_object).await?;
            let (size, checksum) = checksum_file(&destination_object).await?;
            if size != u64::try_from(object.size_bytes).unwrap_or(u64::MAX)
                || object
                    .checksum_sha256
                    .as_deref()
                    .is_some_and(|expected| expected != checksum)
            {
                return Err(AppError::Conflict(format!(
                    "恢复对象 {} 校验失败",
                    object.id
                )));
            }
            object_rewrites.push((object, restored_key));
        }

        rewrite_database(&restored_database, &object_rewrites).await?;
        crate::schema::verify(&restored_database).await?;
        tokio::fs::rename(&staging, destination)
            .await
            .map_err(|error| AppError::Internal(format!("提交恢复目录失败: {error}")))?;
        Ok(report(&manifest))
    }
    .await;
    if result.is_err() {
        let _ = tokio::fs::remove_dir_all(&staging).await;
    }
    result
}

async fn load_and_verify_bundle(source: &Path) -> Result<BackupManifest, AppError> {
    let manifest_path = safe_join(source, "manifest.json")?;
    let bytes = tokio::fs::read(&manifest_path)
        .await
        .map_err(|error| AppError::Internal(format!("读取备份清单失败: {error}")))?;
    let manifest: BackupManifest = serde_json::from_slice(&bytes)
        .map_err(|error| AppError::BadRequest(format!("备份清单格式无效: {error}")))?;
    if manifest.format_version != 1 {
        return Err(AppError::BadRequest("不支持的备份清单版本".to_string()));
    }
    let database_path = safe_join(source, &manifest.database.path)?;
    let (size, checksum) = checksum_file(&database_path).await?;
    if size != u64::try_from(manifest.database.size_bytes).unwrap_or(u64::MAX)
        || checksum != manifest.database.checksum_sha256
    {
        return Err(AppError::Conflict(
            "备份数据库大小或校验值不一致".to_string(),
        ));
    }
    crate::schema::verify(&database_path).await?;
    for object in &manifest.objects {
        let path = safe_join(source, &object.backup_path)?;
        let (size, checksum) = checksum_file(&path).await?;
        if size != u64::try_from(object.size_bytes).unwrap_or(u64::MAX)
            || object
                .checksum_sha256
                .as_deref()
                .is_some_and(|expected| expected != checksum)
        {
            return Err(AppError::Conflict(format!(
                "备份对象 {} 大小或校验值不一致",
                object.id
            )));
        }
    }
    Ok(manifest)
}

async fn rewrite_database(
    database: &Path,
    objects: &[(&rdrive_application::BackupObjectManifest, String)],
) -> Result<(), AppError> {
    let options = SqliteConnectOptions::new()
        .filename(database)
        .create_if_missing(false)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(8));
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .map_err(database_error)?;
    let result = async {
        let mut tx = pool.begin().await.map_err(database_error)?;
        for (object, key) in objects {
            let changed = match object.kind {
                StorageObjectKind::Blob => sqlx::query(
                    "UPDATE blobs SET storage_id = 'local', storage_key = ? WHERE id = ?",
                )
                .bind(key)
                .bind(&object.id)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?
                .rows_affected(),
                StorageObjectKind::Derivative => sqlx::query(
                    "UPDATE media_derivatives
                     SET storage_id = 'local', storage_key = ?
                     WHERE id = ?",
                )
                .bind(key)
                .bind(&object.id)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?
                .rows_affected(),
                StorageObjectKind::Avatar => sqlx::query(
                    "UPDATE users
                     SET avatar_storage_id = 'local', avatar_key = ?
                     WHERE id = ? AND avatar_key IS NOT NULL",
                )
                .bind(key)
                .bind(&object.id)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?
                .rows_affected(),
            };
            if changed != 1 {
                return Err(AppError::Conflict(format!(
                    "备份对象 {} 的数据库引用不存在",
                    object.id
                )));
            }
        }
        sqlx::query("DELETE FROM blobs WHERE state IN ('derivative', 'deleting')")
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        sqlx::query("DELETE FROM media_derivatives")
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        sqlx::query(
            "UPDATE media_assets
             SET processing_status = 'pending', processing_error = NULL,
                 processing_attempts = 0, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
             WHERE EXISTS (
                 SELECT 1 FROM nodes n
                 WHERE n.file_id = media_assets.file_id
                   AND n.owner_id = media_assets.owner_id
                   AND n.space = 'default' AND n.in_trash = 0 AND n.kind = 'file'
             )",
        )
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        sqlx::query("DELETE FROM storage_gc_queue")
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        sqlx::query("DELETE FROM backup_object_pins")
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        sqlx::query(
            "UPDATE jobs
             SET state = 'cancelled',
                 payload = json_set(payload, '$.cancel_requested', 1),
                 finished_at = updated_at,
                 lease_token = NULL,
                 lease_expires_at = NULL,
                 locked_by = NULL,
                 last_error = '实例已从备份恢复，原迁移任务已终止'
             WHERE kind = 'storage_migration' AND state IN ('queued', 'running')",
        )
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        sqlx::query(
            "INSERT INTO schema_meta(key, value, updated_at)
             VALUES ('setting/storage', '{\"backend\":\"local\",\"s3\":null}', strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
             ON CONFLICT(key) DO UPDATE SET
                 value = excluded.value,
                 updated_at = excluded.updated_at",
        )
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        sqlx::query("DELETE FROM schema_meta WHERE key IN ('setting/backup_settings', 'setting/backup_state')")
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        sqlx::query("DELETE FROM sync_snapshots")
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        sqlx::query("DELETE FROM sync_changes")
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        sqlx::query(
            "UPDATE users
             SET current_seq = CASE
                     WHEN current_seq < 1000000000000000 THEN 1000000000000001
                     ELSE current_seq + 1
                 END,
                 min_retained_seq = CASE
                     WHEN current_seq < 1000000000000000 THEN 1000000000000001
                     ELSE current_seq + 1
                 END",
        )
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        sqlx::query(
            "UPDATE upload_sessions
             SET state = 'expired', reserved_bytes = 0,
                 updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
             WHERE state = 'initialized'",
        )
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        sqlx::query("UPDATE users SET reserved_bytes = 0")
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        sqlx::query(
            "UPDATE jobs
             SET state = 'queued', lease_token = NULL, lease_expires_at = NULL,
                 locked_at = NULL, locked_by = NULL,
                 run_after = strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
                 updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
             WHERE state = 'running'",
        )
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok::<(), AppError>(())
    }
    .await;
    pool.close().await;
    result
}

fn report(manifest: &BackupManifest) -> BundleReport {
    BundleReport {
        id: manifest.id.clone(),
        object_count: manifest.object_count,
        database_bytes: manifest.database.size_bytes,
        object_bytes: manifest.object_bytes,
    }
}

async fn checksum_file(path: &Path) -> Result<(u64, String), AppError> {
    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|error| AppError::Internal(format!("读取备份文件失败: {error}")))?;
    let mut hasher = Sha256::new();
    let mut total = 0_u64;
    let mut buffer = vec![0_u8; 256 * 1024];
    loop {
        let count = file
            .read(&mut buffer)
            .await
            .map_err(|error| AppError::Internal(format!("读取备份文件失败: {error}")))?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
        total += count as u64;
    }
    Ok((total, hex::encode(hasher.finalize())))
}

fn restored_object_key(kind: StorageObjectKind, id: &str) -> String {
    format!("restored/{}/{}.bin", kind.as_str(), safe_file_stem(id))
}

fn safe_file_stem(value: &str) -> String {
    if !value.is_empty()
        && value.len() <= 128
        && value
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
    {
        value.to_string()
    } else {
        hex::encode(Sha256::digest(value.as_bytes()))[..32].to_string()
    }
}

fn safe_join(root: &Path, relative: &str) -> Result<PathBuf, AppError> {
    let relative = Path::new(relative);
    if relative.is_absolute()
        || relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(AppError::BadRequest("备份清单包含非法路径".to_string()));
    }
    Ok(root.join(relative))
}

async fn restrict_directory(path: &Path) -> Result<(), AppError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tokio::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
            .await
            .map_err(|error| AppError::Internal(format!("设置恢复目录权限失败: {error}")))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

async fn restrict_file(path: &Path) -> Result<(), AppError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tokio::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .await
            .map_err(|error| AppError::Internal(format!("设置恢复文件权限失败: {error}")))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn database_error(error: sqlx::Error) -> AppError {
    AppError::Internal(format!("恢复数据库写入失败: {error}"))
}
