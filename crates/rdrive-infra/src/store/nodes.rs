use super::*;

impl SqliteStore {
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn list_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        parent_id: Option<&str>,
        kind: Option<NodeKind>,
        query: Option<&str>,
        text_only: bool,
        page: Option<&rdrive_application::DirectoryPage>,
    ) -> Result<Vec<Node>, AppError> {
        let text_only = i64::from(text_only);
        let kind = kind.map(|kind| kind.as_str());
        let mut sql = QueryBuilder::<Sqlite>::new("SELECT * FROM nodes WHERE owner_id = ");
        sql.push_bind(owner_id)
            .push(" AND space = ")
            .push_bind(space.as_str())
            .push(" AND in_trash=0");
        if text_only == 0 {
            sql.push(" AND parent_id IS ").push_bind(parent_id);
        } else {
            sql.push(" AND (mime_type LIKE 'text/%' OR mime_type IN ('application/json','application/xml'))");
        }
        if let Some(kind) = kind {
            sql.push(" AND kind=").push_bind(kind);
        }
        if let Some(value) = query.map(str::trim).filter(|value| !value.is_empty()) {
            sql.push(" AND name_key LIKE '%' || lower(")
                .push_bind(value)
                .push(") || '%'");
        }
        if page.is_some() || text_only == 1 {
            sql.push(" AND substr(name,1,1) <> '.'");
        }
        let sort = page.map_or("name", |page| page.sort.as_str());
        let column = match sort {
            "name" => "name_key",
            "size" => "size_bytes",
            "created_at" => "julianday(created_at)",
            "updated_at" => "julianday(updated_at)",
            _ => return Err(AppError::BadRequest("无效的排序字段".into())),
        };
        let descending = page.is_some_and(|page| page.descending);
        if let Some(page) = page
            && let Some(cursor) = page.after.as_deref()
        {
            let invalid = || AppError::BadRequest("目录游标无效".into());
            let bytes = cursor
                .strip_prefix("v1.")
                .and_then(|key| hex::decode(key).ok())
                .ok_or_else(invalid)?;
            let (scope, group, key, id): (String, i64, String, String) =
                serde_json::from_slice(&bytes).map_err(|_| invalid())?;
            let expected = format!(
                "{:?}",
                (
                    owner_id,
                    space,
                    parent_id,
                    kind.and_then(NodeKind::parse),
                    query,
                    sort,
                    descending
                )
            );
            if scope != hex::encode(sha2::Sha256::digest(expected)) {
                return Err(invalid());
            }
            sql.push(" AND (CASE kind WHEN 'folder' THEN 0 ELSE 1 END > ")
                .push_bind(group)
                .push(" OR (CASE kind WHEN 'folder' THEN 0 ELSE 1 END = ")
                .push_bind(group)
                .push(" AND (")
                .push(column)
                .push(",id)")
                .push(if descending { " < (" } else { " > (" });
            match sort {
                "size" => {
                    sql.push_bind(key.parse::<i64>().map_err(|_| invalid())?);
                }
                "name" => {
                    sql.push_bind(key);
                }
                _ => {
                    sql.push("julianday(").push_bind(key).push(")");
                }
            }
            sql.push(",").push_bind(id).push(")))");
        }
        let direction = if descending { " DESC" } else { " ASC" };
        sql.push(" ORDER BY CASE kind WHEN 'folder' THEN 0 ELSE 1 END, ")
            .push(column)
            .push(direction)
            .push(",id")
            .push(direction);
        if let Some(page) = page {
            sql.push(" LIMIT ").push_bind(page.limit + 1);
        }
        let rows = sql
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(database_error)?;
        rows.iter()
            .map(row_to_node)
            .collect::<Result<_, _>>()
            .map_err(database_error)
    }

    pub(crate) async fn list_all_nodes(&self, owner_id: &str) -> Result<Vec<Node>, AppError> {
        let rows = sqlx::query(
            "SELECT * FROM nodes
             WHERE owner_id = ? AND space = 'default' AND in_trash = 0
             ORDER BY change_seq, id",
        )
        .bind(owner_id)
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        rows.iter()
            .map(row_to_node)
            .collect::<Result<_, _>>()
            .map_err(database_error)
    }

    pub(crate) async fn list_subtree_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
    ) -> Result<Vec<Node>, AppError> {
        let rows = sqlx::query(
            "WITH RECURSIVE subtree(id, depth) AS (
                SELECT id, 0 FROM nodes
                WHERE id = ?1 AND owner_id = ?2 AND space = ?3 AND in_trash = 0
                  AND substr(name, 1, 1) <> '.'
                UNION ALL
                SELECT n.id, s.depth + 1 FROM nodes n
                JOIN subtree s ON n.parent_id = s.id
                WHERE n.owner_id = ?2 AND n.space = ?3 AND n.in_trash = 0
                  AND substr(n.name, 1, 1) <> '.'
             )
             SELECT n.* FROM nodes n JOIN subtree s ON n.id = s.id
             ORDER BY s.depth, CASE n.kind WHEN 'folder' THEN 0 ELSE 1 END, n.name_key, n.id
             LIMIT 10001",
        )
        .bind(node_id)
        .bind(owner_id)
        .bind(space.as_str())
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        rows.iter()
            .map(row_to_node)
            .collect::<Result<_, _>>()
            .map_err(database_error)
    }

    pub(crate) async fn get_node(
        &self,
        owner_id: &str,
        node_id: &str,
        include_trash: bool,
    ) -> Result<Option<Node>, AppError> {
        let row = sqlx::query(
            "SELECT * FROM nodes WHERE id = ? AND owner_id = ? AND (? = 1 OR in_trash = 0)",
        )
        .bind(node_id)
        .bind(owner_id)
        .bind(i64::from(include_trash))
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        row.as_ref()
            .map(row_to_node)
            .transpose()
            .map_err(database_error)
    }

    pub(crate) async fn create_folder(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        parent_id: Option<&str>,
        name: &str,
        now: DateTime<Utc>,
    ) -> Result<Node, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let node =
            create_folder_in_tx(&mut tx, owner_id, space, node_id, parent_id, name, now).await?;
        tx.commit().await.map_err(database_error)?;
        Ok(node)
    }

    pub(crate) async fn update_node(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        name: Option<&str>,
        parent_id: Option<Option<&str>>,
        now: DateTime<Utc>,
    ) -> Result<Node, AppError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(database_error)?;
        let mutation = SyncMutation {
            mutation_id: String::new(),
            operation: if parent_id.is_some() {
                "move"
            } else {
                "rename"
            }
            .into(),
            node_id: node_id.into(),
            parent_id: parent_id.flatten().map(str::to_owned),
            name: name.map(str::to_owned),
            base_version: None,
        };
        let result = apply_update_node(&mut tx, owner_id, space, &mutation, now).await?;
        let updated = applied_node(result)?;
        tx.commit().await.map_err(database_error)?;
        Ok(updated)
    }

    pub(crate) async fn copy_node(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_id: &str,
        parent_id: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<Node, AppError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(database_error)?;
        let source = node_in_tx(&mut tx, owner_id, node_id, false)
            .await?
            .ok_or_else(|| AppError::NotFound("节点不存在".to_string()))?;
        if source.space != space {
            return Err(AppError::NotFound("节点不存在".to_string()));
        }
        validate_parent(&mut tx, owner_id, parent_id, space).await?;
        if source.kind == NodeKind::Folder
            && let Some(parent_id) = parent_id
        {
            let nested: Option<i64> = sqlx::query_scalar(
                "WITH RECURSIVE ancestors(id) AS (
                    SELECT ?1
                    UNION ALL
                    SELECT n.parent_id FROM nodes n JOIN ancestors a ON n.id = a.id
                    WHERE n.parent_id IS NOT NULL
                 )
                 SELECT 1 FROM ancestors WHERE id = ?2 LIMIT 1",
            )
            .bind(parent_id)
            .bind(&source.id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(database_error)?;
            if nested.is_some() {
                return Err(AppError::BadRequest("不能复制到自身或子目录".to_string()));
            }
        }

        let subtree: Vec<(String, i64)> = sqlx::query_as(
            "WITH RECURSIVE subtree(id, depth) AS (
                SELECT id, 0 FROM nodes
                WHERE id = ?1 AND owner_id = ?2 AND space = ?3 AND in_trash = 0
                UNION ALL
                SELECT n.id, s.depth + 1 FROM nodes n
                JOIN subtree s ON n.parent_id = s.id
                WHERE n.owner_id = ?2 AND n.space = ?3 AND n.in_trash = 0
             )
             SELECT id, depth FROM subtree ORDER BY depth, id",
        )
        .bind(&source.id)
        .bind(owner_id)
        .bind(space.as_str())
        .fetch_all(&mut *tx)
        .await
        .map_err(database_error)?;

        let mut ids = std::collections::HashMap::new();
        let mut new_root = None;
        for (depth, (original_id, _)) in subtree.iter().enumerate() {
            let original = node_in_tx(&mut tx, owner_id, original_id, false)
                .await?
                .ok_or_else(|| AppError::NotFound("节点不存在".to_string()))?;
            let id = uuid::Uuid::now_v7().to_string();
            ids.insert(original.id.clone(), id.clone());
            let copied_parent = if depth == 0 {
                parent_id.map(ToOwned::to_owned)
            } else {
                original
                    .parent_id
                    .as_deref()
                    .and_then(|parent| ids.get(parent))
                    .cloned()
            };
            let name = if depth == 0 {
                next_copy_name(
                    &mut tx,
                    owner_id,
                    space,
                    parent_id,
                    &original.name,
                    original.kind == NodeKind::File,
                )
                .await?
            } else {
                original.name.clone()
            };
            let seq = next_seq(&mut tx, owner_id, now).await?;
            let version_id = if original.kind == NodeKind::File {
                let current_version = original
                    .current_version_id
                    .as_deref()
                    .ok_or_else(|| AppError::Internal("文件缺少当前版本，无法复制".to_string()))?;
                let blob_id: String = sqlx::query_scalar(
                    "SELECT blob_id FROM node_versions WHERE id = ? AND node_id = ?",
                )
                .bind(current_version)
                .bind(original_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(database_error)?
                .ok_or_else(|| AppError::Internal("文件当前版本不存在，无法复制".to_string()))?;
                let version_id = uuid::Uuid::now_v7().to_string();
                sqlx::query("UPDATE blobs SET ref_count = ref_count + 1 WHERE id = ?")
                    .bind(&blob_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(database_error)?;
                Some((version_id, blob_id))
            } else {
                None
            };
            let node = Node {
                id: id.clone(),
                owner_id: owner_id.to_string(),
                parent_id: copied_parent,
                space,
                name,
                kind: original.kind,
                size_bytes: original.size_bytes,
                mime_type: original.mime_type,
                current_version_id: version_id.as_ref().map(|(id, _)| id.clone()),
                version: 1,
                change_seq: seq,
                in_trash: false,
                created_at: now,
                updated_at: now,
            };
            insert_node(&mut tx, &node, &name_key(&node.name)).await?;
            if let Some((version_id, blob_id)) = version_id {
                let file_id: Option<String> =
                    sqlx::query_scalar("SELECT file_id FROM nodes WHERE id = ?")
                        .bind(original_id)
                        .fetch_one(&mut *tx)
                        .await
                        .map_err(database_error)?;
                let file_id = file_id
                    .ok_or_else(|| AppError::Internal("文件缺少内容引用，无法复制".to_string()))?;
                sqlx::query("UPDATE nodes SET file_id = ? WHERE id = ?")
                    .bind(&file_id)
                    .bind(&id)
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
                .bind(&id)
                .bind(&blob_id)
                .bind(node.size_bytes)
                .bind(&node.mime_type)
                .bind(now)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
            }
            record_change(
                &mut tx,
                owner_id,
                seq,
                node_entity_type(space),
                &id,
                "create",
                1,
                Some(&node),
                now,
            )
            .await?;
            if depth == 0 {
                new_root = Some(id);
            }
        }
        let root_id = new_root.ok_or_else(|| AppError::NotFound("节点不存在".to_string()))?;
        let result = node_in_tx(&mut tx, owner_id, &root_id, false)
            .await?
            .ok_or_else(|| AppError::Internal("复制后的节点不存在".to_string()))?;
        tx.commit().await.map_err(database_error)?;
        Ok(result)
    }

    pub(crate) async fn trash_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_ids: &[String],
        now: DateTime<Utc>,
    ) -> Result<Vec<Node>, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let roots = trash_in_tx(&mut tx, owner_id, space, node_ids, now).await?;
        tx.commit().await.map_err(database_error)?;
        Ok(roots)
    }

    pub(crate) async fn list_trash(
        &self,
        owner_id: &str,
        space: NodeSpace,
    ) -> Result<Vec<Node>, AppError> {
        let rows = sqlx::query(
            "SELECT * FROM nodes
             WHERE owner_id = ? AND space = ? AND in_trash = 1 AND trash_root_id = id
             ORDER BY trashed_at DESC, id",
        )
        .bind(owner_id)
        .bind(space.as_str())
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        rows.iter()
            .map(row_to_node)
            .collect::<Result<_, _>>()
            .map_err(database_error)
    }

    pub(crate) async fn restore_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_ids: &[String],
        now: DateTime<Utc>,
    ) -> Result<Vec<Node>, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let mut restored = Vec::new();
        for root_id in node_ids {
            let root = node_in_tx(&mut tx, owner_id, root_id, true).await?;
            if !root
                .as_ref()
                .is_some_and(|node| node.in_trash && node.space == space)
            {
                continue;
            }
            let is_root: Option<i64> = sqlx::query_scalar(
                "SELECT 1 FROM nodes
                 WHERE id = ? AND owner_id = ? AND space = ? AND in_trash = 1 AND trash_root_id = id",
            )
            .bind(root_id)
            .bind(owner_id)
            .bind(space.as_str())
            .fetch_optional(&mut *tx)
            .await
            .map_err(database_error)?;
            if is_root.is_none() {
                continue;
            }
            let ids: Vec<String> = sqlx::query_scalar(
                "SELECT id FROM nodes
                 WHERE owner_id = ? AND space = ? AND in_trash = 1 AND trash_root_id = ?",
            )
            .bind(owner_id)
            .bind(space.as_str())
            .bind(root_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(database_error)?;
            for id in ids {
                let seq = next_seq(&mut tx, owner_id, now).await?;
                sqlx::query(
                    "UPDATE nodes
                     SET in_trash = 0, trashed_at = NULL, trash_root_id = NULL,
                         version = version + 1, change_seq = ?, updated_at = ?
                     WHERE id = ? AND owner_id = ?",
                )
                .bind(seq)
                .bind(now)
                .bind(&id)
                .bind(owner_id)
                .execute(&mut *tx)
                .await
                .map_err(|error| map_write_error(error, "原位置已存在同名项目"))?;
                let node = node_in_tx(&mut tx, owner_id, &id, false)
                    .await?
                    .ok_or_else(|| AppError::NotFound("节点不存在".to_string()))?;
                record_change(
                    &mut tx,
                    owner_id,
                    seq,
                    node_entity_type(node.space),
                    &id,
                    "update",
                    node.version,
                    Some(&node),
                    now,
                )
                .await?;
            }
            if let Some(node) = node_in_tx(&mut tx, owner_id, root_id, false).await? {
                restored.push(node);
            }
        }
        tx.commit().await.map_err(database_error)?;
        Ok(restored)
    }

    pub(crate) async fn purge_nodes(
        &self,
        owner_id: &str,
        space: NodeSpace,
        node_ids: &[String],
        now: DateTime<Utc>,
    ) -> Result<Vec<String>, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        let mut removed = Vec::new();
        for root_id in node_ids {
            let is_root: Option<i64> = sqlx::query_scalar(
                "SELECT 1 FROM nodes
                 WHERE id = ? AND owner_id = ? AND space = ? AND in_trash = 1 AND trash_root_id = id",
            )
            .bind(root_id)
            .bind(owner_id)
            .bind(space.as_str())
            .fetch_optional(&mut *tx)
            .await
            .map_err(database_error)?;
            if is_root.is_none() {
                continue;
            }
            let ids: Vec<String> = sqlx::query_scalar(
                "WITH RECURSIVE subtree(id) AS (
                    SELECT id FROM nodes WHERE id = ?1 AND owner_id = ?2 AND space = ?3
                    UNION ALL
                    SELECT n.id FROM nodes n JOIN subtree s ON n.parent_id = s.id WHERE n.space = ?3
                 )
                 SELECT id FROM subtree ORDER BY id",
            )
            .bind(root_id)
            .bind(owner_id)
            .bind(space.as_str())
            .fetch_all(&mut *tx)
            .await
            .map_err(database_error)?;
            for id in &ids {
                let node = node_in_tx(&mut tx, owner_id, id, true)
                    .await?
                    .ok_or_else(|| AppError::NotFound("节点不存在".to_string()))?;
                let blob_ids: Vec<String> =
                    sqlx::query_scalar("SELECT blob_id FROM node_versions WHERE node_id = ?")
                        .bind(id)
                        .fetch_all(&mut *tx)
                        .await
                        .map_err(database_error)?;
                for blob_id in blob_ids {
                    sqlx::query("UPDATE blobs SET ref_count = MAX(ref_count - 1, 0) WHERE id = ?")
                        .bind(blob_id)
                        .execute(&mut *tx)
                        .await
                        .map_err(database_error)?;
                }
                let seq = next_seq(&mut tx, owner_id, now).await?;
                record_change::<Node>(
                    &mut tx,
                    owner_id,
                    seq,
                    node_entity_type(space),
                    id,
                    "delete",
                    node.version + 1,
                    None,
                    now,
                )
                .await?;
            }
            removed.extend(ids.iter().cloned());
            for id in &ids {
                sqlx::query("DELETE FROM nodes WHERE id = ? AND owner_id = ?")
                    .bind(id)
                    .bind(owner_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(database_error)?;
            }
        }
        cleanup_orphan_files(&mut tx, owner_id, now).await?;
        recompute_used_bytes(&mut tx, owner_id).await?;
        tx.commit().await.map_err(database_error)?;
        Ok(removed)
    }

    pub(crate) async fn get_file_info(
        &self,
        owner_id: &str,
        node_id: &str,
        include_trash: bool,
    ) -> Result<Option<FileInfo>, AppError> {
        let row = sqlx::query(
            "SELECT n.id AS n_id, n.owner_id AS n_owner_id, n.parent_id AS n_parent_id,
                    n.space AS n_space,
                    n.name AS n_name, n.kind AS n_kind, n.size_bytes AS n_size_bytes,
                    n.mime_type AS n_mime_type, n.current_version_id AS n_current_version_id,
                    n.version AS n_version, n.change_seq AS n_change_seq,
                    n.in_trash AS n_in_trash, n.created_at AS n_created_at,
                    n.updated_at AS n_updated_at,
                    b.id AS b_id, b.storage_id AS b_storage_id, b.storage_key AS b_storage_key,
                    b.size_bytes AS b_size_bytes,
                    b.checksum_sha256 AS b_checksum_sha256, b.ref_count AS b_ref_count,
                    b.state AS b_state
             FROM nodes n
             JOIN node_versions v ON v.id = n.current_version_id
             JOIN blobs b ON b.id = v.blob_id
             WHERE n.id = ? AND n.owner_id = ? AND n.kind = 'file'
               AND (? = 1 OR n.in_trash = 0)",
        )
        .bind(node_id)
        .bind(owner_id)
        .bind(i64::from(include_trash))
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let node = Node {
            id: row.get("n_id"),
            owner_id: row.get("n_owner_id"),
            parent_id: row.get("n_parent_id"),
            space: NodeSpace::parse(row.get("n_space")).unwrap_or_default(),
            name: row.get("n_name"),
            kind: NodeKind::parse(row.get("n_kind"))
                .ok_or_else(|| AppError::Internal("节点类型损坏".to_string()))?,
            size_bytes: row.get("n_size_bytes"),
            mime_type: row.get("n_mime_type"),
            current_version_id: row.get("n_current_version_id"),
            version: row.get("n_version"),
            change_seq: row.get("n_change_seq"),
            in_trash: row.get::<i64, _>("n_in_trash") != 0,
            created_at: row.get("n_created_at"),
            updated_at: row.get("n_updated_at"),
        };
        let blob = Blob {
            id: row.get("b_id"),
            storage_id: row.get("b_storage_id"),
            storage_key: row.get("b_storage_key"),
            size_bytes: row.get("b_size_bytes"),
            checksum_sha256: row.get("b_checksum_sha256"),
            ref_count: row.get("b_ref_count"),
            state: row.get("b_state"),
        };
        Ok(Some(FileInfo { node, blob }))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn create_document_file(
        &self,
        owner_id: &str,
        node_id: &str,
        parent_id: Option<&str>,
        name: &str,
        mime_type: &str,
        blob: &NewBlob,
        now: DateTime<Utc>,
    ) -> Result<Node, AppError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        validate_parent(&mut tx, owner_id, parent_id, NodeSpace::Default).await?;
        let updated = sqlx::query(
            "UPDATE users SET used_bytes = used_bytes + ?
             WHERE id = ? AND used_bytes + reserved_bytes + ? <= quota_bytes",
        )
        .bind(blob.size_bytes)
        .bind(owner_id)
        .bind(blob.size_bytes)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?
        .rows_affected();
        if updated == 0 {
            return Err(AppError::QuotaExceeded("存储配额不足".to_string()));
        }
        let seq = next_seq(&mut tx, owner_id, now).await?;
        let version_id = uuid::Uuid::now_v7().to_string();
        insert_blob(&mut tx, owner_id, NodeSpace::Default, blob, now).await?;
        let (file_id, _) = ensure_file_for_blob(
            &mut tx,
            owner_id,
            NodeSpace::Default,
            &blob.id,
            blob.size_bytes,
            mime_type,
            &clean_name(name),
            now,
        )
        .await?;
        let node = Node {
            id: node_id.to_string(),
            owner_id: owner_id.to_string(),
            parent_id: parent_id.map(ToOwned::to_owned),
            space: NodeSpace::Default,
            name: clean_name(name),
            kind: NodeKind::File,
            size_bytes: blob.size_bytes,
            mime_type: mime_type.to_string(),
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
            .bind(node_id)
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
        .bind(node_id)
        .bind(&blob.id)
        .bind(blob.size_bytes)
        .bind(mime_type)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        record_change(
            &mut tx,
            owner_id,
            seq,
            node_entity_type(node.space),
            node_id,
            "create",
            node.version,
            Some(&node),
            now,
        )
        .await?;
        tx.commit().await.map_err(database_error)?;
        Ok(node)
    }

    pub(crate) async fn replace_file_version(
        &self,
        owner_id: &str,
        node_id: &str,
        expected_version: i64,
        mime_type: &str,
        blob: &NewBlob,
        now: DateTime<Utc>,
    ) -> Result<Node, AppError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(database_error)?;
        let current = node_in_tx(&mut tx, owner_id, node_id, false)
            .await?
            .ok_or_else(|| AppError::NotFound("文件不存在".to_string()))?;
        if current.kind != NodeKind::File {
            return Err(AppError::BadRequest("只有文件可以写入版本".to_string()));
        }
        if current.version != expected_version {
            return Err(AppError::PreconditionFailed(
                "文档已被其他客户端修改".into(),
            ));
        }
        let delta = blob.size_bytes - current.size_bytes;
        let updated = sqlx::query(
            "UPDATE users SET used_bytes = used_bytes + ?
             WHERE id = ? AND used_bytes + ? >= 0
               AND used_bytes + reserved_bytes + ? <= quota_bytes",
        )
        .bind(delta)
        .bind(owner_id)
        .bind(delta)
        .bind(delta)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?
        .rows_affected();
        if updated == 0 {
            return Err(AppError::QuotaExceeded("存储配额不足".to_string()));
        }
        let seq = next_seq(&mut tx, owner_id, now).await?;
        let version_id = uuid::Uuid::now_v7().to_string();
        insert_blob(&mut tx, owner_id, current.space, blob, now).await?;
        let (file_id, _) = ensure_file_for_blob(
            &mut tx,
            owner_id,
            current.space,
            &blob.id,
            blob.size_bytes,
            mime_type,
            &current.name,
            now,
        )
        .await?;
        sqlx::query(
            "INSERT INTO node_versions(
                 id, node_id, version, blob_id, size_bytes, mime_type, created_at
                 )
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&version_id)
        .bind(node_id)
        .bind(current.version + 1)
        .bind(&blob.id)
        .bind(blob.size_bytes)
        .bind(mime_type)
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
        .bind(mime_type)
        .bind(seq)
        .bind(now)
        .bind(node_id)
        .bind(owner_id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
        prune_node_history(&mut tx, owner_id, node_id, now).await?;
        cleanup_orphan_files(&mut tx, owner_id, now).await?;
        recompute_used_bytes(&mut tx, owner_id).await?;
        let node = node_in_tx(&mut tx, owner_id, node_id, false)
            .await?
            .ok_or_else(|| AppError::NotFound("文件不存在".to_string()))?;
        record_change(
            &mut tx,
            owner_id,
            seq,
            node_entity_type(node.space),
            node_id,
            "update",
            node.version,
            Some(&node),
            now,
        )
        .await?;
        tx.commit().await.map_err(database_error)?;
        Ok(node)
    }
}

async fn next_copy_name(
    tx: &mut Transaction<'_, Sqlite>,
    owner_id: &str,
    space: NodeSpace,
    parent_id: Option<&str>,
    original_name: &str,
    is_file: bool,
) -> Result<String, AppError> {
    for copy_number in 1..=10_000 {
        let candidate = copy_candidate(original_name, copy_number, is_file);
        let exists: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM nodes
             WHERE owner_id = ? AND space = ? AND parent_id IS ? AND name_key = ?
               AND in_trash = 0 LIMIT 1",
        )
        .bind(owner_id)
        .bind(space.as_str())
        .bind(parent_id)
        .bind(name_key(&candidate))
        .fetch_optional(&mut **tx)
        .await
        .map_err(database_error)?;
        if exists.is_none() {
            return Ok(candidate);
        }
    }
    Err(AppError::Conflict("无法生成可用的副本名称".to_string()))
}

fn copy_candidate(original_name: &str, copy_number: usize, is_file: bool) -> String {
    let (stem, extension) = if is_file {
        original_name
            .rsplit_once('.')
            .filter(|(stem, extension)| !stem.is_empty() && !extension.is_empty())
            .map_or((original_name, None), |(stem, extension)| {
                (stem, Some(extension))
            })
    } else {
        (original_name, None)
    };
    let marker = format!(" (copy {copy_number})");
    let extension_text = extension.map_or(String::new(), |value| format!(".{value}"));
    let available =
        255usize.saturating_sub(marker.chars().count() + extension_text.chars().count());
    let trimmed_stem: String = stem.chars().take(available).collect();
    format!("{trimmed_stem}{marker}{extension_text}")
}
