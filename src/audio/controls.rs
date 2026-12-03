//! Lock-free state shared between the GUI, the hotkey handler and the audio threads.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// An `f32` stored in an `AtomicU32`, since std has no atomic float.
#[derive(Debug, Default)]
pub struct AtomicF32(AtomicU32);

impl AtomicF32 {
    pub fn new(value: f32) -> Self {
        Self(AtomicU32::new(value.to_bits()))
    }

    pub fn load(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }

    pub fn store(&self, value: f32) {
        self.0.store(value.to_bits(), Ordering::Relaxed);
    }

    /// Raises the stored value to `value` if it is higher. Used for peak meters, where
    /// the audio thread reports peaks and the GUI takes them.
    pub fn raise_to(&self, value: f32) {
        let _ = self
            .0
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |bits| {
                (value > f32::from_bits(bits)).then(|| value.to_bits())
            });
    }

    pub fn take(&self) -> f32 {
        f32::from_bits(self.0.swap(0.0_f32.to_bits(), Ordering::Relaxed))
    }
}

/// What the user can change while audio is running, without restarting the engine.
#[derive(Debug)]
pub struct LiveControls {
    /// Whether the captured source is sent to the output. Hotkeys flip this.
    pub source_on_air: AtomicBool,
    /// Whether the user's own voice goes through. Off mutes the real microphone.
    pub microphone_on_air: AtomicBool,
    pub source_gain: AtomicF32,
}

impl LiveControls {
    pub fn new(source_gain: f32) -> Self {
        Self {
            source_on_air: AtomicBool::new(false),
            microphone_on_air: AtomicBool::new(true),
            source_gain: AtomicF32::new(source_gain),
        }
    }

    pub fn is_source_on_air(&self) -> bool {
        self.source_on_air.load(Ordering::Relaxed)
    }

    pub fn set_source_on_air(&self, on_air: bool) {
        self.source_on_air.store(on_air, Ordering::Relaxed);
    }

    pub fn toggle_source_on_air(&self) {
        self.source_on_air.fetch_xor(true, Ordering::Relaxed);
    }

    pub fn is_microphone_on_air(&self) -> bool {
        self.microphone_on_air.load(Ordering::Relaxed)
    }

    pub fn set_microphone_on_air(&self, on_air: bool) {
        self.microphone_on_air.store(on_air, Ordering::Relaxed);
    }

    pub fn toggle_microphone_on_air(&self) {
        self.microphone_on_air.fetch_xor(true, Ordering::Relaxed);
    }
}

/// Peak levels since the GUI last looked, written by the capture thread.
#[derive(Debug, Default)]
pub struct LevelMeters {
    /// The source as captured, before volume and on-air switching.
    pub source: AtomicF32,
    /// What is being sent into the microphone.
    pub output: AtomicF32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raise_to_only_increases() {
        let peak = AtomicF32::new(0.5);
        peak.raise_to(0.2);
        assert_eq!(peak.load(), 0.5);
        peak.raise_to(0.8);
        assert_eq!(peak.load(), 0.8);
    }

    #[test]
    fn concurrent_peaks_keep_the_highest() {
        let peak = AtomicF32::default();
        std::thread::scope(|scope| {
            for thread_index in 0..4 {
                let peak = &peak;
                scope.spawn(move || {
                    for step in 0..1000 {
                        peak.raise_to((thread_index * 1000 + step) as f32);
                    }
                });
            }
        });
        assert_eq!(peak.load(), 3999.0);
    }

    #[test]
    fn take_resets_to_zero() {
        let peak = AtomicF32::new(0.7);
        assert_eq!(peak.take(), 0.7);
        assert_eq!(peak.load(), 0.0);
    }

    #[test]
    fn source_starts_off_air_and_microphone_on() {
        let controls = LiveControls::new(0.5);
        assert!(!controls.is_source_on_air());
        assert!(controls.is_microphone_on_air());
        assert_eq!(controls.source_gain.load(), 0.5);
    }

    #[test]
    fn toggles_flip_state_each_time() {
        let controls = LiveControls::new(1.0);
        controls.toggle_source_on_air();
        assert!(controls.is_source_on_air());
        controls.toggle_source_on_air();
        assert!(!controls.is_source_on_air());
        controls.toggle_microphone_on_air();
        assert!(!controls.is_microphone_on_air());
        controls.toggle_microphone_on_air();
        assert!(controls.is_microphone_on_air());
    }
}
