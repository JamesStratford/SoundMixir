//! Audio capture, and streaming it into the microphone effect.

pub mod controls;
pub mod devices;
pub mod engine;
mod mixer;
pub mod probe;
pub mod scope;
pub mod sources;
pub mod spectrum;

pub use mixer::gain_to_decibels;
