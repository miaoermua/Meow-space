//! In-window settings workspace (spec §7.7): four caption-level tabs with a
//! 2px accent underline. Only *real* settings get content; everything else
//! honestly says "该分类下暂无设置项".

use gpui::prelude::*;
use gpui::{
    AnyElement, ClickEvent, Context, ElementId, InteractiveElement, IntoElement, Styled, Window,
    div, px, relative,
};

use crate::app_state::{AppState, SettingsTab};
use crate::settings;
use crate::theme::Theme;
use crate::tokens as t;
use crate::widgets;

pub fn render_settings(
    app: &mut AppState,
    _window: &mut Window,
    cx: &mut Context<AppState>,
) -> AnyElement {
    let theme = app.theme(cx);

    // Tab strip.
    let mut tabs = div()
        .flex()
        .gap_4()
        .px(px(t::SPACE_4))
        .h(px(36.0))
        .items_center()
        .border_b_1()
        .border_color(theme.border);
    for tab in SettingsTab::ALL {
        let selected = app.settings_tab == tab;
        let fg = if selected {
            theme.text_primary
        } else {
            theme.text_secondary
        };
        let id: ElementId = ElementId::Name(format!("tab-{}", tab.label()).into());
        let mut el = div()
            .id(id)
            .flex()
            .items_center()
            .h_full()
            .px(px(t::SPACE_1))
            .text_color(fg)
            .text_size(px(t::CAPTION_SIZE))
            .line_height(relative(t::CAPTION_LINE / t::CAPTION_SIZE))
            .cursor_pointer()
            .hover(move |s| s.text_color(theme.text_primary))
            .on_click(
                cx.listener(move |app: &mut AppState, _ev: &ClickEvent, _win, cx| {
                    app.settings_tab = tab;
                    cx.notify();
                }),
            )
            .child(tab.label());
        if selected {
            // 2px accent underline (spec §7.7).
            el = el.border_b_2().border_color(theme.accent);
        }
        tabs = tabs.child(el);
    }

    // Tab body.
    let body = match app.settings_tab {
        SettingsTab::General => general_tab(app, &theme, cx),
        SettingsTab::Connections => empty_tab(&theme),
        SettingsTab::Storage => storage_tab(app, &theme),
        SettingsTab::About => about_tab(app, &theme, cx),
    };

    div()
        .flex()
        .flex_col()
        .flex_grow(1.0)
        .min_h_0()
        .child(tabs)
        .child(
            div()
                .flex_grow(1.0)
                .min_h_0()
                .id("scroll")
                .overflow_y_scroll()
                .child(body),
        )
        .into_any_element()
}

/// 通用：theme tri-state + grid density slider. Both are real: appearance
/// swaps the whole palette; density re-renders the grid and persists.
fn general_tab(app: &mut AppState, theme: &Theme, cx: &mut Context<AppState>) -> AnyElement {
    let current = settings::settings(cx).appearance.mode();
    let density = settings::settings(cx).grid_density;

    let mut section = div()
        .p(px(t::SPACE_4))
        .flex()
        .flex_col()
        .gap_3()
        .max_w(px(480.0));

    // Appearance tri-state.
    section = section.child(
        div()
            .text_color(theme.text_tertiary)
            .text_size(px(t::MICRO_SIZE))
            .child("外观"),
    );
    let mut modes = div().flex().gap_2();
    for mode in crate::theme::AppearanceMode::ALL {
        let selected = mode == current;
        modes = modes.child(
            widgets::button(
                match mode {
                    crate::theme::AppearanceMode::Light => "mode-light",
                    crate::theme::AppearanceMode::Dark => "mode-dark",
                    crate::theme::AppearanceMode::FollowSystem => "mode-system",
                },
                mode.label(),
                theme,
                selected,
                true,
            )
            .on_click(cx.listener(move |app: &mut AppState, _ev, _win, cx| {
                settings::update(cx, |st| st.set_appearance(mode));
                cx.notify();
                let _ = app;
            })),
        );
    }
    section = section.child(modes);

    // Grid density: four labeled stops, radio-style buttons (the "滑轨").
    section = section.child(widgets::spacer(t::SPACE_2)).child(
        div()
            .text_color(theme.text_tertiary)
            .text_size(px(t::MICRO_SIZE))
            .child("网格密度"),
    );
    let mut stops = div().flex().gap_2();
    for (i, stop) in t::GRID_STOPS.iter().enumerate() {
        let selected = i == density;
        stops = stops.child(
            widgets::button(
                match i {
                    0 => "density-0",
                    1 => "density-1",
                    2 => "density-2",
                    _ => "density-3",
                },
                &format!("{stop}px"),
                theme,
                selected,
                true,
            )
            .on_click(cx.listener(move |app: &mut AppState, _ev, _win, cx| {
                settings::update(cx, |st| st.set_grid_density(i));
                cx.notify();
                let _ = app;
            })),
        );
    }
    section = section.child(stops);

    section.into_any_element()
}

fn storage_tab(app: &mut AppState, theme: &Theme) -> AnyElement {
    let root = app.adapter.storage_root_label();
    div()
        .p(px(t::SPACE_4))
        .flex()
        .flex_col()
        .gap_3()
        .max_w(px(560.0))
        .child(
            div()
                .text_color(theme.text_tertiary)
                .text_size(px(t::MICRO_SIZE))
                .child("存储根目录"),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_grow(1.0)
                        .min_w_0()
                        .truncate()
                        .font_family(t::FONT_MONO)
                        .text_color(theme.text_primary)
                        .text_size(px(t::CAPTION_SIZE))
                        .child(root),
                )
                .child(
                    widgets::button("open-storage", "打开", theme, false, true).on_click(
                        |_ev: &gpui::ClickEvent, _win, _cx| {
                            open_in_file_manager(&app_data_root());
                        },
                    ),
                ),
        )
        .into_any_element()
}

/// Path shown in the storage tab: the Core storage root.
fn app_data_root() -> String {
    crate::main_loop::storage_root_label()
}

/// Platform file manager open. Real functionality (spec §7.7).
pub fn open_in_file_manager(path: &str) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(path).spawn();
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("explorer").arg(path).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("nautilus").arg(path).spawn();
}

fn about_tab(app: &mut AppState, theme: &Theme, cx: &mut Context<AppState>) -> AnyElement {
    let db_label = crate::main_loop::db_path_label();
    div()
        .p(px(t::SPACE_4))
        .flex()
        .flex_col()
        .gap_2()
        .max_w(px(560.0))
        .child(
            div()
                .text_color(theme.text_primary)
                .text_size(px(t::DISPLAY_SIZE))
                .line_height(relative(t::DISPLAY_LINE / t::DISPLAY_SIZE))
                .font_weight(t::DISPLAY_WEIGHT)
                .child("Meow"),
        )
        .child(
            div()
                .text_color(theme.text_secondary)
                .text_size(px(t::BODY_SIZE))
                .child("v0.1.0"),
        )
        .child(
            div()
                .text_color(theme.text_tertiary)
                .text_size(px(t::CAPTION_SIZE))
                .child("© 2026 Meow"),
        )
        .child(widgets::spacer(t::SPACE_2))
        .child(
            div()
                .text_color(theme.text_tertiary)
                .text_size(px(t::MICRO_SIZE))
                .child("数据摘要（real）"),
        )
        .child(
            div()
                .id("db-path")
                .w_full()
                .px(px(t::SPACE_2))
                .py(px(t::SPACE_1))
                .rounded(px(t::RADIUS_CONTROL))
                .bg(theme.bg1)
                .border_1()
                .border_color(theme.border)
                .font_family(t::FONT_MONO)
                .text_color(theme.text_primary)
                .text_size(px(t::CAPTION_SIZE))
                .line_clamp(2)
                .cursor_pointer()
                .hover(move |s| s.border_color(theme.text_tertiary))
                .on_click({
                    let label = db_label.clone();
                    move |_ev, _win, cx| {
                        // Click-to-copy is real: writes to the system clipboard.
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(label.clone()));
                    }
                })
                .child(db_label),
        )
        .child(widgets::spacer(t::SPACE_1))
        .child(
            div()
                .text_color(theme.text_tertiary)
                .text_size(px(t::MICRO_SIZE))
                .child(format!("素材数量：{}", app.assets.len())),
        )
        .into_any_element()
}

fn empty_tab(theme: &Theme) -> AnyElement {
    div()
        .p(px(t::SPACE_4))
        .child(
            div()
                .text_color(theme.text_secondary)
                .text_size(px(t::BODY_SIZE))
                .child("该分类下暂无设置项"),
        )
        .into_any_element()
}
