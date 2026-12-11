#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod application_catalog;
mod audio;
mod diagnostics;
#[cfg(test)]
mod diagram_facts;
mod executable_details;
mod hotkeys;
mod logging;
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

/// A release build has no console, so a panic would vanish without a trace. Record it
/// in the log first, where a diagnostic report finds it.
fn log_panics() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        log::error!(
            "panic on thread {}: {info}",
            thread.name().unwrap_or("unnamed")
        );
        default_hook(info);
    }));
}

fn main() -> eframe::Result {
    logging::init();
    log_panics();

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
    let result = eframe::run_native(
        "SoundMixir",
        options,
        Box::new(move |creation| {
            let startup = AppStartup {
                settings,
                settings_error,
            };
            Ok(Box::new(SoundMixirApp::new(creation, startup)))
        }),
    );
    if let Err(error) = &result {
        log::error!("the window could not run: {error}");
    }
    result
}
