//! SSTV (slow-scan television): mode tables, an encoder and a decoder.
//!
//! Plain functions of audio samples, so the same code runs live on the TCI audio stream,
//! on WAV files and in tests:
//!
//! - [`modes`]: the line layout of each mode (Martin, Scottie, Robot, PD) and its VIS code.
//! - [`encode`]: picture to audio (test signals now, transmit later).
//! - [`decode::Decoder`]: audio to pictures. Finds the VIS header, measures the mistuning
//!   from it, then follows the sync pulses line by line and fits the line period, so a
//!   sender or sound card whose clock is off still gives a straight picture.

pub mod decode;
pub mod demod;
pub mod encode;
pub mod modes;
pub mod pace;
pub mod picture;
pub mod record;
pub mod testcard;
pub mod tone;
pub mod vis;
pub mod wav;
pub mod wefax;

pub use decode::{Decoder, Event};
pub use modes::{Mode, MODES};
pub use picture::Picture;

/// Black, Hz.
pub const BLACK_HZ: f32 = 1500.0;
/// White, Hz.
pub const WHITE_HZ: f32 = 2300.0;
/// Sync pulse, Hz.
pub const SYNC_HZ: f32 = 1200.0;

/// Pixel value 0..=255 for a tone frequency.
pub fn level(hz: f32) -> f32 {
    level_unclipped(hz).clamp(0.0, 255.0)
}

/// Pixel value for a tone frequency, below 0 or above 255 outside black..white (kept
/// so smoothing a noisy picture does not average clipped values).
pub fn level_unclipped(hz: f32) -> f32 {
    (hz - BLACK_HZ) * (255.0 / (WHITE_HZ - BLACK_HZ))
}

/// Tone frequency for a pixel value 0..=255.
pub fn tone(v: f32) -> f32 {
    BLACK_HZ + v.clamp(0.0, 255.0) * ((WHITE_HZ - BLACK_HZ) / 255.0)
}
