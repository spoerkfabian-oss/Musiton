//! Multiband distortion: lows, mids and highs each get their own distortion, so a bass
//! stays firm while its mids growl. The shapers run at twice the sample rate. With every
//! band on "Clean" the bands add up flat.

use musiton_core::ids::ParamId;
use musiton_core::params::ParamInfo;
use musiton_dsp::crossover::ThreeBands;
use musiton_dsp::oversample::{Oversampler2x, LATENCY};
use musiton_engine::node::{AudioIo, AudioNode, Event, ProcessContext};

use super::saturation::shape;
use super::tone::Level;
use crate::voices::Params;

/// Parameter ids.
#[allow(missing_docs)]
pub mod id {
    pub const LOW_SPLIT: u64 = 0;
    pub const HIGH_SPLIT: u64 = 1;
    pub const TONE: u64 = 2;
    pub const OUTPUT: u64 = 3;
    pub const MIX: u64 = 4;

    /// Bands.
    pub const LOW: u64 = 0;
    pub const MID: u64 = 1;
    pub const HIGH: u64 = 2;

    /// What distorts `band`.
    pub const fn character(band: u64) -> u64 {
        5 + 3 * band
    }
    /// How hard `band` is driven.
    pub const fn drive(band: u64) -> u64 {
        6 + 3 * band
    }
    /// Level of `band` after its distortion.
    pub const fn level(band: u64) -> u64 {
        7 + 3 * band
    }
}

/// The characters, by parameter value.
#[allow(missing_docs)]
pub mod kind {
    pub const CLEAN: f32 = 0.0;
    pub const SOFT: f32 = 1.0;
    pub const HARD: f32 = 2.0;
    pub const TUBE: f32 = 3.0;
    pub const FOLD: f32 = 4.0;
    pub const OCTAVE: f32 = 5.0;
}

const KINDS: &[&str] = &["Clean", "Soft", "Hard", "Tube", "Fold", "Octave up"];

const fn character(band: u64, name: &'static str, default: usize) -> ParamInfo {
    ParamInfo::choice(id::character(band), name, KINDS, default)
}
const fn drive(band: u64, name: &'static str, default: f32) -> ParamInfo {
    ParamInfo::new(id::drive(band), name, 0.0, 36.0, default).unit("dB")
}
const fn level(band: u64, name: &'static str) -> ParamInfo {
    ParamInfo::new(id::level(band), name, -24.0, 12.0, 0.0).unit("dB")
}

/// Parameters.
pub const PARAMS: [ParamInfo; 14] = [
    ParamInfo::new(id::LOW_SPLIT, "Low split", 40.0, 800.0, 150.0)
        .log()
        .unit("Hz")
        .group("Main"),
    ParamInfo::new(id::HIGH_SPLIT, "High split", 1_000.0, 12_000.0, 2_500.0)
        .log()
        .unit("Hz")
        .group("Main"),
    ParamInfo::new(id::TONE, "Tone", 1_000.0, 20_000.0, 16_000.0)
        .log()
        .unit("Hz")
        .group("Main"),
    ParamInfo::new(id::OUTPUT, "Output", -24.0, 12.0, 0.0)
        .unit("dB")
        .group("Main"),
    ParamInfo::new(id::MIX, "Mix", 0.0, 1.0, 1.0).group("Main"),
    character(id::LOW, "Low character", kind::SOFT as usize).group("Low band"),
    drive(id::LOW, "Low drive", 6.0).group("Low band"),
    level(id::LOW, "Low level").group("Low band"),
    character(id::MID, "Mid character", kind::TUBE as usize).group("Mid band"),
    drive(id::MID, "Mid drive", 12.0).group("Mid band"),
    level(id::MID, "Mid level").group("Mid band"),
    character(id::HIGH, "High character", kind::SOFT as usize).group("High band"),
    drive(id::HIGH, "High drive", 6.0).group("High band"),
    level(id::HIGH, "High level").group("High band"),
];

/// Factory presets.
pub const PRESETS: super::presets::Presets = &[
    (
        "Growling bass",
        &[
            (id::LOW_SPLIT, 140.0),
            (id::HIGH_SPLIT, 2_000.0),
            (id::TONE, 9_000.0),
            (id::OUTPUT, -1.5),
            (id::drive(id::LOW), 4.0),
            (id::drive(id::MID), 24.0),
            (id::drive(id::HIGH), 12.0),
            (id::level(id::HIGH), -3.0),
        ],
    ),
    (
        "Firm low, dirty top",
        &[
            (id::OUTPUT, -1.0),
            (id::character(id::LOW), kind::CLEAN),
            (id::character(id::MID), kind::HARD),
            (id::drive(id::MID), 18.0),
            (id::character(id::HIGH), kind::HARD),
            (id::drive(id::HIGH), 15.0),
            (id::level(id::HIGH), -4.0),
        ],
    ),
    (
        "808 for small speakers",
        &[
            (id::LOW_SPLIT, 90.0),
            (id::HIGH_SPLIT, 1_000.0),
            (id::TONE, 5_000.0),
            (id::OUTPUT, -3.0),
            (id::character(id::LOW), kind::CLEAN),
            (id::drive(id::MID), 27.0),
            (id::level(id::MID), 4.0),
            (id::character(id::HIGH), kind::CLEAN),
        ],
    ),
    (
        "Raw kick",
        &[
            (id::LOW_SPLIT, 110.0),
            (id::HIGH_SPLIT, 3_000.0),
            (id::TONE, 10_000.0),
            (id::OUTPUT, -3.5),
            (id::character(id::LOW), kind::HARD),
            (id::drive(id::LOW), 9.0),
            (id::character(id::MID), kind::HARD),
            (id::drive(id::MID), 27.0),
            (id::character(id::HIGH), kind::HARD),
            (id::drive(id::HIGH), 18.0),
            (id::level(id::HIGH), -6.0),
        ],
    ),
    (
        "Metal screech",
        &[
            (id::LOW_SPLIT, 250.0),
            (id::OUTPUT, -1.5),
            (id::character(id::MID), kind::FOLD),
            (id::drive(id::MID), 20.0),
            (id::character(id::HIGH), kind::FOLD),
            (id::drive(id::HIGH), 12.0),
            (id::level(id::HIGH), -3.0),
        ],
    ),
    (
        "Octave shine",
        &[
            (id::LOW_SPLIT, 300.0),
            (id::MIX, 0.5),
            (id::character(id::LOW), kind::CLEAN),
            (id::character(id::MID), kind::OCTAVE),
            (id::drive(id::MID), 9.0),
            (id::character(id::HIGH), kind::CLEAN),
        ],
    ),
    (
        "Crisp air",
        &[
            (id::HIGH_SPLIT, 5_000.0),
            (id::TONE, 20_000.0),
            (id::MIX, 0.6),
            (id::character(id::LOW), kind::CLEAN),
            (id::character(id::MID), kind::CLEAN),
            (id::character(id::HIGH), kind::TUBE),
            (id::drive(id::HIGH), 15.0),
            (id::level(id::HIGH), 3.0),
        ],
    ),
    (
        "Warm mix",
        &[
            (id::TONE, 20_000.0),
            (id::MIX, 0.5),
            (id::drive(id::LOW), 3.0),
            (id::drive(id::MID), 4.0),
            (id::drive(id::HIGH), 3.0),
        ],
    ),
];

/// Shapes one sample with character `kind` (the index of its name).
#[inline]
fn distort(x: f32, kind: usize) -> f32 {
    match kind {
        0 => x,
        1 => shape(x, 0),
        2 => shape(x, 1),
        3 => shape(x, 2),
        // The louder, the more it folds back.
        4 => x.sin(),
        // Both halves up: twice as many waves. (The DC blocker centres them again.)
        _ => x.abs().tanh(),
    }
}

/// The filters of one channel behind the split.
#[derive(Debug, Default)]
struct Channel {
    split: ThreeBands,
    shapers: [Oversampler2x; 3],
    /// The undistorted bands, as late as the shapers make the others.
    dry: [f32; LATENCY as usize],
    /// Last input and output of the DC blocker.
    dc: (f32, f32),
    tone: f32,
}

/// The multiband distortion effect.
#[derive(Debug)]
pub struct MultiDrive {
    p: Params<14>,
    sample_rate: f32,
    /// Split frequencies the filters are set to.
    splits: [f32; 2],
    channels: [Channel; 2],
    dry_at: usize,
    /// Gain into and out of each band's shaper, and of the whole effect.
    drives: [Level; 3],
    levels: [Level; 3],
    output: Level,
    /// The "Tone" frequency and its filter coefficient.
    tone: (f32, f32),
}

impl Default for MultiDrive {
    fn default() -> Self {
        Self {
            p: Params::new(&PARAMS),
            sample_rate: 48_000.0,
            splits: [0.0; 2],
            channels: Default::default(),
            dry_at: 0,
            drives: Default::default(),
            levels: Default::default(),
            output: Level::default(),
            tone: (0.0, 0.0),
        }
    }
}

impl MultiDrive {
    /// Moves the filters to where the knobs are.
    fn tune(&mut self) {
        let tau = std::f32::consts::TAU;
        let tone = self.p.get(id::TONE);
        if tone != self.tone.0 {
            self.tone = (tone, 1.0 - (-tau * tone / self.sample_rate).exp());
        }
        let splits = [self.p.get(id::LOW_SPLIT), self.p.get(id::HIGH_SPLIT)];
        if splits != self.splits {
            self.splits = splits;
            let [first, second] = &mut self.channels;
            first.split.set(splits, self.sample_rate);
            second.split.set_like(&first.split);
        }
    }
}

impl AudioNode for MultiDrive {
    fn sleeps_in_silence(&self) -> bool {
        true
    }

    fn num_inputs(&self) -> usize {
        2
    }

    fn num_outputs(&self) -> usize {
        2
    }

    fn prepare(&mut self, sample_rate: f32, _max_block: usize) {
        self.sample_rate = sample_rate;
        self.p.prepare(sample_rate);
        self.splits = [0.0; 2];
        self.tone = (0.0, 0.0);
        self.tune();
        self.reset();
    }

    fn process(&mut self, _ctx: &ProcessContext, io: &mut AudioIo, _events: &[Event]) {
        let kinds = [id::LOW, id::MID, id::HIGH]
            .map(|b| self.p.target(id::character(b)).round().max(0.0) as usize);
        // DC blocker at 5 Hz: y = x - x1 + r * y1.
        let r = 1.0 - std::f32::consts::TAU * 5.0 / self.sample_rate;
        for i in 0..io.frames() {
            self.p.tick();
            self.tune();
            let mix = self.p.get(id::MIX);
            let output = self.output.at(self.p.get(id::OUTPUT));
            let gains: [(f32, f32); 3] = std::array::from_fn(|b| {
                let n = b as u64;
                let level = self.p.get(id::level(n));
                if kinds[b] == 0 {
                    return (1.0, self.levels[b].at(level));
                }
                // Half of the drive is taken back, so a knob turned up gets dirtier more
                // than louder.
                let drive = self.p.get(id::drive(n));
                let back = level - drive / 2.0;
                (self.drives[b].at(drive), self.levels[b].at(back))
            });
            for ch in 0..2 {
                let x = io.input(ch).get(i).copied().unwrap_or(0.0);
                let c = &mut self.channels[ch];
                let bands = c.split.process(x);
                let mut wet = 0.0;
                for b in 0..3 {
                    let (into, out) = gains[b];
                    let kind = kinds[b];
                    wet += out * c.shapers[b].process(bands[b] * into, |v| distort(v, kind));
                }
                let sum = bands[0] + bands[1] + bands[2];
                let slot = c.dry.get_mut(self.dry_at);
                let dry = slot.map_or(sum, |slot| std::mem::replace(slot, sum));
                let y = wet - c.dc.0 + r * c.dc.1;
                c.dc = (wet, y);
                c.tone += (y - c.tone) * self.tone.1;
                if let Some(o) = io.output(ch).get_mut(i) {
                    *o = (dry * (1.0 - mix) + c.tone * mix) * output;
                }
            }
            self.dry_at = (self.dry_at + 1) % LATENCY as usize;
        }
    }

    fn reset(&mut self) {
        for c in &mut self.channels {
            c.split.reset();
            c.shapers.iter_mut().for_each(Oversampler2x::reset);
            c.dry = [0.0; LATENCY as usize];
            c.dc = (0.0, 0.0);
            c.tone = 0.0;
        }
    }

    fn latency(&self) -> u32 {
        LATENCY
    }

    fn params(&self) -> &[ParamInfo] {
        &PARAMS
    }

    fn set_param(&mut self, id: ParamId, value: f32) {
        self.p.set(id, value);
    }
}
