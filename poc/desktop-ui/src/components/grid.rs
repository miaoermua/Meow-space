//! Grid view. The generated thumbnail is the dominant visual element.

use crate::components::common::thumbnail;
use crate::mock::MockAsset;
use crate::state::UiState;
use crate::theme::Palette;
use gpui::{
    App, ClickEvent, ElementId, IntoElement, MouseButton, MouseDownEvent, ParentElement, SharedString, InteractiveElement, StatefulInteractiveElement,
    Styled, Window, div, px, uniform_list,
};

/// Grid rendered straight from the root view's state snapshot. Clicks are
/// routed through the app-level icon/selection dispatcher, so no child entity
/// needs to read DeskApp while DeskApp is rendering.
pub fn grid_view(state: &UiState, assets: &[MockAsset], palette: Palette) -> gpui::AnyElement {
    let columns = state.grid_columns();
    let rows = assets.len().div_ceil(columns);
    let selected = state.selected.clone();
    let selected_for_rows = selected.clone();
    let assets_for_rows = assets.to_vec();

    div()
        .size_full()
        .overflow_hidden()
        .child(
            uniform_list(
                "asset-grid-rows",
                rows.max(1),
                move |range: std::ops::Range<usize>, _window: &mut Window, cx: &mut App| {
                    let mut result = Vec::new();
                    for row in range {
                        let start = row * columns;
                        if start >= assets_for_rows.len() {
                            continue;
                        }
                        let mut cells = div().flex().gap_2().w_full().pb_2();
                        for column in 0..columns {
                            let index = start + column;
                            if let Some(item) = assets_for_rows.get(index) {
                                cells = cells.child(cell(
                                    item,
                                    index,
                                    selected_for_rows.contains(&index),
                                    palette,
                                ));
                            }
                        }
                        result.push(cells);
                    }
                    result
                },
            )
            .size_full(),
        )
        .into_any_element()
}

fn cell(
    item: &MockAsset,
    index: usize,
    selected: bool,
    palette: Palette,
) -> gpui::AnyElement {
    div()
        .id(ElementId::from(format!("grid-{index}")))
        .flex_1()
        .min_w(px(120.0))
        .flex()
        .flex_col()
        .gap_2()
        .p_2()
        .rounded_sm()
        .bg(if selected { palette.selected } else { palette.panel })
        .border_1()
        .border_color(if selected { palette.thumb_mark } else { palette.line })
        .on_mouse_down(
            MouseButton::Left,
            move |event: &MouseDownEvent, _window: &mut Window, cx: &mut App| {
                dispatch_select(index, event.modifiers.shift, cx);
            },
        )
        .on_click(|_: &ClickEvent, _: &mut Window, _: &mut App| {})
        .child(
            div()
                .w_full()
                .h(px(112.0))
                .overflow_hidden()
                .rounded_sm()
                .child(thumbnail(item.thumb, palette)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_sm()
                        .font_weight(if selected {
                            gpui::FontWeight::MEDIUM
                        } else {
                            gpui::FontWeight::NORMAL
                        })
                        .text_color(if selected { palette.selected_text } else { palette.text })
                        .truncate()
                        .child(SharedString::from(item.display_name().to_string())),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(palette.text_dim)
                        .child(format!("{} · {}", item.kind.label(), item.size_label())),
                ),
        )
        .into_any_element()
}

pub fn dispatch_select(index: usize, shift: bool, cx: &mut App) {
    if let Some(root) = crate::app::app_state() {
        root.update(cx, |app, cx| {
            app.state.select(index, shift);
            app.state.anchor = Some(index);
            cx.notify();
        });
    }
}
