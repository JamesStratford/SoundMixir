#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod application_catalog;
mod audio;
#[cfg(test)]
mod diagram_facts;
mod executable_details;
mod hotkeys;
mod settings;
mod theme;
mod tray;
mod visualizer;
mod widgets;

use app::{AppStartup, SoundMixirApp};
use eframe::egui;
use settings::Settings;

/// The title bar and taskbar take the icon from the window, not from the exe's resources.
const WINDOW_ICON_PNG: &[u8] = theme::MARK_PNG;

fn main() -> eframe::Result {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let (settings, settings_error) = match Settings::load() {
        Ok(settings) => (settings, None),
        Err(error) => {
            log::warn!("using default settings: {error:#}");
            let message = format!("Saved settings could not be read, using defaults: {error:#}");
            (Settings::default(), Some(message))
        }
    };

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("SoundMixir")
        // The app fits the height to its content on the first frame.
        .with_inner_size([app::WINDOW_WIDTH, 520.0])
        .with_resizable(false)
        .with_maximize_button(false);
    match eframe::icon_data::from_png_bytes(WINDOW_ICON_PNG) {
        Ok(icon) => viewport = viewport.with_icon(icon),
        Err(error) => log::warn!("keeping the default window icon: {error}"),
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "SoundMixir",
        options,
        Box::new(move |creation| {
            let startup = AppStartup {
                settings,
                settings_error,
            };
            Ok(Box::new(SoundMixirApp::new(creation, startup)))
        }),
    )
}
