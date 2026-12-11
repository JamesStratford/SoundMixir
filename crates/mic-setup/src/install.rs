//! Applying and undoing an [`InstallPlan`]. Needs administrator rights.
//!
//! Before anything changes, the previous value of every shared registry value is saved
//! to an install record, so uninstall restores the device exactly, even after an
//! install that failed halfway.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::plan::{
    COMPOSITE_ENDPOINT_EFFECTS, DISABLE_SYSTEM_EFFECTS, EndpointEffects, InstallPlan,
    LEGACY_ENDPOINT_EFFECT, RegistryValue, ValueChange, capture_endpoint_guid, endpoint_key,
    plan_install,
};
use crate::registry;

pub const EFFECT_DLL_NAME: &str = "soundmixir_mic_apo.dll";

#[derive(Debug, Serialize, Deserialize)]
struct InstallRecord {
    endpoint_guid: String,
    dll_path: PathBuf,
    owned_keys: Vec<String>,
    /// The shared values as they were before install.
    previous_values: Vec<ValueChange>,
}

pub(crate) fn record_path() -> Result<PathBuf> {
    let program_data = std::env::var_os("ProgramData").context("ProgramData is not set")?;
    Ok(PathBuf::from(program_data)
        .join("SoundMixir")
        .join("mic-install.json"))
}

pub(crate) fn installed_dll_path() -> Result<PathBuf> {
    let program_files = std::env::var_os("ProgramFiles").context("ProgramFiles is not set")?;
    Ok(PathBuf::from(program_files)
        .join("SoundMixir")
        .join(EFFECT_DLL_NAME))
}

fn load_record() -> Result<Option<InstallRecord>> {
    let path = record_path()?;
    match fs::read_to_string(&path) {
        Ok(text) => Ok(Some(serde_json::from_str(&text).with_context(|| {
            format!("reading the install record {}", path.display())
        })?)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("opening {}", path.display())),
    }
}

fn save_record(record: &InstallRecord) -> Result<()> {
    let path = record_path()?;
    fs::create_dir_all(path.parent().expect("record path has a folder"))?;
    fs::write(&path, serde_json::to_string_pretty(record)?)
        .with_context(|| format!("saving the install record {}", path.display()))
}

pub fn read_endpoint_effects(endpoint_guid: &str) -> Result<EndpointEffects> {
    let endpoint = endpoint_key(endpoint_guid);
    if !registry::key_exists(&endpoint)? {
        bail!("recording device {endpoint_guid} is not in the registry");
    }
    let effects_key = format!(r"{endpoint}\FxProperties");
    let composite = match registry::read_value(&effects_key, COMPOSITE_ENDPOINT_EFFECTS)? {
        Some(RegistryValue::MultiString(list)) => Some(list),
        Some(RegistryValue::String(single)) => Some(vec![single]),
        _ => None,
    };
    let legacy = match registry::read_value(&effects_key, LEGACY_ENDPOINT_EFFECT)? {
        Some(RegistryValue::String(single)) => Some(single),
        _ => None,
    };
    let properties_key = format!(r"{endpoint}\Properties");
    let enhancements_disabled = match registry::read_value(&properties_key, DISABLE_SYSTEM_EFFECTS)?
    {
        Some(RegistryValue::Dword(flag)) => Some(flag),
        _ => None,
    };
    Ok(EndpointEffects {
        composite,
        legacy,
        enhancements_disabled,
    })
}

/// The plan for `endpoint_id` as things stand, for `--dry-run`. Needs no rights.
pub fn describe_install(endpoint_id: &str) -> Result<InstallPlan> {
    let endpoint_guid = capture_endpoint_guid(endpoint_id)?;
    let current = read_endpoint_effects(&endpoint_guid)?;
    let dll_path = installed_dll_path()?;
    Ok(plan_install(
        &endpoint_guid,
        &current,
        &dll_path.to_string_lossy(),
    ))
}

/// Installs the effect on `endpoint_id`, moving it there if it is on another device.
pub fn install(endpoint_id: &str, source_dll: &Path) -> Result<()> {
    registry::enable_restore_privileges()?;
    if !source_dll.is_file() {
        bail!("{} is missing; reinstall SoundMixir", source_dll.display());
    }
    if load_record()?.is_some() {
        uninstall()?;
    }
    let endpoint_guid = capture_endpoint_guid(endpoint_id)?;
    let current = read_endpoint_effects(&endpoint_guid)?;
    let dll_path = installed_dll_path()?;
    let plan = plan_install(&endpoint_guid, &current, &dll_path.to_string_lossy());

    let previous_values = plan
        .changes
        .iter()
        .filter(|change| !plan.is_owned(change))
        .map(|change| {
            Ok(ValueChange {
                value: registry::read_value(&change.key, &change.name)?,
                ..change.clone()
            })
        })
        .collect::<Result<Vec<_>>>()?;
    save_record(&InstallRecord {
        endpoint_guid,
        dll_path: dll_path.clone(),
        owned_keys: plan.owned_keys.clone(),
        previous_values,
    })?;

    with_audio_service_stopped(|| {
        fs::create_dir_all(dll_path.parent().expect("dll path has a folder"))?;
        fs::copy(source_dll, &dll_path)
            .with_context(|| format!("copying the effect to {}", dll_path.display()))?;
        for change in &plan.changes {
            registry::write_value(&change.key, &change.name, change.value.as_ref())?;
        }
        Ok(())
    })?;
    prepare_effect_log_folder()
}

/// The effect logs to `%ProgramData%\SoundMixir\logs`. It runs as Local Service,
/// which can't write there by default, so that account gets modify rights on this one
/// folder.
fn prepare_effect_log_folder() -> Result<()> {
    let folder = record_path()?.with_file_name("logs");
    fs::create_dir_all(&folder)
        .with_context(|| format!("creating the log folder {}", folder.display()))?;
    let output = Command::new("icacls")
        .arg(&folder)
        .args(["/grant", "*S-1-5-19:(OI)(CI)M"])
        .output()
        .context("running icacls.exe")?;
    if !output.status.success() {
        bail!(
            "could not let the audio engine write its log: {}",
            String::from_utf8_lossy(&output.stdout).trim()
        );
    }
    Ok(())
}

/// Removes the effect and puts back every value it changed.
pub fn uninstall() -> Result<()> {
    registry::enable_restore_privileges()?;
    let Some(record) = load_record()? else {
        bail!("the microphone effect is not installed");
    };
    with_audio_service_stopped(|| {
        for previous in record.previous_values.iter().rev() {
            registry::write_value(&previous.key, &previous.name, previous.value.as_ref())?;
        }
        for key in &record.owned_keys {
            registry::delete_key_tree(key)?;
        }
        match fs::remove_file(&record.dll_path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(error).with_context(|| format!("deleting {}", record.dll_path.display()))
            }
            _ => Ok(()),
        }
    })?;
    fs::remove_file(record_path()?).context("deleting the install record")
}

/// The audio engine reads device effects when it starts and keeps the DLL loaded, so
/// changes happen with it stopped. It is started again even if `change` fails.
fn with_audio_service_stopped(change: impl FnOnce() -> Result<()>) -> Result<()> {
    run_net(&["stop", "Audiosrv", "/y"])?;
    let changed = change();
    let restarted = run_net(&["start", "Audiosrv"]);
    changed.and(restarted)
}

fn run_net(arguments: &[&str]) -> Result<()> {
    let output = Command::new("net")
        .args(arguments)
        .output()
        .context("running net.exe")?;
    let text = String::from_utf8_lossy(&output.stderr);
    // "The service has not been started" (2182) or "already started" (2182/1056) are fine.
    if output.status.success() || text.contains("2182") || text.contains("1056") {
        return Ok(());
    }
    bail!("net {} failed: {}", arguments.join(" "), text.trim())
}
