//! Comfortable list view: name, kind, size, modified date and version.

use crate::components::common::thumbnail;
use crate::mock::MockAsset;
use crate::state::UiState;
use crate::theme::Palette;
use gpui::{
    App, ClickEvent, ElementId, IntoElement, MouseButton, MouseDownEvent, ParentElement, SharedString, InteractiveElement, StatefulInteractiveElement,
    Styled, Window, div, px, uniform_list,
};

pub fn list_view(state: &UiState, assets: &[MockAsset], palette: Palette) -> gpui::AnyElement {
    let selected = state.selected.clone();
    let assets = assets.to_vec();
    div()
        .size_full()
        .rounded_sm()
        .bg(palette.panel)
        .border_1()
        .border_color(palette.line)
        .overflow_hidden()
        .child(
            div()
                .flex()
                .h(px(36.0))
                .items_center()
                .px(px(12.0))
                .border_b_1()
                .border_color(palette.line)
                .text_xs()
                .text_color(palette.text_dim)
                .child(div().flex_1().min_w(px(140.0)).child("名称"))
                .child(div().w(px(70.0)).child("类型"))
                .child(div().w(px(80.0)).child("大小"))
                .child(div().w(px(130.0)).child("修改时间"))
                .child(div().w(px(48.0)).child("版本")),
        )
        .child(
            uniform_list(
                "asset-list",
                assets.len().max(1),
                move |range: std::ops::Range<usize>, _window: &mut Window, cx: &mut App| {
                    let mut rows = Vec::new();
                    for index in range {
                        if let Some(item) = assets.get(index) {
                            rows.push(row(item, index, selected.contains(&index), palette));
                        }
                    }
                    rows
                },
            )
            .size_full(),
        )
        .into_any_element()
}

fn row(item: &MockAsset, index: usize, selected: bool, palette: Palette) -> gpui::AnyElement {
    div()
        .id(ElementId::from(format!("list-{index}")))
        .flex()
        .items_center()
        .h(px(52.0))
        .px(px(12.0))
        .border_b_1()
        .border_color(palette.line)
        .bg(if selected { palette.selected } else { palette.panel })
        .text_color(if selected { palette.selected_text } else { palette.text })
        .hover(|s| s.bg(palette.hover))
        .on_mouse_down(
            MouseButton::Left,
            move |event: &MouseDownEvent, _window: &mut Window, cx: &mut App| {
                crate::components::grid::dispatch_select(index, event.modifiers.shift, cx);
            },
        )
        .on_click(|_: &ClickEvent, _: &mut Window, _: &mut App| {})
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .flex_1()
                .min_w(px(140.0))
                .child(
                    div()
                        .w(px(38.0))
                        .h(px(32.0))
                        .rounded_sm()
                        .overflow_hidden()
                        .child(thumbnail(item.thumb, palette)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_sm()
                                .truncate()
                                .font_weight(if selected {
                                    gpui::FontWeight::MEDIUM
                                } else {
                                    gpui::FontWeight::NORMAL
                                })
                                .child(SharedString::from(item.display_name().to_string())),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(palette.text_dim)
                                .truncate()
                                .child(SharedString::from(item.name().to_string())),
                        ),
                ),
        )
        .child(
            div()
                .w(px(70.0))
                .text_sm()
                .text_color(palette.text_muted)
                .child(item.kind.label()),
        )
        .child(
            div()
                .w(px(80.0))
                .text_sm()
                .text_color(palette.text_muted)
                .child(item.size_label()),
        )
        .child(
            div()
                .w(px(130.0))
                .text_sm()
                .text_color(palette.text_muted)
                .child(item.modified_label()),
        )
        .child(
            div()
                .w(px(48.0))
                .text_xs()
                .text_color(palette.text_dim)
                .child(format!("v{}", item.asset.latest_version)),
        )
        .into_any_element()
}
