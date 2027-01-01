//! Multiband dynamics: three bands, each with its own compressor and a "lift" that raises
//! quiet sound (upward compression). With every ratio at 1 the bands add up flat.

use musiton_core::ids::ParamId;
use musiton_core::params::ParamInfo;
use musiton_dsp::crossover::Lr4Split;
use musiton_dsp::smooth::OnePole;
use musiton_engine::node::{AudioIo, AudioNode, Event, ProcessContext};

use super::tone::Level;
use crate::voices::Params;

/// Soft knee of both curves (dB).
const KNEE: f32 = 6.0;
/// The lift raises quiet sound by at most this much (dB).
const MAX_LIFT: f32 = 24.0;
/// The lift fades out from −60 dB down to here, so noise and silence are never pumped up.
const NO_LIFT: f32 = -72.0;
/// Levels below −74 dB count as silence: neither curve does anything there.
const SILENCE: f32 = 2e-4;
/// Attack and release of each band relative to the knobs: bass needs longer times.
const TIMES: [f32; 3] = [2.0, 1.0, 0.5];

/// Parameter ids.
#[allow(missing_docs)]
pub mod id {
    pub const LOW_SPLIT: u64 = 0;
    pub const HIGH_SPLIT: u64 = 1;
    pub const ATTACK: u64 = 2;
    pub const RELEASE: u64 = 3;
    pub const AMOUNT: u64 = 4;
    pub const OUTPUT: u64 = 5;
    pub const SIDECHAIN: u64 = 6;

    /// Bands.
    pub const LOW: u64 = 0;
    pub const MID: u64 = 1;
    pub const HIGH: u64 = 2;

    /// Compression threshold of `band`.
    pub const fn threshold(band: u64) -> u64 {
        7 + 5 * band
    }
    /// Compression ratio of `band`.
    pub const fn ratio(band: u64) -> u64 {
        8 + 5 * band
    }
    /// Level below which `band` is lifted.
    pub const fn lift_below(band: u64) -> u64 {
        9 + 5 * band
    }
    /// Lift ratio of `band` (1 = off).
    pub const fn lift_ratio(band: u64) -> u64 {
        10 + 5 * band
    }
    /// Gain of `band`.
    pub const fn gain(band: u64) -> u64 {
        11 + 5 * band
    }
}

const fn threshold(band: u64, name: &'static str) -> ParamInfo {
    ParamInfo::new(id::threshold(band), name, -60.0, 0.0, -24.0).unit("dB")
}
const fn ratio(band: u64, name: &'static str) -> ParamInfo {
    ParamInfo::new(id::ratio(band), name, 1.0, 20.0, 2.0).log()
}
const fn lift_below(band: u64, name: &'static str) -> ParamInfo {
    ParamInfo::new(id::lift_below(band), name, -60.0, 0.0, -40.0).unit("dB")
}
const fn lift_ratio(band: u64, name: &'static str) -> ParamInfo {
    ParamInfo::new(id::lift_ratio(band), name, 1.0, 10.0, 1.0).log()
}
const fn gain(band: u64, name: &'static str) -> ParamInfo {
    ParamInfo::new(id::gain(band), name, -24.0, 12.0, 0.0).unit("dB")
}

/// Parameters.
pub const PARAMS: [ParamInfo; 22] = [
    ParamInfo::new(id::LOW_SPLIT, "Low split", 40.0, 800.0, 120.0)
        .log()
        .unit("Hz")
        .group("Main"),
    ParamInfo::new(id::HIGH_SPLIT, "High split", 1_000.0, 12_000.0, 2_500.0)
        .log()
        .unit("Hz")
        .group("Main"),
    ParamInfo::new(id::ATTACK, "Attack", 0.0005, 0.1, 0.01)
        .log()
        .unit("s")
        .group("Main"),
    ParamInfo::new(id::RELEASE, "Release", 0.01, 1.0, 0.12)
        .log()
        .unit("s")
        .group("Main"),
    ParamInfo::new(id::AMOUNT, "Amount", 0.0, 1.0, 1.0).group("Main"),
    ParamInfo::new(id::OUTPUT, "Output", -24.0, 12.0, 0.0)
        .unit("dB")
        .group("Main"),
    ParamInfo::toggle(id::SIDECHAIN, "Sidechain", false).group("Main"),
    threshold(id::LOW, "Low threshold").group("Low band"),
    ratio(id::LOW, "Low ratio").group("Low band"),
    lift_below(id::LOW, "Low lift below").group("Low band"),
    lift_ratio(id::LOW, "Low lift ratio").group("Low band"),
    gain(id::LOW, "Low gain").group("Low band"),
    threshold(id::MID, "Mid threshold").group("Mid band"),
    ratio(id::MID, "Mid ratio").group("Mid band"),
    lift_below(id::MID, "Mid lift below").group("Mid band"),
    lift_ratio(id::MID, "Mid lift ratio").group("Mid band"),
    gain(id::MID, "Mid gain").group("Mid band"),
    threshold(id::HIGH, "High threshold").group("High band"),
    ratio(id::HIGH, "High ratio").group("High band"),
    lift_below(id::HIGH, "High lift below").group("High band"),
    lift_ratio(id::HIGH, "High lift ratio").group("High band"),
    gain(id::HIGH, "High gain").group("High band"),
];

/// Factory presets.
pub const PRESETS: super::presets::Presets = &[
    (
        "Master glue",
        &[
            (id::ATTACK, 0.03),
            (id::RELEASE, 0.2),
            (id::OUTPUT, 0.5),
            (id::threshold(id::LOW), -14.0),
            (id::ratio(id::LOW), 1.5),
            (id::threshold(id::MID), -16.0),
            (id::ratio(id::MID), 1.5),
            (id::threshold(id::HIGH), -22.0),
            (id::ratio(id::HIGH), 1.5),
        ],
    ),
    (
        "Tight low end",
        &[
            (id::ATTACK, 0.005),
            (id::threshold(id::LOW), -14.0),
            (id::ratio(id::LOW), 3.0),
            (id::gain(id::LOW), 3.0),
            (id::ratio(id::MID), 1.0),
            (id::ratio(id::HIGH), 1.0),
        ],
    ),
    (
        "Tame harshness",
        &[
            (id::HIGH_SPLIT, 3000.0),
            (id::ATTACK, 0.004),
            (id::ratio(id::LOW), 1.0),
            (id::ratio(id::MID), 1.0),
            (id::threshold(id::HIGH), -26.0),
            (id::ratio(id::HIGH), 2.5),
        ],
    ),
    (
        "Vocal smooth",
        &[
            (id::LOW_SPLIT, 200.0),
            (id::HIGH_SPLIT, 5_000.0),
            (id::OUTPUT, 5.0),
            (id::threshold(id::LOW), -28.0),
            (id::ratio(id::LOW), 2.0),
            (id::threshold(id::MID), -24.0),
            (id::ratio(id::MID), 2.0),
            (id::threshold(id::HIGH), -32.0),
            (id::ratio(id::HIGH), 3.0),
        ],
    ),
    (
        "Drum smash",
        &[
            (id::ATTACK, 0.002),
            (id::RELEASE, 0.08),
            (id::AMOUNT, 0.7),
            (id::OUTPUT, 6.5),
            (id::threshold(id::LOW), -22.0),
            (id::ratio(id::LOW), 6.0),
            (id::threshold(id::MID), -24.0),
            (id::ratio(id::MID), 6.0),
            (id::threshold(id::HIGH), -28.0),
            (id::ratio(id::HIGH), 6.0),
        ],
    ),
    (
        "Full squash",
        &[
            (id::ATTACK, 0.004),
            (id::AMOUNT, 0.6),
            (id::OUTPUT, 6.5),
            (id::threshold(id::LOW), -30.0),
            (id::ratio(id::LOW), 8.0),
            (id::lift_below(id::LOW), -40.0),
            (id::lift_ratio(id::LOW), 3.0),
            (id::gain(id::LOW), 3.0),
            (id::threshold(id::MID), -30.0),
            (id::ratio(id::MID), 8.0),
            (id::lift_below(id::MID), -40.0),
            (id::lift_ratio(id::MID), 3.0),
            (id::threshold(id::HIGH), -30.0),
            (id::ratio(id::HIGH), 8.0),
            (id::lift_below(id::HIGH), -40.0),
            (id::lift_ratio(id::HIGH), 3.0),
        ],
    ),
    (
        "Bring up detail",
        &[
            (id::ratio(id::LOW), 1.0),
            (id::ratio(id::MID), 1.0),
            (id::lift_below(id::MID), -26.0),
            (id::lift_ratio(id::MID), 1.8),
            (id::ratio(id::HIGH), 1.0),
            (id::lift_below(id::HIGH), -34.0),
            (id::lift_ratio(id::HIGH), 1.8),
        ],
    ),
    (
        "Duck the lows",
        &[
            (id::ATTACK, 0.001),
            (id::RELEASE, 0.04),
            (id::SIDECHAIN, 1.0),
            (id::threshold(id::LOW), -24.0),
            (id::ratio(id::LOW), 4.0),
            (id::ratio(id::MID), 1.0),
            (id::ratio(id::HIGH), 1.0),
        ],
    ),
    // Only presses 180 Hz – 1 kHz, where pads and layers pile up.
    (
        "Clear mud",
        &[
            (id::LOW_SPLIT, 180.0),
            (id::HIGH_SPLIT, 1000.0),
            (id::OUTPUT, 1.0),
            (id::ratio(id::LOW), 1.0),
            (id::threshold(id::MID), -22.0),
            (id::ratio(id::MID), 2.5),
            (id::ratio(id::HIGH), 1.0),
        ],
    ),
    (
        "Soft glue",
        &[
            (id::ATTACK, 0.05),
            (id::RELEASE, 0.4),
            (id::OUTPUT, 1.0),
            (id::threshold(id::LOW), -18.0),
            (id::ratio(id::LOW), 1.3),
            (id::threshold(id::MID), -20.0),
            (id::ratio(id::MID), 1.3),
            (id::threshold(id::HIGH), -28.0),
            (id::ratio(id::HIGH), 1.3),
        ],
    ),
];

/// Splits one channel into three bands that add up flat.
#[derive(Debug, Default)]
pub(super) struct Split {
    low: Lr4Split,
    high: Lr4Split,
    /// Gives the low band the phase shift of the high split.
    align: Lr4Split,
}

impl Split {
    /// Sets both split frequencies (Hz).
    pub(super) fn set(&mut self, splits: [f32; 2], sample_rate: f32) {
        self.low.set(splits[0], sample_rate);
        self.high.set(splits[1], sample_rate);
        self.align.set_like(&self.high);
    }

    /// Takes over the split frequencies of `other`.
    pub(super) fn set_like(&mut self, other: &Self) {
        self.low.set_like(&other.low);
        self.high.set_like(&other.high);
        self.align.set_like(&other.high);
    }

    /// Low, mid and high part of `x`.
    #[inline]
    pub(super) fn process(&mut self, x: f32) -> [f32; 3] {
        let (low, rest) = self.low.process(x);
        let (mid, high) = self.high.process(rest);
        [self.align.all_pass(low), mid, high]
    }

    /// The bands without the phase alignment: enough to measure their levels.
    #[inline]
    fn detect(&mut self, x: f32) -> [f32; 3] {
        let (low, rest) = self.low.process(x);
        let (mid, high) = self.high.process(rest);
        [low, mid, high]
    }

    /// Clears the state.
    pub(super) fn reset(&mut self) {
        self.low.reset();
        self.high.reset();
        self.align.reset();
    }
}

/// Peak level of one band.
#[derive(Debug, Default)]
struct Detector {
    /// Falls with the release time.
    peak: f32,
    /// Follows `peak` with the attack time.
    level: f32,
    gain: Level,
}

impl Detector {
    /// Takes in the band's current absolute value; returns its level (linear).
    #[inline]
    fn follow(&mut self, x: f32, (attack, release): (f32, f32)) -> f32 {
        self.peak = x.max(self.peak * release);
        if self.peak < SILENCE {
            self.peak = 0.0;
        }
        self.level = self.peak + (self.level - self.peak) * attack;
        if self.peak == 0.0 && self.level < SILENCE {
            self.level = 0.0;
        }
        self.level
    }

    fn reset(&mut self) {
        self.peak = 0.0;
        self.level = 0.0;
    }
}

/// How much of a level is pulled back at `ratio`: 0 (ratio 1) … almost 1.
fn pull(ratio: f32) -> f32 {
    1.0 - 1.0 / ratio.max(1.0)
}

/// dB by which a level `over` dB beyond a threshold is pulled back.
#[inline]
fn bend(over: f32, pull: f32) -> f32 {
    if over >= KNEE / 2.0 {
        pull * over
    } else {
        pull * (over + KNEE / 2.0).max(0.0).powi(2) / (2.0 * KNEE)
    }
}

/// What the compressor (`down`: its threshold and [`pull`]) and the lift (`up`) do to a
/// band at `level`, all in dB.
#[inline]
fn dynamics(level: f32, down: (f32, f32), up: (f32, f32)) -> f32 {
    let lift = bend(up.0.min(down.0) - level, up.1).min(MAX_LIFT);
    lift * ((level - NO_LIFT) / (-60.0 - NO_LIFT)).clamp(0.0, 1.0) - bend(level - down.0, down.1)
}

/// The multiband dynamics effect. Inputs 0/1 = signal, 2/3 = sidechain (its bands steer
/// the bands of the signal when "Sidechain" is on).
#[derive(Debug)]
pub struct Multiband {
    p: Params<22>,
    sample_rate: f32,
    /// Split frequencies the filters are set to.
    splits: [f32; 2],
    signal: [Split; 2],
    side: [Split; 2],
    side_on: bool,
    bands: [Detector; 3],
    /// Smoothed [`pull`] of each band's compressor and lift. (The ratios themselves would
    /// jump: going from 1 to 2 does as much as from 2 to 20.)
    pulls: [[OnePole; 2]; 3],
}

impl Default for Multiband {
    fn default() -> Self {
        Self {
            p: Params::new(&PARAMS),
            sample_rate: 48_000.0,
            splits: [0.0; 2],
            signal: Default::default(),
            side: Default::default(),
            side_on: false,
            bands: Default::default(),
            pulls: Default::default(),
        }
    }
}

impl Multiband {
    /// The [`pull`] of both ratios of `band` that the knobs ask for.
    fn wanted(&self, band: usize) -> [f32; 2] {
        let n = band as u64;
        [id::ratio(n), id::lift_ratio(n)].map(|id| pull(self.p.target(id)))
    }

    /// Moves the split frequencies of all filters.
    fn tune(&mut self) {
        let splits = [self.p.get(id::LOW_SPLIT), self.p.get(id::HIGH_SPLIT)];
        if splits == self.splits {
            return;
        }
        self.splits = splits;
        let [first, second] = &mut self.signal;
        first.set(splits, self.sample_rate);
        second.set_like(first);
        self.side.iter_mut().for_each(|s| s.set_like(first));
    }
}

impl AudioNode for Multiband {
    fn sleeps_in_silence(&self) -> bool {
        true
    }

    /// Until the level of the slowest band has fallen from +12 dB into silence (ten time
    /// constants), so every pause ends in the same state.
    fn tail_frames(&self) -> usize {
        let slowest = self.p.target(id::RELEASE).max(self.p.target(id::ATTACK));
        (12.0 * TIMES[0] * slowest * self.sample_rate) as usize
    }

    fn num_inputs(&self) -> usize {
        4
    }

    fn num_outputs(&self) -> usize {
        2
    }

    fn prepare(&mut self, sample_rate: f32, _max_block: usize) {
        self.sample_rate = sample_rate;
        self.p.prepare(sample_rate);
        self.splits = [0.0; 2];
        self.tune();
        self.pulls = [0, 1, 2].map(|b| self.wanted(b).map(|v| OnePole::new(v, 20.0, sample_rate)));
        self.reset();
    }

    fn process(&mut self, _ctx: &ProcessContext, io: &mut AudioIo, _events: &[Event]) {
        let sr = self.sample_rate;
        let times = TIMES.map(|k| {
            let coef = |secs: f32| (-1.0 / (secs * k * sr)).exp();
            (
                coef(self.p.target(id::ATTACK)),
                coef(self.p.target(id::RELEASE)),
            )
        });
        for b in 0..3 {
            let wanted = self.wanted(b);
            self.pulls[b][0].set(wanted[0]);
            self.pulls[b][1].set(wanted[1]);
        }
        let side_on = self.p.target(id::SIDECHAIN) > 0.5;
        if side_on && !self.side_on {
            self.side.iter_mut().for_each(Split::reset);
        }
        self.side_on = side_on;
        for i in 0..io.frames() {
            self.p.tick();
            self.tune();
            let bands = [0, 1].map(|ch| {
                let x = io.input(ch).get(i).copied().unwrap_or(0.0);
                self.signal[ch].process(x)
            });
            let heard = if side_on {
                [0, 1].map(|ch| {
                    let x = io.input(ch + 2).get(i).copied().unwrap_or(0.0);
                    self.side[ch].detect(x)
                })
            } else {
                bands
            };
            let amount = self.p.get(id::AMOUNT);
            let output = self.p.get(id::OUTPUT);
            let mut sum = [0.0; 2];
            for (b, band) in self.bands.iter_mut().enumerate() {
                let level = band.follow(heard[0][b].abs().max(heard[1][b].abs()), times[b]);
                let get = |id: u64| self.p.get(id);
                let n = b as u64;
                let [down, up] = &mut self.pulls[b];
                let (down, up) = (down.next_value(), up.next_value());
                let mut gain = get(id::gain(n)) + output;
                if level > 0.0 && (down > 0.0 || up > 0.0) {
                    let (threshold, below) = (get(id::threshold(n)), get(id::lift_below(n)));
                    let level = 20.0 * level.log10();
                    gain += amount * dynamics(level, (threshold, down), (below, up));
                }
                let gain = band.gain.at(gain);
                for ch in 0..2 {
                    sum[ch] += bands[ch][b] * gain;
                }
            }
            for ch in 0..2 {
                if let Some(o) = io.output(ch).get_mut(i) {
                    *o = sum[ch];
                }
            }
        }
    }

    fn reset(&mut self) {
        for s in self.signal.iter_mut().chain(&mut self.side) {
            s.reset();
        }
        self.bands.iter_mut().for_each(Detector::reset);
    }

    fn params(&self) -> &[ParamInfo] {
        &PARAMS
    }

    fn set_param(&mut self, id: ParamId, value: f32) {
        self.p.set(id, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_curves_compress_loud_and_lift_quiet_sound_within_limits() {
        let gain = |level, threshold, ratio, below, lift_ratio| {
            dynamics(level, (threshold, pull(ratio)), (below, pull(lift_ratio)))
        };
        // Ratio 4 above −20 dB: 12 dB over becomes 3 dB over.
        assert!((gain(-8.0, -20.0, 4.0, -40.0, 1.0) + 9.0).abs() < 1e-4);
        assert_eq!(gain(-30.0, -20.0, 4.0, -40.0, 1.0), 0.0);
        // Lift 2 below −40 dB: 10 dB under becomes 5 dB under.
        assert!((gain(-50.0, -20.0, 4.0, -40.0, 2.0) - 5.0).abs() < 1e-4);
        // At most 24 dB, and nothing in silence.
        for level in -1_800..0 {
            let lift = gain(level as f32 / 10.0, 0.0, 1.0, 0.0, 10.0);
            assert!((0.0..=MAX_LIFT).contains(&lift), "{lift} at {level}");
            if level <= -720 {
                assert_eq!(lift, 0.0);
            }
        }
        assert_eq!(gain(-59.0, 0.0, 1.0, 0.0, 10.0), MAX_LIFT);
        // The lift never works above the compression threshold.
        assert_eq!(gain(-46.9, -50.0, 1.0, 0.0, 10.0), 0.0);
    }
}
