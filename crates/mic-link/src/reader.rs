use std::sync::atomic::Ordering;

use crate::LinkMemory;
use crate::layout::{LinkFormat, RING_FRAMES};

/// How far behind the writer a reader plays, in frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LatencyWindow {
    /// Fresh audio collected before playback starts or resumes. Absorbs the writer
    /// delivering in bursts.
    pub target_frames: u64,
    /// Lag above this (clock drift, a stall) is dropped back down to the target.
    pub max_frames: u64,
}

impl LatencyWindow {
    pub fn from_milliseconds(sample_rate: u32, target_ms: u64, max_ms: u64) -> Self {
        let frames_per_ms = u64::from(sample_rate) / 1000;
        let window = LatencyWindow {
            target_frames: target_ms * frames_per_ms,
            max_frames: max_ms * frames_per_ms,
        };
        debug_assert!(window.max_frames < RING_FRAMES as u64 / 2);
        window
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReaderState {
    /// Waiting for `target_frames` of audio written after `since`.
    Buffering {
        since: Option<u64>,
    },
    Playing {
        position: u64,
    },
}

/// One reader's position in the link. Each effect instance owns one.
pub struct LinkReader {
    window: LatencyWindow,
    state: ReaderState,
}

impl LinkReader {
    pub fn new(window: LatencyWindow) -> Self {
        Self {
            window,
            state: ReaderState::Buffering { since: None },
        }
    }

    /// Forgets the position, e.g. when the stream is reset.
    pub fn reset(&mut self) {
        self.state = ReaderState::Buffering { since: None };
    }

    /// Adds linked audio into `buffer` (interleaved, in `format`). Returns the number of
    /// frames that received audio; the rest of the buffer is left as it was.
    pub fn mix_into(
        &mut self,
        link: &impl LinkMemory,
        buffer: &mut [f32],
        format: LinkFormat,
    ) -> usize {
        let layout = link.layout();
        let writer_format = LinkFormat::unpack(layout.header.writer_format.load(Ordering::Acquire));
        if writer_format != Some(format) {
            self.reset();
            return 0;
        }
        let written = layout.header.write_position.load(Ordering::Acquire);
        let Some(position) = self.playback_position(written) else {
            return 0;
        };

        let channels = format.channels();
        let wanted = (buffer.len() / channels) as u64;
        let frames = wanted.min(written - position);
        for frame in 0..frames {
            let slot = ((position + frame) % RING_FRAMES as u64) as usize * channels;
            let output = &mut buffer[frame as usize * channels..][..channels];
            for (channel, sample) in output.iter_mut().enumerate() {
                *sample += f32::from_bits(layout.sample(slot + channel).load(Ordering::Relaxed));
            }
        }

        self.state = if frames < wanted {
            ReaderState::Buffering {
                since: Some(written),
            }
        } else {
            ReaderState::Playing {
                position: position + frames,
            }
        };
        frames as usize
    }

    /// Where to read from now, or `None` while still buffering.
    fn playback_position(&mut self, written: u64) -> Option<u64> {
        let LatencyWindow {
            target_frames,
            max_frames,
        } = self.window;
        match self.state {
            ReaderState::Playing { position } if position > written => {
                // The writer went backwards, so this link was recreated.
                self.state = ReaderState::Buffering {
                    since: Some(written),
                };
                None
            }
            ReaderState::Playing { position } if written - position > max_frames => {
                Some(written - target_frames)
            }
            ReaderState::Playing { position } => Some(position),
            ReaderState::Buffering { since: None } => {
                self.state = ReaderState::Buffering {
                    since: Some(written),
                };
                None
            }
            ReaderState::Buffering { since: Some(since) } if written < since => {
                self.state = ReaderState::Buffering {
                    since: Some(written),
                };
                None
            }
            ReaderState::Buffering { since: Some(since) } if written - since >= target_frames => {
                Some(written - target_frames)
            }
            ReaderState::Buffering { .. } => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HeapLink, LinkWriter};

    const STEREO: LinkFormat = LinkFormat {
        sample_rate: 48_000,
        channels: 2,
    };
    const WINDOW: LatencyWindow = LatencyWindow {
        target_frames: 2,
        max_frames: 8,
    };

    fn frames(values: &[f32]) -> Vec<f32> {
        values.iter().flat_map(|value| [*value, *value]).collect()
    }

    fn read(reader: &mut LinkReader, link: &HeapLink, frame_count: usize) -> Vec<f32> {
        let mut buffer = vec![0.0; frame_count * 2];
        reader.mix_into(link, &mut buffer, STEREO);
        buffer
    }

    #[test]
    fn old_audio_written_before_the_reader_arrived_is_not_played() {
        let link = HeapLink::new();
        let writer = LinkWriter::start(&link, STEREO);
        writer.write(&link, &frames(&[9.0; 4]));

        let mut reader = LinkReader::new(WINDOW);
        assert_eq!(read(&mut reader, &link, 2), vec![0.0; 4]);
        writer.write(&link, &frames(&[1.0, 2.0]));
        assert_eq!(read(&mut reader, &link, 2), frames(&[1.0, 2.0]));
    }

    #[test]
    fn audio_is_added_on_top_of_the_microphone() {
        let link = HeapLink::new();
        let writer = LinkWriter::start(&link, STEREO);
        let mut reader = LinkReader::new(WINDOW);
        read(&mut reader, &link, 1);
        writer.write(&link, &frames(&[0.25, 0.25]));

        let mut microphone = frames(&[0.5, 0.5]);
        assert_eq!(reader.mix_into(&link, &mut microphone, STEREO), 2);
        assert_eq!(microphone, frames(&[0.75, 0.75]));
    }

    #[test]
    fn underrun_leaves_the_rest_untouched_and_rebuffers() {
        let link = HeapLink::new();
        let writer = LinkWriter::start(&link, STEREO);
        let mut reader = LinkReader::new(WINDOW);
        read(&mut reader, &link, 1);
        writer.write(&link, &frames(&[1.0, 1.0]));

        assert_eq!(read(&mut reader, &link, 3), frames(&[1.0, 1.0, 0.0]));
        writer.write(&link, &frames(&[2.0]));
        assert_eq!(
            read(&mut reader, &link, 1),
            frames(&[0.0]),
            "needs the target again"
        );
        writer.write(&link, &frames(&[3.0]));
        assert_eq!(read(&mut reader, &link, 2), frames(&[2.0, 3.0]));
    }

    #[test]
    fn excess_lag_skips_to_the_target() {
        let link = HeapLink::new();
        let writer = LinkWriter::start(&link, STEREO);
        let mut reader = LinkReader::new(WINDOW);
        read(&mut reader, &link, 1);
        writer.write(&link, &frames(&[0.0, 0.0]));
        read(&mut reader, &link, 1);

        let backlog: Vec<f32> = (1..=12).map(|value| value as f32).collect();
        writer.write(&link, &frames(&backlog));
        assert_eq!(read(&mut reader, &link, 2), frames(&[11.0, 12.0]));
    }

    #[test]
    fn mismatched_format_is_not_mixed() {
        let link = HeapLink::new();
        let mono = LinkFormat {
            sample_rate: 48_000,
            channels: 1,
        };
        let writer = LinkWriter::start(&link, mono);
        let mut reader = LinkReader::new(WINDOW);
        read(&mut reader, &link, 1);
        writer.write(&link, &[1.0; 8]);
        assert_eq!(read(&mut reader, &link, 2), vec![0.0; 4]);
    }

    #[test]
    fn recreated_link_rebuffers_instead_of_reading_stale_positions() {
        let old_link = HeapLink::new();
        let writer = LinkWriter::start(&old_link, STEREO);
        let mut reader = LinkReader::new(WINDOW);
        read(&mut reader, &old_link, 1);
        writer.write(&old_link, &frames(&[1.0; 6]));
        read(&mut reader, &old_link, 2);

        let new_link = HeapLink::new();
        let writer = LinkWriter::start(&new_link, STEREO);
        writer.write(&new_link, &frames(&[7.0]));
        assert_eq!(read(&mut reader, &new_link, 1), frames(&[0.0]));
        writer.write(&new_link, &frames(&[8.0, 9.0]));
        assert_eq!(read(&mut reader, &new_link, 2), frames(&[8.0, 9.0]));
    }

    #[test]
    fn reset_waits_for_fresh_audio_again() {
        let link = HeapLink::new();
        let writer = LinkWriter::start(&link, STEREO);
        let mut reader = LinkReader::new(WINDOW);
        read(&mut reader, &link, 1);
        writer.write(&link, &frames(&[1.0, 2.0, 3.0, 4.0]));
        read(&mut reader, &link, 1);

        reader.reset();
        assert_eq!(read(&mut reader, &link, 2), vec![0.0; 4]);
        writer.write(&link, &frames(&[5.0, 6.0]));
        assert_eq!(read(&mut reader, &link, 2), frames(&[5.0, 6.0]));
    }

    #[test]
    fn latency_window_converts_milliseconds_to_frames() {
        assert_eq!(
            LatencyWindow::from_milliseconds(48_000, 20, 80),
            LatencyWindow {
                target_frames: 960,
                max_frames: 3840,
            }
        );
    }

    #[test]
    fn audio_survives_wrapping_around_the_ring() {
        let link = HeapLink::new();
        let writer = LinkWriter::start(&link, STEREO);
        let mut reader = LinkReader::new(LatencyWindow {
            target_frames: 1000,
            max_frames: 4000,
        });
        let chunk = frames(&[0.5; 1000]);
        let mut buffer = vec![0.0; 2000];
        for _ in 0..(RING_FRAMES / 1000 + 5) {
            writer.write(&link, &chunk);
            buffer.fill(0.0);
            reader.mix_into(&link, &mut buffer, STEREO);
        }
        assert!(buffer.iter().all(|sample| *sample == 0.5));
    }
}
