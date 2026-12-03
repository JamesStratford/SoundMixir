//! The most recent stretch of the source's sound, for the GUI's visualizer.
//!
//! The capture thread mixes each block down to mono and keeps the newest
//! [`WINDOW_SAMPLES`] of it. The GUI reads that window to draw the sound wave itself and,
//! through [`super::spectrum`], how loud each pitch is.

use std::collections::VecDeque;
use std::sync::Mutex;

use mic_link::LinkFormat;

/// Samples the GUI sees: about 85 ms at 48 kHz. Long enough to tell low notes apart in
/// the spectrum, short enough that it follows speech syllable by syllable.
pub const WINDOW_SAMPLES: usize = 4096;

/// The newest window of sound, oldest sample first.
#[derive(Debug, Clone, PartialEq)]
pub struct ScopeSnapshot {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
}

/// Shared between the capture thread, which records into it, and the GUI.
#[derive(Debug, Default)]
pub struct Scope {
    recent: Mutex<RecentSound>,
}

#[derive(Debug, Default)]
struct RecentSound {
    samples: VecDeque<f32>,
    sample_rate: u32,
}

impl Scope {
    /// A copy of the window, padded at the front with silence so it always holds
    /// [`WINDOW_SAMPLES`] with the newest sample last.
    pub fn snapshot(&self) -> ScopeSnapshot {
        let recent = self.recent.lock().unwrap();
        let padding = WINDOW_SAMPLES.saturating_sub(recent.samples.len());
        ScopeSnapshot {
            samples: std::iter::repeat_n(0.0, padding)
                .chain(recent.samples.iter().copied())
                .collect(),
            sample_rate: recent.sample_rate,
        }
    }

    /// Adds a block of interleaved samples, averaging the channels of each frame.
    pub fn record(&self, interleaved: &[f32], format: LinkFormat) {
        let channels = format.channels().max(1);
        let mut recent = self.recent.lock().unwrap();
        recent.sample_rate = format.sample_rate;
        for frame in interleaved.chunks_exact(channels) {
            if recent.samples.len() == WINDOW_SAMPLES {
                recent.samples.pop_front();
            }
            recent
                .samples
                .push_back(frame.iter().sum::<f32>() / channels as f32);
        }
    }

    pub fn clear(&self) {
        self.recent.lock().unwrap().samples.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn format(channels: u16) -> LinkFormat {
        LinkFormat {
            sample_rate: 48_000,
            channels,
        }
    }

    #[test]
    fn snapshot_is_full_length_with_newest_last() {
        let scope = Scope::default();
        scope.record(&[0.1, 0.5], format(1));
        let snapshot = scope.snapshot();
        assert_eq!(snapshot.samples.len(), WINDOW_SAMPLES);
        assert_eq!(snapshot.samples[WINDOW_SAMPLES - 2..], [0.1, 0.5]);
        assert!(
            snapshot.samples[..WINDOW_SAMPLES - 2]
                .iter()
                .all(|sample| *sample == 0.0)
        );
        assert_eq!(snapshot.sample_rate, 48_000);
    }

    #[test]
    fn channels_are_mixed_down_to_one() {
        let scope = Scope::default();
        scope.record(&[0.2, 0.6, -0.4, 0.0], format(2));
        let snapshot = scope.snapshot();
        assert_eq!(snapshot.samples[WINDOW_SAMPLES - 2..], [0.4, -0.2]);
    }

    #[test]
    fn window_keeps_only_the_newest_samples() {
        let scope = Scope::default();
        let samples: Vec<f32> = (0..WINDOW_SAMPLES + 10).map(|index| index as f32).collect();
        scope.record(&samples, format(1));
        let snapshot = scope.snapshot();
        assert_eq!(snapshot.samples.len(), WINDOW_SAMPLES);
        assert_eq!(snapshot.samples[0], 10.0);
    }

    #[test]
    fn clear_forgets_the_sound() {
        let scope = Scope::default();
        scope.record(&[0.5, 0.5], format(1));
        scope.clear();
        assert!(scope.snapshot().samples.iter().all(|sample| *sample == 0.0));
    }
}
