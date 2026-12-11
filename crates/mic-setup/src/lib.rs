//! Installs SoundMixir's microphone effect on a recording device, and removes it.
//!
//! The effect is registered as a COM class and an audio processing object, then added
//! to the device's list of endpoint effects after any the vendor already runs. Because
//! development builds aren't Microsoft-signed, install also sets
//! `DisableProtectedAudioDG`, which stops some DRM-protected media from playing sound
//! until the effect is removed.
//!
//! The app uses this crate to check status (no rights needed) and to launch the
//! `soundmixir-mic-setup` tool elevated for install and uninstall.

pub mod diagnostics;
pub mod elevation;
pub mod install;
pub mod plan;
mod registry;

use anyhow::Result;

pub use elevation::run_setup_elevated;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallState {
    NotInstalled,
    Installed,
}

/// Whether the effect is installed on `endpoint_id` (a WASAPI capture device id).
pub fn installation_state(endpoint_id: &str) -> Result<InstallState> {
    let endpoint_guid = plan::capture_endpoint_guid(endpoint_id)?;
    let effects = install::read_endpoint_effects(&endpoint_guid)?;
    let listed = effects
        .composite
        .as_deref()
        .is_some_and(plan::contains_mixer);
    let registered = registry::key_exists(&plan::apo_registration_key())?;
    Ok(if listed && registered {
        InstallState::Installed
    } else {
        InstallState::NotInstalled
    })
}
