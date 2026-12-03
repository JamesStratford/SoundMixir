//! Drives the effect through its COM interfaces the way the audio engine does, with a
//! process-local link standing in for the global one.

use std::mem::ManuallyDrop;

use mic_link::{LinkWriter, SharedLink};
use windows::Win32::Media::Audio::Apo::{
    APO_CONNECTION_BUFFER_TYPE_EXTERNAL, IAudioMediaType_Impl, UNCOMPRESSEDAUDIOFORMAT,
};
use windows::Win32::Media::Audio::WAVEFORMATEX;
use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;
use windows_core::BOOL;

use super::*;

const MONO_48K: LinkFormat = LinkFormat {
    sample_rate: 48_000,
    channels: 1,
};
/// One 10 ms engine buffer, as the audio engine delivers them.
const FRAMES: usize = 480;
/// The reader's 20 ms cushion: the app must have written this much before playback.
const CUSHION_FRAMES: usize = 960;

#[implement(IAudioMediaType)]
struct TestMediaType {
    wave: std::cell::UnsafeCell<WAVEFORMATEX>,
}

impl TestMediaType {
    fn float(format: LinkFormat, bits: u16) -> IAudioMediaType {
        let wave = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
            nChannels: format.channels,
            nSamplesPerSec: format.sample_rate,
            wBitsPerSample: bits,
            nBlockAlign: format.channels * bits / 8,
            nAvgBytesPerSec: format.sample_rate * u32::from(format.channels * bits / 8),
            cbSize: 0,
        };
        TestMediaType {
            wave: std::cell::UnsafeCell::new(wave),
        }
        .into()
    }
}

impl IAudioMediaType_Impl for TestMediaType_Impl {
    fn IsCompressedFormat(&self) -> windows_core::Result<BOOL> {
        Ok(false.into())
    }
    fn IsEqual(&self, _other: Ref<IAudioMediaType>) -> windows_core::Result<u32> {
        Ok(0)
    }
    fn GetAudioFormat(&self) -> *mut WAVEFORMATEX {
        self.wave.get()
    }
    fn GetUncompressedAudioFormat(
        &self,
        _format: *mut UNCOMPRESSEDAUDIOFORMAT,
    ) -> windows_core::Result<()> {
        Ok(())
    }
}

/// An effect that has been initialised and locked for `format`, the way the engine
/// prepares it before streaming.
struct LockedEffect {
    processing: IAudioProcessingObjectRT,
    configuration: IAudioProcessingObjectConfiguration,
    link_name: String,
}

impl LockedEffect {
    fn new(test_name: &str) -> LockedEffect {
        let link_name = format!(
            r"Local\SoundMixirApoTest-{}-{test_name}",
            std::process::id()
        );
        let effect: IAudioProcessingObject = MicMixer::with_link_name(&link_name).into();
        let init = APOInitBaseStruct {
            cbSize: size_of::<APOInitBaseStruct>() as u32,
            clsid: MIC_MIXER_CLSID,
        };
        unsafe {
            let bytes = std::slice::from_raw_parts(
                std::ptr::from_ref(&init).cast::<u8>(),
                size_of::<APOInitBaseStruct>(),
            );
            effect.Initialize(bytes).unwrap();
        }
        let configuration: IAudioProcessingObjectConfiguration = effect.cast().unwrap();
        let descriptor = APO_CONNECTION_DESCRIPTOR {
            Type: APO_CONNECTION_BUFFER_TYPE_EXTERNAL,
            pBuffer: 0,
            u32MaxFrameCount: FRAMES as u32,
            pFormat: ManuallyDrop::new(Some(TestMediaType::float(MONO_48K, 32))),
            u32Signature: 0,
        };
        let descriptor_pointer = std::ptr::from_ref(&descriptor);
        unsafe {
            configuration
                .LockForProcess(&[descriptor_pointer], &[descriptor_pointer])
                .unwrap();
        }
        drop(ManuallyDrop::into_inner(descriptor.pFormat));
        LockedEffect {
            processing: effect.cast().unwrap(),
            configuration,
            link_name,
        }
    }

    /// Runs one buffer in place, as the engine does, returning its output flags.
    fn process(
        &self,
        samples: &mut [f32],
        flags: windows::Win32::Media::Audio::Apo::APO_BUFFER_FLAGS,
    ) -> windows::Win32::Media::Audio::Apo::APO_BUFFER_FLAGS {
        let mut connection = APO_CONNECTION_PROPERTY {
            pBuffer: samples.as_mut_ptr() as usize,
            u32ValidFrameCount: samples.len() as u32,
            u32BufferFlags: flags,
            u32Signature: 0,
        };
        let input: *const APO_CONNECTION_PROPERTY = &connection;
        let mut output: *mut APO_CONNECTION_PROPERTY = &mut connection;
        unsafe {
            self.processing.APOProcess(1, &input, 1, &mut output);
        }
        connection.u32BufferFlags
    }
}

impl Drop for LockedEffect {
    fn drop(&mut self) {
        unsafe { self.configuration.UnlockForProcess().unwrap() };
    }
}

#[test]
fn microphone_passes_through_when_the_app_sends_nothing() {
    let effect = LockedEffect::new("passthrough");
    let mut microphone = vec![0.25; FRAMES];
    let flags = effect.process(&mut microphone, BUFFER_VALID);
    assert_eq!(flags, BUFFER_VALID);
    assert!(microphone.iter().all(|sample| *sample == 0.25));
}

#[test]
fn app_audio_is_mixed_into_the_microphone() {
    let effect = LockedEffect::new("mix");
    let app = SharedLink::open(&effect.link_name).unwrap();
    assert_eq!(app.layout().microphone_format(), Some(MONO_48K));
    let writer = LinkWriter::start(&app, MONO_48K);

    let mut microphone = vec![0.25; FRAMES];
    effect.process(&mut microphone, BUFFER_VALID);
    writer.write(&app, &vec![0.5; CUSHION_FRAMES]);
    let mut microphone = vec![0.25; FRAMES];
    effect.process(&mut microphone, BUFFER_VALID);

    assert!(microphone.iter().all(|sample| *sample == 0.75));
    assert!(app.layout().effect_heartbeat() >= 2);
}

#[test]
fn app_audio_fills_a_silent_microphone_buffer() {
    let effect = LockedEffect::new("silent");
    let app = SharedLink::open(&effect.link_name).unwrap();
    let writer = LinkWriter::start(&app, MONO_48K);
    effect.process(&mut vec![0.0; FRAMES], BUFFER_SILENT);
    writer.write(&app, &vec![0.5; CUSHION_FRAMES]);

    let mut garbage = vec![123.0; FRAMES];
    let flags = effect.process(&mut garbage, BUFFER_SILENT);
    assert_eq!(flags, BUFFER_VALID);
    assert!(
        garbage.iter().all(|sample| *sample == 0.5),
        "silent input counts as zero"
    );
}

#[test]
fn muting_removes_the_voice_but_keeps_app_audio() {
    let effect = LockedEffect::new("mute");
    let app = SharedLink::open(&effect.link_name).unwrap();
    let writer = LinkWriter::start(&app, MONO_48K);
    writer.set_microphone_muted(&app, true);
    effect.process(&mut vec![0.0; FRAMES], BUFFER_VALID);
    writer.write(&app, &vec![0.5; CUSHION_FRAMES]);

    let mut microphone = vec![0.25; FRAMES];
    effect.process(&mut microphone, BUFFER_VALID);
    assert!(microphone.iter().all(|sample| *sample == 0.5));
}

#[test]
fn mute_from_an_app_that_stopped_is_ignored() {
    let effect = LockedEffect::new("stale-mute");
    let app = SharedLink::open(&effect.link_name).unwrap();
    let writer = LinkWriter::start(&app, MONO_48K);
    writer.set_microphone_muted(&app, true);
    drop(app);

    let mut microphone = vec![0.25; FRAMES];
    for _ in 0..60 {
        microphone.fill(0.25);
        effect.process(&mut microphone, BUFFER_VALID);
    }
    assert!(
        microphone.iter().all(|sample| *sample == 0.25),
        "the voice comes back"
    );
}

#[test]
fn loud_sums_are_soft_clipped() {
    let effect = LockedEffect::new("clip");
    let app = SharedLink::open(&effect.link_name).unwrap();
    let writer = LinkWriter::start(&app, MONO_48K);
    effect.process(&mut vec![0.0; FRAMES], BUFFER_VALID);
    writer.write(&app, &vec![0.9; CUSHION_FRAMES]);

    let mut microphone = vec![0.9; FRAMES];
    effect.process(&mut microphone, BUFFER_VALID);
    assert!(
        microphone
            .iter()
            .all(|sample| *sample > 0.9 && *sample <= 1.0)
    );
}

#[test]
fn integer_formats_are_refused() {
    let effect: IAudioProcessingObject = MicMixer::with_link_name("unused").into();
    let pcm16 = TestMediaType::float(MONO_48K, 16);
    let float32 = TestMediaType::float(MONO_48K, 32);
    unsafe {
        assert!(effect.IsInputFormatSupported(None, &pcm16).is_err());
        assert!(effect.IsInputFormatSupported(None, &float32).is_ok());
    }
}

#[test]
fn registration_properties_describe_an_in_place_effect() {
    let effect: IAudioProcessingObject = MicMixer::with_link_name("unused").into();
    unsafe {
        let properties = effect.GetRegistrationProperties().unwrap();
        assert_eq!((*properties).clsid, MIC_MIXER_CLSID);
        assert_ne!((*properties).Flags.0 & APO_FLAG_INPLACE.0, 0);
        windows::Win32::System::Com::CoTaskMemFree(Some(properties.cast()));
    }
}

#[test]
fn class_factory_creates_the_effect() {
    use windows::Win32::System::Com::IClassFactory;
    let mut factory: Option<IClassFactory> = None;
    let result = unsafe {
        crate::DllGetClassObject(
            &MIC_MIXER_CLSID,
            &IClassFactory::IID,
            std::ptr::from_mut(&mut factory).cast(),
        )
    };
    assert!(result.is_ok());
    let effect: IAudioProcessingObject = unsafe { factory.unwrap().CreateInstance(None) }.unwrap();
    assert!(effect.cast::<IAudioSystemEffects>().is_ok());
    assert!(effect.cast::<IAudioSystemEffects2>().is_ok());
}
