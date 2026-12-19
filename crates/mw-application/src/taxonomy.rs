//! Tag / Taxonomy use cases (Stage 1, item 6).
//!
//! Thin service layer over the persistence ports — same discipline as
//! `projects.rs`: the service owns transactions-boundary semantics and
//! error mapping, the repositories own SQL. The repository traits already
//! enforce the domain rules (normalized-name uniqueness, sibling
//! uniqueness, cycle detection, delete guards), so the services here are
//! deliberately thin pass-throughs with no extra policy.

use mw_common::{Id, Result};
use mw_database::taxonomy_repo::{CategoryRepository, TagRepository};
use mw_domain::{Asset, Category, Tag};

/// Free-form tags: create / rename / delete / link / query.
#[derive(Clone)]
pub struct TagService {
    tags: std::sync::Arc<dyn TagRepository>,
}

impl TagService {
    pub fn new(tags: std::sync::Arc<dyn TagRepository>) -> Self {
        Self { tags }
    }

    /// CreateTag. Duplicate normalized name → DataConflict (repo-enforced).
    pub fn create_tag(&self, name: &str) -> Result<Tag> {
        self.tags.create(name)
    }

    /// RenameTag. Re-keys; conflict with another tag → DataConflict.
    pub fn rename_tag(&self, id: Id, name: &str) -> Result<Tag> {
        self.tags.rename(id, name)
    }

    /// DeleteTag. Links CASCADE; assets untouched.
    pub fn delete_tag(&self, id: Id) -> Result<()> {
        self.tags.delete(id)
    }

    pub fn get_tag(&self, id: Id) -> Result<Tag> {
        self.tags.get(id)
    }

    pub fn list_tags(&self) -> Result<Vec<Tag>> {
        self.tags.list_all()
    }

    /// TagsOfAsset. Default: soft-deleted assets report no tags.
    pub fn list_tags_of_asset(&self, asset_id: Id) -> Result<Vec<Tag>> {
        self.tags.list_tags_of_asset(asset_id)
    }

    /// AssetsByTag. Default excludes soft-deleted assets.
    pub fn list_assets_by_tag(&self, tag_id: Id) -> Result<Vec<Asset>> {
        self.tags.list_assets_by_tag(tag_id)
    }

    /// Historical variant: includes soft-deleted assets.
    pub fn list_assets_by_tag_including_deleted(&self, tag_id: Id) -> Result<Vec<Asset>> {
        self.tags.list_assets_by_tag_including_deleted(tag_id)
    }

    /// TagAsset (idempotent).
    pub fn tag_asset(&self, asset_id: Id, tag_id: Id) -> Result<()> {
        self.tags.tag_asset(asset_id, tag_id)
    }

    /// UntagAsset (idempotent).
    pub fn untag_asset(&self, asset_id: Id, tag_id: Id) -> Result<()> {
        self.tags.untag_asset(asset_id, tag_id)
    }
}

/// Hierarchical categories: create / rename / move / delete / link / query.
#[derive(Clone)]
pub struct CategoryService {
    categories: std::sync::Arc<dyn CategoryRepository>,
}

impl CategoryService {
    pub fn new(categories: std::sync::Arc<dyn CategoryRepository>) -> Self {
        Self { categories }
    }

    /// CreateCategory (root). Sibling conflict → DataConflict.
    pub fn create_root_category(&self, name: &str, sort_order: i32) -> Result<Category> {
        self.categories.create_root(name, sort_order)
    }

    /// CreateCategory (child). Sibling conflict → DataConflict.
    pub fn create_child_category(
        &self,
        parent_id: Id,
        name: &str,
        sort_order: i32,
    ) -> Result<Category> {
        self.categories.create_child(parent_id, name, sort_order)
    }

    /// RenameCategory. Re-keys; sibling conflict → DataConflict.
    pub fn rename_category(&self, id: Id, name: &str) -> Result<Category> {
        self.categories.rename(id, name)
    }

    /// MoveCategory. Full descendant cycle check + sibling uniqueness,
    /// one transaction (repo-enforced). `None` moves to root.
    pub fn move_category(&self, id: Id, new_parent: Option<Id>) -> Result<Category> {
        self.categories.move_category(id, new_parent)
    }

    /// DeleteCategory. Refused while children or asset links exist.
    pub fn delete_category(&self, id: Id) -> Result<()> {
        self.categories.delete(id)
    }

    /// ReorderCategory: sort_order only, parent untouched (repo-enforced).
    pub fn reorder_category(&self, id: Id, new_sort_order: i32) -> Result<Category> {
        self.categories.reorder(id, new_sort_order)
    }

    pub fn get_category(&self, id: Id) -> Result<Category> {
        self.categories.get(id)
    }

    pub fn list_categories(&self) -> Result<Vec<Category>> {
        self.categories.list_all()
    }

    /// CategoriesOfAsset. Default: soft-deleted assets report none.
    pub fn list_categories_of_asset(&self, asset_id: Id) -> Result<Vec<Category>> {
        self.categories.list_categories_of_asset(asset_id)
    }

    /// Historical variant: includes soft-deleted assets.
    pub fn list_categories_of_asset_including_deleted(
        &self,
        asset_id: Id,
    ) -> Result<Vec<Category>> {
        self.categories
            .list_categories_of_asset_including_deleted(asset_id)
    }

    /// AssetsByCategory (direct links). Default excludes soft-deleted.
    pub fn list_assets_by_category(&self, category_id: Id) -> Result<Vec<Asset>> {
        self.categories.list_assets_by_category(category_id)
    }

    /// Historical variant: includes soft-deleted assets.
    pub fn list_assets_by_category_including_deleted(&self, category_id: Id) -> Result<Vec<Asset>> {
        self.categories
            .list_assets_by_category_including_deleted(category_id)
    }

    /// CategoryAsset (idempotent).
    pub fn category_asset(&self, category_id: Id, asset_id: Id) -> Result<()> {
        self.categories.category_asset(category_id, asset_id)
    }

    /// UncategoryAsset (idempotent).
    pub fn uncategory_asset(&self, category_id: Id, asset_id: Id) -> Result<()> {
        self.categories.uncategory_asset(category_id, asset_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mw_common::Error;
    use mw_database::blob_repo::BlobRepository;
    use mw_database::repository::AssetRepository;
    use mw_database::{
        SqliteAssetRepository, SqliteBlobRepository, SqliteCategoryRepository, SqliteDatabase,
        SqliteTagRepository,
    };
    use mw_domain::{Asset, Blob, NewAsset, StorageLocation};

    struct Harness {
        tags: TagService,
        categories: CategoryService,
        assets: std::sync::Arc<SqliteAssetRepository>,
        db: std::sync::Arc<SqliteDatabase>,
    }

    impl Harness {
        fn new() -> Self {
            let db = std::sync::Arc::new(SqliteDatabase::open_in_memory().unwrap());
            Harness {
                tags: TagService::new(std::sync::Arc::new(SqliteTagRepository::new(
                    std::sync::Arc::clone(&db),
                ))),
                categories: CategoryService::new(std::sync::Arc::new(
                    SqliteCategoryRepository::new(std::sync::Arc::clone(&db)),
                )),
                assets: std::sync::Arc::new(SqliteAssetRepository::new(std::sync::Arc::clone(&db))),
                db,
            }
        }

        fn make_asset(&self, name: &str) -> Id {
            let blobs = SqliteBlobRepository::new(std::sync::Arc::clone(&self.db));
            let asset = Asset::new(NewAsset {
                name: name.into(),
                mime_type: "image/jpeg".into(),
                current_blob_id: Id::new(),
            })
            .unwrap();
            let loc_id = blobs
                .upsert_storage_location(&StorageLocation::managed(format!("/store/{}", Id::new())))
                .unwrap();
            blobs
                .insert_blob(
                    &Blob {
                        id: asset.current_blob_id,
                        size_bytes: 1,
                        mime_type: None,
                        content_hash: None,
                    },
                    loc_id,
                )
                .unwrap();
            self.assets.insert(&asset).unwrap();
            asset.id
        }
    }

    /// S01: full tag lifecycle through the service.
    #[test]
    fn s01_tag_lifecycle() {
        let h = Harness::new();
        let asset_id = h.make_asset("a.jpg");
        let t = h.tags.create_tag("风格:极简").unwrap();
        h.tags.tag_asset(asset_id, t.id).unwrap();
        assert_eq!(h.tags.list_tags_of_asset(asset_id).unwrap().len(), 1);
        let renamed = h.tags.rename_tag(t.id, "极简").unwrap();
        assert_eq!(renamed.name, "极简");
        h.tags.delete_tag(t.id).unwrap();
        assert!(h.tags.list_tags_of_asset(asset_id).unwrap().is_empty());
        assert!(matches!(
            h.tags.get_tag(t.id).unwrap_err(),
            Error::NotFound { .. }
        ));
    }

    /// S02: duplicate tag (case-insensitive) refused at service level.
    #[test]
    fn s02_duplicate_tag_refused() {
        let h = Harness::new();
        h.tags.create_tag("Work").unwrap();
        let err = h.tags.create_tag("work").unwrap_err();
        assert!(matches!(err, Error::DataConflict { .. }));
    }

    /// S03: full category lifecycle incl. move and delete guards.
    #[test]
    fn s03_category_lifecycle() {
        let h = Harness::new();
        let asset_id = h.make_asset("a.jpg");
        let root = h.categories.create_root_category("摄影", 0).unwrap();
        let child = h
            .categories
            .create_child_category(root.id, "人像", 0)
            .unwrap();

        // Cycle: move root under its own child.
        let err = h
            .categories
            .move_category(root.id, Some(child.id))
            .unwrap_err();
        assert!(matches!(err, Error::DataConflict { .. }));

        // Delete guard: child exists.
        let err = h.categories.delete_category(root.id).unwrap_err();
        assert!(matches!(err, Error::DataConflict { .. }));

        // Link, then delete guard by assets.
        h.categories.category_asset(child.id, asset_id).unwrap();
        let err = h.categories.delete_category(child.id).unwrap_err();
        assert!(matches!(err, Error::DataConflict { .. }));

        // Unlink, then delete succeeds.
        h.categories.uncategory_asset(child.id, asset_id).unwrap();
        h.categories.delete_category(child.id).unwrap();
        h.categories.delete_category(root.id).unwrap();
    }

    /// S05: sibling tie sort_order — display order falls back to name ASC
    /// (the documented list_all semantics; GPT phase-6 watch point).
    #[test]
    fn s05_sibling_tie_order_by_name() {
        let h = Harness::new();
        let r = h.categories.create_root_category("R", 0).unwrap();
        h.categories.create_child_category(r.id, "zed", 3).unwrap();
        h.categories
            .create_child_category(r.id, "alpha", 3)
            .unwrap();
        let kids: Vec<Category> = h
            .categories
            .list_categories()
            .unwrap()
            .into_iter()
            .filter(|c| c.parent_id == Some(r.id))
            .collect();
        assert_eq!(kids.len(), 2);
        assert_eq!(kids[0].name, "alpha"); // tie on sort_order → name ASC
        assert_eq!(kids[1].name, "zed");
    }

    /// S06: tag and category dimensions on the same asset are independent
    /// through the service layer (cross-feature regression).
    #[test]
    fn s06_tag_category_same_asset_independent() {
        let h = Harness::new();
        let asset_id = h.make_asset("dual.jpg");
        let t = h.tags.create_tag("dual").unwrap();
        let c = h.categories.create_root_category("Dual", 0).unwrap();
        h.tags.tag_asset(asset_id, t.id).unwrap();
        h.categories.category_asset(c.id, asset_id).unwrap();

        assert_eq!(h.tags.list_tags_of_asset(asset_id).unwrap().len(), 1);
        assert_eq!(
            h.categories
                .list_categories_of_asset(asset_id)
                .unwrap()
                .len(),
            1
        );

        // Untag only — category link untouched.
        h.tags.untag_asset(asset_id, t.id).unwrap();
        assert!(h.tags.list_tags_of_asset(asset_id).unwrap().is_empty());
        assert_eq!(
            h.categories
                .list_categories_of_asset(asset_id)
                .unwrap()
                .len(),
            1
        );
    }

    /// S04: soft-deleted asset — tags/categories hidden by default,
    /// visible historically, links kept (decision B).
    #[test]
    fn s04_soft_deleted_asset_taxonomy_hidden() {
        let h = Harness::new();
        let asset_id = h.make_asset("kept.jpg");
        let t = h.tags.create_tag("keep").unwrap();
        let c = h.categories.create_root_category("Tree", 0).unwrap();
        h.tags.tag_asset(asset_id, t.id).unwrap();
        h.categories.category_asset(c.id, asset_id).unwrap();

        h.assets.soft_delete(asset_id).unwrap();

        assert!(h.tags.list_tags_of_asset(asset_id).unwrap().is_empty());
        assert!(
            h.categories
                .list_categories_of_asset(asset_id)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            h.tags
                .list_assets_by_tag_including_deleted(t.id)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            h.categories
                .list_assets_by_category_including_deleted(c.id)
                .unwrap()
                .len(),
            1
        );
    }
}
