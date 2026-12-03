//! Reading the stream format the audio engine offers the effect.

use mic_link::LinkFormat;
use windows::Win32::Media::Audio::Apo::IAudioMediaType;
use windows::Win32::Media::Audio::{WAVEFORMATEX, WAVEFORMATEXTENSIBLE};
use windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE;
use windows::Win32::Media::Multimedia::{KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT};

/// The effect processes 32-bit float only, which is what the engine uses internally.
/// Returns `None` for anything else.
pub fn float_format(media_type: &IAudioMediaType) -> Option<LinkFormat> {
    let wave = unsafe { media_type.GetAudioFormat() };
    if wave.is_null() {
        return None;
    }
    unsafe { float_format_of(wave) }
}

/// # Safety
/// `wave` must point at a valid `WAVEFORMATEX`, followed by the extensible fields when
/// its tag says so.
pub unsafe fn float_format_of(wave: *const WAVEFORMATEX) -> Option<LinkFormat> {
    let header = unsafe { wave.read_unaligned() };
    let is_float = match u32::from(header.wFormatTag) {
        WAVE_FORMAT_IEEE_FLOAT => true,
        WAVE_FORMAT_EXTENSIBLE => {
            let extensible = unsafe { wave.cast::<WAVEFORMATEXTENSIBLE>().read_unaligned() };
            let sub_format = extensible.SubFormat;
            sub_format == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
        }
        _ => false,
    };
    let format = LinkFormat {
        sample_rate: header.nSamplesPerSec,
        channels: header.nChannels,
    };
    (is_float && header.wBitsPerSample == 32 && format.is_valid()).then_some(format)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wave(tag: u32, bits: u16, channels: u16) -> WAVEFORMATEX {
        WAVEFORMATEX {
            wFormatTag: tag as u16,
            nChannels: channels,
            nSamplesPerSec: 48_000,
            wBitsPerSample: bits,
            ..Default::default()
        }
    }

    #[test]
    fn accepts_plain_32_bit_float() {
        let format = unsafe { float_format_of(&wave(WAVE_FORMAT_IEEE_FLOAT, 32, 2)) };
        assert_eq!(
            format,
            Some(LinkFormat {
                sample_rate: 48_000,
                channels: 2
            })
        );
    }

    #[test]
    fn accepts_extensible_float_and_rejects_extensible_pcm() {
        let mut extensible = WAVEFORMATEXTENSIBLE {
            Format: wave(WAVE_FORMAT_EXTENSIBLE, 32, 1),
            SubFormat: KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
            ..Default::default()
        };
        let pointer = std::ptr::addr_of!(extensible).cast::<WAVEFORMATEX>();
        assert!(unsafe { float_format_of(pointer) }.is_some());

        extensible.SubFormat = windows::Win32::Media::KernelStreaming::KSDATAFORMAT_SUBTYPE_PCM;
        let pointer = std::ptr::addr_of!(extensible).cast::<WAVEFORMATEX>();
        assert!(unsafe { float_format_of(pointer) }.is_none());
    }

    #[test]
    fn rejects_integer_pcm() {
        assert!(unsafe { float_format_of(&wave(1, 16, 2)) }.is_none());
    }
}
