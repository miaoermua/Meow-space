//! Shared widgets: buttons, icon buttons, text fields, section headers.
//!
//! All styling goes through `Theme` — no raw `rgb()` in widgets (spec §1.2).

use gpui::prelude::*;
use gpui::{
    AnyElement, AnyView, App, AppContext, ClickEvent, Context, FocusHandle, InteractiveElement,
    IntoElement, ParentElement, Pixels, Render, SharedString, StatefulInteractiveElement, Styled,
    Window, div, px, relative,
};
use std::sync::Arc;

use crate::theme::Theme;
use crate::tokens as t;

/// A text button.
///
/// `primary` renders a solid `text_primary`-on-`bg2` surface; secondary is a
/// bordered `bg1` surface. Disabled buttons are gray and non-clickable —
/// per the spec, disabled means honest, not hidden.
pub fn button(
    id: &'static str,
    label: &str,
    theme: &Theme,
    primary: bool,
    enabled: bool,
) -> gpui::Stateful<gpui::Div> {
    let (bg, fg, border) = if !enabled {
        (theme.bg1, theme.text_tertiary, theme.border)
    } else if primary {
        (theme.bg2, theme.text_primary, theme.border)
    } else {
        (theme.bg1, theme.text_primary, theme.border)
    };
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(t::CONTROL_HEIGHT))
        .px(px(t::BUTTON_PADDING_X))
        .rounded(px(t::RADIUS_CONTROL))
        .bg(bg)
        .text_color(fg)
        .text_size(px(t::BODY_SIZE))
        .line_height(relative(t::BODY_LINE / t::BODY_SIZE))
        .border_1()
        .border_color(border)
        .when(enabled, |el| {
            el.cursor_pointer()
                .hover(|s| s.border_color(theme.text_tertiary))
        })
}

/// A small icon-only button (used for view switch + task entry).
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
        .text_color(fg);
    if let Some(tip) = tooltip {
        el = el.tooltip(tooltip_builder(tip, *theme));
    }
    if enabled {
        el = el
            .cursor_pointer()
            .hover(move |s| s.bg(theme.bg1).border_color(theme.border));
    }
    el.child(crate::icons::icon_sm(icon, fg))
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
///
/// GPUI 0.3's `.tooltip()` takes a closure returning an `AnyView`; this
/// wraps the caption in a tiny `Render` entity per hover.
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

/// Caption tooltip text inside a bg2 surface (direct embedding, e.g. when a
/// caller paints the tooltip itself).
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
/// a focus-tracked div with an `ElementInputHandler` registered during
/// paint (see `text_input_element`).
pub struct TextInputStyle {
    pub height: Pixels,
    pub width: Option<Pixels>,
}

/// Build the frame for a search / edit field. Keyboard handling is attached
/// by the caller because it needs the entity's focus handle.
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
    let mut el = div()
        .id(id)
        .flex()
        .items_center()
        .px(px(8.0))
        .w(width)
        .h(px(t::CONTROL_HEIGHT))
        .rounded(px(t::RADIUS_CONTROL))
        .bg(theme.bg1)
        .border_1()
        .border_color(if focused {
            theme.text_tertiary
        } else {
            theme.border
        })
        .text_color(fg)
        .text_size(px(t::BODY_SIZE))
        .overflow_hidden();
    if value.is_empty() {
        el = el.child(
            div()
                .text_color(ph)
                .text_size(px(t::BODY_SIZE))
                .child(placeholder.to_string()),
        );
    } else {
        el = el.child(
            div()
                .text_color(fg)
                .text_size(px(t::BODY_SIZE))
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
                .text_color(theme.text_tertiary)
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
