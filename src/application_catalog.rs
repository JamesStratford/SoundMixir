//! Running applications as the source picker shows them: with the names and icons
//! Windows shows, and searchable.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::Result;
use eframe::egui;

use crate::audio::sources::{RunningApplication, running_applications};
use crate::executable_details::{IconImage, read_friendly_name, read_icon};

/// One application in the source picker.
pub struct ApplicationChoice {
    /// File name, e.g. `chrome.exe`: what a saved source refers to.
    pub executable: String,
    /// The friendly name, e.g. "Google Chrome", or the file name when there is none.
    pub display_name: String,
    pub icon: Option<egui::TextureHandle>,
    search_text: String,
}

impl ApplicationChoice {
    fn new(executable: String, look: ExecutableLook) -> Self {
        let display_name = look.friendly_name.unwrap_or_else(|| executable.clone());
        let search_text = format!("{display_name}\n{executable}").to_lowercase();
        Self {
            executable,
            display_name,
            icon: look.icon,
            search_text,
        }
    }

    /// Whether the friendly name or the file name contains `query`, ignoring case.
    pub fn matches(&self, query: &SearchQuery) -> bool {
        self.search_text.contains(&query.lowercase)
    }

    /// Whether the friendly name adds something the file name doesn't say.
    pub fn has_friendly_name(&self) -> bool {
        self.display_name != self.executable
    }
}

/// What the user typed into the picker's search box, ready for matching.
pub struct SearchQuery {
    lowercase: String,
}

impl SearchQuery {
    pub fn new(text: &str) -> Self {
        Self {
            lowercase: text.trim().to_lowercase(),
        }
    }

    pub fn matches_text(&self, text: &str) -> bool {
        text.to_lowercase().contains(&self.lowercase)
    }
}

/// Running applications, sorted by display name. Names and icons are read once per
/// executable path, so refreshing the list stays quick.
#[derive(Default)]
pub struct ApplicationCatalog {
    choices: Vec<ApplicationChoice>,
    looks_by_path: HashMap<PathBuf, ExecutableLook>,
}

impl ApplicationCatalog {
    pub fn refresh(&mut self, context: &egui::Context) -> Result<()> {
        let running = running_applications()?;
        let mut choices: Vec<ApplicationChoice> = running
            .into_iter()
            .map(|application| self.load_choice(application, context))
            .collect();
        choices.sort_by_cached_key(|choice| choice.display_name.to_lowercase());
        self.choices = choices;
        Ok(())
    }

    pub fn choices(&self) -> &[ApplicationChoice] {
        &self.choices
    }

    pub fn find(&self, executable: &str) -> Option<&ApplicationChoice> {
        self.choices
            .iter()
            .find(|choice| choice.executable.eq_ignore_ascii_case(executable))
    }

    fn load_choice(
        &mut self,
        application: RunningApplication,
        context: &egui::Context,
    ) -> ApplicationChoice {
        let look = match &application.path {
            Some(path) => self
                .looks_by_path
                .entry(path.clone())
                .or_insert_with(|| ExecutableLook::read(path, context))
                .clone(),
            None => ExecutableLook::default(),
        };
        ApplicationChoice::new(application.executable, look)
    }
}

#[derive(Clone, Default)]
struct ExecutableLook {
    friendly_name: Option<String>,
    icon: Option<egui::TextureHandle>,
}

impl ExecutableLook {
    /// Missing names and icons are normal (many system executables have neither), so
    /// they fall back to the file name and a blank, logged only for debugging.
    fn read(path: &Path, context: &egui::Context) -> Self {
        let friendly_name = read_friendly_name(path)
            .inspect_err(|error| log::debug!("no friendly name: {error:#}"))
            .ok();
        let icon = read_icon(path)
            .inspect_err(|error| log::debug!("no icon: {error:#}"))
            .ok()
            .map(|icon| load_texture(context, path, icon));
        Self {
            friendly_name,
            icon,
        }
    }
}

fn load_texture(context: &egui::Context, path: &Path, icon: IconImage) -> egui::TextureHandle {
    let image = egui::ColorImage::from_rgba_unmultiplied([icon.width, icon.height], &icon.rgba);
    context.load_texture(
        format!("app-icon:{}", path.display()),
        image,
        egui::TextureOptions::LINEAR,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(executable: &str, friendly_name: Option<&str>) -> ApplicationChoice {
        let look = ExecutableLook {
            friendly_name: friendly_name.map(str::to_owned),
            icon: None,
        };
        ApplicationChoice::new(executable.to_owned(), look)
    }

    #[test]
    fn search_matches_friendly_name_ignoring_case() {
        let chrome = choice("chrome.exe", Some("Google Chrome"));
        assert!(chrome.matches(&SearchQuery::new("google")));
        assert!(!chrome.matches(&SearchQuery::new("firefox")));
    }

    #[test]
    fn search_matches_file_name() {
        let chrome = choice("chrome.exe", Some("Google Chrome"));
        assert!(chrome.matches(&SearchQuery::new("CHROME.EXE")));
    }

    #[test]
    fn empty_search_matches_everything() {
        assert!(choice("svchost.exe", None).matches(&SearchQuery::new("  ")));
    }

    #[test]
    fn file_name_stands_in_for_a_missing_friendly_name() {
        let unnamed = choice("tool.exe", None);
        assert_eq!(unnamed.display_name, "tool.exe");
        assert!(!unnamed.has_friendly_name());
    }
}
