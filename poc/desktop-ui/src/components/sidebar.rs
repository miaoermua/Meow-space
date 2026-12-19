//! Left navigation sidebar. Groups are plain rows, not separate cards.

use crate::components::common::{Icon, divider, draw_icon, section_label};
use crate::state::NavItem;
use crate::theme::Palette;
use gpui::{App, ClickEvent, IntoElement, ParentElement, Render, SharedString, Styled, Window, div, px, prelude::* };

#[derive(gpui::IntoElement)]
pub struct Sidebar {
    active: NavItem,
    collapsed: bool,
    palette: Palette,
}

/// Sidebar is a pure function of `UiState`, so the root view reuses one
/// element tree instead of owning an additional entity per frame.
pub fn sidebar(state: &crate::state::UiState, palette: Palette) -> gpui::AnyElement {
    Sidebar {
        active: state.nav,
        collapsed: state.sidebar_collapsed,
        palette,
    }
    .into_any_element()
}

impl gpui::RenderOnce for Sidebar {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let palette = self.palette;
        if self.collapsed {
            let mut rail = div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .gap_2()
                .py(px(12.0))
                .bg(palette.panel_alt)
                .border_r_1()
                .border_color(palette.line);
            for (index, item) in [
                NavItem::Inbox,
                NavItem::AllAssets,
                NavItem::Recent,
                NavItem::Favorites,
                NavItem::ProjectAtlas,
                NavItem::Collections,
                NavItem::LocalDisk,
            ]
            .into_iter()
            .enumerate()
            {
                let active = self.active == item;
                let id = SharedString::from(format!("nav-rail-{index}"));
                rail = rail.child(
                    div()
                        .id(id)
                        .w(px(32.0))
                        .h(px(32.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_sm()
                        .bg(if active { palette.selected } else { palette.panel })
                        .text_color(if active { palette.selected_text } else { palette.text_muted })
                        .hover(|s| s.bg(palette.hover).text_color(palette.text))
                        .on_click(|_: &ClickEvent, _: &mut Window, cx: &mut App| {
                            crate::components::common::dispatch_icon("toggle-sidebar", cx);
                        })
                        .child(item.label().chars().next().unwrap_or('·').to_string()),
                );
            }
            return rail;
        }

        let groups: [(&str, &[NavItem]); 4] = [
            ("工作空间", &[NavItem::Inbox, NavItem::AllAssets, NavItem::Recent, NavItem::Favorites]),
            ("项目", &[NavItem::ProjectAtlas, NavItem::ProjectMoodboard]),
            ("组织", &[NavItem::Collections, NavItem::Categories, NavItem::Tags]),
            ("位置", &[NavItem::LocalDisk, NavItem::ExternalDrive, NavItem::Nas, NavItem::Server]),
        ];

        let mut body = div()
            .w(px(210.0))
            .min_w(px(180.0))
            .size_full()
            .flex()
            .flex_col()
            .bg(palette.panel_alt)
            .border_r_1()
            .border_color(palette.line);

        body = body.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .h(px(42.0))
                .px(px(14.0))
                .text_sm()
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(palette.text)
                .child("Meow Desktop")
                .child(draw_icon(Icon::PanelToggle, palette)),
        );

        for (group, items) in groups {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px(px(10.0))
                    .pt(px(10.0))
                    .child(section_label(group, palette))
                    .children(items.iter().enumerate().map(|(index, item)| {
                        self.nav_row(*item, format!("nav-{group}-{index}"))
                    })),
            );
        }

        body = body
            .child(div().flex_1())
            .child(div().px(px(10.0)).child(divider(palette)))
            .child(self.nav_row2(NavItem::Inbox, "settings-entry", "设置"));
        body
    }
}

impl Sidebar {
    fn nav_row(&self, item: NavItem, id: impl Into<gpui::ElementId>) -> gpui::AnyElement {
        let palette = self.palette;
        let active = self.active == item;
        let label = SharedString::from(item.label());
        let row = div()
            .id(id)
            .flex()
            .items_center()
            .justify_between()
            .h(px(30.0))
            .px(px(10.0))
            .rounded_sm()
            .bg(if active { palette.selected } else { palette.panel_alt })
            .text_color(if active { palette.selected_text } else { palette.text })
            .font_weight(if active {
                gpui::FontWeight::MEDIUM
            } else {
                gpui::FontWeight::NORMAL
            })
            .text_sm()
            .hover(|s| s.bg(palette.hover).text_color(palette.text))
            .on_click({
                let nav_id = item as u32;
                move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                    crate::components::common::dispatch_icon(&format!("nav:{nav_id}"), cx);
                }
            })
            .child(label);
        match item.badge() {
            Some(badge) => row
                .child(div().text_xs().text_color(palette.text_dim).child(badge))
                .into_any_element(),
            None => row.into_any_element(),
        }
    }

    fn nav_row2(&self, _item: NavItem, id: &'static str, label: &str) -> gpui::AnyElement {
        let palette = self.palette;
        div()
            .id(id)
            .flex()
            .items_center()
            .h(px(36.0))
            .px(px(10.0))
            .rounded_sm()
            .text_sm()
            .text_color(palette.text_muted)
            .hover(|s| s.bg(palette.hover).text_color(palette.text))
            .on_click(|_: &ClickEvent, _: &mut Window, cx: &mut App| {
                crate::components::common::dispatch_icon("settings", cx);
            })
            .child(label.to_string())
            .into_any_element()
    }
}
