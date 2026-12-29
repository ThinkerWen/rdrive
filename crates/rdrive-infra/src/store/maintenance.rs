use super::*;
use std::collections::BTreeMap;

const SYNC_MUTATION_RETENTION_DAYS: i64 = 30;

impl SqliteStore {
    pub(crate) async fn cleanup(
        &self,
        now: DateTime<Utc>,
        trash_retention_days: i64,
    ) -> Result<CleanupReport, AppError> {
        let removed_versions = self.prune_file_history(now).await?;
        let mut purged_trash_nodes = 0_u64;
        let cutoff = now - chrono::Duration::days(trash_retention_days.clamp(1, 365));
        let expired_roots: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT id, owner_id, space FROM nodes
             WHERE in_trash = 1 AND trash_root_id = id
               AND trashed_at IS NOT NULL AND trashed_at <= ?
             ORDER BY trashed_at, id
             LIMIT 500",
        )
        .bind(cutoff)
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        let mut grouped: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
        for (id, owner_id, space) in expired_roots {
            grouped.entry((owner_id, space)).or_default().push(id);
        }
        for ((owner_id, space), ids) in grouped {
            let space = if space == "private" {
                NodeSpace::Private
            } else {
                NodeSpace::Default
            };
            purged_trash_nodes += self.purge_nodes(&owner_id, space, &ids, now).await?.len() as u64;
        }
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        sqlx::query("DELETE FROM sync_snapshots WHERE expires_at<=?")
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        let mut report = CleanupReport {
            expired_uploads: 0,
            expired_upload_ids: Vec::new(),
            expired_links: 0,
            expired_grants: 0,
            expired_migration_copies: 0,
            removed_versions,
            purged_trash_nodes,
            removed_blobs: 0,
            removed_changes: 0,
            removed_events: 0,
            removed_sync_mutations: 0,
            orphan_object_keys: Vec::new(),
            garbage_object_keys: Vec::new(),
        };

        let expired_uploads = sqlx::query(
            "SELECT id, owner_id, reserved_bytes FROM upload_sessions
             WHERE state = 'initialized' AND expires_at <= ? LIMIT 500",
        )
        .bind(now)
        .fetch_all(&mut *tx)
        .await
        .map_err(database_error)?;
        for row in expired_uploads {
            let id: String = row.get("id");
            let owner_id: String = row.get("owner_id");
            let reserved: i64 = row.get("reserved_bytes");
            sqlx::query(
                "UPDATE upload_sessions SET state = 'expired', reserved_bytes = 0, updated_at = ?
                 WHERE id = ? AND state = 'initialized'",
            )
            .bind(now)
            .bind(&id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            sqlx::query(
                "UPDATE users SET reserved_bytes = MAX(reserved_bytes - ?, 0) WHERE id = ?",
            )
            .bind(reserved)
            .bind(owner_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            report.expired_uploads += 1;
            report.expired_upload_ids.push(id);
        }

        report.expired_grants =
            sqlx::query("DELETE FROM share_grants WHERE expires_at <= ? OR revoked_at IS NOT NULL")
                .bind(now)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?
                .rows_affected();
        sqlx::query("DELETE FROM vault_grants WHERE expires_at <= ? OR revoked_at IS NOT NULL")
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        report.expired_links = sqlx::query(
            "UPDATE share_links SET status = 'expired'
             WHERE status = 'active' AND expires_at IS NOT NULL AND expires_at <= ?",
        )
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?
        .rows_affected();
        sqlx::query("DELETE FROM sessions WHERE expires_at <= ?")
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        sqlx::query("DELETE FROM imagebed_requests WHERE expires_at <= ?")
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        report.removed_events = sqlx::query("DELETE FROM outbox_events WHERE created_at < ?")
            .bind(now - chrono::Duration::days(7))
            .execute(&mut *tx)
            .await
            .map_err(database_error)?
            .rows_affected();
        report.removed_sync_mutations = sqlx::query(
            "DELETE FROM sync_mutations WHERE rowid IN (
                 SELECT rowid FROM sync_mutations
                 WHERE created_at < ? OR device_id IN (SELECT id FROM devices WHERE status <> 'active')
                 LIMIT 5000
             )",
        )
        .bind(now - chrono::Duration::days(SYNC_MUTATION_RETENTION_DAYS))
        .execute(&mut *tx)
        .await
        .map_err(database_error)?
        .rows_affected();
        sqlx::query("DELETE FROM device_pairings WHERE expires_at <= ? OR consumed_at IS NOT NULL")
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        sqlx::query("DELETE FROM backup_object_pins WHERE expires_at <= ?")
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;

        let grace = now - chrono::Duration::hours(24);
        sqlx::query(
            "UPDATE blobs
             SET ref_count = 0, state = 'deleting'
             WHERE state = 'derivative' AND ref_count > 0
               AND NOT EXISTS (
                   SELECT 1 FROM media_derivatives d
                   WHERE d.storage_id = blobs.storage_id
                     AND d.storage_key = blobs.storage_key
               )",
        )
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        let zero_refs = sqlx::query(
            "SELECT id, storage_id, storage_key FROM blobs
             WHERE ref_count = 0 AND created_at <= ? AND state IN ('active', 'deleting')
               AND NOT EXISTS (
                   SELECT 1 FROM backup_object_pins p
                   WHERE p.storage_id = blobs.storage_id
                     AND p.storage_key = blobs.storage_key
                     AND p.expires_at > ?
               )
             LIMIT 500",
        )
        .bind(grace)
        .bind(now)
        .fetch_all(&mut *tx)
        .await
        .map_err(database_error)?;
        for row in zero_refs {
            let id: String = row.get("id");
            let storage_id: String = row.get("storage_id");
            let key: String = row.get("storage_key");
            sqlx::query("UPDATE blobs SET state = 'deleting' WHERE id = ? AND ref_count = 0")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
            report
                .orphan_object_keys
                .push(BlobLocator::new(storage_id, key));
        }

        let garbage = sqlx::query(
            "SELECT q.storage_id, q.storage_key
             FROM storage_gc_queue q
             WHERE q.available_at <= ?
               AND NOT EXISTS (
                   SELECT 1 FROM blobs b
                   WHERE b.storage_id = q.storage_id AND b.storage_key = q.storage_key
               )
               AND NOT EXISTS (
                   SELECT 1 FROM media_derivatives d
                   WHERE d.storage_id = q.storage_id AND d.storage_key = q.storage_key
               )
               AND NOT EXISTS (
                   SELECT 1 FROM user_avatars a
                   WHERE a.storage_id = q.storage_id AND a.storage_key = q.storage_key
               )
               AND NOT EXISTS (
                   SELECT 1 FROM backup_object_pins p
                   WHERE p.storage_id = q.storage_id
                     AND p.storage_key = q.storage_key
                     AND p.expires_at > ?
               )
             ORDER BY q.available_at, q.storage_id, q.storage_key
             LIMIT 500",
        )
        .bind(now)
        .bind(now)
        .fetch_all(&mut *tx)
        .await
        .map_err(database_error)?;
        for row in garbage {
            report.garbage_object_keys.push(BlobLocator::new(
                row.get::<String, _>("storage_id"),
                row.get::<String, _>("storage_key"),
            ));
        }

        let owners: Vec<String> = sqlx::query_scalar("SELECT owner_id FROM sync_sequences")
            .fetch_all(&mut *tx)
            .await
            .map_err(database_error)?;
        for owner_id in owners {
            let count: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM sync_changes WHERE owner_id = ?")
                    .bind(&owner_id)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(database_error)?;
            if count > 100_000 {
                let cutoff: Option<i64> = sqlx::query_scalar(
                    "SELECT seq FROM sync_changes WHERE owner_id = ? ORDER BY seq DESC LIMIT 1 OFFSET 99999",
                )
                .bind(&owner_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(database_error)?;
                if let Some(cutoff) = cutoff {
                    let floor:Option<i64>=sqlx::query_scalar("SELECT MIN(s.high_water) FROM sync_snapshots s JOIN devices d ON d.id=s.device_id WHERE d.owner_id=? AND d.status='active'").bind(&owner_id).fetch_one(&mut *tx).await.map_err(database_error)?;
                    let cutoff = cutoff.min(floor.unwrap_or(cutoff));
                    report.removed_changes +=
                        sqlx::query("DELETE FROM sync_changes WHERE owner_id = ? AND seq < ?")
                            .bind(&owner_id)
                            .bind(cutoff)
                            .execute(&mut *tx)
                            .await
                            .map_err(database_error)?
                            .rows_affected();
                    sqlx::query(
                        "UPDATE sync_sequences SET min_retained_seq = MAX(min_retained_seq, ?) WHERE owner_id = ?",
                    )
                    .bind(cutoff)
                    .bind(&owner_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(database_error)?;
                }
            }
        }
        tx.commit().await.map_err(database_error)?;
        Ok(report)
    }

    pub(crate) async fn confirm_blob_deletions(
        &self,
        locators: &[BlobLocator],
    ) -> Result<u64, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let mut removed = 0_u64;
        for locator in locators {
            removed += sqlx::query(
                "DELETE FROM blobs
                 WHERE storage_id = ? AND storage_key = ?
                   AND ref_count = 0 AND state = 'deleting'",
            )
            .bind(&locator.storage_id)
            .bind(&locator.key)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?
            .rows_affected();
        }
        tx.commit().await.map_err(database_error)?;
        Ok(removed)
    }
}
