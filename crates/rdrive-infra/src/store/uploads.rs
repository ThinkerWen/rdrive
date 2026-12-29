use super::*;

impl SqliteStore {
    pub(crate) async fn create_upload(
        &self,
        upload: &UploadSession,
    ) -> Result<UploadSession, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        validate_parent(
            &mut tx,
            &upload.owner_id,
            upload.parent_id.as_deref(),
            upload.space,
        )
        .await?;
        let updated = sqlx::query(
            "UPDATE users
             SET reserved_bytes = reserved_bytes + ?
             WHERE id = ? AND used_bytes + reserved_bytes + ? <= quota_bytes",
        )
        .bind(upload.size_bytes)
        .bind(&upload.owner_id)
        .bind(upload.size_bytes)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?
        .rows_affected();
        if updated == 0 {
            let exists: Option<i64> = sqlx::query_scalar("SELECT 1 FROM users WHERE id = ?")
                .bind(&upload.owner_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(database_error)?;
            return if exists.is_some() {
                Err(AppError::QuotaExceeded("存储配额不足".to_string()))
            } else {
                Err(AppError::Unauthorized)
            };
        }
        sqlx::query(
            "INSERT INTO upload_sessions(
                id, owner_id, parent_id, space, storage_id, name, size_bytes, mime_type, chunk_size,
                part_count, state, reserved_bytes, result_node_id, checksum_sha256, expires_at,
                created_at, updated_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&upload.id)
        .bind(&upload.owner_id)
        .bind(&upload.parent_id)
        .bind(upload.space.as_str())
        .bind(&upload.storage_id)
        .bind(&upload.name)
        .bind(upload.size_bytes)
        .bind(&upload.mime_type)
        .bind(upload.chunk_size)
        .bind(upload.part_count)
        .bind(&upload.state)
        .bind(upload.reserved_bytes)
        .bind(&upload.result_node_id)
        .bind(&upload.checksum_sha256)
        .bind(upload.expires_at)
        .bind(upload.created_at)
        .bind(upload.updated_at)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok(upload.clone())
    }

    pub(crate) async fn get_upload(
        &self,
        owner_id: &str,
        session_id: &str,
    ) -> Result<Option<UploadSession>, AppError> {
        let row = sqlx::query("SELECT * FROM upload_sessions WHERE id = ? AND owner_id = ?")
            .bind(session_id)
            .bind(owner_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(database_error)?;
        row.as_ref()
            .map(row_to_upload)
            .transpose()
            .map_err(database_error)
    }

    pub(crate) async fn save_upload_part(&self, part: &UploadPart) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        sqlx::query(
            "INSERT INTO upload_parts(session_id, part_no, size_bytes, checksum_sha256, received_at)
             VALUES (?, ?, ?, ?, ?)
             ON CONFLICT(session_id, part_no) DO UPDATE SET
                size_bytes = excluded.size_bytes,
                checksum_sha256 = excluded.checksum_sha256,
                received_at = excluded.received_at",
        )
        .bind(&part.session_id)
        .bind(part.part_no)
        .bind(part.size_bytes)
        .bind(&part.checksum_sha256)
        .bind(part.received_at)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        sqlx::query(
            "UPDATE upload_sessions
             SET checksum_sha256 = NULL, updated_at = ?
             WHERE id = ? AND state = 'initialized'",
        )
        .bind(part.received_at)
        .bind(&part.session_id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok(())
    }

    pub(crate) async fn list_upload_parts(
        &self,
        session_id: &str,
    ) -> Result<Vec<UploadPart>, AppError> {
        let rows = sqlx::query("SELECT * FROM upload_parts WHERE session_id = ? ORDER BY part_no")
            .bind(session_id)
            .fetch_all(&self.pool)
            .await
            .map_err(database_error)?;
        rows.iter()
            .map(row_to_part)
            .collect::<Result<_, _>>()
            .map_err(database_error)
    }

    pub(crate) async fn set_upload_checksum(
        &self,
        owner_id: &str,
        session_id: &str,
        checksum_sha256: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let updated = sqlx::query(
            "UPDATE upload_sessions
             SET checksum_sha256 = ?, updated_at = ?
             WHERE id = ? AND owner_id = ? AND state = 'initialized'",
        )
        .bind(checksum_sha256)
        .bind(now)
        .bind(session_id)
        .bind(owner_id)
        .execute(&self.pool)
        .await
        .map_err(database_error)?
        .rows_affected();
        if updated == 0 {
            return Err(AppError::Conflict("上传会话当前不可检测".to_string()));
        }
        Ok(())
    }

    pub(crate) async fn check_upload_conflicts(
        &self,
        owner_id: &str,
        space: NodeSpace,
        parent_id: Option<&str>,
        name: &str,
        size_bytes: i64,
        checksum_sha256: &str,
    ) -> Result<UploadCheck, AppError> {
        let name_conflict = find_active_child(&self.pool, owner_id, space, parent_id, name).await?;
        let suggested_name = if name_conflict.is_some() {
            let names = sibling_names(&self.pool, owner_id, space, parent_id).await?;
            Some(next_available_name(&names, name))
        } else {
            None
        };
        let overwrite_target = name_conflict
            .clone()
            .filter(|node| node.kind == NodeKind::File);
        let row = sqlx::query(
            "SELECT n.*
             FROM blobs b
             JOIN node_versions v ON v.blob_id = b.id
             JOIN nodes n ON n.current_version_id = v.id
             WHERE b.owner_id = ? AND b.space = ?
               AND b.checksum_sha256 = ?
               AND b.size_bytes = ? AND b.state = 'active'
               AND n.owner_id = ? AND n.space = ? AND n.in_trash = 0 AND n.kind = 'file'
             ORDER BY n.updated_at DESC, n.id
             LIMIT 1",
        )
        .bind(owner_id)
        .bind(space.as_str())
        .bind(checksum_sha256)
        .bind(size_bytes)
        .bind(owner_id)
        .bind(space.as_str())
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        let content_duplicate = row
            .as_ref()
            .map(row_to_node)
            .transpose()
            .map_err(database_error)?;
        Ok(UploadCheck {
            name_conflict,
            content_duplicate,
            suggested_name,
            overwrite_target,
            checksum_sha256: checksum_sha256.to_string(),
            size_bytes,
        })
    }

    pub(crate) async fn finalize_upload(
        &self,
        owner_id: &str,
        session_id: &str,
        blob: &NewBlob,
        policy: UploadConflictPolicy,
        expected: Option<(&str, i64)>,
        now: DateTime<Utc>,
    ) -> Result<UploadFinalizeResult, AppError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(database_error)?;
        let row = sqlx::query("SELECT * FROM upload_sessions WHERE id = ? AND owner_id = ?")
            .bind(session_id)
            .bind(owner_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(database_error)?
            .ok_or_else(|| AppError::NotFound("上传会话不存在".to_string()))?;
        let upload = row_to_upload(&row).map_err(database_error)?;
        if upload.state == "completed"
            && let Some(node_id) = upload.result_node_id
        {
            let node = node_in_tx(&mut tx, owner_id, &node_id, false)
                .await?
                .ok_or_else(|| AppError::Conflict("上传结果不可用".to_string()))?;
            return Ok(UploadFinalizeResult {
                renamed: node.name != upload.name,
                node,
                blob_reused: false,
                overwritten: false,
            });
        }
        if upload.state != "initialized" || upload.expires_at <= now {
            return Err(AppError::Conflict("上传会话不可完成".to_string()));
        }
        if let Some(expected) = upload.checksum_sha256.as_deref()
            && expected != blob.checksum_sha256
        {
            return Err(AppError::Conflict(
                "文件内容在检测后发生变化，请重新检测".to_string(),
            ));
        }
        validate_parent(&mut tx, owner_id, upload.parent_id.as_deref(), upload.space).await?;
        let existing = find_active_child(
            &mut *tx,
            owner_id,
            upload.space,
            upload.parent_id.as_deref(),
            &upload.name,
        )
        .await?;
        if let Some((id, version)) = expected
            && (policy != UploadConflictPolicy::Overwrite
                || !existing
                    .as_ref()
                    .is_some_and(|node| node.id == id && node.version == version))
        {
            return Err(AppError::PreconditionFailed(
                "覆盖目标已变化，请重新检查".into(),
            ));
        }
        let reused = match policy {
            UploadConflictPolicy::Reuse => {
                find_active_content_child(
                    &mut *tx,
                    owner_id,
                    upload.space,
                    upload.parent_id.as_deref(),
                    &blob.checksum_sha256,
                    blob.size_bytes,
                )
                .await?
            }
            UploadConflictPolicy::KeepBoth => match existing.as_ref() {
                Some(node)
                    if node.kind == NodeKind::File
                        && node_content_matches(
                            &mut *tx,
                            &node.id,
                            &blob.checksum_sha256,
                            blob.size_bytes,
                        )
                        .await? =>
                {
                    Some(node.clone())
                }
                _ => None,
            },
            _ => None,
        };
        if let Some(reused) = reused {
            sqlx::query(
                "UPDATE users
                 SET reserved_bytes = MAX(reserved_bytes - ?, 0)
                 WHERE id = ?",
            )
            .bind(upload.reserved_bytes)
            .bind(owner_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            sqlx::query(
                "UPDATE upload_sessions
                 SET state = 'completed', reserved_bytes = 0, result_node_id = ?, updated_at = ?
                 WHERE id = ?",
            )
            .bind(&reused.id)
            .bind(now)
            .bind(session_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            tx.commit().await.map_err(database_error)?;
            return Ok(UploadFinalizeResult {
                renamed: reused.name != upload.name,
                node: reused,
                blob_reused: true,
                overwritten: false,
            });
        }
        let mut final_name = upload.name.clone();
        match policy {
            UploadConflictPolicy::Strict if existing.is_some() => {
                return Err(AppError::Conflict("同级目录已存在同名项目".to_string()));
            }
            UploadConflictPolicy::KeepBoth | UploadConflictPolicy::Reuse if existing.is_some() => {
                let names = sibling_names(
                    &mut *tx,
                    owner_id,
                    upload.space,
                    upload.parent_id.as_deref(),
                )
                .await?;
                final_name = next_available_name(&names, &upload.name);
            }
            UploadConflictPolicy::Overwrite
                if existing
                    .as_ref()
                    .is_some_and(|node| node.kind == NodeKind::Folder) =>
            {
                return Err(AppError::Conflict("同名文件夹不能被文件覆盖".to_string()));
            }
            _ => {}
        }
        let seq = next_seq(&mut tx, owner_id, now).await?;
        let (blob_id, blob_reused) =
            acquire_blob(&mut tx, owner_id, upload.space, blob, now).await?;
        let (file_id, _file_created) = ensure_file_for_blob(
            &mut tx,
            owner_id,
            upload.space,
            &blob_id,
            blob.size_bytes,
            &upload.mime_type,
            &upload.name,
            now,
        )
        .await?;
        let overwrite_current = if policy == UploadConflictPolicy::Overwrite {
            existing.clone().filter(|node| node.kind == NodeKind::File)
        } else {
            None
        };
        let overwritten = overwrite_current.is_some();
        let renamed = final_name != upload.name;
        let node = if let Some(current) = overwrite_current {
            let version_id = uuid::Uuid::now_v7().to_string();
            sqlx::query(
                "INSERT INTO node_versions(
                 id, node_id, version, blob_id, size_bytes, mime_type, created_at
                 )
                 VALUES (?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&version_id)
            .bind(&current.id)
            .bind(current.version + 1)
            .bind(&blob_id)
            .bind(blob.size_bytes)
            .bind(&upload.mime_type)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            sqlx::query(
                "UPDATE nodes
                 SET file_id = ?, current_version_id = ?, size_bytes = ?, mime_type = ?,
                     version = version + 1, change_seq = ?, updated_at = ?
                 WHERE id = ? AND owner_id = ?",
            )
            .bind(&file_id)
            .bind(&version_id)
            .bind(blob.size_bytes)
            .bind(&upload.mime_type)
            .bind(seq)
            .bind(now)
            .bind(&current.id)
            .bind(owner_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            node_in_tx(&mut tx, owner_id, &current.id, false)
                .await?
                .ok_or_else(|| AppError::Internal("覆盖后的节点不可用".to_string()))?
        } else {
            let node_id = uuid::Uuid::now_v7().to_string();
            let version_id = uuid::Uuid::now_v7().to_string();
            let node = Node {
                id: node_id.clone(),
                owner_id: owner_id.to_string(),
                parent_id: upload.parent_id.clone(),
                space: upload.space,
                name: final_name,
                kind: NodeKind::File,
                size_bytes: blob.size_bytes,
                mime_type: upload.mime_type.clone(),
                current_version_id: Some(version_id.clone()),
                version: 1,
                change_seq: seq,
                in_trash: false,
                created_at: now,
                updated_at: now,
            };
            insert_node(&mut tx, &node, &name_key(&node.name)).await?;
            sqlx::query("UPDATE nodes SET file_id = ? WHERE id = ?")
                .bind(&file_id)
                .bind(&node_id)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
            sqlx::query(
                "INSERT INTO node_versions(
                 id, node_id, version, blob_id, size_bytes, mime_type, created_at
                 )
                 VALUES (?, ?, 1, ?, ?, ?, ?)",
            )
            .bind(&version_id)
            .bind(&node_id)
            .bind(&blob_id)
            .bind(blob.size_bytes)
            .bind(&upload.mime_type)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            node
        };
        prune_node_history(&mut tx, owner_id, &node.id, now).await?;
        if upload.space == NodeSpace::Default {
            refresh_live_photo_pair_candidates(&mut tx, owner_id, &node, now).await?;
        }
        cleanup_orphan_files(&mut tx, owner_id, now).await?;
        sqlx::query(
            "UPDATE users
             SET reserved_bytes = MAX(reserved_bytes - ?, 0)
             WHERE id = ?",
        )
        .bind(upload.reserved_bytes)
        .bind(owner_id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        recompute_used_bytes(&mut tx, owner_id).await?;
        sqlx::query(
            "UPDATE upload_sessions
             SET state = 'completed', reserved_bytes = 0, result_node_id = ?, updated_at = ?
             WHERE id = ?",
        )
        .bind(&node.id)
        .bind(now)
        .bind(session_id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        record_change(
            &mut tx,
            owner_id,
            seq,
            node_entity_type(upload.space),
            &node.id,
            if overwritten { "update" } else { "create" },
            node.version,
            Some(&node),
            now,
        )
        .await?;
        tx.commit().await.map_err(database_error)?;
        Ok(UploadFinalizeResult {
            node,
            blob_reused,
            overwritten,
            renamed,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn finalize_reference(
        &self,
        owner_id: &str,
        space: NodeSpace,
        parent_id: Option<&str>,
        name: &str,
        size_bytes: i64,
        checksum_sha256: &str,
        policy: UploadConflictPolicy,
        expected: Option<(&str, i64)>,
        now: DateTime<Utc>,
        max_media_bytes: i64,
    ) -> Result<UploadFinalizeResult, AppError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(database_error)?;
        let existing_file: Option<(String, String, i64, String)> = sqlx::query_as(
            "SELECT f.id, f.blob_id, f.size_bytes, f.mime_type
             FROM files f
             JOIN blobs b ON b.id = f.blob_id
             WHERE f.owner_id = ? AND f.space = ?
               AND b.checksum_sha256 = ? AND b.size_bytes = ? AND b.state = 'active'
               AND EXISTS (
                   SELECT 1 FROM nodes fn
                   WHERE fn.file_id = f.id AND fn.in_trash = 0 AND fn.kind = 'file'
               )
             ORDER BY f.created_at, f.id
             LIMIT 1",
        )
        .bind(owner_id)
        .bind(space.as_str())
        .bind(checksum_sha256)
        .bind(size_bytes)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?;
        let Some((file_id, blob_id, file_size, file_mime)) = existing_file else {
            return Err(AppError::NotFound("云端不存在相同内容的文件".to_string()));
        };
        if max_media_bytes > 0 && file_size > max_media_bytes && media_kind(&file_mime).is_some() {
            return Err(AppError::PayloadTooLarge(format!(
                "媒体文件超过单文件上传上限（{max_media_bytes} 字节）"
            )));
        }
        validate_parent(&mut tx, owner_id, parent_id, space).await?;
        let existing = find_active_child(&mut *tx, owner_id, space, parent_id, name).await?;
        if let Some((id, version)) = expected
            && (policy != UploadConflictPolicy::Overwrite
                || !existing
                    .as_ref()
                    .is_some_and(|node| node.id == id && node.version == version))
        {
            return Err(AppError::PreconditionFailed(
                "覆盖目标已变化，请重新检查".into(),
            ));
        }
        let reused = if policy == UploadConflictPolicy::Reuse {
            find_active_file_child(&mut *tx, owner_id, space, parent_id, &file_id).await?
        } else if policy == UploadConflictPolicy::KeepBoth
            && let Some(current) = existing.as_ref().filter(|node| node.kind == NodeKind::File)
        {
            let current_file_id: Option<String> =
                sqlx::query_scalar("SELECT file_id FROM nodes WHERE id = ?")
                    .bind(&current.id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(database_error)?;
            (current_file_id.as_deref() == Some(file_id.as_str())).then(|| current.clone())
        } else {
            None
        };
        if let Some(reused) = reused {
            tx.rollback().await.map_err(database_error)?;
            return Ok(UploadFinalizeResult {
                node: reused,
                blob_reused: true,
                overwritten: false,
                renamed: false,
            });
        }
        let mut final_name = clean_name(name);
        match policy {
            UploadConflictPolicy::Strict if existing.is_some() => {
                return Err(AppError::Conflict("同级目录已存在同名项目".to_string()));
            }
            UploadConflictPolicy::Reuse if existing.is_some() => {
                let existing = existing.as_ref().expect("checked above");
                if existing.kind == NodeKind::File {
                    let existing_file_id: Option<String> =
                        sqlx::query_scalar("SELECT file_id FROM nodes WHERE id = ?")
                            .bind(&existing.id)
                            .fetch_optional(&mut *tx)
                            .await
                            .map_err(database_error)?;
                    if existing_file_id.as_deref() == Some(file_id.as_str()) {
                        tx.rollback().await.map_err(database_error)?;
                        return Ok(UploadFinalizeResult {
                            node: existing.clone(),
                            blob_reused: true,
                            overwritten: false,
                            renamed: false,
                        });
                    }
                }
                let names = sibling_names(&mut *tx, owner_id, space, parent_id).await?;
                final_name = next_available_name(&names, &final_name);
            }
            UploadConflictPolicy::KeepBoth if existing.is_some() => {
                let names = sibling_names(&mut *tx, owner_id, space, parent_id).await?;
                final_name = next_available_name(&names, &final_name);
            }
            UploadConflictPolicy::Overwrite
                if existing
                    .as_ref()
                    .is_some_and(|node| node.kind == NodeKind::Folder) =>
            {
                return Err(AppError::Conflict("同名文件夹不能被文件覆盖".to_string()));
            }
            _ => {}
        }
        let seq = next_seq(&mut tx, owner_id, now).await?;
        sqlx::query("UPDATE blobs SET ref_count = ref_count + 1 WHERE id = ?")
            .bind(&blob_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        let overwrite_current = if policy == UploadConflictPolicy::Overwrite {
            existing.clone().filter(|node| node.kind == NodeKind::File)
        } else {
            None
        };
        let overwritten = overwrite_current.is_some();
        let renamed = final_name != clean_name(name);
        let node = if let Some(current) = overwrite_current {
            let version_id = uuid::Uuid::now_v7().to_string();
            sqlx::query(
                "INSERT INTO node_versions(
                 id, node_id, version, blob_id, size_bytes, mime_type, created_at
                 )
                 VALUES (?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&version_id)
            .bind(&current.id)
            .bind(current.version + 1)
            .bind(&blob_id)
            .bind(file_size)
            .bind(&file_mime)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            sqlx::query(
                "UPDATE nodes
                 SET file_id = ?, current_version_id = ?, size_bytes = ?, mime_type = ?,
                     version = version + 1, change_seq = ?, updated_at = ?
                 WHERE id = ? AND owner_id = ?",
            )
            .bind(&file_id)
            .bind(&version_id)
            .bind(file_size)
            .bind(&file_mime)
            .bind(seq)
            .bind(now)
            .bind(&current.id)
            .bind(owner_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            node_in_tx(&mut tx, owner_id, &current.id, false)
                .await?
                .ok_or_else(|| AppError::Internal("覆盖后的节点不可用".to_string()))?
        } else {
            let node_id = uuid::Uuid::now_v7().to_string();
            let version_id = uuid::Uuid::now_v7().to_string();
            let node = Node {
                id: node_id.clone(),
                owner_id: owner_id.to_string(),
                parent_id: parent_id.map(ToOwned::to_owned),
                space,
                name: final_name,
                kind: NodeKind::File,
                size_bytes: file_size,
                mime_type: file_mime,
                current_version_id: Some(version_id.clone()),
                version: 1,
                change_seq: seq,
                in_trash: false,
                created_at: now,
                updated_at: now,
            };
            insert_node(&mut tx, &node, &name_key(&node.name)).await?;
            sqlx::query("UPDATE nodes SET file_id = ? WHERE id = ?")
                .bind(&file_id)
                .bind(&node_id)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
            sqlx::query(
                "INSERT INTO node_versions(
                 id, node_id, version, blob_id, size_bytes, mime_type, created_at
                 )
                 VALUES (?, ?, 1, ?, ?, ?, ?)",
            )
            .bind(&version_id)
            .bind(&node_id)
            .bind(&blob_id)
            .bind(file_size)
            .bind(&node.mime_type)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            node
        };
        prune_node_history(&mut tx, owner_id, &node.id, now).await?;
        if space == NodeSpace::Default {
            refresh_live_photo_pair_candidates(&mut tx, owner_id, &node, now).await?;
        }
        cleanup_orphan_files(&mut tx, owner_id, now).await?;
        recompute_used_bytes(&mut tx, owner_id).await?;
        record_change(
            &mut tx,
            owner_id,
            seq,
            node_entity_type(space),
            &node.id,
            if overwritten { "update" } else { "create" },
            node.version,
            Some(&node),
            now,
        )
        .await?;
        tx.commit().await.map_err(database_error)?;
        Ok(UploadFinalizeResult {
            node,
            blob_reused: true,
            overwritten,
            renamed,
        })
    }

    pub(crate) async fn cancel_upload(
        &self,
        owner_id: &str,
        session_id: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<UploadSession>, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let row = sqlx::query(
            "SELECT * FROM upload_sessions WHERE id = ? AND owner_id = ? AND state = 'initialized'",
        )
        .bind(session_id)
        .bind(owner_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?;
        let Some(row) = row else {
            tx.commit().await.map_err(database_error)?;
            return Ok(None);
        };
        let upload = row_to_upload(&row).map_err(database_error)?;
        sqlx::query(
            "UPDATE upload_sessions SET state = 'cancelled', reserved_bytes = 0, updated_at = ?
             WHERE id = ?",
        )
        .bind(now)
        .bind(session_id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        sqlx::query("UPDATE users SET reserved_bytes = MAX(reserved_bytes - ?, 0) WHERE id = ?")
            .bind(upload.reserved_bytes)
            .bind(owner_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok(Some(upload))
    }
}
