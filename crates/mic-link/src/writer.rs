use std::sync::atomic::Ordering;

use crate::layout::RING_FRAMES;
use crate::{LinkFormat, LinkMemory};

/// The app's end of the link. There must be only one writer at a time.
pub struct LinkWriter {
    format: LinkFormat,
}

impl LinkWriter {
    /// Starts writing in `format`, which should be the microphone's format.
    /// Positions carry on from wherever the link is, so readers never see time go back.
    pub fn start(link: &impl LinkMemory, format: LinkFormat) -> LinkWriter {
        link.layout()
            .header
            .writer_format
            .store(format.pack(), Ordering::Release);
        LinkWriter { format }
    }

    pub fn format(&self) -> LinkFormat {
        self.format
    }

    /// Appends interleaved samples. A trailing partial frame is ignored.
    pub fn write(&self, link: &impl LinkMemory, samples: &[f32]) {
        let layout = link.layout();
        let channels = self.format.channels();
        let mut frames = samples.len() / channels;
        let mut samples = &samples[..frames * channels];
        if frames > RING_FRAMES {
            samples = &samples[(frames - RING_FRAMES) * channels..];
            frames = RING_FRAMES;
        }
        let start = layout.header.write_position.load(Ordering::Relaxed);
        for (offset, frame) in samples.chunks_exact(channels).enumerate() {
            let slot = ((start + offset as u64) % RING_FRAMES as u64) as usize * channels;
            for (channel, sample) in frame.iter().enumerate() {
                layout
                    .sample(slot + channel)
                    .store(sample.to_bits(), Ordering::Relaxed);
            }
        }
        layout
            .header
            .write_position
            .store(start + frames as u64, Ordering::Release);
    }

    /// Mutes or unmutes the real microphone signal in the effect. Also tells the effect
    /// the app is alive; call it regularly, since the effect ignores the mute of an app
    /// that has stopped calling (see [`crate::WriterWatch`]).
    pub fn set_microphone_muted(&self, link: &impl LinkMemory, muted: bool) {
        let layout = link.layout();
        layout.set_microphone_muted(muted);
        layout
            .header
            .writer_heartbeat
            .fetch_add(1, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HeapLink, LatencyWindow, LinkReader};

    const STEREO: LinkFormat = LinkFormat {
        sample_rate: 48_000,
        channels: 2,
    };

    fn write_position(link: &HeapLink) -> u64 {
        link.layout().header.write_position.load(Ordering::Acquire)
    }

    #[test]
    fn trailing_partial_frame_is_ignored() {
        let link = HeapLink::new();
        let writer = LinkWriter::start(&link, STEREO);
        writer.write(&link, &[0.1, 0.1, 0.2, 0.2, 0.3]);
        assert_eq!(write_position(&link), 2);
    }

    #[test]
    fn oversized_write_keeps_only_the_newest_ring_full() {
        let link = HeapLink::new();
        let mono = LinkFormat {
            sample_rate: 48_000,
            channels: 1,
        };
        let writer = LinkWriter::start(&link, mono);
        let mut reader = LinkReader::new(LatencyWindow {
            target_frames: 1,
            max_frames: 2,
        });
        reader.mix_into(&link, &mut [0.0], mono);

        let samples: Vec<f32> = (0..RING_FRAMES + 100).map(|index| index as f32).collect();
        writer.write(&link, &samples);

        assert_eq!(write_position(&link), RING_FRAMES as u64);
        let mut newest = [0.0];
        reader.mix_into(&link, &mut newest, mono);
        assert_eq!(newest, [(RING_FRAMES + 99) as f32]);
    }

    #[test]
    fn restarting_the_writer_never_moves_the_position_back() {
        let link = HeapLink::new();
        LinkWriter::start(&link, STEREO).write(&link, &[0.5; 8]);
        let restarted = LinkWriter::start(&link, STEREO);
        restarted.write(&link, &[0.5; 2]);
        assert_eq!(write_position(&link), 5);
    }

    #[test]
    fn starting_publishes_the_format_readers_check() {
        let link = HeapLink::new();
        let writer = LinkWriter::start(&link, STEREO);
        let published = link.layout().header.writer_format.load(Ordering::Acquire);
        assert_eq!(LinkFormat::unpack(published), Some(writer.format()));
    }

    #[test]
    fn muting_also_beats_the_writer_heartbeat() {
        let link = HeapLink::new();
        let writer = LinkWriter::start(&link, STEREO);
        writer.set_microphone_muted(&link, true);
        assert!(link.layout().is_microphone_muted());
        writer.set_microphone_muted(&link, false);
        assert!(!link.layout().is_microphone_muted());
        assert_eq!(link.layout().writer_heartbeat(), 2);
    }
}
