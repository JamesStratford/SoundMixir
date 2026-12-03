//! Running the setup tool as administrator, with the Windows UAC prompt.

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows_core::HSTRING;

pub const SETUP_EXE_NAME: &str = "soundmixir-mic-setup.exe";

/// The setup tool and the effect DLL ship next to the app.
pub fn sibling_of_current_exe(file_name: &str) -> Result<PathBuf> {
    let exe = std::env::current_exe().context("finding SoundMixir's own location")?;
    Ok(exe.with_file_name(file_name))
}

/// Runs `soundmixir-mic-setup <arguments>` elevated and waits for it. The tool writes
/// its outcome to a report file, since an elevated process can't share a console.
/// Returns the tool's report on success.
pub fn run_setup_elevated(arguments: &[&str]) -> Result<String> {
    let setup = sibling_of_current_exe(SETUP_EXE_NAME)?;
    if !setup.is_file() {
        bail!("{} is missing; reinstall SoundMixir", setup.display());
    }
    let report = std::env::temp_dir().join(format!("soundmixir-setup-{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&report);
    let mut parameters: Vec<String> = arguments.iter().map(|argument| quote(argument)).collect();
    parameters.push("--report".into());
    parameters.push(quote(&report.to_string_lossy()));
    let exit_code = shell_execute_as_admin(&setup, &parameters.join(" "))?;
    let message = std::fs::read_to_string(&report).unwrap_or_default();
    let _ = std::fs::remove_file(&report);
    if exit_code != 0 {
        bail!(
            "{}",
            non_empty_or(message.trim(), "setup failed without a message")
        );
    }
    Ok(message.trim().to_owned())
}

fn shell_execute_as_admin(program: &std::path::Path, parameters: &str) -> Result<u32> {
    let verb = HSTRING::from("runas");
    let file = HSTRING::from(program.as_os_str());
    let parameters = HSTRING::from(parameters);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: windows_core::PCWSTR(verb.as_ptr()),
        lpFile: windows_core::PCWSTR(file.as_ptr()),
        lpParameters: windows_core::PCWSTR(parameters.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    if let Err(error) = unsafe { ShellExecuteExW(&mut info) } {
        if error.code() == ERROR_CANCELLED.to_hresult() {
            bail!("Administrator permission was declined, so nothing was changed.");
        }
        return Err(error).context("starting the setup tool");
    }
    let process = info.hProcess;
    let mut exit_code = 1u32;
    unsafe {
        let waited = WaitForSingleObject(process, INFINITE);
        let read = GetExitCodeProcess(process, &mut exit_code);
        let _ = CloseHandle(process);
        if waited != WAIT_OBJECT_0 {
            bail!("lost track of the setup tool");
        }
        read.context("reading the setup tool's result")?;
    }
    Ok(exit_code)
}

fn quote(argument: &str) -> String {
    format!("\"{}\"", argument.replace('"', ""))
}

fn non_empty_or<'a>(text: &'a str, fallback: &'a str) -> &'a str {
    if text.is_empty() { fallback } else { text }
}
