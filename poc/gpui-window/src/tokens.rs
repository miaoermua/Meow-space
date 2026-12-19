//! Typography, spacing and control-size tokens from
//! `docs/design/design-spec.md` §2–§4.

use gpui::{Font, FontFeatures, FontWeight, SharedString, px};
use std::sync::Arc;

/// Interface typeface. CJK glyphs fall through to the fallback stack
/// (`Noto Sans SC` → `PingFang SC` → system UI font).
pub const FONT_UI: &str = "Inter";
pub const FONT_UI_FALLBACKS: [&str; 3] = ["Noto Sans SC", "PingFang SC", ".SystemUIFont"];

/// Monospace typeface for hashes, sizes and durations.
pub const FONT_MONO: &str = "JetBrains Mono";
pub const FONT_MONO_FALLBACKS: [&str; 2] = ["Menlo", "monospace"];

/// Tabular figures — required for hash and file-size columns so digits keep
/// a constant width.
pub fn tabular_nums() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".to_string(), 1)]))
}

/// The UI font, with the CJK fallback stack attached.
pub fn ui_font() -> Font {
    let mut f = Font {
        family: SharedString::from(FONT_UI),
        features: FontFeatures::default(),
        fallbacks: Some(gpui::FontFallbacks::from_fonts(
            FONT_UI_FALLBACKS
                .iter()
                .map(|s| s.to_string())
                .collect::<Vec<_>>(),
        )),
        weight: FontWeight::NORMAL,
        style: gpui::FontStyle::Normal,
    };
    f.weight = FontWeight::NORMAL;
    f
}

/// The monospace font with tabular figures enabled.
pub fn mono_font() -> Font {
    let mut f = Font {
        family: SharedString::from(FONT_MONO),
        features: tabular_nums(),
        fallbacks: Some(gpui::FontFallbacks::from_fonts(
            FONT_MONO_FALLBACKS
                .iter()
                .map(|s| s.to_string())
                .collect::<Vec<_>>(),
        )),
        weight: FontWeight::NORMAL,
        style: gpui::FontStyle::Normal,
    };
    f.weight = FontWeight::NORMAL;
    f
}

// ---- Type scale: size / line-height / weight ----

pub const DISPLAY_SIZE: f32 = 22.0;
pub const DISPLAY_LINE: f32 = 30.0;
pub const DISPLAY_WEIGHT: FontWeight = FontWeight::SEMIBOLD;

pub const TITLE_SIZE: f32 = 16.0;
pub const TITLE_LINE: f32 = 24.0;
pub const TITLE_WEIGHT: FontWeight = FontWeight::SEMIBOLD;

pub const BODY_SIZE: f32 = 14.0;
pub const BODY_LINE: f32 = 21.0;

/// Grid card name: 13px Medium.
pub const BODY_STRONG_SIZE: f32 = 13.0;
pub const BODY_STRONG_LINE: f32 = 18.0;
pub const BODY_STRONG_WEIGHT: FontWeight = FontWeight::MEDIUM;

/// Grid card auxiliary text: 11px Secondary.
pub const CARD_META_SIZE: f32 = 11.0;
pub const CARD_META_LINE: f32 = 16.0;
/// File-type icon in the grid preview.
pub const CARD_ICON_SIZE: f32 = 30.0;

pub const CAPTION_SIZE: f32 = 12.0;
pub const CAPTION_LINE: f32 = 18.0;

pub const MICRO_SIZE: f32 = 11.0;
pub const MICRO_LINE: f32 = 16.0;

// ---- Spacing: 4px base, common 8 / 12 / 16 ----

pub const SPACE_1: f32 = 4.0;
pub const SPACE_2: f32 = 8.0;
pub const SPACE_3: f32 = 12.0;
pub const SPACE_4: f32 = 16.0;
/// Section gap in the Inspector (20px).
pub const SPACE_5: f32 = 20.0;

// ---- Radii: parent 12 → child 8 → control 6 ----

pub const RADIUS_PARENT: f32 = 12.0;
pub const RADIUS_CHILD: f32 = 8.0;
pub const RADIUS_CONTROL: f32 = 6.0;
pub const RADIUS_THUMBNAIL: f32 = 4.0;

// ---- Control sizes ----

pub const SIDEBAR_WIDTH: f32 = 220.0;
pub const SIDEBAR_ICON_WIDTH: f32 = 48.0;
pub const TOPBAR_HEIGHT: f32 = 44.0;
pub const INSPECTOR_WIDTH: f32 = 320.0;
pub const LIST_ROW_HEIGHT: f32 = 44.0;
/// Default control height (button / icon button / input frame).
pub const CONTROL_HEIGHT: f32 = 30.0;
/// Compact control height.
pub const CONTROL_HEIGHT_COMPACT: f32 = 26.0;
/// Input frame height.
pub const INPUT_HEIGHT: f32 = 32.0;
pub const BUTTON_PADDING_X: f32 = 10.0;
/// Gap between an icon and its label inside a button.
pub const BUTTON_ICON_GAP: f32 = 6.0;
/// Icon size inside a button.
pub const ICON_SIZE_BUTTON: f32 = 14.0;
/// Icon size inside an icon button.
pub const ICON_SIZE_ICON_BUTTON: f32 = 16.0;
/// Grid gap (cards).
pub const GRID_GAP: f32 = 12.0;
pub const INSPECTOR_EDGE_WIDTH: f32 = 8.0;
pub const SELECTED_BAR_WIDTH: f32 = 2.0;

/// The four grid density stops.
pub const GRID_STOPS: [f32; 4] = [96.0, 128.0, 160.0, 224.0];

/// Icon size for Lucide glyphs.
pub const ICON_SIZE: f32 = 18.0;
/// Icon size inside the segmented view switch.
pub const ICON_SIZE_SEGMENTED: f32 = 16.0;
/// Large icon used by the empty state.
pub const ICON_SIZE_LARGE: f32 = 48.0;
/// Small status dot (sync state).
pub const STATUS_DOT_SIZE: f32 = 4.0;

/// Responsive breakpoints.
pub const INSPECTOR_COLLAPSE_WIDTH: f32 = 900.0;
pub const SIDEBAR_COLLAPSE_WIDTH: f32 = 800.0;

/// Helper: convert a token to GPUI pixels.
pub fn px_f(v: f32) -> gpui::Pixels {
    px(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_stops_match_the_spec() {
        assert_eq!(GRID_STOPS, [96.0, 128.0, 160.0, 224.0]);
    }

    #[test]
    fn control_sizes_match_the_spec() {
        assert_eq!(SIDEBAR_WIDTH, 220.0);
        assert_eq!(TOPBAR_HEIGHT, 44.0);
        assert_eq!(INSPECTOR_WIDTH, 320.0);
        assert_eq!(LIST_ROW_HEIGHT, 44.0);
        assert_eq!(CONTROL_HEIGHT, 30.0);
        assert_eq!(CONTROL_HEIGHT_COMPACT, 26.0);
        assert_eq!(INPUT_HEIGHT, 32.0);
        assert_eq!(BUTTON_PADDING_X, 10.0);
        assert_eq!(BUTTON_ICON_GAP, 6.0);
        assert_eq!(ICON_SIZE_BUTTON, 14.0);
        assert_eq!(ICON_SIZE_ICON_BUTTON, 16.0);
        assert_eq!(GRID_GAP, 12.0);
    }

    #[test]
    fn tabular_nums_feature_is_enabled_for_mono() {
        let f = mono_font();
        assert!(
            f.features
                .tag_value_list()
                .iter()
                .any(|(t, v)| t == "tnum" && *v == 1)
        );
        // The UI font must NOT force tabular figures.
        let ui = ui_font();
        assert!(ui.features.tag_value_list().is_empty());
    }
}
