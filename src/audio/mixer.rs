//! Level metering maths.

pub fn peak_level(samples: &[f32]) -> f32 {
    samples
        .iter()
        .fold(0.0_f32, |peak, sample| peak.max(sample.abs()))
}

pub fn gain_to_decibels(gain: f32) -> f32 {
    20.0 * gain.max(1e-6).log10()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peak_level_uses_absolute_value() {
        assert_eq!(peak_level(&[0.1, -0.7, 0.3]), 0.7);
        assert_eq!(peak_level(&[]), 0.0);
    }

    #[test]
    fn gain_to_decibels_matches_known_values() {
        assert!(gain_to_decibels(1.0).abs() < 1e-6);
        assert!((gain_to_decibels(0.5) + 6.0206).abs() < 1e-3);
        assert!(gain_to_decibels(0.0) <= -119.0);
    }
}
