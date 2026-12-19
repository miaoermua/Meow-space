//! Lucide icons, loaded from `assets/icons/*.svg`.
//!
//! The design spec (§6) forbids Emoji and bare Unicode glyphs as icons, so
//! every icon in the UI comes from this module. GPUI's `svg()` element reads
//! the file from disk and paints it through the alpha mask, tinted by
//! `.text_color()` — which is how a single SVG serves both the resting
//! (`text_secondary`) and selected (`text_primary`) states.

use gpui::{Hsla, SharedString, Styled, px, svg};
use std::path::PathBuf;
use std::sync::LazyLock;

/// Root of the bundled icon directory, resolved relative to this source file
/// so the binary works regardless of the current working directory.
static ICON_DIR: LazyLock<PathBuf> = LazyLock::new(|| {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("assets")
        .join("icons")
});

/// Absolute path of a bundled Lucide icon.
pub fn icon_path(name: &str) -> PathBuf {
    ICON_DIR.join(format!("{name}.svg"))
}

/// The Lucide icon names this UI is allowed to use.
///
/// Keeping the list closed makes it easy to audit that no Unicode/Emoji
/// stand-in slipped in.
pub const ICON_NAMES: [&str; 29] = [
    "audio-lines",
    "chevron-down",
    "chevron-right",
    "clock",
    "file",
    "file-archive",
    "file-audio",
    "file-image",
    "file-text",
    "file-video",
    "folder",
    "folder-plus",
    "grid-2x2",
    "heart",
    "history",
    "image",
    "layout-grid",
    "list",
    "list-tree",
    "plus",
    "refresh-cw",
    "search",
    "shield-check",
    "settings",
    "shapes",
    "tags",
    "trash-2",
    "video",
    "x",
];

/// Render a Lucide icon tinted with `color`.
pub fn icon(name: &str, color: Hsla, size: f32) -> gpui::Svg {
    svg()
        .external_path(SharedString::from(icon_path(name).to_string_lossy()))
        .size(px(size))
        .text_color(color)
}

/// The standard 18px icon.
pub fn icon_sm(name: &str, color: Hsla) -> gpui::Svg {
    icon(name, color, crate::tokens::ICON_SIZE)
}

/// The 48px empty-state icon.
pub fn icon_lg(name: &str, color: Hsla) -> gpui::Svg {
    icon(name, color, crate::tokens::ICON_SIZE_LARGE)
}

/// A Lucide icon that is deliberately faint — used for "no thumbnail" cells.
pub fn icon_faint(name: &str, color: Hsla, size: f32) -> gpui::Svg {
    icon(name, color.opacity(0.45), size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_referenced_icon_exists_on_disk() {
        for name in ICON_NAMES {
            let path = icon_path(name);
            assert!(path.exists(), "missing Lucide icon: {}", name);
        }
    }

    #[test]
    fn icons_are_svg_not_unicode() {
        for name in ICON_NAMES {
            let content = std::fs::read_to_string(icon_path(name)).unwrap();
            assert!(
                content.trim_start().starts_with("<svg"),
                "icon {} is not an SVG document",
                name
            );
        }
    }
}
