//! Convolution reverb: plays the sound in a room by its impulse response, one of the
//! computed rooms or a recording of the user's.

use std::sync::Arc;

use musiton_core::audio::AudioData;
use musiton_core::ids::ParamId;
use musiton_core::params::ParamInfo;
use musiton_dsp::convolve::Convolver;
use musiton_dsp::delay::DelayLine;
use musiton_dsp::smooth::OnePole;
use musiton_engine::node::{AudioIo, AudioNode, Event, ProcessContext};

use super::rooms::{self, Source};
use super::store;

/// Longest pre-delay (seconds).
const MAX_PREDELAY: f32 = 0.25;

/// Parameter ids.
#[allow(missing_docs)]
pub mod id {
    pub const ROOM: u64 = 0;
    pub const LENGTH: u64 = 1;
    pub const PREDELAY: u64 = 2;
    pub const LOW_CUT: u64 = 3;
    pub const HIGH_CUT: u64 = 4;
    pub const WIDTH: u64 = 5;
    pub const MIX: u64 = 6;
}

/// Parameters that choose the impulse response. They count when the device is prepared: a
/// change needs a new instance, because a response takes too long to compute on the audio
/// thread.
pub const FIXED: [u64; 2] = [id::ROOM, id::LENGTH];

const LENGTHS: &[&str] = &["Full", "3/4", "1/2", "1/4", "1/8"];
const SHARES: [f32; LENGTHS.len()] = [1.0, 0.75, 0.5, 0.25, 0.125];

/// Parameters.
pub const PARAMS: [ParamInfo; 7] = [
    ParamInfo::choice(id::ROOM, "Room", rooms::NAMES, 3),
    ParamInfo::choice(id::LENGTH, "Length", LENGTHS, 0),
    ParamInfo::new(id::PREDELAY, "Pre-delay", 0.0, MAX_PREDELAY, 0.0).unit("s"),
    ParamInfo::new(id::LOW_CUT, "Low cut", 20.0, 1_000.0, 100.0)
        .log()
        .unit("Hz"),
    ParamInfo::new(id::HIGH_CUT, "High cut", 1_000.0, 20_000.0, 12_000.0)
        .log()
        .unit("Hz"),
    ParamInfo::new(id::WIDTH, "Width", 0.0, 1.0, 1.0),
    ParamInfo::new(id::MIX, "Mix", 0.0, 1.0, 0.25),
];

/// Factory presets.
pub const PRESETS: super::presets::Presets = &[
    ("Drum room", &[(id::ROOM, 0.0), (id::MIX, 0.3)]),
    ("Studio air", &[(id::ROOM, 1.0), (id::MIX, 0.2)]),
    (
        "Vocal chamber",
        &[
            (id::ROOM, 2.0),
            (id::PREDELAY, 0.03),
            (id::LOW_CUT, 250.0),
            (id::HIGH_CUT, 8_000.0),
            (id::MIX, 0.22),
        ],
    ),
    ("Orchestra hall", &[(id::ROOM, 3.0), (id::MIX, 0.35)]),
    (
        "Church choir",
        &[(id::ROOM, 4.0), (id::PREDELAY, 0.02), (id::MIX, 0.4)],
    ),
    (
        "Endless cathedral",
        &[(id::ROOM, 5.0), (id::LOW_CUT, 200.0), (id::MIX, 0.5)],
    ),
    (
        "Snare plate",
        &[
            (id::ROOM, 6.0),
            (id::LENGTH, 2.0),
            (id::LOW_CUT, 300.0),
            (id::MIX, 0.3),
        ],
    ),
    ("Surf spring", &[(id::ROOM, 7.0), (id::MIX, 0.35)]),
    (
        "Out of a radio",
        &[(id::ROOM, 8.0), (id::WIDTH, 0.0), (id::MIX, 1.0)],
    ),
    (
        "Backwards swell",
        &[(id::ROOM, 9.0), (id::LOW_CUT, 200.0), (id::MIX, 0.5)],
    ),
];

/// Two one-pole filters in a row (12 dB per octave), for one channel.
#[derive(Debug, Clone, Copy, Default)]
struct Slope([f32; 2]);

impl Slope {
    /// What lies below the corner frequency of `coef`.
    #[inline]
    fn low(&mut self, x: f32, coef: f32) -> f32 {
        self.0.iter_mut().fold(x, |x, state| {
            *state = musiton_dsp::no_denormal(*state + (x - *state) * coef);
            *state
        })
    }

    /// What lies above it.
    #[inline]
    fn high(&mut self, x: f32, coef: f32) -> f32 {
        self.0.iter_mut().fold(x, |x, state| {
            *state = musiton_dsp::no_denormal(*state + (x - *state) * coef);
            x - *state
        })
    }
}

/// Seconds a change of the pre-delay takes.
const FADE: f32 = 0.03;

/// The pre-delay: a new one fades in over the old one, because a delay that slides from one
/// to the other would bend the pitch.
#[derive(Debug, Clone, Copy, Default)]
struct PreDelay {
    /// Delays in samples.
    from: f32,
    to: f32,
    /// How far the fade is (1 = done), and its step per sample.
    fade: f32,
    step: f32,
}

impl PreDelay {
    fn new(delay: f32, sample_rate: f32) -> Self {
        Self {
            from: delay,
            to: delay,
            fade: 1.0,
            step: 1.0 / (FADE * sample_rate),
        }
    }

    /// Moves on by a sample; `wanted` is the delay the knob asks for.
    #[inline]
    fn tick(&mut self, wanted: f32) {
        if self.fade < 1.0 {
            self.fade = (self.fade + self.step).min(1.0);
        } else if self.to != wanted {
            (self.from, self.to, self.fade) = (self.to, wanted, 0.0);
        }
    }

    #[inline]
    fn read(&self, line: &DelayLine) -> f32 {
        let new = line.read(self.to);
        if self.fade >= 1.0 {
            return new;
        }
        let old = line.read(self.from);
        old + (new - old) * self.fade
    }
}

/// The convolution reverb.
#[derive(Debug, Default)]
pub struct Convolution {
    values: [f32; PARAMS.len()],
    own: Option<Arc<AudioData>>,
    convolver: Option<Convolver>,
    pre: [DelayLine; 2],
    low_cut: [Slope; 2],
    high_cut: [Slope; 2],
    sample_rate: f32,
    predelay: PreDelay,
    /// Coefficients of the two filters.
    low: OnePole,
    high: OnePole,
    width: OnePole,
    mix: OnePole,
}

impl Convolution {
    /// With default values; `own` = a recording to play instead of the chosen room.
    pub fn new(own: Option<Arc<AudioData>>) -> Self {
        Self {
            values: PARAMS.map(|p| p.default),
            own,
            ..Self::default()
        }
    }

    fn v(&self, id: u64) -> f32 {
        self.values.get(id as usize).copied().unwrap_or(0.0)
    }

    /// Filter coefficient for the corner frequency in parameter `id`.
    fn coef(&self, id: u64) -> f32 {
        1.0 - (-std::f32::consts::TAU * self.v(id) / self.sample_rate).exp()
    }
}

impl AudioNode for Convolution {
    fn sleeps_in_silence(&self) -> bool {
        true
    }

    fn tail_frames(&self) -> usize {
        let response = self.convolver.as_ref().map_or(0, Convolver::frames);
        response + (self.v(id::PREDELAY) * self.sample_rate) as usize
    }

    fn num_inputs(&self) -> usize {
        2
    }

    fn num_outputs(&self) -> usize {
        2
    }

    fn prepare(&mut self, sample_rate: f32, _max_block: usize) {
        self.sample_rate = sample_rate;
        let source = match &self.own {
            Some(audio) => Source::Own(audio.clone()),
            None => Source::Room(self.v(id::ROOM).round().max(0.0) as usize),
        };
        let share = SHARES.get(self.v(id::LENGTH).round().max(0.0) as usize);
        let kernel = rooms::kernel(&source, share.copied().unwrap_or(1.0), sample_rate);
        self.convolver = Some(Convolver::new(kernel));
        let longest = (MAX_PREDELAY * sample_rate) as usize + 4;
        self.pre = [DelayLine::new(longest), DelayLine::new(longest)];
        self.predelay = PreDelay::new(self.v(id::PREDELAY) * sample_rate, sample_rate);
        self.low = OnePole::new(self.coef(id::LOW_CUT), 20.0, sample_rate);
        self.high = OnePole::new(self.coef(id::HIGH_CUT), 20.0, sample_rate);
        self.width = OnePole::new(self.v(id::WIDTH), 20.0, sample_rate);
        self.mix = OnePole::new(self.v(id::MIX), 20.0, sample_rate);
        self.reset();
    }

    fn process(&mut self, _ctx: &ProcessContext, io: &mut AudioIo, _events: &[Event]) {
        let wanted = self.v(id::PREDELAY) * self.sample_rate;
        self.low.set(self.coef(id::LOW_CUT));
        self.high.set(self.coef(id::HIGH_CUT));
        self.width.set(self.v(id::WIDTH));
        self.mix.set(self.v(id::MIX));
        let Some(convolver) = &mut self.convolver else {
            return;
        };
        for i in 0..io.frames() {
            let x = [0, 1].map(|ch| io.input(ch).get(i).copied().unwrap_or(0.0));
            self.predelay.tick(wanted);
            let late = [0, 1].map(|ch| {
                self.pre[ch].push(x[ch]);
                self.predelay.read(&self.pre[ch])
            });
            let (low, high) = (self.low.next_value(), self.high.next_value());
            let wet = convolver.process(late);
            let wet = [0, 1].map(|ch| {
                let y = self.low_cut[ch].high(wet[ch], low);
                self.high_cut[ch].low(y, high)
            });
            let (width, mix) = (self.width.next_value(), self.mix.next_value());
            let mid = 0.5 * (wet[0] + wet[1]);
            for ch in 0..2 {
                let wet = mid + (wet[ch] - mid) * width;
                if let Some(o) = io.output(ch).get_mut(i) {
                    *o = x[ch] * (1.0 - mix) + wet * mix;
                }
            }
        }
    }

    fn reset(&mut self) {
        if let Some(c) = &mut self.convolver {
            c.reset();
        }
        self.pre.iter_mut().for_each(DelayLine::clear);
        self.low_cut = Default::default();
        self.high_cut = Default::default();
    }

    fn params(&self) -> &[ParamInfo] {
        &PARAMS
    }

    fn set_param(&mut self, id: ParamId, value: f32) {
        store(&mut self.values, &PARAMS, id.0, value);
    }
}
