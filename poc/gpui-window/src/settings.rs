//! Local app settings, persisted as `settings.json` next to the database.
//!
//! Only settings with a *real* implementation live here (spec §7.7):
//! appearance mode and grid density. Anything else stays out until the
//! backing behavior exists.

use gpui::App;
use gpui::prelude::*;
use mw_core::Core;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::LazyLock;

use crate::theme::AppearanceMode;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    /// Light / dark / follow-system.
    #[serde(default)]
    pub appearance: AppearanceSetting,
    /// Index into `tokens::GRID_STOPS` (0..=3).
    #[serde(default = "default_grid_density")]
    pub grid_density: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppearanceSetting(pub String);

impl Default for AppearanceSetting {
    fn default() -> Self {
        // Dark is the default appearance (spec §1.1).
        Self("dark".to_string())
    }
}

impl AppearanceSetting {
    pub fn mode(&self) -> AppearanceMode {
        AppearanceMode::from_str(&self.0).unwrap_or(AppearanceMode::Dark)
    }
}

fn default_grid_density() -> usize {
    1 // 128px
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            appearance: AppearanceSetting::default(),
            grid_density: default_grid_density(),
        }
    }
}

impl Settings {
    pub fn grid_stop(&self) -> f32 {
        crate::tokens::GRID_STOPS
            .get(self.grid_density)
            .copied()
            .unwrap_or(128.0)
    }

    pub fn clamp_grid_density(&mut self) {
        if self.grid_density >= crate::tokens::GRID_STOPS.len() {
            self.grid_density = crate::tokens::GRID_STOPS.len() - 1;
        }
    }
}

/// Where `settings.json` lives: `~/.config/meow/settings.json`.
///
/// Deliberately outside the repository — the workspace must stay free of
/// generated config files.
fn user_settings_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| std::env::temp_dir().join("meow-config"));
    base.join("meow").join("settings.json")
}

/// Where `settings.json` lives: under the user's config directory.
static SETTINGS_PATH: LazyLock<PathBuf> = LazyLock::new(user_settings_path);

impl Settings {
    fn load_from(path: &PathBuf) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                let mut s: Settings = serde_json::from_str(&text).unwrap_or_default();
                s.clamp_grid_density();
                s
            }
            Err(_) => Self::default(),
        }
    }

    fn save_to(&self, path: &PathBuf) {
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, text);
        }
    }
}

/// Global settings handle (GPUI Global).
pub struct SettingsState {
    pub settings: Settings,
    path: PathBuf,
}

impl Default for SettingsState {
    fn default() -> Self {
        Self {
            settings: Settings::load_from(&SETTINGS_PATH),
            path: SETTINGS_PATH.clone(),
        }
    }
}

impl SettingsState {
    pub fn with_path(path: PathBuf) -> Self {
        let settings = Settings::load_from(&path);
        Self { settings, path }
    }

    pub fn save(&self) {
        self.settings.save_to(&self.path);
    }

    /// Set the appearance mode and persist it.
    pub fn set_appearance(&mut self, mode: AppearanceMode) {
        self.settings.appearance = AppearanceSetting(mode.as_str().to_string());
        self.save();
    }

    /// Set grid density (clamped to the 4 stops) and persist it.
    pub fn set_grid_density(&mut self, index: usize) {
        self.settings.grid_density = index.min(crate::tokens::GRID_STOPS.len() - 1);
        self.save();
    }
}

impl gpui::Global for SettingsState {}

/// Read-only access from render code.
pub fn settings(cx: &App) -> &Settings {
    &cx.global::<SettingsState>().settings
}

/// Update settings from anywhere (state handlers, listeners).
pub fn update<R>(cx: &mut App, f: impl FnOnce(&mut SettingsState) -> R) -> R {
    let mut state = cx.global_mut::<SettingsState>();
    let r = f(&mut state);
    state.save();
    r
}

/// Load settings from the user's config directory.
///
/// Kept out of the repository: `~/.config/meow/settings.json`.
pub fn init_global(cx: &mut App, _core: &Core) {
    let path = user_settings_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    cx.set_global(SettingsState::with_path(path));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_dark_and_128() {
        let s = Settings::default();
        assert_eq!(s.appearance.mode(), AppearanceMode::Dark);
        assert_eq!(s.grid_density, 1);
        assert_eq!(s.grid_stop(), 128.0);
    }

    #[test]
    fn grid_density_clamps_to_stops() {
        let mut s = Settings::default();
        s.grid_density = 99;
        s.clamp_grid_density();
        assert_eq!(s.grid_density, 3);
        assert_eq!(s.grid_stop(), 224.0);
    }

    #[test]
    fn round_trips_through_json() {
        let mut s = Settings::default();
        s.grid_density = 3;
        s.appearance = AppearanceSetting("system".into());
        let text = serde_json::to_string(&s).unwrap();
        let back: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(back.appearance.mode(), AppearanceMode::FollowSystem);
        assert_eq!(back.grid_density, 3);
    }

    #[test]
    fn corrupt_json_falls_back_to_defaults() {
        let dir = std::env::temp_dir().join(format!("meow-settings-{}", mw_common::Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(&path, "{ not json").unwrap();
        let s = Settings::load_from(&path);
        assert_eq!(s.appearance.mode(), AppearanceMode::Dark);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn set_appearance_persists() {
        let dir = std::env::temp_dir().join(format!("meow-settings-{}", mw_common::Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let mut st = SettingsState::with_path(path.clone());
        st.set_appearance(AppearanceMode::FollowSystem);
        let reloaded = Settings::load_from(&path);
        assert_eq!(reloaded.appearance.mode(), AppearanceMode::FollowSystem);
        std::fs::remove_dir_all(&dir).ok();
    }
}
