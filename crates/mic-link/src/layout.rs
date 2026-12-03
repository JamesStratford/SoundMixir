//! The bytes both processes agree on. Changing anything here means bumping
//! [`LAYOUT_VERSION`], since an old effect and a new app may meet.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

pub(crate) const MAGIC: u32 = u32::from_le_bytes(*b"SMXL");
pub(crate) const LAYOUT_VERSION: u32 = 1;

/// Frames the ring holds. Readers stay far closer to the writer than this (see
/// [`crate::LatencyWindow`]), so the writer never overwrites audio being read.
pub const RING_FRAMES: usize = 32_768;
pub const MAX_CHANNELS: usize = 8;

/// The microphone's stream format, which the app must write in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkFormat {
    pub sample_rate: u32,
    pub channels: u16,
}

impl LinkFormat {
    const NONE: u64 = 0;

    pub(crate) fn pack(self) -> u64 {
        (u64::from(self.sample_rate) << 16) | u64::from(self.channels)
    }

    pub(crate) fn unpack(packed: u64) -> Option<LinkFormat> {
        if packed == Self::NONE {
            return None;
        }
        let format = LinkFormat {
            sample_rate: (packed >> 16) as u32,
            channels: (packed & 0xFFFF) as u16,
        };
        format.is_valid().then_some(format)
    }

    pub fn is_valid(self) -> bool {
        self.sample_rate > 0 && (1..=MAX_CHANNELS).contains(&usize::from(self.channels))
    }

    pub fn channels(self) -> usize {
        usize::from(self.channels)
    }
}

#[repr(C)]
pub struct LinkHeader {
    pub(crate) magic: AtomicU32,
    pub(crate) layout_version: AtomicU32,
    /// Format the microphone effect processes in. Written by the effect.
    pub(crate) microphone_format: AtomicU64,
    /// Format the ring's current contents are in. Written by the app.
    pub(crate) writer_format: AtomicU64,
    /// Frames written since the writer started. Published after the samples.
    pub(crate) write_position: AtomicU64,
    /// Bumped by the effect on every processed buffer, so the app can tell it is alive.
    pub(crate) effect_heartbeat: AtomicU64,
    /// Bumped by the app while it runs, so the effect can ignore a stale mute.
    pub(crate) writer_heartbeat: AtomicU64,
    pub(crate) microphone_muted: AtomicU32,
    _reserved: AtomicU32,
}

/// Everything in the shared memory. Samples are atomics so that the two processes
/// touching them at once is well defined; relaxed atomic loads and stores of `u32`
/// compile to ordinary moves.
#[repr(C)]
pub struct LinkLayout {
    pub(crate) header: LinkHeader,
    pub(crate) samples: [AtomicU32; RING_FRAMES * MAX_CHANNELS],
}

impl LinkLayout {
    pub const SIZE: usize = std::mem::size_of::<LinkLayout>();

    pub(crate) fn boxed_zeroed() -> Box<LinkLayout> {
        // All-zero bytes are a valid LinkLayout (atomics of zero). Built directly on the
        // heap because the layout is too large for the stack.
        let memory = std::alloc::Layout::new::<LinkLayout>();
        unsafe {
            let pointer = std::alloc::alloc_zeroed(memory).cast::<LinkLayout>();
            if pointer.is_null() {
                std::alloc::handle_alloc_error(memory);
            }
            let layout = Box::from_raw(pointer);
            layout.stamp();
            layout
        }
    }

    /// Marks freshly created, zeroed memory as a link of this version.
    pub(crate) fn stamp(&self) {
        self.header
            .layout_version
            .store(LAYOUT_VERSION, Ordering::Relaxed);
        self.header.magic.store(MAGIC, Ordering::Release);
    }

    pub(crate) fn is_compatible(&self) -> bool {
        self.header.magic.load(Ordering::Acquire) == MAGIC
            && self.header.layout_version.load(Ordering::Relaxed) == LAYOUT_VERSION
    }

    pub fn microphone_format(&self) -> Option<LinkFormat> {
        LinkFormat::unpack(self.header.microphone_format.load(Ordering::Acquire))
    }

    pub fn publish_microphone_format(&self, format: LinkFormat) {
        self.header
            .microphone_format
            .store(format.pack(), Ordering::Release);
    }

    pub fn effect_heartbeat(&self) -> u64 {
        self.header.effect_heartbeat.load(Ordering::Relaxed)
    }

    pub fn beat_effect_heartbeat(&self) {
        self.header.effect_heartbeat.fetch_add(1, Ordering::Relaxed);
    }

    pub fn writer_heartbeat(&self) -> u64 {
        self.header.writer_heartbeat.load(Ordering::Relaxed)
    }

    pub fn is_microphone_muted(&self) -> bool {
        self.header.microphone_muted.load(Ordering::Relaxed) != 0
    }

    pub fn set_microphone_muted(&self, muted: bool) {
        self.header
            .microphone_muted
            .store(u32::from(muted), Ordering::Relaxed);
    }

    pub(crate) fn sample(&self, index: usize) -> &AtomicU32 {
        &self.samples[index]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_round_trips_through_packing() {
        let format = LinkFormat {
            sample_rate: 44_100,
            channels: 2,
        };
        assert_eq!(LinkFormat::unpack(format.pack()), Some(format));
    }

    #[test]
    fn unset_or_invalid_format_unpacks_to_none() {
        assert_eq!(LinkFormat::unpack(0), None);
        let too_many_channels = LinkFormat {
            sample_rate: 48_000,
            channels: 9,
        };
        assert_eq!(LinkFormat::unpack(too_many_channels.pack()), None);
    }

    #[test]
    fn fresh_layout_is_compatible() {
        assert!(LinkLayout::boxed_zeroed().is_compatible());
    }

    #[test]
    fn foreign_magic_or_version_is_incompatible() {
        let layout = LinkLayout::boxed_zeroed();
        layout
            .header
            .layout_version
            .store(LAYOUT_VERSION + 1, Ordering::Relaxed);
        assert!(!layout.is_compatible());

        let layout = LinkLayout::boxed_zeroed();
        layout.header.magic.store(0, Ordering::Relaxed);
        assert!(!layout.is_compatible());
    }

    /// The app and the effect are built separately and may come from different
    /// versions, so the bytes are a contract. If this fails, bump `LAYOUT_VERSION`
    /// and then update the expected numbers.
    #[test]
    fn shared_bytes_match_layout_version_1() {
        use std::mem::offset_of;
        assert_eq!(LAYOUT_VERSION, 1);
        assert_eq!(offset_of!(LinkHeader, magic), 0);
        assert_eq!(offset_of!(LinkHeader, layout_version), 4);
        assert_eq!(offset_of!(LinkHeader, microphone_format), 8);
        assert_eq!(offset_of!(LinkHeader, writer_format), 16);
        assert_eq!(offset_of!(LinkHeader, write_position), 24);
        assert_eq!(offset_of!(LinkHeader, effect_heartbeat), 32);
        assert_eq!(offset_of!(LinkHeader, writer_heartbeat), 40);
        assert_eq!(offset_of!(LinkHeader, microphone_muted), 48);
        assert_eq!(offset_of!(LinkLayout, samples), 56);
        assert_eq!(LinkLayout::SIZE, 56 + RING_FRAMES * MAX_CHANNELS * 4);
        assert_eq!(
            LinkFormat {
                sample_rate: 48_000,
                channels: 2
            }
            .pack(),
            0xBB80_0002
        );
    }
}
