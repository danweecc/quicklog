//! Power spectrum of the I/Q stream, for finding and picking signals.

use crate::dsp::C32;
use rustfft::FftPlanner;
use std::f32::consts::PI;
use std::sync::Arc;

pub struct Spectrum {
    pub size: usize,
    pub rate: u32,
    fft: Arc<dyn rustfft::Fft<f32>>,
    window: Vec<f32>,
    buf: Vec<C32>,
    fill: usize,
    /// Smoothed power per bin, ordered from −rate/2 to +rate/2.
    pub power: Vec<f32>,
    pub frames: usize,
}

impl Spectrum {
    pub fn new(size: usize, rate: u32) -> Spectrum {
        let fft = FftPlanner::new().plan_fft_forward(size);
        let window = (0..size).map(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / size as f32).cos()).collect();
        Spectrum { size, rate, fft, window, buf: vec![C32::default(); size], fill: 0, power: vec![0.0; size], frames: 0 }
    }

    pub fn bin_hz(&self) -> f32 {
        self.rate as f32 / self.size as f32
    }

    pub fn freq_of(&self, bin: usize) -> f32 {
        (bin as f32 - (self.size / 2) as f32) * self.bin_hz()
    }

    pub fn bin_of(&self, hz: f32) -> usize {
        ((hz / self.bin_hz()).round() as isize + (self.size / 2) as isize).clamp(0, self.size as isize - 1) as usize
    }

    /// Feed samples; each full frame is added to the running average (`alpha` = weight of
    /// the new frame, or 0 for a plain average).
    pub fn push(&mut self, iq: &[C32], alpha: f32) {
        for &x in iq {
            self.buf[self.fill] = x;
            self.fill += 1;
            if self.fill == self.size {
                self.fill = 0;
                let mut frame: Vec<C32> = self.buf.iter().zip(&self.window).map(|(s, w)| s * *w).collect();
                self.fft.process(&mut frame);
                self.frames += 1;
                let a = if alpha > 0.0 { alpha } else { 1.0 / self.frames as f32 };
                let half = self.size / 2;
                for (k, v) in frame.iter().enumerate() {
                    let bin = (k + half) % self.size;
                    self.power[bin] += a * (v.norm_sqr() - self.power[bin]);
                }
            }
        }
    }

    /// The strongest bin within ±`span_hz` of `hz`, refined by a parabola. Returns Hz.
    pub fn peak_near(&self, hz: f32, span_hz: f32) -> f32 {
        let lo = self.bin_of(hz - span_hz).max(1);
        let hi = self.bin_of(hz + span_hz).min(self.size - 2);
        let k = (lo..=hi).max_by(|&a, &b| self.power[a].total_cmp(&self.power[b])).unwrap_or(lo);
        let (a, b, c) = (self.power[k - 1].ln(), self.power[k].ln(), self.power[k + 1].ln());
        let d = a - 2.0 * b + c;
        let off = if d < 0.0 { 0.5 * (a - c) / d } else { 0.0 };
        self.freq_of(k) + off.clamp(-0.5, 0.5) * self.bin_hz()
    }
}
