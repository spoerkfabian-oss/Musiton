//! Band splitting whose bands add up to the input again (apart from its phase).

use crate::filter::Svf;

/// Resonance setting of [`Svf`] for a Butterworth response (`2 − 1.96 r = √2`).
const BUTTERWORTH: f32 = ((2.0 - std::f64::consts::SQRT_2) / 1.96) as f32;

/// 24 dB/octave Linkwitz-Riley crossover for one channel. `low + high` is the input through
/// an all-pass filter: equally loud at every frequency, also while the split moves.
#[derive(Debug, Clone, Default)]
pub struct Lr4Split {
    first: Svf,
    second: Svf,
}

impl Lr4Split {
    /// Sets the split frequency (Hz).
    pub fn set(&mut self, freq: f32, sample_rate: f32) {
        self.first.set(freq, BUTTERWORTH, sample_rate);
        self.second.set_like(&self.first);
    }

    /// Takes over the split frequency of `other` (cheaper than computing it again).
    pub fn set_like(&mut self, other: &Self) {
        self.first.set_like(&other.first);
        self.second.set_like(&other.first);
    }

    /// The parts of `x` below and above the split.
    #[inline]
    pub fn process(&mut self, x: f32) -> (f32, f32) {
        // Two cascaded Butterworth low-passes are the low band. Low + high of this kind of
        // crossover is the second-order all-pass that the first filter gives as well.
        let (once, all) = self.first.low_and_all_pass(x);
        let low = self.second.low_and_all_pass(once).0;
        (low, all - low)
    }

    /// `x` with the phase that `low + high` has: for a signal that joins the bands later
    /// without being split here.
    #[inline]
    pub fn all_pass(&mut self, x: f32) -> f32 {
        self.first.low_and_all_pass(x).1
    }

    /// Clears the state.
    pub fn reset(&mut self) {
        self.first.reset();
        self.second.reset();
    }
}

/// Splits one channel into three bands that add up flat.
#[derive(Debug, Clone, Default)]
pub struct ThreeBands {
    low: Lr4Split,
    high: Lr4Split,
    /// Gives the low band the phase shift of the high split.
    align: Lr4Split,
}

impl ThreeBands {
    /// Sets both split frequencies (Hz).
    pub fn set(&mut self, splits: [f32; 2], sample_rate: f32) {
        self.low.set(splits[0], sample_rate);
        self.high.set(splits[1], sample_rate);
        self.align.set_like(&self.high);
    }

    /// Takes over the split frequencies of `other`.
    pub fn set_like(&mut self, other: &Self) {
        self.low.set_like(&other.low);
        self.high.set_like(&other.high);
        self.align.set_like(&other.high);
    }

    /// Low, mid and high part of `x`.
    #[inline]
    pub fn process(&mut self, x: f32) -> [f32; 3] {
        let (low, rest) = self.low.process(x);
        let (mid, high) = self.high.process(rest);
        [self.align.all_pass(low), mid, high]
    }

    /// The bands without the phase alignment: enough to measure their levels.
    #[inline]
    pub fn detect(&mut self, x: f32) -> [f32; 3] {
        let (low, rest) = self.low.process(x);
        let (mid, high) = self.high.process(rest);
        [low, mid, high]
    }

    /// Clears the state.
    pub fn reset(&mut self) {
        self.low.reset();
        self.high.reset();
        self.align.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{db, magnitude};

    const SR: f32 = 48_000.0;

    /// Level in dB of the low band, the high band and their sum at `hz`.
    fn levels(split: f32, hz: f32) -> [f64; 3] {
        let mut s = Lr4Split::default();
        s.set(split, SR);
        let x: Vec<f32> = (0..48_000)
            .map(|n| (std::f32::consts::TAU * hz * n as f32 / SR).sin())
            .collect();
        let (low, high): (Vec<f32>, Vec<f32>) = x.iter().map(|v| s.process(*v)).unzip();
        let sum: Vec<f32> = low.iter().zip(&high).map(|(l, h)| l + h).collect();
        let m = |y: &[f32]| magnitude(&y[24_000..], f64::from(hz), f64::from(SR));
        [m(&low), m(&high), m(&sum)].map(|v| db(v.max(1e-9), m(&x)))
    }

    #[test]
    fn the_bands_split_at_the_frequency_and_add_up_flat() {
        for split in [40.0, 120.0, 800.0, 2_500.0, 12_000.0] {
            for k in 0..20 {
                let hz = 25.0 * 1.4_f32.powi(k);
                if hz < 20_000.0 {
                    let [_, _, sum] = levels(split, hz);
                    assert!(sum.abs() < 0.02, "split {split}, {hz} Hz: {sum} dB");
                }
            }
            // −6 dB in both bands at the split, 24 dB per octave further on.
            let [low, high, _] = levels(split, split);
            assert!((low + 6.02).abs() < 0.1 && (high + 6.02).abs() < 0.1);
        }
        assert!((levels(1_000.0, 4_000.0)[0] + 48.0).abs() < 2.0);
        assert!((levels(1_000.0, 250.0)[1] + 48.0).abs() < 2.0);
    }

    #[test]
    fn the_all_pass_matches_the_sum_of_the_bands() {
        let mut noise = crate::osc::Noise::default();
        let [mut split, mut pass] = [Lr4Split::default(), Lr4Split::default()];
        split.set(300.0, SR);
        pass.set_like(&split);
        for _ in 0..10_000 {
            let x = noise.next_sample();
            let (low, high) = split.process(x);
            assert!((low + high - pass.all_pass(x)).abs() < 1e-5);
        }
    }
}
