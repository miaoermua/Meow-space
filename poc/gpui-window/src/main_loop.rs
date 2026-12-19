//! Window bootstrap and the render entry point.
//!
//! Wires: settings global → theme resolution → sidebar / topbar / main /
//! inspector layout, plus the simplified new-asset flow. The actual window
//! opening lives in `main.rs`.

use gpui::prelude::*;
use gpui::{
    App, Context, Entity, FocusHandle, IntoElement, ParentElement, Render, Styled, Window, div, px,
};
use mw_core::Core;

use crate::app_state::{AppState, MainView};
use crate::settings_view;
use crate::views;

/// Labels the settings/about tabs read via thread-local copies of the Core
/// paths (Core is not cloneable into statics; the labels are set at startup).
pub fn db_path_label() -> String {
    DB_LABEL.with(|c| c.borrow().clone())
}

pub fn storage_root_label() -> String {
    STORAGE_LABEL.with(|c| c.borrow().clone())
}

pub fn set_path_labels(db: String, storage: String) {
    DB_LABEL.with(|c| *c.borrow_mut() = db);
    STORAGE_LABEL.with(|c| *c.borrow_mut() = storage);
}

thread_local! {
    static DB_LABEL: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
    static STORAGE_LABEL: std::cell::RefCell<String> =
        const { std::cell::RefCell::new(String::new()) };
}

/// The root view GPUI renders.
pub struct MeowWindow {
    pub state: Entity<AppState>,
    pub search_focus: FocusHandle,
}

impl Render for MeowWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Drain the file-picker result before laying out.
        if let Some(Some(path)) = views::take_pick_result() {
            self.state.update(cx, |app, cx| {
                app.new_asset_file = Some(path);
                cx.notify();
            });
        }
        // Drain the folder-picker result: routes to whichever project modal
        // asked for it (new-project root or link-folder path).
        if let Some(Some(path)) = views::take_folder_pick_result() {
            self.state.update(cx, |app, cx| {
                match app.project_overlay {
                    Some(crate::app_state::ProjectOverlay::NewProject) => {
                        app.new_project_root = Some(path);
                    }
                    Some(crate::app_state::ProjectOverlay::LinkFolder) => {
                        app.link_folder_path = path.to_string_lossy().to_string();
                    }
                    _ => {}
                }
                cx.notify();
            });
        }

        let width = window.viewport_size().width.as_f32();
        let collapsed_sidebar = views::sidebar_collapsed(width);

        self.state.update(cx, |app, cx| {
            let theme = app.theme(cx);
            let collapsed_inspector = views::inspector_collapsed(width, app.selected.is_some());

            let mut root = div()
                .flex()
                .flex_row()
                .size_full()
                .bg(theme.bg0)
                .text_color(theme.text_primary);

            // Sidebar (220px or 48px icons).
            root = root.child(views::render_sidebar(app, collapsed_sidebar, window, cx));

            // Center column: topbar + main.
            let mut center = div().flex().flex_col().flex_grow(1.0).min_w_0().min_h_0();
            center = center.child(views::render_topbar(app, &self.search_focus, window, cx));

            let main_view = if app.selected.is_some() {
                MainView::Browser
            } else {
                match app.sidebar {
                    s => MainView::Placeholder(s),
                }
            };
            let _ = main_view;

            center = center.child(views::render_main(app, window, cx));
            root = root.child(center);

            // Inspector: full panel, or 8px hover edge (overlay, no squeeze).
            if app.selected.is_some() {
                if collapsed_inspector {
                    root = root.child(
                        div()
                            .id("inspector-edge")
                            .w(px(8.0))
                            .h_full()
                            .flex_shrink_0()
                            .border_l_1()
                            .border_color(theme.border)
                            .hover(|s| s.bg(theme.bg1))
                            .tooltip(widgets::tooltip_builder("选中素材", theme.clone())),
                    );
                } else {
                    root = root.child(views::render_inspector(app, window, cx));
                }
            }

            // New-asset overlay.
            if app.new_asset_open {
                root = root.child(views::render_new_asset(app, window, cx));
            }

            // Project-side modals (create / edit / link-folder / add-asset /
            // delete-confirm), rendered over everything like the new-asset one.
            if app.project_overlay.is_some() {
                root = root.child(views::render_project_overlays(app, window, cx));
            }

            root
        })
    }
}

use crate::widgets;

/// One-time app initialization shared by `main` and the integration test:
/// opens Core, seeds labels, builds the root view entity.
pub fn build_app(
    core: Core,
    worker: crate::scanner::DesktopWorker,
    cx: &mut App,
) -> Entity<MeowWindow> {
    crate::app_state::init_settings(cx, &core);
    set_path_labels(
        core_db_label(&core),
        core.storage().root().to_string_lossy().to_string(),
    );

    let system_is_dark = matches!(
        cx.window_appearance(),
        gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
    );
    let search_focus = cx.focus_handle();

    let root = cx.new(|cx| {
        let state = cx.new(|cx| {
            let mut app = AppState::new(core.clone(), worker.clone(), system_is_dark);
            app.refresh(cx);
            app.refresh_projects(cx);
            app
        });
        MeowWindow {
            state,
            search_focus,
        }
    });
    root
}

fn core_db_label(core: &Core) -> String {
    core.storage().root().to_string_lossy().to_string()
}
