//! How loud each pitch is in a window of sound: the visualizer's spectrum analyser.
//!
//! The window is shaped with a Hann taper (so its cut-off ends don't smear energy across
//! every pitch), run through a fast Fourier transform, and the result grouped into bands
//! spaced evenly in octaves, the way the ear hears pitch: a bass note and a whistle an
//! octave apart are as far apart as two midrange notes an octave apart.

use std::f64::consts::PI;

use super::gain_to_decibels;

/// The lowest pitch shown: below the fundamental of a deep voice or a bass guitar's E.
pub const LOWEST_HZ: f32 = 40.0;
/// The highest pitch shown: cymbal shimmer and the "s" in speech, short of where most
/// adults stop hearing.
pub const HIGHEST_HZ: f32 = 16_000.0;
/// The display range. Quieter than the floor shows as nothing; the ceiling fills the
/// strip. Real sound rarely puts more than -6 dB into one pitch, so a range up to 0 dB
/// would leave the top of the strip unused.
const FLOOR_DB: f32 = -66.0;
const CEILING_DB: f32 = -6.0;
/// Natural sound has much less energy in high pitches than low ones, so a flat analyser
/// makes the right half look empty. Like most music analysers, lift each octave above
/// [`TILT_PIVOT_HZ`] by this much (and lower each octave below it).
const TILT_DB_PER_OCTAVE: f32 = 3.0;
const TILT_PIVOT_HZ: f32 = 1_000.0;
/// Each band's power is averaged with its neighbours' over about this width, as studio
/// analysers do ("1/6-octave smoothing"). It turns the comb of a voice's harmonics into
/// the shape of its vowel, and costs a lone pure tone only about 4 dB.
const SMOOTHING_OCTAVES: f32 = 1.0 / 6.0;

/// The loudness of `band_count` pitch bands, lowest first, each 0..1 on a decibel scale
/// from [`FLOOR_DB`] to [`CEILING_DB`]. Uses the newest power-of-two run of `samples`.
pub fn band_levels(samples: &[f32], sample_rate: u32, band_count: usize) -> Vec<f32> {
    let window_length = power_of_two_at_most(samples.len());
    if window_length < 2 || sample_rate == 0 {
        return vec![0.0; band_count];
    }
    let newest = &samples[samples.len() - window_length..];
    let magnitudes = tone_amplitudes(newest);
    let bin_hz = sample_rate as f32 / window_length as f32;
    let highest_hz = HIGHEST_HZ.min(sample_rate as f32 / 2.0);
    let ranges: Vec<FrequencyRange> = (0..band_count)
        .map(|band| band_range_hz(band, band_count, highest_hz))
        .collect();
    let powers: Vec<f32> = ranges
        .iter()
        .map(|range| band_amplitude(&magnitudes, bin_hz, *range).powi(2))
        .collect();
    let octaves_per_band = (highest_hz / LOWEST_HZ).log2() / band_count.max(1) as f32;
    smoothed(&powers, SMOOTHING_OCTAVES / octaves_per_band)
        .iter()
        .zip(&ranges)
        .map(|(power, range)| level_fraction(power.sqrt(), range.centre()))
        .collect()
}

/// A Gaussian blur of `values` whose full width at half height is `width` entries.
fn smoothed(values: &[f32], width: f32) -> Vec<f32> {
    let sigma = width / 2.355;
    if sigma < 0.1 {
        return values.to_vec();
    }
    let reach = (3.0 * sigma).ceil() as isize;
    (0..values.len() as isize)
        .map(|centre| {
            let (mut total, mut weights) = (0.0, 0.0);
            for offset in -reach..=reach {
                let Some(value) = values.get((centre + offset) as usize) else {
                    continue;
                };
                let weight = (-0.5 * (offset as f32 / sigma).powi(2)).exp();
                total += weight * value;
                weights += weight;
            }
            total / weights
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct FrequencyRange {
    low_hz: f32,
    high_hz: f32,
}

impl FrequencyRange {
    /// The geometric middle: halfway in octaves.
    fn centre(self) -> f32 {
        (self.low_hz * self.high_hz).sqrt()
    }
}

fn band_range_hz(band: usize, band_count: usize, highest_hz: f32) -> FrequencyRange {
    let octaves = (highest_hz / LOWEST_HZ).log2();
    let edge = |index: usize| LOWEST_HZ * 2_f32.powf(octaves * index as f32 / band_count as f32);
    FrequencyRange {
        low_hz: edge(band),
        high_hz: edge(band + 1),
    }
}

/// The strongest tone in the range. A low band can be narrower than one FFT bin, so the
/// spectrum is also read (interpolated) at the band's centre.
fn band_amplitude(magnitudes: &[f32], bin_hz: f32, range: FrequencyRange) -> f32 {
    let first_bin = (range.low_hz / bin_hz).ceil() as usize;
    let last_bin = ((range.high_hz / bin_hz).ceil() as usize).min(magnitudes.len());
    let strongest_inside = magnitudes
        .get(first_bin..last_bin)
        .unwrap_or_default()
        .iter()
        .copied()
        .fold(0.0_f32, f32::max);
    strongest_inside.max(interpolated(magnitudes, range.centre() / bin_hz))
}

fn interpolated(values: &[f32], position: f32) -> f32 {
    let below = position.floor() as usize;
    let (Some(&low), Some(&high)) = (values.get(below), values.get(below + 1)) else {
        return 0.0;
    };
    let along = position - below as f32;
    low + (high - low) * along
}

fn level_fraction(amplitude: f32, centre_hz: f32) -> f32 {
    if amplitude <= 0.0 {
        return 0.0;
    }
    let tilt = TILT_DB_PER_OCTAVE * (centre_hz / TILT_PIVOT_HZ).log2();
    let decibels = gain_to_decibels(amplitude) + tilt;
    ((decibels - FLOOR_DB) / (CEILING_DB - FLOOR_DB)).clamp(0.0, 1.0)
}

/// For each frequency bin up to half the sample rate, the amplitude of the tone there,
/// scaled so a full-scale sine reads 1.
fn tone_amplitudes(samples: &[f32]) -> Vec<f32> {
    let length = samples.len();
    let taper: Vec<f32> = (0..length).map(|index| hann(index, length)).collect();
    let taper_sum: f32 = taper.iter().sum();
    let mut real: Vec<f32> = samples
        .iter()
        .zip(&taper)
        .map(|(sample, weight)| sample * weight)
        .collect();
    let mut imaginary = vec![0.0; length];
    fft_in_place(&mut real, &mut imaginary);
    real.iter()
        .zip(&imaginary)
        .take(length / 2)
        .map(|(re, im)| 2.0 * re.hypot(*im) / taper_sum)
        .collect()
}

fn hann(index: usize, length: usize) -> f32 {
    let phase = 2.0 * PI * index as f64 / length as f64;
    (0.5 - 0.5 * phase.cos()) as f32
}

fn power_of_two_at_most(length: usize) -> usize {
    if length == 0 { 0 } else { 1 << length.ilog2() }
}

/// An iterative radix-2 Cooley-Tukey FFT. Both slices must have the same power-of-two
/// length.
fn fft_in_place(real: &mut [f32], imaginary: &mut [f32]) {
    let length = real.len();
    debug_assert!(length.is_power_of_two() && imaginary.len() == length);
    reorder_by_reversed_bits(real, imaginary);
    let mut span = 2;
    while span <= length {
        let half = span / 2;
        let step = -2.0 * PI / span as f64;
        for start in (0..length).step_by(span) {
            for offset in 0..half {
                let (sin, cos) = (step * offset as f64).sin_cos();
                let (sin, cos) = (sin as f32, cos as f32);
                let even = start + offset;
                let odd = even + half;
                let twisted_real = real[odd] * cos - imaginary[odd] * sin;
                let twisted_imaginary = real[odd] * sin + imaginary[odd] * cos;
                real[odd] = real[even] - twisted_real;
                imaginary[odd] = imaginary[even] - twisted_imaginary;
                real[even] += twisted_real;
                imaginary[even] += twisted_imaginary;
            }
        }
        span *= 2;
    }
}

fn reorder_by_reversed_bits(real: &mut [f32], imaginary: &mut [f32]) {
    let length = real.len();
    let mut reversed = 0;
    for index in 1..length {
        let mut bit = length >> 1;
        while reversed & bit != 0 {
            reversed ^= bit;
            bit >>= 1;
        }
        reversed |= bit;
        if index < reversed {
            real.swap(index, reversed);
            imaginary.swap(index, reversed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_RATE: u32 = 48_000;
    const BANDS: usize = 32;

    fn sine(frequency_hz: f32, amplitude: f32) -> Vec<f32> {
        (0..4096)
            .map(|index| {
                let seconds = index as f32 / SAMPLE_RATE as f32;
                amplitude * (2.0 * std::f32::consts::PI * frequency_hz * seconds).sin()
            })
            .collect()
    }

    fn band_of(frequency_hz: f32) -> usize {
        (0..BANDS)
            .find(|band| band_range_hz(*band, BANDS, HIGHEST_HZ).high_hz > frequency_hz)
            .unwrap()
    }

    fn loudest_band(levels: &[f32]) -> usize {
        (0..levels.len())
            .max_by(|a, b| levels[*a].total_cmp(&levels[*b]))
            .unwrap()
    }

    #[test]
    fn fft_of_an_impulse_is_flat() {
        let mut real = [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        let mut imaginary = [0.0; 8];
        fft_in_place(&mut real, &mut imaginary);
        assert!(real.iter().all(|value| (value - 1.0).abs() < 1e-6));
        assert!(imaginary.iter().all(|value| value.abs() < 1e-6));
    }

    #[test]
    fn fft_finds_a_cosine_in_its_bin() {
        let length = 16;
        let mut real: Vec<f32> = (0..length)
            .map(|index| (2.0 * std::f32::consts::PI * 3.0 * index as f32 / length as f32).cos())
            .collect();
        let mut imaginary = vec![0.0; length];
        fft_in_place(&mut real, &mut imaginary);
        for bin in 0..length {
            let magnitude = real[bin].hypot(imaginary[bin]);
            let expected = if bin == 3 || bin == length - 3 {
                8.0
            } else {
                0.0
            };
            assert!(
                (magnitude - expected).abs() < 1e-4,
                "bin {bin}: {magnitude}"
            );
        }
    }

    #[test]
    fn a_full_scale_tone_at_the_pivot_fills_its_band() {
        let levels = band_levels(&sine(TILT_PIVOT_HZ, 1.0), SAMPLE_RATE, BANDS);
        let band = loudest_band(&levels);
        assert_eq!(band, band_of(TILT_PIVOT_HZ));
        assert!(levels[band] > 0.95, "{}", levels[band]);
    }

    #[test]
    fn a_tone_leaves_distant_pitches_quiet() {
        let levels = band_levels(&sine(1_000.0, 1.0), SAMPLE_RATE, BANDS);
        assert!(levels[0] < 0.2, "lowest band {}", levels[0]);
        assert!(
            levels[BANDS - 1] < 0.2,
            "highest band {}",
            levels[BANDS - 1]
        );
    }

    #[test]
    fn higher_pitches_land_further_right() {
        let low = loudest_band(&band_levels(&sine(110.0, 0.5), SAMPLE_RATE, BANDS));
        let middle = loudest_band(&band_levels(&sine(880.0, 0.5), SAMPLE_RATE, BANDS));
        let high = loudest_band(&band_levels(&sine(7_040.0, 0.5), SAMPLE_RATE, BANDS));
        assert!(low < middle && middle < high, "{low} {middle} {high}");
        assert_eq!(low, band_of(110.0));
        assert_eq!(high, band_of(7_040.0));
    }

    #[test]
    fn quieter_tones_reach_less_far() {
        let quiet_amplitude = 10_f32.powf(-24.0 / 20.0);
        let levels = band_levels(&sine(TILT_PIVOT_HZ, quiet_amplitude), SAMPLE_RATE, BANDS);
        let expected = (-24.0 - FLOOR_DB) / (CEILING_DB - FLOOR_DB);
        let shown = levels[band_of(TILT_PIVOT_HZ)];
        assert!((shown - expected).abs() < 0.05, "{shown} vs {expected}");
    }

    #[test]
    fn silence_shows_nothing() {
        let levels = band_levels(&[0.0; 4096], SAMPLE_RATE, BANDS);
        assert!(levels.iter().all(|level| *level == 0.0));
    }

    #[test]
    fn too_little_sound_shows_nothing() {
        assert_eq!(band_levels(&[0.5], SAMPLE_RATE, 3), [0.0; 3]);
        assert_eq!(band_levels(&[0.5; 8], 0, 3), [0.0; 3]);
    }

    #[test]
    fn bands_cover_the_range_without_gaps() {
        let first = band_range_hz(0, BANDS, HIGHEST_HZ);
        let last = band_range_hz(BANDS - 1, BANDS, HIGHEST_HZ);
        assert!((first.low_hz - LOWEST_HZ).abs() < 1e-3);
        assert!((last.high_hz - HIGHEST_HZ).abs() < 1.0);
        for band in 1..BANDS {
            let previous = band_range_hz(band - 1, BANDS, HIGHEST_HZ);
            let current = band_range_hz(band, BANDS, HIGHEST_HZ);
            assert!((previous.high_hz - current.low_hz).abs() < 1e-3);
        }
    }

    #[test]
    fn low_sample_rates_stop_at_half_the_rate() {
        let levels = band_levels(&sine(1_000.0, 1.0), 8_000, BANDS);
        assert_eq!(levels.len(), BANDS);
    }

    #[test]
    fn smoothing_spreads_a_spike_evenly_and_keeps_flat_runs_flat() {
        let spread = smoothed(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0], 2.0);
        assert!(spread[3] < 1.0 && spread[3] > spread[2]);
        assert!((spread[2] - spread[4]).abs() < 1e-6);
        let flat = smoothed(&[0.5; 9], 3.0);
        assert!(flat.iter().all(|value| (value - 0.5).abs() < 1e-6));
        assert_eq!(smoothed(&[0.2, 0.9], 0.0), [0.2, 0.9]);
    }

    #[test]
    fn a_smoothed_tone_still_peaks_where_it_is() {
        let levels = band_levels(&sine(TILT_PIVOT_HZ, 0.5), SAMPLE_RATE, 96);
        let band = loudest_band(&levels);
        let range = band_range_hz(band, 96, HIGHEST_HZ);
        assert!(range.low_hz <= TILT_PIVOT_HZ * 1.03 && range.high_hz >= TILT_PIVOT_HZ / 1.03);
    }

    #[test]
    fn uses_the_newest_power_of_two_samples() {
        assert_eq!(power_of_two_at_most(4096), 4096);
        assert_eq!(power_of_two_at_most(5000), 4096);
        assert_eq!(power_of_two_at_most(1), 1);
        assert_eq!(power_of_two_at_most(0), 0);
    }
}
