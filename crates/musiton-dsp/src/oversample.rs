//! 2× oversampling for nonlinear effects: upsample, run a function at twice the rate,
//! filter and downsample. Harmonics a waveshaper creates above the original Nyquist
//! frequency are removed before they could fold back as inharmonic aliasing.
//!
//! Both steps use the same linear-phase half-band FIR (Kaiser window, β = 8, about 80 dB
//! stopband rejection, flat to about 20 kHz at 48 kHz). The total delay is
//! [`LATENCY`] samples at the original rate.

/// Number of FIR taps (odd, so the delay is a whole number of samples).
const TAPS: usize = 63;

/// Delay of [`Oversampler2x::process`] in samples at the original rate.
pub const LATENCY: u32 = (TAPS as u32 - 1) / 2;

/// One FIR filter with its history (a doubled ring, so the last [`TAPS`] values are
/// always one contiguous slice).
#[derive(Debug, Clone)]
struct Fir {
    history: [f32; 2 * TAPS],
    pos: usize,
}

impl Fir {
    fn new() -> Self {
        Self {
            history: [0.0; 2 * TAPS],
            pos: 0,
        }
    }

    fn push(&mut self, x: f32) {
        self.pos = (self.pos + 1) % TAPS;
        if let Some(h) = self.history.get_mut(self.pos) {
            *h = x;
        }
        if let Some(h) = self.history.get_mut(self.pos + TAPS) {
            *h = x;
        }
    }

    fn output(&self, taps: &[f32; TAPS]) -> f32 {
        // The taps are symmetric, so the order of the history does not matter.
        self.history
            .get(self.pos + 1..=self.pos + TAPS)
            .map_or(0.0, |w| w.iter().zip(taps).map(|(a, b)| a * b).sum())
    }
}

/// 2× oversampler for one channel.
#[derive(Debug, Clone)]
pub struct Oversampler2x {
    taps: [f32; TAPS],
    up: Fir,
    down: Fir,
}

impl Default for Oversampler2x {
    fn default() -> Self {
        Self::new()
    }
}

impl Oversampler2x {
    /// A silent oversampler.
    pub fn new() -> Self {
        Self {
            taps: half_band(),
            up: Fir::new(),
            down: Fir::new(),
        }
    }

    /// Feeds one sample, runs `f` on the two samples at the doubled rate and returns
    /// one output sample, delayed by [`LATENCY`].
    #[inline]
    pub fn process(&mut self, x: f32, mut f: impl FnMut(f32) -> f32) -> f32 {
        // Zero stuffing halves the level; the factor 2 restores it.
        self.up.push(2.0 * x);
        let a = self.up.output(&self.taps);
        self.up.push(0.0);
        let b = self.up.output(&self.taps);
        self.down.push(f(a));
        self.down.push(f(b));
        self.down.output(&self.taps)
    }

    /// Clears the history.
    pub fn reset(&mut self) {
        self.up = Fir::new();
        self.down = Fir::new();
    }
}

/// Kaiser-windowed half-band low-pass (cutoff at a quarter of the doubled rate),
/// normalised to a DC gain of 1.
fn half_band() -> [f32; TAPS] {
    const BETA: f64 = 8.0;
    let m = (TAPS - 1) as f64 / 2.0;
    let mut taps = [0.0_f64; TAPS];
    for (n, t) in taps.iter_mut().enumerate() {
        let k = n as f64 - m;
        let sinc = if k == 0.0 {
            0.5
        } else {
            (std::f64::consts::FRAC_PI_2 * k).sin() / (std::f64::consts::PI * k)
        };
        let r = k / m;
        let window = bessel_i0(BETA * (1.0 - r * r).max(0.0).sqrt()) / bessel_i0(BETA);
        *t = sinc * window;
    }
    let sum: f64 = taps.iter().sum();
    taps.map(|t| (t / sum) as f32)
}

/// Modified Bessel function of the first kind, order 0 (power series).
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    for k in 1..50 {
        term *= (x / (2.0 * k as f64)).powi(2);
        sum += term;
        if term < 1e-12 * sum {
            break;
        }
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{db, magnitude};

    fn run(hz: f64, f: impl Fn(f32) -> f32 + Copy) -> Vec<f32> {
        let sr = 48_000.0;
        let mut os = Oversampler2x::new();
        (0..9_600)
            .map(|n| {
                let x = (std::f64::consts::TAU * hz * n as f64 / sr).sin() as f32;
                os.process(0.5 * x, f)
            })
            .skip(LATENCY as usize)
            .collect()
    }

    #[test]
    fn passes_audio_unchanged_with_a_fixed_delay() {
        let mut os = Oversampler2x::new();
        let out: Vec<f32> = (0..100)
            .map(|n| os.process(if n == 0 { 1.0 } else { 0.0 }, |x| x))
            .collect();
        let peak = out
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
            .map(|(i, _)| i);
        assert_eq!(peak, Some(LATENCY as usize));
        for hz in [100.0, 1_000.0, 10_000.0, 18_000.0] {
            let gain = db(magnitude(&run(hz, |x| x), hz, 48_000.0), 0.5);
            assert!(gain.abs() < 0.1, "{hz} Hz: {gain:.2} dB");
        }
    }

    #[test]
    fn removes_the_aliases_of_saturation() {
        // 3rd harmonic of 15 kHz is 45 kHz: without oversampling it folds to 3 kHz.
        let drive = |x: f32| (8.0 * x).tanh();
        let sr = 48_000.0;
        let plain: Vec<f32> = (0..9_600)
            .map(|n| drive(0.5 * (std::f64::consts::TAU * 15_000.0 * n as f64 / sr).sin() as f32))
            .collect();
        let oversampled = run(15_000.0, drive);
        let alias = |x: &[f32]| db(magnitude(x, 3_000.0, sr), magnitude(x, 15_000.0, sr));
        let (before, after) = (alias(&plain), alias(&oversampled));
        assert!(after < before - 20.0, "{before:.1} dB → {after:.1} dB");
    }
}
