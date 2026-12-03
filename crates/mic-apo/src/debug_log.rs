//! The effect runs inside `audiodg.exe` with no console. Messages go to the debugger
//! stream (DebugView) and are appended to `%ProgramData%\SoundMixir\logs\effect.log`,
//! which the installer makes writable by the audio engine's account.
//!
//! Never call this from the real-time `APOProcess` path: it allocates and does I/O.

use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::System::Diagnostics::Debug::OutputDebugStringW;
use windows_core::HSTRING;

/// Keeps a broken setup from filling the disk.
const MAX_LOG_BYTES: u64 = 1024 * 1024;

pub fn debug_log(message: &str) {
    let line = format!(
        "{} pid {}: {message}\n",
        seconds_since_epoch(),
        std::process::id()
    );
    unsafe { OutputDebugStringW(&HSTRING::from(format!("SoundMixir mic effect: {line}"))) };
    append_to_log_file(&line);
}

fn log_file_path() -> PathBuf {
    let program_data = std::env::var_os("ProgramData").unwrap_or_else(|| r"C:\ProgramData".into());
    PathBuf::from(program_data)
        .join("SoundMixir")
        .join("logs")
        .join("effect.log")
}

/// Best effort: logging must never disturb the microphone, so failures are dropped.
/// Unit tests skip the file so they don't write into a real installation's log.
fn append_to_log_file(line: &str) {
    if cfg!(test) {
        return;
    }
    let path = log_file_path();
    if std::fs::metadata(&path).is_ok_and(|metadata| metadata.len() > MAX_LOG_BYTES) {
        let _ = std::fs::remove_file(&path);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = file.write_all(line.as_bytes());
    }
}

fn seconds_since_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}
