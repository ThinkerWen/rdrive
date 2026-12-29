use super::*;

impl DriveService {
    pub async fn create_document(
        &self,
        owner_id: &str,
        input: DocumentInput,
    ) -> Result<Document, AppError> {
        self.ensure_document_size(&input.content)?;
        let (name, mime_type, language) = document_metadata(&input.name, input.language.as_deref());
        let blob = self
            .write_document_blob(input.content.as_bytes().to_vec())
            .await?;
        let node = self
            .store
            .create_document_file(
                owner_id,
                &new_id(),
                input.parent_id.as_deref(),
                &clean_name(&name),
                &mime_type,
                &blob,
                self.clock.now(),
            )
            .await;
        match node {
            Ok(node) => Ok(Document {
                node,
                language,
                content: input.content,
                etag: blob.checksum_sha256,
            }),
            Err(error) => {
                let target = BlobLocator::new(blob.storage_id.clone(), blob.storage_key.clone());
                let _ = self.blobs.delete(&target).await;
                Err(error)
            }
        }
    }

    pub async fn get_document(&self, owner_id: &str, node_id: &str) -> Result<Document, AppError> {
        let file = self
            .store
            .get_file_info(owner_id, node_id, false)
            .await?
            .ok_or_else(|| AppError::NotFound("文档不存在".to_string()))?;
        if file.node.space != NodeSpace::Default {
            return Err(AppError::NotFound("文档不存在".to_string()));
        }
        if !is_text_mime(&file.node.mime_type) {
            return Err(AppError::BadRequest("该文件不是文本文档".to_string()));
        }
        let mut reader = self
            .blobs
            .open(&file.blob.locator(), 0, file.blob.size_bytes as u64)
            .await?;
        let mut content = String::new();
        reader
            .read_to_string(&mut content)
            .await
            .map_err(|error| AppError::Internal(format!("读取文档失败: {error}")))?;
        let language = language_for(&file.node.name, &file.node.mime_type);
        Ok(Document {
            node: file.node,
            language,
            content,
            etag: file.blob.checksum_sha256,
        })
    }

    pub async fn save_document(
        &self,
        owner_id: &str,
        node_id: &str,
        content: &str,
        expected_etag: Option<&str>,
    ) -> Result<Document, AppError> {
        self.ensure_document_size(content)?;
        let current = self.get_document(owner_id, node_id).await?;
        if let Some(expected) = expected_etag
            && expected.trim_matches('"') != current.etag
        {
            return Err(AppError::PreconditionFailed(
                "文档已被其他客户端修改".to_string(),
            ));
        }
        let blob = self
            .write_document_blob(content.as_bytes().to_vec())
            .await?;
        let node = self
            .store
            .replace_file_version(
                owner_id,
                node_id,
                current.node.version,
                &current.node.mime_type,
                &blob,
                self.clock.now(),
            )
            .await;
        match node {
            Ok(node) => Ok(Document {
                language: language_for(&node.name, &node.mime_type),
                node,
                content: content.to_string(),
                etag: blob.checksum_sha256,
            }),
            Err(error) => {
                let target = BlobLocator::new(blob.storage_id.clone(), blob.storage_key.clone());
                let _ = self.blobs.delete(&target).await;
                Err(error)
            }
        }
    }

    pub(crate) async fn write_document_blob(&self, bytes: Vec<u8>) -> Result<NewBlob, AppError> {
        self.reload_storage_settings().await?;
        let id = new_id();
        let storage_key = format!("blobs/{id}");
        let storage_id = self.blobs.default_storage_id().to_string();
        let target = BlobLocator::new(storage_id.clone(), storage_key.clone());
        let stored = self.blobs.put_bytes(&target, Bytes::from(bytes)).await?;
        Ok(NewBlob {
            id,
            storage_id,
            storage_key,
            size_bytes: stored.size_bytes,
            checksum_sha256: stored.checksum_sha256,
        })
    }

    pub(crate) fn ensure_document_size(&self, content: &str) -> Result<(), AppError> {
        if content.len() as i64 > self.config.max_document_bytes {
            return Err(AppError::PayloadTooLarge("文档超过大小限制".to_string()));
        }
        Ok(())
    }
}
