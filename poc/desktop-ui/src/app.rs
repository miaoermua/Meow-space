//! Root view and app bootstrap.

use crate::components::common::set_icon_handler;
use crate::components::settings::SettingsPanel;
use crate::components::toolbar::{SearchBar, SearchField};
use crate::components::workspace::workspace_view;
use crate::mock;
use crate::state::{AssetFilter, Breakpoint, LayoutMode, NavItem, SortKey, UiState, ViewMode};
use crate::theme::{self, Theme};
use gpui::{
    Action, App, AppContext, Bounds, Context, KeyBinding, Menu, MenuItem, Render,
    Window, WindowBounds, WindowOptions, actions, div, prelude::*, px, size,
};

actions!(
    meow_desktop_ui,
    [ToggleTheme, ToggleGrid, ToggleList, ToggleInspector, CycleFilter, CycleSort, ToggleSettings, Quit]
);

thread_local! {
    static APP_STATE: std::cell::RefCell<Option<gpui::Entity<DeskApp>>> = const { std::cell::RefCell::new(None) };
}

pub fn app_state() -> Option<gpui::Entity<DeskApp>> {
    APP_STATE.with(|slot| slot.borrow().clone())
}

pub struct DeskApp {
    pub state: UiState,
    pub assets: Vec<mock::MockAsset>,
    search: gpui::Entity<SearchBar>,
    settings: gpui::Entity<SettingsPanel>,
}

impl DeskApp {
    fn new(cx: &mut Context<Self>) -> Self {
        let field = cx.new(SearchField::new);
        let search = cx.new(|cx| SearchBar::new(field));
        let settings = cx.new(|cx| SettingsPanel::new(cx));
        Self {
            state: UiState::default(),
            assets: mock::mock_assets(),
            search,
            settings,
        }
    }


    fn set_view_grid(&mut self, _: &ToggleGrid, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.view = ViewMode::Grid;
        cx.notify();
    }

    fn set_view_list(&mut self, _: &ToggleList, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.view = ViewMode::List;
        cx.notify();
    }

    fn cycle_filter(&mut self, _: &CycleFilter, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.filter = match self.state.filter {
            AssetFilter::All => AssetFilter::Images,
            AssetFilter::Images => AssetFilter::Videos,
            AssetFilter::Videos => AssetFilter::Audio,
            AssetFilter::Audio => AssetFilter::Documents,
            AssetFilter::Documents => AssetFilter::Other,
            AssetFilter::Other => AssetFilter::All,
        };
        cx.notify();
    }

    fn cycle_sort(&mut self, _: &CycleSort, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.sort = match self.state.sort {
            SortKey::Name => SortKey::Modified,
            SortKey::Modified => SortKey::Size,
            SortKey::Size => SortKey::Kind,
            SortKey::Kind => SortKey::Name,
        };
        self.state.sort_desc = !self.state.sort_desc;
        cx.notify();
    }

    fn toggle_inspector(&mut self, _: &ToggleInspector, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.toggle_inspector();
        cx.notify();
    }

    fn toggle_settings(&mut self, _: &ToggleSettings, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.toggle_settings();
        cx.notify();
    }

    fn on_icon(&mut self, id: &str) {
        match id {
            "view-grid" => self.state.view = ViewMode::Grid,
            "view-list" => self.state.view = ViewMode::List,
            "sort" => {
                self.state.sort = match self.state.sort {
                    SortKey::Name => SortKey::Modified,
                    SortKey::Modified => SortKey::Size,
                    SortKey::Size => SortKey::Kind,
                    SortKey::Kind => SortKey::Name,
                };
                self.state.sort_desc = !self.state.sort_desc;
            }
            "filter" => {
                self.state.filter = match self.state.filter {
                    AssetFilter::All => AssetFilter::Images,
                    AssetFilter::Images => AssetFilter::Videos,
                    AssetFilter::Videos => AssetFilter::Audio,
                    AssetFilter::Audio => AssetFilter::Documents,
                    AssetFilter::Documents => AssetFilter::Other,
                    AssetFilter::Other => AssetFilter::All,
                };
            }
            "toggle-sidebar" => self.state.toggle_sidebar(),
            "toggle-inspector" => self.state.toggle_inspector(),
            "inspector-close" => self.state.close_inspector(),
            "settings" => self.state.toggle_settings(),
            "back" => self.state.leave_settings(),
            _ if id.starts_with("nav:") => {
                if let Ok(index) = id[4..].parse::<u32>() {
                    if let Some(nav) = nav_from_index(index) {
                        if nav == NavItem::Server && self.state.mode == LayoutMode::Assets {
                            self.state.enter_settings();
                        } else {
                            self.state.nav = nav;
                        }
                    }
                }
            }
            _ => {}
        }
    }


    fn handle_nav(&mut self, nav: NavItem, cx: &mut Context<Self>) {
        if nav == NavItem::Server && self.state.mode == LayoutMode::Assets {
            self.state.enter_settings();
        } else {
            self.state.nav = nav;
        }
        cx.notify();
    }
}

impl Render for DeskApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Theme::get(cx).palette();
        let width = window.viewport_size().width.as_f32();
        let previous = self.state.breakpoint;
        if self.state.set_width(width) {
            let next = self.state.breakpoint;
            self.state.apply_breakpoint_defaults(previous);
            debug_assert_eq!(next, self.state.breakpoint);
        }
        let assets = self.state.visible_assets(&self.assets);

        // Keep the search field's query synchronized with filter state.
        let query = self.search.read(cx).field.read(cx).text.clone();
        if self.state.query != query {
            self.state.set_query(query);
        }


        let sidebar_width = if self.state.sidebar_collapsed {
            px(56.0)
        } else {
            px(196.0)
        };
        let inspector_width = if self.state.inspector_open && self.state.breakpoint != Breakpoint::Compact {
            px(268.0)
        } else {
            px(0.0)
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .key_context("MeowDesktop")
            .on_action(cx.listener(|view: &mut DeskApp, _: &ToggleGrid, _window, cx| {
                view.state.view = ViewMode::Grid;
                cx.notify();
            }))
            .on_action(cx.listener(|view: &mut DeskApp, _: &ToggleList, _window, cx| {
                view.state.view = ViewMode::List;
                cx.notify();
            }))
            .on_action(cx.listener(|view: &mut DeskApp, _: &ToggleInspector, _window, cx| {
                view.state.toggle_inspector();
                cx.notify();
            }))
            .on_action(cx.listener(|view: &mut DeskApp, _: &ToggleSettings, _window, cx| {
                view.state.toggle_settings();
                cx.notify();
            }))
            .on_action(cx.listener(|view: &mut DeskApp, _: &CycleFilter, _window, cx| {
                view.state.filter = match view.state.filter {
                    AssetFilter::All => AssetFilter::Images,
                    AssetFilter::Images => AssetFilter::Videos,
                    AssetFilter::Videos => AssetFilter::Audio,
                    AssetFilter::Audio => AssetFilter::Documents,
                    AssetFilter::Documents => AssetFilter::Other,
                    AssetFilter::Other => AssetFilter::All,
                };
                cx.notify();
            }))
            .on_action(cx.listener(|view: &mut DeskApp, _: &CycleSort, _window, cx| {
                view.state.sort = match view.state.sort {
                    SortKey::Name => SortKey::Modified,
                    SortKey::Modified => SortKey::Size,
                    SortKey::Size => SortKey::Kind,
                    SortKey::Kind => SortKey::Name,
                };
                view.state.sort_desc = !view.state.sort_desc;
                cx.notify();
            }))
            .bg(palette.app_bg)
            .text_color(palette.text)
            .font_family(theme::UI_FONT.clone())
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .w(sidebar_width)
                            .flex_shrink_0()
                            .h_full()
                            .child(crate::components::sidebar::sidebar(&self.state, palette)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .child(crate::components::toolbar::toolbar(
                                &self.state,
                                &self.search,
                                palette,
                                cx,
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .flex()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(if self.state.mode == LayoutMode::Settings {
                                                crate::components::settings::settings_view(
                                                    &self.state,
                                                    palette,
                                                    cx,
                                                )
                                            } else {
                                                workspace_view(&self.state, &assets, palette)
                                            }),
                                    )
                                    .child(
                                        div()
                                            .w(inspector_width)
                                            .flex_shrink_0()
                                            .overflow_hidden()
                                            .child(crate::components::inspector::inspector_view(
                                                &self.state,
                                                &assets,
                                                palette,
                                                &self.state.selected,
                                                cx,
                                            )),
                                    ),
                            ),
                    ),
            )
            .child(
                div()
                    .h(px(24.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(12.0))
                    .bg(palette.panel_alt)
                    .border_t_1()
                    .border_color(palette.line)
                    .text_xs()
                    .text_color(palette.text_dim)
                    .child(format!(
                        "Meow Desktop · UI 骨架 · {} · {} · {} 项",
                        self.state.breakpoint.label(),
                        self.state.view.label(),
                        assets.len()
                    ))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child("⇧ 多选")
                            .child("⌘1 网格")
                            .child("⌘2 列表")
                            .child("⌘I 详情")
                            .child("⌘, 设置"),
                    ),
            )
    }
}

fn set_menus(cx: &mut App) {
    cx.set_menus([Menu::new("Meow Desktop").items([
        MenuItem::action("切换外观", ToggleTheme),
        MenuItem::separator(),
        MenuItem::action("网格视图", ToggleGrid),
        MenuItem::action("列表视图", ToggleList),
        MenuItem::action("切换详情面板", ToggleInspector),
        MenuItem::action("设置…", ToggleSettings),
        MenuItem::separator(),
        MenuItem::action("退出", Quit),
    ])]);
}

fn nav_from_index(index: u32) -> Option<NavItem> {
    let items = [
        NavItem::Inbox, NavItem::AllAssets, NavItem::Recent, NavItem::Favorites,
        NavItem::ProjectAtlas, NavItem::ProjectMoodboard, NavItem::Collections,
        NavItem::Categories, NavItem::Tags, NavItem::LocalDisk, NavItem::ExternalDrive,
        NavItem::Nas, NavItem::Server,
    ];
    items.get(index as usize).copied()
}

pub fn run() {
    theme::application().run(|cx: &mut App| {
        let dark = theme::platform_is_dark(cx.window_appearance());
        cx.set_global(Theme { dark });
        set_menus(cx);

        cx.on_action(|_: &ToggleTheme, cx: &mut App| Theme::toggle(cx));
        cx.on_action(|_: &Quit, cx: &mut App| cx.quit());
        cx.on_action(|_: &ToggleGrid, cx: &mut App| {
            if let Some(root) = app_state() {
                root.update(cx, |view, cx| {
                    view.state.view = ViewMode::Grid;
                    cx.notify();
                });
            }
        });
        cx.on_action(|_: &ToggleList, cx: &mut App| {
            if let Some(root) = app_state() {
                root.update(cx, |view, cx| {
                    view.state.view = ViewMode::List;
                    cx.notify();
                });
            }
        });
        cx.on_action(|_: &ToggleInspector, cx: &mut App| {
            if let Some(root) = app_state() {
                root.update(cx, |view, cx| {
                    view.state.toggle_inspector();
                    cx.notify();
                });
            }
        });
        cx.on_action(|_: &ToggleSettings, cx: &mut App| {
            if let Some(root) = app_state() {
                root.update(cx, |view, cx| {
                    view.state.toggle_settings();
                    cx.notify();
                });
            }
        });
        cx.on_action(|_: &CycleFilter, cx: &mut App| {
            if let Some(root) = app_state() {
                root.update(cx, |view, cx| {
                    view.on_icon("filter");
                    cx.notify();
                });
            }
        });
        cx.on_action(|_: &CycleSort, cx: &mut App| {
            if let Some(root) = app_state() {
                root.update(cx, |view, cx| {
                    view.on_icon("sort");
                    cx.notify();
                });
            }
        });
        cx.bind_keys([
            KeyBinding::new("cmd-1", ToggleGrid, None),
            KeyBinding::new("cmd-2", ToggleList, None),
            KeyBinding::new("cmd-i", ToggleInspector, None),
            KeyBinding::new("cmd-,", ToggleSettings, None),
            KeyBinding::new("cmd-shift-d", ToggleTheme, None),
            KeyBinding::new("cmd-f", CycleFilter, None),
            KeyBinding::new("cmd-shift-o", CycleSort, None),
        ]);

        let bounds = Bounds::centered(None, size(px(1280.0), px(820.0)), cx);
        let _window_handle = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(640.0), px(480.0))),
                    ..Default::default()
                },
                |window, cx| {
                    let view = cx.new(|cx| DeskApp::new(cx));
                    APP_STATE.with(|slot| *slot.borrow_mut() = Some(view.clone()));
                    let _ = window;
                    view
                },
            )
            .detach_and_log_err(cx);

        set_icon_handler(|id, cx: &mut App| {
            if let Some(root) = app_state() {
                root.update(cx, |view, cx| {
                    view.on_icon(id);
                    cx.notify();
                });
            }
        });
        cx.activate(true);
    });
}

fn setup_actions(_window: &mut Window, _cx: &mut Context<DeskApp>) {}
