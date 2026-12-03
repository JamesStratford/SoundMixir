//! The audio processing object (APO) that mixes the link into the microphone.

use std::mem::size_of;
use std::sync::Mutex;

use mic_link::{
    GLOBAL_LINK_NAME, LatencyWindow, LinkFormat, LinkMemory, LinkReader, SharedLink, WriterWatch,
    soft_clip,
};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Foundation::{E_INVALIDARG, E_OUTOFMEMORY, E_POINTER};
use windows::Win32::Media::Audio::Apo::{
    APO_CONNECTION_DESCRIPTOR, APO_CONNECTION_PROPERTY, APO_FLAG,
    APO_FLAG_BITSPERSAMPLE_MUST_MATCH, APO_FLAG_FRAMESPERSECOND_MUST_MATCH, APO_FLAG_INPLACE,
    APO_FLAG_SAMPLESPERFRAME_MUST_MATCH, APO_REG_PROPERTIES, APOERR_ALREADY_INITIALIZED,
    APOERR_APO_LOCKED, APOERR_FORMAT_NOT_SUPPORTED, APOERR_NOT_INITIALIZED,
    APOERR_NUM_CONNECTIONS_INVALID, APOInitBaseStruct, BUFFER_SILENT, BUFFER_VALID,
    IAudioMediaType, IAudioProcessingObject, IAudioProcessingObject_Impl,
    IAudioProcessingObjectConfiguration, IAudioProcessingObjectConfiguration_Impl,
    IAudioProcessingObjectRT, IAudioProcessingObjectRT_Impl, IAudioSystemEffects,
    IAudioSystemEffects_Impl, IAudioSystemEffects2, IAudioSystemEffects2_Impl,
};
use windows::Win32::System::Com::CoTaskMemAlloc;
use windows_core::{Interface, Ref, implement};

use crate::MIC_MIXER_CLSID;
use crate::debug_log::debug_log;
use crate::wave_format::float_format;

/// Audio collected before SoundMixir's audio starts playing into the mic, and the most
/// it may lag before catching up. Small, because this delay is what listeners hear
/// between pressing a hotkey and the sound starting.
const LINK_TARGET_MS: u64 = 20;
const LINK_MAX_MS: u64 = 80;

const FRIENDLY_NAME: &str = "SoundMixir Microphone Mixer";
const COPYRIGHT: &str = "SoundMixir";

#[implement(
    IAudioProcessingObject,
    IAudioProcessingObjectRT,
    IAudioProcessingObjectConfiguration,
    IAudioSystemEffects,
    IAudioSystemEffects2
)]
pub struct MicMixer {
    link_name: String,
    state: Mutex<MixerState>,
}

#[derive(Default)]
struct MixerState {
    initialized: bool,
    stream: Option<LockedStream>,
}

/// Everything that exists between `LockForProcess` and `UnlockForProcess`.
struct LockedStream {
    format: LinkFormat,
    /// `None` if the link couldn't be created; the microphone then passes through.
    link: Option<SharedLink>,
    reader: LinkReader,
    writer_watch: WriterWatch,
}

impl MicMixer {
    /// The effect as the audio engine creates it, on the global link.
    pub fn for_installed_effect() -> MicMixer {
        MicMixer::with_link_name(GLOBAL_LINK_NAME)
    }

    /// An effect on a link of another name, for tests.
    pub fn with_link_name(link_name: &str) -> MicMixer {
        MicMixer {
            link_name: link_name.to_owned(),
            state: Mutex::new(MixerState::default()),
        }
    }
}

impl LockedStream {
    fn open(format: LinkFormat, link_name: &str) -> LockedStream {
        let link = match SharedLink::create(link_name) {
            Ok(link) => {
                link.layout().publish_microphone_format(format);
                debug_log(&format!(
                    "streaming at {} Hz, {} channel(s); link {link_name} open",
                    format.sample_rate, format.channels
                ));
                Some(link)
            }
            Err(error) => {
                debug_log(&format!("could not open the link {link_name}: {error}"));
                None
            }
        };
        LockedStream {
            format,
            link,
            reader: LinkReader::new(LatencyWindow::from_milliseconds(
                format.sample_rate,
                LINK_TARGET_MS,
                LINK_MAX_MS,
            )),
            writer_watch: WriterWatch::default(),
        }
    }

    /// Processes one buffer in place: optional mute, then SoundMixir's audio on top.
    /// Returns whether the result holds any sound.
    fn process(&mut self, samples: &mut [f32], input_is_silent: bool) -> bool {
        if input_is_silent {
            samples.fill(0.0);
        }
        let Some(link) = &self.link else {
            return !input_is_silent;
        };
        let layout = link.layout();
        layout.beat_effect_heartbeat();
        let muted = layout.is_microphone_muted() && self.writer_watch.is_writer_alive(link);
        if muted {
            samples.fill(0.0);
        }
        let mixed = self.reader.mix_into(link, samples, self.format) > 0;
        if mixed {
            soft_clip(samples);
        }
        mixed || !(input_is_silent || muted)
    }
}

fn copy_to_wide_string(destination: &mut [u16; 256], text: &str) {
    let wide: Vec<u16> = text.encode_utf16().take(destination.len() - 1).collect();
    destination[..wide.len()].copy_from_slice(&wide);
    destination[wide.len()] = 0;
}

impl IAudioProcessingObject_Impl for MicMixer_Impl {
    fn Reset(&self) -> windows_core::Result<()> {
        if let Some(stream) = &mut self.state.lock().unwrap().stream {
            stream.reader.reset();
        }
        Ok(())
    }

    fn GetLatency(&self) -> windows_core::Result<i64> {
        Ok(0)
    }

    fn GetRegistrationProperties(&self) -> windows_core::Result<*mut APO_REG_PROPERTIES> {
        debug_log("asked for registration properties");
        let properties =
            unsafe { CoTaskMemAlloc(size_of::<APO_REG_PROPERTIES>()) }.cast::<APO_REG_PROPERTIES>();
        if properties.is_null() {
            return Err(E_OUTOFMEMORY.into());
        }
        let mut registration = APO_REG_PROPERTIES {
            clsid: MIC_MIXER_CLSID,
            Flags: registration_flags(),
            u32MajorVersion: 1,
            u32MinorVersion: 0,
            u32MinInputConnections: 1,
            u32MaxInputConnections: 1,
            u32MinOutputConnections: 1,
            u32MaxOutputConnections: 1,
            u32MaxInstances: u32::MAX,
            u32NumAPOInterfaces: 1,
            iidAPOInterfaceList: [IAudioProcessingObject::IID],
            ..Default::default()
        };
        copy_to_wide_string(&mut registration.szFriendlyName, FRIENDLY_NAME);
        copy_to_wide_string(&mut registration.szCopyrightInfo, COPYRIGHT);
        unsafe { properties.write(registration) };
        Ok(properties)
    }

    fn Initialize(&self, data_size: u32, data: *const u8) -> windows_core::Result<()> {
        debug_log(&format!("initialise called with {data_size} bytes"));
        if data.is_null() || (data_size as usize) < size_of::<APOInitBaseStruct>() {
            debug_log("initialise refused: setup data too small");
            return Err(E_INVALIDARG.into());
        }
        let mut state = self.state.lock().unwrap();
        if state.initialized {
            return Err(APOERR_ALREADY_INITIALIZED.into());
        }
        state.initialized = true;
        debug_log(&format!("initialised ({data_size} bytes of setup data)"));
        Ok(())
    }

    fn IsInputFormatSupported(
        &self,
        opposite_format: Ref<IAudioMediaType>,
        requested_format: Ref<IAudioMediaType>,
    ) -> windows_core::Result<IAudioMediaType> {
        accept_matching_float_format(opposite_format, requested_format)
    }

    fn IsOutputFormatSupported(
        &self,
        opposite_format: Ref<IAudioMediaType>,
        requested_format: Ref<IAudioMediaType>,
    ) -> windows_core::Result<IAudioMediaType> {
        accept_matching_float_format(opposite_format, requested_format)
    }

    fn GetInputChannelCount(&self) -> windows_core::Result<u32> {
        debug_log("asked for the input channel count");
        let state = self.state.lock().unwrap();
        let stream = state.stream.as_ref().ok_or(APOERR_NOT_INITIALIZED)?;
        Ok(u32::from(stream.format.channels))
    }
}

/// In-place processing: input and output must be the same float format.
fn accept_matching_float_format(
    opposite_format: Ref<IAudioMediaType>,
    requested_format: Ref<IAudioMediaType>,
) -> windows_core::Result<IAudioMediaType> {
    let requested = requested_format.ok().map_err(|_| E_POINTER)?;
    debug_log(&format!("format check: {}", describe_format(requested)));
    let Some(format) = float_format(requested) else {
        debug_log("refused a format that isn't 32-bit float");
        return Err(APOERR_FORMAT_NOT_SUPPORTED.into());
    };
    if let Some(opposite) = opposite_format.as_ref()
        && float_format(opposite) != Some(format)
    {
        debug_log("refused differing input and output formats");
        return Err(APOERR_FORMAT_NOT_SUPPORTED.into());
    }
    Ok(requested.clone())
}

fn describe_format(media_type: &IAudioMediaType) -> String {
    let wave = unsafe { media_type.GetAudioFormat() };
    if wave.is_null() {
        return "no format".into();
    }
    let wave = unsafe { wave.read_unaligned() };
    let (tag, rate, channels, bits) = (
        wave.wFormatTag,
        wave.nSamplesPerSec,
        wave.nChannels,
        wave.wBitsPerSample,
    );
    format!("tag {tag:#x}, {rate} Hz, {channels} ch, {bits} bit")
}

fn registration_flags() -> APO_FLAG {
    APO_FLAG(
        APO_FLAG_INPLACE.0
            | APO_FLAG_SAMPLESPERFRAME_MUST_MATCH.0
            | APO_FLAG_FRAMESPERSECOND_MUST_MATCH.0
            | APO_FLAG_BITSPERSAMPLE_MUST_MATCH.0,
    )
}

impl IAudioProcessingObjectConfiguration_Impl for MicMixer_Impl {
    fn LockForProcess(
        &self,
        input_count: u32,
        inputs: *const *const APO_CONNECTION_DESCRIPTOR,
        output_count: u32,
        outputs: *const *const APO_CONNECTION_DESCRIPTOR,
    ) -> windows_core::Result<()> {
        debug_log(&format!(
            "lock for process: {input_count} input(s), {output_count} output(s)"
        ));
        if input_count != 1 || output_count != 1 || inputs.is_null() || outputs.is_null() {
            return Err(APOERR_NUM_CONNECTIONS_INVALID.into());
        }
        let mut state = self.state.lock().unwrap();
        if !state.initialized {
            return Err(APOERR_NOT_INITIALIZED.into());
        }
        if state.stream.is_some() {
            return Err(APOERR_APO_LOCKED.into());
        }
        let input = unsafe { &**inputs };
        let media_type = input.pFormat.as_ref().ok_or(E_POINTER)?;
        let Some(format) = float_format(media_type) else {
            debug_log(&format!("lock refused: {}", describe_format(media_type)));
            return Err(APOERR_FORMAT_NOT_SUPPORTED.into());
        };
        state.stream = Some(LockedStream::open(format, &self.link_name));
        Ok(())
    }

    fn UnlockForProcess(&self) -> windows_core::Result<()> {
        let mut state = self.state.lock().unwrap();
        state.stream.take().ok_or(APOERR_NOT_INITIALIZED)?;
        debug_log("stream stopped");
        Ok(())
    }
}

impl IAudioProcessingObjectRT_Impl for MicMixer_Impl {
    /// Runs on the audio engine's real-time thread: no allocation, no blocking. If the
    /// state is momentarily held elsewhere, the microphone passes through unchanged.
    fn APOProcess(
        &self,
        input_count: u32,
        inputs: *const *const APO_CONNECTION_PROPERTY,
        output_count: u32,
        outputs: *mut *mut APO_CONNECTION_PROPERTY,
    ) {
        if input_count != 1 || output_count != 1 || inputs.is_null() || outputs.is_null() {
            return;
        }
        let (input, output) = unsafe { (&**inputs, &mut **outputs) };
        let Ok(mut state) = self.state.try_lock() else {
            pass_through(input, output);
            return;
        };
        let Some(stream) = &mut state.stream else {
            pass_through(input, output);
            return;
        };
        let sample_count = input.u32ValidFrameCount as usize * stream.format.channels();
        let samples = unsafe { output_samples(input, output, sample_count) };
        let input_is_silent = input.u32BufferFlags == BUFFER_SILENT;
        let has_sound = stream.process(samples, input_is_silent);
        output.u32ValidFrameCount = input.u32ValidFrameCount;
        output.u32BufferFlags = if has_sound {
            BUFFER_VALID
        } else {
            BUFFER_SILENT
        };
    }

    fn CalcInputFrames(&self, output_frame_count: u32) -> u32 {
        output_frame_count
    }

    fn CalcOutputFrames(&self, input_frame_count: u32) -> u32 {
        input_frame_count
    }
}

impl IAudioSystemEffects_Impl for MicMixer_Impl {}

impl IAudioSystemEffects2_Impl for MicMixer_Impl {
    /// The mixer adds audio rather than offering a user-visible effect (like noise
    /// suppression) that apps could query, so the list is empty.
    fn GetEffectsList(
        &self,
        effect_ids: *mut *mut windows_core::GUID,
        effect_count: *mut u32,
        _event: HANDLE,
    ) -> windows_core::Result<()> {
        debug_log("asked for the effects list");
        if effect_ids.is_null() || effect_count.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe {
            *effect_ids = std::ptr::null_mut();
            *effect_count = 0;
        }
        Ok(())
    }
}

/// The output buffer, holding a copy of the input when the engine gave two buffers.
///
/// # Safety
/// Both connections must hold at least `sample_count` floats.
unsafe fn output_samples<'a>(
    input: &APO_CONNECTION_PROPERTY,
    output: &'a mut APO_CONNECTION_PROPERTY,
    sample_count: usize,
) -> &'a mut [f32] {
    let source = input.pBuffer as *const f32;
    let destination = output.pBuffer as *mut f32;
    unsafe {
        if source != destination {
            std::ptr::copy_nonoverlapping(source, destination, sample_count);
        }
        std::slice::from_raw_parts_mut(destination, sample_count)
    }
}

fn pass_through(input: &APO_CONNECTION_PROPERTY, output: &mut APO_CONNECTION_PROPERTY) {
    if input.pBuffer != output.pBuffer && input.u32BufferFlags != BUFFER_SILENT {
        // Without a locked format the frame size is unknown, so nothing can be copied
        // safely; mark the buffer silent instead of passing garbage on.
        output.u32BufferFlags = BUFFER_SILENT;
    } else {
        output.u32BufferFlags = input.u32BufferFlags;
    }
    output.u32ValidFrameCount = input.u32ValidFrameCount;
}

#[cfg(test)]
mod tests;
