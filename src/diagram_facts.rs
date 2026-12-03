//! Keeps `docs/architecture.excalidraw` honest.
//!
//! The architecture diagram shows real values: the link's name, size and header fields,
//! the effect's class id, the registry entries setup writes, the default hotkeys. These
//! tests read those values from the code and fail when the diagram no longer shows
//! them, so a change to any of them means updating the diagram (and re-rendering
//! `docs/architecture.png`) in the same commit. The git pre-commit hook runs them.

use std::path::Path;

const DIAGRAM: &str = "docs/architecture.excalidraw";
const LINK_LAYOUT_SOURCE: &str = "crates/mic-link/src/layout.rs";

fn repository_file(relative: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(relative);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("reading {relative}: {error}"))
}

/// Every piece of text in the diagram, one element per line.
fn diagram_text() -> String {
    let diagram: serde_json::Value =
        serde_json::from_str(&repository_file(DIAGRAM)).expect("the diagram is valid JSON");
    diagram["elements"]
        .as_array()
        .expect("the diagram has elements")
        .iter()
        .filter_map(|element| element["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn assert_shown(diagram: &str, expected: &str, what: &str) {
    assert!(
        diagram.contains(expected),
        "{DIAGRAM} no longer shows {what} (expected the text \"{expected}\"). \
         Update the diagram, re-render docs/architecture.png, and commit both."
    );
}

/// `32768` as the diagram writes it: `32,768`.
fn with_thousands_separators(number: usize) -> String {
    let digits = number.to_string();
    let mut grouped = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

/// The header's field names, read from the struct definition so a new field is caught.
fn link_header_fields() -> Vec<String> {
    let source = repository_file(LINK_LAYOUT_SOURCE);
    let header = source
        .split("pub struct LinkHeader {")
        .nth(1)
        .and_then(|rest| rest.split("\n}").next())
        .expect("LinkHeader is defined in layout.rs");
    header
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("//"))
        .filter_map(|line| line.split(':').next())
        .map(|declaration| {
            declaration
                .trim_start_matches("pub(crate)")
                .trim()
                .to_owned()
        })
        .filter(|name| !name.is_empty() && !name.starts_with('_'))
        .collect()
}

/// How the diagram abbreviates a registry property key: `{d04e05a6-...},15`.
fn abbreviated_property_key(key: &str) -> String {
    let (format_id, property_id) = key.rsplit_once(',').expect("key is {guid},pid");
    format!("{}-...}},{property_id}", &format_id[..9])
}

#[test]
fn diagram_shows_the_shared_link() {
    let diagram = diagram_text();
    assert_shown(&diagram, mic_link::GLOBAL_LINK_NAME, "the link's name");
    let ring_frames = with_thousands_separators(mic_link::RING_FRAMES);
    assert_shown(
        &diagram,
        &format!("{ring_frames} frames"),
        "the ring's size",
    );
}

#[test]
fn diagram_lists_every_link_header_field() {
    let diagram = diagram_text();
    let fields = link_header_fields();
    assert!(
        fields.len() >= 8,
        "parsed too few header fields: {fields:?}"
    );
    for field in fields {
        assert_shown(
            &diagram,
            &field,
            &format!("the link header field `{field}`"),
        );
    }
}

#[test]
fn diagram_shows_what_setup_writes() {
    use mic_setup::plan::{
        COMPOSITE_ENDPOINT_EFFECTS, DISABLE_PROTECTED_AUDIO, LEGACY_ENDPOINT_EFFECT,
        mic_mixer_clsid,
    };
    let diagram = diagram_text();
    let clsid = mic_mixer_clsid();
    assert_shown(&diagram, &clsid[..9], "the mixer's class id");
    assert_shown(
        &diagram,
        &abbreviated_property_key(COMPOSITE_ENDPOINT_EFFECTS),
        "the endpoint effect list key",
    );
    assert_shown(
        &diagram,
        &abbreviated_property_key(LEGACY_ENDPOINT_EFFECT),
        "the old single-effect key",
    );
    assert_shown(
        &diagram,
        DISABLE_PROTECTED_AUDIO,
        "the unsigned-effects setting",
    );
    assert_shown(
        &diagram,
        mic_setup::elevation::SETUP_EXE_NAME.trim_end_matches(".exe"),
        "the setup tool's name",
    );
}

#[test]
fn diagram_shows_the_default_hotkeys_and_visualizer() {
    let diagram = diagram_text();
    let bindings = crate::settings::HotkeyBindings::default();
    for (binding, action) in [
        (&bindings.toggle_source, "toggle on air"),
        (&bindings.push_to_play, "hold to play"),
        (&bindings.toggle_microphone, "mute"),
    ] {
        assert_shown(&diagram, binding, &format!("the default {action} hotkey"));
    }
    let window = format!(
        "last {} samples",
        with_thousands_separators(crate::audio::scope::WINDOW_SAMPLES)
    );
    assert_shown(&diagram, &window, "the visualizer's window length");
}

#[test]
fn thousands_separators_group_from_the_right() {
    assert_eq!(with_thousands_separators(32_768), "32,768");
    assert_eq!(with_thousands_separators(999), "999");
    assert_eq!(with_thousands_separators(1_000_000), "1,000,000");
}

#[test]
fn property_keys_abbreviate_like_the_diagram() {
    assert_eq!(
        abbreviated_property_key("{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},15"),
        "{d04e05a6-...},15"
    );
}
