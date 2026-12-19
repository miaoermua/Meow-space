//! Plain, render-driven UI state for the skeleton.
//!
//! Deliberately not an entity/view-model framework: this is a single struct
//! owned by the root view, with a few enums describing which workspace is
//! visible. All interactions mutate this state and call `cx.notify()`.

use crate::mock::{AssetKind, MockAsset};
use gpui::SharedString;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewMode {
    Grid,
    List,
}

impl ViewMode {
    pub fn label(self) -> &'static str {
        match self {
            ViewMode::Grid => "网格",
            ViewMode::List => "列表",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Modified,
    Size,
    Kind,
}

impl SortKey {
    pub fn label(self) -> &'static str {
        match self {
            SortKey::Name => "名称",
            SortKey::Modified => "修改时间",
            SortKey::Size => "大小",
            SortKey::Kind => "类型",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortDirection {
    Ascending,
    Descending,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavItem {
    Inbox,
    AllAssets,
    Recent,
    Favorites,
    ProjectAtlas,
    ProjectMoodboard,
    Collections,
    Categories,
    Tags,
    LocalDisk,
    ExternalDrive,
    Nas,
    Server,
}

impl NavItem {
    pub fn label(self) -> &'static str {
        match self {
            NavItem::Inbox => "收件箱",
            NavItem::AllAssets => "全部资产",
            NavItem::Recent => "最近",
            NavItem::Favorites => "收藏",
            NavItem::ProjectAtlas => "Atlas 项目",
            NavItem::ProjectMoodboard => "Moodboard",
            NavItem::Collections => "集合",
            NavItem::Categories => "分类",
            NavItem::Tags => "标签",
            NavItem::LocalDisk => "本地",
            NavItem::ExternalDrive => "外接存储",
            NavItem::Nas => "NAS",
            NavItem::Server => "Server",
        }
    }

    pub fn badge(self) -> Option<&'static str> {
        match self {
            NavItem::Inbox => Some("4"),
            NavItem::Favorites => Some("3"),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsSection {
    General,
    Connection,
    Storage,
    About,
}

impl SettingsSection {
    pub fn label(self) -> &'static str {
        match self {
            SettingsSection::General => "通用",
            SettingsSection::Connection => "连接",
            SettingsSection::Storage => "存储",
            SettingsSection::About => "关于",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutMode {
    Assets,
    Settings,
}

/// Which breakpoint the last measured window width maps to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Breakpoint {
    Compact,
    Medium,
    Wide,
}

impl Breakpoint {
    /// Breakpoints are measured on the content area, not the screen:
    /// - < 720pt: sidebar collapses, inspector hidden by default
    /// - 720–1020pt: inspector starts closed, sidebar visible
    /// - >= 1020pt: sidebar + workspace + inspector all available
    pub fn from_width(width: f32) -> Self {
        if width < 720.0 {
            Breakpoint::Compact
        } else if width < 1020.0 {
            Breakpoint::Medium
        } else {
            Breakpoint::Wide
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Breakpoint::Compact => "紧凑",
            Breakpoint::Medium => "中等",
            Breakpoint::Wide => "宽屏",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssetFilter {
    All,
    Images,
    Videos,
    Audio,
    Documents,
    Other,
}

impl AssetFilter {
    pub fn label(self) -> &'static str {
        match self {
            AssetFilter::All => "全部类型",
            AssetFilter::Images => "图片",
            AssetFilter::Videos => "视频",
            AssetFilter::Audio => "音频",
            AssetFilter::Documents => "文档",
            AssetFilter::Other => "其他",
        }
    }

    fn matches(self, kind: AssetKind) -> bool {
        match self {
            AssetFilter::All => true,
            AssetFilter::Images => kind == AssetKind::Image,
            AssetFilter::Videos => kind == AssetKind::Video,
            AssetFilter::Audio => kind == AssetKind::Audio,
            AssetFilter::Documents => kind == AssetKind::Document,
            AssetFilter::Other => kind == AssetKind::Other,
        }
    }
}

pub struct UiState {
    pub mode: LayoutMode,
    pub nav: NavItem,
    pub view: ViewMode,
    pub sort: SortKey,
    pub sort_desc: bool,
    pub filter: AssetFilter,
    pub query: String,
    pub selected: Vec<usize>,
    pub anchor: Option<usize>,
    pub inspector_open: bool,
    pub sidebar_collapsed: bool,
    pub settings_section: SettingsSection,
    /// Persisted while the settings workspace is open so returning does not
    /// lose browse state. Scroll offset lives on the scroll handle, which is
    /// kept by the workspace view for the lifetime of the app.
    pub return_state: Option<ReturnState>,
    pub last_width: f32,
    pub breakpoint: Breakpoint,
    pub sync_status: SharedString,
    pub task_status: SharedString,
}

#[derive(Clone, Copy)]
pub struct ReturnState {
    pub nav: NavItem,
    pub view: ViewMode,
    pub selected: Option<usize>,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            mode: LayoutMode::Assets,
            nav: NavItem::AllAssets,
            view: ViewMode::Grid,
            sort: SortKey::Modified,
            sort_desc: true,
            filter: AssetFilter::All,
            query: String::new(),
            selected: Vec::new(),
            anchor: None,
            inspector_open: true,
            sidebar_collapsed: false,
            settings_section: SettingsSection::General,
            return_state: None,
            last_width: 1280.0,
            breakpoint: Breakpoint::Wide,
            sync_status: "已同步 · 2 分钟前".into(),
            task_status: "0 个进行中".into(),
        }
    }
}

impl UiState {
    pub fn set_width(&mut self, width: f32) -> bool {
        let changed = (self.last_width - width).abs() > 0.5;
        self.last_width = width;
        let next = Breakpoint::from_width(width);
        let breakpoint_changed = next != self.breakpoint;
        self.breakpoint = next;
        changed || breakpoint_changed
    }

    pub fn apply_breakpoint_defaults(&mut self, previous: Breakpoint) {
        if previous == self.breakpoint {
            return;
        }
        // The workspace always wins space: narrow windows start with the
        // inspector hidden, and compact windows start with a collapsed rail.
        match self.breakpoint {
            Breakpoint::Compact => {
                self.sidebar_collapsed = true;
                self.inspector_open = false;
            }
            Breakpoint::Medium => {
                self.sidebar_collapsed = false;
                self.inspector_open = false;
            }
            Breakpoint::Wide => {
                self.sidebar_collapsed = false;
                self.inspector_open = true;
            }
        }
    }

    pub fn enter_settings(&mut self) {
        if self.mode == LayoutMode::Settings {
            return;
        }
        self.mode = LayoutMode::Settings;
    }

    pub fn leave_settings(&mut self) {
        self.mode = LayoutMode::Assets;
    }

    pub fn toggle_settings(&mut self) {
        if self.mode == LayoutMode::Settings {
            self.leave_settings();
        } else {
            self.enter_settings();
        }
    }

    pub fn select(&mut self, index: usize, shift: bool) {
        if shift && !self.selected.is_empty() {
            let anchor = self.anchor.unwrap_or(index);
            let (start, end) = if index < anchor {
                (index, anchor)
            } else {
                (anchor, index)
            };
            self.selected.clear();
            for i in start..=end {
                self.selected.push(i);
            }
        } else if self.selected.contains(&index) {
            self.selected.clear();
            self.selected.push(index);
        } else {
            self.selected.clear();
            self.selected.push(index);
        }
    }

    pub fn toggle_inspector(&mut self) {
        self.inspector_open = !self.inspector_open;
    }

    pub fn close_inspector(&mut self) {
        self.inspector_open = false;
    }

    pub fn toggle_sidebar(&mut self) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
    }


    pub fn visible_assets(&self, assets: &[MockAsset]) -> Vec<MockAsset> {
        let query = self.query.trim().to_lowercase();
        let mut filtered: Vec<MockAsset> = assets
            .iter()
            .filter(|item| self.filter.matches(item.kind))
            .filter(|item| {
                query.is_empty()
                    || item
                        .display_name()
                        .to_lowercase()
                        .contains(&query)
                    || item.name().to_lowercase().contains(&query)
                    || item
                        .tags
                        .iter()
                        .any(|tag| tag.to_lowercase().contains(&query))
            })
            .cloned()
            .collect();

        filtered.sort_by(|a, b| {
            let order = match self.sort {
                SortKey::Name => a.display_name().cmp(b.display_name()),
                SortKey::Modified => a.modified.timestamp().cmp(&b.modified.timestamp()),
                SortKey::Size => a.size_bytes.cmp(&b.size_bytes),
                SortKey::Kind => a.kind.label().cmp(b.kind.label()),
            };
            if self.sort_desc {
                order.reverse()
            } else {
                order
            }
        });
        filtered
    }

    /// Grid columns from the measured content width. Sidebar/inspector and
    /// workspace padding are subtracted so tiles never get squeezed.
    pub fn grid_columns(&self) -> usize {
        let sidebar = if self.sidebar_collapsed { 56.0 } else { 196.0 };
        let inspector = if self.inspector_open && self.breakpoint != Breakpoint::Compact {
            268.0
        } else {
            0.0
        };
        let available = (self.last_width - sidebar - inspector - 40.0).max(160.0);
        let cols = (available / 150.0).floor() as usize;
        cols.clamp(2, 4)
    }

    pub fn set_query(&mut self, query: String) {
        self.query = query;
        self.selected.clear();
    }
}
