//! Tag / Taxonomy domain types (Stage 1, item 6 of the acceptance loop).
//!
//! Two deliberately separate concepts (docs/database/taxonomy-model.md,
//! docs/audits/taxonomy-design.md):
//!
//!   * **Tag** — flat, free-form descriptive label. Globally unique after
//!     normalization. No hierarchy, no ordering.
//!   * **Category** — organized tree ("摄影 → 人像"). Single table, many
//!     roots (each root is one classification entry). Sibling names unique
//!     after normalization. Deletion is refused while children or asset
//!     links exist; moves must not create cycles.
//!
//! Normalization rules (review supplement, 2026-12-19):
//!   * The display name keeps the user's original casing (trimmed).
//!   * The key is generated HERE in the application layer — never via
//!     SQLite `LOWER()`: trim → NFC normalize → Unicode case folding.
//!   * Unicode case folding is not plain `to_lowercase()`: e.g. `ß` folds
//!     to `ss`, and certain scripts fold identically without lowercasing
//!     the same way. That is why `unicode-normalization` + explicit
//!     folding is used.
//!
//! Both link tables (`asset_tags`, `category_assets`) carry an `origin`
//! column defaulting to `'manual'`; the first version only ever writes
//! `manual` — the column is reserved for future AI provenance, with no
//! confidence field. A (asset, tag) pair exists at most once (composite
//! PK): human action wins, no source-merging machinery.

use mw_common::{Error, Id, Result};

/// Normalize a name into its uniqueness key.
///
/// Pipeline: trim → NFC → Unicode case folding. The result is what the
/// database compares for uniqueness; the display name is stored as-is
/// (trimmed only).
pub fn normalize_name_key(name: &str) -> String {
    use unicode_casefold::{Locale, UnicodeCaseFold, Variant};
    let trimmed = name.trim();
    // NFC first (canonical equivalence), then FULL Unicode case folding
    // (ß → ss, ﬁ → fi — things `to_lowercase()` gets wrong).
    let nfc: String = unicode_normalization::UnicodeNormalization::nfc(trimmed).collect();
    nfc.case_fold_with(Variant::Full, Locale::NonTurkic)
        .collect()
}

/// A free-form descriptive tag. Flat namespace, globally unique.
#[derive(Debug, Clone, PartialEq)]
pub struct Tag {
    pub id: Id,
    /// Display name — original casing, trimmed.
    pub name: String,
    /// Uniqueness key: trim → NFC → case fold. Owned by the app layer.
    pub name_key: String,
    pub created_at: mw_common::DateTime,
}

impl Tag {
    /// Build a tag from user input, computing the key. Empty/blank names
    /// are rejected.
    pub fn new(name: &str) -> Result<Self> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(Error::InvalidParam {
                message: "tag name must not be empty".into(),
            });
        }
        let name_key = normalize_name_key(trimmed);
        if name_key.is_empty() {
            return Err(Error::InvalidParam {
                message: "tag name must not be empty".into(),
            });
        }
        Ok(Self {
            id: Id::new(),
            name: trimmed.into(),
            name_key,
            created_at: mw_common::DateTime::now(),
        })
    }

    /// Re-key after a rename (same rules as construction).
    pub fn with_name(mut self, name: &str) -> Result<Self> {
        let rebuilt = Tag::new(name)?;
        self.name = rebuilt.name;
        self.name_key = rebuilt.name_key;
        Ok(self)
    }
}

/// A hierarchical classification node. One table, many roots.
#[derive(Debug, Clone, PartialEq)]
pub struct Category {
    pub id: Id,
    /// Display name — original casing, trimmed.
    pub name: String,
    /// Uniqueness key for sibling comparison (same rules as Tag).
    pub name_key: String,
    /// Parent node; `None` = root.
    pub parent_id: Option<Id>,
    /// Display order among siblings.
    pub sort_order: i32,
    pub created_at: mw_common::DateTime,
    pub updated_at: mw_common::DateTime,
}

impl Category {
    /// Build a root category from user input.
    pub fn new_root(name: &str, sort_order: i32) -> Result<Self> {
        Self::build(name, None, sort_order)
    }

    /// Build a child category under `parent_id`.
    pub fn new_child(name: &str, parent_id: Id, sort_order: i32) -> Result<Self> {
        Self::build(name, Some(parent_id), sort_order)
    }

    fn build(name: &str, parent_id: Option<Id>, sort_order: i32) -> Result<Self> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(Error::InvalidParam {
                message: "category name must not be empty".into(),
            });
        }
        let name_key = normalize_name_key(trimmed);
        if name_key.is_empty() {
            return Err(Error::InvalidParam {
                message: "category name must not be empty".into(),
            });
        }
        let now = mw_common::DateTime::now();
        Ok(Self {
            id: Id::new(),
            name: trimmed.into(),
            name_key,
            parent_id,
            sort_order,
            created_at: now,
            updated_at: now,
        })
    }

    /// Re-key after a rename, refresh `updated_at`.
    pub fn with_name(mut self, name: &str) -> Result<Self> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(Error::InvalidParam {
                message: "category name must not be empty".into(),
            });
        }
        let name_key = normalize_name_key(trimmed);
        if name_key.is_empty() {
            return Err(Error::InvalidParam {
                message: "category name must not be empty".into(),
            });
        }
        self.name = trimmed.into();
        self.name_key = name_key;
        self.updated_at = mw_common::DateTime::now();
        Ok(self)
    }

    /// Re-parent, refresh `updated_at`. Cycle checking is the repository's
    /// job (it needs the whole tree); this only records the intent.
    pub fn with_parent(mut self, parent_id: Option<Id>) -> Self {
        self.parent_id = parent_id;
        self.updated_at = mw_common::DateTime::now();
        self
    }
}

/// Where a link row came from. First version: only `manual`.
/// Reserved values for the future: `ai`, `system`. Kept as plain &'static
/// str constants so the DB column stays a simple TEXT with a DEFAULT.
pub mod origin {
    pub const MANUAL: &str = "manual";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_new_trims_and_keys() {
        let t = Tag::new("  Minimalist  ").unwrap();
        assert_eq!(t.name, "Minimalist");
        assert_eq!(t.name_key, "minimalist");
    }

    #[test]
    fn tag_empty_name_rejected() {
        assert!(matches!(Tag::new("   "), Err(Error::InvalidParam { .. })));
    }

    #[test]
    fn case_fold_merges_keys() {
        let a = Tag::new("Work").unwrap();
        let b = Tag::new("work").unwrap();
        assert_eq!(a.name_key, b.name_key);
        // Display names keep original casing.
        assert_eq!(a.name, "Work");
        assert_eq!(b.name, "work");
    }

    #[test]
    fn case_folding_is_not_plain_lowercase() {
        // ß folds to "ss" under Unicode case folding; plain to_lowercase
        // would keep "ß". This is exactly why the app-layer folding exists.
        let t = Tag::new("Straße").unwrap();
        assert_eq!(t.name_key, "strasse");
    }

    #[test]
    fn nfc_normalization_applied() {
        // "café" as e + combining acute (NFD) vs precomposed é (NFC)
        // must produce the same key.
        let nfd = Tag::new("cafe\u{0301}").unwrap();
        let nfc = Tag::new("caf\u{00E9}").unwrap();
        assert_eq!(nfd.name_key, nfc.name_key);
    }

    #[test]
    fn tag_rename_rekeys() {
        let mut t = Tag::new("old").unwrap();
        t = t.with_name("NEW").unwrap();
        assert_eq!(t.name, "NEW");
        assert_eq!(t.name_key, "new");
    }

    #[test]
    fn category_root_and_child() {
        let root = Category::new_root("摄影", 0).unwrap();
        assert!(root.parent_id.is_none());
        let child = Category::new_child("人像", root.id, 1).unwrap();
        assert_eq!(child.parent_id, Some(root.id));
    }

    #[test]
    fn category_sibling_keys_normalized() {
        let a = Category::new_root("UI", 0).unwrap();
        let b = Category::new_root("ui", 0).unwrap();
        assert_eq!(a.name_key, b.name_key);
    }

    #[test]
    fn category_empty_name_rejected() {
        assert!(matches!(
            Category::new_root("  ", 0),
            Err(Error::InvalidParam { .. })
        ));
    }
}
