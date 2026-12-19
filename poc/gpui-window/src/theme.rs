//! The single source of truth for every color in the UI.
//!
//! Rule from `docs/design/design-spec.md` §1: all colors come from this
//! struct — never scatter `rgb()` / `rgba()` / hex literals in components.

use gpui::{Hsla, hsla};

/// Semantic state colors.
///
/// Core does not expose any real warning / positive / error state yet, so
/// these stay **unassigned**: the spec reserves the semantic slot but forbids
/// showing a color for a state that does not exist. When Core grows a real
/// state, fill the matching field here — and only there.
#[derive(Clone, Copy)]
pub struct StateColors {
    pub warning: Option<Hsla>,
    pub positive: Option<Hsla>,
    pub error: Option<Hsla>,
}

impl StateColors {
    const fn none() -> Self {
        Self {
            warning: None,
            positive: None,
            error: None,
        }
    }
}

/// Black / white / gray palette. Every value below is one of the two
/// documented sets from the design spec — there is no third mode.
#[derive(Clone, Copy)]
pub struct Theme {
    /// Main background (window).
    pub bg0: Hsla,
    /// Cards, row hover, sidebar selection.
    pub bg1: Hsla,
    /// Overlays / tooltips.
    pub bg2: Hsla,
    /// Media viewer / label strip containers.
    pub bg_inset: Hsla,
    /// Primary text.
    pub text_primary: Hsla,
    /// Secondary text, unselected icons.
    pub text_secondary: Hsla,
    /// Tertiary text, placeholders, column headers.
    pub text_tertiary: Hsla,
    /// Dividers / card hairlines.
    pub border: Hsla,
    /// Selected indicator bar + text selection highlight. Dark gray on
    /// purpose — a small area, never a bright accent.
    pub accent: Hsla,
    /// Semantic state slots (currently unassigned).
    pub state: StateColors,
}

/// Which appearance the user asked for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AppearanceMode {
    Light,
    Dark,
    FollowSystem,
}

impl AppearanceMode {
    pub const ALL: [AppearanceMode; 3] = [
        AppearanceMode::Light,
        AppearanceMode::Dark,
        AppearanceMode::FollowSystem,
    ];

    pub fn label(self) -> &'static str {
        match self {
            AppearanceMode::Light => "浅色",
            AppearanceMode::Dark => "深色",
            AppearanceMode::FollowSystem => "跟随系统",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "light" => Some(AppearanceMode::Light),
            "dark" => Some(AppearanceMode::Dark),
            "system" => Some(AppearanceMode::FollowSystem),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            AppearanceMode::Light => "light",
            AppearanceMode::Dark => "dark",
            AppearanceMode::FollowSystem => "system",
        }
    }
}

impl Theme {
    /// Dark is the default appearance.
    pub fn dark() -> Self {
        Self {
            bg0: hsla(0.0667, 0.0667, 0.0667, 1.0),
            bg1: hsla(0.1098, 0.1098, 0.1098, 1.0),
            bg2: hsla(0.1490, 0.1490, 0.1490, 1.0),
            bg_inset: hsla(0.0392, 0.0392, 0.0392, 1.0),
            text_primary: hsla(0.9098, 0.9098, 0.9098, 1.0),
            text_secondary: hsla(0.5412, 0.5412, 0.5412, 1.0),
            text_tertiary: hsla(0.3529, 0.3529, 0.3529, 1.0),
            border: hsla(0.1804, 0.1804, 0.1804, 1.0),
            accent: hsla(0.2392, 0.2392, 0.2392, 1.0),
            state: StateColors::none(),
        }
    }

    pub fn light() -> Self {
        Self {
            bg0: hsla(0.9608, 0.9608, 0.9608, 1.0),
            bg1: hsla(1.0000, 1.0000, 1.0000, 1.0),
            bg2: hsla(0.9255, 0.9255, 0.9255, 1.0),
            bg_inset: hsla(0.9804, 0.9804, 0.9804, 1.0),
            text_primary: hsla(0.1020, 0.1020, 0.1020, 1.0),
            text_secondary: hsla(0.4314, 0.4314, 0.4314, 1.0),
            text_tertiary: hsla(0.6196, 0.6196, 0.6196, 1.0),
            border: hsla(0.8627, 0.8627, 0.8627, 1.0),
            accent: hsla(0.7804, 0.7804, 0.7804, 1.0),
            state: StateColors::none(),
        }
    }
}

/// Resolve the palette for a mode, given the current system appearance.
///
/// `system_is_dark` is true when the OS reports a dark appearance.
pub fn resolve(mode: AppearanceMode, system_is_dark: bool) -> Theme {
    match mode {
        AppearanceMode::Light => Theme::light(),
        AppearanceMode::Dark => Theme::dark(),
        AppearanceMode::FollowSystem => {
            if system_is_dark {
                Theme::dark()
            } else {
                Theme::light()
            }
        }
    }
}

/// Focus ring: 1px stroke plus a 3px halo at 25% accent opacity.
pub fn focus_ring(theme: &Theme) -> Hsla {
    theme.accent.opacity(0.25)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_is_the_default_palette() {
        let t = Theme::dark();
        assert_eq!(t.bg0, hsla(0.0667, 0.0667, 0.0667, 1.0));
        assert_eq!(t.bg1, hsla(0.1098, 0.1098, 0.1098, 1.0));
        assert_eq!(t.bg2, hsla(0.1490, 0.1490, 0.1490, 1.0));
        assert_eq!(t.bg_inset, hsla(0.0392, 0.0392, 0.0392, 1.0));
        assert_eq!(t.text_primary, hsla(0.9098, 0.9098, 0.9098, 1.0));
        assert_eq!(t.text_secondary, hsla(0.5412, 0.5412, 0.5412, 1.0));
        assert_eq!(t.text_tertiary, hsla(0.3529, 0.3529, 0.3529, 1.0));
        assert_eq!(t.border, hsla(0.1804, 0.1804, 0.1804, 1.0));
        assert_eq!(t.accent, hsla(0.2392, 0.2392, 0.2392, 1.0));
    }

    #[test]
    fn light_palette_matches_spec() {
        let t = Theme::light();
        assert_eq!(t.bg0, hsla(0.9608, 0.9608, 0.9608, 1.0));
        assert_eq!(t.bg1, hsla(1.0000, 1.0000, 1.0000, 1.0));
        assert_eq!(t.bg2, hsla(0.9255, 0.9255, 0.9255, 1.0));
        assert_eq!(t.bg_inset, hsla(0.9804, 0.9804, 0.9804, 1.0));
        assert_eq!(t.text_primary, hsla(0.1020, 0.1020, 0.1020, 1.0));
        assert_eq!(t.text_secondary, hsla(0.4314, 0.4314, 0.4314, 1.0));
        assert_eq!(t.text_tertiary, hsla(0.6196, 0.6196, 0.6196, 1.0));
        assert_eq!(t.border, hsla(0.8627, 0.8627, 0.8627, 1.0));
        assert_eq!(t.accent, hsla(0.7804, 0.7804, 0.7804, 1.0));
    }

    #[test]
    fn semantic_state_slots_stay_unassigned() {
        // Core exposes no real warning/positive/error state yet, so the
        // spec forbids painting one.
        let t = Theme::dark();
        assert!(t.state.warning.is_none());
        assert!(t.state.positive.is_none());
        assert!(t.state.error.is_none());
    }

    #[test]
    fn follow_system_resolves_to_the_system_palette() {
        assert_eq!(
            resolve(AppearanceMode::FollowSystem, true).bg0,
            Theme::dark().bg0
        );
        assert_eq!(
            resolve(AppearanceMode::FollowSystem, false).bg0,
            Theme::light().bg0
        );
        assert_eq!(resolve(AppearanceMode::Dark, false).bg0, Theme::dark().bg0);
        assert_eq!(resolve(AppearanceMode::Light, true).bg0, Theme::light().bg0);
    }

    #[test]
    fn appearance_mode_round_trips_through_strings() {
        for mode in AppearanceMode::ALL {
            assert_eq!(AppearanceMode::from_str(mode.as_str()), Some(mode));
        }
        assert_eq!(AppearanceMode::from_str("nope"), None);
    }
}
