//! Small parts shared by the colour effects (bit crusher, vintage, multiband dynamics).

use musiton_dsp::filter::{FilterMode, Svf};

use super::db;

/// Resonance of [`Svf`] that gives a flat (Butterworth) 12 dB/octave filter.
pub(crate) const FLAT: f32 = 0.299;
/// The high cut blends out between these frequencies: fully open it changes nothing.
const OPENING: f32 = 16_000.0;
const OPEN: f32 = 20_000.0;

/// Converts dB to linear gain, computing it only when the value changes.
#[derive(Debug)]
pub(crate) struct Level {
    db: f32,
    gain: f32,
}

impl Default for Level {
    fn default() -> Self {
        Self { db: 0.0, gain: 1.0 }
    }
}

impl Level {
    /// The gain of `level` dB.
    #[inline]
    pub(crate) fn at(&mut self, level: f32) -> f32 {
        if level != self.db {
            self.db = level;
            self.gain = db(level);
        }
        self.gain
    }
}

/// Stereo 12 dB/octave high cut that is a wire at its highest setting (20 kHz).
#[derive(Debug, Default)]
pub(crate) struct HighCut {
    filters: [Svf; 2],
    hz: f32,
    open: f32,
}

impl HighCut {
    /// Moves the cutoff.
    #[inline]
    pub(crate) fn set(&mut self, hz: f32, sample_rate: f32) {
        if hz != self.hz {
            self.hz = hz;
            self.open = ((hz - OPENING) / (OPEN - OPENING)).clamp(0.0, 1.0);
            for f in &mut self.filters {
                f.set(hz, FLAT, sample_rate);
            }
        }
    }

    /// Filters one sample of channel `ch`.
    #[inline]
    pub(crate) fn process(&mut self, ch: usize, x: f32) -> f32 {
        let low = self
            .filters
            .get_mut(ch)
            .map_or(x, |f| f.process(x, FilterMode::LowPass));
        // Written so that fully open returns exactly `x`.
        x + (low - x) * (1.0 - self.open)
    }

    /// Forgets the past input.
    pub(crate) fn reset(&mut self) {
        self.filters.iter_mut().for_each(Svf::reset);
    }
}
