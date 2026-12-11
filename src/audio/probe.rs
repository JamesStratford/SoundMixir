//! Checks that Windows really runs the mic mixer on a microphone.
//!
//! Installing only registers the effect. Windows decides whether to load it when an app
//! next records from the mic, and on some devices it never does. The probe records from
//! the mic for a moment itself and watches the link for the effect's heartbeat, so a
//! microphone where the effect doesn't run shows up straight away, with a reason,
//! instead of as "waiting for an app" forever.

use std::time::{Duration, Instant};

use mic_link::{GLOBAL_LINK_NAME, LinkFormat, LinkMemory, SharedLink};
use wasapi::{DeviceEnumerator, Direction, StreamMode, WasapiError};

/// How long the effect gets to appear. Windows builds the audio graph, loads the DLL
/// and starts the stream well within this on a healthy machine.
const PROBE_TIMEOUT: Duration = Duration::from_secs(4);
const POLL_INTERVAL: Duration = Duration::from_millis(50);
/// Shared-mode buffer for the probe's own recording, in 100 ns units: 100 ms.
const PROBE_BUFFER_HNS: i64 = 1_000_000;
const START_ATTEMPTS: u32 = 3;
const RETRY_DELAY: Duration = Duration::from_millis(700);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeOutcome {
    /// The effect processed the microphone, in this format.
    Running(LinkFormat),
    /// Recording from the mic worked, but Windows never ran the effect on it.
    NotLoaded,
    /// The mic couldn't be recorded from at all; the text says why.
    MicUnavailable(String),
}

impl ProbeOutcome {
    /// One line for the log and the diagnostic report.
    pub fn summary(&self) -> String {
        match self {
            ProbeOutcome::Running(format) => format!(
                "the mic mixer is running ({} Hz, {} channel(s))",
                format.sample_rate, format.channels
            ),
            ProbeOutcome::NotLoaded => {
                "the mic recorded, but Windows did not run the mic mixer on it".into()
            }
            ProbeOutcome::MicUnavailable(reason) => format!("could not record: {reason}"),
        }
    }
}

/// Records briefly from `microphone_id` and reports whether the effect ran. Blocks for
/// up to a few seconds, so call it off the GUI thread.
pub fn probe_effect(microphone_id: &str) -> ProbeOutcome {
    let outcome = std::thread::scope(|scope| {
        scope
            .spawn(|| run_probe(microphone_id))
            .join()
            .unwrap_or_else(|_| ProbeOutcome::MicUnavailable("the check crashed".into()))
    });
    log::info!("mic mixer check on {microphone_id}: {}", outcome.summary());
    outcome
}

fn run_probe(microphone_id: &str) -> ProbeOutcome {
    if wasapi::initialize_mta().is_err() {
        return ProbeOutcome::MicUnavailable("Windows audio could not be started".into());
    }
    // Straight after an install the audio service has only just restarted, so the mic
    // may take a moment to come back.
    let mut attempt = 1;
    let recording = loop {
        match start_recording(microphone_id) {
            Ok(recording) => break recording,
            Err(error) if attempt < START_ATTEMPTS => {
                log::info!("mic mixer check attempt {attempt} could not record yet: {error}");
                attempt += 1;
                std::thread::sleep(RETRY_DELAY);
            }
            Err(error) => {
                log::warn!("mic mixer check could not record from {microphone_id}: {error}");
                return ProbeOutcome::MicUnavailable(explain_recording_error(&error));
            }
        }
    };
    let outcome = watch_for_effect(&recording);
    let _ = recording.client.stop_stream();
    outcome
}

struct Recording {
    client: wasapi::AudioClient,
    capture: wasapi::AudioCaptureClient,
    bytes_per_frame: usize,
}

fn start_recording(microphone_id: &str) -> Result<Recording, WasapiError> {
    let device = DeviceEnumerator::new()?.get_device(microphone_id)?;
    let mut client = device.get_iaudioclient()?;
    let format = client.get_mixformat()?;
    log::info!(
        "mic mixer check: mic shared format {} Hz, {} channel(s), {} bit",
        format.get_samplespersec(),
        format.get_nchannels(),
        format.get_bitspersample()
    );
    let mode = StreamMode::PollingShared {
        autoconvert: false,
        buffer_duration_hns: PROBE_BUFFER_HNS,
    };
    client.initialize_client(&format, Direction::Capture, mode, None)?;
    let capture = client.get_audiocaptureclient()?;
    client.start_stream()?;
    Ok(Recording {
        client,
        capture,
        bytes_per_frame: format.get_blockalign() as usize,
    })
}

/// The effect is running once its heartbeat moves while the probe records.
fn watch_for_effect(recording: &Recording) -> ProbeOutcome {
    let deadline = Instant::now() + PROBE_TIMEOUT;
    let mut link: Option<SharedLink> = None;
    let mut first_heartbeat = None;
    let mut buffer = Vec::new();
    while Instant::now() < deadline {
        drain(recording, &mut buffer);
        if link.is_none() {
            link = SharedLink::open(GLOBAL_LINK_NAME).ok();
        }
        if let Some(link) = &link {
            let layout = link.layout();
            let heartbeat = layout.effect_heartbeat();
            match first_heartbeat {
                None => first_heartbeat = Some(heartbeat),
                Some(first) if heartbeat != first => {
                    if let Some(format) = layout.microphone_format() {
                        return ProbeOutcome::Running(format);
                    }
                }
                Some(_) => {}
            }
        }
        std::thread::sleep(POLL_INTERVAL);
    }
    ProbeOutcome::NotLoaded
}

/// Reads and discards what the mic recorded, so the stream keeps flowing.
fn drain(recording: &Recording, buffer: &mut Vec<u8>) {
    while let Ok(Some(frames)) = recording.capture.get_next_packet_size() {
        if frames == 0 {
            return;
        }
        let byte_count = frames as usize * recording.bytes_per_frame.max(1);
        if buffer.len() < byte_count {
            buffer.resize(byte_count, 0);
        }
        if recording
            .capture
            .read_from_device(&mut buffer[..byte_count])
            .is_err()
        {
            return;
        }
    }
}

fn explain_recording_error(error: &WasapiError) -> String {
    match error {
        WasapiError::Windows(windows_error) => explain_hresult(windows_error.code().0),
        WasapiError::DeviceNotFound(_) => "the microphone isn't connected".into(),
        other => other.to_string(),
    }
}

const E_ACCESSDENIED: i32 = 0x8007_0005_u32 as i32;
const AUDCLNT_E_DEVICE_INVALIDATED: i32 = 0x8889_0004_u32 as i32;
const AUDCLNT_E_DEVICE_IN_USE: i32 = 0x8889_000A_u32 as i32;
const AUDCLNT_E_ENDPOINT_CREATE_FAILED: i32 = 0x8889_000F_u32 as i32;
const AUDCLNT_E_SERVICE_NOT_RUNNING: i32 = 0x8889_0010_u32 as i32;
const E_NOTFOUND: i32 = 0x8007_0490_u32 as i32;

/// What a failure to record from the mic means for the user, in plain words.
fn explain_hresult(code: i32) -> String {
    match code {
        E_ACCESSDENIED => "Windows blocked access to the microphone. Turn on \"Let desktop \
             apps access your microphone\" in Settings > Privacy & security > Microphone."
            .into(),
        AUDCLNT_E_DEVICE_IN_USE => "another app is using this mic in exclusive mode, which \
             also bypasses the mic mixer. Close it, or untick \"Allow applications to take \
             exclusive control\" in the mic's Advanced properties."
            .into(),
        AUDCLNT_E_DEVICE_INVALIDATED | E_NOTFOUND => {
            "the microphone was unplugged or disabled".into()
        }
        AUDCLNT_E_SERVICE_NOT_RUNNING => "the Windows Audio service isn't running".into(),
        AUDCLNT_E_ENDPOINT_CREATE_FAILED => "Windows couldn't start this microphone. If it \
             only fails with the mic mixer installed, uninstall it and save a diagnostic \
             report."
            .into(),
        other => format!("Windows error {:#010x}", other as u32),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn privacy_block_points_at_the_setting() {
        assert!(explain_hresult(E_ACCESSDENIED).contains("Privacy & security"));
    }

    #[test]
    fn exclusive_use_is_explained() {
        assert!(explain_hresult(AUDCLNT_E_DEVICE_IN_USE).contains("exclusive"));
    }

    #[test]
    fn unknown_errors_show_their_code() {
        assert_eq!(
            explain_hresult(0x8000_4005_u32 as i32),
            "Windows error 0x80004005"
        );
    }

    #[test]
    fn summaries_name_the_outcome() {
        let running = ProbeOutcome::Running(LinkFormat {
            sample_rate: 16_000,
            channels: 1,
        });
        assert_eq!(
            running.summary(),
            "the mic mixer is running (16000 Hz, 1 channel(s))"
        );
        assert!(ProbeOutcome::NotLoaded.summary().contains("did not run"));
    }
}

/// Records from the real default microphone. Opt-in: `cargo test -- --ignored`.
#[cfg(test)]
mod device_tests {
    use super::*;

    #[test]
    #[ignore = "needs audio devices"]
    fn probe_records_from_the_default_microphone() {
        wasapi::initialize_mta().ok().unwrap();
        let id = DeviceEnumerator::new()
            .unwrap()
            .get_default_device_for_role(Direction::Capture, wasapi::Role::Console)
            .unwrap()
            .get_id()
            .unwrap();
        let outcome = probe_effect(&id);
        assert!(
            !matches!(outcome, ProbeOutcome::MicUnavailable(_)),
            "{outcome:?}"
        );
    }
}
