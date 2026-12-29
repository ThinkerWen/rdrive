use std::path::Path;
use std::time::Duration;

use rdrive_domain::AppError;
use sha2::{Digest, Sha256};
use sqlx::{
    Connection, SqliteConnection, SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
};

const BASE: &str = include_str!("../../../migrations/0001_init.sql");
const UPGRADE: &str = include_str!("../../../migrations/0002_assets_sync.sql");
const UPGRADE_JOBS: &str = include_str!("../../../migrations/0003_jobs_leases.sql");
const UPGRADE_EVENTS: &str = include_str!("../../../migrations/0004_events.sql");
const MIGRATIONS: &[(i64, &str)] = &[
    (13, BASE),
    (14, UPGRADE),
    (15, UPGRADE_JOBS),
    (16, UPGRADE_EVENTS),
    (
        17,
        include_str!("../../../migrations/0005_media_paging.sql"),
    ),
    (18, include_str!("../../../migrations/0006_node_views.sql")),
    (
        19,
        include_str!("../../../migrations/0007_version_metadata.sql"),
    ),
    (
        20,
        include_str!("../../../migrations/0008_account_security.sql"),
    ),
    (
        21,
        include_str!("../../../migrations/0009_album_management.sql"),
    ),
    (
        22,
        include_str!("../../../migrations/0010_share_enhancements.sql"),
    ),
    (
        23,
        include_str!("../../../migrations/0011_storage_operations.sql"),
    ),
    (
        24,
        include_str!("../../../migrations/0012_operations_hardening.sql"),
    ),
];
const CURRENT_VERSION: &str = "24";
const VERSION: &str = "SELECT value FROM schema_meta WHERE key='schema_version'";

fn failure(error: impl std::fmt::Display) -> AppError {
    AppError::Internal(format!("数据库升级或校验失败: {error}"))
}

fn checksum(sql: &str) -> String {
    hex::encode(Sha256::digest(sql))
}

fn normalize_schema_sql(sql: &str) -> String {
    // SQLite stores the original CREATE statement, including formatting and
    // identifier quotes. Old databases built through ALTER TABLE therefore
    // differ textually from a fresh schema while remaining structurally equal.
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

async fn validate_schema(db: &mut SqliteConnection, version: &str) -> Result<(), AppError> {
    let mut expected = SqliteConnection::connect("sqlite::memory:")
        .await
        .map_err(failure)?;
    sqlx::raw_sql(BASE)
        .execute(&mut expected)
        .await
        .map_err(failure)?;
    let version_number: i64 = version
        .parse()
        .map_err(|_| failure(format!("不支持的数据库版本 {version}")))?;
    let current_index = MIGRATIONS
        .iter()
        .position(|(candidate, _)| *candidate == version_number)
        .ok_or_else(|| failure(format!("不支持的数据库版本 {version}")))?;
    let migrations = &MIGRATIONS[..=current_index];
    if version_number > 13 {
        for (_, sql) in &migrations[1..] {
            sqlx::raw_sql(sql)
                .execute(&mut expected)
                .await
                .map_err(failure)?;
        }
        for (migration, sql) in migrations {
            let stored: Option<String> =
                sqlx::query_scalar("SELECT checksum FROM schema_history WHERE version = ?")
                    .bind(migration)
                    .fetch_optional(&mut *db)
                    .await
                    .map_err(failure)?;
            if stored
                .as_deref()
                .is_some_and(|stored| stored != checksum(sql).as_str())
            {
                return Err(failure("迁移记录与程序版本不匹配"));
            }
            if version == CURRENT_VERSION && stored.is_none() {
                return Err(failure("迁移记录缺失"));
            }
        }
    }
    let schema = "SELECT name, sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' ORDER BY name";
    let required: Vec<(String, String)> = sqlx::query_as(schema)
        .fetch_all(&mut expected)
        .await
        .map_err(failure)?;
    let actual: std::collections::HashMap<String, String> =
        sqlx::query_as::<_, (String, String)>(schema)
            .fetch_all(&mut *db)
            .await
            .map_err(failure)?
            .into_iter()
            .collect();
    for (name, sql) in required {
        if !actual
            .get(&name)
            .is_some_and(|value| normalize_schema_sql(value) == normalize_schema_sql(&sql))
        {
            return Err(failure(format!("结构不匹配: {name}")));
        }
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
    let version: String = sqlx::query_scalar(VERSION)
        .fetch_one(&mut db)
        .await
        .map_err(failure)?;
    validate_schema(&mut db, &version).await?;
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

pub async fn upgrade_file(path: &Path) -> Result<(), AppError> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .busy_timeout(Duration::from_secs(8));
    let pool = SqlitePoolOptions::new()
        .max_connections(2)
        .connect_with(options)
        .await
        .map_err(failure)?;
    upgrade(&pool, path).await
}

pub async fn upgrade(pool: &SqlitePool, path: &Path) -> Result<(), AppError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.map_err(failure)?;
    let empty: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%')",
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(failure)?;
    if empty {
        sqlx::raw_sql(BASE)
            .execute(&mut *tx)
            .await
            .map_err(failure)?;
    }
    let version: String = sqlx::query_scalar(VERSION)
        .fetch_one(&mut *tx)
        .await
        .map_err(failure)?;
    validate_schema(&mut tx, &version).await?;
    if version == CURRENT_VERSION {
        check(&mut tx).await?;
        return tx.commit().await.map_err(failure);
    }
    let version_number: i64 = version
        .parse()
        .map_err(|_| failure(format!("不支持的数据库版本 {version}")))?;
    let current_index = MIGRATIONS
        .iter()
        .position(|(candidate, _)| *candidate == version_number)
        .ok_or_else(|| failure(format!("不支持的数据库版本 {version}")))?;
    check(&mut tx).await?;
    if !empty {
        // The write lock stays in this transaction so another writer cannot
        // commit while the pre-upgrade snapshot is being taken.
        let destination =
            path.with_extension(format!("v{version}-{}.backup", uuid::Uuid::now_v7()));
        backup(path, &destination).await?;
        tracing::info!(path = %destination.display(), "升级前数据库备份已校验");
    }
    for (_, sql) in &MIGRATIONS[current_index + 1..] {
        sqlx::raw_sql(sql)
            .execute(&mut *tx)
            .await
            .map_err(failure)?;
    }
    for (migration, sql) in MIGRATIONS {
        sqlx::query("INSERT OR IGNORE INTO schema_history(version, checksum) VALUES (?, ?)")
            .bind(migration)
            .bind(checksum(sql))
            .execute(&mut *tx)
            .await
            .map_err(failure)?;
    }
    if version == "13" {
        let counts: (i64, i64, i64) = sqlx::query_as(
            "SELECT (SELECT COUNT(*) FROM collection_items),
                    (SELECT COUNT(*) FROM collection_assets),
                    (SELECT COUNT(*) FROM migration_issues)",
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(failure)?;
        tracing::info!(
            original = counts.0,
            migrated = counts.1,
            unresolved = counts.2,
            "相册成员迁移核对"
        );
    }
    validate_schema(&mut tx, CURRENT_VERSION).await?;
    check(&mut tx).await?;
    tx.commit().await.map_err(failure)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;
    use tempfile::tempdir;

    async fn pool_at(path: &Path) -> SqlitePool {
        SqlitePoolOptions::new()
            .max_connections(2)
            .connect_with(
                connect_options(path, false)
                    .create_if_missing(true)
                    .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal),
            )
            .await
            .unwrap()
    }

    async fn legacy_v13(path: &Path) {
        let mut db =
            SqliteConnection::connect_with(&connect_options(path, false).create_if_missing(true))
                .await
                .unwrap();
        sqlx::raw_sql("PRAGMA journal_mode = WAL")
            .execute(&mut db)
            .await
            .unwrap();
        sqlx::raw_sql(BASE).execute(&mut db).await.unwrap();
        sqlx::query(
            "INSERT INTO users(
                id, username, password_hash, quota_bytes, used_bytes, reserved_bytes, created_at
             ) VALUES ('legacy-user', 'legacy', 'hash', 100, 0, 0, '2026-01-01T00:00:00Z')",
        )
        .execute(&mut db)
        .await
        .unwrap();
        drop(db);
    }

    #[tokio::test]
    async fn upgrades_v13_with_verified_backup_and_restore() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("rdrive.db");
        legacy_v13(&path).await;
        let pool = pool_at(&path).await;
        upgrade(&pool, &path).await.unwrap();
        drop(pool);

        verify(&path).await.unwrap();
        let mut db = SqliteConnection::connect_with(&connect_options(&path, true))
            .await
            .unwrap();
        let version: String = sqlx::query_scalar(VERSION)
            .fetch_one(&mut db)
            .await
            .unwrap();
        assert_eq!(version, CURRENT_VERSION);
        drop(db);

        let backups: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|entry| entry.to_string_lossy().contains(".v13-"))
            .collect();
        assert_eq!(backups.len(), 1);
        verify(&backups[0]).await.unwrap();
        let mut backup_db = SqliteConnection::connect_with(&connect_options(&backups[0], true))
            .await
            .unwrap();
        let users: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
            .fetch_one(&mut backup_db)
            .await
            .unwrap();
        assert_eq!(users, 1, "backup must preserve existing rows");

        let restored = dir.path().join("restored.db");
        restore(&backups[0], &restored).await.unwrap();
        verify(&restored).await.unwrap();
        assert!(
            backup(&path, &restored).await.is_err(),
            "must not overwrite existing destination"
        );
    }

    #[tokio::test]
    async fn fresh_database_is_created_at_latest_version_and_is_idempotent() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("rdrive.db");
        let pool = pool_at(&path).await;
        upgrade(&pool, &path).await.unwrap();
        upgrade(&pool, &path).await.unwrap();
        drop(pool);
        verify(&path).await.unwrap();
        assert!(
            !std::fs::read_dir(dir.path())
                .unwrap()
                .filter_map(Result::ok)
                .any(|entry| entry.file_name().to_string_lossy().contains(".backup")),
            "fresh install should not create a pre-upgrade backup"
        );
        let version: String = sqlx::query_scalar(VERSION)
            .fetch_one(
                &mut SqliteConnection::connect_with(&connect_options(&path, true))
                    .await
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(version, CURRENT_VERSION);
    }

    #[tokio::test]
    async fn upgrades_v19_to_v20_with_session_metadata_and_security_events() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("rdrive.db");
        legacy_v13(&path).await;
        let mut db =
            SqliteConnection::connect_with(&connect_options(&path, false).create_if_missing(true))
                .await
                .unwrap();
        for (_, sql) in &MIGRATIONS[1..=6] {
            sqlx::raw_sql(sql).execute(&mut db).await.unwrap();
        }
        for (version, sql) in MIGRATIONS.iter().take(7) {
            sqlx::query("INSERT INTO schema_history(version, checksum) VALUES (?, ?)")
                .bind(version)
                .bind(checksum(sql))
                .execute(&mut db)
                .await
                .unwrap();
        }
        sqlx::query(
            "INSERT INTO sessions(
                id, user_id, token_hash, expires_at, created_at, last_seen_at
             ) VALUES (
                'legacy-session', 'legacy-user', 'legacy-token',
                '2030-01-01T00:00:00Z', '2026-01-01T00:00:00Z',
                '2026-01-01T00:00:00Z'
             )",
        )
        .execute(&mut db)
        .await
        .unwrap();
        drop(db);

        let pool = pool_at(&path).await;
        upgrade(&pool, &path).await.unwrap();
        drop(pool);
        verify(&path).await.unwrap();

        let mut db = SqliteConnection::connect_with(&connect_options(&path, true))
            .await
            .unwrap();
        let version: String = sqlx::query_scalar(VERSION)
            .fetch_one(&mut db)
            .await
            .unwrap();
        assert_eq!(version, CURRENT_VERSION);
        let client_name: String =
            sqlx::query_scalar("SELECT client_name FROM sessions WHERE id='legacy-session'")
                .fetch_one(&mut db)
                .await
                .unwrap();
        assert_eq!(client_name, "Unknown client");
        let events: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM security_events")
            .fetch_one(&mut db)
            .await
            .unwrap();
        assert_eq!(events, 0);

        let backup = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .find(|entry| entry.file_name().to_string_lossy().contains(".v19-"))
            .expect("v19 upgrade must create a verified backup");
        verify(&backup.path()).await.unwrap();
    }

    #[tokio::test]
    async fn upgrades_v18_and_backfills_version_size_and_mime() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("rdrive.db");
        legacy_v13(&path).await;
        let mut db =
            SqliteConnection::connect_with(&connect_options(&path, false).create_if_missing(true))
                .await
                .unwrap();
        for (_, sql) in &MIGRATIONS[1..=5] {
            sqlx::raw_sql(sql).execute(&mut db).await.unwrap();
        }
        for (version, sql) in MIGRATIONS.iter().take(6) {
            sqlx::query("INSERT INTO schema_history(version, checksum) VALUES (?, ?)")
                .bind(version)
                .bind(checksum(sql))
                .execute(&mut db)
                .await
                .unwrap();
        }
        sqlx::query(
            "INSERT INTO blobs(
                id, storage_key, size_bytes, checksum_sha256, ref_count,
                created_at, owner_id
             ) VALUES
                ('old-blob', 'old-key', 7, 'old-checksum', 1,
                 '2026-01-01T00:00:00Z', 'legacy-user'),
                ('current-blob', 'current-key', 11, 'current-checksum', 1,
                 '2026-01-02T00:00:00Z', 'legacy-user')",
        )
        .execute(&mut db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO files(
                id, owner_id, blob_id, size_bytes, mime_type, name, created_at, updated_at
             ) VALUES ('legacy-file', 'legacy-user', 'current-blob', 11,
                       'application/json', 'report.json',
                       '2026-01-02T00:00:00Z', '2026-01-02T00:00:00Z')",
        )
        .execute(&mut db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO nodes(
                id, owner_id, name, name_key, kind, size_bytes, mime_type,
                version, created_at, updated_at, file_id
             ) VALUES ('legacy-node', 'legacy-user', 'report.json', 'report.json',
                       'file', 11, 'application/json', 2,
                       '2026-01-01T00:00:00Z', '2026-01-02T00:00:00Z', 'legacy-file')",
        )
        .execute(&mut db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO node_versions(id, node_id, version, blob_id, created_at)
             VALUES
                ('old-version', 'legacy-node', 1, 'old-blob', '2026-01-01T00:00:00Z'),
                ('current-version', 'legacy-node', 2, 'current-blob',
                 '2026-01-02T00:00:00Z')",
        )
        .execute(&mut db)
        .await
        .unwrap();
        sqlx::query(
            "UPDATE nodes SET current_version_id = 'current-version'
             WHERE id = 'legacy-node'",
        )
        .execute(&mut db)
        .await
        .unwrap();
        drop(db);

        let pool = pool_at(&path).await;
        upgrade(&pool, &path).await.unwrap();
        drop(pool);
        verify(&path).await.unwrap();

        let mut db = SqliteConnection::connect_with(&connect_options(&path, true))
            .await
            .unwrap();
        let version: String = sqlx::query_scalar(VERSION)
            .fetch_one(&mut db)
            .await
            .unwrap();
        assert_eq!(version, CURRENT_VERSION);
        let versions: Vec<(String, i64, String)> = sqlx::query_as(
            "SELECT id, size_bytes, mime_type FROM node_versions
             WHERE node_id = 'legacy-node' ORDER BY version",
        )
        .fetch_all(&mut db)
        .await
        .unwrap();
        assert_eq!(
            versions,
            vec![
                ("old-version".to_string(), 7, "application/json".to_string()),
                (
                    "current-version".to_string(),
                    11,
                    "application/json".to_string()
                )
            ]
        );
        let backup = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .find(|entry| entry.file_name().to_string_lossy().contains(".v18-"))
            .expect("v18 upgrade must create a verified backup");
        verify(&backup.path()).await.unwrap();
    }

    #[tokio::test]
    async fn upgrades_v14_to_v15_and_backfills_media_jobs() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("rdrive.db");
        legacy_v13(&path).await;
        let mut db =
            SqliteConnection::connect_with(&connect_options(&path, false).create_if_missing(true))
                .await
                .unwrap();
        sqlx::raw_sql(UPGRADE).execute(&mut db).await.unwrap();
        for (version, sql) in [(13_i64, BASE), (14_i64, UPGRADE)] {
            sqlx::query("INSERT INTO schema_history(version, checksum) VALUES (?, ?)")
                .bind(version)
                .bind(checksum(sql))
                .execute(&mut db)
                .await
                .unwrap();
        }
        sqlx::query(
            "INSERT INTO blobs(
                id, storage_key, size_bytes, checksum_sha256, ref_count, created_at, owner_id
             ) VALUES ('blob-1', 'key', 1, 'abc', 1, '2026-01-01T00:00:00Z', 'legacy-user')",
        )
        .execute(&mut db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO files(
                id, owner_id, blob_id, size_bytes, mime_type, name, created_at, updated_at
             ) VALUES ('file-1', 'legacy-user', 'blob-1', 1, 'image/jpeg', 'photo.jpg',
                       '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
        )
        .execute(&mut db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO media_assets(
                id, owner_id, file_id, asset_kind, processing_status, created_at, updated_at
             ) VALUES ('asset-1', 'legacy-user', 'file-1', 'image', 'pending',
                       '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
        )
        .execute(&mut db)
        .await
        .unwrap();
        drop(db);

        let pool = pool_at(&path).await;
        upgrade(&pool, &path).await.unwrap();
        drop(pool);
        verify(&path).await.unwrap();

        let mut db = SqliteConnection::connect_with(&connect_options(&path, true))
            .await
            .unwrap();
        let version: String = sqlx::query_scalar(VERSION)
            .fetch_one(&mut db)
            .await
            .unwrap();
        assert_eq!(version, CURRENT_VERSION);
        let job: (String, String, String) =
            sqlx::query_as("SELECT kind, dedupe_key, state FROM jobs WHERE id = 'media-asset-1'")
                .fetch_one(&mut db)
                .await
                .unwrap();
        assert_eq!(
            job,
            (
                "media_process".to_string(),
                "media:asset-1".to_string(),
                "queued".to_string()
            )
        );
        let backups = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".v14-"))
            .count();
        assert_eq!(backups, 1);
    }

    #[tokio::test]
    async fn upgrades_v20_to_v21_with_album_management_columns() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("rdrive.db");
        legacy_v13(&path).await;
        let mut db =
            SqliteConnection::connect_with(&connect_options(&path, false).create_if_missing(true))
                .await
                .unwrap();
        for (_, sql) in &MIGRATIONS[1..=7] {
            sqlx::raw_sql(sql).execute(&mut db).await.unwrap();
        }
        for (version, sql) in MIGRATIONS.iter().take(8) {
            sqlx::query("INSERT INTO schema_history(version, checksum) VALUES (?, ?)")
                .bind(version)
                .bind(checksum(sql))
                .execute(&mut db)
                .await
                .unwrap();
        }
        sqlx::query(
            "INSERT INTO collections(id, owner_id, name, description, created_at, updated_at)
             VALUES ('legacy-collection', 'legacy-user', 'Legacy', '',
                     '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
        )
        .execute(&mut db)
        .await
        .unwrap();
        drop(db);

        let pool = pool_at(&path).await;
        upgrade(&pool, &path).await.unwrap();
        drop(pool);
        verify(&path).await.unwrap();

        let mut db = SqliteConnection::connect_with(&connect_options(&path, true))
            .await
            .unwrap();
        let version: String = sqlx::query_scalar(VERSION)
            .fetch_one(&mut db)
            .await
            .unwrap();
        assert_eq!(version, CURRENT_VERSION);
        let cover: Option<String> = sqlx::query_scalar(
            "SELECT cover_asset_id FROM collections WHERE id='legacy-collection'",
        )
        .fetch_one(&mut db)
        .await
        .unwrap();
        assert!(cover.is_none());
        for column in ["favorite", "archived", "capture_time_manual"] {
            let count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM pragma_table_info('media_assets') WHERE name = ?",
            )
            .bind(column)
            .fetch_one(&mut db)
            .await
            .unwrap();
            assert_eq!(count, 1, "missing media_assets column {column}");
        }
        let backups = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".v20-"))
            .count();
        assert_eq!(backups, 1);
    }

    #[tokio::test]
    async fn upgrades_v21_to_v22_preserving_share_links_and_grants() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("rdrive.db");
        legacy_v13(&path).await;
        let mut db =
            SqliteConnection::connect_with(&connect_options(&path, false).create_if_missing(true))
                .await
                .unwrap();
        for (_, sql) in &MIGRATIONS[1..=8] {
            sqlx::raw_sql(sql).execute(&mut db).await.unwrap();
        }
        for (version, sql) in MIGRATIONS.iter().take(9) {
            sqlx::query("INSERT INTO schema_history(version, checksum) VALUES (?, ?)")
                .bind(version)
                .bind(checksum(sql))
                .execute(&mut db)
                .await
                .unwrap();
        }
        sqlx::query(
            "INSERT INTO nodes(
                id, owner_id, name, name_key, kind, created_at, updated_at
             ) VALUES (
                'legacy-node', 'legacy-user', 'legacy.txt', 'legacy.txt', 'file',
                '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'
             )",
        )
        .execute(&mut db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO access_links(
                id, token, owner_id, target_node_id, target_name, capabilities,
                password_hash, view_count, download_count, status, created_at
             ) VALUES (
                'legacy-link', 'Legacy1234', 'legacy-user', 'legacy-node', 'legacy.txt',
                'preview,download', NULL, 3, 2, 'active', '2026-01-01T00:00:00Z'
             )",
        )
        .execute(&mut db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO access_grants(
                id, link_id, token_hash, expires_at, created_at
             ) VALUES (
                'legacy-grant', 'legacy-link', 'legacy-grant-hash',
                '2099-01-01T00:00:00Z', '2026-01-01T00:00:00Z'
             )",
        )
        .execute(&mut db)
        .await
        .unwrap();
        drop(db);

        let pool = pool_at(&path).await;
        upgrade(&pool, &path).await.unwrap();
        drop(pool);
        verify(&path).await.unwrap();

        let mut db = SqliteConnection::connect_with(&connect_options(&path, true))
            .await
            .unwrap();
        let version: String = sqlx::query_scalar(VERSION)
            .fetch_one(&mut db)
            .await
            .unwrap();
        assert_eq!(version, CURRENT_VERSION);
        let link: (String, i64, i64, String) = sqlx::query_as(
            "SELECT token, view_count, download_count, kind
             FROM share_links WHERE id = 'legacy-link'",
        )
        .fetch_one(&mut db)
        .await
        .unwrap();
        assert_eq!(link, ("Legacy1234".to_string(), 3, 2, "file".to_string()));
        let grant_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM share_grants WHERE id = 'legacy-grant'")
                .fetch_one(&mut db)
                .await
                .unwrap();
        assert_eq!(grant_count, 1);
        let old_table: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master
             WHERE type = 'table' AND name = 'access_links'",
        )
        .fetch_one(&mut db)
        .await
        .unwrap();
        assert_eq!(old_table, 0);
        let backups = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".v21-"))
            .count();
        assert_eq!(backups, 1);
    }

    #[tokio::test]
    async fn upgrades_v22_to_v23_with_storage_gc_queue_and_verified_backup() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("rdrive.db");
        legacy_v13(&path).await;
        let mut db =
            SqliteConnection::connect_with(&connect_options(&path, false).create_if_missing(true))
                .await
                .unwrap();
        for (_, sql) in &MIGRATIONS[1..=9] {
            sqlx::raw_sql(sql).execute(&mut db).await.unwrap();
        }
        for (version, sql) in MIGRATIONS.iter().take(10) {
            sqlx::query("INSERT INTO schema_history(version, checksum) VALUES (?, ?)")
                .bind(version)
                .bind(checksum(sql))
                .execute(&mut db)
                .await
                .unwrap();
        }
        drop(db);

        let pool = pool_at(&path).await;
        upgrade(&pool, &path).await.unwrap();
        drop(pool);
        verify(&path).await.unwrap();

        let mut db = SqliteConnection::connect_with(&connect_options(&path, true))
            .await
            .unwrap();
        let version: String = sqlx::query_scalar(VERSION)
            .fetch_one(&mut db)
            .await
            .unwrap();
        assert_eq!(version, "24");
        let table: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master
             WHERE type = 'table' AND name = 'storage_gc_queue'",
        )
        .fetch_one(&mut db)
        .await
        .unwrap();
        assert_eq!(table, 1);
        let backups = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".v22-"))
            .map(|entry| entry.path())
            .collect::<Vec<_>>();
        assert_eq!(backups.len(), 1);
        verify(&backups[0]).await.unwrap();
    }
}
