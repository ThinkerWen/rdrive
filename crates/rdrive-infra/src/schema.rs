use std::path::Path;
use std::time::Duration;

use rdrive_domain::AppError;
use sqlx::{Connection, SqliteConnection, SqlitePool, sqlite::SqliteConnectOptions};

const FINAL_SCHEMA: &[(&str, &str)] = &[
    (
        "schema_meta",
        include_str!("../../../migrations/schema_meta.sql"),
    ),
    ("users", include_str!("../../../migrations/users.sql")),
    ("sessions", include_str!("../../../migrations/sessions.sql")),
    ("blobs", include_str!("../../../migrations/blobs.sql")),
    ("files", include_str!("../../../migrations/files.sql")),
    ("jobs", include_str!("../../../migrations/jobs.sql")),
    (
        "outbox_events",
        include_str!("../../../migrations/outbox_events.sql"),
    ),
    ("nodes", include_str!("../../../migrations/nodes.sql")),
    (
        "node_versions",
        include_str!("../../../migrations/node_versions.sql"),
    ),
    (
        "upload_sessions",
        include_str!("../../../migrations/upload_sessions.sql"),
    ),
    (
        "upload_parts",
        include_str!("../../../migrations/upload_parts.sql"),
    ),
    (
        "media_assets",
        include_str!("../../../migrations/media_assets.sql"),
    ),
    (
        "media_derivatives",
        include_str!("../../../migrations/media_derivatives.sql"),
    ),
    (
        "collections",
        include_str!("../../../migrations/collections.sql"),
    ),
    ("devices", include_str!("../../../migrations/devices.sql")),
    (
        "device_pairings",
        include_str!("../../../migrations/device_pairings.sql"),
    ),
    (
        "sync_changes",
        include_str!("../../../migrations/sync_changes.sql"),
    ),
    (
        "vault_grants",
        include_str!("../../../migrations/vault_grants.sql"),
    ),
    (
        "api_tokens",
        include_str!("../../../migrations/api_tokens.sql"),
    ),
    (
        "image_publications",
        include_str!("../../../migrations/image_publications.sql"),
    ),
    (
        "device_assets",
        include_str!("../../../migrations/device_assets.sql"),
    ),
    (
        "security_events",
        include_str!("../../../migrations/security_events.sql"),
    ),
    (
        "share_links",
        include_str!("../../../migrations/share_links.sql"),
    ),
    (
        "share_grants",
        include_str!("../../../migrations/share_grants.sql"),
    ),
    (
        "storage_gc_queue",
        include_str!("../../../migrations/storage_gc_queue.sql"),
    ),
    (
        "backup_object_pins",
        include_str!("../../../migrations/backup_object_pins.sql"),
    ),
    (
        "storage_migration_items",
        include_str!("../../../migrations/storage_migration_items.sql"),
    ),
    (
        "resource_links",
        include_str!("../../../migrations/resource_links.sql"),
    ),
    (
        "request_results",
        include_str!("../../../migrations/request_results.sql"),
    ),
    (
        "sync_snapshots",
        include_str!("../../../migrations/sync_snapshots.sql"),
    ),
];

fn failure(error: impl std::fmt::Display) -> AppError {
    AppError::Internal(format!("数据库结构初始化或校验失败: {error}"))
}

fn normalize_schema_sql(sql: &str) -> String {
    // SQLite preserves formatting and identifier quotes from CREATE statements.
    sql.chars()
        .filter(|character| !character.is_whitespace() && *character != '"')
        .collect()
}

fn connect_options(path: &Path, read_only: bool) -> SqliteConnectOptions {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(false)
        .busy_timeout(Duration::from_secs(8));
    if read_only {
        options.read_only(true)
    } else {
        options
    }
}

async fn check(db: &mut SqliteConnection) -> Result<(), AppError> {
    let status: String = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(&mut *db)
        .await
        .map_err(failure)?;
    if status != "ok"
        || sqlx::query("PRAGMA foreign_key_check")
            .fetch_optional(&mut *db)
            .await
            .map_err(failure)?
            .is_some()
    {
        return Err(failure("完整性或外键检查失败"));
    }
    Ok(())
}

async fn initialize_schema(db: &mut SqliteConnection) -> Result<(), AppError> {
    for (_, sql) in FINAL_SCHEMA {
        sqlx::raw_sql(sql)
            .execute(&mut *db)
            .await
            .map_err(failure)?;
    }
    Ok(())
}

async fn validate_schema(db: &mut SqliteConnection) -> Result<(), AppError> {
    let mut expected = SqliteConnection::connect("sqlite::memory:")
        .await
        .map_err(failure)?;
    for (_, sql) in FINAL_SCHEMA {
        sqlx::raw_sql(sql)
            .execute(&mut expected)
            .await
            .map_err(failure)?;
    }
    let schema = "SELECT name, sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' ORDER BY name";
    let expected_objects: std::collections::BTreeMap<String, String> =
        sqlx::query_as::<_, (String, String)>(schema)
            .fetch_all(&mut expected)
            .await
            .map_err(failure)?
            .into_iter()
            .map(|(name, sql)| (name, normalize_schema_sql(&sql)))
            .collect();
    let actual_objects: std::collections::BTreeMap<String, String> =
        sqlx::query_as::<_, (String, String)>(schema)
            .fetch_all(&mut *db)
            .await
            .map_err(failure)?
            .into_iter()
            .map(|(name, sql)| (name, normalize_schema_sql(&sql)))
            .collect();
    for (name, sql) in &expected_objects {
        match actual_objects.get(name) {
            None => return Err(failure(format!("缺少数据库对象: {name}"))),
            Some(actual) if actual != sql => {
                return Err(failure(format!("数据库对象结构不匹配: {name}")));
            }
            Some(_) => {}
        }
    }
    if let Some(name) = actual_objects
        .keys()
        .find(|name| !expected_objects.contains_key(*name))
    {
        return Err(failure(format!("存在不兼容的数据库对象: {name}")));
    }
    Ok(())
}

pub async fn verify(path: &Path) -> Result<(), AppError> {
    verify_owned(path.to_path_buf()).await
}

async fn verify_owned(path: std::path::PathBuf) -> Result<(), AppError> {
    let mut db = SqliteConnection::connect_with(&connect_options(&path, true))
        .await
        .map_err(failure)?;
    validate_schema(&mut db).await?;
    check(&mut db).await
}

pub async fn backup(path: &Path, destination: &Path) -> Result<(), AppError> {
    backup_owned(path.to_path_buf(), destination.to_path_buf()).await
}

async fn backup_owned(
    source: std::path::PathBuf,
    destination: std::path::PathBuf,
) -> Result<(), AppError> {
    if !source.is_file() {
        return Err(failure("要备份的数据库不存在"));
    }
    if destination.exists() {
        return Err(failure("备份目标已存在，请选择新路径"));
    }
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).map_err(failure)?;
    let filename = destination
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| failure("备份路径无效"))?;
    let temp = parent.join(format!(".{filename}.{}.tmp", uuid::Uuid::now_v7()));
    let temp_text = temp.to_str().ok_or_else(|| failure("备份路径无效"))?;
    let destination = destination.to_path_buf();
    let cleanup_temp = temp.clone();
    let temp_text = temp_text.to_string();
    // VACUUM INTO requires a destination that does not exist yet. Writing to a
    // sibling temp file lets us verify it before exposing the backup path.
    let mut db = match SqliteConnection::connect_with(&connect_options(&source, false)).await {
        Ok(db) => db,
        Err(error) => return Err(failure(error)),
    };
    if let Err(error) = sqlx::query("VACUUM INTO ?")
        .bind(&temp_text)
        .execute(&mut db)
        .await
    {
        let _ = std::fs::remove_file(&cleanup_temp);
        return Err(failure(error));
    }
    drop(db);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(error) = std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o600))
        {
            let _ = std::fs::remove_file(&cleanup_temp);
            return Err(failure(error));
        }
    }
    if let Err(error) = verify_owned(temp.clone()).await {
        let _ = std::fs::remove_file(&cleanup_temp);
        return Err(error);
    }
    if let Ok(file) = std::fs::File::open(&temp)
        && let Err(error) = file.sync_all()
    {
        let _ = std::fs::remove_file(&cleanup_temp);
        return Err(failure(error));
    }
    if let Err(error) = std::fs::rename(&temp, destination) {
        let _ = std::fs::remove_file(&cleanup_temp);
        return Err(failure(error));
    }
    Ok(())
}

pub async fn restore(source: &Path, destination: &Path) -> Result<(), AppError> {
    let source = source.to_path_buf();
    let destination = destination.to_path_buf();
    verify_owned(source.clone()).await?;
    backup_owned(source, destination.clone()).await?;
    verify_owned(destination).await
}

pub async fn ensure_schema(pool: &SqlitePool) -> Result<(), AppError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.map_err(failure)?;
    let empty: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%')",
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(failure)?;
    if empty {
        initialize_schema(&mut tx).await?;
    }
    validate_schema(&mut tx).await?;
    check(&mut tx).await?;
    tx.commit().await.map_err(failure)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::{SqliteJournalMode, SqlitePoolOptions};
    use tempfile::tempdir;

    async fn pool_at(path: &Path) -> SqlitePool {
        SqlitePoolOptions::new()
            .max_connections(2)
            .connect_with(
                connect_options(path, false)
                    .create_if_missing(true)
                    .journal_mode(SqliteJournalMode::Wal),
            )
            .await
            .unwrap()
    }

    #[test]
    fn final_schema_has_one_sql_file_per_table() {
        let mut names = std::collections::BTreeSet::new();
        for (name, sql) in FINAL_SCHEMA {
            assert!(names.insert(*name), "duplicate table file: {name}");
            assert_eq!(
                sql.matches("CREATE TABLE").count(),
                1,
                "{name}.sql must define exactly one table"
            );
            assert!(
                sql.contains(&format!("CREATE TABLE {name}")),
                "{name}.sql must define table {name}"
            );
        }
        assert_eq!(names.len(), 30);
    }

    #[tokio::test]
    async fn fresh_database_uses_current_schema_and_is_idempotent() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("rdrive.db");
        let pool = pool_at(&path).await;
        ensure_schema(&pool).await.unwrap();
        ensure_schema(&pool).await.unwrap();
        drop(pool);
        verify(&path).await.unwrap();
        assert!(
            !std::fs::read_dir(dir.path())
                .unwrap()
                .filter_map(Result::ok)
                .any(|entry| entry.file_name().to_string_lossy().contains(".backup")),
            "fresh install should not create a backup"
        );
        let mut db = SqliteConnection::connect_with(&connect_options(&path, true))
            .await
            .unwrap();
        let table_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master
             WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        )
        .fetch_one(&mut db)
        .await
        .unwrap();
        assert_eq!(table_count, 30);
        let schema_version_rows: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM schema_meta WHERE key = 'schema_version'")
                .fetch_one(&mut db)
                .await
                .unwrap();
        assert_eq!(schema_version_rows, 0);
    }

    #[tokio::test]
    async fn incompatible_database_is_rejected_without_modification() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("rdrive.db");
        let mut db =
            SqliteConnection::connect_with(&connect_options(&path, false).create_if_missing(true))
                .await
                .unwrap();
        sqlx::raw_sql(
            "CREATE TABLE schema_meta(
                 key TEXT PRIMARY KEY,
                 value TEXT NOT NULL,
                 version INTEGER,
                 updated_at TEXT,
                 applied_at TEXT
             );
             INSERT INTO schema_meta(key,value) VALUES ('schema_version','26');
             CREATE TABLE legacy_marker(value TEXT);",
        )
        .execute(&mut db)
        .await
        .unwrap();
        drop(db);
        let pool = pool_at(&path).await;
        assert!(ensure_schema(&pool).await.is_err());
        let version: String =
            sqlx::query_scalar("SELECT value FROM schema_meta WHERE key = 'schema_version'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(version, "26");
        let marker: Option<String> = sqlx::query_scalar(
            "SELECT name FROM sqlite_master WHERE type='table' AND name='legacy_marker'",
        )
        .fetch_optional(&pool)
        .await
        .unwrap();
        assert_eq!(marker.as_deref(), Some("legacy_marker"));
    }

    #[tokio::test]
    async fn backup_and_restore_current_schema() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("rdrive.db");
        let pool = pool_at(&path).await;
        ensure_schema(&pool).await.unwrap();
        drop(pool);
        let backup_path = dir.path().join("current.backup");
        backup(&path, &backup_path).await.unwrap();
        verify(&backup_path).await.unwrap();
        let restored = dir.path().join("restored.db");
        restore(&backup_path, &restored).await.unwrap();
        verify(&restored).await.unwrap();
        assert!(backup(&path, &restored).await.is_err());
    }
}
