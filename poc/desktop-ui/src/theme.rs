//! Neutral color palette for the UI skeleton.
//!
//! No accent colors: every surface is warm white / gray / near black, and
//! selection is expressed with neutral background and weight changes only.

use gpui::{App, Application, AssetSource, FontWeight, SharedString, WindowAppearance, rgb};
use std::borrow::Cow;

/// Resolved colors for one appearance. All values are opaque gray steps.
#[derive(Clone, Copy)]
pub struct Palette {
    pub app_bg: gpui::Rgba,
    pub panel: gpui::Rgba,
    pub panel_alt: gpui::Rgba,
    pub text: gpui::Rgba,
    pub text_muted: gpui::Rgba,
    pub text_dim: gpui::Rgba,
    pub line: gpui::Rgba,
    pub hover: gpui::Rgba,
    pub selected: gpui::Rgba,
    pub selected_text: gpui::Rgba,
    pub thumb_bg: gpui::Rgba,
    pub thumb_mark: gpui::Rgba,
    pub warn: gpui::Rgba,
}

impl Palette {
    pub fn light() -> Self {
        Self {
            app_bg: rgb(0xf4f3f1).into(),
            panel: rgb(0xffffff).into(),
            panel_alt: rgb(0xfaf9f7).into(),
            text: rgb(0x30302e).into(),
            text_muted: rgb(0x6c6c68).into(),
            text_dim: rgb(0x96968f).into(),
            line: rgb(0xe4e3df).into(),
            hover: rgb(0xf1f0ed).into(),
            selected: rgb(0xe7e6e2).into(),
            selected_text: rgb(0x1b1b1a).into(),
            thumb_bg: rgb(0xeeedea).into(),
            thumb_mark: rgb(0xadada7).into(),
            warn: rgb(0x7a5b17).into(),
        }
    }

    pub fn dark() -> Self {
        Self {
            app_bg: rgb(0x171718).into(),
            panel: rgb(0x202021).into(),
            panel_alt: rgb(0x1a1a1b).into(),
            text: rgb(0xe6e6e3).into(),
            text_muted: rgb(0xa8a8a3).into(),
            text_dim: rgb(0x777772).into(),
            line: rgb(0x303032).into(),
            hover: rgb(0x29292b).into(),
            selected: rgb(0x343437).into(),
            selected_text: rgb(0xfafaf8).into(),
            thumb_bg: rgb(0x262628).into(),
            thumb_mark: rgb(0x6c6c70).into(),
            warn: rgb(0xd0ad68).into(),
        }
    }
}

/// Global appearance state. It is initialized once from the platform window
/// appearance and toggled from the native menu / keyboard shortcut.
pub struct Theme {
    pub dark: bool,
}

impl gpui::Global for Theme {}

impl Theme {
    pub fn get(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    pub fn palette(&self) -> Palette {
        if self.dark {
            Palette::dark()
        } else {
            Palette::light()
        }
    }

    pub fn toggle(cx: &mut App) {
        cx.global_mut::<Self>().dark = !cx.global::<Self>().dark;
        cx.refresh_windows();
    }

    pub fn set(dark: bool, cx: &mut App) {
        cx.global_mut::<Self>().dark = dark;
    }
}

/// Empty asset source: all thumbnails in this POC are drawn with GPUI paths,
/// so no on-disk resources are read.
#[derive(Default)]
pub struct NoAssets;

impl AssetSource for NoAssets {
    fn load(&self, _path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(None)
    }

    fn list(&self, _path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(vec![])
    }
}

/// Minimal application bootstrap shared by the binary.
pub fn application() -> Application {
    gpui_platform::application().with_assets(NoAssets)
}

/// Map the platform preference to our boolean at startup.
pub fn platform_is_dark(appearance: WindowAppearance) -> bool {
    matches!(appearance, WindowAppearance::Dark | WindowAppearance::VibrantDark)
}

/// App-wide font stacks. `.SystemUIFont` resolves to the native UI font on
/// macOS; the explicit families keep Chinese text on a neutral fallback face.
pub const UI_FONT: SharedString = SharedString::new_static(".SystemUIFont");
pub const MONO_FONT: SharedString = SharedString::new_static("Menlo");

pub fn body_weight() -> FontWeight {
    FontWeight::NORMAL
}
