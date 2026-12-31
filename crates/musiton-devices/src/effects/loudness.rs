//! Loudness: one knob that makes a sound louder and denser. Behind it are the multiband
//! dynamics, a saturation and a limiter, all turned up together.

use musiton_core::ids::ParamId;
use musiton_core::params::ParamInfo;
use musiton_dsp::oversample::{Oversampler2x, LATENCY};
use musiton_dsp::smooth::OnePole;
use musiton_engine::node::{AudioIo, AudioNode, Event, ProcessContext};

use super::limiter::{self, Limiter};
use super::multiband::{self, Multiband};
use super::store;

/// Parameter ids.
#[allow(missing_docs)]
pub mod id {
    pub const AMOUNT: u64 = 0;
    pub const CHARACTER: u64 = 1;
}

const NAMES: &[&str] = &["Clean", "Warm", "Bright", "Heavy"];

/// What a character does at full amount.
struct Character {
    /// Gain of the low, mid and high band (dB).
    gains: [f32; 3],
    ratio: f32,
    /// How hard the saturation is driven.
    drive: f32,
}

/// In the order of [`NAMES`].
const CHARACTERS: [Character; NAMES.len()] = [
    Character {
        gains: [0.0, 0.0, 0.0],
        ratio: 3.0,
        drive: 1.4,
    },
    Character {
        gains: [2.0, 0.0, -2.0],
        ratio: 3.0,
        drive: 1.8,
    },
    Character {
        gains: [-1.0, 0.0, 4.0],
        ratio: 3.0,
        drive: 1.5,
    },
    Character {
        gains: [3.0, -1.0, 2.0],
        ratio: 8.0,
        drive: 2.4,
    },
];

/// Where the compressor and the lift of the low, mid and high band begin (dB).
const THRESHOLDS: [f32; 3] = [-24.0, -26.0, -32.0];
const LIFT_BELOW: f32 = -40.0;
const LIFT_RATIO: f32 = 2.0;
/// Gain after the bands were compressed, at full amount (dB). It is the most the multiband
/// dynamics allow; with more, the limiter would take back what the bands gained.
const MAKEUP: f32 = 12.0;

/// Parameters.
pub const PARAMS: [ParamInfo; 2] = [
    ParamInfo::new(id::AMOUNT, "Amount", 0.0, 1.0, 0.4),
    ParamInfo::choice(id::CHARACTER, "Character", NAMES, 0),
];

/// Factory presets.
pub const PRESETS: super::presets::Presets = &[
    ("A little louder", &[(id::AMOUNT, 0.25)]),
    ("Warm glue", &[(id::AMOUNT, 0.35), (id::CHARACTER, 1.0)]),
    ("Fresh air", &[(id::AMOUNT, 0.45), (id::CHARACTER, 2.0)]),
    ("Loud and clean", &[(id::AMOUNT, 0.7)]),
    ("Wall of sound", &[(id::AMOUNT, 0.8), (id::CHARACTER, 3.0)]),
    (
        "Everything at once",
        &[(id::AMOUNT, 1.0), (id::CHARACTER, 3.0)],
    ),
];

/// The loudness effect (latency = saturation and limiter).
#[derive(Debug)]
pub struct Loudness {
    values: [f32; PARAMS.len()],
    bands: Multiband,
    oversampler: [Oversampler2x; 2],
    amount: OnePole,
    drive: OnePole,
    limiter: Limiter,
    /// The sound before and after a stage.
    from: [Vec<f32>; 2],
    to: [Vec<f32>; 2],
}

impl Default for Loudness {
    fn default() -> Self {
        let mut new = Self {
            values: PARAMS.map(|p| p.default),
            bands: Multiband::default(),
            oversampler: Default::default(),
            amount: OnePole::default(),
            drive: OnePole::default(),
            limiter: Limiter::default(),
            from: Default::default(),
            to: Default::default(),
        };
        new.limiter.set_param(ParamId(limiter::id::RELEASE), 0.05);
        new.set_bands();
        new
    }
}

impl Loudness {
    fn character(&self) -> &'static Character {
        let i = self.values[id::CHARACTER as usize].round().max(0.0) as usize;
        CHARACTERS.get(i).unwrap_or(&CHARACTERS[0])
    }

    /// Hands the settings on to the multiband dynamics.
    fn set_bands(&mut self) {
        let amount = self.values[id::AMOUNT as usize];
        let character = self.character();
        let mut set = |id: u64, v: f32| self.bands.set_param(ParamId(id), v);
        set(multiband::id::AMOUNT, amount);
        set(multiband::id::OUTPUT, amount * MAKEUP);
        set(multiband::id::ATTACK, 0.003);
        set(multiband::id::RELEASE, 0.15);
        for (band, gain) in (0..).zip(character.gains) {
            set(multiband::id::gain(band), amount * gain);
            set(multiband::id::ratio(band), character.ratio);
            set(multiband::id::lift_below(band), LIFT_BELOW);
            set(multiband::id::lift_ratio(band), LIFT_RATIO);
        }
        for (band, threshold) in (0..).zip(THRESHOLDS) {
            set(multiband::id::threshold(band), threshold);
        }
    }
}

impl AudioNode for Loudness {
    fn sleeps_in_silence(&self) -> bool {
        true
    }

    fn tail_frames(&self) -> usize {
        self.bands.tail_frames() + self.latency() as usize
    }

    fn num_inputs(&self) -> usize {
        2
    }

    fn num_outputs(&self) -> usize {
        2
    }

    fn prepare(&mut self, sample_rate: f32, max_block: usize) {
        self.bands.prepare(sample_rate, max_block);
        self.limiter.prepare(sample_rate, max_block);
        self.amount = OnePole::new(self.values[id::AMOUNT as usize], 20.0, sample_rate);
        self.drive = OnePole::new(self.character().drive, 20.0, sample_rate);
        self.from = [vec![0.0; max_block], vec![0.0; max_block]];
        self.to = self.from.clone();
    }

    fn process(&mut self, ctx: &ProcessContext, io: &mut AudioIo, _events: &[Event]) {
        let n = io.frames().min(self.from[0].len());
        for (ch, from) in self.from.iter_mut().enumerate() {
            from.iter_mut().zip(io.input(ch)).for_each(|(f, x)| *f = *x);
        }
        self.bands
            .process(ctx, &mut AudioIo::new(&self.from, &mut self.to, n), &[]);
        self.amount.set(self.values[id::AMOUNT as usize]);
        self.drive.set(self.character().drive);
        for i in 0..n {
            let (amount, drive) = (self.amount.next_value(), self.drive.next_value());
            let full = drive.tanh();
            for (ch, oversampler) in self.oversampler.iter_mut().enumerate() {
                if let Some(x) = self.to[ch].get_mut(i) {
                    // Quiet sound gets louder, full scale stays where it is.
                    *x = oversampler.process(*x, |v| v + ((v * drive).tanh() / full - v) * amount);
                }
            }
        }
        self.limiter
            .process(ctx, &mut AudioIo::new(&self.to, &mut self.from, n), &[]);
        for (ch, from) in self.from.iter().enumerate() {
            let out = io.output(ch).iter_mut();
            out.zip(from).for_each(|(o, y)| *o = *y);
        }
    }

    fn reset(&mut self) {
        self.bands.reset();
        self.oversampler.iter_mut().for_each(Oversampler2x::reset);
        self.limiter.reset();
    }

    fn latency(&self) -> u32 {
        LATENCY + self.limiter.latency()
    }

    fn params(&self) -> &[ParamInfo] {
        &PARAMS
    }

    fn set_param(&mut self, id: ParamId, value: f32) {
        store(&mut self.values, &PARAMS, id.0, value);
        self.set_bands();
    }
}
