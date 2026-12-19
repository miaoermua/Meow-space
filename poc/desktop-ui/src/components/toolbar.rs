//! Top toolbar: search, view mode, sort, filter, sync and tasks.
//!
//! Sync and tasks are deliberately two distinct entries. Their status is
//! sample data only; no real sync / task execution happens in this POC.

use crate::components::common::{Icon, IconButton, draw_icon};
use crate::state::{AssetFilter, SortKey, UiState, ViewMode};
use crate::theme::Palette;
use gpui::{
    App, Bounds, ClickEvent, Context, Entity, EntityInputHandler, FocusHandle, Focusable,
    IntoElement, MouseButton, ParentElement, Render, SharedString, Styled, TextAlign, TextRun,
    UTF16Selection, Window, canvas, div, px,
    prelude::*,
};
use std::ops::Range;

/// Native text field used by the toolbar search box. Implements the platform
/// input handler so IME/composition still works, but draws just one line.
pub struct SearchField {
    pub text: String,
    focus_handle: FocusHandle,
    selection: Range<usize>,
}

impl SearchField {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            text: String::new(),
            focus_handle: cx.focus_handle(),
            selection: 0..0,
        }
    }

    fn range_from_utf16(&self, utf16: &Range<usize>) -> Range<usize> {
        let mut start = 0;
        let mut end = 0;
        let mut seen = 0usize;
        for (byte, _) in self.text.char_indices() {
            if seen == utf16.start {
                start = byte;
            }
            if seen == utf16.end {
                end = byte;
                break;
            }
            seen += 1;
        }
        if seen == utf16.start {
            start = self.text.len();
        }
        if seen >= utf16.end {
            end = self.text.len();
        }
        (start.min(self.text.len())..end.min(self.text.len())).into()
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.text.get(..range.start.min(self.text.len())).map(|s| s.chars().count()).unwrap_or(0)
            ..self.text.get(..range.end.min(self.text.len())).map(|s| s.chars().count()).unwrap_or(0)
    }
}

impl Focusable for SearchField {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for SearchField {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual.replace(self.range_to_utf16(&range));
        Some(self.text.get(range).unwrap_or("").to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selection),
            reversed: false,
        })
    }

    fn marked_text_range(&self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .map(|r| self.range_from_utf16(&r))
            .unwrap_or_else(|| self.selection.clone());
        let range = range.start.min(self.text.len())..range.end.min(self.text.len());
        self.text.replace_range(range.clone(), new_text);
        let caret = (range.start + new_text.len()).min(self.text.len());
        self.selection = caret..caret;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _selected_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_text_in_range(range_utf16, new_text, window, cx);
    }

    fn bounds_for_range(
        &mut self,
        _range: Range<usize>,
        bounds: Bounds<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<gpui::Pixels>> {
        Some(bounds)
    }

    fn selection_bounds_for_range(
        &mut self,
        _range: Range<usize>,
        bounds: Bounds<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Vec<Bounds<gpui::Pixels>> {
        vec![bounds]
    }

    fn character_index_for_point(
        &mut self,
        _point: gpui::Point<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selection = self.range_from_utf16(&range_utf16);
        cx.notify();
    }

    fn text_length_utf16(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<usize> {
        Some(self.text.chars().count())
    }
}

/// Search box wrapper: draws a native-input-enabled line with GPUI text
/// shaping; focus survives toolbar re-renders because it lives in its own view.
pub struct SearchBar {
    pub field: Entity<SearchField>,
}

impl SearchBar {
    pub fn new(field: Entity<SearchField>) -> Self {
        Self { field }
    }
}

impl Render for SearchBar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = crate::theme::Theme::get(cx).palette();
        let field = self.field.clone();
        let focus_handle = field.read(cx).focus_handle.clone();
        div()
            .id("search-field")
            .track_focus(&focus_handle)
            .flex()
            .items_center()
            .h(px(28.0))
            .w(px(220.0))
            .min_w(px(110.0))
            .px(px(8.0))
            .rounded_sm()
            .border_1()
            .border_color(palette.line)
            .bg(palette.panel_alt)
            .hover(|s| s.border_color(palette.thumb_mark))
            .on_mouse_down(MouseButton::Left, cx.listener(move |_view, _event, window, cx| {
                field.read(cx).focus_handle.clone().focus(window, cx);
            }))
            .child(SearchCanvas { field: self.field.clone(), palette })
    }
}

#[derive(gpui::IntoElement)]
struct SearchCanvas {
    field: Entity<SearchField>,
    palette: Palette,
}

impl gpui::RenderOnce for SearchCanvas {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let field = self.field.clone();
        let palette = self.palette;
        canvas(
            move |bounds, _window: &mut Window, _cx: &mut App| bounds,
            move |bounds, _, window: &mut Window, cx: &mut App| {
                let (is_empty, text, focus_handle) = {
                    let this = field.read(cx);
                    let empty = this.text.is_empty();
                    let value = if empty { "搜索素材、标签…".to_string() } else { this.text.clone() };
                    (empty, value, this.focus_handle.clone())
                };
                let runs = [TextRun {
                    len: text.len(),
                    font: gpui::font(crate::theme::UI_FONT.clone()),
                    color: if is_empty { palette.text_dim.into() } else { palette.text.into() },
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }];
                let line = window.text_system().shape_line(
                    SharedString::from(text.to_string()),
                    px(13.0),
                    &runs,
                    None,
                );
                let _ = line.paint(bounds.origin, bounds.size.height, TextAlign::Left, None, window, cx);
                window.handle_input(
                    &focus_handle,
                    gpui::ElementInputHandler::new(bounds, field.clone()),
                    cx,
                );
            },
        )
    }
}

/// The toolbar row. `cx` is the app context (not the root view): each control
/// uses `cx.listener` bound to its own view or calls the icon dispatch hook.
pub fn toolbar(
    state: &UiState,
    search: &Entity<SearchBar>,
    palette: Palette,
    cx: &mut App,
) -> gpui::AnyElement {
    let search = search.clone();
    let view_button = |id: &'static str, icon: Icon, on: bool| {
        IconButton::new(id, icon, palette)
            .selected(on)
            .into_any_element()
    };

    let sort_label = format!("{} {}", state.sort.label(), if state.sort_desc { "↓" } else { "↑" });

    div()
        .flex()
        .items_center()
        .h(px(48.0))
        .px(px(14.0))
        .gap_2()
        .bg(palette.panel)
        .border_b_1()
        .border_color(palette.line)
        .child(
            div()
                .flex_1()
                .min_w(px(140.0))
                .flex()
                .items_center()
                .gap_2()
                .child(search.clone())
                .child(view_button("view-grid", Icon::Grid, state.view == ViewMode::Grid))
                .child(view_button("view-list", Icon::List, state.view == ViewMode::List))
                .child(
                    div()
                        .id("sort")
                        .h(px(26.0))
                        .px(px(8.0))
                        .flex()
                        .items_center()
                        .rounded_sm()
                        .text_sm()
                        .text_color(palette.text)
                        .hover(|s| s.bg(palette.hover))
                        .on_click(|_: &ClickEvent, _win: &mut Window, cx: &mut App| {
                            crate::components::common::dispatch_icon("sort", cx);
                        })
                        .child(sort_label),
                )
                .child(
                    div()
                        .id("filter")
                        .h(px(26.0))
                        .px(px(8.0))
                        .flex()
                        .items_center()
                        .gap_1()
                        .rounded_sm()
                        .text_sm()
                        .text_color(if state.filter == AssetFilter::All {
                            palette.text_muted
                        } else {
                            palette.text
                        })
                        .hover(|s| s.bg(palette.hover))
                        .on_click(|_: &ClickEvent, _win: &mut Window, cx: &mut App| {
                            crate::components::common::dispatch_icon("filter", cx);
                        })
                        .child(state.filter.label())
                        .child(draw_icon(Icon::Filter, palette)),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .id("sync-status")
                        .flex()
                        .items_center()
                        .gap_2()
                        .h(px(26.0))
                        .px(px(8.0))
                        .rounded_sm()
                        .hover(|s| s.bg(palette.hover))
                        .on_click(|_: &ClickEvent, _: &mut Window, cx: &mut App| {
                            crate::components::common::dispatch_icon("sync", cx);
                        })
                        .child(
                            div()
                                .w(px(6.0))
                                .h(px(6.0))
                                .rounded_full()
                                .bg(palette.thumb_mark),
                        )
                        .child("已同步")
                        .text_sm()
                        .text_color(palette.text_muted),
                )
                .child(view_button("sync", Icon::Sync, false))
                .child(
                    div()
                        .w(px(1.0))
                        .h(px(18.0))
                        .bg(palette.line),
                )
                .child(
                    div()
                        .id("task-status")
                        .flex()
                        .items_center()
                        .gap_2()
                        .h(px(26.0))
                        .px(px(8.0))
                        .rounded_sm()
                        .hover(|s| s.bg(palette.hover))
                        .on_click(|_: &ClickEvent, _: &mut Window, cx: &mut App| {
                            crate::components::common::dispatch_icon("tasks", cx);
                        })
                        .child(state.task_status.clone())
                        .text_sm()
                        .text_color(palette.text_muted),
                )
                .child(view_button("tasks", Icon::Tasks, false)),
        )
        .into_any_element()
}

#[allow(dead_code)]
fn _cycle_sort(state: &mut UiState) {
    state.sort = match state.sort {
        SortKey::Name => SortKey::Modified,
        SortKey::Modified => SortKey::Size,
        SortKey::Size => SortKey::Kind,
        SortKey::Kind => SortKey::Name,
    };
    state.sort_desc = !state.sort_desc;
}
