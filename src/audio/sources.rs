//! Where SoundMixir captures audio from.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

/// The audio SoundMixir streams. No sound files: it is whatever an app is playing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SoundSource {
    /// One application and its child processes, e.g. `chrome.exe`. Stored by
    /// executable name because process ids change every launch.
    Application { executable: String },
    /// Everything playing on a render device (WASAPI loopback).
    DeviceLoopback { device_id: String },
}

impl Default for SoundSource {
    fn default() -> Self {
        SoundSource::Application {
            executable: String::new(),
        }
    }
}

/// A running application the source picker can offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningApplication {
    /// File name, e.g. `chrome.exe`: what [`SoundSource::Application`] stores.
    pub executable: String,
    /// Full path, when Windows lets SoundMixir read it (not for protected processes).
    pub path: Option<PathBuf>,
}

/// Running applications, one per executable name, for the source picker.
pub fn running_applications() -> Result<Vec<RunningApplication>> {
    let system =
        process_snapshot(ProcessRefreshKind::nothing().with_exe(UpdateKind::OnlyIfNotSet))?;
    let mut by_name: BTreeMap<String, RunningApplication> = BTreeMap::new();
    for process in system.processes().values() {
        let executable = process.name().to_string_lossy().into_owned();
        if !executable.to_ascii_lowercase().ends_with(".exe") {
            continue;
        }
        let path = process.exe().map(Path::to_path_buf);
        let entry = by_name
            .entry(executable.to_ascii_lowercase())
            .or_insert_with(|| RunningApplication {
                executable,
                path: None,
            });
        if entry.path.is_none() {
            entry.path = path;
        }
    }
    Ok(by_name.into_values().collect())
}

/// The process id to capture for `executable`. Browsers play audio from a child
/// process, so this is the top of the process tree, captured with its children.
pub fn find_root_process(executable: &str) -> Result<u32> {
    let system = process_snapshot(ProcessRefreshKind::nothing())?;
    let parents: HashMap<Pid, (OsString, Option<Pid>)> = system
        .processes()
        .iter()
        .map(|(pid, process)| (*pid, (process.name().to_owned(), process.parent())))
        .collect();
    let target = OsString::from(executable);
    let roots = root_processes_named(&parents, &target);
    match roots.as_slice() {
        [] => bail!("Waiting for {executable} to start."),
        [root, ..] => Ok(root.as_u32()),
    }
}

fn root_processes_named(
    processes: &HashMap<Pid, (OsString, Option<Pid>)>,
    target: &OsString,
) -> Vec<Pid> {
    let named_like_target = |pid: &Pid| {
        processes
            .get(pid)
            .is_some_and(|(name, _)| name.eq_ignore_ascii_case(target))
    };
    let mut roots: Vec<Pid> = processes
        .iter()
        .filter(|(_, (name, _))| name.eq_ignore_ascii_case(target))
        .filter(|(_, (_, parent))| !parent.as_ref().is_some_and(named_like_target))
        .map(|(pid, _)| *pid)
        .collect();
    roots.sort();
    roots
}

fn process_snapshot(details: ProcessRefreshKind) -> Result<System> {
    let mut system = System::new().context("reading the process list")?;
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, details);
    Ok(system)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(name: &str, parent: Option<u32>) -> (OsString, Option<Pid>) {
        (OsString::from(name), parent.map(Pid::from_u32))
    }

    #[test]
    fn root_is_the_process_whose_parent_has_another_name() {
        let processes = HashMap::from([
            (Pid::from_u32(1), process("explorer.exe", None)),
            (Pid::from_u32(10), process("chrome.exe", Some(1))),
            (Pid::from_u32(11), process("chrome.exe", Some(10))),
            (Pid::from_u32(12), process("chrome.exe", Some(10))),
        ]);
        let roots = root_processes_named(&processes, &OsString::from("chrome.exe"));
        assert_eq!(roots, vec![Pid::from_u32(10)]);
    }

    #[test]
    fn child_whose_parent_has_exited_is_a_root() {
        let processes = HashMap::from([(Pid::from_u32(20), process("chrome.exe", Some(999)))]);
        let roots = root_processes_named(&processes, &OsString::from("chrome.exe"));
        assert_eq!(roots, vec![Pid::from_u32(20)]);
    }

    #[test]
    fn separate_trees_give_one_root_each_lowest_pid_first() {
        let processes = HashMap::from([
            (Pid::from_u32(1), process("explorer.exe", None)),
            (Pid::from_u32(30), process("chrome.exe", Some(1))),
            (Pid::from_u32(31), process("chrome.exe", Some(30))),
            (Pid::from_u32(10), process("chrome.exe", Some(1))),
        ]);
        let roots = root_processes_named(&processes, &OsString::from("chrome.exe"));
        assert_eq!(roots, vec![Pid::from_u32(10), Pid::from_u32(30)]);
    }

    #[test]
    fn name_match_ignores_case() {
        let processes = HashMap::from([(Pid::from_u32(5), process("Spotify.exe", None))]);
        let roots = root_processes_named(&processes, &OsString::from("spotify.exe"));
        assert_eq!(roots, vec![Pid::from_u32(5)]);
    }

    #[test]
    fn no_match_gives_no_roots() {
        let processes = HashMap::from([(Pid::from_u32(5), process("firefox.exe", None))]);
        assert!(root_processes_named(&processes, &OsString::from("chrome.exe")).is_empty());
    }
}
