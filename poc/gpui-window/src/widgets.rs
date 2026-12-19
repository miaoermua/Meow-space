//! Shared widgets: buttons, icon buttons, text fields, section headers.
//!
//! All styling goes through `Theme` — no raw `rgb()` in widgets (spec §1.2).
//! States: Default / Hover / Pressed / Focus / Disabled. Focus uses GPUI's
//! `focus_visible` style (keyboard navigation only) with a 2px neutral border.

use gpui::prelude::*;
use gpui::{
    AnyElement, AnyView, App, ClickEvent, Context, FocusHandle, InteractiveElement,
    IntoElement, ParentElement, Pixels, Render, SharedString, StatefulInteractiveElement, Styled,
    Window, div, px, relative,
};
use std::sync::Arc;

use crate::theme::Theme;
use crate::tokens as t;

/// Button style variant.
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonStyle {
    /// Dark solid surface with light text.
    Primary,
    /// Light gray surface (bg2), primary text.
    Secondary,
    /// Transparent, hover reveals a neutral surface.
    Ghost,
}

/// A text button with an optional Lucide icon.
///
/// Height 30px, horizontal padding 10px, icon 14px, icon–text gap 6px,
/// radius 6px, 12px font. Three neutral variants; disabled lowers contrast.
pub fn button(
    id: &'static str,
    label: &str,
    theme: &Theme,
    primary: bool,
    enabled: bool,
) -> gpui::Stateful<gpui::Div> {
    button_styled(id, label, None, theme, if primary { ButtonStyle::Primary } else { ButtonStyle::Secondary }, enabled)
}

/// Button with explicit style and optional icon name.
#[allow(dead_code)]
pub fn button_with(
    id: &'static str,
    label: &str,
    icon: Option<&'static str>,
    theme: &Theme,
    style: ButtonStyle,
    enabled: bool,
) -> gpui::Stateful<gpui::Div> {
    button_styled(id, label, icon, theme, style, enabled)
}

fn button_styled(
    id: &'static str,
    label: &str,
    icon: Option<&'static str>,
    theme: &Theme,
    style: ButtonStyle,
    enabled: bool,
) -> gpui::Stateful<gpui::Div> {
    let (bg, fg, border) = if !enabled {
        (theme.bg_inset, theme.text_tertiary, theme.border)
    } else {
        match style {
            ButtonStyle::Primary => (theme.inverted_bg, theme.inverted_fg, theme.inverted_bg),
            ButtonStyle::Secondary => (theme.bg1, theme.text_primary, theme.border_control),
            ButtonStyle::Ghost => (theme.bg0, theme.text_primary, theme.bg0),
        }
    };
    let hover_bg = match style {
        ButtonStyle::Primary => theme.inverted_bg.opacity(0.86),
        ButtonStyle::Secondary | ButtonStyle::Ghost => theme.hover,
    };
    let hover_border = match style {
        ButtonStyle::Primary => theme.inverted_bg.opacity(0.86),
        ButtonStyle::Secondary => theme.border_control_hover,
        ButtonStyle::Ghost => theme.border,
    };
    let active_bg = match style {
        ButtonStyle::Primary => theme.inverted_bg.opacity(0.75),
        ButtonStyle::Secondary | ButtonStyle::Ghost => theme.pressed,
    };
    let mut el = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(t::BUTTON_ICON_GAP))
        .h(px(t::CONTROL_HEIGHT))
        .px(px(t::BUTTON_PADDING_X))
        .rounded(px(t::RADIUS_CONTROL))
        .bg(bg)
        .text_color(fg)
        .text_size(px(t::CAPTION_SIZE))
        .line_height(relative(t::CAPTION_LINE / t::CAPTION_SIZE))
        .border_1()
        .border_color(border)
        .when(enabled, |el| {
            el.cursor_pointer()
                .hover(move |s| s.bg(hover_bg).border_color(hover_border))
                .active(move |s| s.bg(active_bg))
        });
    if let Some(name) = icon {
        el = el.child(crate::icons::icon(name, fg, t::ICON_SIZE_BUTTON));
    }
    if !label.is_empty() {
        el = el.child(label.to_string());
    }
    el
}

/// A compact 26px button (same styling, reduced height).
#[allow(dead_code)]
pub fn button_compact(
    id: &'static str,
    label: &str,
    theme: &Theme,
    primary: bool,
    enabled: bool,
) -> gpui::Stateful<gpui::Div> {
    let (bg, fg, border) = if !enabled {
        (theme.bg_inset, theme.text_tertiary, theme.border)
    } else if primary {
        (theme.inverted_bg, theme.inverted_fg, theme.inverted_bg)
    } else {
        (theme.bg1, theme.text_primary, theme.border_control)
    };
    let hover_bg = if primary {
        theme.inverted_bg.opacity(0.86)
    } else {
        theme.hover
    };
    let hover_border = if primary {
        theme.inverted_bg.opacity(0.86)
    } else {
        theme.border_control_hover
    };
    let active_bg = if primary {
        theme.inverted_bg.opacity(0.75)
    } else {
        theme.pressed
    };
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(t::CONTROL_HEIGHT_COMPACT))
        .px(px(t::BUTTON_PADDING_X))
        .rounded(px(t::RADIUS_CONTROL))
        .bg(bg)
        .text_color(fg)
        .text_size(px(t::CAPTION_SIZE))
        .border_1()
        .border_color(border)
        .child(label.to_string())
        .when(enabled, |el| {
            el.cursor_pointer()
                .hover(move |s| s.bg(hover_bg).border_color(hover_border))
                .active(move |s| s.bg(active_bg))
        })
}

/// A 30×30 icon-only button with a 16px Lucide glyph.
///
/// Transparent by default, neutral hover/pressed from the Theme, lowered
/// contrast when disabled, and an optional active state for toggles.
pub fn icon_button(
    id: &'static str,
    icon: &'static str,
    theme: &Theme,
    enabled: bool,
    active: bool,
    tooltip: Option<&'static str>,
) -> gpui::Stateful<gpui::Div> {
    let fg = if !enabled {
        theme.text_tertiary
    } else if active {
        theme.text_primary
    } else {
        theme.text_secondary
    };
    let mut el = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(t::CONTROL_HEIGHT))
        .rounded(px(t::RADIUS_CONTROL))
        .text_color(fg)
        .when(active && enabled, |el| el.bg(theme.bg2));
    if let Some(tip) = tooltip {
        el = el.tooltip(tooltip_builder(tip, *theme));
    }
    if enabled {
        el = el
            .cursor_pointer()
            .hover(move |s| s.bg(theme.hover))
            .active(move |s| s.bg(theme.pressed));
    }
    el.child(crate::icons::icon(icon, fg, t::ICON_SIZE_ICON_BUTTON))
}

/// A tooltip payload view: caption text inside a bg2 surface.
pub struct TooltipView {
    text: SharedString,
    theme: Theme,
}

impl Render for TooltipView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        div()
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(t::RADIUS_CONTROL))
            .bg(theme.bg2)
            .border_1()
            .border_color(theme.border)
            .text_color(theme.text_secondary)
            .text_size(px(t::CAPTION_SIZE))
            .child(self.text.clone())
    }
}

/// Build a GPUI tooltip from a static caption + the current theme.
pub fn tooltip_builder(
    text: &'static str,
    theme: Theme,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |_window, cx| {
        cx.new(|_| TooltipView {
            text: text.into(),
            theme,
        })
        .into()
    }
}

/// Caption tooltip text inside a bg2 surface (direct embedding).
pub fn tooltip_div(text: &str, theme: &Theme) -> AnyElement {
    div()
        .px(px(8.0))
        .py(px(4.0))
        .rounded(px(t::RADIUS_CONTROL))
        .bg(theme.bg2)
        .border_1()
        .border_color(theme.border)
        .text_color(theme.text_secondary)
        .text_size(px(t::CAPTION_SIZE))
        .child(text.to_string())
        .into_any_element()
}

/// A search input. GPUI 0.3 has no built-in text field element, so this is
/// a focus-tracked div with key handling attached by the caller.
pub struct TextInputStyle {
    pub height: Pixels,
    pub width: Option<Pixels>,
}

/// Build the frame for a search / edit field with a 2px neutral focus ring.
///
/// Height 32px, horizontal padding 10px, radius 6px. Borders come from the
/// Theme (`border_control` / hover / focus); focus is keyboard-visible via
/// GPUI's `focus_visible` style on the tracked FocusHandle.
pub fn input_frame(
    id: &'static str,
    placeholder: &str,
    value: &str,
    focused: bool,
    theme: &Theme,
    width: Pixels,
) -> gpui::Stateful<gpui::Div> {
    let (fg, ph) = if value.is_empty() {
        (theme.text_secondary, theme.text_tertiary)
    } else {
        (theme.text_primary, theme.text_tertiary)
    };
    let border = if focused {
        theme.border_control_focus
    } else {
        theme.border_control
    };
    let mut el = div()
        .id(id)
        .flex()
        .items_center()
        .px(px(t::BUTTON_PADDING_X))
        .w(width)
        .h(px(t::INPUT_HEIGHT))
        .rounded(px(t::RADIUS_CONTROL))
        .bg(theme.bg1)
        .border_1()
        .border_color(border)
        .text_color(fg)
        .text_size(px(t::CAPTION_SIZE))
        .line_height(relative(t::CAPTION_LINE / t::CAPTION_SIZE))
        .overflow_hidden()
        .hover(move |s| s.border_color(theme.border_control_hover))
        .active(move |s| s.border_color(theme.border_control_focus))
        .focus_visible(move |s| {
            s.border_2()
                .border_color(theme.border_control_focus)
        });
    // If focused programmatically, also show the 2px ring (the caller tracks
    // focus separately; `focus_visible` only fires for keyboard focus).
    if focused {
        el = el.border_2().border_color(theme.border_control_focus);
    }
    if value.is_empty() {
        el = el.child(
            div()
                .text_color(ph)
                .text_size(px(t::CAPTION_SIZE))
                .child(placeholder.to_string()),
        );
    } else {
        el = el.child(
            div()
                .text_color(fg)
                .text_size(px(t::CAPTION_SIZE))
                .whitespace_nowrap()
                .child(value.to_string()),
        );
    }
    el
}

/// A caption, uppercase section header with letterspacing.
pub fn section_header(text: &str, theme: &Theme) -> gpui::Div {
    div()
        .px(px(t::SPACE_4))
        .pt(px(t::SPACE_3))
        .pb(px(t::SPACE_1))
        .text_color(theme.text_tertiary)
        .text_size(px(t::MICRO_SIZE))
        .line_height(relative(t::MICRO_LINE / t::MICRO_SIZE))
        .child(text.to_string())
}

/// The `dt/dd` pair used by the Inspector attribute list.
///
/// Label is fixed-width 72px in Secondary; value is Primary and flexible.
pub fn attribute_row(dt: &str, dd: &str, theme: &Theme, mono: bool) -> gpui::Div {
    div()
        .flex()
        .items_start()
        .gap_2()
        .pb(px(t::SPACE_1))
        .child(
            div()
                .w(px(72.0))
                .flex_shrink_0()
                .text_color(theme.text_secondary)
                .text_size(px(t::CAPTION_SIZE))
                .child(dt.to_string()),
        )
        .child(
            div()
                .flex_grow(1.0)
                .min_w_0()
                .text_color(theme.text_primary)
                .text_size(px(t::BODY_SIZE))
                .when(mono, |el| {
                    el.font_family(crate::tokens::FONT_MONO)
                        .font_features(crate::tokens::tabular_nums())
                })
                .child(dd.to_string()),
        )
}

/// Vertical spacer with the 4px-base scale.
pub fn spacer(h: f32) -> gpui::Div {
    div().h(px(h)).w_full()
}

/// Attach a click handler that also swallows the event (stateful divs).
pub fn on_click_stop(
    el: gpui::Stateful<gpui::Div>,
    f: impl Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    el.on_click(f)
}

/// Convenience: register a FocusHandle for keyboard input on a field.
pub fn track_focus(
    el: gpui::Stateful<gpui::Div>,
    focus: &FocusHandle,
) -> gpui::Stateful<gpui::Div> {
    el.track_focus(focus)
}

/// Helper used by list rows / grid cells: the 2px selected bar + bg1 rule.
pub fn selected_bar(theme: &Theme) -> gpui::Div {
    div()
        .w(px(t::SELECTED_BAR_WIDTH))
        .h_full()
        .flex_shrink_0()
        .bg(theme.accent)
}

/// Register a hover-callback style shared by rows and cells.
pub fn hover_bg(el: gpui::Stateful<gpui::Div>, theme: &Theme) -> gpui::Stateful<gpui::Div> {
    el.hover(move |s| s.bg(theme.bg1))
}

/// Build an on_click handler closure typed for cx.listener output.
pub type ClickHandler = Arc<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static>;

/// Compact monospace keyboard shortcut badge (e.g. `⌘F`, `ESC`).
pub fn kbd_badge(label: &str, theme: &Theme) -> gpui::Div {
    div()
        .flex_shrink_0()
        .px(px(5.0))
        .py(px(1.0))
        .rounded(px(t::RADIUS_THUMBNAIL))
        .bg(theme.bg_inset)
        .border_1()
        .border_color(theme.border)
        .font_family(t::FONT_MONO)
        .font_features(t::tabular_nums())
        .text_color(theme.text_tertiary)
        .text_size(px(10.0))
        .line_height(relative(1.3))
        .child(label.to_string())
}

/// The empty-state shell: large icon + message + optional button.
pub fn empty_state(
    icon: &'static str,
    message: &str,
    theme: &Theme,
    button: Option<AnyElement>,
) -> gpui::Div {
    let mut shell = div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_3()
        .size_full();
    shell = shell.child(crate::icons::icon_lg(icon, theme.text_tertiary));
    shell = shell.child(
        div()
            .text_color(theme.text_secondary)
            .text_size(px(t::BODY_SIZE))
            .child(message.to_string()),
    );
    if let Some(b) = button {
        shell = shell.child(b);
    }
    shell
}
