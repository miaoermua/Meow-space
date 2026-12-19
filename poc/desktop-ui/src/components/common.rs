//! Small shared primitives: neutral buttons, labels, dividers, iconography.
//!
//! All icons and thumbnail marks are drawn with GPUI `canvas` paths (1.25pt
//! stroke, monochrome). No icon library, no colored glyphs, no images loaded.

use crate::mock::ThumbShape;
use crate::theme::Palette;
use gpui::{
    App, Bounds, Hsla, IntoElement, ParentElement, PathBuilder, Pixels, Point, RenderOnce,
    SharedString, InteractiveElement, StatefulInteractiveElement, Styled, Window, canvas, div, fill, point, px,
};

/// Generic neutral icon button. The parent view receives `id` via
/// `set_icon_handler`, so leaf components do not depend on the root type.
#[derive(IntoElement)]
pub struct IconButton {
    id: &'static str,
    icon: Icon,
    selected: bool,
    palette: Palette,
}

impl IconButton {
    pub fn new(id: &'static str, icon: Icon, palette: Palette) -> Self {
        Self { id, icon, selected: false, palette }
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }
}

impl RenderOnce for IconButton {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let palette = self.palette;
        let id = self.id;
        div()
            .id(id)
            .w(px(28.0))
            .h(px(26.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_sm()
            .bg(if self.selected { palette.selected } else { palette.panel })
            .hover(|s| s.bg(palette.hover))
            .on_click(move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                dispatch_icon(id, cx);
            })
            .child(draw_icon(self.icon, palette))
            .into_any_element()
    }
}

thread_local! {
    static ICON_HANDLER: std::cell::RefCell<Option<Box<dyn Fn(&str, &mut App)>>> =
        const { std::cell::RefCell::new(None) };
}

pub fn set_icon_handler(handler: impl Fn(&str, &mut App) + 'static) {
    ICON_HANDLER.with(|slot| *slot.borrow_mut() = Some(Box::new(handler)));
}

pub fn dispatch_icon(id: &str, cx: &mut App) {
    ICON_HANDLER.with(|slot| {
        if let Some(handler) = slot.borrow().as_ref() {
            handler(id, cx);
        }
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Grid,
    List,
    Sort,
    Filter,
    Sync,
    Tasks,
    ChevronRight,
    ChevronDown,
    Close,
    Back,
    Search,
    PanelToggle,
}

pub fn draw_icon(icon: Icon, palette: Palette) -> gpui::AnyElement {
    let color = palette.text_muted;
    canvas(
        move |bounds: Bounds<Pixels>, _window: &mut Window, _cx: &mut App| bounds,
        move |bounds: Bounds<Pixels>, _, window: &mut Window, _cx: &mut App| {
            let c = bounds.center();
            let r = (bounds.size.width.min(bounds.size.height) / 2.0 - px(3.0)).max(px(3.0));
            let mut path = PathBuilder::stroke(px(1.25));
            draw_path(&mut path, icon, c, r);
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .into_any_element()
}

fn draw_path(p: &mut PathBuilder, icon: Icon, c: Point<Pixels>, r: Pixels) {
    let (x, y) = (c.x, c.y);
    match icon {
        Icon::Grid => {
            for ox in [-px(r.as_f32() * 0.55), px(r.as_f32() * 0.55)] {
                for oy in [-px(r.as_f32() * 0.55), px(r.as_f32() * 0.55)] {
                    rect(p, point(x + ox, y + oy), px(r.as_f32() * 0.8), px(r.as_f32() * 0.8));
                }
            }
        }
        Icon::List => {
            for oy in [-px(r.as_f32() * 0.6), px(0.0), px(r.as_f32() * 0.6)] {
                p.move_to(point(x - r, y + oy));
                p.line_to(point(x + r, y + oy));
                p.move_to(point(x - r, y + oy - px(1.5)));
                p.line_to(point(x - r, y + oy + px(1.5)));
            }
        }
        Icon::Sort => {
            for (i, scale) in [1.0_f32, 0.7, 0.4].into_iter().enumerate() {
                let yy = y - r + px((i as f32) * 4.0);
                p.move_to(point(x - r, yy));
                p.line_to(point(x - r + px(r.as_f32() * 2.0 * scale), yy));
            }
        }
        Icon::Filter => {
            p.move_to(point(x - r, y - px(r.as_f32() * 0.7)));
            p.line_to(point(x + r, y - px(r.as_f32() * 0.7)));
            p.line_to(point(x + px(r.as_f32() * 0.2), y));
            p.line_to(point(x + px(r.as_f32() * 0.2), y + r));
            p.move_to(point(x - r, y - px(r.as_f32() * 0.7)));
            p.line_to(point(x + px(r.as_f32() * 0.2), y));
        }
        Icon::Sync => {
            p.move_to(point(x + r, y - px(r.as_f32() * 0.3)));
            p.line_to(point(x + px(r.as_f32() * 0.45), y - r));
            p.line_to(point(x - px(r.as_f32() * 0.7), y - r));
            p.line_to(point(x - r, y));
            p.line_to(point(x - px(r.as_f32() * 0.6), y + r));
            p.line_to(point(x + px(r.as_f32() * 0.7), y + r));
            p.line_to(point(x + r, y + px(r.as_f32() * 0.3)));
            p.move_to(point(x + px(r.as_f32() * 0.2), y));
            p.line_to(point(x + r, y + px(r.as_f32() * 0.3)));
            p.line_to(point(x + px(r.as_f32() * 0.2), y + px(r.as_f32() * 0.7)));
        }
        Icon::Tasks => {
            p.move_to(point(x - px(r.as_f32() * 0.9), y - px(r.as_f32() * 0.7)));
            p.line_to(point(x - px(r.as_f32() * 0.9), y + px(r.as_f32() * 0.7)));
            p.line_to(point(x - px(r.as_f32() * 0.3), y + r));
            p.line_to(point(x + r, y));
            p.move_to(point(x - px(r.as_f32() * 0.9), y + r * 0.5));
            p.line_to(point(x, y - r * 0.5));
        }
        Icon::ChevronRight => {
            p.move_to(point(x - px(r.as_f32() * 0.3), y - r));
            p.line_to(point(x + px(r.as_f32() * 0.6), y));
            p.line_to(point(x - px(r.as_f32() * 0.3), y + r));
        }
        Icon::ChevronDown => {
            p.move_to(point(x - r, y - px(r.as_f32() * 0.3)));
            p.line_to(point(x, y + px(r.as_f32() * 0.6)));
            p.line_to(point(x + r, y - px(r.as_f32() * 0.3)));
        }
        Icon::Close => {
            p.move_to(point(x - px(r.as_f32() * 0.7), y - px(r.as_f32() * 0.7)));
            p.line_to(point(x + px(r.as_f32() * 0.7), y + px(r.as_f32() * 0.7)));
            p.move_to(point(x + px(r.as_f32() * 0.7), y - px(r.as_f32() * 0.7)));
            p.line_to(point(x - px(r.as_f32() * 0.7), y + px(r.as_f32() * 0.7)));
        }
        Icon::Back => {
            p.move_to(point(x + r * 0.4, y - r));
            p.line_to(point(x - px(r.as_f32() * 0.6), y));
            p.line_to(point(x + r * 0.4, y + r));
            p.move_to(point(x - px(r.as_f32() * 0.6), y));
            p.line_to(point(x + r, y));
        }
        Icon::Search => {
            ellipse(p, point(x - px(r.as_f32() * 0.2), y - px(r.as_f32() * 0.2)), px(r.as_f32() * 0.6), px(r.as_f32() * 0.6));
            p.move_to(point(x + px(r.as_f32() * 0.2), y + px(r.as_f32() * 0.2)));
            p.line_to(point(x + r, y + r));
        }
        Icon::PanelToggle => {
            rect(p, c, r * 2.0, r * 1.8);
            p.move_to(point(x - px(r.as_f32() * 0.2), y - px(r.as_f32() * 0.9)));
            p.line_to(point(x - px(r.as_f32() * 0.2), y + px(r.as_f32() * 0.9)));
        }
    }
}

pub fn divider(palette: Palette) -> gpui::AnyElement {
    div().h(px(1.0)).w_full().bg(palette.line).into_any_element()
}

pub fn section_label(text: impl Into<SharedString>, palette: Palette) -> gpui::AnyElement {
    div()
        .text_xs()
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(palette.text_dim)
        .child(text.into())
        .into_any_element()
}

/// Neutral tag chip: thin outline, no fill.
pub fn tag(text: impl Into<SharedString>, palette: Palette) -> gpui::AnyElement {
    div()
        .px(px(7.0))
        .py(px(2.0))
        .rounded_sm()
        .border_1()
        .border_color(palette.line)
        .text_xs()
        .text_color(palette.text_muted)
        .child(text.into())
        .into_any_element()
}

/// Generated thumbnail preview: stroke-only marks on a neutral surface.
pub fn thumbnail(shape: ThumbShape, palette: Palette) -> gpui::AnyElement {
    let mark = palette.thumb_mark;
    let bg = palette.thumb_bg;
    canvas(
        move |bounds: Bounds<Pixels>, _window: &mut Window, _cx: &mut App| bounds,
        move |bounds: Bounds<Pixels>, _, window: &mut Window, _cx: &mut App| {
            window.paint_quad(fill(bounds, bg));
            let c = bounds.center();
            let w = bounds.size.width;
            let h = bounds.size.height;
            let mut p = PathBuilder::stroke(px(1.25));
            match shape {
                ThumbShape::Coastline => {
                    horizon(&mut p, c, w, h * 0.1);
                    p.move_to(point(c.x - w * 0.32, c.y + h * 0.16));
                    p.line_to(point(c.x - w * 0.05, c.y + h * 0.02));
                    p.line_to(point(c.x + w * 0.18, c.y + h * 0.20));
                    p.line_to(point(c.x + w * 0.32, c.y + h * 0.08));
                }
                ThumbShape::Mountain => {
                    p.move_to(point(c.x - w * 0.34, c.y + h * 0.20));
                    p.line_to(point(c.x - w * 0.08, c.y - h * 0.22));
                    p.line_to(point(c.x + w * 0.06, c.y - h * 0.02));
                    p.line_to(point(c.x + w * 0.22, c.y - h * 0.26));
                    p.line_to(point(c.x + w * 0.34, c.y + h * 0.20));
                    horizon(&mut p, c, w, h * 0.20);
                }
                ThumbShape::Portrait => {
                    ellipse(&mut p, point(c.x, c.y - h * 0.12), w * 0.10, h * 0.12);
                    p.move_to(point(c.x - w * 0.22, c.y + h * 0.30));
                    p.line_to(point(c.x - w * 0.12, c.y + h * 0.02));
                    p.line_to(point(c.x + w * 0.12, c.y + h * 0.02));
                    p.line_to(point(c.x + w * 0.22, c.y + h * 0.30));
                }
                ThumbShape::Architecture => {
                    for i in -2..=2 {
                        let x = c.x + px(i as f32 * w.as_f32()) * 0.13;
                        p.move_to(point(x, c.y - h * 0.28));
                        p.line_to(point(x, c.y + h * 0.28));
                    }
                    for i in -1..=2 {
                        let y = c.y + px(i as f32) * h.as_f32() * 0.12;
                        p.move_to(point(c.x - w * 0.28, y));
                        p.line_to(point(c.x + w * 0.28, y));
                    }
                }
                ThumbShape::FilmStrip => {
                    rect(&mut p, c, w * 0.62, h * 0.42);
                    for i in -2..=2 {
                        let x = c.x + px(i as f32 * w.as_f32()) * 0.12;
                        p.move_to(point(x, c.y - h * 0.30));
                        p.line_to(point(x, c.y - h * 0.24));
                        p.move_to(point(x, c.y + h * 0.24));
                        p.line_to(point(x, c.y + h * 0.30));
                    }
                }
                ThumbShape::Timeline => {
                    p.move_to(point(c.x - w * 0.34, c.y));
                    p.line_to(point(c.x + w * 0.34, c.y));
                    for i in -3..=3 {
                        let x = c.x + px(i as f32 * w.as_f32()) * 0.10;
                        p.move_to(point(x, c.y - h * 0.12));
                        p.line_to(point(x, c.y + h * 0.12));
                    }
                    rect(&mut p, point(c.x + w * 0.12, c.y), w * 0.22, h * 0.28);
                }
                ThumbShape::Waveform => {
                    for i in -8..=8 {
                        let x = c.x + px(i as f32 * w.as_f32()) * 0.043;
                        let amp = px(h.as_f32() * (0.06 + 0.20 * (((i as isize).unsigned_abs() % 5) as f32 / 4.0)));
                        p.move_to(point(x, c.y - amp));
                        p.line_to(point(x, c.y + amp));
                    }
                }
                ThumbShape::MusicNote => {
                    ellipse(&mut p, point(c.x - w * 0.12, c.y + h * 0.18), w * 0.08, h * 0.07);
                    p.move_to(point(c.x - w * 0.04, c.y + h * 0.18));
                    p.line_to(point(c.x - w * 0.04, c.y - h * 0.26));
                    p.line_to(point(c.x + w * 0.20, c.y - h * 0.18));
                    p.line_to(point(c.x + w * 0.20, c.y + h * 0.10));
                    ellipse(&mut p, point(c.x + w * 0.12, c.y + h * 0.10), w * 0.08, h * 0.07);
                }
                ThumbShape::TextPage => {
                    rect(&mut p, c, w * 0.48, h * 0.60);
                    for i in -2..=2 {
                        let y = c.y + px(i as f32) * h.as_f32() * 0.09;
                        p.move_to(point(c.x - w * 0.16, y));
                        p.line_to(point(c.x + w * 0.12, y));
                    }
                }
                ThumbShape::TablePage => {
                    rect(&mut p, c, w * 0.56, h * 0.48);
                    p.move_to(point(c.x, c.y - h * 0.24));
                    p.line_to(point(c.x, c.y + h * 0.24));
                    p.move_to(point(c.x - w * 0.28, c.y));
                    p.line_to(point(c.x + w * 0.28, c.y));
                }
                ThumbShape::Archive => {
                    rect(&mut p, c, w * 0.50, h * 0.56);
                    p.move_to(point(c.x - w * 0.25, c.y - h * 0.10));
                    p.line_to(point(c.x + w * 0.25, c.y - h * 0.10));
                    p.move_to(point(c.x, c.y - h * 0.10));
                    p.line_to(point(c.x, c.y + h * 0.06));
                }
                ThumbShape::FontSheet => {
                    rect(&mut p, c, w * 0.58, h * 0.42);
                    p.move_to(point(c.x - w * 0.18, c.y + h * 0.10));
                    p.line_to(point(c.x + w * 0.18, c.y + h * 0.10));
                    p.move_to(point(c.x - w * 0.18, c.y - h * 0.12));
                    p.line_to(point(c.x + w * 0.08, c.y - h * 0.12));
                }
            }
            if let Ok(path) = p.build() {
                window.paint_path(path, mark);
            }
        },
    )
    .size_full()
    .into_any_element()
}

fn rect(p: &mut PathBuilder, c: Point<Pixels>, w: Pixels, h: Pixels) {
    p.move_to(point(c.x - w / 2.0, c.y - h / 2.0));
    p.line_to(point(c.x + w / 2.0, c.y - h / 2.0));
    p.line_to(point(c.x + w / 2.0, c.y + h / 2.0));
    p.line_to(point(c.x - w / 2.0, c.y + h / 2.0));
    p.close();
}

fn ellipse(p: &mut PathBuilder, c: Point<Pixels>, rx: Pixels, ry: Pixels) {
    p.move_to(point(c.x + rx, c.y));
    let _ = p.relative_arc_to(point(rx, ry), px(0.0), false, true, point(-rx * 2.0, px(0.0)));
}

fn horizon(p: &mut PathBuilder, c: Point<Pixels>, w: Pixels, y: Pixels) {
    p.move_to(point(c.x - w * 0.36, c.y + y));
    p.line_to(point(c.x + w * 0.36, c.y + y));
}
