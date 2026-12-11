//! A diagnostic report: one text file holding what's needed to work out why the mic
//! mixer doesn't work on a machine the developer can't see. Nothing is sent anywhere;
//! the file is saved and shown in Explorer for the user to pass on.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::audio::devices::{AudioEndpoint, EndpointList};
use crate::audio::probe::ProbeOutcome;
use crate::logging;

/// Log lines included from each log.
const LOG_TAIL_LINES: usize = 200;

/// What the app knows that the report includes.
pub struct ReportInputs<'a> {
    pub endpoints: &'a EndpointList,
    pub microphone_id: Option<&'a str>,
    pub source: String,
    pub mixer_status: String,
    pub last_check: Option<&'a ProbeOutcome>,
}

pub fn build_report(inputs: &ReportInputs<'_>) -> String {
    let mut report = String::new();
    let _ = writeln!(report, "SoundMixir diagnostic report");
    let _ = writeln!(report, "Version: {}", env!("CARGO_PKG_VERSION"));
    let _ = writeln!(report, "Source: {}", inputs.source);
    let _ = writeln!(report, "Mic mixer status: {}", inputs.mixer_status);
    let _ = writeln!(
        report,
        "Last mic mixer check: {}",
        inputs
            .last_check
            .map_or_else(|| "not run".to_owned(), ProbeOutcome::summary)
    );
    let _ = writeln!(report);
    report.push_str(&describe_devices(inputs.endpoints, inputs.microphone_id));
    let _ = writeln!(report);
    report.push_str(&mic_setup::diagnostics::describe_system(
        inputs.microphone_id,
    ));
    let _ = writeln!(report);
    let effect_log = mic_setup::diagnostics::effect_log_path();
    section(
        &mut report,
        "Mic mixer log (inside Windows Audio)",
        effect_log,
    );
    section(&mut report, "SoundMixir log", logging::log_file_path());
    report
}

/// Recording devices with Windows' defaults and the user's choice marked, then playback
/// devices.
pub fn describe_devices(endpoints: &EndpointList, microphone_id: Option<&str>) -> String {
    let same = |a: Option<&str>, b: &str| a.is_some_and(|a| a.eq_ignore_ascii_case(b));
    let mut text = String::from("Recording devices:\n");
    if endpoints.capture.is_empty() {
        text.push_str("  none\n");
    }
    for endpoint in &endpoints.capture {
        let mut marks = Vec::new();
        if same(microphone_id, &endpoint.id) {
            marks.push("chosen in SoundMixir");
        }
        if same(endpoints.default_microphone_id.as_deref(), &endpoint.id) {
            marks.push("Windows default");
        }
        if same(
            endpoints.communications_microphone_id.as_deref(),
            &endpoint.id,
        ) {
            marks.push("Windows communications default");
        }
        text.push_str(&device_line(endpoint, &marks));
    }
    if let Some(chosen) = microphone_id
        && !endpoints
            .capture
            .iter()
            .any(|endpoint| endpoint.id.eq_ignore_ascii_case(chosen))
    {
        let _ = writeln!(text, "  (chosen mic {chosen} is not connected)");
    }
    text.push_str("Playback devices:\n");
    for endpoint in &endpoints.render {
        text.push_str(&device_line(endpoint, &[]));
    }
    text
}

fn device_line(endpoint: &AudioEndpoint, marks: &[&str]) -> String {
    let marks = if marks.is_empty() {
        String::new()
    } else {
        format!(" [{}]", marks.join(", "))
    };
    format!("  {}{marks}\n    {}\n", endpoint.name, endpoint.id)
}

fn section(report: &mut String, title: &str, path: Option<PathBuf>) {
    let _ = writeln!(report, "{title}:");
    match path {
        Some(path) => {
            let _ = writeln!(report, "({})", path.display());
            report.push_str(&logging::tail_of(&path, LOG_TAIL_LINES));
        }
        None => report.push_str("(location unknown)"),
    }
    report.push_str("\n\n");
}

/// Saves the report next to the app's log and returns where.
pub fn save_report(text: &str) -> Result<PathBuf> {
    let folder = logging::log_folder().context("LOCALAPPDATA is not set")?;
    std::fs::create_dir_all(&folder).with_context(|| format!("creating {}", folder.display()))?;
    let path = folder.join("diagnostic-report.txt");
    std::fs::write(&path, text).with_context(|| format!("saving {}", path.display()))?;
    log::info!("saved a diagnostic report to {}", path.display());
    Ok(path)
}

/// Opens Explorer with the file selected, so it's easy to attach to a message.
pub fn show_in_explorer(path: &Path) {
    let mut argument = std::ffi::OsString::from("/select,");
    argument.push(path);
    if let Err(error) = std::process::Command::new("explorer.exe")
        .arg(argument)
        .spawn()
    {
        log::warn!("could not open Explorer: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoint(id: &str, name: &str) -> AudioEndpoint {
        AudioEndpoint {
            id: id.into(),
            name: name.into(),
        }
    }

    #[test]
    fn devices_are_marked_with_windows_defaults_and_the_choice() {
        let endpoints = EndpointList {
            render: vec![endpoint("speakers", "Speakers")],
            capture: vec![
                endpoint("headset", "Headset Mic"),
                endpoint("webcam", "Webcam Mic"),
            ],
            default_microphone_id: Some("webcam".into()),
            communications_microphone_id: Some("headset".into()),
        };
        let text = describe_devices(&endpoints, Some("headset"));
        assert_eq!(
            text,
            "Recording devices:\n  \
             Headset Mic [chosen in SoundMixir, Windows communications default]\n    headset\n  \
             Webcam Mic [Windows default]\n    webcam\n\
             Playback devices:\n  Speakers\n    speakers\n"
        );
    }

    #[test]
    fn a_chosen_mic_that_is_unplugged_is_called_out() {
        let text = describe_devices(&EndpointList::default(), Some("gone"));
        assert!(text.contains("  none\n"), "{text}");
        assert!(text.contains("chosen mic gone is not connected"), "{text}");
    }
}
