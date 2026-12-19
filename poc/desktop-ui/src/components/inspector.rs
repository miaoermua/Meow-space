//! Right inspector: collapsible / closable, read-only metadata display.

use crate::components::common::{Icon, divider, section_label, tag, thumbnail};
use crate::mock::MockAsset;
use crate::state::{LayoutMode, UiState};
use crate::theme::Palette;
use gpui::{
    App, ClickEvent, IntoElement, ParentElement, Render, SharedString, Styled, Window, div, px,
    prelude::*,
};

pub struct Inspector {
    open: bool,
    collapsed: bool,
    sections: InspectorSections,
}

#[derive(Clone, Copy)]
struct InspectorSections {
    basic: bool,
    tags: bool,
    provenance: bool,
    license: bool,
    versions: bool,
    storage: bool,
}

impl InspectorSections {
    fn all_open() -> Self {
        Self {
            basic: true,
            tags: true,
            provenance: true,
            license: true,
            versions: true,
            storage: true,
        }
    }
}

impl Default for InspectorSections {
    fn default() -> Self {
        Self::all_open()
    }
}

pub fn inspector_view(
    state: &UiState,
    assets: &[MockAsset],
    palette: Palette,
    selected: &[usize],
    cx: &mut App,
) -> gpui::AnyElement {
    let selected = selected.to_vec();
    let mut view = cx.new(|_| Inspector {
        open: state.inspector_open,
        collapsed: state.mode == LayoutMode::Settings,
        sections: InspectorSections::default(),
    });
    view.update(cx, |inspector, cx| inspector.render_body(assets, &selected, palette, cx))
}

impl Inspector {
    fn header(&self, palette: Palette) -> gpui::AnyElement {
        div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(44.0))
            .px(px(14.0))
            .bg(palette.panel_alt)
            .border_b_1()
            .border_color(palette.line)
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(palette.text)
                    .child("详情"),
            )
            .child(
                div()
                    .id("inspector-close")
                    .w(px(26.0))
                    .h(px(26.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .hover(|s| s.bg(palette.hover))
                    .on_click(|_: &ClickEvent, _: &mut Window, cx: &mut App| {
                        crate::components::common::dispatch_icon("inspector-close", cx);
                    })
                    .child(crate::components::common::draw_icon(Icon::Close, palette)),
            )
            .into_any_element()
    }

    fn render_body(&self, assets: &[MockAsset], selected: &[usize], palette: Palette, _cx: &mut App) -> gpui::AnyElement {
        if !self.open {
            return div().size_full().into_any_element();
        }
        let mut body = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(palette.panel)
            .border_l_1()
            .border_color(palette.line)
            .child(self.header(palette));

        if selected.len() > 1 {
            return body
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .p_4()
                        .child("已选中多个素材")
                        .text_color(palette.text)
                        .child(
                            div()
                                .text_sm()
                                .text_color(palette.text_muted)
                                .child(format!("共 {} 项 · 批量操作占位", selected.len())),
                        )
                        .child(divider(palette)),
                )
                .into_any_element();
        }

        let item = selected
            .first()
            .and_then(|index| assets.get(*index))
            .or_else(|| assets.first());

        let Some(item) = item else {
            return body
                .child(
                    div()
                        .p_4()
                        .text_sm()
                        .text_color(palette.text_dim)
                        .child("没有可显示的素材"),
                )
                .into_any_element();
        };

        body = body.child(
            div()
                .flex_1()
                .id("inspector-scroll")
            .overflow_scroll()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .p_4()
                        .child(
                            div()
                                .w_full()
                                .aspect_ratio(1.5)
                                .rounded_sm()
                                .overflow_hidden()
                                .child(thumbnail(item.thumb, palette)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_base()
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(palette.text)
                                        .child(item.display_name().to_string()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(palette.text_dim)
                                        .child(item.name().to_string()),
                                ),
                        ),
                ),
        );

        body = body
            .child(self.section("基本信息", self.sections.basic, palette, || {
                info_rows(
                    vec![
                        ("类型", item.kind.label().into()),
                        ("MIME", item.asset.mime_type.clone()),
                        ("大小", item.size_label()),
                        ("尺寸", item.dimensions.clone().map(|d| d.to_string()).unwrap_or_else(|| "—".into())),
                        ("时长", item.duration.clone().map(|d| d.to_string()).unwrap_or_else(|| "—".into())),
                        ("修改", item.modified_label()),
                    ],
                    palette,
                )
            }))
            .child(self.section("标签与分类", self.sections.tags, palette, || {
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(item.tags.iter().cloned().map(|t| tag(t, palette)))
                    .child(
                        div()
                            .text_xs()
                            .text_color(palette.text_dim)
                            .child(format!("集合：{}", item.collection)),
                    )
                    .into_any_element()
            }))
            .child(self.section("来源", self.sections.provenance, palette, || {
                info_rows(
                    vec![
                        ("来源", item.source().into()),
                        ("作者", item.author().into()),
                        ("链接", item.source_url.to_string()),
                    ],
                    palette,
                )
            }))
            .child(self.section("版权", self.sections.license, palette, || {
                info_rows(vec![("许可", item.license.to_string())], palette)
            }))
            .child(self.section("版本", self.sections.versions, palette, || {
                let mut rows = div().flex().flex_col().gap_2();
                for (version, note) in &item.version_notes {
                    rows = rows.child(
                        div()
                            .flex()
                            .justify_between()
                            .text_xs()
                            .text_color(palette.text_muted)
                            .child(format!("v{version}"))
                            .child(note.clone()),
                    );
                }
                rows.into_any_element()
            }))
            .child(self.section("存储位置", self.sections.storage, palette, || {
                info_rows(
                    vec![
                        ("模式", item.storage_label().into()),
                        ("路径", item.location.path.clone()),
                        ("资产 ID", item.short_id()),
                    ],
                    palette,
                )
            }));

        body.into_any_element()
    }

    fn section<F>(
        &self,
        title: &'static str,
        _expanded: bool,
        palette: Palette,
        content: F,
    ) -> gpui::AnyElement
    where
        F: FnOnce() -> gpui::AnyElement,
    {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .px(px(14.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(palette.line)
            .child(section_label(title, palette))
            .child(content())
            .into_any_element()
    }
}

fn info_rows(rows: Vec<(&'static str, String)>, palette: Palette) -> gpui::AnyElement {
    let mut body = div().flex().flex_col().gap_1();
    for (label, value) in rows {
        body = body.child(
            div()
                .flex()
                .items_start()
                .gap_2()
                .child(
                    div()
                        .w(px(56.0))
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(palette.text_dim)
                        .child(label),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(palette.text_muted)
                        .child(value),
                ),
        );
    }
    body.into_any_element()
}
