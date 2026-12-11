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
    /// Windows' default recording device. Apps whose input is set to "Default"
    /// (Discord, Steam, most games and browsers) record from this one.
    pub default_microphone_id: Option<String>,
    /// The default communications recording device. Usually the same device, but
    /// Windows lets the two differ, and some call apps follow this one instead.
    pub communications_microphone_id: Option<String>,
}

impl EndpointList {
    /// The microphone to mix into when the user hasn't chosen one: Windows' default
    /// recording device, else its default communications device.
    pub fn suggested_microphone_id(&self) -> Option<String> {
        self.default_microphone_id
            .clone()
            .or_else(|| self.communications_microphone_id.clone())
    }

    /// Why apps might not hear the chosen microphone, if Windows' defaults point at
    /// other devices. `None` when the chosen mic is the default for both roles.
    pub fn default_device_hint(&self, chosen_id: &str) -> Option<String> {
        let name_of = |id: &str| {
            self.capture
                .iter()
                .find(|endpoint| endpoint.id.eq_ignore_ascii_case(id))
                .map_or_else(|| "another microphone".to_owned(), |e| e.name.clone())
        };
        let is_chosen = |id: &Option<String>| {
            id.as_deref()
                .is_none_or(|id| id.eq_ignore_ascii_case(chosen_id))
        };
        match (
            is_chosen(&self.default_microphone_id),
            is_chosen(&self.communications_microphone_id),
        ) {
            (true, true) => None,
            (false, _) => {
                let default = name_of(self.default_microphone_id.as_deref().unwrap_or_default());
                Some(format!(
                    "Apps whose input is set to \"Default\" record from {default}, not this \
                     mic. Pick this mic in those apps, or choose {default} here."
                ))
            }
            (true, false) => {
                let communications = name_of(
                    self.communications_microphone_id
                        .as_deref()
                        .unwrap_or_default(),
                );
                Some(format!(
                    "Windows' default communications mic is {communications}. Call apps \
                     that follow it won't hear SoundMixir unless you pick this mic in them."
                ))
            }
        }
    }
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
            default_microphone_id: default_microphone_id(Role::Console),
            communications_microphone_id: default_microphone_id(Role::Communications),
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
fn default_microphone_id(role: Role) -> Option<String> {
    let enumerator = DeviceEnumerator::new().ok()?;
    let device = enumerator
        .get_default_device_for_role(Direction::Capture, role)
        .ok()?;
    device.get_id().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoint(id: &str, name: &str) -> AudioEndpoint {
        AudioEndpoint {
            id: id.into(),
            name: name.into(),
        }
    }

    fn list(default: Option<&str>, communications: Option<&str>) -> EndpointList {
        EndpointList {
            render: Vec::new(),
            capture: vec![
                endpoint("headset", "Headset Mic"),
                endpoint("webcam", "Webcam Mic"),
            ],
            default_microphone_id: default.map(Into::into),
            communications_microphone_id: communications.map(Into::into),
        }
    }

    #[test]
    fn the_default_recording_device_is_suggested_over_the_communications_one() {
        assert_eq!(
            list(Some("headset"), Some("webcam")).suggested_microphone_id(),
            Some("headset".into())
        );
        assert_eq!(
            list(None, Some("webcam")).suggested_microphone_id(),
            Some("webcam".into())
        );
        assert_eq!(list(None, None).suggested_microphone_id(), None);
    }

    #[test]
    fn no_hint_when_the_chosen_mic_is_the_default_for_both_roles() {
        assert_eq!(
            list(Some("headset"), Some("headset")).default_device_hint("headset"),
            None
        );
        assert_eq!(
            list(Some("HEADSET"), None).default_device_hint("headset"),
            None,
            "ids compare case-insensitively, and a missing default is no conflict"
        );
    }

    #[test]
    fn hint_names_the_default_mic_apps_actually_record_from() {
        let hint = list(Some("webcam"), Some("webcam"))
            .default_device_hint("headset")
            .unwrap();
        assert!(hint.contains("Webcam Mic"), "{hint}");
    }

    #[test]
    fn hint_names_a_differing_communications_mic() {
        let hint = list(Some("headset"), Some("webcam"))
            .default_device_hint("headset")
            .unwrap();
        assert!(hint.contains("communications"), "{hint}");
        assert!(hint.contains("Webcam Mic"), "{hint}");
    }
}
