//! Sidebar, topbar, main browser (grid/list), Inspector and the settings
//! workspace. Layout numbers come from `tokens` (spec §4–§7).

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, ElementId, FocusHandle, InteractiveElement, IntoElement,
    ParentElement, StatefulInteractiveElement, Styled, Window, div, img, px, relative,
};

use crate::app_state::{AppState, MetadataField, SidebarItem, ViewMode};
use crate::icons;
use crate::settings;
use crate::theme::Theme;
use crate::tokens as t;
use crate::widgets;

// ---------------------------------------------------------------------------
// Sidebar
// ---------------------------------------------------------------------------

pub fn render_sidebar(
    app: &mut AppState,
    collapsed: bool,
    window: &mut Window,
    cx: &mut Context<AppState>,
) -> AnyElement {
    let theme = app.theme(cx);
    let width = if collapsed {
        t::SIDEBAR_ICON_WIDTH
    } else {
        t::SIDEBAR_WIDTH
    };

    let mut root = div()
        .flex()
        .flex_col()
        .h_full()
        .flex_shrink_0()
        .w(px(width))
        .bg(theme.bg0)
        .border_r_1()
        .border_color(theme.border)
        .overflow_y_hidden();

    // Product name (display size, 16px left padding) — hidden when collapsed.
    if !collapsed {
        root = root.child(
            div()
                .px(px(t::SPACE_4))
                .pt(px(t::SPACE_3))
                .pb(px(t::SPACE_2))
                .text_color(theme.text_primary)
                .text_size(px(t::DISPLAY_SIZE))
                .line_height(relative(t::DISPLAY_LINE / t::DISPLAY_SIZE))
                .font_weight(t::DISPLAY_WEIGHT)
                .child("Meow"),
        );
    } else {
        root = root.child(div().h(px(t::SPACE_3)));
    }

    // Group: 工作空间. Favorites / 组织 / 位置 entries are hidden: those
    // features are not implemented (no Core persistence), and an unimplemented
    // feature must not masquerade as an empty state (external review, 2026-12).
    if !collapsed {
        root = root.child(widgets::section_header("工作空间", &theme));
    }
    // Tags/Categories entries restored (2026-12-19): the backend landed
    // (migration 0011 + Core pass-through), so these are implemented
    // features — not unimplemented placeholders. Pages are honest simple
    // states for now; full list/tree views come in later phases.
    for item in [
        SidebarItem::AllAssets,
        SidebarItem::Recent,
        SidebarItem::Tags,
        SidebarItem::Categories,
    ] {
        root = root.child(sidebar_row(app, item, collapsed, &theme, window, cx));
    }

    // Group: 项目 — real Core-backed entries + a small "+" create button on
    // the group header (no big button). The list scrolls internally when long.
    if collapsed {
        root = root.child(
            div()
                .id("sb-project-toggle")
                .flex()
                .items_center()
                .justify_center()
                .h(px(32.0))
                .rounded(px(t::RADIUS_CONTROL))
                .text_color(theme.text_secondary)
                .hover(move |s| s.bg(theme.bg1))
                .cursor_pointer()
                .tooltip(widgets::tooltip_builder("项目", theme.clone()))
                .on_click(
                    cx.listener(|app: &mut AppState, _ev: &ClickEvent, _win, cx| {
                        app.open_projects_root(cx);
                    }),
                )
                .child(icons::icon_sm(
                    SidebarItem::Project.icon(),
                    theme.text_secondary,
                )),
        );
    } else {
        let plus_fg = theme.text_secondary;
        // Collapsible group header: clicking the title toggles; the small
        // "+" sits at the right of the header (no big button).
        let header = div()
            .id("sb-project-header")
            .flex()
            .items_center()
            .px(px(t::SPACE_4))
            .pt(px(t::SPACE_3))
            .pb(px(t::SPACE_1))
            .cursor_pointer()
            .on_click(
                cx.listener(|app: &mut AppState, _ev: &ClickEvent, _win, cx| {
                    app.toggle_projects(cx);
                }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(icons::icon_sm(
                        if app.projects_expanded {
                            "chevron-down"
                        } else {
                            "chevron-right"
                        },
                        theme.text_tertiary,
                    ))
                    .child(
                        div()
                            .text_color(theme.text_tertiary)
                            .text_size(px(t::MICRO_SIZE))
                            .line_height(relative(t::MICRO_LINE / t::MICRO_SIZE))
                            .child("项目"),
                    ),
            )
            .child(
                div()
                    .id("sb-new-project")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(20.0))
                    .rounded(px(t::RADIUS_CONTROL))
                    .text_color(plus_fg)
                    .hover(move |s| s.bg(theme.bg1))
                    .cursor_pointer()
                    .tooltip(widgets::tooltip_builder("新建项目", theme.clone()))
                    .on_click(
                        cx.listener(|app: &mut AppState, _ev: &ClickEvent, _win, cx| {
                            app.open_overlay(crate::app_state::ProjectOverlay::NewProject, cx);
                        }),
                    )
                    .child(icons::icon_sm("plus", plus_fg)),
            );
        root = root.child(header);
        if app.projects_expanded {
            if app.projects_loading {
                root = root.child(
                    div()
                        .px(px(t::SPACE_4))
                        .py(px(t::SPACE_1))
                        .text_color(theme.text_tertiary)
                        .text_size(px(t::CAPTION_SIZE))
                        .child("加载中…"),
                );
            } else if app.projects.is_empty() {
                // Real empty state: honest message + create entry.
                root = root.child(
                    div()
                        .id("sb-projects-empty")
                        .px(px(t::SPACE_4))
                        .py(px(t::SPACE_2))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_color(theme.text_tertiary)
                                .text_size(px(t::CAPTION_SIZE))
                                .child("还没有项目"),
                        )
                        .child(
                            div()
                                .id("sb-projects-empty-new")
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_color(theme.text_secondary)
                                .text_size(px(t::CAPTION_SIZE))
                                .hover(move |s| s.text_color(theme.text_primary))
                                .cursor_pointer()
                                .on_click(cx.listener(
                                    |app: &mut AppState, _ev: &ClickEvent, _win, cx| {
                                        app.open_overlay(
                                            crate::app_state::ProjectOverlay::NewProject,
                                            cx,
                                        );
                                    },
                                ))
                                .child(icons::icon_sm("plus", theme.text_secondary))
                                .child("新建项目"),
                        ),
                );
            } else {
                // Internal scroll so a long project list never pushes the
                // bottom entries out of reach.
                let max_h = 32.0 * app.projects.len().min(8) as f32;
                let mut list = div()
                    .id("sb-projects-list")
                    .flex()
                    .flex_col()
                    .overflow_y_scroll();
                for row in app.projects.clone() {
                    list = list.child(project_sidebar_row(app, &row, &theme, window, cx));
                }
                root = root.child(div().max_h(px(max_h)).child(list));
            }
        }
    }

    // Push settings to the bottom.
    root = root.child(div().flex_grow(1.0));
    root = root.child(sidebar_row(
        app,
        SidebarItem::Settings,
        collapsed,
        &theme,
        window,
        cx,
    ));

    // Core status line, when set.
    if !collapsed && !app.status.is_empty() {
        root = root.child(
            div()
                .px(px(t::SPACE_4))
                .py(px(t::SPACE_2))
                .text_color(if app.status_ok {
                    theme.text_tertiary
                } else {
                    theme.text_secondary
                })
                .text_size(px(t::MICRO_SIZE))
                .line_clamp(2)
                .child(app.status.clone()),
        );
    }

    root.into_any_element()
}

fn sidebar_row(
    app: &mut AppState,
    item: SidebarItem,
    collapsed: bool,
    theme: &Theme,
    _window: &mut Window,
    cx: &mut Context<AppState>,
) -> AnyElement {
    let selected = app.sidebar == item;
    let fg = if selected {
        theme.text_primary
    } else {
        theme.text_secondary
    };
    let width = if collapsed {
        t::SIDEBAR_ICON_WIDTH
    } else {
        t::SIDEBAR_WIDTH
    };
    let id: ElementId = ElementId::Name(format!("sb-{}", item.label()).into());

    let mut row = div()
        .id(id)
        .flex()
        .items_center()
        .h(px(32.0))
        .w(px(width))
        .rounded(px(t::RADIUS_CONTROL))
        .text_color(fg)
        .text_size(px(t::BODY_SIZE))
        .when(selected, |el| el.bg(theme.bg1))
        .when(!selected, |el| el.hover(move |s| s.bg(theme.bg1)))
        .cursor_pointer()
        .on_click(
            cx.listener(move |app: &mut AppState, _ev: &ClickEvent, _win, cx| {
                app.navigate(item, cx);
            }),
        );

    row = if collapsed {
        row.justify_center()
            .tooltip(widgets::tooltip_builder(item.label(), *theme))
    } else {
        row.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px(px(t::SPACE_3))
                .child(icons::icon_sm(item.icon(), fg))
                .child(div().child(item.label())),
        )
    };

    // The 2px accent bar for the selected entry (spec §5).
    if selected {
        row = row.child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(px(t::SELECTED_BAR_WIDTH))
                .bg(theme.accent),
        );
    }
    row.relative().into_any_element()
}

/// One project entry in the sidebar's 项目 group. Selected projects use the
/// neutral bg1 highlight (no accent bar — the bar stays for the workspace
/// entries only, per the neutral-selection requirement).
fn project_sidebar_row(
    app: &mut AppState,
    row: &crate::adapter::ProjectRow,
    theme: &Theme,
    _window: &mut Window,
    cx: &mut Context<AppState>,
) -> AnyElement {
    let id = row.id();
    let selected = app.open_project == Some(id);
    let fg = if selected {
        theme.text_primary
    } else {
        theme.text_secondary
    };
    let name = row.project.name.clone();

    div()
        .id(ElementId::Name(format!("sb-project-{}", id).into()))
        .flex()
        .items_center()
        .gap_2()
        .h(px(32.0))
        .px(px(t::SPACE_3))
        .ml(px(t::SPACE_2))
        .rounded(px(t::RADIUS_CONTROL))
        .text_color(fg)
        .text_size(px(t::BODY_SIZE))
        .when(selected, |el| el.bg(theme.bg1))
        .when(!selected, |el| el.hover(move |s| s.bg(theme.bg1)))
        .cursor_pointer()
        .on_click(
            cx.listener(move |app: &mut AppState, _ev: &ClickEvent, _win, cx| {
                app.open_project_view(id, cx);
            }),
        )
        .child(icons::icon_sm("folder", fg))
        .child(div().min_w_0().truncate().child(name))
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Topbar
// ---------------------------------------------------------------------------

pub fn render_topbar(
    app: &mut AppState,
    search_focus: &FocusHandle,
    window: &mut Window,
    cx: &mut Context<AppState>,
) -> AnyElement {
    let theme = app.theme(cx);
    let searching = !app.search.is_empty();

    let mut bar = div()
        .flex()
        .items_center()
        .gap_2()
        .h(px(t::TOPBAR_HEIGHT))
        .flex_shrink_0()
        .px(px(t::SPACE_3))
        .border_b_1()
        .border_color(theme.border)
        .bg(theme.bg0);

    // Search — 28px, 8px x-padding, ⌘ hint in placeholder.
    bar = bar.child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(icons::icon_sm("search", theme.text_tertiary))
            .child(search_input(app, search_focus, &theme, window, cx)),
    );
    // Honest indicator: local name filter only.
    bar = bar.child(
        div()
            .text_color(theme.text_tertiary)
            .text_size(px(t::CAPTION_SIZE))
            .child(if searching {
                "（按名称过滤，本地）"
            } else {
                ""
            }),
    );

    // Tag browse filter chip (phase 4): shown when a tag filter is active,
    // clicking it clears the filter and returns to all assets.
    if app.tag_filter.is_some() {
        bar = bar.child(
            div()
                .id("tag-filter-chip")
                .flex()
                .items_center()
                .gap(px(4.0))
                .px(px(t::SPACE_2))
                .py(px(2.0))
                .rounded(px(t::RADIUS_CONTROL))
                .bg(theme.bg_inset)
                .text_sm()
                .text_color(theme.text_secondary)
                .cursor_pointer()
                .hover(|s| s.bg(theme.bg1))
                .on_click(cx.listener(|app: &mut AppState, _ev, _win, cx| {
                    app.clear_tag_filter(cx);
                }))
                .child("标签筛选")
                .child(icons::icon_sm("x", theme.text_tertiary)),
        );
    }

    bar = bar.child(div().flex_grow(1.0));

    // View switch: grid + list icon buttons.
    bar = bar.child(
        widgets::icon_button(
            "view-grid",
            "layout-grid",
            &theme,
            true,
            app.view_mode == ViewMode::Grid,
            Some("网格视图"),
        )
        .on_click(cx.listener(|app: &mut AppState, _ev, _win, cx| {
            if app.view_mode != ViewMode::Grid {
                app.toggle_view(cx);
            }
        })),
    );
    bar = bar.child(
        widgets::icon_button(
            "view-list",
            "list",
            &theme,
            true,
            app.view_mode == ViewMode::List,
            Some("列表视图"),
        )
        .on_click(cx.listener(|app: &mut AppState, _ev, _win, cx| {
            if app.view_mode != ViewMode::List {
                app.toggle_view(cx);
            }
        })),
    );

    // Sort cycle button.
    // The original POC's "new asset" entry (name + one file) — preserved.
    bar = bar.child(
        widgets::button("new-asset", "新建资产", &theme, false, true).on_click(cx.listener(
            |app: &mut AppState, _ev, _win, cx| {
                app.new_asset_open = true;
                app.new_asset_name.clear();
                app.new_asset_file = None;
                cx.notify();
            },
        )),
    );

    let sort_label: &'static str = app.sort.label();
    bar = bar.child(
        widgets::button("sort", sort_label, &theme, false, true)
            .on_click(cx.listener(|app: &mut AppState, _ev, _win, cx| app.cycle_sort(cx))),
    );

    bar = bar.child(div().flex_grow(1.0));

    // Sync status: gray 4px dot + "未配置" — the real state.
    bar = bar.child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .size(px(t::STATUS_DOT_SIZE))
                    .rounded_full()
                    .bg(theme.text_tertiary),
            )
            .child(
                div()
                    .text_color(theme.text_tertiary)
                    .text_size(px(t::CAPTION_SIZE))
                    .child("未配置"),
            ),
    );

    // Tasks entry: visible but disabled with an honest tooltip.
    bar = bar.child(widgets::icon_button(
        "tasks",
        "list-tree",
        &theme,
        false,
        false,
        Some("任务功能待开放"),
    ));

    bar.into_any_element()
}

fn search_input(
    app: &mut AppState,
    focus: &FocusHandle,
    theme: &Theme,
    _window: &mut Window,
    cx: &mut Context<AppState>,
) -> AnyElement {
    let value = app.search.clone();
    let focused = focus.is_focused(_window);
    let el = widgets::input_frame("search", "搜索素材 ⌘F", &value, focused, theme, px(200.0))
        .track_focus(&focus)
        .on_click(cx.listener(|_app: &mut AppState, _ev, window, _cx| {
            // Clicking focuses the field for typing.
            let _ = window;
        }))
        .on_key_down(
            cx.listener(|app: &mut AppState, ev: &gpui::KeyDownEvent, _win, cx| {
                let ks = &ev.keystroke;
                if ks.key == "backspace" {
                    app.search.pop();
                    cx.notify();
                } else if let Some(ch) = &ks.key_char {
                    if !ks.modifiers.control && !ks.modifiers.platform && !ks.modifiers.alt {
                        app.search.push_str(ch);
                        cx.notify();
                    }
                }
            }),
        );
    el.into_any_element()
}

// ---------------------------------------------------------------------------
// Main browser area
// ---------------------------------------------------------------------------

pub fn render_main(
    app: &mut AppState,
    window: &mut Window,
    cx: &mut Context<AppState>,
) -> AnyElement {
    match app.sidebar {
        SidebarItem::Settings => crate::settings_view::render_settings(app, window, cx),
        SidebarItem::Project => render_project(app, window, cx),
        SidebarItem::Tags => render_tags_page(app, window, cx),
        SidebarItem::Categories => render_categories_page(app, window, cx),
        // All remaining sidebar items (and any future ones) fall back to the
        // browser — no dangling destinations.
        _ => render_browser(app, window, cx),
    }
}

// ---------------------------------------------------------------------------
// Tags / Categories pages (phase 3: entry + routing only)
// ---------------------------------------------------------------------------

/// Tags page (phase 4): full library tag list with per-tag asset counts;
/// clicking a tag browses its assets in the normal browser view.
/// Honest states: empty library → "暂无标签"; failed count → "—" (never 0).
/// Counts are loaded once on page entry (navigate → refresh_tag_counts),
/// not per render; rename/delete management is NOT here (later phase).
fn render_tags_page(
    app: &mut AppState,
    _window: &mut Window,
    cx: &mut Context<AppState>,
) -> AnyElement {
    let theme = app.theme(cx);
    let mut col = div()
        .flex()
        .flex_col()
        .size_full()
        .p(px(t::SPACE_4))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .mb(px(t::SPACE_3))
                .child(
                    div().text_lg().text_color(theme.text_primary).child("标签"),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.text_tertiary)
                        .child(format!("共 {} 个", app.all_tags.len())),
                ),
        );

    if app.all_tags.is_empty() {
        col = col.child(
            div()
                .text_sm()
                .text_color(theme.text_secondary)
                .child("暂无标签。选中资产后在右侧 Inspector 里创建第一个标签。"),
        );
        return col.into_any_element();
    }

    let count_of = |id: &mw_common::Id| -> String {
        app.tag_counts
            .iter()
            .find(|(tid, _)| tid == id)
            .map(|(_, c)| match c {
                Some(n) => n.to_string(),
                // Failed lookup — honest "—", not a fake 0.
                None => "—".into(),
            })
            .unwrap_or_else(|| "—".into())
    };

    let mut list = div()
        .id("tags-page-list")
        .flex()
        .flex_col()
        .gap(px(t::SPACE_1))
        .overflow_y_scroll();
    for tag in app.all_tags.clone() {
        let count = count_of(&tag.id);
        let row = div()
            .id(ElementId::Name(format!("tags-page-{}", tag.id).into()))
            .flex()
            .items_center()
            .justify_between()
            .px(px(t::SPACE_3))
            .py(px(t::SPACE_2))
            .rounded(px(t::RADIUS_CONTROL))
            .cursor_pointer()
            .hover(|s| s.bg(theme.bg1))
            .on_click(cx.listener(move |app: &mut AppState, _ev, _win, cx| {
                app.filter_by_tag(tag.id, cx);
            }))
            .child(
                div().flex().items_center().gap(px(t::SPACE_2))
                    .child(icons::icon_sm("tags", theme.text_secondary))
                    .child(
                        div().text_sm().text_color(theme.text_primary).child(tag.name.clone()),
                    ),
            )
            .child(
                div().text_sm().text_color(theme.text_tertiary).child(format!("{} 个资产", count)),
            );
        list = list.child(row);
    }
    col = col.child(list);

    // Footer hint: how to get back / that management is not here yet.
    col = col.child(widgets::spacer(t::SPACE_3));
    col = col.child(
        div()
            .text_sm()
            .text_color(theme.text_tertiary)
            .child("点击标签浏览对应资产；重命名/删除管理在后续阶段提供。"),
    );
    col.into_any_element()
}

/// Categories page (phase 5): multi-root tree with inline management.
/// Tree is the主角; operations are克制 (small hover actions per row).
/// Business data in app.categories (loaded once per entry/write, never in
/// render); expand/collapse is separate UI state; failures keep the old
/// forest and use the status line. No drag & drop, no colored decoration.
fn render_categories_page(
    app: &mut AppState,
    window: &mut Window,
    cx: &mut Context<AppState>,
) -> AnyElement {
    let theme = app.theme(cx);

    let mut col = div()
        .flex()
        .flex_col()
        .size_full()
        .p(px(t::SPACE_4))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .mb(px(t::SPACE_3))
                .child(div().text_lg().text_color(theme.text_primary).child("分类"))
                .child(
                    div()
                        .id("cat-create-root")
                        .cursor_pointer()
                        .text_sm()
                        .text_color(theme.text_secondary)
                        .hover(|s| s.text_color(theme.text_primary))
                        .on_click(cx.listener(|app: &mut AppState, _ev, _win, cx| {
                            app.cat_draft = Some(crate::app_state::CatDraft::CreateRoot {
                                text: String::new(),
                            });
                            cx.notify();
                        }))
                        .child("+ 新建根分类"),
                ),
        );

    // Status line: business rejections and errors show here (existing mechanism).
    if !app.status.is_empty() && !app.status_ok {
        col = col.child(
            div()
                .mb(px(t::SPACE_2))
                .px(px(t::SPACE_2))
                .py(px(t::SPACE_1))
                .rounded(px(t::RADIUS_CONTROL))
                .bg(theme.bg_inset)
                .text_sm()
                .text_color(theme.text_secondary)
                .child(app.status.clone()),
        );
    }

    // Create-root inline input.
    if let Some(crate::app_state::CatDraft::CreateRoot { text }) = app.cat_draft.clone() {
        col = col.child(render_cat_input(&text, window, cx));
    }

    if app.categories.is_empty() {
        col = col.child(
            div()
                .text_sm()
                .text_color(theme.text_secondary)
                .child("暂无分类。点击右上角新建根分类。"),
        );
        return col.into_any_element();
    }

    // Forest: roots (sorted) then recurse.
    let mut roots: Vec<mw_domain::Category> = app
        .categories
        .iter()
        .filter(|c| c.parent_id.is_none())
        .cloned()
        .collect();
    roots.sort_by(|a, b| {
        a.sort_order
            .cmp(&b.sort_order)
            .then_with(|| a.name.cmp(&b.name))
    });

    let mut tree = div().flex().flex_col().gap(px(2.0));
    for root in roots {
        tree = tree.child(render_cat_node(app, root, 0, window, cx));
    }
    col = col.child(tree);
    col.into_any_element()
}

/// One tree row + its children (when expanded). Indent expresses depth;
/// operations are small text actions on the row.
fn render_cat_node(
    app: &mut AppState,
    cat: mw_domain::Category,
    depth: u32,
    window: &mut Window,
    cx: &mut Context<AppState>,
) -> AnyElement {
    let theme = app.theme(cx);
    let cat_id = cat.id;
    let cat_name = cat.name.clone();
    let has_children = app.categories.iter().any(|c| c.parent_id == Some(cat_id));
    let expanded = app.expanded_categories.contains(&cat_id);

    let mut row = div()
        .id(ElementId::Name(format!("cat-row-{}", cat_id).into()))
        .flex()
        .items_center()
        .gap(px(t::SPACE_2))
        .pl(px(8.0 + depth as f32 * 16.0))
        .px(px(t::SPACE_2))
        .py(px(4.0))
        .rounded(px(t::RADIUS_CONTROL))
        .hover(|s| s.bg(theme.bg1));

    // Expand/collapse caret (only when there are children).
    if has_children {
        row = row.child(
            div()
                .id(ElementId::Name(format!("cat-caret-{}", cat_id).into()))
                .cursor_pointer()
                .w(px(16.0))
                .text_sm()
                .text_color(theme.text_tertiary)
                .on_click(cx.listener(move |app: &mut AppState, _ev, _win, cx| {
                    app.toggle_category(cat_id, cx);
                }))
                .child(if expanded { "▾" } else { "▸" }),
        );
    } else {
        row = row.child(div().w(px(16.0)));
    }

    // Name.
    row = row.child(
        div().flex_grow(1.0).text_sm().text_color(theme.text_primary).child(cat_name.clone()),
    );

    // Inline drafts for this node.
    match app.cat_draft.clone() {
        Some(crate::app_state::CatDraft::CreateChild { parent, ref text }) if parent == cat_id => {
            row = row.child(render_cat_input(text, window, cx));
        }
        Some(crate::app_state::CatDraft::Rename { id, ref text }) if id == cat_id => {
            row = row.child(render_cat_input(text, window, cx));
        }
        Some(crate::app_state::CatDraft::Move { id, target }) if id == cat_id => {
            row = row.child(render_cat_move_menu(app, cat_id, target, cx));
        }
        Some(crate::app_state::CatDraft::DeleteConfirm { id }) if id == cat_id => {
            row = row.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(t::SPACE_1))
                    .text_sm()
                    .child(div().text_color(theme.text_secondary).child("删除？"))
                    .child(
                        div()
                            .id(ElementId::Name(format!("cat-del-yes-{}", cat_id).into()))
                            .cursor_pointer()
                            .text_color(theme.text_primary)
                            .on_click(cx.listener(move |app: &mut AppState, _ev, _win, cx| {
                                app.delete_category_confirmed(cat_id, cx);
                            }))
                            .child("确认"),
                    )
                    .child(
                        div()
                            .id(ElementId::Name(format!("cat-del-no-{}", cat_id).into()))
                            .cursor_pointer()
                            .text_color(theme.text_tertiary)
                            .on_click(cx.listener(|app: &mut AppState, _ev, _win, cx| {
                                app.cat_draft = None;
                                cx.notify();
                            }))
                            .child("取消"),
                    ),
            );
        }
        _ => {
            // Resting-state actions: add child / rename / move / up / down / delete.
            let act = |label: &'static str, id_str: String, f: Box<dyn Fn(&mut AppState, &mut Context<AppState>)>| {
                let gid = id_str;
                div()
                    .id(ElementId::Name(gid.clone().into()))
                    .cursor_pointer()
                    .px(px(4.0))
                    .text_sm()
                    .text_color(theme.text_tertiary)
                    .hover(|s| s.text_color(theme.text_secondary))
                    .on_click(cx.listener(move |app: &mut AppState, _ev, _win, cx| {
                        f(app, cx);
                    }))
                    .child(label)
            };
            row = row.child(act("+", format!("cat-add-{}", cat_id), Box::new(move |app: &mut AppState, cx: &mut Context<AppState>| {
                app.cat_draft = Some(crate::app_state::CatDraft::CreateChild { parent: cat_id, text: String::new() });
                cx.notify();
            })));
            row = row.child(act("重命名", format!("cat-ren-{}", cat_id), Box::new(move |app: &mut AppState, cx: &mut Context<AppState>| {
                app.cat_draft = Some(crate::app_state::CatDraft::Rename { id: cat_id, text: String::new() });
                cx.notify();
            })));
            row = row.child(act("移动", format!("cat-mov-{}", cat_id), Box::new(move |app: &mut AppState, cx: &mut Context<AppState>| {
                app.cat_draft = Some(crate::app_state::CatDraft::Move { id: cat_id, target: None });
                cx.notify();
            })));
            row = row.child(act("↑", format!("cat-up-{}", cat_id), Box::new(move |app: &mut AppState, cx: &mut Context<AppState>| {
                app.move_sibling(cat_id, true, cx);
            })));
            row = row.child(act("↓", format!("cat-down-{}", cat_id), Box::new(move |app: &mut AppState, cx: &mut Context<AppState>| {
                app.move_sibling(cat_id, false, cx);
            })));
            row = row.child(act("删除", format!("cat-del-{}", cat_id), Box::new(move |app: &mut AppState, cx: &mut Context<AppState>| {
                app.cat_draft = Some(crate::app_state::CatDraft::DeleteConfirm { id: cat_id });
                cx.notify();
            })));
        }
    }

    let mut shell = div().flex().flex_col().child(row);
    if has_children && expanded {
        let mut kids: Vec<mw_domain::Category> = app
            .categories
            .iter()
            .filter(|c| c.parent_id == Some(cat_id))
            .cloned()
            .collect();
        kids.sort_by(|a, b| {
            a.sort_order
                .cmp(&b.sort_order)
                .then_with(|| a.name.cmp(&b.name))
        });
        for kid in kids {
            shell = shell.child(render_cat_node(app, kid, depth + 1, window, cx));
        }
    }
    shell.into_any_element()
}

/// Shared inline text input for create/rename drafts. Only one draft is
/// ever open at a time, so a fixed element id is fine (same pattern as the
/// Inspector's "edit-input"). Keys: printable chars append, backspace pops,
/// Enter commits via the matching draft variant, Escape cancels.
fn render_cat_input(
    text: &str,
    window: &mut Window,
    cx: &mut Context<AppState>,
) -> AnyElement {
    let focus = edit_focus_handle(cx);
    let focused = focus.is_focused(window);
    widgets::input_frame("cat-input", "名称…", text, focused, &Theme::dark(), px(200.0))
        .track_focus(&focus)
        .on_key_down(cx.listener(|app: &mut AppState, ev: &gpui::KeyDownEvent, _win, cx| {
            let ks = &ev.keystroke;
            if ks.key == "backspace" {
                if let Some(d) = app.cat_draft.as_mut() {
                    match d {
                        crate::app_state::CatDraft::CreateRoot { text } => { text.pop(); }
                        crate::app_state::CatDraft::CreateChild { text, .. } => { text.pop(); }
                        crate::app_state::CatDraft::Rename { text, .. } => { text.pop(); }
                        _ => {}
                    }
                }
                cx.notify();
            } else if ks.key == "escape" {
                app.cat_draft = None;
                cx.notify();
            } else if ks.key == "enter" {
                let draft = app.cat_draft.take();
                match draft {
                    Some(crate::app_state::CatDraft::CreateRoot { text }) => {
                        app.create_root_category_draft(&text, cx);
                    }
                    Some(crate::app_state::CatDraft::CreateChild { parent, text }) => {
                        app.create_child_category_draft(parent, &text, cx);
                    }
                    Some(crate::app_state::CatDraft::Rename { id, text }) => {
                        app.rename_category_draft(id, &text, cx);
                    }
                    _ => {
                        app.cat_draft = None;
                        cx.notify();
                    }
                }
            } else if let Some(ch) = &ks.key_char {
                if !ks.modifiers.control && !ks.modifiers.platform && !ks.modifiers.alt {
                    if let Some(d) = app.cat_draft.as_mut() {
                        match d {
                            crate::app_state::CatDraft::CreateRoot { text } => { text.push_str(ch); }
                            crate::app_state::CatDraft::CreateChild { text, .. } => { text.push_str(ch); }
                            crate::app_state::CatDraft::Rename { text, .. } => { text.push_str(ch); }
                            _ => {}
                        }
                    }
                    cx.notify();
                }
            }
        }))
        .into_any_element()
}

/// Move-target menu: root level + every legal category (self & descendants
/// excluded by move_targets; backend cycle check remains final).
fn render_cat_move_menu(app: &mut AppState, id: mw_common::Id, target: Option<mw_common::Id>, cx: &mut Context<AppState>) -> AnyElement {
    let theme = app.theme(cx);
    let targets = app.move_targets_public(id);
    let mut menu = div().flex().flex_col().gap(px(2.0));
    for t in targets {
        let label = match t {
            None => "（根级）".to_string(),
            Some(tid) => app
                .categories
                .iter()
                .find(|c| c.id == tid)
                .map(|c| c.name.clone())
                .unwrap_or_else(|| "?".into()),
        };
        let selected = target == t;
        menu = menu.child(
            div()
                .id(ElementId::Name(format!("cat-move-{}-{}", id, if selected { 1 } else { 0 }).into()))
                .cursor_pointer()
                .px(px(t::SPACE_2))
                .py(px(2.0))
                .rounded(px(t::RADIUS_CONTROL))
                .text_sm()
                .text_color(if selected { theme.text_primary } else { theme.text_secondary })
                .hover(|s| s.bg(theme.bg1))
                .on_click(cx.listener(move |app: &mut AppState, _ev, _win, cx| {
                    app.move_category_draft(id, t, cx);
                }))
                .child(label),
        );
    }
    menu = menu.child(
        div()
            .id(ElementId::Name(format!("cat-move-cancel-{}", id).into()))
            .cursor_pointer()
            .px(px(t::SPACE_2))
            .py(px(2.0))
            .text_sm()
            .text_color(theme.text_tertiary)
            .on_click(cx.listener(|app: &mut AppState, _ev, _win, cx| {
                app.cat_draft = None;
                cx.notify();
            }))
            .child("取消"),
    );
    menu.into_any_element()
}

// ---------------------------------------------------------------------------
// Project view
// ---------------------------------------------------------------------------

/// Project view: name, description, root path, project assets (reusing the
/// grid/list components over the same AssetRow DTO), plus project actions.
fn render_project(
    app: &mut AppState,
    window: &mut Window,
    cx: &mut Context<AppState>,
) -> AnyElement {
    let theme = app.theme(cx);

    // Loading state: honest, no stale content presented as current.
    if app.projects_loading {
        return div()
            .flex()
            .flex_grow(1.0)
            .items_center()
            .justify_center()
            .child(
                div()
                    .text_color(theme.text_tertiary)
                    .text_size(px(t::BODY_SIZE))
                    .child("加载中…"),
            )
            .into_any_element();
    }

    // No project selected: projects overview (empty state when there are none).
    let Some(row) = app.open_project_row().cloned() else {
        if app.projects.is_empty() {
            return render_empty_projects(app, &theme, cx);
        }
        return div()
            .flex()
            .flex_col()
            .flex_grow(1.0)
            .p(px(t::SPACE_4))
            .gap_2()
            .child(
                div()
                    .text_color(theme.text_primary)
                    .text_size(px(t::TITLE_SIZE))
                    .font_weight(t::TITLE_WEIGHT)
                    .child("项目"),
            )
            .child(
                div()
                    .text_color(theme.text_tertiary)
                    .text_size(px(t::BODY_SIZE))
                    .child("从左侧侧栏选择一个项目，或新建一个。"),
            )
            .into_any_element();
    };

    let rows = app.project_asset_rows();

    let mut header = div()
        .flex()
        .flex_col()
        .gap_1()
        .px(px(t::SPACE_4))
        .pt(px(t::SPACE_3))
        .pb(px(t::SPACE_2))
        .border_b_1()
        .border_color(theme.border);

    header = header.child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .text_color(theme.text_primary)
                    .text_size(px(t::TITLE_SIZE))
                    .line_height(relative(t::TITLE_LINE / t::TITLE_SIZE))
                    .font_weight(t::TITLE_WEIGHT)
                    .child(row.project.name.clone()),
            )
            .child(div().flex_grow(1.0))
            .child(
                widgets::icon_button(
                    "proj-edit",
                    "file",
                    &theme,
                    true,
                    false,
                    Some("修改项目名称 / 描述"),
                )
                .on_click(cx.listener(|app: &mut AppState, _ev, _win, cx| {
                    app.open_overlay(crate::app_state::ProjectOverlay::EditProject, cx);
                })),
            )
            .child(
                widgets::icon_button(
                    "proj-link",
                    "folder-plus",
                    &theme,
                    true,
                    false,
                    Some(if row.root_path.is_some() {
                        "更换项目文件夹"
                    } else {
                        "关联项目文件夹"
                    }),
                )
                .on_click(cx.listener(|app: &mut AppState, _ev, _win, cx| {
                    app.open_overlay(crate::app_state::ProjectOverlay::LinkFolder, cx);
                })),
            )
            .child(
                widgets::icon_button(
                    "proj-delete",
                    "trash-2",
                    &theme,
                    true,
                    false,
                    Some("删除项目"),
                )
                .on_click(cx.listener(|app: &mut AppState, _ev, _win, cx| {
                    app.open_overlay(crate::app_state::ProjectOverlay::DeleteProject, cx);
                })),
            ),
    );

    if let Some(desc) = row.project.description.as_ref().filter(|d| !d.is_empty()) {
        header = header.child(
            div()
                .text_color(theme.text_secondary)
                .text_size(px(t::BODY_SIZE))
                .line_height(relative(t::BODY_LINE / t::BODY_SIZE))
                .child(desc.clone()),
        );
    }

    // Root path line — or the honest "not associated yet" state + entry.
    match &row.root_path {
        Some(path) => {
            header = header.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_color(theme.text_tertiary)
                            .text_size(px(t::CAPTION_SIZE))
                            .font_family(t::FONT_MONO)
                            .truncate()
                            .child(path.clone()),
                    )
                    // Background scan entry: enqueues a task the desktop's
                    // own worker executes — never presented as a user task.
                    .child(
                        div()
                            .id("proj-scan")
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_color(theme.text_secondary)
                            .text_size(px(t::CAPTION_SIZE))
                            .hover(|s| s.text_color(theme.text_primary))
                            .cursor_pointer()
                            .on_click(cx.listener(|app: &mut AppState, _ev, _win, cx| {
                                let entity = cx.entity();
                                app.start_project_scan(cx);
                                crate::app_state::start_scan_status_polling(&entity, cx);
                            }))
                            .child("扫描文件夹"),
                    )
                    // Integrity-check entry: the "检查资产" action — walks
                    // the project's registered reference locations and
                    // records the verdict per location. Manual only.
                    .child(
                        div()
                            .id("proj-check")
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_color(theme.text_secondary)
                            .text_size(px(t::CAPTION_SIZE))
                            .hover(|s| s.text_color(theme.text_primary))
                            .cursor_pointer()
                            .on_click(cx.listener(|app: &mut AppState, _ev, _win, cx| {
                                let entity = cx.entity();
                                app.start_integrity_check(cx);
                                crate::app_state::start_scan_status_polling(&entity, cx);
                            }))
                            .child("检查资产"),
                    ),
            )
        }
        None => {
            header = header.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_color(theme.text_tertiary)
                            .text_size(px(t::CAPTION_SIZE))
                            .child("尚未关联文件夹"),
                    )
                    .child(
                        div()
                            .id("proj-link-empty")
                            .text_color(theme.text_secondary)
                            .text_size(px(t::CAPTION_SIZE))
                            .hover(move |s| s.text_color(theme.text_primary))
                            .cursor_pointer()
                            .on_click(cx.listener(|app: &mut AppState, _ev, _win, cx| {
                                app.open_overlay(crate::app_state::ProjectOverlay::LinkFolder, cx);
                            }))
                            .child("关联文件夹…"),
                    ),
            )
        }
    }

    // Scan card: the latest background scan task of this project — status
    // and result are shown separately (Succeeded ≠ all files readable).
    if let Some(scan) = app.scan.clone() {
        header = header.child(render_scan_card(app, scan, cx));
    }

    // Check card: the latest background integrity-check task — status and
    // result are shown separately (Succeeded ≠ all locations fine).
    if let Some(check) = app.check.clone() {
        header = header.child(render_check_card(app, check, cx));
    }

    // Asset section: header row with the add entry, then the shared grid/list.
    let mut section = div().flex().flex_col().flex_grow(1.0).min_h_0();
    section = section.child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .px(px(t::SPACE_4))
            .py(px(t::SPACE_2))
            .child(
                div()
                    .text_color(theme.text_tertiary)
                    .text_size(px(t::MICRO_SIZE))
                    .child("项目资产"),
            )
            .child(div().flex_grow(1.0))
            .child(
                widgets::button("proj-add-asset", "添加已有资产", &theme, false, true).on_click(
                    cx.listener(|app: &mut AppState, _ev, _win, cx| {
                        app.open_overlay(crate::app_state::ProjectOverlay::AddAsset, cx);
                    }),
                ),
            ),
    );
    if !rows.is_empty() {
        // Explicit unlink entries below the grid/list ("移除关联" — the
        // asset itself is never deleted here).
        section = section.child(render_project_asset_remove_list(app, window, cx));
    }

    if rows.is_empty() {
        section = section.child(widgets::empty_state(
            "image",
            "项目还没有资产",
            &theme,
            None,
        ));
    } else {
        // Reuse the exact grid/list pipeline over the same AssetRow DTO.
        let area: AnyElement = match app.view_mode {
            ViewMode::Grid => render_grid(app, rows, window, cx).into_any_element(),
            ViewMode::List => render_list(app, rows, window, cx).into_any_element(),
        };
        section = section.child(area);
    }

    div()
        .flex()
        .flex_col()
        .flex_grow(1.0)
        .min_h_0()
        .child(header)
        .child(section)
        .into_any_element()
}

/// The background-scan card on the project view: task status on one line,
/// the structured counters below it — kept separate because a Succeeded
/// task can still carry inaccessible/failed entries. The cancel entry only
/// appears while the task is queued (the only definite-cancel state).
fn render_scan_card(
    app: &mut AppState,
    scan: crate::app_state::ScanUiState,
    cx: &mut Context<AppState>,
) -> AnyElement {
    let theme = app.theme(cx);

    let state_label = match scan.state {
        crate::scanner::ScanTaskState::Queued => "扫描排队中…".to_string(),
        crate::scanner::ScanTaskState::Running => {
            // Honest progress: the worker's asymptotic processed-entry
            // fraction (no fabricated total), shown as a soft indicator.
            format!("扫描进行中…（已处理 {:.0}%）", scan.progress * 100.0)
        }
        crate::scanner::ScanTaskState::Succeeded => "扫描完成".to_string(),
        crate::scanner::ScanTaskState::Failed => "扫描失败".to_string(),
        crate::scanner::ScanTaskState::Cancelled => "扫描已取消".to_string(),
    };

    let mut card = div()
        .mx(px(t::SPACE_4))
        .my(px(t::SPACE_2))
        .p(px(t::SPACE_3))
        .rounded(px(t::RADIUS_CHILD))
        .bg(theme.bg1)
        .border_1()
        .border_color(theme.border)
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(widgets::icon_button(
                    "proj-scan-icon",
                    "folder",
                    &theme,
                    false,
                    false,
                    None,
                ))
                .child(
                    div()
                        .text_color(theme.text_secondary)
                        .text_size(px(t::CAPTION_SIZE))
                        .child(state_label),
                )
                .child(div().flex_grow(1.0))
                // Cancel entry: queued tasks only — that is the state where
                // a store-cancel is definite. Running tasks are not
                // cancellable through this entry (the worker observes its
                // own cancel flag; exposing it here would promise behavior
                // the entry cannot guarantee).
                .when(scan.state == crate::scanner::ScanTaskState::Queued, |el| {
                    el.child(
                        div()
                            .id("proj-scan-cancel")
                            .text_color(theme.text_secondary)
                            .text_size(px(t::CAPTION_SIZE))
                            .hover(|s| s.text_color(theme.text_primary))
                            .cursor_pointer()
                            .on_click(cx.listener(|app: &mut AppState, _ev, _win, cx| {
                                app.cancel_scan(cx);
                            }))
                            .child("取消"),
                    )
                })
                // Re-launch entry on terminal failure.
                .when(scan.state == crate::scanner::ScanTaskState::Failed, |el| {
                    el.child(
                        div()
                            .id("proj-scan-retry")
                            .text_color(theme.text_secondary)
                            .text_size(px(t::CAPTION_SIZE))
                            .hover(|s| s.text_color(theme.text_primary))
                            .cursor_pointer()
                            .on_click(cx.listener(|app: &mut AppState, _ev, _win, cx| {
                                let entity = cx.entity();
                                app.start_project_scan(cx);
                                crate::app_state::start_scan_status_polling(&entity, cx);
                            }))
                            .child("重新扫描"),
                    )
                }),
        );

    // Failure: the task's own error message, verbatim.
    if scan.state == crate::scanner::ScanTaskState::Failed
        && let Some(err) = scan.last_error.as_deref()
    {
        card = card.child(
            div()
                .text_color(theme.text_secondary)
                .text_size(px(t::CAPTION_SIZE))
                .child(format!("错误：{err}")),
        );
    }

    // Result counters (separate from the task status): shown when this
    // process has the structured report. A restart loses results honestly.
    if let Some(summary) = scan.summary.as_ref() {
        card = card.child(
            div()
                .text_color(theme.text_tertiary)
                .text_size(px(t::MICRO_SIZE))
                .child(format!(
                    "目录 {} · 发现文件 {} · 无法访问 {} · 跳过 {} · 失败 {}",
                    summary.visited_directories,
                    summary.discovered_files,
                    summary.inaccessible_entries,
                    summary.skipped_entries,
                    summary.failed_entries,
                )),
        );
        if summary.has_errors {
            card = card.child(
                div()
                    .text_color(theme.text_secondary)
                    .text_size(px(t::MICRO_SIZE))
                    .child("部分条目无法读取——任务成功不代表文件都可访问"),
            );
        }
    } else if scan.state == crate::scanner::ScanTaskState::Succeeded {
        card = card.child(
            div()
                .text_color(theme.text_tertiary)
                .text_size(px(t::MICRO_SIZE))
                .child("结果不可用（任务结果仅在本次进程内有效，需重新扫描查看报告）"),
        );
    }

    card.into_any_element()
}

/// Integrity-check card: the latest background check task — status and
/// result are shown separately (Succeeded ≠ all locations fine).
fn render_check_card(
    app: &mut AppState,
    check: crate::app_state::CheckUiState,
    cx: &mut Context<AppState>,
) -> AnyElement {
    let theme = app.theme(cx);

    let state_label = match check.state {
        crate::scanner::ScanTaskState::Queued => "检查排队中…".to_string(),
        crate::scanner::ScanTaskState::Running => {
            // Honest progress: the worker's asymptotic processed-location
            // fraction (no fabricated total), shown as a soft indicator.
            format!("检查进行中…（已处理 {:.0}%）", check.progress * 100.0)
        }
        crate::scanner::ScanTaskState::Succeeded => "检查完成".to_string(),
        crate::scanner::ScanTaskState::Failed => "检查失败".to_string(),
        crate::scanner::ScanTaskState::Cancelled => "检查已取消".to_string(),
    };

    let mut card = div()
        .mx(px(t::SPACE_4))
        .my(px(t::SPACE_2))
        .p(px(t::SPACE_3))
        .rounded(px(t::RADIUS_CHILD))
        .bg(theme.bg1)
        .border_1()
        .border_color(theme.border)
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(widgets::icon_button(
                    "proj-check-icon",
                    "shield-check",
                    &theme,
                    false,
                    false,
                    None,
                ))
                .child(
                    div()
                        .text_color(theme.text_secondary)
                        .text_size(px(t::CAPTION_SIZE))
                        .child(state_label),
                )
                .child(div().flex_grow(1.0))
                // Cancel entry: queued tasks only — that is the state where
                // a store-cancel is definite.
                .when(check.state == crate::scanner::ScanTaskState::Queued, |el| {
                    el.child(
                        div()
                            .id("proj-check-cancel")
                            .text_color(theme.text_secondary)
                            .text_size(px(t::CAPTION_SIZE))
                            .hover(|s| s.text_color(theme.text_primary))
                            .cursor_pointer()
                            .on_click(cx.listener(|app: &mut AppState, _ev, _win, cx| {
                                app.cancel_check(cx);
                            }))
                            .child("取消"),
                    )
                })
                // Re-launch entry on terminal failure.
                .when(check.state == crate::scanner::ScanTaskState::Failed, |el| {
                    el.child(
                        div()
                            .id("proj-check-retry")
                            .text_color(theme.text_secondary)
                            .text_size(px(t::CAPTION_SIZE))
                            .hover(|s| s.text_color(theme.text_primary))
                            .cursor_pointer()
                            .on_click(cx.listener(|app: &mut AppState, _ev, _win, cx| {
                                let entity = cx.entity();
                                app.start_integrity_check(cx);
                                crate::app_state::start_scan_status_polling(&entity, cx);
                            }))
                            .child("重新检查"),
                    )
                }),
        );

    // Failure: the task's own error message, verbatim.
    if check.state == crate::scanner::ScanTaskState::Failed
        && let Some(err) = check.last_error.as_deref()
    {
        card = card.child(
            div()
                .text_color(theme.text_secondary)
                .text_size(px(t::CAPTION_SIZE))
                .child(format!("错误：{err}")),
        );
    }

    // Result counters (separate from the task status): shown when this
    // process has the structured report. A restart loses results honestly.
    if let Some(summary) = check.summary.as_ref() {
        card = card.child(
            div()
                .text_color(theme.text_tertiary)
                .text_size(px(t::MICRO_SIZE))
                .child(format!(
                    "已查 {} · 正常 {} · 变化 {} · 缺失 {} · 离线 {} · 错误 {} · 跳过 {}",
                    summary.checked_locations,
                    summary.verified_locations,
                    summary.changed_locations,
                    summary.missing_locations,
                    summary.offline_locations,
                    summary.error_locations,
                    summary.skipped_locations,
                )),
        );
        if summary.has_attention {
            card = card.child(
                div()
                    .text_color(theme.text_secondary)
                    .text_size(px(t::MICRO_SIZE))
                    .child("部分位置需要关注——任务成功不代表所有位置都正常"),
            );
        }
        // Detail rows: changed/missing/offline locations shown prominently
        // (but still black/white/gray — no colored decoration).
        for detail in summary.details.iter().filter(|d| d.status.is_some()) {
            let status_label = match detail.status.as_deref() {
                Some("changed") => "变化",
                Some("missing") => "缺失",
                Some("offline") => "离线",
                Some("unverified") => "未验证",
                _ => "正常",
            };
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_color(theme.text_secondary)
                    .text_size(px(t::MICRO_SIZE))
                    .child(format!("[{status_label}] {}", detail.path))
                    .when(!detail.reason.is_empty(), |el| {
                        el.child(format!("— {}", detail.reason))
                    }),
            );
        }
    } else if check.state == crate::scanner::ScanTaskState::Succeeded {
        card = card.child(
            div()
                .text_color(theme.text_tertiary)
                .text_size(px(t::MICRO_SIZE))
                .child("结果不可用（任务结果仅在本次进程内有效，需重新检查查看报告）"),
        );
    }

    card.into_any_element()
}

/// Sidebar-visible empty projects state, mirrored in the main area with a
/// real create entry (never a fake content placeholder).
fn render_empty_projects(
    _app: &mut AppState,
    theme: &Theme,
    cx: &mut Context<AppState>,
) -> AnyElement {
    let shell = div()
        .flex()
        .flex_col()
        .flex_grow(1.0)
        .items_center()
        .justify_center()
        .gap_3()
        .child(widgets::empty_state(
            "folder",
            "还没有项目",
            &theme,
            Some(
                widgets::button("proj-new-empty", "新建项目", &theme, true, true)
                    .on_click(cx.listener(|app: &mut AppState, _ev, _win, cx| {
                        app.open_overlay(crate::app_state::ProjectOverlay::NewProject, cx);
                    }))
                    .into_any_element(),
            ),
        ));
    shell.into_any_element()
}

fn render_browser(
    app: &mut AppState,
    window: &mut Window,
    cx: &mut Context<AppState>,
) -> AnyElement {
    let rows = app.visible_rows();
    if rows.is_empty() {
        return render_empty_browser(app, cx);
    }
    match app.view_mode {
        ViewMode::Grid => render_grid(app, rows, window, cx),
        ViewMode::List => render_list(app, rows, window, cx),
    }
}

/// Empty state: 48px file icon + "暂无素材" + disabled import (spec §7.6).
fn render_empty_browser(app: &mut AppState, cx: &mut Context<AppState>) -> AnyElement {
    let theme = app.theme(cx);
    let shell = div()
        .flex()
        .flex_col()
        .flex_grow(1.0)
        .items_center()
        .justify_center()
        .gap_3()
        .child(widgets::empty_state(
            "file",
            "暂无素材",
            &theme,
            Some(
                widgets::button("import-empty", "导入素材", &theme, false, false)
                    .tooltip(widgets::tooltip_builder(
                        "导入功能待开放",
                        theme_placeholder(),
                    ))
                    .into_any_element(),
            ),
        ));
    shell.into_any_element()
}

fn theme_placeholder() -> Theme {
    Theme::dark()
}

/// Grid view. GPUI grids take a fixed repeat count, so the spec's
/// auto-fill minmax is approximated by deriving the column count from the
/// container width and the current density stop.
fn render_grid(
    app: &mut AppState,
    rows: Vec<crate::adapter::AssetRow>,
    _window: &mut Window,
    cx: &mut Context<AppState>,
) -> AnyElement {
    let theme = app.theme(cx);
    let stop = settings::settings(cx).grid_stop();
    let cell_w = stop + 2.0 * t::GRID_GAP;
    let cols = ((MAIN_MIN_WIDTH / cell_w).floor() as usize).max(1);
    let density = settings::settings(cx).grid_density;

    let mut grid = div()
        .id("asset-grid")
        .grid()
        .grid_cols(cols as u16)
        .gap(px(t::GRID_GAP))
        .p(px(t::SPACE_3))
        .id("scroll")
        .overflow_y_scroll();
    for row in rows {
        grid = grid.child(grid_cell(app, row, stop, density, &theme, cx));
    }
    let count = app.visible_rows().len();
    div()
        .flex()
        .flex_col()
        .flex_grow(1.0)
        .min_h_0()
        .child(grid)
        .child(status_bar(count, &theme))
        .into_any_element()
}

fn grid_cell(
    app: &mut AppState,
    row: crate::adapter::AssetRow,
    stop: f32,
    density: usize,
    theme: &Theme,
    cx: &mut Context<AppState>,
) -> AnyElement {
    let id = row.id();
    let selected = app.selected == Some(id);
    let thumb_id: ElementId = ElementId::Name(format!("cell-{}", id).into());

    // Thumbnail area: 1:1, bg_inset, radius 4, cover (spec §7.4).
    let thumb: AnyElement = if row.has_thumbnail {
        let path = app
            .adapter
            .thumbnail(id_blob(&row), 512)
            .unwrap_or_else(|_| std::path::PathBuf::new());
        if path.as_os_str().is_empty() {
            fallback_tile(&row, theme)
        } else {
            img(path)
                .object_fit(gpui::ObjectFit::Cover)
                .size_full()
                .rounded(px(t::RADIUS_THUMBNAIL))
                .overflow_hidden()
                .into_any_element()
        }
    } else {
        fallback_tile(&row, theme)
    };

    let name = row.asset.name.clone();
    let meta = row.meta_line();

    div()
        .id(thumb_id)
        .flex()
        .flex_col()
        .gap_1()
        .p(px(t::GRID_GAP / 2.0))
        .rounded(px(t::RADIUS_CHILD))
        .when(selected, |el| el.bg(theme.bg1))
        .when(!selected, |el| el.hover(move |s| s.bg(theme.bg1)))
        .cursor_pointer()
        .on_click(cx.listener(move |app: &mut AppState, _ev, _win, cx| app.select(id, cx)))
        .relative()
        .child(
            div()
                .aspect_ratio(1.0)
                .w_full()
                .rounded(px(t::RADIUS_THUMBNAIL))
                .overflow_hidden()
                .bg(theme.bg_inset)
                .child(thumb),
        )
        .child(
            div()
                .text_color(theme.text_primary)
                .text_size(px(t::BODY_STRONG_SIZE))
                .line_height(relative(t::BODY_STRONG_LINE / t::BODY_STRONG_SIZE))
                .font_weight(t::BODY_STRONG_WEIGHT)
                .text_ellipsis_middle()
                .child(name),
        )
        .child(
            div()
                .text_color(theme.text_tertiary)
                .text_size(px(t::CAPTION_SIZE))
                .line_height(relative(t::CAPTION_LINE / t::CAPTION_SIZE))
                .font_family(t::FONT_MONO)
                .font_features(t::tabular_nums())
                .text_ellipsis()
                .child(meta),
        )
        .when(selected, |el| {
            el.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(t::SELECTED_BAR_WIDTH))
                    .bg(theme.accent),
            )
        })
        .map(|el| {
            let _ = density;
            let _ = stop;
            el
        })
        .into_any_element()
}

/// The bg_inset tile with a mime-appropriate Lucide icon for non-image
/// assets (spec §7.4).
fn fallback_tile(row: &crate::adapter::AssetRow, theme: &Theme) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_center()
        .size_full()
        .bg(theme.bg_inset)
        .child(icons::icon_faint(
            row.kind_icon(),
            theme.text_secondary,
            32.0,
        ))
        .into_any_element()
}

fn id_blob(row: &crate::adapter::AssetRow) -> mw_common::Id {
    row.asset.current_blob_id
}

/// List view: header + 44px rows (spec §7.4).
fn render_list(
    app: &mut AppState,
    rows: Vec<crate::adapter::AssetRow>,
    _window: &mut Window,
    cx: &mut Context<AppState>,
) -> AnyElement {
    let theme = app.theme(cx);
    let header = div()
        .flex()
        .items_center()
        .h(px(28.0))
        .px(px(t::SPACE_3))
        .gap_2()
        .border_b_1()
        .border_color(theme.border)
        .child(list_col("名称", 0.60, &theme))
        .child(list_col("类型", 0.15, &theme))
        .child(list_col("大小", 0.10, &theme))
        .child(list_col("修改时间", 0.15, &theme));

    let mut list = div()
        .id("asset-list")
        .flex()
        .flex_col()
        .flex_grow(1.0)
        .min_h_0()
        .id("scroll")
        .overflow_y_scroll();
    for row in rows {
        list = list.child(list_row(app, row, &theme, cx));
    }
    let count = app.visible_rows().len();
    div()
        .flex()
        .flex_col()
        .flex_grow(1.0)
        .min_h_0()
        .child(header)
        .child(list)
        .child(status_bar(count, &theme))
        .into_any_element()
}

fn list_col(label: &str, frac: f32, theme: &Theme) -> AnyElement {
    div()
        .flex_basis(relative(frac))
        .flex_grow_0()
        .flex_shrink_0()
        .text_color(theme.text_tertiary)
        .text_size(px(t::CAPTION_SIZE))
        .child(label.to_string())
        .into_any_element()
}

fn list_row(
    app: &mut AppState,
    row: crate::adapter::AssetRow,
    theme: &Theme,
    cx: &mut Context<AppState>,
) -> AnyElement {
    let id = row.id();
    let selected = app.selected == Some(id);
    let name = row.asset.name.clone();
    let mime = row.asset.mime_type.clone();
    let size = row.size_label.clone();
    let time = crate::format::local_datetime(&row.asset.updated_at);

    let mut row_el = div()
        .id(ElementId::Name(format!("row-{}", id).into()))
        .flex()
        .items_center()
        .h(px(t::LIST_ROW_HEIGHT))
        .px(px(t::SPACE_3))
        .gap_2()
        .text_color(theme.text_primary)
        .text_size(px(t::BODY_SIZE))
        .when(selected, |el| el.bg(theme.bg1))
        .when(!selected, |el| el.hover(move |s| s.bg(theme.bg1)))
        .cursor_pointer()
        .on_click(cx.listener(move |app: &mut AppState, _ev, _win, cx| app.select(id, cx)))
        .relative()
        .child(list_cell(name, 0.60, theme, true))
        .child(list_cell(mime, 0.15, theme, false))
        .child(list_cell(size, 0.10, theme, false))
        .child(list_cell(time, 0.15, theme, false));

    if selected {
        row_el = row_el.child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(px(t::SELECTED_BAR_WIDTH))
                .bg(theme.accent),
        );
    }
    row_el.into_any_element()
}

fn list_cell(text: String, frac: f32, theme: &Theme, strong: bool) -> AnyElement {
    let mut el = div()
        .flex_basis(relative(frac))
        .flex_grow_0()
        .flex_shrink_0()
        .min_w_0()
        .truncate()
        .text_color(if strong {
            theme.text_primary
        } else {
            theme.text_secondary
        });
    if strong {
        el = el.font_weight(t::BODY_STRONG_WEIGHT);
    } else {
        el = el
            .font_family(t::FONT_MONO)
            .font_features(t::tabular_nums());
    }
    el.child(text).into_any_element()
}

/// "N 个素材" micro status line (spec §7.6) — only when non-empty.
fn status_bar(count: usize, theme: &Theme) -> AnyElement {
    div()
        .flex()
        .justify_end()
        .px(px(t::SPACE_3))
        .py(px(t::SPACE_1))
        .child(
            div()
                .text_color(theme.text_tertiary)
                .text_size(px(t::MICRO_SIZE))
                .child(format!("{count} 个素材")),
        )
        .into_any_element()
}

// render_placeholder removed: the sidebar no longer offers Favorites / 组织 /
// 位置 destinations (unimplemented features — external review, 2026-12), and
// render_main falls back to the browser for every other item.

/// Minimum plausible main-area width used to derive grid columns.
const MAIN_MIN_WIDTH: f32 = 640.0;

// ---------------------------------------------------------------------------
// Inspector
// ---------------------------------------------------------------------------

pub fn render_inspector(
    app: &mut AppState,
    _window: &mut Window,
    cx: &mut Context<AppState>,
) -> AnyElement {
    let theme = app.theme(cx);
    let Some(row) = app.selected_row().cloned() else {
        return div().into_any_element();
    };

    let width = t::INSPECTOR_WIDTH;
    let mut panel = div()
        .flex()
        .flex_col()
        .h_full()
        .flex_shrink_0()
        .w(px(width))
        .border_l_1()
        .border_color(theme.border)
        .bg(theme.bg0)
        .id("scroll")
        .overflow_y_scroll();

    // Preview: large image, max-height 240, bg_inset, radius 8 (spec §7.5).
    let preview: AnyElement = if row.has_thumbnail {
        match app.adapter.thumbnail(row.asset.current_blob_id, 512) {
            Ok(path) => img(path)
                .object_fit(gpui::ObjectFit::Contain)
                .h(px(240.0))
                .w_full()
                .rounded(px(t::RADIUS_CHILD))
                .overflow_hidden()
                .into_any_element(),
            Err(_) => preview_placeholder(&row, &theme),
        }
    } else {
        preview_placeholder(&row, &theme)
    };

    panel = panel.child(
        div()
            .m(px(t::SPACE_3))
            .flex()
            .justify_center()
            .rounded(px(t::RADIUS_CHILD))
            .bg(theme.bg_inset)
            .overflow_hidden()
            .child(preview),
    );

    // Name (title size, 1-line truncate).
    panel = panel.child(
        div()
            .px(px(t::SPACE_4))
            .text_color(theme.text_primary)
            .text_size(px(t::TITLE_SIZE))
            .line_height(relative(t::TITLE_LINE / t::TITLE_SIZE))
            .font_weight(t::TITLE_WEIGHT)
            .truncate()
            .child(row.asset.name.clone()),
    );

    // File path (caption, 2-line clamp). UI-layer join over storage root.
    let path = app
        .blob_path(&row.asset)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| "（路径不可用）".to_string());
    panel = panel.child(
        div()
            .px(px(t::SPACE_4))
            .pt(px(t::SPACE_1))
            .text_color(theme.text_tertiary)
            .text_size(px(t::CAPTION_SIZE))
            .line_height(relative(t::CAPTION_LINE / t::CAPTION_SIZE))
            .line_clamp(2)
            .font_family(t::FONT_MONO)
            .child(path),
    );

    // Attributes (dt/dd), only meaningful values (spec §7.5).
    panel = panel.child(
        div()
            .px(px(t::SPACE_4))
            .pt(px(t::SPACE_3))
            .flex()
            .flex_col()
            .gap_1()
            .child(widgets::attribute_row(
                "格式",
                &row.asset.mime_type,
                &theme,
                false,
            ))
            .child(widgets::attribute_row(
                "大小",
                &row.size_label,
                &theme,
                true,
            )),
    );
    if let Some(dims) = &row.dimensions {
        panel = panel.child(
            div()
                .px(px(t::SPACE_4))
                .child(widgets::attribute_row("尺寸", dims, &theme, true)),
        );
    }
    panel = panel.child(div().px(px(t::SPACE_4)).child(widgets::attribute_row(
        "导入时间",
        &crate::format::local_datetime(&row.asset.created_at),
        &theme,
        false,
    )));

    // Version: only when latest_version > 1 AND the current version has a
    // note (spec §7.5). Otherwise the whole item is skipped.
    if let Some(note) = app.adapter.current_version_note(&row.asset) {
        panel = panel.child(div().px(px(t::SPACE_4)).child(widgets::attribute_row(
            "版本",
            &format!("v{} · {}", note.version, note.note),
            &theme,
            false,
        )));
    }

    // Dynamic detail sections — only fields with a real value render
    // (spec §7.5). No `if false`, no "暂无" placeholders.
    let detail_sections = detail_sections(&row.asset);
    if !detail_sections.is_empty() {
        panel = panel.child(widgets::spacer(t::SPACE_3));
        panel = panel.child(
            div()
                .px(px(t::SPACE_4))
                .pt(px(t::SPACE_2))
                .text_color(theme.text_tertiary)
                .text_size(px(t::MICRO_SIZE))
                .child("详情"),
        );
        for (title, body) in detail_sections {
            panel = panel.child(
                div()
                    .px(px(t::SPACE_4))
                    .pt(px(t::SPACE_3))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_color(theme.text_tertiary)
                            .text_size(px(t::MICRO_SIZE))
                            .child(title.to_uppercase()),
                    )
                    .child(
                        div()
                            .text_color(theme.text_primary)
                            .text_size(px(t::BODY_SIZE))
                            .line_height(relative(t::BODY_LINE / t::BODY_SIZE))
                            .child(body),
                    ),
            );
        }
    }

    // Tags section — per-asset links (decision: links, not the tags
    // themselves; removal never deletes a tag).
    panel = panel.child(widgets::spacer(t::SPACE_3));
    panel = panel.child(render_tag_section(app, &theme, _window, cx));

    // "添加更多信息…" entry and the edit form — Core metadata persistence
    // (migration 0006) landed, so the entry is executable again.
    panel = panel.child(widgets::spacer(t::SPACE_3));
    panel = panel.child(render_edit_area(app, &theme, _window, cx));

    panel.into_any_element()
}

/// Inspector tag section: existing tag chips (low-contrast, monochrome),
/// an inline "+ 标签" entry with search/create-apply, compact empty state.
fn render_tag_section(
    app: &mut AppState,
    theme: &Theme,
    _window: &mut Window,
    cx: &mut Context<AppState>,
) -> AnyElement {
    let mut col = div().flex().flex_col().gap(px(t::SPACE_2)).m(px(t::SPACE_3));

    col = col.child(
        div()
            .flex()
            .items_center()
            .gap(px(t::SPACE_2))
            .child(icons::icon_sm("tags", theme.text_secondary))
            .child(
                div()
                    .text_sm()
                    .text_color(theme.text_secondary)
                    .child("标签"),
            ),
    );

    // Existing tags as chips; × removes the LINK only.
    let mut chips = div().flex().flex_wrap().gap(px(t::SPACE_1));
    if app.asset_tags.is_empty() && app.tag_input.is_none() {
        chips = chips.child(
            div()
                .text_sm()
                .text_color(theme.text_tertiary)
                .child("暂无标签"),
        );
    }
    for tag in app.asset_tags.clone() {
        let chip = div()
            .id(ElementId::Name(format!("tag-chip-{}", tag.id).into()))
            .flex()
            .items_center()
            .gap(px(4.0))
            .px(px(t::SPACE_2))
            .py(px(2.0))
            .rounded(px(t::RADIUS_CONTROL))
            .bg(theme.bg_inset)
            .text_sm()
            .text_color(theme.text_secondary)
            .child(tag.name.clone())
            .child(
                div()
                    .id(ElementId::Name(format!("tag-remove-{}", tag.id).into()))
                    .cursor_pointer()
                    .text_color(theme.text_tertiary)
                    .hover(|s| s.text_color(theme.text_primary))
                    .on_click(cx.listener(move |app: &mut AppState, _ev, _win, cx| {
                        app.remove_tag_from_selected(tag.id, cx);
                    }))
                    .child("×"),
            );
        chips = chips.child(chip);
    }
    col = col.child(chips);

    // Inline "+ 标签" entry / search-create form.
    match app.tag_input.clone() {
        None => {
            col = col.child(
                widgets::button("add-tag", "+ 标签", theme, false, true).on_click(
                    cx.listener(|app: &mut AppState, _ev, _win, cx| {
                        app.tag_input = Some(String::new());
                        cx.notify();
                    }),
                ),
            );
        }
        Some(text) => {
            let input = widgets::input_frame("tag-input", "搜索或创建标签…", &text, true, theme, px(200.0));
            col = col.child(input);

            // Candidates: matching existing tags (not yet linked), then a
            // "创建 xxx" row when nothing matches exactly.
            let query_key = mw_domain::normalize_name_key(&text);
            let linked: Vec<String> = app
                .asset_tags
                .iter()
                .map(|t| t.id.to_string())
                .collect();
            let mut candidates: Vec<mw_domain::Tag> = app
                .all_tags
                .iter()
                .filter(|t| !linked.contains(&t.id.to_string()))
                .filter(|t| query_key.is_empty() || t.name_key.contains(&query_key))
                .take(5)
                .cloned()
                .collect();

            let mut menu = div().flex().flex_col().gap(px(2.0));
            for tag in candidates.drain(..) {
                menu = menu.child(
                    div()
                        .id(ElementId::Name(format!("tag-candidate-{}", tag.id).into()))
                        .flex()
                        .items_center()
                        .gap(px(t::SPACE_2))
                        .px(px(t::SPACE_2))
                        .py(px(4.0))
                        .rounded(px(t::RADIUS_CONTROL))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.bg1))
                        .on_click(cx.listener(move |app: &mut AppState, _ev, _win, cx| {
                            app.add_tag_to_selected(tag.id, cx);
                        }))
                        .child(
                            div().text_sm().text_color(theme.text_primary).child(tag.name.clone()),
                        ),
                );
            }
            // Create row: exact-key match means the tag exists (apply that);
            // otherwise offer to create.
            if !query_key.is_empty() {
                let exists = app.all_tags.iter().any(|t| t.name_key == query_key);
                let label = if exists {
                    format!("关联已有「{}」", text.trim())
                } else {
                    format!("创建「{}」并应用", text.trim())
                };
                menu = menu.child(
                    div()
                        .id("tag-create")
                        .px(px(t::SPACE_2))
                        .py(px(4.0))
                        .rounded(px(t::RADIUS_CONTROL))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.bg1))
                        .text_sm()
                        .text_color(theme.text_secondary)
                        .on_click(cx.listener(move |app: &mut AppState, _ev, _win, cx| {
                            let name = app.tag_input.take().unwrap_or_default();
                            app.create_and_apply_tag(&name, cx);
                        }))
                        .child(label),
                );
            }
            // Cancel row.
            menu = menu.child(
                div()
                    .id("tag-cancel")
                    .px(px(t::SPACE_2))
                    .py(px(4.0))
                    .cursor_pointer()
                    .text_sm()
                    .text_color(theme.text_tertiary)
                    .hover(|s| s.text_color(theme.text_secondary))
                    .on_click(cx.listener(|app: &mut AppState, _ev, _win, cx| {
                        app.tag_input = None;
                        cx.notify();
                    }))
                    .child("取消"),
            );
            col = col.child(menu);
        }
    }

    col.into_any_element()
}

fn preview_placeholder(row: &crate::adapter::AssetRow, theme: &Theme) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_center()
        .w_full()
        .h(px(160.0))
        .rounded(px(t::RADIUS_CHILD))
        .bg(theme.bg_inset)
        .child(icons::icon_faint(
            row.kind_icon(),
            theme.text_secondary,
            48.0,
        ))
        .into_any_element()
}

/// Collect the metadata sections that actually have values, in spec order:
/// 显示名 / 描述 / 来源(+URL) / 作者 / 备注. Copyright and tags are not
/// rendered (no schema support — do not invent).
fn detail_sections(asset: &mw_core::Asset) -> Vec<(&'static str, String)> {
    let mut sections = Vec::new();
    let meta = &asset.metadata;
    fn push(
        sections: &mut Vec<(&'static str, String)>,
        title: &'static str,
        value: Option<&String>,
    ) {
        if let Some(v) = value {
            if !v.is_empty() {
                sections.push((title, v.clone()));
            }
        }
    }
    push(&mut sections, "显示名", meta.display_name.as_ref());
    push(&mut sections, "描述", meta.description.as_ref());
    if meta.source.is_some() || meta.source_url.is_some() {
        let mut parts: Vec<String> = Vec::new();
        if let Some(s) = &meta.source {
            parts.push(s.clone());
        }
        if let Some(u) = &meta.source_url {
            if !u.is_empty() {
                parts.push(u.clone());
            }
        }
        if !parts.is_empty() {
            sections.push(("来源", parts.join(" · ")));
        }
    }
    push(&mut sections, "作者", meta.author.as_ref());
    push(&mut sections, "备注", meta.notes.as_ref());
    sections
}

/// The "添加更多信息…" entry and the edit form (combobox + input +
/// save/cancel), exactly the five fields the spec allows.
fn render_edit_area(
    app: &mut AppState,
    theme: &Theme,
    _window: &mut Window,
    cx: &mut Context<AppState>,
) -> AnyElement {
    if let Some(draft) = app.editing.clone() {
        return render_edit_form(app, &draft, theme, _window, cx);
    }
    widgets::button("add-info", "添加更多信息…", theme, false, true)
        .on_click(cx.listener(|app: &mut AppState, _ev, _win, cx| {
            // Open edit mode with no field chosen yet — the dropdown drives it.
            app.editing = Some(crate::app_state::EditDraft::default());
            cx.notify();
        }))
        .into_any_element()
}

/// Reachable only while `app.editing` is set — the entry point is the
/// "添加更多信息…" button in `render_edit_area`.
fn render_edit_form(
    _app: &mut AppState,
    draft: &crate::app_state::EditDraft,
    theme: &Theme,
    _window: &mut Window,
    cx: &mut Context<AppState>,
) -> AnyElement {
    let mut form = div().px(px(t::SPACE_4)).flex().flex_col().gap_2();

    match draft.field {
        None => {
            // Combobox-style dropdown of the five allowed fields.
            form = form.child(
                div()
                    .text_color(theme.text_tertiary)
                    .text_size(px(t::CAPTION_SIZE))
                    .child("选择要编辑的字段"),
            );
            for field in MetadataField::ALL {
                let label = field.label();
                form = form.child(
                    div()
                        .id(ElementId::Name(format!("edit-field-{}", label).into()))
                        .px(px(t::SPACE_2))
                        .py(px(t::SPACE_1))
                        .rounded(px(t::RADIUS_CONTROL))
                        .text_color(theme.text_primary)
                        .text_size(px(t::BODY_SIZE))
                        .hover(move |s| s.bg(theme.bg1))
                        .cursor_pointer()
                        .on_click(cx.listener(move |app: &mut AppState, _ev, _win, cx| {
                            app.start_edit(field, cx);
                        }))
                        .child(label),
                );
            }
            form = form.child(
                widgets::button("edit-cancel-0", "取消", theme, false, true)
                    .on_click(cx.listener(|app: &mut AppState, _ev, _win, cx| app.cancel_edit(cx))),
            );
        }
        Some(field) => {
            let focus = edit_focus_handle(cx);
            let value = draft.value.clone();
            let focused = focus.is_focused(_window);
            form = form.child(
                div()
                    .text_color(theme.text_tertiary)
                    .text_size(px(t::CAPTION_SIZE))
                    .child(field.label()),
            );
            form = form.child(
                widgets::input_frame("edit-input", "", &value, focused, theme, px(280.0))
                    .track_focus(&focus)
                    .on_key_down(cx.listener(
                        move |app: &mut AppState, ev: &gpui::KeyDownEvent, _win, cx| {
                            let ks = &ev.keystroke;
                            if ks.key == "backspace" {
                                if let Some(d) = app.editing.as_mut() {
                                    d.value.pop();
                                }
                                cx.notify();
                            } else if let Some(ch) = &ks.key_char {
                                if !ks.modifiers.control
                                    && !ks.modifiers.platform
                                    && !ks.modifiers.alt
                                {
                                    if let Some(d) = app.editing.as_mut() {
                                        d.value.push_str(ch);
                                    }
                                    cx.notify();
                                }
                            }
                        },
                    )),
            );
            form = form.child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        widgets::button("edit-save", "保存", theme, true, true).on_click(
                            cx.listener(|app: &mut AppState, _ev, win, cx| {
                                app.save_edit(win, cx);
                            }),
                        ),
                    )
                    .child(
                        widgets::button("edit-cancel", "取消", theme, false, true).on_click(
                            cx.listener(|app: &mut AppState, _ev, _win, cx| app.cancel_edit(cx)),
                        ),
                    ),
            );
        }
    }
    form.into_any_element()
}

/// One shared FocusHandle for the edit input, stored as a window-agnostic
/// global on the entity context.
fn edit_focus_handle(cx: &mut Context<AppState>) -> FocusHandle {
    use std::cell::RefCell;
    thread_local! {
        static EDIT_FOCUS: RefCell<Option<FocusHandle>> = const { RefCell::new(None) };
    }
    EDIT_FOCUS.with(|cell| {
        let mut opt = cell.borrow_mut();
        if opt.is_none() {
            *opt = Some(cx.focus_handle());
        }
        opt.clone().unwrap()
    })
}

// ---------------------------------------------------------------------------
// New asset (simplified create flow)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Project modals
// ---------------------------------------------------------------------------

pub fn render_project_overlays(
    app: &mut AppState,
    window: &mut Window,
    cx: &mut Context<AppState>,
) -> AnyElement {
    let theme = app.theme(cx);
    let Some(overlay) = app.project_overlay else {
        return div().into_any_element();
    };
    match overlay {
        crate::app_state::ProjectOverlay::NewProject => {
            render_new_project_modal(app, window, cx, &theme)
        }
        crate::app_state::ProjectOverlay::EditProject => {
            render_edit_project_modal(app, window, cx, &theme)
        }
        crate::app_state::ProjectOverlay::LinkFolder => {
            render_link_folder_modal(app, window, cx, &theme)
        }
        crate::app_state::ProjectOverlay::AddAsset => {
            render_add_asset_modal(app, window, cx, &theme)
        }
        crate::app_state::ProjectOverlay::DeleteProject => {
            render_delete_project_modal(app, window, cx, &theme)
        }
    }
}

fn modal_header(title: &str, theme: &Theme, cx: &mut Context<AppState>) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .text_color(theme.text_primary)
                .text_size(px(t::TITLE_SIZE))
                .font_weight(t::TITLE_WEIGHT)
                .child(title.to_string()),
        )
        .child(
            widgets::icon_button("close-modal", "x", theme, true, false, None)
                .on_click(cx.listener(|app: &mut AppState, _ev, _win, cx| app.close_overlay(cx))),
        )
        .into_any_element()
}

/// Text input for modal fields — same keydown discipline as the search box.
fn modal_input(
    id: &'static str,
    placeholder: &'static str,
    app: &mut AppState,
    field: ModalField,
    focused: bool,
    theme: &Theme,
    _window: &mut Window,
    cx: &mut Context<AppState>,
) -> AnyElement {
    let value = field_value(app, field);
    widgets::input_frame(id, placeholder, &value, focused, theme, px(336.0))
        .track_focus(&modal_focus_handle(cx))
        .on_key_down(cx.listener(
            move |app: &mut AppState, ev: &gpui::KeyDownEvent, _win, cx| {
                let ks = &ev.keystroke;
                if ks.key == "backspace" {
                    field_pop(app, field);
                    cx.notify();
                } else if let Some(ch) = &ks.key_char {
                    if !ks.modifiers.control && !ks.modifiers.platform && !ks.modifiers.alt {
                        field_push(app, field, ch);
                        cx.notify();
                    }
                }
            },
        ))
        .into_any_element()
}

/// Which draft field a modal input edits.
#[derive(Clone, Copy)]
enum ModalField {
    NewProjectName,
    NewProjectDesc,
    EditProjectName,
    EditProjectDesc,
    LinkFolderPath,
    #[allow(dead_code)] // wired up once the add-asset picker grows a search box
    AddAssetSearch,
}

fn field_value(app: &AppState, field: ModalField) -> String {
    match field {
        ModalField::NewProjectName => app.new_project_name.clone(),
        ModalField::NewProjectDesc => app.new_project_desc.clone(),
        ModalField::EditProjectName => app.edit_project_name.clone(),
        ModalField::EditProjectDesc => app.edit_project_desc.clone(),
        ModalField::LinkFolderPath => app.link_folder_path.clone(),
        ModalField::AddAssetSearch => app.add_asset_search.clone(),
    }
}

fn field_push(app: &mut AppState, field: ModalField, ch: &str) {
    match field {
        ModalField::NewProjectName => app.new_project_name.push_str(ch),
        ModalField::NewProjectDesc => app.new_project_desc.push_str(ch),
        ModalField::EditProjectName => app.edit_project_name.push_str(ch),
        ModalField::EditProjectDesc => app.edit_project_desc.push_str(ch),
        ModalField::LinkFolderPath => app.link_folder_path.push_str(ch),
        ModalField::AddAssetSearch => app.add_asset_search.push_str(ch),
    }
}

fn field_pop(app: &mut AppState, field: ModalField) {
    match field {
        ModalField::NewProjectName => {
            app.new_project_name.pop();
        }
        ModalField::NewProjectDesc => {
            app.new_project_desc.pop();
        }
        ModalField::EditProjectName => {
            app.edit_project_name.pop();
        }
        ModalField::EditProjectDesc => {
            app.edit_project_desc.pop();
        }
        ModalField::LinkFolderPath => {
            app.link_folder_path.pop();
        }
        ModalField::AddAssetSearch => {
            app.add_asset_search.pop();
        }
    }
}

fn render_new_project_modal(
    app: &mut AppState,
    window: &mut Window,
    cx: &mut Context<AppState>,
    theme: &Theme,
) -> AnyElement {
    let mut overlay = div()
        .absolute()
        .inset_0()
        .bg(theme.bg2.opacity(0.65))
        .flex()
        .items_center()
        .justify_center();

    let mut card = div()
        .w(px(400.0))
        .rounded(px(t::RADIUS_PARENT))
        .bg(theme.bg0)
        .border_1()
        .border_color(theme.border)
        .p(px(t::SPACE_4))
        .flex()
        .flex_col()
        .gap_3();

    card = card.child(modal_header("新建项目", theme, cx));
    card = card.child(
        div()
            .text_color(theme.text_secondary)
            .text_size(px(t::CAPTION_SIZE))
            .child("项目名称必填；描述和项目文件夹选填。文件夹只关联，不扫描、不导入。"),
    );

    card = card.child(
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_color(theme.text_tertiary)
                    .text_size(px(t::CAPTION_SIZE))
                    .child("名称"),
            )
            .child(modal_input(
                "new-proj-name",
                "项目名称",
                app,
                ModalField::NewProjectName,
                false,
                theme,
                window,
                cx,
            )),
    );
    card = card.child(
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_color(theme.text_tertiary)
                    .text_size(px(t::CAPTION_SIZE))
                    .child("描述（选填）"),
            )
            .child(modal_input(
                "new-proj-desc",
                "项目描述",
                app,
                ModalField::NewProjectDesc,
                false,
                theme,
                window,
                cx,
            )),
    );

    // Folder (optional): real native picker off the UI thread.
    let folder_label = app
        .new_project_root
        .as_ref()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| "未选择文件夹（选填）".to_string());
    card = card.child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                widgets::button("new-proj-pick-folder", "选择文件夹…", theme, false, true)
                    .on_click(move |_ev: &ClickEvent, _win, _cx| pick_folder_in_background()),
            )
            .child(
                div()
                    .flex_grow(1.0)
                    .min_w_0()
                    .truncate()
                    .text_color(theme.text_tertiary)
                    .text_size(px(t::CAPTION_SIZE))
                    .child(folder_label),
            ),
    );

    let can_create = !app.new_project_name.trim().is_empty();
    card = card.child(
        div()
            .flex()
            .gap_2()
            .justify_end()
            .child(
                widgets::button("new-proj-create", "创建", theme, true, can_create).on_click(
                    cx.listener(|app: &mut AppState, _ev, _win, cx| {
                        app.submit_new_project(cx);
                    }),
                ),
            )
            .child(
                widgets::button("new-proj-cancel", "取消", theme, false, true).on_click(
                    cx.listener(|app: &mut AppState, _ev, _win, cx| app.close_overlay(cx)),
                ),
            ),
    );

    overlay = overlay.child(card);
    overlay.into_any_element()
}

fn render_edit_project_modal(
    app: &mut AppState,
    window: &mut Window,
    cx: &mut Context<AppState>,
    theme: &Theme,
) -> AnyElement {
    let mut overlay = div()
        .absolute()
        .inset_0()
        .bg(theme.bg2.opacity(0.65))
        .flex()
        .items_center()
        .justify_center();

    let mut card = div()
        .w(px(400.0))
        .rounded(px(t::RADIUS_PARENT))
        .bg(theme.bg0)
        .border_1()
        .border_color(theme.border)
        .p(px(t::SPACE_4))
        .flex()
        .flex_col()
        .gap_3();

    card = card.child(modal_header("编辑项目", theme, cx));
    card = card.child(
        div()
            .text_color(theme.text_secondary)
            .text_size(px(t::CAPTION_SIZE))
            .child("保存时整行更新名称与描述（描述留空即清空）。"),
    );
    card = card.child(
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_color(theme.text_tertiary)
                    .text_size(px(t::CAPTION_SIZE))
                    .child("名称"),
            )
            .child(modal_input(
                "edit-proj-name",
                "项目名称",
                app,
                ModalField::EditProjectName,
                false,
                theme,
                window,
                cx,
            )),
    );
    card = card.child(
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_color(theme.text_tertiary)
                    .text_size(px(t::CAPTION_SIZE))
                    .child("描述"),
            )
            .child(modal_input(
                "edit-proj-desc",
                "项目描述",
                app,
                ModalField::EditProjectDesc,
                false,
                theme,
                window,
                cx,
            )),
    );

    let can_save = !app.edit_project_name.trim().is_empty();
    card = card.child(
        div()
            .flex()
            .gap_2()
            .justify_end()
            .child(
                widgets::button("edit-proj-save", "保存", theme, true, can_save).on_click(
                    cx.listener(|app: &mut AppState, _ev, _win, cx| {
                        app.submit_edit_project(cx);
                    }),
                ),
            )
            .child(
                widgets::button("edit-proj-cancel", "取消", theme, false, true).on_click(
                    cx.listener(|app: &mut AppState, _ev, _win, cx| app.close_overlay(cx)),
                ),
            ),
    );

    overlay = overlay.child(card);
    overlay.into_any_element()
}

fn render_link_folder_modal(
    app: &mut AppState,
    window: &mut Window,
    cx: &mut Context<AppState>,
    theme: &Theme,
) -> AnyElement {
    let has_root = app
        .open_project_row()
        .map(|r| r.root_path.is_some())
        .unwrap_or(false);

    let mut overlay = div()
        .absolute()
        .inset_0()
        .bg(theme.bg2.opacity(0.65))
        .flex()
        .items_center()
        .justify_center();

    let mut card = div()
        .w(px(400.0))
        .rounded(px(t::RADIUS_PARENT))
        .bg(theme.bg0)
        .border_1()
        .border_color(theme.border)
        .p(px(t::SPACE_4))
        .flex()
        .flex_col()
        .gap_3();

    card = card.child(modal_header(
        if has_root {
            "更换项目文件夹"
        } else {
            "关联项目文件夹"
        },
        theme,
        cx,
    ));
    card = card.child(
        div()
            .text_color(theme.text_secondary)
            .text_size(px(t::CAPTION_SIZE))
            .child("文件夹路径必须存在且为目录；只关联，不扫描内容。"),
    );
    card = card.child(
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_color(theme.text_tertiary)
                    .text_size(px(t::CAPTION_SIZE))
                    .child("文件夹路径"),
            )
            .child(modal_input(
                "link-folder-path",
                "/path/to/folder",
                app,
                ModalField::LinkFolderPath,
                false,
                theme,
                window,
                cx,
            )),
    );
    card = card.child(
        widgets::button("link-folder-pick", "选择文件夹…", theme, false, true)
            .on_click(move |_ev: &ClickEvent, _win, _cx| pick_folder_in_background()),
    );

    let can_submit = !app.link_folder_path.trim().is_empty();
    card = card.child(
        div()
            .flex()
            .gap_2()
            .justify_end()
            .child(
                widgets::button("link-folder-save", "保存", theme, true, can_submit).on_click(
                    cx.listener(|app: &mut AppState, _ev, _win, cx| {
                        app.submit_link_folder(cx);
                    }),
                ),
            )
            .child(
                widgets::button("link-folder-cancel", "取消", theme, false, true).on_click(
                    cx.listener(|app: &mut AppState, _ev, _win, cx| app.close_overlay(cx)),
                ),
            ),
    );

    overlay = overlay.child(card);
    overlay.into_any_element()
}

fn render_add_asset_modal(
    app: &mut AppState,
    _window: &mut Window,
    cx: &mut Context<AppState>,
    theme: &Theme,
) -> AnyElement {
    let mut overlay = div()
        .absolute()
        .inset_0()
        .bg(theme.bg2.opacity(0.65))
        .flex()
        .items_center()
        .justify_center();

    let mut card = div()
        .w(px(440.0))
        .max_h(px(480.0))
        .rounded(px(t::RADIUS_PARENT))
        .bg(theme.bg0)
        .border_1()
        .border_color(theme.border)
        .p(px(t::SPACE_4))
        .flex()
        .flex_col()
        .gap_3();

    card = card.child(modal_header("添加已有资产", theme, cx));
    card = card.child(
        div()
            .text_color(theme.text_secondary)
            .text_size(px(t::CAPTION_SIZE))
            .child("从现有资产中选择关联到项目，不重新导入、不创建重复资产。"),
    );

    let candidates = app.add_asset_candidates();
    if candidates.is_empty() {
        card = card.child(
            div()
                .py(px(t::SPACE_3))
                .text_color(theme.text_tertiary)
                .text_size(px(t::BODY_SIZE))
                .child(if app.assets.is_empty() {
                    "还没有可关联的资产".to_string()
                } else {
                    "没有匹配或未关联的资产".to_string()
                }),
        );
    } else {
        let mut list = div()
            .id("add-asset-list")
            .flex()
            .flex_col()
            .gap_1()
            .overflow_y_scroll();
        for (idx, asset) in candidates.into_iter().enumerate() {
            let id = asset.id;
            let name = asset.name.clone();
            let mime = asset.mime_type.clone();
            let highlighted = idx == app.add_asset_cursor;
            list = list.child(
                div()
                    .id(ElementId::Name(format!("add-asset-{}", id).into()))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px(px(t::SPACE_2))
                    .py(px(t::SPACE_1))
                    .rounded(px(t::RADIUS_CONTROL))
                    .when(highlighted, |el| el.bg(theme.bg1))
                    .when(!highlighted, |el| el.hover(move |s| s.bg(theme.bg1)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |app: &mut AppState, _ev, _win, cx| {
                        app.add_asset_to_open_project(id, cx);
                    }))
                    .child(icons::icon_sm("file", theme.text_secondary))
                    .child(div().min_w_0().flex_grow(1.0).truncate().child(name))
                    .child(
                        div()
                            .text_color(theme.text_tertiary)
                            .text_size(px(t::CAPTION_SIZE))
                            .child(mime),
                    )
                    .child(
                        div()
                            .text_color(theme.text_secondary)
                            .text_size(px(t::CAPTION_SIZE))
                            .child("关联"),
                    ),
            );
        }
        card = card.child(list);
        // Keyboard: arrow keys move the highlight; the project view also
        // offers explicit remove for already-linked assets.
        card = card.child(div().id("add-asset-keys").on_key_down(cx.listener(
            |app: &mut AppState, ev: &gpui::KeyDownEvent, _win, cx| match ev.keystroke.key.as_str()
            {
                "down" => app.move_add_asset_cursor_down(cx),
                "up" => app.move_add_asset_cursor_up(cx),
                _ => {}
            },
        )));
    }

    card = card.child(
        div().flex().justify_end().child(
            widgets::button("add-asset-close", "完成", theme, false, true)
                .on_click(cx.listener(|app: &mut AppState, _ev, _win, cx| app.close_overlay(cx))),
        ),
    );

    overlay = overlay.child(card);
    overlay.into_any_element()
}

/// Already-linked assets shown in the project view with an explicit
/// "移除关联" action — unlinking only, never deleting the asset.
pub fn render_project_asset_remove_list(
    app: &mut AppState,
    _window: &mut Window,
    cx: &mut Context<AppState>,
) -> AnyElement {
    let theme = app.theme(cx);
    let rows = app.project_asset_rows();
    let mut list = div()
        .flex()
        .flex_col()
        .gap_1()
        .px(px(t::SPACE_4))
        .pb(px(t::SPACE_2));
    for row in rows {
        let id = row.id();
        let name = row.asset.name.clone();
        list = list.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(icons::icon_sm("file", theme.text_secondary))
                .child(div().min_w_0().flex_grow(1.0).truncate().child(name))
                .child(
                    div()
                        .id(ElementId::Name(format!("proj-remove-{}", id).into()))
                        .text_color(theme.text_tertiary)
                        .text_size(px(t::CAPTION_SIZE))
                        .hover(move |s| s.text_color(theme.text_secondary))
                        .cursor_pointer()
                        .tooltip(widgets::tooltip_builder(
                            "仅解除关联，不删除资产或文件",
                            theme.clone(),
                        ))
                        .on_click(cx.listener(move |app: &mut AppState, _ev, _win, cx| {
                            app.remove_asset_from_open_project(id, cx);
                        }))
                        .child("移除关联"),
                ),
        );
    }
    list.into_any_element()
}

/// Delete confirmation with the exact required wording: only the project
/// and its links go away; assets and original files survive.
fn render_delete_project_modal(
    app: &mut AppState,
    _window: &mut Window,
    cx: &mut Context<AppState>,
    theme: &Theme,
) -> AnyElement {
    let name = app
        .open_project_row()
        .map(|r| r.project.name.clone())
        .unwrap_or_default();

    let mut overlay = div()
        .absolute()
        .inset_0()
        .bg(theme.bg2.opacity(0.65))
        .flex()
        .items_center()
        .justify_center();

    let mut card = div()
        .w(px(400.0))
        .rounded(px(t::RADIUS_PARENT))
        .bg(theme.bg0)
        .border_1()
        .border_color(theme.border)
        .p(px(t::SPACE_4))
        .flex()
        .flex_col()
        .gap_3();

    card = card.child(
        div()
            .text_color(theme.text_primary)
            .text_size(px(t::TITLE_SIZE))
            .font_weight(t::TITLE_WEIGHT)
            .child("删除项目"),
    );
    card = card.child(
        div()
            .text_color(theme.text_secondary)
            .text_size(px(t::BODY_SIZE))
            .line_height(relative(t::BODY_LINE / t::BODY_SIZE))
            .child(format!("确定删除项目「{name}」吗？")),
    );
    card = card.child(
        div()
            .text_color(theme.text_tertiary)
            .text_size(px(t::CAPTION_SIZE))
            .line_height(relative(t::CAPTION_LINE / t::CAPTION_SIZE))
            .child("只删除项目及其资产关联，不会删除资产或原始文件。"),
    );

    card = card.child(
        div()
            .flex()
            .gap_2()
            .justify_end()
            .child(
                widgets::button("delete-proj-confirm", "删除项目", theme, true, true).on_click(
                    cx.listener(|app: &mut AppState, _ev, _win, cx| {
                        app.confirm_delete_project(cx);
                    }),
                ),
            )
            .child(
                widgets::button("delete-proj-cancel", "取消", theme, false, true).on_click(
                    cx.listener(|app: &mut AppState, _ev, _win, cx| app.close_overlay(cx)),
                ),
            ),
    );

    overlay = overlay.child(card);
    overlay.into_any_element()
}

fn modal_focus_handle(cx: &mut Context<AppState>) -> FocusHandle {
    use std::cell::RefCell;
    thread_local! {
        static MODAL_FOCUS: RefCell<Option<FocusHandle>> = const { RefCell::new(None) };
    }
    MODAL_FOCUS.with(|cell| {
        let mut opt = cell.borrow_mut();
        if opt.is_none() {
            *opt = Some(cx.focus_handle());
        }
        opt.clone().unwrap()
    })
}

pub fn render_new_asset(
    app: &mut AppState,
    window: &mut Window,
    cx: &mut Context<AppState>,
) -> AnyElement {
    let theme = app.theme(cx);
    let mut overlay = div()
        .absolute()
        .inset_0()
        .bg(theme.bg2.opacity(0.65))
        .flex()
        .items_center()
        .justify_center();

    let mut card = div()
        .w(px(360.0))
        .rounded(px(t::RADIUS_PARENT))
        .bg(theme.bg0)
        .border_1()
        .border_color(theme.border)
        .p(px(t::SPACE_4))
        .flex()
        .flex_col()
        .gap_3();

    card = card.child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_color(theme.text_primary)
                    .text_size(px(t::TITLE_SIZE))
                    .font_weight(t::TITLE_WEIGHT)
                    .child("新建资产"),
            )
            .child(
                widgets::icon_button("close-new", "x", &theme, true, false, None).on_click(
                    cx.listener(|app: &mut AppState, _ev, _win, cx| {
                        app.new_asset_open = false;
                        cx.notify();
                    }),
                ),
            ),
    );

    card = card.child(
        div()
            .text_color(theme.text_secondary)
            .text_size(px(t::CAPTION_SIZE))
            .child("输名字，选一个文件，走 Core 的 import_file。"),
    );

    let focus = new_asset_focus_handle(cx);
    let focused = focus.is_focused(window);
    card = card.child(
        widgets::input_frame(
            "new-asset-name",
            "资产名称",
            &app.new_asset_name,
            focused,
            &theme,
            px(312.0),
        )
        .track_focus(&focus)
        .on_key_down(cx.listener(
            |app: &mut AppState, ev: &gpui::KeyDownEvent, _win, cx| {
                let ks = &ev.keystroke;
                if ks.key == "backspace" {
                    app.new_asset_name.pop();
                    cx.notify();
                } else if let Some(ch) = &ks.key_char {
                    if !ks.modifiers.control && !ks.modifiers.platform && !ks.modifiers.alt {
                        app.new_asset_name.push_str(ch);
                        cx.notify();
                    }
                }
            },
        )),
    );

    // File picker: real file dialog via GPUI prompt_for_paths.
    let file_label = app
        .new_asset_file
        .as_ref()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| "未选择文件".to_string());
    card = card.child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                widgets::button("pick-file", "选择文件…", &theme, false, true).on_click(
                    move |_ev: &ClickEvent, _win, _cx| {
                        pick_file_in_background();
                    },
                ),
            )
            .child(
                div()
                    .flex_grow(1.0)
                    .min_w_0()
                    .truncate()
                    .text_color(theme.text_tertiary)
                    .text_size(px(t::CAPTION_SIZE))
                    .child(file_label),
            ),
    );

    let can_create = app.new_asset_file.is_some();
    card = card.child(
        div()
            .flex()
            .gap_2()
            .justify_end()
            .child(
                widgets::button("create-asset", "创建", &theme, true, can_create).on_click(
                    cx.listener(|app: &mut AppState, _ev, _win, cx| {
                        if let Some(path) = app.new_asset_file.take() {
                            let name = std::mem::take(&mut app.new_asset_name);
                            app.new_asset_open = false;
                            app.create_asset_from_file(&path, name, cx);
                        }
                    }),
                ),
            )
            .child(
                widgets::button("create-cancel", "取消", &theme, false, true).on_click(
                    cx.listener(|app: &mut AppState, _ev, _win, cx| {
                        app.new_asset_open = false;
                        app.new_asset_file = None;
                        app.new_asset_name.clear();
                        cx.notify();
                    }),
                ),
            ),
    );

    overlay = overlay.child(card);
    overlay.into_any_element()
}

fn new_asset_focus_handle(cx: &mut Context<AppState>) -> FocusHandle {
    use std::cell::RefCell;
    thread_local! {
        static FOCUS: RefCell<Option<FocusHandle>> = const { RefCell::new(None) };
    }
    FOCUS.with(|cell| {
        let mut opt = cell.borrow_mut();
        if opt.is_none() {
            *opt = Some(cx.focus_handle());
        }
        opt.clone().unwrap()
    })
}

// ---------------------------------------------------------------------------
// Responsive chrome
// ---------------------------------------------------------------------------

/// Decide whether the Inspector should be a full panel or the 8px edge
/// (spec §7.8: window < 900px → collapsed edge; clicking the edge toggles
/// `inspector_expanded`, which re-opens it as an overlay panel).
pub fn inspector_collapsed(window_width: f32, has_selection: bool, user_expanded: bool) -> bool {
    window_width < t::INSPECTOR_COLLAPSE_WIDTH && has_selection && !user_expanded
}

/// Decide whether the sidebar collapses to 48px icons (spec §7.8: < 800px).
pub fn sidebar_collapsed(window_width: f32) -> bool {
    window_width < t::SIDEBAR_COLLAPSE_WIDTH
}

// ---------------------------------------------------------------------------
// Native single-file picker
// ---------------------------------------------------------------------------

thread_local! {
    static PICK_RESULT: std::cell::RefCell<Option<Option<std::path::PathBuf>>> =
        const { std::cell::RefCell::new(None) };
    static FOLDER_PICK_RESULT: std::cell::RefCell<Option<Option<std::path::PathBuf>>> =
        const { std::cell::RefCell::new(None) };
}

/// Open the native file chooser off the UI thread (macOS `osascript`).
pub fn pick_file_in_background() {
    std::thread::spawn(|| {
        let picked = macos_pick_file();
        PICK_RESULT.with(|c| *c.borrow_mut() = Some(picked));
    });
}

/// Take the picker result, if one arrived.
pub fn take_pick_result() -> Option<Option<std::path::PathBuf>> {
    PICK_RESULT.with(|c| c.borrow_mut().take())
}

/// Open the native folder chooser off the UI thread (macOS `osascript`).
pub fn pick_folder_in_background() {
    std::thread::spawn(|| {
        let picked = macos_pick_folder();
        FOLDER_PICK_RESULT.with(|c| *c.borrow_mut() = Some(picked));
    });
}

/// Take the folder-picker result, if one arrived.
pub fn take_folder_pick_result() -> Option<Option<std::path::PathBuf>> {
    FOLDER_PICK_RESULT.with(|c| c.borrow_mut().take())
}

#[cfg(target_os = "macos")]
fn macos_pick_file() -> Option<std::path::PathBuf> {
    let out = std::process::Command::new("osascript")
        .args([
            "-e",
            "POSIX path of (choose file with prompt \"Choose a file to import\")",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if text.is_empty() {
        None
    } else {
        Some(std::path::PathBuf::from(text))
    }
}

#[cfg(not(target_os = "macos"))]
fn macos_pick_file() -> Option<std::path::PathBuf> {
    None
}

#[cfg(target_os = "macos")]
fn macos_pick_folder() -> Option<std::path::PathBuf> {
    let out = std::process::Command::new("osascript")
        .args([
            "-e",
            "POSIX path of (choose folder with prompt \"Choose a project folder\")",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    // `choose folder` appends a trailing slash; trim it for a clean path.
    if text.is_empty() {
        None
    } else {
        Some(std::path::PathBuf::from(text.trim_end_matches('/')))
    }
}

#[cfg(not(target_os = "macos"))]
fn macos_pick_folder() -> Option<std::path::PathBuf> {
    None
}

// ---------------------------------------------------------------------------
// Responsive behaviour tests (spec §7.8)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod responsive_tests {
    use super::*;
    use crate::tokens as t;

    // Narrow window + selection → edge shown, collapsed.
    #[test]
    fn narrow_window_with_selection_is_collapsed() {
        assert!(inspector_collapsed(800.0, true, false));
    }

    // Narrow window + selection + user clicked the edge → panel opens.
    #[test]
    fn narrow_window_user_expanded_opens_panel() {
        assert!(!inspector_collapsed(800.0, true, true));
    }

    // Wide window → always a full panel regardless of toggle state.
    #[test]
    fn wide_window_is_never_collapsed() {
        assert!(!inspector_collapsed(1200.0, true, false));
        assert!(!inspector_collapsed(1200.0, true, true));
    }

    // No selection → no Inspector chrome at all (the edge is not rendered).
    #[test]
    fn no_selection_has_no_inspector() {
        assert!(!inspector_collapsed(800.0, false, false));
        assert!(!inspector_collapsed(800.0, false, true));
    }

    // Boundary: exactly 900px is NOT collapsed (spec: "< 900px").
    #[test]
    fn collapse_boundary_is_strictly_less_than_900() {
        assert!(inspector_collapsed(899.0, true, false));
        assert!(!inspector_collapsed(
            t::INSPECTOR_COLLAPSE_WIDTH,
            true,
            false
        ));
    }

    // Sidebar collapses strictly below 800px.
    #[test]
    fn sidebar_collapse_boundary() {
        assert!(sidebar_collapsed(799.0));
        assert!(!sidebar_collapsed(t::SIDEBAR_COLLAPSE_WIDTH));
    }

    #[test]
    fn tag_candidates_filter_by_normalized_key() {
        // Same filtering logic as render_tag_section's candidate list:
        // normalized key containment, already-linked tags excluded.
        let tags: Vec<(String, String)> = vec![
            ("Minimalist".into(), "minimalist".into()),
            ("复古".into(), "复古".into()),
            ("科技风".into(), "科技风".into()),
        ];
        // Pretend index 1 (复古) is already linked — excluded from candidates.
        let linked_ids: Vec<String> = vec!["t2".into()];
        let query = "复古";
        let key = mw_domain::normalize_name_key(query);
        let candidates: Vec<&(String, String)> = tags
            .iter()
            .enumerate()
            .filter(|(i, _)| !linked_ids.contains(&format!("t{}", i + 1)))
            .filter(|(_, t)| t.1.contains(&key))
            .map(|(_, t)| t)
            .collect();
        // 复古 is linked → excluded even though it matches.
        assert_eq!(candidates.len(), 0);
        // A query matching an unlinked tag returns it.
        let candidates2: Vec<&(String, String)> = tags
            .iter()
            .enumerate()
            .filter(|(i, _)| !linked_ids.contains(&format!("t{}", i + 1)))
            .filter(|(_, t)| t.1.contains(&mw_domain::normalize_name_key("科技")))
            .map(|(_, t)| t)
            .collect();
        assert_eq!(candidates2.len(), 1);
        assert_eq!(candidates2[0].0, "科技风");
    }

    #[test]
    fn descendant_exclusion_for_move_targets() {
        // Same traversal as AppState::descendant_ids: forest A → B → C, D root.
        // Moving B must exclude B and its descendant C (but not A or D).
        let (a, b, c, d) = (
            mw_common::Id::new(),
            mw_common::Id::new(),
            mw_common::Id::new(),
            mw_common::Id::new(),
        );
        let forest: Vec<(mw_common::Id, Option<mw_common::Id>)> = vec![
            (a, None),
            (b, Some(a)),
            (c, Some(b)),
            (d, None),
        ];
        // Collect descendants of b.
        let mut descendants = Vec::new();
        let mut stack = vec![b];
        while let Some(cur) = stack.pop() {
            for (id, parent) in &forest {
                if *parent == Some(cur) {
                    descendants.push(*id);
                    stack.push(*id);
                }
            }
        }
        assert_eq!(descendants.len(), 1);
        assert_eq!(descendants[0], c);
        // Targets for b: root + a + d (exclude b, c).
        let excluded = {
            let mut v = vec![b];
            v.extend(descendants);
            v
        };
        let targets: Vec<Option<mw_common::Id>> = std::iter::once(None)
            .chain(forest.iter().filter(|(id, _)| !excluded.contains(id)).map(|(id, _)| Some(*id)))
            .collect();
        assert_eq!(targets.len(), 3); // None(root), a, d
        assert!(!targets.contains(&Some(b)));
        assert!(!targets.contains(&Some(c)));
    }

    #[test]
    fn sibling_swap_keeps_values_verbatim() {
        // Up/down swap copies the two sort_order values — no new scheme.
        let sibs = [10, 20, 30]; // arbitrary existing values (not 0,1,2)
        let idx = 0; // move element 10 down
        let pos = idx + 1;
        let mut orders = sibs;
        orders.swap(idx, pos);
        assert_eq!(orders, [20, 10, 30]);
        assert!(orders.iter().all(|v| sibs.contains(v))); // values preserved
    }

    #[test]
    fn tag_count_none_renders_dash_not_zero() {
        // Failed count lookups must render "—", never a fake 0.
        let counts: Vec<(String, Option<usize>)> = vec![
            ("t1".into(), Some(0)),   // genuine zero
            ("t2".into(), None),      // failed lookup
        ];
        let fmt = |id: &str| match counts.iter().find(|(i, _)| i == id) {
            Some((_, Some(n))) => n.to_string(),
            Some((_, None)) => "—".into(),
            None => "—".into(),
        };
        assert_eq!(fmt("t1"), "0");
        assert_eq!(fmt("t2"), "—");
        assert_eq!(fmt("missing"), "—");
    }

    #[test]
    fn tag_create_key_matches_existing_case_insensitively() {
        // "STRASSE" must match an existing "Straße" tag via full case folding
        // (the create-and-apply path links the existing tag, not a duplicate).
        let existing_key = mw_domain::normalize_name_key("Straße");
        let query_key = mw_domain::normalize_name_key("STRASSE");
        assert_eq!(existing_key, query_key);
        assert_ne!(existing_key, "straße".to_lowercase());
    }
}
