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
    ///
    /// Values are the spec §1.1 dark palette, converted from hex to HSLA.
    /// Neutrals have hue 0 and saturation 0 — the lightness is the only
    /// varying channel (a previous revision accidentally filled all three
    /// channels with the lightness, tinting the whole UI).
    pub fn dark() -> Self {
        Self {
            bg0: hsla(0.0, 0.0, 0.0667, 1.0),            // #111111
            bg1: hsla(0.0, 0.0, 0.1098, 1.0),            // #1C1C1C
            bg2: hsla(0.0, 0.0, 0.1490, 1.0),            // #262626
            bg_inset: hsla(0.0, 0.0, 0.0392, 1.0),       // #0A0A0A
            text_primary: hsla(0.0, 0.0, 0.9098, 1.0),   // #E8E8E8
            text_secondary: hsla(0.0, 0.0, 0.5412, 1.0), // #8A8A8A
            text_tertiary: hsla(0.0, 0.0, 0.3529, 1.0),  // #5A5A5A
            border: hsla(0.0, 0.0, 0.1804, 1.0),         // #2E2E2E
            accent: hsla(0.0, 0.0, 0.2392, 1.0),         // #3D3D3D
            state: StateColors::none(),
        }
    }

    pub fn light() -> Self {
        Self {
            bg0: hsla(0.0, 0.0, 0.9608, 1.0),            // #F5F5F5
            bg1: hsla(0.0, 0.0, 1.0000, 1.0),            // #FFFFFF
            bg2: hsla(0.0, 0.0, 0.9255, 1.0),            // #ECECEC
            bg_inset: hsla(0.0, 0.0, 0.9804, 1.0),       // #FAFAFA
            text_primary: hsla(0.0, 0.0, 0.1020, 1.0),   // #1A1A1A
            text_secondary: hsla(0.0, 0.0, 0.4314, 1.0), // #6E6E6E
            text_tertiary: hsla(0.0, 0.0, 0.6196, 1.0),  // #9E9E9E
            border: hsla(0.0, 0.0, 0.8627, 1.0),         // #DCDCDC
            accent: hsla(0.0, 0.0, 0.7804, 1.0),         // #C7C7C7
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
        assert_eq!(t.bg0, hsla(0.0, 0.0, 0.0667, 1.0));
        assert_eq!(t.bg1, hsla(0.0, 0.0, 0.1098, 1.0));
        assert_eq!(t.bg2, hsla(0.0, 0.0, 0.1490, 1.0));
        assert_eq!(t.bg_inset, hsla(0.0, 0.0, 0.0392, 1.0));
        assert_eq!(t.text_primary, hsla(0.0, 0.0, 0.9098, 1.0));
        assert_eq!(t.text_secondary, hsla(0.0, 0.0, 0.5412, 1.0));
        assert_eq!(t.text_tertiary, hsla(0.0, 0.0, 0.3529, 1.0));
        assert_eq!(t.border, hsla(0.0, 0.0, 0.1804, 1.0));
        assert_eq!(t.accent, hsla(0.0, 0.0, 0.2392, 1.0));
    }

    #[test]
    fn light_palette_matches_spec() {
        let t = Theme::light();
        assert_eq!(t.bg0, hsla(0.0, 0.0, 0.9608, 1.0));
        assert_eq!(t.bg1, hsla(0.0, 0.0, 1.0000, 1.0));
        assert_eq!(t.bg2, hsla(0.0, 0.0, 0.9255, 1.0));
        assert_eq!(t.bg_inset, hsla(0.0, 0.0, 0.9804, 1.0));
        assert_eq!(t.text_primary, hsla(0.0, 0.0, 0.1020, 1.0));
        assert_eq!(t.text_secondary, hsla(0.0, 0.0, 0.4314, 1.0));
        assert_eq!(t.text_tertiary, hsla(0.0, 0.0, 0.6196, 1.0));
        assert_eq!(t.border, hsla(0.0, 0.0, 0.8627, 1.0));
        assert_eq!(t.accent, hsla(0.0, 0.0, 0.7804, 1.0));
    }

    /// Spec §1.2 rule 1: the neutral gray scale is the only palette. Every
    /// token must be a true neutral (zero saturation) — this guards against
    /// an HSLA conversion mistake tinting the UI.
    #[test]
    fn every_token_is_a_true_neutral() {
        for theme in [Theme::dark(), Theme::light()] {
            let tokens = [
                theme.bg0,
                theme.bg1,
                theme.bg2,
                theme.bg_inset,
                theme.text_primary,
                theme.text_secondary,
                theme.text_tertiary,
                theme.border,
                theme.accent,
            ];
            for token in tokens {
                assert_eq!(token.s, 0.0, "token is not neutral: {:?}", token);
            }
        }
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
