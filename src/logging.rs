//! The app's log. Release builds have no console, so everything is also written to
//! `%LOCALAPPDATA%\SoundMixir\logs\soundmixir.log`, where a diagnostic report can
//! pick it up when SoundMixir misbehaves on someone else's PC.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// A log above this size is moved aside when the app starts, keeping one older copy.
const MAX_LOG_BYTES: u64 = 1024 * 1024;

pub fn log_folder() -> Option<PathBuf> {
    let local_app_data = std::env::var_os("LOCALAPPDATA")?;
    Some(
        PathBuf::from(local_app_data)
            .join("SoundMixir")
            .join("logs"),
    )
}

pub fn log_file_path() -> Option<PathBuf> {
    log_folder().map(|folder| folder.join("soundmixir.log"))
}

/// Starts logging to stderr and the log file. Logging never stops the app: if the file
/// can't be opened, only stderr is used.
pub fn init() {
    let file = log_file_path().and_then(|path| open_log_file(&path).ok());
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .target(env_logger::Target::Pipe(Box::new(Tee { file })))
        .init();
    log::info!(
        "SoundMixir {} starting on {}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::ARCH
    );
}

fn open_log_file(path: &Path) -> io::Result<File> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    if fs::metadata(path).is_ok_and(|metadata| metadata.len() > MAX_LOG_BYTES) {
        let _ = fs::rename(path, path.with_extension("old.log"));
    }
    OpenOptions::new().create(true).append(true).open(path)
}

/// Writes each log line to stderr and, if open, the log file.
struct Tee {
    file: Option<File>,
}

impl Write for Tee {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let _ = io::stderr().write_all(bytes);
        if let Some(file) = &mut self.file {
            let _ = file.write_all(bytes);
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let _ = io::stderr().flush();
        if let Some(file) = &mut self.file {
            let _ = file.flush();
        }
        Ok(())
    }
}

/// The last `max_lines` lines of a text file, for a diagnostic report.
pub fn tail_of(path: &Path, max_lines: usize) -> String {
    match fs::read(path) {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes);
            let lines: Vec<&str> = text.lines().collect();
            let start = lines.len().saturating_sub(max_lines);
            lines[start..].join("\n")
        }
        Err(error) => format!("(could not read {}: {error})", path.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_keeps_only_the_last_lines() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("log.txt");
        fs::write(&path, "one\ntwo\nthree\nfour\n").unwrap();
        assert_eq!(tail_of(&path, 2), "three\nfour");
        assert_eq!(tail_of(&path, 10), "one\ntwo\nthree\nfour");
    }

    #[test]
    fn tail_of_a_missing_file_says_so() {
        let folder = tempfile::tempdir().unwrap();
        let tail = tail_of(&folder.path().join("missing.log"), 5);
        assert!(tail.starts_with("(could not read"), "{tail}");
    }

    #[test]
    fn a_large_log_is_moved_aside_when_reopened() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("logs").join("soundmixir.log");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, vec![b'x'; MAX_LOG_BYTES as usize + 1]).unwrap();
        let mut file = open_log_file(&path).unwrap();
        file.write_all(b"fresh\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "fresh\n");
        assert!(path.with_extension("old.log").is_file());
    }
}
