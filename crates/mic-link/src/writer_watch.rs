//! Lets the effect tell whether the app is still running, without a clock.

use crate::LinkMemory;

/// Buffers (about 10 ms each) the writer may go without a heartbeat before it counts
/// as gone: half a second.
const STALE_AFTER_BUFFERS: u32 = 50;

/// Tracks the app's heartbeat from the effect, one call per processed buffer.
#[derive(Debug, Default)]
pub struct WriterWatch {
    last_heartbeat: u64,
    buffers_without_beat: u32,
}

impl WriterWatch {
    /// Whether the writer has beaten recently. A mute set by an app that crashed would
    /// otherwise silence the user's real microphone for good.
    pub fn is_writer_alive(&mut self, link: &impl LinkMemory) -> bool {
        let heartbeat = link.layout().writer_heartbeat();
        if heartbeat != self.last_heartbeat {
            self.last_heartbeat = heartbeat;
            self.buffers_without_beat = 0;
            return true;
        }
        self.buffers_without_beat = self.buffers_without_beat.saturating_add(1);
        self.buffers_without_beat <= STALE_AFTER_BUFFERS
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HeapLink, LinkFormat, LinkWriter};

    #[test]
    fn writer_counts_as_gone_after_missing_beats() {
        let link = HeapLink::new();
        let writer = LinkWriter::start(
            &link,
            LinkFormat {
                sample_rate: 48_000,
                channels: 1,
            },
        );
        let mut watch = WriterWatch::default();
        writer.set_microphone_muted(&link, true);
        assert!(watch.is_writer_alive(&link));
        for _ in 0..STALE_AFTER_BUFFERS {
            assert!(watch.is_writer_alive(&link));
        }
        assert!(!watch.is_writer_alive(&link));
        writer.set_microphone_muted(&link, true);
        assert!(watch.is_writer_alive(&link));
    }
}
