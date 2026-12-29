use super::*;

impl DriveService {
    pub async fn list_collections(&self, owner_id: &str) -> Result<Vec<Collection>, AppError> {
        self.store.list_collections(owner_id).await
    }

    pub async fn create_collection(
        &self,
        owner_id: &str,
        input: CollectionInput,
    ) -> Result<Collection, AppError> {
        let name = clean_collection_name(&input.name)?;
        let description = input
            .description
            .trim()
            .chars()
            .take(500)
            .collect::<String>();
        self.store
            .create_collection(owner_id, &new_id(), &name, &description, self.clock.now())
            .await
    }

    pub async fn update_collection(
        &self,
        owner_id: &str,
        collection_id: &str,
        input: CollectionUpdateInput,
    ) -> Result<Collection, AppError> {
        let name = input
            .name
            .map(|value| clean_collection_name(&value))
            .transpose()?;
        let description = input
            .description
            .map(|value| value.trim().chars().take(500).collect::<String>());
        let cover = if input.clear_cover {
            Some(None)
        } else {
            input.cover_asset_id.map(|value| {
                let trimmed = value.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_string())
            })
        };
        self.store
            .update_collection(
                owner_id,
                collection_id,
                name.as_deref(),
                description.as_deref(),
                cover.as_ref().map(|value| value.as_deref()),
                self.clock.now(),
            )
            .await
    }

    pub async fn delete_collection(
        &self,
        owner_id: &str,
        collection_id: &str,
    ) -> Result<(), AppError> {
        self.store
            .delete_collection(owner_id, collection_id, self.clock.now())
            .await
    }

    pub async fn asset_references(
        &self,
        owner: &str,
        asset: &str,
    ) -> Result<crate::AssetReferences, AppError> {
        self.store.asset_references(owner, asset).await
    }

    pub async fn trash_asset(
        &self,
        owner: &str,
        input: &crate::AssetTrash,
    ) -> Result<Vec<Node>, AppError> {
        self.store.trash_asset(owner, input, self.clock.now()).await
    }

    pub async fn collection_asset(
        &self,
        owner: &str,
        collection: &str,
        asset: &str,
        add: bool,
    ) -> Result<(), AppError> {
        self.store
            .collection_asset(owner, collection, asset, add, self.clock.now())
            .await
    }

    pub async fn add_collection_item(
        &self,
        owner_id: &str,
        collection_id: &str,
        node_id: &str,
    ) -> Result<(), AppError> {
        self.store
            .add_collection_item(owner_id, collection_id, node_id, self.clock.now())
            .await
    }

    pub async fn remove_collection_item(
        &self,
        owner_id: &str,
        collection_id: &str,
        node_id: &str,
    ) -> Result<(), AppError> {
        self.store
            .remove_collection_item(owner_id, collection_id, node_id, self.clock.now())
            .await
    }

    pub async fn list_collection_items(
        &self,
        owner_id: &str,
        collection_id: &str,
    ) -> Result<Vec<MediaAsset>, AppError> {
        self.store
            .list_collection_items(owner_id, collection_id)
            .await
    }
}
