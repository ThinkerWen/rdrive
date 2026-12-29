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
