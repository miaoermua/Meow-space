//! Application state: the Core-backed model plus UI-only navigation state.
//!
//! Everything that touches the database goes through this module so the
//! render functions stay read-only snapshots.

use gpui::{App, Context, Window};
use mw_common::Id;
use mw_core::{Asset, Core, ListAssetsQuery};
use mw_domain;
use std::path::PathBuf;

use crate::adapter::{AssetRow, DesktopAdapter, ProjectRow};
use crate::scanner::ScanTaskState;
use crate::settings::{self, SettingsState};
use crate::theme::{AppearanceMode, resolve};

/// Sidebar destinations. Favorites and the organization items are kept as
/// variants but no longer constructed: those features are unimplemented and
/// hidden from the sidebar (external review, 2026-12).
#[allow(dead_code)] // variants kept for when the features land
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SidebarItem {
    AllAssets,
    Recent,
    /// The real projects group + project entries (Core-backed).
    Project,
    Favorites,
    Collections,
    Categories,
    Tags,
    Settings,
}

impl SidebarItem {
    pub fn label(self) -> &'static str {
        match self {
            SidebarItem::AllAssets => "全部资产",
            SidebarItem::Recent => "最近",
            SidebarItem::Project => "项目",
            SidebarItem::Favorites => "收藏",
            SidebarItem::Collections => "集合",
            SidebarItem::Categories => "分类",
            SidebarItem::Tags => "标签",
            SidebarItem::Settings => "设置",
        }
    }

    /// Lucide icon per item (spec §7.2).
    pub fn icon(self) -> &'static str {
        match self {
            SidebarItem::AllAssets => "layout-grid",
            SidebarItem::Recent => "history",
            SidebarItem::Project => "folder",
            SidebarItem::Favorites => "heart",
            SidebarItem::Collections => "folder",
            SidebarItem::Categories => "shapes",
            SidebarItem::Tags => "tags",
            SidebarItem::Settings => "settings",
        }
    }
}

/// Sorting cycles through these three (spec §7.3).
///
/// Kept as the single source of truth for ordering; the POC no longer shows a
/// dedicated sort button (the spec's topbar has no sort entry), but the order
/// logic itself remains live for `visible_rows`.
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SortOrder {
    TimeDesc,
    TimeAsc,
    Name,
}

impl SortOrder {
    pub const ALL: [SortOrder; 3] = [SortOrder::TimeDesc, SortOrder::TimeAsc, SortOrder::Name];

    pub fn label(self) -> &'static str {
        match self {
            SortOrder::TimeDesc => "时间倒序",
            SortOrder::TimeAsc => "时间正序",
            SortOrder::Name => "名称",
        }
    }

    pub fn next(self) -> Self {
        match self {
            SortOrder::TimeDesc => SortOrder::TimeAsc,
            SortOrder::TimeAsc => SortOrder::Name,
            SortOrder::Name => SortOrder::TimeDesc,
        }
    }
}

/// Which settings tab is active.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SettingsTab {
    General,
    Connections,
    Storage,
    About,
}

impl SettingsTab {
    pub const ALL: [SettingsTab; 4] = [
        SettingsTab::General,
        SettingsTab::Connections,
        SettingsTab::Storage,
        SettingsTab::About,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SettingsTab::General => "通用",
            SettingsTab::Connections => "连接",
            SettingsTab::Storage => "存储",
            SettingsTab::About => "关于",
        }
    }
}

/// View mode of the browser.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ViewMode {
    Grid,
    List,
}

/// Categories-page inline draft: one enum for create/rename/move inputs
/// so no scattered temporaries (GPT phase-5 requirement).
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum CatDraft {
    /// Creating a root category (input text only).
    CreateRoot { text: String },
    /// Creating a child under `parent` (input text only).
    CreateChild { parent: Id, text: String },
    /// Renaming `id` (input text only).
    Rename { id: Id, text: String },
    /// Moving `id`: chosen target parent (None = root level), validated
    /// against the descendant set before commit.
    Move { id: Id, target: Option<Id> },
    /// Deleting `id`: pending confirmation.
    DeleteConfirm { id: Id },
}

/// Tags-page inline draft: create / rename / delete confirmation.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum TagDraft {
    Create { text: String },
    Rename { id: Id, text: String },
    DeleteConfirm { id: Id },
}

/// The editable-fields state for the Inspector edit mode.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct EditDraft {
    pub field: Option<MetadataField>,
    pub value: String,
}

/// The five fields the spec allows editing (§7.5).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MetadataField {
    DisplayName,
    Description,
    Source,
    Author,
    Notes,
}

impl MetadataField {
    pub const ALL: [MetadataField; 5] = [
        MetadataField::DisplayName,
        MetadataField::Description,
        MetadataField::Source,
        MetadataField::Author,
        MetadataField::Notes,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MetadataField::DisplayName => "显示名",
            MetadataField::Description => "描述",
            MetadataField::Source => "来源",
            MetadataField::Author => "作者",
            MetadataField::Notes => "备注",
        }
    }

    /// The current value of this field on an asset, if any.
    pub fn value_on(self, asset: &Asset) -> Option<String> {
        let v = match self {
            MetadataField::DisplayName => &asset.metadata.display_name,
            MetadataField::Description => &asset.metadata.description,
            MetadataField::Source => &asset.metadata.source,
            MetadataField::Author => &asset.metadata.author,
            MetadataField::Notes => &asset.metadata.notes,
        };
        v.clone().filter(|s| !s.is_empty())
    }
}

/// Which project-side modal overlay is open (None = none).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ProjectOverlay {
    /// Create-project modal.
    NewProject,
    /// Edit name/description modal for the open project.
    EditProject,
    /// "Associate / change folder" modal for the open project.
    LinkFolder,
    /// "Add existing asset" picker modal for the open project.
    AddAsset,
    /// Delete-project confirmation modal.
    DeleteProject,
}

/// Which field the Edit-project modal is typing into. `Description` kept for
/// when focus moves between fields; currently always `Name`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ProjectEditField {
    Name,
    #[allow(dead_code)]
    Description,
}

/// Root app model.
pub struct AppState {
    /// The single seam to Core (see `adapter.rs`).
    pub adapter: DesktopAdapter,
    /// All live assets from the last refresh.
    pub assets: Vec<AssetRow>,
    /// All projects from the last refresh (sidebar + project view).
    pub projects: Vec<ProjectRow>,
    /// True between a project-list refresh request and its result.
    pub projects_loading: bool,
    /// Sidebar selection.
    pub sidebar: SidebarItem,
    /// Grid or list.
    pub view_mode: ViewMode,
    /// Current sort.
    pub sort: SortOrder,
    /// Search filter (Core name_contains).
    pub search: String,
    /// Selected asset id (None = nothing selected → no Inspector).
    pub selected: Option<Id>,
    /// Inspector edit mode draft.
    pub editing: Option<EditDraft>,
    /// Which dropdown option is highlighted in edit mode.
    pub edit_field_open: bool,
    /// Tags of the currently selected asset (refreshed on selection change
    /// and after every tag operation — never carries over between assets).
    pub asset_tags: Vec<mw_domain::Tag>,
    /// All tags in the library (cache for the inline "+ 标签" search).
    pub all_tags: Vec<mw_domain::Tag>,
    /// Inspector tag input state: None = closed; Some("") = open, empty;
    /// Some(text) = open with search text (candidates filtered).
    pub tag_input: Option<String>,
    /// Tag browse filter: (tag_id, asset ids carrying it). Set by clicking
    /// a tag on the Tags page (one list_assets_by_tag call); the browser
    /// then shows exactly those assets. None = no filter. No second list
    /// state, no global search coupling.
    pub tag_filter: Option<(Id, Vec<Id>)>,
    /// Tag counts cache for the Tags page: (tag_id, count) per tag, loaded
    /// on page entry / after tag operations — never re-queried per render.
    /// Failed count lookups keep the entry as None (NOT 0 — a failed query
    /// must not masquerade as "no assets").
    pub tag_counts: Vec<(Id, Option<usize>)>,
    /// Category forest cache (Categories page). Business data lives here;
    /// expand/collapse below is pure UI state. Loaded on page entry and
    /// after every write; a failed reload keeps the old forest (never
    /// blanks it into a fake empty state).
    pub categories: Vec<mw_domain::Category>,
    /// Expanded node ids (pure UI state, deliberately NOT mixed with the
    /// category data above). Empty set = everything collapsed.
    pub expanded_categories: std::collections::HashSet<Id>,
    /// Categories-page draft state. `None` = idle; variants below keep the
    /// page's inline inputs in one place (no scattered temporaries).
    pub cat_draft: Option<CatDraft>,
    /// Tags-page inline draft (create / rename / delete confirm).
    pub tag_draft: Option<TagDraft>,
    /// Categories assigned to the currently selected asset (Inspector).
    pub asset_categories: Vec<mw_domain::Category>,
    /// Whether the Inspector's inline category picker is open.
    pub cat_picker_open: bool,
    /// Category browse filter: (category_id, category_name, asset_ids).
    pub category_filter: Option<(Id, String, Vec<Id>)>,
    /// Status line for Core errors / successes (bottom of sidebar).
    pub status: String,
    /// Settings tab when the settings workspace is open.
    pub settings_tab: SettingsTab,
    /// Is the system currently dark?
    pub system_is_dark: bool,
    /// True while a modal "new asset" flow is open.
    pub new_asset_open: bool,
    /// Draft name for the new asset flow.
    pub new_asset_name: String,
    /// Chosen source file for the new asset flow.
    pub new_asset_file: Option<PathBuf>,
    /// Blob ids cached in the DB at startup (for the simplified "新建资产").
    pub status_ok: bool,
    /// Currently open project (project view) — None unless sidebar = Project.
    pub open_project: Option<Id>,
    /// Is the sidebar "项目" group expanded?
    pub projects_expanded: bool,
    /// Open project-side modal, if any.
    pub project_overlay: Option<ProjectOverlay>,
    /// New-project modal draft.
    pub new_project_name: String,
    pub new_project_desc: String,
    pub new_project_root: Option<PathBuf>,
    /// Edit-project modal draft (whole-row semantics: both fields supplied).
    pub edit_project_name: String,
    pub edit_project_desc: String,
    pub edit_project_focus: ProjectEditField,
    /// Link-folder modal input (new path for associate/update).
    pub link_folder_path: String,
    /// Add-asset picker state: local filter over all live assets.
    pub add_asset_search: String,
    /// Highlighted candidate in the add-asset list (index into candidates).
    pub add_asset_cursor: usize,
    /// Delete-confirmation target (always == open_project when set).
    pub delete_confirming: bool,
    /// User-expanded Inspector on narrow windows (spec §7.8: click the 8px
    /// edge to toggle). Ignored when the window is wide enough — there the
    /// Inspector is always a full panel.
    pub inspector_expanded: bool,
    /// The latest scan task of the open project (background work — never a
    /// user-facing Task row). Refreshed by `refresh_scan_status`.
    pub scan: Option<ScanUiState>,
    /// The latest integrity-check task of the open project (background
    /// work — never a user-facing Task row). Refreshed by
    /// `refresh_check_status`.
    pub check: Option<CheckUiState>,
}

/// UI state of the open project's latest scan: the task row plus the
/// structured result, kept separate (Succeeded ≠ every file readable).
#[derive(Clone, Debug)]
pub struct ScanUiState {
    pub task_id: Id,
    pub state: ScanTaskState,
    /// Worker progress fraction; asymptotic (no fabricated total), so the
    /// UI shows the processed-entry count, not a percentage.
    pub progress: f64,
    pub last_error: Option<String>,
    /// `None` until this process has the structured result: still running,
    /// or produced before a restart (results are process-memory).
    pub summary: Option<crate::scanner::ScanSummary>,
}

impl ScanUiState {
    pub fn is_active(&self) -> bool {
        matches!(self.state, ScanTaskState::Queued | ScanTaskState::Running)
    }
}

/// UI state of the open project's latest integrity check ("检查资产"): the
/// task row plus the structured result, kept separate (Succeeded ≠ all
/// locations fine).
#[derive(Clone, Debug)]
pub struct CheckUiState {
    pub task_id: Id,
    pub state: ScanTaskState,
    /// Worker progress fraction; asymptotic (no fabricated total).
    pub progress: f64,
    pub last_error: Option<String>,
    /// `None` until this process has the structured result: still running,
    /// or produced before a restart (results are process-memory).
    pub summary: Option<crate::scanner::IntegritySummary>,
}

impl CheckUiState {
    pub fn is_active(&self) -> bool {
        matches!(self.state, ScanTaskState::Queued | ScanTaskState::Running)
    }
}

impl AppState {
    pub fn new(core: Core, worker: crate::scanner::DesktopWorker, system_is_dark: bool) -> Self {
        Self {
            adapter: DesktopAdapter::new(core, worker),
            assets: Vec::new(),
            sidebar: SidebarItem::AllAssets,
            view_mode: ViewMode::Grid,
            sort: SortOrder::TimeDesc,
            search: String::new(),
            selected: None,
            editing: None,
            edit_field_open: false,
            asset_tags: Vec::new(),
            all_tags: Vec::new(),
            tag_input: None,
            tag_filter: None,
            tag_counts: Vec::new(),
            categories: Vec::new(),
            expanded_categories: std::collections::HashSet::new(),
            cat_draft: None,
            tag_draft: None,
            asset_categories: Vec::new(),
            cat_picker_open: false,
            category_filter: None,
            status: String::new(),
            settings_tab: SettingsTab::General,
            system_is_dark,
            new_asset_open: false,
            new_asset_name: String::new(),
            new_asset_file: None,
            status_ok: true,
            projects: Vec::new(),
            projects_loading: true,
            open_project: None,
            projects_expanded: true,
            project_overlay: None,
            new_project_name: String::new(),
            new_project_desc: String::new(),
            new_project_root: None,
            edit_project_name: String::new(),
            edit_project_desc: String::new(),
            edit_project_focus: ProjectEditField::Name,
            link_folder_path: String::new(),
            add_asset_search: String::new(),
            add_asset_cursor: 0,
            delete_confirming: false,
            inspector_expanded: false,
            scan: None,
            check: None,
        }
    }

    // ---- Derived queries ----

    /// The theme for the current mode + system appearance.
    pub fn theme(&self, cx: &App) -> crate::theme::Theme {
        let mode = settings::settings(cx).appearance.mode();
        resolve(mode, self.system_is_dark)
    }

    /// Rows after sidebar + search + sort are applied. The count of this
    /// list is what the status bar shows (spec §7.6).
    pub fn visible_rows(&self) -> Vec<AssetRow> {
        let mut rows: Vec<AssetRow> = match self.sidebar {
            SidebarItem::Recent => self.assets.clone(),
            _ => self.assets.clone(),
        };
        // Tag browse filter (phase 4): only assets carrying the filtered
        // tag. The id set was resolved once when the filter was set (one
        // list_assets_by_tag call), so render never re-queries.
        if let Some((_tag_id, keep)) = &self.tag_filter {
            rows.retain(|r| keep.contains(&r.asset.id));
        }
        if let Some((_cat_id, _name, keep)) = &self.category_filter {
            rows.retain(|r| keep.contains(&r.asset.id));
        }
        // Local name filter on top of Core's own filter (belt and braces:
        // the query already filters, this also covers in-memory edits).
        if !self.search.is_empty() {
            let q = self.search.to_lowercase();
            rows.retain(|r| r.asset.name.to_lowercase().contains(&q));
        }
        match self.sort {
            SortOrder::TimeDesc => rows.sort_by(|a, b| {
                crate::format::cmp_time_desc(&a.asset.updated_at, &b.asset.updated_at)
            }),
            SortOrder::TimeAsc => rows.sort_by(|a, b| {
                crate::format::cmp_time_asc(&a.asset.updated_at, &b.asset.updated_at)
            }),
            SortOrder::Name => rows.sort_by(|a, b| a.asset.name.cmp(&b.asset.name)),
        }
        rows
    }

    /// The currently selected row, if it is still visible.
    pub fn selected_row(&self) -> Option<&AssetRow> {
        let id = self.selected?;
        self.assets.iter().find(|r| r.asset.id == id)
    }

    /// File path of the current blob (adapter join over storage root).
    pub fn blob_path(&self, asset: &Asset) -> Option<PathBuf> {
        self.adapter.blob_path(asset.current_blob_id)
    }

    // ---- Project derived queries ----

    /// The open project's row, if it still exists after a refresh.
    pub fn open_project_row(&self) -> Option<&ProjectRow> {
        let id = self.open_project?;
        self.projects.iter().find(|r| r.id() == id)
    }

    /// Live assets of the open project, sorted name-ascending — same
    /// `AssetRow` DTO the browser grid/list render over.
    pub fn project_asset_rows(&mut self) -> Vec<AssetRow> {
        let Some(row) = self.open_project_row() else {
            return Vec::new();
        };
        match self.adapter.list_project_assets(row.id()) {
            Ok(mut rows) => {
                rows.sort_by(|a, b| a.asset.name.cmp(&b.asset.name));
                rows
            }
            // Query failure: the view shows the status line error, empty list.
            Err(e) => {
                self.status = format!("项目资产加载失败：{e}");
                self.status_ok = false;
                Vec::new()
            }
        }
    }

    /// Candidates for the add-asset modal: all live assets not already
    /// linked to the open project, filtered by the local name search.
    pub fn add_asset_candidates(&self) -> Vec<Asset> {
        let Some(row) = self.open_project_row() else {
            return Vec::new();
        };
        let linked: std::collections::HashSet<Id> = self
            .adapter
            .list_project_assets(row.id())
            .map(|rows| rows.iter().map(|r| r.id()).collect())
            .unwrap_or_default();
        let mut candidates: Vec<Asset> = self
            .assets
            .iter()
            .map(|r| r.asset.clone())
            .filter(|a| !linked.contains(&a.id))
            .collect();
        if !self.add_asset_search.is_empty() {
            let q = self.add_asset_search.to_lowercase();
            candidates.retain(|a| a.name.to_lowercase().contains(&q));
        }
        candidates.sort_by(|a, b| a.name.cmp(&b.name));
        candidates
    }

    // ---- Actions ----

    /// Reload the asset list from Core.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let query = ListAssetsQuery {
            include_deleted: false,
            name_contains: None,
            limit: None,
        };
        match self.adapter.list_assets(&query) {
            Ok(assets) => {
                self.assets = self.adapter.asset_rows(&assets);
                self.status.clear();
                self.status_ok = true;
            }
            Err(e) => {
                self.status = format!("Core 错误：{e}");
                self.status_ok = false;
            }
        }
        // Drop a selection that no longer exists.
        if let Some(id) = self.selected
            && !self.assets.iter().any(|r| r.asset.id == id)
        {
            self.selected = None;
            self.editing = None;
        }
        cx.notify();
    }

    /// Select an asset (and leave edit mode). Tag state is per-asset:
    /// switching clears the previous asset's tags and any open tag input,
    /// then loads the new asset's tags (never shows stale ones).
    pub fn select(&mut self, id: Id, cx: &mut Context<Self>) {
        self.selected = Some(id);
        self.editing = None;
        self.tag_input = None;
        self.cat_picker_open = false;
        self.refresh_asset_tags();
        self.refresh_asset_categories();
        cx.notify();
    }

    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        if self.selected.is_some() {
            self.selected = None;
            self.editing = None;
            self.tag_input = None;
            self.cat_picker_open = false;
            self.asset_tags.clear();
            self.asset_categories.clear();
            self.inspector_expanded = false;
            cx.notify();
        }
    }

    pub fn step_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let rows = self.visible_rows();
        if rows.is_empty() {
            return;
        }
        let next_idx = match self.selected.and_then(|id| rows.iter().position(|r| r.id() == id)) {
            Some(idx) => {
                let target = idx as isize + delta;
                target.clamp(0, rows.len() as isize - 1) as usize
            }
            None => {
                if delta >= 0 {
                    0
                } else {
                    rows.len() - 1
                }
            }
        };
        let next_id = rows[next_idx].id();
        if self.selected != Some(next_id) {
            self.select(next_id, cx);
        }
    }

    /// Reload the selected asset's tags + the all-tags cache from Core.
    /// Failures surface through the status line (no silent failure).
    pub fn refresh_asset_tags(&mut self) {
        let Some(id) = self.selected else {
            self.asset_tags.clear();
            return;
        };
        match self.adapter.list_tags_of_asset(id) {
            Ok(tags) => self.asset_tags = tags,
            Err(e) => {
                self.asset_tags.clear();
                self.status = format!("Core 错误：{e}");
                self.status_ok = false;
            }
        }
        match self.adapter.list_tags() {
            Ok(tags) => self.all_tags = tags,
            Err(e) => {
                self.status = format!("Core 错误：{e}");
                self.status_ok = false;
            }
        }
    }

    /// Browse assets carrying a tag (Tags page click). Resolves the asset
    /// id set once via list_assets_by_tag; failures surface in the status
    /// line and never show a silently empty browser.
    pub fn filter_by_tag(&mut self, tag_id: Id, cx: &mut Context<Self>) {
        match self.adapter.list_assets_by_tag(tag_id) {
            Ok(assets) => {
                let ids: Vec<Id> = assets.iter().map(|a| a.id).collect();
                self.tag_filter = Some((tag_id, ids));
                self.sidebar = SidebarItem::AllAssets;
                self.selected = None;
                self.status.clear();
                self.status_ok = true;
            }
            Err(e) => {
                self.status = format!("Core 错误：{e}");
                self.status_ok = false;
            }
        }
        cx.notify();
    }

    /// Clear the tag browse filter — back to all assets.
    pub fn clear_tag_filter(&mut self, cx: &mut Context<Self>) {
        self.tag_filter = None;
        cx.notify();
    }

    /// Reload the selected asset's categories + the full category forest.
    pub fn refresh_asset_categories(&mut self) {
        let Some(id) = self.selected else {
            self.asset_categories.clear();
            return;
        };
        match self.adapter.list_categories_of_asset(id) {
            Ok(cats) => self.asset_categories = cats,
            Err(e) => {
                self.asset_categories.clear();
                self.status = format!("Core 错误：{e}");
                self.status_ok = false;
            }
        }
        if let Ok(all) = self.adapter.list_categories() {
            self.categories = all;
        }
    }

    pub fn add_category_to_selected(&mut self, category_id: Id, cx: &mut Context<Self>) {
        let Some(asset_id) = self.selected else {
            return;
        };
        match self.adapter.category_asset(category_id, asset_id) {
            Ok(()) => {
                self.refresh_asset_categories();
                self.cat_picker_open = false;
                self.status.clear();
                self.status_ok = true;
            }
            Err(e) => {
                self.status = format!("关联分类失败：{e}");
                self.status_ok = false;
            }
        }
        cx.notify();
    }

    pub fn remove_category_from_selected(&mut self, category_id: Id, cx: &mut Context<Self>) {
        let Some(asset_id) = self.selected else {
            return;
        };
        match self.adapter.uncategory_asset(category_id, asset_id) {
            Ok(()) => {
                self.refresh_asset_categories();
                self.status.clear();
                self.status_ok = true;
            }
            Err(e) => {
                self.status = format!("移除分类失败：{e}");
                self.status_ok = false;
            }
        }
        cx.notify();
    }

    pub fn filter_by_category(&mut self, category_id: Id, name: String, cx: &mut Context<Self>) {
        match self.adapter.list_assets_by_category(category_id) {
            Ok(assets) => {
                let ids: Vec<Id> = assets.iter().map(|a| a.id).collect();
                self.category_filter = Some((category_id, name, ids));
                self.sidebar = SidebarItem::AllAssets;
                self.selected = None;
                self.status.clear();
                self.status_ok = true;
            }
            Err(e) => {
                self.status = format!("筛选分类失败：{e}");
                self.status_ok = false;
            }
        }
        cx.notify();
    }

    pub fn clear_category_filter(&mut self, cx: &mut Context<Self>) {
        self.category_filter = None;
        self.selected = None;
        cx.notify();
    }

    pub fn create_tag_page(&mut self, name: &str, cx: &mut Context<Self>) {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return;
        }
        match self.adapter.create_tag(trimmed) {
            Ok(_) => {
                self.tag_draft = None;
                self.status.clear();
                self.status_ok = true;
                self.refresh_tag_counts(cx);
            }
            Err(e) => {
                self.status = format!("创建标签失败：{e}");
                self.status_ok = false;
                cx.notify();
            }
        }
    }

    pub fn rename_tag_page(&mut self, id: Id, name: &str, cx: &mut Context<Self>) {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return;
        }
        match self.adapter.rename_tag(id, trimmed) {
            Ok(_) => {
                self.tag_draft = None;
                self.status.clear();
                self.status_ok = true;
                self.refresh_asset_tags();
                self.refresh_tag_counts(cx);
            }
            Err(e) => {
                self.status = format!("重命名标签失败：{e}");
                self.status_ok = false;
                cx.notify();
            }
        }
    }

    pub fn delete_tag_confirmed(&mut self, id: Id, cx: &mut Context<Self>) {
        match self.adapter.delete_tag(id) {
            Ok(()) => {
                self.tag_draft = None;
                if self.tag_filter.as_ref().is_some_and(|(tid, _)| *tid == id) {
                    self.tag_filter = None;
                }
                self.status.clear();
                self.status_ok = true;
                self.refresh_asset_tags();
                self.refresh_tag_counts(cx);
            }
            Err(e) => {
                self.status = format!("删除标签失败：{e}");
                self.status_ok = false;
                cx.notify();
            }
        }
    }

    /// Load the Tags page: all tags + per-tag asset counts.
    /// A failed per-tag count is stored as None (rendered as "—"), never 0.
    pub fn refresh_tag_counts(&mut self, cx: &mut Context<Self>) {
        match self.adapter.list_tags() {
            Ok(tags) => self.all_tags = tags,
            Err(e) => {
                self.status = format!("Core 错误：{e}");
                self.status_ok = false;
                cx.notify();
                return;
            }
        }
        let mut counts: Vec<(Id, Option<usize>)> = Vec::new();
        for tag in self.all_tags.iter() {
            match self.adapter.list_assets_by_tag(tag.id) {
                Ok(assets) => counts.push((tag.id, Some(assets.len()))),
                Err(_) => counts.push((tag.id, None)),
            }
        }
        self.tag_counts = counts;
        cx.notify();
    }

    // ---- Categories page (phase 5) ----

    /// Load the category forest. On failure the OLD forest stays (never
    /// blanked into a fake empty state); the error goes to the status line.
    pub fn refresh_categories(&mut self, cx: &mut Context<Self>) {
        match self.adapter.list_categories() {
            Ok(cats) => self.categories = cats,
            Err(e) => {
                self.status = format!("Core 错误：{e}");
                self.status_ok = false;
            }
        }
        cx.notify();
    }

    /// Toggle expand/collapse (pure UI state).
    pub fn toggle_category(&mut self, id: Id, cx: &mut Context<Self>) {
        if !self.expanded_categories.remove(&id) {
            self.expanded_categories.insert(id);
        }
        cx.notify();
    }

    /// Descendant ids of `root` within the current forest (used to exclude
    /// illegal move targets in the UI dropdown; the backend cycle check
    /// remains the final guarantee).
    fn descendant_ids(&self, root: Id) -> Vec<Id> {
        let mut out = Vec::new();
        let mut stack = vec![root];
        while let Some(cur) = stack.pop() {
            for c in self.categories.iter().filter(|c| c.parent_id == Some(cur)) {
                out.push(c.id);
                stack.push(c.id);
            }
        }
        out
    }

    /// Valid move targets for `id`: every category except itself and its
    /// descendants, plus the implicit root level (None).
    fn move_targets(&self, id: Id) -> Vec<Option<Id>> {
        let excluded: Vec<Id> = {
            let mut v = vec![id];
            v.extend(self.descendant_ids(id));
            v
        };
        let mut targets: Vec<Option<Id>> = vec![None]; // root level
        targets.extend(
            self.categories
                .iter()
                .filter(|c| !excluded.contains(&c.id))
                .map(|c| Some(c.id)),
        );
        targets
    }

    /// Public accessor for the move-target list (views render the menu).
    pub fn move_targets_public(&self, id: Id) -> Vec<Option<Id>> {
        self.move_targets(id)
    }

    pub fn create_root_category_draft(&mut self, text: &str, cx: &mut Context<Self>) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        let next_order = self
            .categories
            .iter()
            .filter(|c| c.parent_id.is_none())
            .map(|c| c.sort_order)
            .max()
            .map(|m| m + 1)
            .unwrap_or(0);
        match self.adapter.create_root_category(trimmed, next_order) {
            Ok(_) => {
                self.cat_draft = None;
                self.refresh_categories(cx);
                self.status.clear();
                self.status_ok = true;
            }
            Err(e) => {
                self.status = format!("Core 错误：{e}");
                self.status_ok = false;
            }
        }
        cx.notify();
    }

    pub fn create_child_category_draft(&mut self, parent: Id, text: &str, cx: &mut Context<Self>) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        let next_order = self
            .categories
            .iter()
            .filter(|c| c.parent_id == Some(parent))
            .map(|c| c.sort_order)
            .max()
            .map(|m| m + 1)
            .unwrap_or(0);
        match self.adapter.create_child_category(parent, trimmed, next_order) {
            Ok(_) => {
                self.cat_draft = None;
                self.expanded_categories.insert(parent);
                self.refresh_categories(cx);
                self.status.clear();
                self.status_ok = true;
            }
            Err(e) => {
                self.status = format!("Core 错误：{e}");
                self.status_ok = false;
            }
        }
        cx.notify();
    }

    pub fn rename_category_draft(&mut self, id: Id, text: &str, cx: &mut Context<Self>) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        // Backend owns normalization + sibling uniqueness; UI just passes text.
        match self.adapter.rename_category(id, trimmed) {
            Ok(_) => {
                self.cat_draft = None;
                self.refresh_categories(cx);
                self.status.clear();
                self.status_ok = true;
            }
            Err(e) => {
                self.status = format!("Core 错误：{e}");
                self.status_ok = false;
            }
        }
        cx.notify();
    }

    pub fn move_category_draft(&mut self, id: Id, target: Option<Id>, cx: &mut Context<Self>) {
        // UI-side exclusion (belt) — backend cycle check remains the braces.
        let illegal = target.map(|t| t == id || self.descendant_ids(id).contains(&t));
        if illegal == Some(true) {
            self.status = "Core 错误：非法移动目标（自身或后代）".into();
            self.status_ok = false;
            cx.notify();
            return;
        }
        match self.adapter.move_category(id, target) {
            Ok(_) => {
                self.cat_draft = None;
                if let Some(t) = target {
                    self.expanded_categories.insert(t);
                }
                self.refresh_categories(cx);
                self.status.clear();
                self.status_ok = true;
            }
            Err(e) => {
                self.status = format!("Core 错误：{e}");
                self.status_ok = false;
            }
        }
        cx.notify();
    }

    /// Sibling up/down: swap sort_order with the adjacent sibling (values
    /// copied verbatim — no new ordering scheme). Parent never changes.
    pub fn move_sibling(&mut self, id: Id, up: bool, cx: &mut Context<Self>) {
        let cat = match self.categories.iter().find(|c| c.id == id) {
            Some(c) => c.clone(),
            None => return,
        };
        let mut siblings: Vec<mw_domain::Category> = self
            .categories
            .iter()
            .filter(|c| c.parent_id == cat.parent_id)
            .cloned()
            .collect();
        siblings.sort_by(|a, b| {
            a.sort_order
                .cmp(&b.sort_order)
                .then_with(|| a.name.cmp(&b.name))
        });
        let idx = siblings.iter().position(|c| c.id == id);
        let Some(idx) = idx else { return };
        let swap_with = if up { idx.checked_sub(1) } else { idx.checked_add(1) };
        let Some(pos) = swap_with else {
            return; // already at the edge — no-op, not an error
        };
        let (cur_order, other_order) = (siblings[idx].sort_order, siblings[pos].sort_order);
        if cur_order == other_order {
            // Tie-break by name order: give the moving node the other's slot
            // and push the other to the mover's old slot — both kept verbatim.
            let r1 = self.adapter.reorder_category(id, other_order);
            let r2 = self
                .adapter
                .reorder_category(siblings[pos].id, cur_order);
            match (r1, r2) {
                (Ok(_), Ok(_)) => {
                    self.refresh_categories(cx);
                    self.status.clear();
                    self.status_ok = true;
                }
                (Err(e), _) | (_, Err(e)) => {
                    self.status = format!("Core 错误：{e}");
                    self.status_ok = false;
                }
            }
            cx.notify();
            return;
        }
        let r1 = self.adapter.reorder_category(id, other_order);
        let r2 = self.adapter.reorder_category(siblings[pos].id, cur_order);
        match (r1, r2) {
            (Ok(_), Ok(_)) => {
                self.refresh_categories(cx);
                self.status.clear();
                self.status_ok = true;
            }
            (Err(e), _) | (_, Err(e)) => {
                // Sorting failed: keep existing state, show the error.
                self.status = format!("Core 错误：{e}");
                self.status_ok = false;
            }
        }
        cx.notify();
    }

    /// Delete with confirmation. Refusals (children/assets) surface the
    /// backend's real reason — never auto-delete anything to force success.
    pub fn delete_category_confirmed(&mut self, id: Id, cx: &mut Context<Self>) {
        match self.adapter.delete_category(id) {
            Ok(()) => {
                self.cat_draft = None;
                self.expanded_categories.remove(&id);
                self.refresh_categories(cx);
                self.status.clear();
                self.status_ok = true;
            }
            Err(e) => {
                self.cat_draft = None;
                self.status = format!("Core 错误：{e}");
                self.status_ok = false;
            }
        }
        cx.notify();
    }

    /// Add an existing tag to the selected asset (idempotent at the repo).
    pub fn add_tag_to_selected(&mut self, tag_id: Id, cx: &mut Context<Self>) {
        let Some(id) = self.selected else { return };
        match self.adapter.tag_asset(id, tag_id) {
            Ok(()) => {
                self.tag_input = None;
                self.refresh_asset_tags();
                self.status.clear();
                self.status_ok = true;
            }
            Err(e) => {
                self.status = format!("Core 错误：{e}");
                self.status_ok = false;
            }
        }
        cx.notify();
    }

    /// Remove a tag LINK from the selected asset — the tag itself survives.
    pub fn remove_tag_from_selected(&mut self, tag_id: Id, cx: &mut Context<Self>) {
        let Some(id) = self.selected else { return };
        match self.adapter.untag_asset(id, tag_id) {
            Ok(()) => {
                self.refresh_asset_tags();
                self.status.clear();
                self.status_ok = true;
            }
            Err(e) => {
                self.status = format!("Core 错误：{e}");
                self.status_ok = false;
            }
        }
        cx.notify();
    }

    /// Create a tag and immediately link it to the selected asset
    /// (one user intent: "type a new tag, apply it").
    pub fn create_and_apply_tag(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(id) = self.selected else { return };
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return;
        }
        // If a tag with the same normalized name already exists, link that
        // one instead of erroring on the uniqueness constraint.
        let existing = self
            .all_tags
            .iter()
            .find(|t| t.name_key == mw_domain::normalize_name_key(trimmed))
            .cloned();
        let result = match existing {
            Some(t) => self.adapter.tag_asset(id, t.id),
            None => self
                .adapter
                .create_tag(trimmed)
                .and_then(|t| self.adapter.tag_asset(id, t.id)),
        };
        match result {
            Ok(()) => {
                self.tag_input = None;
                self.refresh_asset_tags();
                self.status.clear();
                self.status_ok = true;
            }
            Err(e) => {
                self.status = format!("Core 错误：{e}");
                self.status_ok = false;
            }
        }
        cx.notify();
    }

    /// Cycle the sort order.
    #[allow(dead_code)]
    pub fn cycle_sort(&mut self, cx: &mut Context<Self>) {
        self.sort = self.sort.next();
        cx.notify();
    }

    /// Toggle grid/list.
    pub fn toggle_view(&mut self, cx: &mut Context<Self>) {
        self.view_mode = match self.view_mode {
            ViewMode::Grid => ViewMode::List,
            ViewMode::List => ViewMode::Grid,
        };
        cx.notify();
    }

    /// Navigate the sidebar. Favorites and the organization groups are
    /// placeholders with honest empty states (spec §7.2).
    pub fn navigate(&mut self, item: SidebarItem, cx: &mut Context<Self>) {
        self.sidebar = item;
        self.selected = None;
        self.editing = None;
        // Leaving the projects group closes project-only state.
        if item != SidebarItem::Project {
            self.open_project = None;
            self.project_overlay = None;
            self.delete_confirming = false;
        }
        // Entering the Tags page loads tags + counts once (not per render).
        // Navigating away keeps the filter state as-is: clicking a tag sets
        // it, and "全部资产" without a tag clears it below.
        if item == SidebarItem::Tags {
            self.refresh_tag_counts(cx);
        }
        if item == SidebarItem::Categories {
            self.cat_draft = None;
            self.refresh_categories(cx);
        } else {
            // Leaving the Categories page closes any open draft (no leftover
            // inline input when the user navigates away mid-edit).
            self.cat_draft = None;
        }
        // Tag input is Inspector-only state: close it on any navigation.
        self.tag_input = None;
        if item == SidebarItem::AllAssets || item == SidebarItem::Recent {
            // Browsing the workspace clears any tag filter so the user
            // always gets the full list back (phase-4 acceptance point).
            self.tag_filter = None;
        }
        cx.notify();
    }

    /// Apply the pending edit draft through Core.
    pub fn save_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.editing.take() else {
            return;
        };
        let Some(id) = self.selected else { return };
        let Some(field) = draft.field else { return };
        let value = draft.value.trim().to_string();
        let patch = mw_domain::AssetMetadataPatch {
            display_name: matches!(field, MetadataField::DisplayName).then(|| Some(value.clone())),
            description: matches!(field, MetadataField::Description).then(|| Some(value.clone())),
            source: matches!(field, MetadataField::Source).then(|| Some(value.clone())),
            author: matches!(field, MetadataField::Author).then(|| Some(value.clone())),
            notes: matches!(field, MetadataField::Notes).then(|| Some(value.clone())),
            ..Default::default()
        };
        match self.adapter.update_asset_metadata(id, &patch) {
            Ok(_) => {
                self.status = "已保存".to_string();
                self.status_ok = true;
            }
            Err(e) => {
                self.status = format!("保存失败：{e}");
                self.status_ok = false;
            }
        }
        self.refresh(cx);
        let _ = window;
    }

    /// Cancel edit mode without writing.
    pub fn cancel_edit(&mut self, cx: &mut Context<Self>) {
        self.editing = None;
        cx.notify();
    }

    /// Begin editing a field, pre-filling with its current value.
    pub fn start_edit(&mut self, field: MetadataField, cx: &mut Context<Self>) {
        let value = self
            .selected_row()
            .and_then(|row| field.value_on(&row.asset))
            .unwrap_or_default();
        self.editing = Some(EditDraft {
            field: Some(field),
            value,
        });
        self.edit_field_open = false;
        cx.notify();
    }

    /// Simplified create: name + already-selected file, through Core.
    pub fn create_asset_from_file(&mut self, path: &PathBuf, name: String, cx: &mut Context<Self>) {
        let cmd = mw_core::ImportFileCommand {
            name: if name.trim().is_empty() {
                None
            } else {
                Some(name)
            },
            mime_type: None,
            mode: Default::default(),
        };
        match self.adapter.import_file(path, cmd) {
            Ok((asset, _outcome)) => {
                self.status = format!("已导入 {}", asset.name);
                self.status_ok = true;
                self.selected = Some(asset.id);
            }
            Err(e) => {
                self.status = format!("导入失败：{e}");
                self.status_ok = false;
            }
        }
        self.refresh(cx);
    }

    // ---- Project actions ----

    /// Reload the project list from Core (sidebar + project view source).
    /// UI state only flips after a successful read — a failed query keeps
    /// the previous list and shows the error on the status line.
    pub fn refresh_projects(&mut self, cx: &mut Context<Self>) {
        self.projects_loading = true;
        match self.adapter.list_projects() {
            Ok(rows) => {
                self.projects = rows;
                self.projects_loading = false;
                self.status_ok = true;
                // Drop a selection that no longer exists.
                if let Some(id) = self.open_project
                    && !self.projects.iter().any(|r| r.id() == id)
                {
                    self.open_project = None;
                    self.project_overlay = None;
                    self.delete_confirming = false;
                }
            }
            Err(e) => {
                self.projects_loading = false;
                self.status = format!("Core 错误：{e}");
                self.status_ok = false;
            }
        }
        cx.notify();
    }

    /// Toggle the sidebar "项目" group.
    pub fn toggle_projects(&mut self, cx: &mut Context<Self>) {
        self.projects_expanded = !self.projects_expanded;
        cx.notify();
    }

    /// Open a project in the project view (also selects the sidebar entry).
    pub fn open_project_view(&mut self, id: Id, cx: &mut Context<Self>) {
        self.sidebar = SidebarItem::Project;
        self.projects_expanded = true;
        self.open_project = Some(id);
        self.selected = None;
        self.editing = None;
        self.project_overlay = None;
        self.delete_confirming = false;
        cx.notify();
    }

    /// Navigate to the plain "项目" sidebar entry (no project selected).
    pub fn open_projects_root(&mut self, cx: &mut Context<Self>) {
        self.sidebar = SidebarItem::Project;
        self.projects_expanded = true;
        self.open_project = None;
        self.selected = None;
        self.editing = None;
        self.project_overlay = None;
        self.delete_confirming = false;
        cx.notify();
    }

    /// Open a project-side modal with a fresh draft.
    pub fn open_overlay(&mut self, overlay: ProjectOverlay, cx: &mut Context<Self>) {
        match overlay {
            ProjectOverlay::NewProject => {
                self.new_project_name.clear();
                self.new_project_desc.clear();
                self.new_project_root = None;
            }
            ProjectOverlay::EditProject => {
                if let Some(row) = self.open_project_row().cloned() {
                    self.edit_project_name = row.project.name.clone();
                    self.edit_project_desc = row.project.description.clone().unwrap_or_default();
                    self.edit_project_focus = ProjectEditField::Name;
                }
            }
            ProjectOverlay::LinkFolder => {
                self.link_folder_path = self
                    .open_project_row()
                    .and_then(|r| r.root_path.clone())
                    .unwrap_or_default();
            }
            ProjectOverlay::AddAsset => {
                self.add_asset_search.clear();
                self.add_asset_cursor = 0;
            }
            ProjectOverlay::DeleteProject => {
                self.delete_confirming = true;
            }
        }
        self.project_overlay = Some(overlay);
        cx.notify();
    }

    /// Close any open project-side modal without writing.
    pub fn close_overlay(&mut self, cx: &mut Context<Self>) {
        self.project_overlay = None;
        self.delete_confirming = false;
        cx.notify();
    }

    /// Submit the create-project modal. On success: refresh the sidebar and
    /// enter the new project. On failure: keep the draft, show the error.
    pub fn submit_new_project(&mut self, cx: &mut Context<Self>) {
        let name = self.new_project_name.trim().to_string();
        if name.is_empty() {
            self.status = "创建失败：项目名称不能为空".to_string();
            self.status_ok = false;
            cx.notify();
            return;
        }
        let desc = self.new_project_desc.trim().to_string();
        let root = self
            .new_project_root
            .as_ref()
            .map(|p| p.to_string_lossy().to_string());
        match self.adapter.create_project(
            &name,
            if desc.is_empty() {
                None
            } else {
                Some(desc.as_str())
            },
            root.as_deref(),
        ) {
            Ok(project) => {
                self.status = format!("已创建项目 {}", project.name);
                self.status_ok = true;
                self.project_overlay = None;
                self.new_project_name.clear();
                self.new_project_desc.clear();
                self.new_project_root = None;
                self.refresh_projects(cx);
                self.open_project_view(project.id, cx);
            }
            Err(e) => {
                // Draft stays — no fake success, user input preserved.
                self.status = format!("创建失败：{e}");
                self.status_ok = false;
            }
        }
        cx.notify();
    }

    /// Submit the edit-project modal (whole-row update: name + description).
    pub fn submit_edit_project(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.open_project else { return };
        let name = self.edit_project_name.trim().to_string();
        if name.is_empty() {
            self.status = "更新失败：项目名称不能为空".to_string();
            self.status_ok = false;
            cx.notify();
            return;
        }
        let desc = self.edit_project_desc.trim().to_string();
        match self.adapter.update_project(
            id,
            &name,
            if desc.is_empty() {
                None
            } else {
                Some(desc.as_str())
            },
        ) {
            Ok(updated) => {
                self.status = format!("已更新 {}", updated.name);
                self.status_ok = true;
                self.project_overlay = None;
                self.refresh_projects(cx);
            }
            Err(e) => {
                // Keep the draft so the user can fix and retry.
                self.status = format!("更新失败：{e}");
                self.status_ok = false;
            }
        }
        cx.notify();
    }

    /// Submit the link-folder modal: associate a folder (no root yet) or
    /// update the existing root path. Core validates the directory.
    pub fn submit_link_folder(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.open_project else { return };
        let path = self.link_folder_path.trim().to_string();
        if path.is_empty() {
            self.status = "关联失败：文件夹路径不能为空".to_string();
            self.status_ok = false;
            cx.notify();
            return;
        }
        let has_root = self
            .open_project_row()
            .map(|r| r.root_path.is_some())
            .unwrap_or(false);
        let result = if has_root {
            self.adapter
                .update_project_root(id, &path)
                .map(|r| r.path)
                .map_err(|e| e.to_string())
        } else {
            self.adapter
                .attach_project_root(id, &path)
                .map(|r| r.path)
                .map_err(|e| e.to_string())
        };
        match result {
            Ok(new_path) => {
                self.status = "已关联项目文件夹".to_string();
                self.status_ok = true;
                self.project_overlay = None;
                // Only after Core confirms: re-read and show the new path.
                self.refresh_projects(cx);
                let _ = new_path;
            }
            Err(msg) => {
                // Keep the draft so the user can fix and retry.
                self.status = format!("关联失败：{msg}");
                self.status_ok = false;
            }
        }
        cx.notify();
    }

    /// Link one picked asset to the open project, then refresh the view.
    pub fn add_asset_to_open_project(&mut self, asset_id: Id, cx: &mut Context<Self>) {
        let Some(id) = self.open_project else { return };
        match self.adapter.add_asset_to_project(id, asset_id) {
            Ok(()) => {
                self.status = "已添加到项目".to_string();
                self.status_ok = true;
            }
            Err(e) => {
                self.status = format!("添加失败：{e}");
                self.status_ok = false;
            }
        }
        cx.notify();
    }

    /// Unlink one asset from the open project. The asset file itself is
    /// untouched — this expresses "no longer in this project", not deletion.
    pub fn remove_asset_from_open_project(&mut self, asset_id: Id, cx: &mut Context<Self>) {
        let Some(id) = self.open_project else { return };
        match self.adapter.remove_asset_from_project(id, asset_id) {
            Ok(()) => {
                self.status = "已从项目移除（资产本身保留）".to_string();
                self.status_ok = true;
            }
            Err(e) => {
                self.status = format!("移除失败：{e}");
                self.status_ok = false;
            }
        }
        cx.notify();
    }

    /// Move the add-asset picker highlight down within the candidate list.
    pub fn move_add_asset_cursor_down(&mut self, cx: &mut Context<Self>) {
        let len = self.add_asset_candidates().len();
        if len > 0 {
            self.add_asset_cursor = (self.add_asset_cursor + 1).min(len - 1);
        }
        cx.notify();
    }

    /// Move the add-asset picker highlight up within the candidate list.
    pub fn move_add_asset_cursor_up(&mut self, cx: &mut Context<Self>) {
        self.add_asset_cursor = self.add_asset_cursor.saturating_sub(1);
        cx.notify();
    }

    /// Delete the open project after confirmation. UI state changes only
    /// after Core confirms the delete.
    pub fn confirm_delete_project(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.open_project else { return };
        match self.adapter.delete_project(id) {
            Ok(()) => {
                self.status = "已删除项目（资产与原始文件保留）".to_string();
                self.status_ok = true;
                self.open_project = None;
                self.project_overlay = None;
                self.delete_confirming = false;
                self.refresh_projects(cx);
            }
            Err(e) => {
                self.status = format!("删除失败：{e}");
                self.status_ok = false;
            }
        }
        cx.notify();
    }

    // ---- Scanner actions (background tasks, not user-facing Task rows) ----

    /// Enqueue a background scan of the open project's linked folder. The
    /// Core entry rejects (without queueing) when no root is linked or the
    /// root is gone; failures land on the status line.
    pub fn start_project_scan(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.open_project else { return };
        match self.adapter.enqueue_project_scan(id) {
            Ok(info) => {
                self.scan = Some(ScanUiState {
                    task_id: info.task_id,
                    state: info.state,
                    progress: info.progress,
                    last_error: info.last_error.clone(),
                    summary: None,
                });
                self.status = "扫描已加入后台队列".to_string();
                self.status_ok = true;
                self.refresh_scan_status(cx);
            }
            Err(e) => {
                self.status = format!("扫描失败：{e}");
                self.status_ok = false;
            }
        }
        cx.notify();
    }

    /// Re-read the latest scan task's row + (when available) its result.
    /// The task status and the scan report stay separate: a Succeeded task
    /// can still carry inaccessible/failed counters.
    pub fn refresh_scan_status(&mut self, cx: &mut Context<Self>) {
        let Some(scan) = self.scan.clone() else {
            return;
        };
        let info = match self.adapter.scan_task_status(scan.task_id) {
            Ok(info) => info,
            Err(e) => {
                self.status = format!("扫描状态读取失败：{e}");
                self.status_ok = false;
                cx.notify();
                return;
            }
        };
        let summary = self.adapter.scan_result(scan.task_id).ok().flatten();
        let state = info.state;
        let last_error = info.last_error.clone();
        self.scan = Some(ScanUiState {
            task_id: info.task_id,
            state,
            progress: info.progress,
            last_error: last_error.clone(),
            summary: summary.clone(),
        });
        // Surface terminal facts on the status line: failures carry the
        // task's own error message; success is honest about counters.
        match state {
            ScanTaskState::Failed => {
                self.status = format!("扫描失败：{}", last_error.as_deref().unwrap_or("未知错误"));
                self.status_ok = false;
            }
            ScanTaskState::Succeeded => {
                if let Some(summary) = summary {
                    self.status = format!(
                        "扫描完成：发现 {} 个文件，无法访问 {}，跳过{}{}",
                        summary.discovered_files,
                        summary.inaccessible_entries,
                        summary.skipped_entries,
                        if summary.has_errors {
                            format!("，失败 {}", summary.failed_entries)
                        } else {
                            String::new()
                        }
                    );
                    self.status_ok = true;
                } else {
                    // Process-memory results are lost across restarts —
                    // say so rather than pretending the report is gone.
                    self.status =
                        "扫描任务已完成，但结果不可用（需重启后重新扫描才能查看报告）".to_string();
                    self.status_ok = true;
                }
            }
            ScanTaskState::Cancelled => {
                self.status = "扫描已取消".to_string();
                self.status_ok = true;
            }
            ScanTaskState::Queued | ScanTaskState::Running => {}
        }
        cx.notify();
    }

    /// Apply a freshly-read task row onto the scan UI state (keeping the
    /// previously fetched summary until the next result read).
    pub fn apply_scan_info(&mut self, info: crate::scanner::ScanTaskInfo) {
        if let Some(scan) = self.scan.as_mut()
            && scan.task_id == info.task_id
        {
            scan.state = info.state;
            scan.progress = info.progress;
            scan.last_error = info.last_error;
        }
    }

    /// Cancel the latest scan task. Only queued tasks get the definite
    /// store-cancel; a running task receives a cancellation the handler
    /// observes; finished tasks are an honest no-op.
    pub fn cancel_scan(&mut self, cx: &mut Context<Self>) {
        let Some(scan) = self.scan.clone() else {
            return;
        };
        match self.adapter.cancel_scan(scan.task_id) {
            Ok(true) => {
                self.status = "扫描已取消".to_string();
                self.status_ok = true;
                self.refresh_scan_status(cx);
            }
            Ok(false) => {
                self.status = "任务已结束，无需取消".to_string();
                self.status_ok = true;
                self.refresh_scan_status(cx);
            }
            Err(e) => {
                self.status = format!("取消失败：{e}");
                self.status_ok = false;
            }
        }
        cx.notify();
    }

    // ---- Integrity check actions (background tasks, not user-facing Task rows) ----

    /// Enqueue an integrity check ("检查资产") of the open project's
    /// registered reference locations. Manual only by design (phase 1):
    /// never automatic, never periodic. Failures land on the status line.
    pub fn start_integrity_check(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.open_project else { return };
        match self.adapter.enqueue_integrity_check(id) {
            Ok(info) => {
                self.check = Some(CheckUiState {
                    task_id: info.task_id,
                    state: info.state,
                    progress: info.progress,
                    last_error: info.last_error.clone(),
                    summary: None,
                });
                self.status = "检查已加入后台队列".to_string();
                self.status_ok = true;
                self.refresh_check_status(cx);
            }
            Err(e) => {
                self.status = format!("检查失败：{e}");
                self.status_ok = false;
            }
        }
        cx.notify();
    }

    /// Re-read the latest check task's row + (when available) its result.
    /// Task status and the integrity report stay separate: a Succeeded task
    /// can still carry changed/missing/error counters.
    pub fn refresh_check_status(&mut self, cx: &mut Context<Self>) {
        let Some(check) = self.check.clone() else {
            return;
        };
        let info = match self.adapter.scan_task_status(check.task_id) {
            Ok(info) => info,
            Err(e) => {
                self.status = format!("检查状态读取失败：{e}");
                self.status_ok = false;
                cx.notify();
                return;
            }
        };
        let summary = self.adapter.integrity_result(check.task_id).ok().flatten();
        let state = info.state;
        let last_error = info.last_error.clone();
        self.check = Some(CheckUiState {
            task_id: info.task_id,
            state,
            progress: info.progress,
            last_error: last_error.clone(),
            summary: summary.clone(),
        });
        // Surface terminal facts on the status line: failures carry the
        // task's own error message; success is honest about counters.
        match state {
            ScanTaskState::Failed => {
                self.status = format!("检查失败：{}", last_error.as_deref().unwrap_or("未知错误"));
                self.status_ok = false;
            }
            ScanTaskState::Succeeded => {
                if let Some(summary) = summary {
                    self.status = format!(
                        "检查完成：已查 {}，正常 {}，变化 {}，缺失 {}，离线 {}",
                        summary.checked_locations,
                        summary.verified_locations,
                        summary.changed_locations,
                        summary.missing_locations,
                        summary.offline_locations
                    );
                    self.status_ok = true;
                } else {
                    // Process-memory results are lost across restarts —
                    // say so rather than pretending the report is gone.
                    self.status =
                        "检查任务已完成，但结果不可用（需重启后重新检查才能查看报告）".to_string();
                    self.status_ok = true;
                }
            }
            ScanTaskState::Cancelled => {
                self.status = "检查已取消".to_string();
                self.status_ok = true;
            }
            ScanTaskState::Queued | ScanTaskState::Running => {}
        }
        cx.notify();
    }

    /// Apply a freshly-read task row onto the check UI state (keeping the
    /// previously fetched summary until the next result read).
    pub fn apply_check_info(&mut self, info: crate::scanner::ScanTaskInfo) {
        if let Some(check) = self.check.as_mut()
            && check.task_id == info.task_id
        {
            check.state = info.state;
            check.progress = info.progress;
            check.last_error = info.last_error;
        }
    }

    /// Cancel the latest check task. Only queued tasks get the definite
    /// store-cancel; a running task receives a cancellation the handler
    /// observes; finished tasks are an honest no-op.
    pub fn cancel_check(&mut self, cx: &mut Context<Self>) {
        let Some(check) = self.check.clone() else {
            return;
        };
        match self.adapter.cancel_scan(check.task_id) {
            Ok(true) => {
                self.status = "检查已取消".to_string();
                self.status_ok = true;
                self.refresh_check_status(cx);
            }
            Ok(false) => {
                self.status = "任务已结束，无需取消".to_string();
                self.status_ok = true;
                self.refresh_check_status(cx);
            }
            Err(e) => {
                self.status = format!("取消失败：{e}");
                self.status_ok = false;
            }
        }
        cx.notify();
    }

    /// Follow a system appearance change.
    pub fn set_system_dark(&mut self, dark: bool, cx: &mut Context<Self>) {
        self.system_is_dark = dark;
        cx.notify();
    }

    /// Current effective mode label for the settings UI.
    pub fn effective_mode(&self, cx: &App) -> AppearanceMode {
        settings::settings(cx).appearance.mode()
    }

    /// True when the current theme is the dark palette.
    pub fn is_dark_theme(&self, cx: &App) -> bool {
        let mode = self.effective_mode(cx);
        match mode {
            AppearanceMode::Light => false,
            AppearanceMode::Dark => true,
            AppearanceMode::FollowSystem => self.system_is_dark,
        }
    }
}

/// Observe system appearance changes for the lifetime of the window.
pub fn observe_appearance(
    state: &gpui::Entity<AppState>,
    window: &mut Window,
    cx: &mut App,
) -> gpui::Subscription {
    let dark = matches!(
        cx.window_appearance(),
        gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
    );
    state.update(cx, |app, cx| app.set_system_dark(dark, cx));
    // GPUI 0.3 returns a `#[must_use] Subscription` here — dropping it
    // cancels the observer, so it must be detached by the caller.
    window.observe_window_appearance({
        let state = state.clone();
        move |window, cx| {
            let dark = matches!(
                window.appearance(),
                gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
            );
            state.update(cx, |app, cx| app.set_system_dark(dark, cx));
        }
    })
}

/// Ensure the settings global exists (called once at startup).
pub fn init_settings(cx: &mut App, core: &Core) {
    if !cx.has_global::<SettingsState>() {
        settings::init_global(cx, core);
    }
}

/// Poll cadence for scan-status refresh while a scan task is active. The
/// worker itself runs on its own thread with its own runtime; this chain
/// only re-reads the task row (a short SQLite read) and applies it.
const SCAN_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(500);

/// Keep re-reading the active scan/check task's status until both go
/// terminal.
///
/// A chain started while another is running stops on its next tick
/// (single-chain rule), so rapid re-launches never stack pollers. The
/// worker's walk is entirely off the main thread; the polling only reads
/// the persisted task rows and (when finished) the structured results.
pub fn start_scan_status_polling(state: &gpui::Entity<AppState>, cx: &mut App) {
    let weak = state.downgrade();
    cx.spawn(async move |cx| {
        loop {
            // Let the worker make progress first.
            cx.background_executor().timer(SCAN_POLL_INTERVAL).await;

            // Read both tracked task rows (adapter converts to UI DTOs).
            let scan_info = weak
                .update(cx, |app, _cx| {
                    let scan = app.scan.clone();
                    scan.and_then(|scan| app.adapter.scan_task_status(scan.task_id).ok())
                })
                .unwrap_or(None);
            let check_info = weak
                .update(cx, |app, _cx| {
                    let check = app.check.clone();
                    check.and_then(|check| app.adapter.scan_task_status(check.task_id).ok())
                })
                .unwrap_or(None);

            let still_active = weak
                .update(cx, |app, cx| {
                    if let Some(info) = scan_info {
                        app.apply_scan_info(info);
                    }
                    if let Some(info) = check_info {
                        app.apply_check_info(info);
                    }
                    app.refresh_scan_status(cx);
                    app.refresh_check_status(cx);
                    let scan_active = app.scan.as_ref().map(|s| s.is_active()).unwrap_or(false);
                    let check_active = app.check.as_ref().map(|c| c.is_active()).unwrap_or(false);
                    scan_active || check_active
                })
                .unwrap_or(false);

            if !still_active {
                break;
            }
        }
    })
    .detach();
}
