//! Allocation-free sample maths shared by the app and the effect.

/// Samples above this magnitude are bent smoothly towards 1.0 instead of hard clipping.
const SOFT_CLIP_KNEE: f32 = 0.9;

/// Gain at the start and end of one buffer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GainRamp {
    pub start: f32,
    pub end: f32,
}

/// Scales `samples` in place, ramping linearly from `ramp.start` to `ramp.end` so gain
/// changes never click.
pub fn apply_gain_ramp(samples: &mut [f32], channels: usize, ramp: GainRamp) {
    let frames = samples.len() / channels;
    if frames == 0 {
        return;
    }
    if ramp.start == ramp.end {
        samples.iter_mut().for_each(|sample| *sample *= ramp.end);
        return;
    }
    let step = (ramp.end - ramp.start) / frames as f32;
    for (frame_index, frame) in samples.chunks_exact_mut(channels).enumerate() {
        let gain = ramp.start + step * (frame_index + 1) as f32;
        frame.iter_mut().for_each(|sample| *sample *= gain);
    }
}

/// Keeps peaks inside [-1, 1] without the harsh distortion of hard clipping.
/// Samples below the knee pass through untouched, so normal-level audio is bit-exact.
pub fn soft_clip(samples: &mut [f32]) {
    for sample in samples {
        let magnitude = sample.abs();
        if magnitude <= SOFT_CLIP_KNEE {
            continue;
        }
        let headroom = 1.0 - SOFT_CLIP_KNEE;
        let excess = (magnitude - SOFT_CLIP_KNEE) / headroom;
        let compressed = SOFT_CLIP_KNEE + headroom * excess.tanh();
        *sample = compressed.copysign(*sample);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_gain_scales_every_sample() {
        let mut samples = vec![1.0, -0.5, 0.25, 0.0];
        apply_gain_ramp(
            &mut samples,
            2,
            GainRamp {
                start: 0.5,
                end: 0.5,
            },
        );
        assert_eq!(samples, vec![0.5, -0.25, 0.125, 0.0]);
    }

    #[test]
    fn ramp_rises_monotonically_and_ends_at_target() {
        let mut samples = vec![1.0; 8];
        apply_gain_ramp(
            &mut samples,
            2,
            GainRamp {
                start: 0.0,
                end: 1.0,
            },
        );
        assert!(samples[0] > 0.0 && samples[0] < 1.0);
        assert_eq!(samples[6..], [1.0, 1.0]);
        assert!(samples.windows(2).all(|pair| pair[0] <= pair[1]));
    }

    #[test]
    fn falling_ramp_ends_silent() {
        let mut samples = vec![1.0; 4];
        apply_gain_ramp(
            &mut samples,
            1,
            GainRamp {
                start: 1.0,
                end: 0.0,
            },
        );
        assert_eq!(samples, vec![0.75, 0.5, 0.25, 0.0]);
    }

    #[test]
    fn ramp_over_less_than_a_frame_changes_nothing() {
        let mut samples = vec![1.0];
        apply_gain_ramp(
            &mut samples,
            2,
            GainRamp {
                start: 0.0,
                end: 1.0,
            },
        );
        assert_eq!(samples, vec![1.0]);
    }

    #[test]
    fn soft_clip_leaves_quiet_samples_untouched() {
        let mut samples = vec![0.0, 0.25, -0.5, 0.9, -0.9];
        let original = samples.clone();
        soft_clip(&mut samples);
        assert_eq!(samples, original);
    }

    #[test]
    fn soft_clip_keeps_loud_samples_below_full_scale() {
        let mut samples = vec![1.5, -3.0, 0.95, 100.0];
        soft_clip(&mut samples);
        assert!(samples.iter().all(|sample| sample.abs() <= 1.0));
        assert!(samples[1] < 0.0);
        assert!(samples[2] > 0.9 && samples[2] < 0.95);
    }
}
