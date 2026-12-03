//! The source visualizer: a live picture of the source's sound, so you can see at a glance
//! that it is being captured whether or not it is on air.
//!
//! Glowing bars radiate from the centre, mirrored on both sides. Each bar is a pitch: deep
//! sounds in the middle, higher pitches further out. Its height is how loud that pitch is
//! right now, measured from the sound by [`crate::audio::spectrum`].

use eframe::egui::{self, Color32, Rect, Sense};

use crate::audio::scope::ScopeSnapshot;
use crate::audio::spectrum::{self, HIGHEST_HZ, LOWEST_HZ};
use crate::theme::{IDLE_GRADIENT, ON_AIR_GRADIENT, Palette, gradient_color};
use crate::widgets::LIVE_ROW_HEIGHT;

/// Bars either side of the centre bar, counting it once: one per pitch band.
const BARS_PER_SIDE: usize = 16;
/// How fast a bar sinks once its pitch goes quiet, in bar heights per second. Bars rise at
/// once, so a drum hit shows on the frame it lands.
const FALL_PER_SECOND: f32 = 1.4;
/// Sound quieter than this counts as silence.
const SILENCE_THRESHOLD: f32 = 1e-4;
/// How long the source must stay silent before the strip says so, so pauses between
/// words don't flash the label.
const SILENCE_GRACE_SECONDS: f64 = 1.5;

/// What the visualizer remembers between frames.
#[derive(Default)]
pub struct SourceVisualizer {
    /// The shown loudness of each pitch band, 0..1, lowest pitch (the centre bar) first.
    levels: Vec<f32>,
    last_frame_time: Option<f64>,
    last_sound_time: Option<f64>,
}

/// How the strip should look this frame.
pub struct VisualizerLook<'a> {
    pub on_air: bool,
    /// Why there is nothing to show while the engine isn't running.
    pub idle_message: Option<&'a str>,
}

impl SourceVisualizer {
    pub fn show(&mut self, ui: &mut egui::Ui, sound: &ScopeSnapshot, look: &VisualizerLook) {
        let now = ui.input(|input| input.time);
        self.follow(sound, now);

        let palette = Palette::of(ui);
        let size = egui::vec2(ui.available_width(), LIVE_ROW_HEIGHT);
        let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 10.0, palette.inset);

        let gradient: &[(f32, Color32)] = if look.on_air {
            &ON_AIR_GRADIENT
        } else {
            &IDLE_GRADIENT
        };
        let dim = if look.idle_message.is_none() {
            1.0
        } else {
            0.25
        };
        paint_bars(&painter, rect, &self.levels, |along| {
            gradient_color(gradient, along).gamma_multiply(dim)
        });

        let message = look
            .idle_message
            .or(self.is_silent(now).then_some("The source is silent"));
        if let Some(message) = message {
            paint_message(&painter, rect, message, palette);
        }
        response.on_hover_text(format!(
            "Source sound. Each bar is a pitch: deep sounds ({LOWEST_HZ:.0} Hz) in the \
             middle, higher pitches further out (up to {:.0} kHz). Taller is louder.",
            HIGHEST_HZ / 1000.0
        ));
    }

    fn is_silent(&self, now: f64) -> bool {
        self.last_sound_time
            .is_none_or(|heard| now - heard > SILENCE_GRACE_SECONDS)
    }

    fn follow(&mut self, sound: &ScopeSnapshot, now: f64) {
        let elapsed = self
            .last_frame_time
            .map_or(0.0, |last| (now - last).clamp(0.0, 0.25) as f32);
        self.last_frame_time = Some(now);
        if sound
            .samples
            .iter()
            .any(|sample| sample.abs() > SILENCE_THRESHOLD)
        {
            self.last_sound_time = Some(now);
        }
        let measured = spectrum::band_levels(&sound.samples, sound.sample_rate, BARS_PER_SIDE);
        self.levels.resize(measured.len(), 0.0);
        for (shown, measured) in self.levels.iter_mut().zip(measured) {
            *shown = next_level(*shown, measured, elapsed);
        }
    }
}

/// Where a shown level goes next: straight up to a louder `measured`, or down toward a
/// quieter one at [`FALL_PER_SECOND`].
fn next_level(shown: f32, measured: f32, elapsed: f32) -> f32 {
    measured.max(shown - FALL_PER_SECOND * elapsed)
}

/// Rounded glowing bars mirrored about the centre, `levels[0]` in the middle. Outer bars
/// fade a little and take the far end of the gradient.
fn paint_bars(
    painter: &egui::Painter,
    rect: Rect,
    levels: &[f32],
    color_at: impl Fn(f32) -> Color32,
) {
    let slot_width = rect.width() / (2 * levels.len().max(1) - 1) as f32;
    let bar_width = (slot_width * 0.5).clamp(2.0, 7.0);
    let tallest_half = rect.height() / 2.0 - 8.0;
    let outermost = (levels.len().max(2) - 1) as f32;

    for (distance, level) in levels.iter().enumerate() {
        let half_height = (level * tallest_half).max(bar_width / 2.0);
        let fade = 1.0 - 0.45 * distance as f32 / outermost;
        let color = color_at(distance as f32 / outermost).gamma_multiply(fade);
        let offset = distance as f32 * slot_width;
        let sides: &[f32] = if distance == 0 {
            &[0.0]
        } else {
            &[-offset, offset]
        };
        for side_offset in sides {
            let center = egui::pos2(rect.center().x + side_offset, rect.center().y);
            let bar = Rect::from_center_size(center, egui::vec2(bar_width, 2.0 * half_height));
            let glow = bar.expand(1.0 + 3.0 * level);
            painter.rect_filled(glow, glow.width() / 2.0, color.gamma_multiply(0.2));
            painter.rect_filled(bar, bar_width / 2.0, color);
        }
    }
}

fn paint_message(painter: &egui::Painter, rect: Rect, message: &str, palette: &Palette) {
    let galley = painter.layout_no_wrap(
        message.to_owned(),
        egui::FontId::proportional(12.5),
        palette.weak_text,
    );
    let label_rect = Rect::from_center_size(rect.center(), galley.size() + egui::vec2(20.0, 8.0));
    painter.rect_filled(label_rect, label_rect.height() / 2.0, palette.inset);
    painter.galley(
        label_rect.min + egui::vec2(10.0, 4.0),
        galley,
        palette.weak_text,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_rise_at_once_and_sink_gradually() {
        assert_eq!(next_level(0.1, 0.9, 0.03), 0.9);
        let fallen = next_level(0.9, 0.0, 0.1);
        assert!((fallen - (0.9 - FALL_PER_SECOND * 0.1)).abs() < 1e-6);
        assert_eq!(
            next_level(0.9, 0.5, 1.0),
            0.5,
            "never below what is measured"
        );
    }

    #[test]
    fn silence_is_reported_only_after_the_grace_period() {
        let mut visualizer = SourceVisualizer::default();
        let loud = ScopeSnapshot {
            samples: vec![0.5; 64],
            sample_rate: 48_000,
        };
        let quiet = ScopeSnapshot {
            samples: vec![0.0; 64],
            sample_rate: 48_000,
        };
        assert!(visualizer.is_silent(0.0), "nothing heard yet");
        visualizer.follow(&loud, 1.0);
        visualizer.follow(&quiet, 2.0);
        assert!(!visualizer.is_silent(2.0), "a pause between words");
        let later = 1.0 + SILENCE_GRACE_SECONDS + 0.1;
        visualizer.follow(&quiet, later);
        assert!(visualizer.is_silent(later));
        assert_eq!(visualizer.levels.len(), BARS_PER_SIDE);
    }
}
