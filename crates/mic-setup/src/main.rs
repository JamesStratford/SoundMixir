//! `soundmixir-mic-setup`: installs or removes the microphone effect.
//!
//! ```text
//! soundmixir-mic-setup install --endpoint <capture device id> [--dry-run] [--report <file>]
//! soundmixir-mic-setup uninstall [--report <file>]
//! soundmixir-mic-setup status --endpoint <capture device id>
//! soundmixir-mic-setup diagnose [--endpoint <capture device id>]
//! ```
//!
//! `install` and `uninstall` need administrator rights, except `--dry-run`, which only
//! prints what would change. `diagnose` prints what Windows has on record about the mic
//! mixer, for bug reports.

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use mic_setup::elevation::sibling_of_current_exe;
use mic_setup::install::{self, EFFECT_DLL_NAME};
use mic_setup::{InstallState, installation_state};

struct Options {
    command: String,
    endpoint: Option<String>,
    dry_run: bool,
    report: Option<PathBuf>,
}

fn parse_options() -> Result<Options> {
    let mut arguments = std::env::args().skip(1);
    let command = arguments
        .next()
        .context("expected install, uninstall, status or diagnose")?;
    let mut options = Options {
        command,
        endpoint: None,
        dry_run: false,
        report: None,
    };
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--endpoint" => options.endpoint = arguments.next(),
            "--report" => options.report = arguments.next().map(PathBuf::from),
            "--dry-run" => options.dry_run = true,
            other => bail!("unknown option {other}"),
        }
    }
    Ok(options)
}

fn run(options: &Options) -> Result<String> {
    let endpoint = || {
        options
            .endpoint
            .as_deref()
            .context("--endpoint is required")
    };
    match (options.command.as_str(), options.dry_run) {
        ("install", true) => {
            let plan = install::describe_install(endpoint()?)?;
            let mut lines = vec!["Install would write (HKLM):".to_owned()];
            for change in &plan.changes {
                lines.push(format!(
                    "  {}\\{} = {:?}",
                    change.key, change.name, change.value
                ));
            }
            Ok(lines.join("\n"))
        }
        ("install", false) => {
            install::install(endpoint()?, &sibling_of_current_exe(EFFECT_DLL_NAME)?)?;
            Ok("The microphone mixer is installed.".into())
        }
        ("uninstall", _) => {
            install::uninstall()?;
            Ok("The microphone mixer was removed and the device restored.".into())
        }
        ("status", _) => Ok(match installation_state(endpoint()?)? {
            InstallState::Installed => "installed".into(),
            InstallState::NotInstalled => "not installed".into(),
        }),
        ("diagnose", _) => Ok(mic_setup::diagnostics::describe_system(
            options.endpoint.as_deref(),
        )),
        (other, _) => bail!("unknown command {other}"),
    }
}

fn main() -> ExitCode {
    let options = match parse_options() {
        Ok(options) => options,
        Err(error) => {
            eprintln!("{error:#}");
            return ExitCode::from(2);
        }
    };
    let (message, code) = match run(&options) {
        Ok(message) => (message, ExitCode::SUCCESS),
        Err(error) => (format!("{error:#}"), ExitCode::FAILURE),
    };
    println!("{message}");
    if let Some(report) = &options.report
        && let Err(error) = std::fs::write(report, &message)
    {
        eprintln!("could not write the report {}: {error}", report.display());
    }
    code
}
