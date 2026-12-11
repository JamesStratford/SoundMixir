//! Runs the built `soundmixir-mic-setup` tool as a user would. Only cases that fail
//! before touching the registry are covered here, so these run without administrator
//! rights and can never change the machine.

use std::process::{Command, Output};

const PLAYBACK_DEVICE_ID: &str = "{0.0.0.00000000}.{b6d78711-025d-4493-aa2f-96ce924f7e5f}";

fn run_setup(arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_soundmixir-mic-setup"))
        .args(arguments)
        .output()
        .expect("the setup tool starts")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn no_command_is_a_usage_error() {
    let output = run_setup(&[]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("expected install, uninstall, status or diagnose"));
}

#[test]
fn diagnose_reports_without_administrator_rights() {
    let output = run_setup(&["diagnose"]);
    assert_eq!(output.status.code(), Some(0));
    let report = stdout(&output);
    assert!(report.starts_with("Windows: "), "{report}");
    assert!(report.contains("Mic mixer registration:"), "{report}");
}

#[test]
fn unknown_option_is_a_usage_error() {
    let output = run_setup(&["status", "--verbose"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("unknown option --verbose"));
}

#[test]
fn unknown_command_fails() {
    let output = run_setup(&["reinstall"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stdout(&output).contains("unknown command reinstall"));
}

#[test]
fn dry_run_needs_an_endpoint() {
    let output = run_setup(&["install", "--dry-run"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stdout(&output).contains("--endpoint is required"));
}

#[test]
fn playback_devices_are_refused() {
    let output = run_setup(&["status", "--endpoint", PLAYBACK_DEVICE_ID]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stdout(&output).contains("is not a recording device id"));
}

#[test]
fn report_file_gets_the_same_message_as_the_console() {
    let folder = tempfile::tempdir().unwrap();
    let report = folder.path().join("report.txt");
    let output = run_setup(&[
        "install",
        "--dry-run",
        "--endpoint",
        PLAYBACK_DEVICE_ID,
        "--report",
        report.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(1));
    let written = std::fs::read_to_string(&report).unwrap();
    assert!(written.contains("is not a recording device id"));
    assert_eq!(stdout(&output).trim_end(), written);
}
