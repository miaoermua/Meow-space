//! Center workspace: header, grid/list switch and the asset collection.

use crate::components::common::IconButton;
use crate::components::common::Icon;
use crate::components::grid::grid_view;
use crate::components::list::list_view;
use crate::mock::MockAsset;
use crate::state::UiState;
use crate::theme::Palette;
use gpui::{IntoElement, ParentElement, Styled, div, px};

/// Stateless workspace view: the root view passes a snapshot of state and the
/// visible assets on every frame. Child views never read DeskApp during its
/// own render pass, which would double-lease the entity in GPUI 0.3.
pub fn workspace_view(state: &UiState, assets: &[MockAsset], palette: Palette) -> gpui::AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .min_w_0()
        .bg(palette.app_bg)
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(px(18.0))
                .pt(px(16.0))
                .pb(px(12.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_lg()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(palette.text)
                                .child(state.nav.label()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(palette.text_dim)
                                .child(format!("{} 项 · {}", assets.len(), state.filter.label())),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            IconButton::new("workspace-grid", Icon::Grid, palette)
                                .selected(state.view == crate::state::ViewMode::Grid),
                        )
                        .child(
                            IconButton::new("workspace-list", Icon::List, palette)
                                .selected(state.view == crate::state::ViewMode::List),
                        ),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .px(px(18.0))
                .pb(px(12.0))
                .child(if state.view == crate::state::ViewMode::Grid {
                    grid_view(state, assets, palette)
                } else {
                    list_view(state, assets, palette)
                }),
        )
        .child(
            div()
                .h(px(28.0))
                .px(px(18.0))
                .flex()
                .items_center()
                .text_xs()
                .text_color(palette.text_dim)
                .child("单击选择 · Shift 范围选择 · 双击打开（本轮未实现）"),
        )
        .into_any_element()
}
