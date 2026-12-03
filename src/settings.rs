//! User settings, saved as JSON in `%APPDATA%\SoundMixir\settings.json`.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::audio::sources::SoundSource;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub source: SoundSource,
    /// The real microphone SoundMixir mixes into (its effect is installed there).
    pub microphone_device_id: Option<String>,
    /// Linear gain; 1.0 is unchanged.
    pub source_gain: f32,
    pub hotkeys: HotkeyBindings,
    pub theme: ThemeChoice,
    /// Whether minimizing or closing the window hides it to the tray instead.
    pub hide_to_tray: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            source: SoundSource::default(),
            microphone_device_id: None,
            source_gain: 1.0,
            hotkeys: HotkeyBindings::default(),
            theme: ThemeChoice::default(),
            hide_to_tray: true,
        }
    }
}

/// The window's colour scheme.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeChoice {
    /// Match the Windows light/dark app setting.
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeChoice {
    /// The choice after this one, so a single button can step through all three.
    pub fn next(self) -> Self {
        match self {
            Self::System => Self::Light,
            Self::Light => Self::Dark,
            Self::Dark => Self::System,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "Follow Windows",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }
}

/// Hotkeys as text, e.g. `Ctrl+Shift+F9`. An empty string means unbound.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeyBindings {
    pub toggle_source: String,
    pub push_to_play: String,
    pub toggle_microphone: String,
}

impl Default for HotkeyBindings {
    fn default() -> Self {
        Self {
            toggle_source: "Ctrl+Shift+F9".into(),
            push_to_play: "Ctrl+Shift+F10".into(),
            toggle_microphone: "Ctrl+Shift+F11".into(),
        }
    }
}

impl Settings {
    /// Loads saved settings; a missing file gives the defaults.
    pub fn load() -> Result<Settings> {
        Self::load_from(&settings_path()?)
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&settings_path()?)
    }

    fn load_from(path: &Path) -> Result<Settings> {
        match fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text)
                .with_context(|| format!("reading settings from {}", path.display())),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Settings::default()),
            Err(error) => {
                Err(error).with_context(|| format!("opening settings at {}", path.display()))
            }
        }
    }

    fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)
                .with_context(|| format!("creating settings folder {}", folder.display()))?;
        }
        let text = serde_json::to_string_pretty(self)?;
        fs::write(path, text).with_context(|| format!("saving settings to {}", path.display()))
    }
}

fn settings_path() -> Result<PathBuf> {
    let directories = directories::ProjectDirs::from("", "", "SoundMixir")
        .context("finding the user's application data folder")?;
    Ok(directories.config_dir().join("settings.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_through_json() {
        let settings = Settings {
            source: SoundSource::Application {
                executable: "chrome.exe".into(),
            },
            microphone_device_id: Some("{mic}".into()),
            source_gain: 0.8,
            hotkeys: HotkeyBindings::default(),
            theme: ThemeChoice::Dark,
            hide_to_tray: false,
        };
        let json = serde_json::to_string(&settings).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), settings);
    }

    fn customised() -> Settings {
        Settings {
            source: SoundSource::DeviceLoopback {
                device_id: "{speakers}".into(),
            },
            microphone_device_id: Some("{mic}".into()),
            source_gain: 0.25,
            hotkeys: HotkeyBindings {
                toggle_source: String::new(),
                ..HotkeyBindings::default()
            },
            theme: ThemeChoice::Light,
            hide_to_tray: false,
        }
    }

    #[test]
    fn saved_settings_load_back_from_a_new_folder() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("SoundMixir").join("settings.json");
        customised().save_to(&path).unwrap();
        assert_eq!(Settings::load_from(&path).unwrap(), customised());
    }

    #[test]
    fn no_saved_file_gives_the_defaults() {
        let folder = tempfile::tempdir().unwrap();
        let loaded = Settings::load_from(&folder.path().join("settings.json")).unwrap();
        assert_eq!(loaded, Settings::default());
    }

    #[test]
    fn corrupt_file_is_an_error_naming_the_file() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("settings.json");
        std::fs::write(&path, "{ not json").unwrap();
        let error = Settings::load_from(&path).unwrap_err();
        assert!(format!("{error:#}").contains("settings.json"));
    }

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        let settings: Settings = serde_json::from_str(r#"{"source_gain": 0.5}"#).unwrap();
        assert_eq!(settings.source_gain, 0.5);
        assert_eq!(settings.hotkeys, HotkeyBindings::default());
        assert_eq!(settings.theme, ThemeChoice::System);
        assert!(settings.hide_to_tray);
    }

    #[test]
    fn theme_is_saved_as_a_readable_word() {
        let json = serde_json::to_string(&ThemeChoice::Dark).unwrap();
        assert_eq!(json, r#""dark""#);
    }

    #[test]
    fn stepping_through_themes_returns_to_the_start() {
        let start = ThemeChoice::System;
        assert_eq!(start.next().next().next(), start);
    }
}
