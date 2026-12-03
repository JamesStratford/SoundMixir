//! Captures the chosen source and streams it into the microphone effect.
//!
//! ```text
//! chrome.exe ──WASAPI capture──► volume / on-air ramp ──► mic link ──► effect on the real mic
//! ```
//!
//! The capture stream is opened in exactly the microphone's format (rate and channel
//! count, 32-bit float), which the effect publishes in the link. Windows' own
//! resampler converts the source on the way in, so nothing is resampled here.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use mic_link::{
    GLOBAL_LINK_NAME, GainRamp, LinkError, LinkFormat, LinkMemory, LinkWriter, SharedLink,
    apply_gain_ramp,
};
use wasapi::{AudioClient, DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat};

use super::controls::{LevelMeters, LiveControls};
use super::mixer::peak_level;
use super::scope::Scope;
use super::sources::{SoundSource, find_root_process};

const BYTES_PER_SAMPLE: usize = 4;
/// Shared-mode buffer requested from Windows, in 100 ns units: 20 ms.
const DEVICE_BUFFER_HNS: i64 = 200_000;
/// How long the capture thread waits for audio before re-checking everything else.
const EVENT_TIMEOUT_MS: u32 = 100;
/// How often to check the effect is alive and its format unchanged.
const LINK_CHECK: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineConfig {
    pub source: SoundSource,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineStatus {
    Stopped,
    Running,
    Failed(String),
}

/// Whether the microphone effect is receiving what the engine sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectConnection {
    /// No effect has created the link: not installed, or no app is recording the mic.
    NotRunning,
    /// The link is open but the effect hasn't processed audio lately.
    Idle,
    /// The effect is mixing into the microphone right now.
    Mixing,
}

impl EffectConnection {
    fn from_u8(value: u8) -> EffectConnection {
        match value {
            2 => EffectConnection::Mixing,
            1 => EffectConnection::Idle,
            _ => EffectConnection::NotRunning,
        }
    }
}

/// State shared between the engine and its capture thread.
struct EngineShared {
    controls: Arc<LiveControls>,
    meters: Arc<LevelMeters>,
    scope: Arc<Scope>,
    connection: AtomicU8,
    failure: Mutex<Option<String>>,
}

impl EngineShared {
    fn set_connection(&self, connection: EffectConnection) {
        self.connection.store(connection as u8, Ordering::Relaxed);
    }
}

pub struct AudioEngine {
    shared: Arc<EngineShared>,
    pipeline: Option<Pipeline>,
}

/// The capture thread of one running configuration.
struct Pipeline {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
    /// The application process being captured; `None` for a device.
    process_id: Option<u32>,
}

impl AudioEngine {
    pub fn new(controls: Arc<LiveControls>, meters: Arc<LevelMeters>, scope: Arc<Scope>) -> Self {
        Self {
            shared: Arc::new(EngineShared {
                controls,
                meters,
                scope,
                connection: AtomicU8::new(EffectConnection::NotRunning as u8),
                failure: Mutex::new(None),
            }),
            pipeline: None,
        }
    }

    /// Stops whatever is running and starts streaming with `config`.
    pub fn start(&mut self, config: &EngineConfig) -> Result<()> {
        self.stop();
        *self.shared.failure.lock().unwrap() = None;
        self.shared.scope.clear();
        let target = resolve_source(&config.source)?;
        let process_id = target.process_id();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let shared = Arc::clone(&self.shared);
        let thread = std::thread::Builder::new()
            .name("source capture".into())
            .spawn(move || {
                if let Err(error) = run_capture(&target, &shared, &thread_stop) {
                    let message = format!("{error:#}");
                    log::error!("capture stopped: {message}");
                    shared.failure.lock().unwrap().get_or_insert(message);
                }
                shared.set_connection(EffectConnection::NotRunning);
            })
            .context("starting the capture thread")?;
        self.pipeline = Some(Pipeline {
            stop,
            thread,
            process_id,
        });
        Ok(())
    }

    pub fn stop(&mut self) {
        if let Some(pipeline) = self.pipeline.take() {
            pipeline.stop.store(true, Ordering::Relaxed);
            if pipeline.thread.join().is_err() {
                log::error!("the capture thread panicked");
            }
        }
    }

    /// Current state. A pipeline whose thread failed is torn down here.
    pub fn status(&mut self) -> EngineStatus {
        let failure = self.shared.failure.lock().unwrap().clone();
        if let Some(message) = failure {
            self.stop();
            return EngineStatus::Failed(message);
        }
        match self.pipeline {
            Some(_) => EngineStatus::Running,
            None => EngineStatus::Stopped,
        }
    }

    /// Whether the running capture follows a process that has since closed or been
    /// replaced, as when the source app restarts. Captures of a device never go stale.
    pub fn is_capturing_stale_process(&self, config: &EngineConfig) -> bool {
        let Some(captured) = self
            .pipeline
            .as_ref()
            .and_then(|pipeline| pipeline.process_id)
        else {
            return false;
        };
        match resolve_source(&config.source) {
            Ok(current) => current.process_id() != Some(captured),
            Err(_) => true,
        }
    }

    pub fn effect_connection(&self) -> EffectConnection {
        EffectConnection::from_u8(self.shared.connection.load(Ordering::Relaxed))
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

enum CaptureTarget {
    Application { process_id: u32 },
    DeviceLoopback { device_id: String },
}

impl CaptureTarget {
    fn process_id(&self) -> Option<u32> {
        match self {
            CaptureTarget::Application { process_id } => Some(*process_id),
            CaptureTarget::DeviceLoopback { .. } => None,
        }
    }
}

fn resolve_source(source: &SoundSource) -> Result<CaptureTarget> {
    match source {
        SoundSource::Application { executable } if executable.is_empty() => {
            bail!("Choose an application to stream from.")
        }
        SoundSource::Application { executable } => Ok(CaptureTarget::Application {
            process_id: find_root_process(executable)?,
        }),
        SoundSource::DeviceLoopback { device_id } => Ok(CaptureTarget::DeviceLoopback {
            device_id: device_id.clone(),
        }),
    }
}

fn open_capture_client(target: &CaptureTarget, format: LinkFormat) -> Result<AudioClient> {
    let mut client = match target {
        CaptureTarget::Application { process_id } => {
            AudioClient::new_application_loopback_client(*process_id, true)
                .context("opening application capture (needs Windows 10 2004 or later)")?
        }
        CaptureTarget::DeviceLoopback { device_id } => {
            let enumerator = DeviceEnumerator::new().context("creating device enumerator")?;
            enumerator
                .get_device(device_id)
                .context("the selected device is no longer available")?
                .get_iaudioclient()
                .context("opening audio device")?
        }
    };
    let wave_format = WaveFormat::new(
        32,
        32,
        SampleType::Float,
        format.sample_rate as usize,
        format.channels(),
        None,
    );
    let mode = StreamMode::EventsShared {
        autoconvert: true,
        buffer_duration_hns: DEVICE_BUFFER_HNS,
    };
    client
        .initialize_client(&wave_format, Direction::Capture, mode, None)
        .context("starting capture")?;
    Ok(client)
}

/// Captures the source for as long as the engine runs, so the meters and visualizer
/// show it even without the effect, and streams it into the effect whenever one is
/// running. Capture restarts in the microphone's format when the effect appears or the
/// format changes.
fn run_capture(target: &CaptureTarget, shared: &EngineShared, stop: &AtomicBool) -> Result<()> {
    wasapi::initialize_mta().ok().context("initialising COM")?;
    let mut link = ConnectedLink::connect();
    let result = (|| {
        while !stop.load(Ordering::Relaxed) {
            let format = link.as_ref().map_or(PREVIEW_FORMAT, ConnectedLink::format);
            capture_in_format(target, format, &mut link, shared, stop)?;
        }
        Ok(())
    })();
    if let Some(link) = &link {
        link.release_microphone();
    }
    result
}

/// Without the effect there is no microphone format to match, so capture runs in this.
const PREVIEW_FORMAT: LinkFormat = LinkFormat {
    sample_rate: 48_000,
    channels: 2,
};

/// Captures in `format` until told to stop, or until the link needs another format.
fn capture_in_format(
    target: &CaptureTarget,
    format: LinkFormat,
    link: &mut Option<ConnectedLink>,
    shared: &EngineShared,
    stop: &AtomicBool,
) -> Result<()> {
    let client = open_capture_client(target, format)?;
    let event = client.set_get_eventhandle()?;
    let capture = client.get_audiocaptureclient()?;
    let mut block = SourceBlock::new(format);
    let mut bytes: Vec<u8> = Vec::new();
    let mut next_check = Instant::now();

    client.start_stream()?;
    while !stop.load(Ordering::Relaxed) {
        if let Some(connected) = link.as_ref() {
            connected.sync_microphone_mute(&shared.controls);
        }
        if Instant::now() >= next_check {
            next_check = Instant::now() + LINK_CHECK;
            if refresh_link(link, shared) != Some(format) && link.is_some() {
                break;
            }
        }
        if event.wait_for_event(EVENT_TIMEOUT_MS).is_err() {
            continue;
        }
        while let Some(frames) = capture.get_next_packet_size()?.filter(|&frames| frames > 0) {
            let byte_count = frames as usize * format.channels() * BYTES_PER_SAMPLE;
            if bytes.len() < byte_count {
                bytes.resize(byte_count, 0);
            }
            let (frames_read, _) = capture.read_from_device(&mut bytes[..byte_count])?;
            let read = frames_read as usize * format.channels() * BYTES_PER_SAMPLE;
            decode_samples(&bytes[..read], &mut block.samples);
            block.process(shared);
            if let Some(connected) = link.as_ref() {
                connected.write(&block.samples);
            }
        }
    }
    client.stop_stream()?;
    Ok(())
}

/// Connects to the effect if it has appeared, drops a link whose format changed, and
/// reports the connection. Returns the format the link wants, if connected.
fn refresh_link(link: &mut Option<ConnectedLink>, shared: &EngineShared) -> Option<LinkFormat> {
    if let Some(stale) = link.take_if(|connected| !connected.is_current()) {
        stale.release_microphone();
    }
    if link.is_none() {
        *link = ConnectedLink::connect();
    }
    match link {
        Some(connected) => {
            shared.set_connection(connected.take_activity());
            Some(connected.format())
        }
        None => {
            shared.set_connection(EffectConnection::NotRunning);
            None
        }
    }
}

/// One block of captured source audio and the gain state carried between blocks.
struct SourceBlock {
    samples: Vec<f32>,
    format: LinkFormat,
    current_gain: f32,
}

impl SourceBlock {
    fn new(format: LinkFormat) -> Self {
        Self {
            samples: Vec::new(),
            format,
            current_gain: 0.0,
        }
    }

    /// Meters the source as captured, then applies volume and on-air switching (ramped,
    /// so it never clicks).
    fn process(&mut self, shared: &EngineShared) {
        let controls = &shared.controls;
        shared.meters.source.raise_to(peak_level(&self.samples));
        shared.scope.record(&self.samples, self.format);
        let target_gain = if controls.is_source_on_air() {
            controls.source_gain.load()
        } else {
            0.0
        };
        let ramp = GainRamp {
            start: self.current_gain,
            end: target_gain,
        };
        apply_gain_ramp(&mut self.samples, self.format.channels(), ramp);
        self.current_gain = target_gain;
        shared.meters.output.raise_to(peak_level(&self.samples));
    }
}

/// An open link to a running effect, written in the microphone's format.
struct ConnectedLink {
    link: SharedLink,
    writer: LinkWriter,
    last_effect_heartbeat: std::cell::Cell<u64>,
}

impl ConnectedLink {
    /// `None` while no effect is running (or it hasn't published its format yet).
    fn connect() -> Option<ConnectedLink> {
        let link = match SharedLink::open(GLOBAL_LINK_NAME) {
            Ok(link) => link,
            Err(LinkError::NotFound) => return None,
            Err(error) => {
                log::warn!("could not open the microphone link: {error}");
                return None;
            }
        };
        let format = link.layout().microphone_format()?;
        let writer = LinkWriter::start(&link, format);
        let heartbeat = link.layout().effect_heartbeat();
        Some(ConnectedLink {
            link,
            writer,
            last_effect_heartbeat: std::cell::Cell::new(heartbeat),
        })
    }

    fn format(&self) -> LinkFormat {
        self.writer.format()
    }

    fn is_current(&self) -> bool {
        self.link.layout().microphone_format() == Some(self.format())
    }

    fn write(&self, samples: &[f32]) {
        self.writer.write(&self.link, samples);
    }

    fn sync_microphone_mute(&self, controls: &LiveControls) {
        self.writer
            .set_microphone_muted(&self.link, !controls.is_microphone_on_air());
    }

    /// Whether the effect has processed audio since the last call.
    fn take_activity(&self) -> EffectConnection {
        let heartbeat = self.link.layout().effect_heartbeat();
        let previous = self.last_effect_heartbeat.replace(heartbeat);
        if heartbeat != previous {
            EffectConnection::Mixing
        } else {
            EffectConnection::Idle
        }
    }

    /// Never leave the user's real microphone muted behind us.
    fn release_microphone(&self) {
        self.writer.set_microphone_muted(&self.link, false);
    }
}

fn decode_samples(bytes: &[u8], samples: &mut Vec<f32>) {
    samples.clear();
    samples.extend(
        bytes
            .as_chunks::<BYTES_PER_SAMPLE>()
            .0
            .iter()
            .map(|sample| f32::from_le_bytes(*sample)),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_decode_from_little_endian_floats() {
        let original = [0.0_f32, -1.0, 0.123_456, 1.0];
        let bytes: Vec<u8> = original
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect();
        let mut decoded = Vec::new();
        decode_samples(&bytes, &mut decoded);
        assert_eq!(decoded, original);
    }

    #[test]
    fn empty_application_is_rejected() {
        let source = SoundSource::Application {
            executable: String::new(),
        };
        assert!(resolve_source(&source).is_err());
    }

    fn shared_with(controls: LiveControls) -> EngineShared {
        EngineShared {
            controls: Arc::new(controls),
            meters: Arc::default(),
            scope: Arc::default(),
            connection: AtomicU8::new(EffectConnection::NotRunning as u8),
            failure: Mutex::new(None),
        }
    }

    fn block_of(samples: &[f32]) -> SourceBlock {
        let mut block = SourceBlock::new(LinkFormat {
            sample_rate: 48_000,
            channels: 1,
        });
        block.samples = samples.to_vec();
        block
    }

    #[test]
    fn off_air_source_is_silenced_but_still_metered() {
        let shared = shared_with(LiveControls::new(1.0));
        let mut block = block_of(&[0.8; 4]);
        block.process(&shared);
        assert_eq!(block.samples, vec![0.0; 4]);
        assert_eq!(shared.meters.source.take(), 0.8);
        assert_eq!(shared.meters.output.take(), 0.0);
    }

    #[test]
    fn going_on_air_fades_in_to_the_source_gain() {
        let controls = LiveControls::new(0.5);
        controls.set_source_on_air(true);
        let shared = shared_with(controls);
        let mut block = block_of(&[1.0; 4]);

        block.process(&shared);
        assert_eq!(block.samples, vec![0.125, 0.25, 0.375, 0.5]);

        block.samples = vec![1.0; 4];
        block.process(&shared);
        assert_eq!(block.samples, vec![0.5; 4], "steady once faded in");
        assert_eq!(shared.meters.output.take(), 0.5);
    }

    #[test]
    fn connection_state_round_trips() {
        for connection in [
            EffectConnection::NotRunning,
            EffectConnection::Idle,
            EffectConnection::Mixing,
        ] {
            assert_eq!(EffectConnection::from_u8(connection as u8), connection);
        }
    }
}

/// Exercises real WASAPI capture. Opt-in because build machines have no audio:
/// `cargo test -- --ignored`.
#[cfg(test)]
mod device_tests {
    use super::*;

    #[test]
    #[ignore = "needs audio devices"]
    fn application_capture_opens_in_a_microphone_format() {
        wasapi::initialize_mta().ok().unwrap();
        let target = CaptureTarget::Application {
            process_id: find_root_process("explorer.exe").unwrap(),
        };
        for format in [
            LinkFormat {
                sample_rate: 48_000,
                channels: 1,
            },
            LinkFormat {
                sample_rate: 44_100,
                channels: 2,
            },
        ] {
            let client = open_capture_client(&target, format).unwrap();
            client.start_stream().unwrap();
            client.stop_stream().unwrap();
        }
    }

    #[test]
    #[ignore = "needs audio devices"]
    fn engine_waits_for_the_effect_without_failing() {
        let controls = Arc::new(LiveControls::new(1.0));
        let mut engine = AudioEngine::new(
            controls,
            Arc::new(LevelMeters::default()),
            Arc::new(Scope::default()),
        );
        let config = EngineConfig {
            source: SoundSource::Application {
                executable: "explorer.exe".into(),
            },
        };
        engine.start(&config).unwrap();
        std::thread::sleep(Duration::from_millis(600));
        assert_eq!(engine.status(), EngineStatus::Running);
        assert_eq!(engine.effect_connection(), EffectConnection::NotRunning);
        engine.stop();
    }
}
