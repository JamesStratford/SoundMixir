//! Audio endpoint enumeration.

use anyhow::{Context, Result};
use wasapi::{DeviceEnumerator, Direction, Role};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioEndpoint {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Default)]
pub struct EndpointList {
    /// Playback devices, whose whole output can be a source.
    pub render: Vec<AudioEndpoint>,
    /// Recording devices: the real microphones SoundMixir can mix into.
    pub capture: Vec<AudioEndpoint>,
    /// The microphone Windows uses for communications (Discord, Teams and the like).
    pub default_microphone_id: Option<String>,
}

/// Lists active endpoints. Runs on its own thread because COM must be initialised as
/// multi-threaded, and the GUI thread already holds a single-threaded apartment.
pub fn list_endpoints() -> Result<EndpointList> {
    std::thread::spawn(|| {
        wasapi::initialize_mta()
            .ok()
            .context("initialising COM for device enumeration")?;
        Ok(EndpointList {
            render: list_direction(Direction::Render)?,
            capture: list_direction(Direction::Capture)?,
            default_microphone_id: default_microphone_id(),
        })
    })
    .join()
    .map_err(|_| anyhow::anyhow!("device enumeration thread panicked"))?
}

fn list_direction(direction: Direction) -> Result<Vec<AudioEndpoint>> {
    let enumerator = DeviceEnumerator::new().context("creating device enumerator")?;
    let collection = enumerator
        .get_device_collection(direction)
        .context("listing audio devices")?;
    let mut endpoints = Vec::new();
    for device in &collection {
        let device = device.context("reading audio device")?;
        endpoints.push(AudioEndpoint {
            id: device.get_id().context("reading device id")?,
            name: device.get_friendlyname().context("reading device name")?,
        });
    }
    endpoints.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(endpoints)
}

/// `None` when the machine has no microphone at all.
fn default_microphone_id() -> Option<String> {
    let enumerator = DeviceEnumerator::new().ok()?;
    let device = enumerator
        .get_default_device_for_role(Direction::Capture, Role::Communications)
        .ok()?;
    device.get_id().ok()
}
