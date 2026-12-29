use super::*;

impl SqliteStore {
    pub(crate) async fn create_pairing(
        &self,
        owner_id: &str,
        code_hash: &str,
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        sqlx::query(
            "INSERT INTO device_pairings(code_hash, owner_id, expires_at, created_at)
             VALUES (?, ?, ?, ?)",
        )
        .bind(code_hash)
        .bind(owner_id)
        .bind(expires_at)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(())
    }

    pub(crate) async fn list_devices(&self, owner_id: &str) -> Result<Vec<Device>, AppError> {
        let rows =
            sqlx::query("SELECT * FROM devices WHERE owner_id = ? ORDER BY created_at DESC, id")
                .bind(owner_id)
                .fetch_all(&self.pool)
                .await
                .map_err(database_error)?;
        rows.iter()
            .map(row_to_device)
            .collect::<Result<_, _>>()
            .map_err(database_error)
    }

    pub(crate) async fn exchange_pairing(
        &self,
        code_hash: &str,
        device: &Device,
        credential_id: &str,
        credential_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<String>, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let row = sqlx::query(
            "SELECT owner_id FROM device_pairings
             WHERE code_hash = ? AND consumed_at IS NULL AND expires_at > ?",
        )
        .bind(code_hash)
        .bind(now)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let owner_id: String = row.get("owner_id");
        sqlx::query("UPDATE device_pairings SET consumed_at = ? WHERE code_hash = ?")
            .bind(now)
            .bind(code_hash)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        sqlx::query("INSERT OR IGNORE INTO sync_sequences(owner_id, current_seq, min_retained_seq) VALUES (?, 0, 0)")
            .bind(&owner_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        sqlx::query(
            "INSERT INTO devices(id, owner_id, name, platform, app_version, status, last_seen_at, created_at)
             VALUES (?, ?, ?, ?, ?, 'active', ?, ?)",
        )
        .bind(&device.id)
        .bind(&owner_id)
        .bind(&device.name)
        .bind(&device.platform)
        .bind(&device.app_version)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        sqlx::query(
            "INSERT INTO device_credentials(id, device_id, token_hash, created_at)
             VALUES (?, ?, ?, ?)",
        )
        .bind(credential_id)
        .bind(&device.id)
        .bind(credential_hash)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok(Some(owner_id))
    }

    pub(crate) async fn device_by_credential(
        &self,
        credential_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<Device>, AppError> {
        let row = sqlx::query(
            "SELECT d.* FROM device_credentials c JOIN devices d ON d.id = c.device_id
             WHERE c.token_hash = ? AND c.revoked_at IS NULL AND d.status = 'active'",
        )
        .bind(credential_hash)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        if row.is_some() {
            sqlx::query("UPDATE devices SET last_seen_at = ? WHERE id = (SELECT device_id FROM device_credentials WHERE token_hash = ?)")
                .bind(now)
                .bind(credential_hash)
                .execute(&self.pool)
                .await
                .map_err(database_error)?;
        }
        row.as_ref()
            .map(row_to_device)
            .transpose()
            .map_err(database_error)
    }

    pub(crate) async fn create_sync_profile(
        &self,
        profile: &SyncProfile,
    ) -> Result<SyncProfile, AppError> {
        sqlx::query(
            "INSERT INTO sync_profiles(
                id, device_id, owner_id, name, scope_type, scope_id, direction,
                delete_policy, conflict_policy, enabled, created_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&profile.id)
        .bind(&profile.device_id)
        .bind(
            sqlx::query_scalar::<_, String>("SELECT owner_id FROM devices WHERE id = ?")
                .bind(&profile.device_id)
                .fetch_one(&self.pool)
                .await
                .map_err(database_error)?,
        )
        .bind(&profile.name)
        .bind(&profile.scope_type)
        .bind(&profile.scope_id)
        .bind(&profile.direction)
        .bind(&profile.delete_policy)
        .bind(&profile.conflict_policy)
        .bind(i64::from(profile.enabled))
        .bind(profile.created_at)
        .execute(&self.pool)
        .await
        .map_err(|error| map_write_error(error, "同步配置无效"))?;
        Ok(profile.clone())
    }

    pub(crate) async fn list_sync_profiles(
        &self,
        owner_id: &str,
        device_id: &str,
    ) -> Result<Vec<SyncProfile>, AppError> {
        let rows = sqlx::query(
            "SELECT p.* FROM sync_profiles p JOIN devices d ON d.id = p.device_id
             WHERE d.owner_id = ? AND p.device_id = ? ORDER BY p.created_at, p.id",
        )
        .bind(owner_id)
        .bind(device_id)
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        rows.iter()
            .map(row_to_profile)
            .collect::<Result<_, _>>()
            .map_err(database_error)
    }

    pub(crate) async fn revoke_device(
        &self,
        owner_id: &str,
        device_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let updated = sqlx::query(
            "UPDATE devices SET status = 'revoked', last_seen_at = COALESCE(last_seen_at, ?)
             WHERE id = ? AND owner_id = ?",
        )
        .bind(now)
        .bind(device_id)
        .bind(owner_id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?
        .rows_affected();
        if updated == 0 {
            return Err(AppError::NotFound("设备不存在".to_string()));
        }
        sqlx::query(
            "UPDATE device_credentials SET revoked_at = ? WHERE device_id = ? AND revoked_at IS NULL",
        )
        .bind(now)
        .bind(device_id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok(())
    }

    pub(crate) async fn sync_high_water(&self, owner_id: &str) -> Result<(i64, i64), AppError> {
        let row = sqlx::query(
            "SELECT current_seq, min_retained_seq FROM sync_sequences WHERE owner_id = ?",
        )
        .bind(owner_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(row
            .map(|row| (row.get("current_seq"), row.get("min_retained_seq")))
            .unwrap_or((0, 0)))
    }

    pub(crate) async fn sync_bootstrap_snapshot(
        &self,
        owner_id: &str,
    ) -> Result<(i64, Vec<Node>, Vec<Collection>), AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let cursor: i64 =
            sqlx::query_scalar("SELECT current_seq FROM sync_sequences WHERE owner_id = ?")
                .bind(owner_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(database_error)?
                .unwrap_or(0);
        let node_rows = sqlx::query(
            "SELECT * FROM ordinary_nodes
             WHERE owner_id = ? AND space = 'default' AND in_trash = 0
             ORDER BY change_seq, id",
        )
        .bind(owner_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(database_error)?;
        let sql = format!(
            "SELECT {COLLECTION_COLUMNS} FROM collections c
             WHERE c.owner_id = ? ORDER BY c.updated_at DESC, c.id"
        );
        let collection_rows = sqlx::query(&sql)
            .bind(owner_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(database_error)?;
        let nodes = node_rows
            .iter()
            .map(row_to_node)
            .collect::<Result<Vec<_>, _>>()
            .map_err(database_error)?;
        let collections = collection_rows
            .iter()
            .map(row_to_collection)
            .collect::<Result<Vec<_>, _>>()
            .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok((cursor, nodes, collections))
    }

    pub(crate) async fn sync_snapshot_page(
        &self,
        owner_id: &str,
        device_id: &str,
        snapshot_id: Option<&str>,
        cursor: Option<&str>,
        limit: i64,
        now: DateTime<Utc>,
    ) -> Result<SnapshotPage, AppError> {
        let limit = limit.clamp(1, 500);
        let Some(snapshot_id) = snapshot_id else {
            let mut tx = self.pool.begin().await.map_err(database_error)?;
            let high_water: i64 =
                sqlx::query_scalar("SELECT current_seq FROM sync_sequences WHERE owner_id = ?")
                    .bind(owner_id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(database_error)?
                    .unwrap_or(0);
            let snapshot_id = uuid::Uuid::now_v7().to_string();
            let expires_at = now + chrono::Duration::minutes(30);
            let node_rows = sqlx::query(
                "SELECT * FROM ordinary_nodes
                 WHERE owner_id = ? AND space = 'default' AND in_trash = 0
                 ORDER BY change_seq, id",
            )
            .bind(owner_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(database_error)?;
            let sql = format!(
                "SELECT {COLLECTION_COLUMNS} FROM collections c
                 WHERE c.owner_id = ?
                 ORDER BY c.updated_at DESC, c.id"
            );
            let collection_rows = sqlx::query(&sql)
                .bind(owner_id)
                .fetch_all(&mut *tx)
                .await
                .map_err(database_error)?;
            let member_rows = sqlx::query(
                "SELECT ca.collection_id, ca.asset_id, ca.added_at, m.file_id
                 FROM collections c
                 CROSS JOIN collection_assets ca ON ca.collection_id = c.id
                 CROSS JOIN media_assets m ON m.id = ca.asset_id AND m.owner_id = c.owner_id
                 WHERE c.owner_id = ?
                 ORDER BY ca.collection_id, ca.asset_id",
            )
            .bind(owner_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(database_error)?;
            tx.commit().await.map_err(database_error)?;
            let mut visible_files = std::collections::HashSet::new();
            let mut items: Vec<(String, String)> = Vec::new();
            for row in &node_rows {
                if !member_rows.is_empty()
                    && let Some(file_id) = row
                        .try_get::<Option<&str>, _>("file_id")
                        .map_err(database_error)?
                {
                    visible_files.insert(file_id);
                }
                let node = row_to_node(row).map_err(database_error)?;
                items.push((
                    "node".to_string(),
                    serde_json::to_string(&node)
                        .map_err(|error| AppError::Internal(error.to_string()))?,
                ));
            }
            let mut counts = std::collections::HashMap::new();
            let mut visible_members = Vec::new();
            for row in &member_rows {
                let file_id: &str = row.try_get("file_id").map_err(database_error)?;
                if visible_files.contains(file_id) {
                    let collection_id: &str =
                        row.try_get("collection_id").map_err(database_error)?;
                    *counts.entry(collection_id).or_insert(0) += 1;
                    visible_members.push(row);
                }
            }
            for row in &collection_rows {
                let mut collection = row_to_collection(row).map_err(database_error)?;
                collection.item_count = counts.get(collection.id.as_str()).copied().unwrap_or(0);
                items.push((
                    "collection".to_string(),
                    serde_json::to_string(&collection)
                        .map_err(|error| AppError::Internal(error.to_string()))?,
                ));
            }
            for row in visible_members {
                let payload = serde_json::json!({
                    "collection_id": row.get::<String, _>("collection_id"),
                    "asset_id": row.get::<String, _>("asset_id"),
                    "added_at": row.get::<DateTime<Utc>, _>("added_at"),
                });
                items.push((
                    "member".to_string(),
                    serde_json::to_string(&payload)
                        .map_err(|error| AppError::Internal(error.to_string()))?,
                ));
            }
            let mut tx = self
                .pool
                .begin_with("BEGIN IMMEDIATE")
                .await
                .map_err(database_error)?;
            let floor: i64 = sqlx::query_scalar(
                "SELECT min_retained_seq FROM sync_sequences WHERE owner_id = ?",
            )
            .bind(owner_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(database_error)?
            .unwrap_or(0);
            let active: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM devices WHERE id = ? AND owner_id = ? AND status = 'active')",
            )
            .bind(device_id)
            .bind(owner_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(database_error)?;
            if !active {
                return Err(AppError::Unauthorized);
            }
            if high_water < floor {
                return Err(AppError::ResyncRequired(
                    "生成快照期间同步游标已过期".into(),
                ));
            }
            sqlx::query(
                "INSERT INTO sync_snapshots(id, device_id, high_water, expires_at)
                 VALUES (?, ?, ?, ?)",
            )
            .bind(&snapshot_id)
            .bind(device_id)
            .bind(high_water)
            .bind(expires_at)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            sqlx::query(
                "DELETE FROM sync_snapshots WHERE device_id = ? AND id NOT IN (
                     SELECT id FROM sync_snapshots WHERE device_id = ?
                     ORDER BY high_water DESC, id DESC LIMIT 2
                 )",
            )
            .bind(device_id)
            .bind(device_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            if sqlx::query_scalar::<_, i64>("SELECT 1 FROM sync_snapshots WHERE id = ?")
                .bind(&snapshot_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(database_error)?
                .is_none()
            {
                return Err(AppError::ResyncRequired("设备已有更新的同步快照".into()));
            }
            const BATCH_SIZE: usize = 200;
            for (batch, chunk) in items.chunks(BATCH_SIZE).enumerate() {
                let mut insert = QueryBuilder::<Sqlite>::new(
                    "INSERT INTO sync_snapshot_items(snapshot_id, position, kind, payload) ",
                );
                insert.push_values(
                    chunk.iter().enumerate(),
                    |mut row, (offset, (kind, payload))| {
                        row.push_bind(&snapshot_id)
                            .push_bind((batch * BATCH_SIZE + offset) as i64)
                            .push_bind(kind)
                            .push_bind(payload);
                    },
                );
                insert
                    .build()
                    .execute(&mut *tx)
                    .await
                    .map_err(database_error)?;
            }
            tx.commit().await.map_err(database_error)?;
            return build_snapshot_page(snapshot_id, high_water, expires_at, 0, limit, items);
        };

        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let snapshot: Option<(i64, DateTime<Utc>)> = sqlx::query_as(
            "SELECT s.high_water, s.expires_at
             FROM sync_snapshots s
             JOIN devices d ON d.id = s.device_id AND d.owner_id = ?
             WHERE s.id = ? AND s.device_id = ?",
        )
        .bind(owner_id)
        .bind(snapshot_id)
        .bind(device_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?;
        let Some((high_water, expires_at)) = snapshot else {
            return Err(AppError::ResyncRequired("同步快照不存在".to_string()));
        };
        if expires_at <= now {
            return Err(AppError::ResyncRequired("同步快照已过期".to_string()));
        }
        let after = snapshot_cursor_after(cursor, snapshot_id)?;
        let rows = sqlx::query_as::<_, (String, String)>(
            "SELECT kind, payload FROM sync_snapshot_items
             WHERE snapshot_id = ? AND position >= ?
             ORDER BY position
             LIMIT ?",
        )
        .bind(snapshot_id)
        .bind(after)
        .bind(limit + 1)
        .fetch_all(&mut *tx)
        .await
        .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        build_snapshot_page(
            snapshot_id.to_string(),
            high_water,
            expires_at,
            after,
            limit,
            rows,
        )
    }

    pub(crate) async fn sync_changes(
        &self,
        owner_id: &str,
        after: i64,
        limit: i64,
    ) -> Result<Option<(Vec<SyncChange>, i64)>, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let (current, min_retained): (i64, i64) = sqlx::query_as(
            "SELECT current_seq,min_retained_seq FROM sync_sequences WHERE owner_id=?",
        )
        .bind(owner_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?
        .unwrap_or_default();
        if after < min_retained || after > current {
            return Ok(None);
        }
        let rows = sqlx::query(
            "SELECT * FROM sync_changes
             WHERE owner_id = ? AND seq > ? AND entity_type <> 'vault_node'
               AND NOT EXISTS(SELECT 1 FROM image_publications ip WHERE ip.node_id=sync_changes.entity_id)
               AND COALESCE(json_extract(snapshot,'$.name'),'')<>'.图床'
               AND NOT EXISTS(
                   WITH RECURSIVE chain(id, parent_id, name) AS (
                       SELECT n.id, n.parent_id, n.name FROM nodes n
                       WHERE n.id = COALESCE(
                           json_extract(sync_changes.snapshot,'$.parent_id'),
                           sync_changes.entity_id
                       )
                       UNION
                       SELECT p.id, p.parent_id, p.name FROM nodes p
                       JOIN chain c ON p.id = c.parent_id
                   )
                   SELECT 1 FROM chain WHERE name = '.图床'
               )
             ORDER BY seq LIMIT ?",
        )
        .bind(owner_id)
        .bind(after)
        .bind(limit)
        .fetch_all(&mut *tx)
        .await
        .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        rows.iter()
            .map(row_to_change)
            .collect::<Result<Vec<_>, _>>()
            .map(|changes| Some((changes, current)))
            .map_err(database_error)
    }

    pub(crate) async fn reconcile_device_assets(
        &self,
        owner_id: &str,
        device_id: &str,
        assets: &[DeviceAssetInput],
        now: DateTime<Utc>,
    ) -> Result<Vec<DeviceAssetStatus>, AppError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(database_error)?;
        let mut results = Vec::with_capacity(assets.len());
        for input in assets {
            let library_id = if input.library_id.trim().is_empty() {
                "default"
            } else {
                input.library_id.trim()
            };
            let checksum = input.checksum_sha256.to_ascii_lowercase();
            #[allow(clippy::type_complexity)]
            let previous: Option<(
                Option<String>,
                Option<String>,
                String,
                String,
                i64,
                Option<DateTime<Utc>>,
            )> = sqlx::query_as(
                "SELECT asset_id, motion_asset_id, state, checksum_sha256, size_bytes,
                            backed_up_at
                     FROM device_assets
                     WHERE device_id = ? AND library_id = ? AND local_asset_id = ?",
            )
            .bind(device_id)
            .bind(library_id)
            .bind(&input.local_asset_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(database_error)?;
            let same_content = previous.as_ref().is_some_and(|row| {
                row.3.eq_ignore_ascii_case(&checksum) && row.4 == input.size_bytes
            });
            let was_uploaded = previous
                .as_ref()
                .is_some_and(|row| row.2 == "uploaded" || row.2 == "partial");

            let original = match input.asset_id.as_deref() {
                Some(asset_id) => resolve_visible_asset(&mut tx, owner_id, asset_id).await?,
                None => {
                    resolve_visible_asset_by_content(&mut tx, owner_id, &checksum, input.size_bytes)
                        .await?
                }
            };
            let mut motion = None;
            if let Some(original) = original.as_ref()
                && let Some(motion_file_id) = original.motion_file_id.as_deref()
            {
                motion = resolve_visible_asset_by_file(&mut tx, owner_id, motion_file_id).await?;
            }
            if input.live_photo {
                if let Some(requested) = input.motion_asset_id.as_deref() {
                    let requested = resolve_visible_asset(&mut tx, owner_id, requested).await?;
                    let matches_original = match (&original, &requested) {
                        (Some(original), Some(requested)) => original
                            .motion_file_id
                            .as_deref()
                            .is_some_and(|file_id| file_id == requested.file_id),
                        _ => false,
                    };
                    if matches_original {
                        motion = requested;
                    }
                }
            } else {
                motion = None;
            }

            let status = if original.is_some() && (!input.live_photo || motion.is_some()) {
                "uploaded"
            } else if original.is_some() || motion.is_some() {
                "partial"
            } else if same_content && was_uploaded {
                "cloud_missing"
            } else {
                "pending"
            };
            let asset_id = original.as_ref().map(|asset| asset.id.clone());
            let motion_asset_id = motion.as_ref().map(|asset| asset.id.clone());
            let uploaded = status == "uploaded";
            let backed_up_at = uploaded.then(|| {
                if same_content {
                    previous.as_ref().and_then(|row| row.5).unwrap_or(now)
                } else {
                    now
                }
            });
            sqlx::query(
                "INSERT INTO device_assets(
                    device_id, library_id, local_asset_id, asset_id, motion_asset_id,
                    source_album, original_name, source_modified_at, checksum_sha256,
                    size_bytes, state, backed_up_at, last_seen_at
                 ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT(device_id, library_id, local_asset_id) DO UPDATE SET
                    asset_id = excluded.asset_id,
                    motion_asset_id = excluded.motion_asset_id,
                    source_album = excluded.source_album,
                    original_name = excluded.original_name,
                    source_modified_at = excluded.source_modified_at,
                    checksum_sha256 = excluded.checksum_sha256,
                    size_bytes = excluded.size_bytes,
                    state = excluded.state,
                    backed_up_at = excluded.backed_up_at,
                    last_seen_at = excluded.last_seen_at",
            )
            .bind(device_id)
            .bind(library_id)
            .bind(&input.local_asset_id)
            .bind(&asset_id)
            .bind(&motion_asset_id)
            .bind(&input.source_album)
            .bind(&input.original_name)
            .bind(&input.source_modified_at)
            .bind(&checksum)
            .bind(input.size_bytes)
            .bind(status)
            .bind(backed_up_at)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            results.push(DeviceAssetStatus {
                local_asset_id: input.local_asset_id.clone(),
                asset_id,
                motion_asset_id,
                status: status.to_string(),
            });
        }
        tx.commit().await.map_err(database_error)?;
        Ok(results)
    }

    pub(crate) async fn apply_sync_mutation(
        &self,
        owner_id: &str,
        device_id: &str,
        mutation: &SyncMutation,
        v2: bool,
        now: DateTime<Utc>,
    ) -> Result<(SyncApplyResult, bool), AppError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(database_error)?;
        let hash = hex::encode(sha2::Sha256::digest(
            serde_json::to_vec(mutation).map_err(|e| AppError::Internal(e.to_string()))?,
        ));
        let existing: Option<(String,Option<String>)> = sqlx::query_as(
            "SELECT result_json,request_hash FROM sync_mutations WHERE device_id = ? AND mutation_id = ?",
        )
        .bind(device_id)
        .bind(&mutation.mutation_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?;
        if let Some((json, previous_hash)) = existing {
            if v2 && previous_hash.is_some_and(|key| key != hash) {
                return Ok((
                    SyncApplyResult::Rejected {
                        code: "idempotency_key_reused".into(),
                        message: "同一操作标识对应不同内容".into(),
                    },
                    false,
                ));
            }
            let previous: SyncApplyResult = serde_json::from_str(&json)
                .map_err(|error| AppError::Internal(format!("同步幂等记录损坏: {error}")))?;
            if v2 {
                return Ok((previous, true));
            }
            let node = match previous {
                SyncApplyResult::Applied { node } => Some(node),
                SyncApplyResult::Conflict { node, .. } => node,
                SyncApplyResult::Duplicate { node } => node,
                SyncApplyResult::Rejected { .. } => None,
            };
            tx.commit().await.map_err(database_error)?;
            return Ok((SyncApplyResult::Duplicate { node }, true));
        }

        let result = match mutation.operation.as_str() {
            "create_folder" => apply_create_folder(&mut tx, owner_id, mutation, now).await?,
            "rename" | "move" => {
                apply_update_node(&mut tx, owner_id, NodeSpace::Default, mutation, now).await?
            }
            "delete" => apply_delete_node(&mut tx, owner_id, mutation, now).await?,
            other => SyncApplyResult::Rejected {
                code: "unsupported_operation".to_string(),
                message: format!("不支持的同步操作: {other}"),
            },
        };
        let json = serde_json::to_string(&result)
            .map_err(|error| AppError::Internal(format!("同步结果序列化失败: {error}")))?;
        sqlx::query(
            "INSERT INTO sync_mutations(device_id, mutation_id, result_json, created_at,request_hash)
             VALUES (?, ?, ?, ?,?)",
        )
        .bind(device_id)
        .bind(&mutation.mutation_id)
        .bind(json)
        .bind(now)
        .bind(hash)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok((result, false))
    }
}
