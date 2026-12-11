//! CW (Morse) decoding from a complex I/Q stream.
//!
//! The pipeline is plain functions of samples, so the same code runs live on the TCI
//! stream and offline in tests:
//!
//! 1. [`frontend::Channel`] mixes one signal to 0 Hz, decimates to 1 kHz, applies a narrow
//!    matched filter and gives an envelope value every tick (2 ms).
//! 2. [`levels::Levels`] tracks the noise and mark levels and turns each envelope value into
//!    a log-likelihood of key-down against key-up.
//! 3. A decoder turns ticks into text: [`classic::Classic`] (threshold, the baseline) or
//!    [`soft::Soft`] (beam search over keying, characters and speed together).

pub mod classic;
pub mod context;
pub mod ctc;
pub mod decoder;
pub mod dsp;
pub mod frontend;
pub mod fuse;
pub mod gen;
pub mod levels;
pub mod lexicon;
pub mod lm;
pub mod morse;
pub mod net;
pub mod present;
pub mod score;
pub mod soft;
pub mod spectrum;
pub mod surround;
pub mod words;

/// Seconds per decoder tick.
pub const TICK_S: f32 = 0.002;
/// Sample rate after the channel decimation.
pub const CHANNEL_RATE: u32 = 1000;

/// A tuning value: the default, or (only when built with the `tune` feature, for the
/// bench) an override from the environment variable `name`.
#[allow(unused_variables)]
pub(crate) fn knob(name: &str, default: f32) -> f32 {
    #[cfg(feature = "tune")]
    if let Some(v) = std::env::var(name).ok().and_then(|v| v.parse().ok()) {
        return v;
    }
    default
}
