//! The audio link between the SoundMixir app and its microphone effect.
//!
//! The effect runs inside Windows' audio engine (`audiodg.exe`) on the user's real
//! microphone. It creates a block of shared memory, says which format the microphone
//! runs at, and mixes whatever the app writes there into the microphone signal.
//!
//! ```text
//! SoundMixir app ── LinkWriter ──► [ shared ring ] ──► LinkReader ── mic effect ──► Discord
//! ```
//!
//! The ring holds one writer and any number of readers. Positions count frames since
//! the writer started and only grow, so every reader keeps its own position, and a
//! reader that falls behind skips ahead instead of blocking the writer.

mod layout;
mod mixing;
mod reader;
#[cfg(windows)]
mod shared_memory;
mod writer;
mod writer_watch;

pub use layout::{LinkFormat, MAX_CHANNELS, RING_FRAMES};
pub use mixing::{GainRamp, apply_gain_ramp, soft_clip};
pub use reader::{LatencyWindow, LinkReader};
#[cfg(windows)]
pub use shared_memory::{LinkError, SharedLink};
pub use writer::LinkWriter;
pub use writer_watch::WriterWatch;

pub use layout::LinkLayout;

/// COM class id of the microphone effect, shared by the effect, its installer and
/// the app.
pub const MIC_MIXER_CLSID: u128 = 0x3e392c06_b61e_40ee_88cc_ec68d621bffe;

/// Name of the link the installed effect creates. `Global\` makes it visible across
/// sessions, since the audio engine runs as a service.
pub const GLOBAL_LINK_NAME: &str = r"Global\SoundMixirMicLink";

/// Access to a mapped [`LinkLayout`], however it is backed.
pub trait LinkMemory {
    fn layout(&self) -> &LinkLayout;
}

/// A link in ordinary process memory, for tests and tools.
pub struct HeapLink {
    layout: Box<LinkLayout>,
}

impl HeapLink {
    pub fn new() -> Self {
        Self {
            layout: LinkLayout::boxed_zeroed(),
        }
    }
}

impl Default for HeapLink {
    fn default() -> Self {
        Self::new()
    }
}

impl LinkMemory for HeapLink {
    fn layout(&self) -> &LinkLayout {
        &self.layout
    }
}
