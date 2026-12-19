//! In-window settings workspace (not a modal, not the Inspector).

use crate::components::common::{Icon, divider, section_label};
use crate::state::{LayoutMode, SettingsSection, UiState};
use crate::theme::Palette;
use gpui::{
    App, ClickEvent, Context, IntoElement, ParentElement, Render, SharedString, Styled, Window, div,
    px,
    prelude::*,
};

pub struct SettingsPanel {
    section: SettingsSection,
    palette: Palette,
}

impl SettingsPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            section: SettingsSection::General,
            palette: crate::theme::Theme::get(cx).palette(),
        }
    }

    pub fn update_layout(&mut self, state: &UiState, cx: &mut Context<Self>) {
        self.palette = crate::theme::Theme::get(cx).palette();
    }
}

pub fn settings_view(state: &UiState, palette: Palette, cx: &mut App) -> gpui::AnyElement {
    let dark = crate::theme::Theme::get(cx).dark;
    let active = state.settings_section;
    let sections = [
            SettingsSection::General,
            SettingsSection::Connection,
            SettingsSection::Storage,
            SettingsSection::About,
        ];

    div()
            .size_full()
            .flex()
            .bg(palette.app_bg)
            .child(
                div()
                    .w(px(180.0))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .bg(palette.panel_alt)
                    .border_r_1()
                    .border_color(palette.line)
                    .child(
                        div()
                            .id("settings-back")
                            .flex()
                            .items_center()
                            .gap_2()
                            .h(px(30.0))
                            .px(px(10.0))
                            .rounded_sm()
                            .text_sm()
                            .text_color(palette.text)
                            .hover(|s| s.bg(palette.hover))
                            .on_click(|_: &ClickEvent, _: &mut Window, cx: &mut App| {
                                crate::components::common::dispatch_icon("back", cx);
                            })
                            .child(crate::components::common::draw_icon(Icon::Back, palette))
                            .child("返回资产"),
                    )
                    .child(divider(palette))
                    .children(sections.iter().enumerate().map(|(index, section)| {
                        let selected = active == *section;
                        div()
                            .id(SharedString::from(format!("settings-section-{index}")))
                            .flex()
                            .items_center()
                            .h(px(32.0))
                            .px(px(10.0))
                            .rounded_sm()
                            .bg(if selected { palette.selected } else { palette.panel_alt })
                            .text_color(if selected {
                                palette.selected_text
                            } else {
                                palette.text
                            })
                            .font_weight(if selected {
                                gpui::FontWeight::MEDIUM
                            } else {
                                gpui::FontWeight::NORMAL
                            })
                            .text_sm()
                            .hover(|s| s.bg(palette.hover))
                            .on_click(move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                                if let Some(app) = crate::app::app_state() {
                                    app.update(cx, |app, cx| {
                                        app.state.settings_section = sections[index];
                                        cx.notify();
                                    });
                                }
                            })
                            .child(section.label())
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(260.0))
                    .id("settings-scroll")
            .overflow_scroll()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_4()
                            .p_6()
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
                                            .child(active.label()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(palette.text_dim)
                                            .child("设置示例数据 · 仅用于布局验证"),
                                    ),
                            )
                            .child(settings_content(active, palette, dark)),
                    ),
            )
            .into_any_element()
 
}

fn settings_content(section: SettingsSection, palette: Palette, dark: bool) -> gpui::AnyElement {
        let mut body = div().flex().flex_col().gap_4();
        match section {
            SettingsSection::General => {
                body = body
                    .child(group("外观", palette, vec![
                        ("语言", "跟随系统 · 简体中文"),
                        ("主题", if dark { "深色" } else { "浅色" }),
                        ("启动行为", "登录时启动（示例）"),
                        ("快捷键", "⌘1 网格 · ⌘2 列表 · ⌘I 详情"),
                    ]));
            }
            SettingsSection::Connection => {
                body = body.child(group("Server", palette, vec![
                    ("地址", "https://server.example.invalid"),
                    ("连接状态", "未连接（示例）"),
                    ("设备", "本机 MacBook Pro"),
                    ("认证", "尚未登录（示例）"),
                ]));
            }
            SettingsSection::Storage => {
                body = body
                    .child(group("目录", palette, vec![
                        ("默认托管目录", "~/Meow/managed"),
                        ("缓存目录", "~/Meow/cache"),
                    ]))
                    .child(group("空间", palette, vec![
                        ("已使用", "18.4 GB"),
                        ("可用", "231 GB"),
                    ]));
            }
            SettingsSection::About => {
                body = body.child(group("Meow", palette, vec![
                    ("版本", "0.1.0-ui-skeleton"),
                    ("构建", "GPUI 0.3 · rustc 1.100.1"),
                    ("许可", "MIT"),
                    ("更新", "检查更新（本轮未实现）"),
                ]));
            }
        }
        body.into_any_element()
}

fn group(title: &'static str, palette: Palette, rows: Vec<(&'static str, &'static str)>) -> gpui::AnyElement {
    let mut body = div()
        .flex()
        .flex_col()
        .gap_3()
        .child(section_label(title, palette));
    for (label, value) in rows {
        body = body.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .py_2()
                .border_b_1()
                .border_color(palette.line)
                .text_sm()
                .child(div().text_color(palette.text_muted).child(label))
                .child(div().text_color(palette.text).child(value)),
        );
    }
    body.into_any_element()
}
