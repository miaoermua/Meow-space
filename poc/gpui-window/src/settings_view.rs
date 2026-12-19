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
        SettingsTab::About => about_tab(app, &theme),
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
fn general_tab(_app: &mut AppState, theme: &Theme, cx: &mut Context<AppState>) -> AnyElement {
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

fn about_tab(app: &mut AppState, theme: &Theme) -> AnyElement {
    let db_label = crate::main_loop::db_path_label();
    let principles: [(&str, &str, &str); 4] = [
        (
            "01",
            "不修改原始素材",
            "原始文件与管理元数据分离，绝不向原始文件内部写入软件专属信息。",
        ),
        (
            "02",
            "文件与资产分离",
            "文件内容（Blob）、资产记录（Asset）与历史版本（Version）独立管理并按哈希去重。",
        ),
        (
            "03",
            "以项目文件夹为核心",
            "项目文件夹负责组织实际文件，Meow 负责管理文件、完整性校验与元数据关系。",
        ),
        (
            "04",
            "Desktop-first，用户拥有数据",
            "完整独立可离线运行，不设封闭云盘与迁移壁垒，随时可访问原始文件与迁移数据库。",
        ),
    ];

    let mut page = div()
        .p(px(t::SPACE_4))
        .flex()
        .flex_col()
        .gap(px(t::SPACE_4))
        .max_w(px(620.0));

    // Editorial title + mono version pill + V2 positioning tagline.
    page = page.child(
        div()
            .flex()
            .flex_col()
            .gap(px(t::SPACE_1))
            .pb(px(t::SPACE_3))
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(t::SPACE_2))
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
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(t::RADIUS_THUMBNAIL))
                            .bg(theme.bg1)
                            .border_1()
                            .border_color(theme.border)
                            .font_family(t::FONT_MONO)
                            .text_color(theme.text_secondary)
                            .text_size(px(t::MICRO_SIZE))
                            .child("v0.1.0 · MEDIA WORKSPACE"),
                    ),
            )
            .child(
                div()
                    .text_color(theme.text_primary)
                    .text_size(px(t::BODY_SIZE))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child("围绕项目文件夹工作的数字资产管理工具"),
            ),
    );

    // V2 product description.
    page = page.child(
        div()
            .flex()
            .flex_col()
            .gap(px(t::SPACE_2))
            .child(
                div()
                    .text_color(theme.text_secondary)
                    .text_size(px(t::BODY_SIZE))
                    .line_height(relative(t::BODY_LINE / t::BODY_SIZE))
                    .child("Meow（Media Workspace）帮助用户管理项目中的图片、视频、音乐、字体、字幕、工程文件、压缩包及其他素材，记录来源、版权、用途与 AI 生成情况，并管理项目的素材收集、完整性、备份和交付。"),
            )
            .child(
                div()
                    .text_color(theme.text_tertiary)
                    .text_size(px(t::CAPTION_SIZE))
                    .line_height(relative(t::CAPTION_LINE / t::CAPTION_SIZE))
                    .child("它不替代文件管理器，也不建立封闭云盘——项目文件夹负责组织实际文件，Meow 负责管理文件及其元数据之间的关系。"),
            ),
    );

    // Core principles index (01..04).
    let mut principles_box = div()
        .flex()
        .flex_col()
        .border_t_1()
        .border_color(theme.border);
    for (num, title, desc) in principles {
        principles_box = principles_box.child(
            div()
                .flex()
                .items_start()
                .gap(px(t::SPACE_3))
                .py(px(t::SPACE_2))
                .border_b_1()
                .border_color(theme.border)
                .child(
                    div()
                        .w(px(24.0))
                        .flex_shrink_0()
                        .font_family(t::FONT_MONO)
                        .font_features(t::tabular_nums())
                        .text_color(theme.text_tertiary)
                        .text_size(px(t::MICRO_SIZE))
                        .pt(px(2.0))
                        .child(num),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .min_w_0()
                        .child(
                            div()
                                .text_color(theme.text_primary)
                                .text_size(px(t::BODY_STRONG_SIZE))
                                .font_weight(t::BODY_STRONG_WEIGHT)
                                .child(title),
                        )
                        .child(
                            div()
                                .text_color(theme.text_secondary)
                                .text_size(px(t::CAPTION_SIZE))
                                .line_height(relative(t::CAPTION_LINE / t::CAPTION_SIZE))
                                .child(desc),
                        ),
                ),
        );
    }
    page = page.child(
        div()
            .flex()
            .flex_col()
            .gap(px(t::SPACE_2))
            .child(
                div()
                    .font_family(t::FONT_MONO)
                    .text_color(theme.text_tertiary)
                    .text_size(px(t::MICRO_SIZE))
                    .child("CORE PRINCIPLES"),
            )
            .child(principles_box),
    );

    // Local data summary (real Core state).
    let stats_row = div()
        .flex()
        .items_center()
        .gap(px(t::SPACE_4))
        .font_family(t::FONT_MONO)
        .font_features(t::tabular_nums())
        .text_color(theme.text_secondary)
        .text_size(px(t::CAPTION_SIZE))
        .child(format!("素材 {}", app.assets.len()))
        .child(format!("项目 {}", app.projects.len()))
        .child(format!("标签 {}", app.all_tags.len()))
        .child(format!("分类 {}", app.categories.len()));

    page = page.child(
        div()
            .flex()
            .flex_col()
            .gap(px(t::SPACE_2))
            .child(
                div()
                    .font_family(t::FONT_MONO)
                    .text_color(theme.text_tertiary)
                    .text_size(px(t::MICRO_SIZE))
                    .child("LOCAL WORKSPACE"),
            )
            .child(stats_row)
            .child(
                div()
                    .id("db-path")
                    .w_full()
                    .px(px(t::SPACE_2))
                    .py(px(6.0))
                    .rounded(px(t::RADIUS_CONTROL))
                    .bg(theme.bg1)
                    .border_1()
                    .border_color(theme.border)
                    .font_family(t::FONT_MONO)
                    .text_color(theme.text_primary)
                    .text_size(px(t::CAPTION_SIZE))
                    .line_clamp(2)
                    .cursor_pointer()
                    .tooltip(widgets::tooltip_builder("点击复制本地存储路径", *theme))
                    .hover(move |s| s.border_color(theme.border_control_hover))
                    .on_click({
                        let label = db_label.clone();
                        move |_ev, _win, cx| {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(label.clone()));
                        }
                    })
                    .child(db_label),
            ),
    );

    // Footer.
    page = page.child(
        div()
            .pt(px(t::SPACE_2))
            .font_family(t::FONT_MONO)
            .text_color(theme.text_tertiary)
            .text_size(px(t::MICRO_SIZE))
            .child("© 2026 Meow · Media Workspace"),
    );

    page.into_any_element()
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
