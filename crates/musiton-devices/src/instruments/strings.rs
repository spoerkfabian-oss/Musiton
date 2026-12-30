//! String ensemble: two detuned saws per voice in two registers (8' and 4'), slow
//! envelopes, a tone filter and a three-line ensemble chorus that makes the sound wide and
//! lush. For a more real section: vibrato that sets in after the attack (each note at its
//! own rate), bow noise that follows the bowing, a bow that gets brighter as it digs in,
//! and the resonances of a wooden body.

use musiton_core::ids::ParamId;
use musiton_core::params::ParamInfo;
use musiton_dsp::biquad::{BandType, Biquad, Coefs};
use musiton_dsp::delay::DelayLine;
use musiton_dsp::env::Adsr;
use musiton_dsp::filter::{FilterMode, Svf};
use musiton_dsp::osc::{sin_turns, BlepOsc, Noise, Wave};
use musiton_engine::node::{AudioIo, AudioNode, Event, ProcessContext};

use crate::shade::Shade;
use crate::voices::{
    advance_phase, handle_event, note_hz, split_block, Drift, Params, Tune, Voice, Voices,
};

/// Number of voices.
const VOICES: usize = 16;
/// Output headroom.
const HEADROOM: f32 = 0.12;
/// Base delay of the ensemble lines (seconds) and the most they move.
const CHORUS_BASE: f32 = 0.007;
const CHORUS_DEPTH: f32 = 0.004;

/// Parameter ids.
#[allow(missing_docs)]
pub mod id {
    pub const LOW: u64 = 0;
    pub const HIGH: u64 = 1;
    pub const DETUNE: u64 = 2;
    pub const ATTACK: u64 = 3;
    pub const RELEASE: u64 = 4;
    pub const TONE: u64 = 5;
    pub const ENSEMBLE: u64 = 6;
    pub const VELOCITY: u64 = 7;
    pub const VOLUME: u64 = 8;
    pub const DRIFT: u64 = 9;
    pub const VIBRATO: u64 = 10;
    pub const BOW: u64 = 11;
    pub const BODY: u64 = 12;
}

/// Body resonances of a wooden string instrument: (Hz, dB, Q).
const BODY: [(f32, f32, f32); 3] = [(280.0, 4.0, 2.0), (550.0, 3.0, 2.0), (2_800.0, 5.0, 1.0)];
/// Vibrato: depth in semitones at full setting, onset delay and fade-in (s).
const VIBRATO_ST: f32 = 0.15;
const VIBRATO_DELAY: f32 = 0.25;
const VIBRATO_FADE: f32 = 0.5;

/// The titled boxes the knobs are drawn in.
const GROUPS: &[(&str, &[u64])] = &[
    (
        "Sections",
        &[id::LOW, id::HIGH, id::DETUNE, id::ENSEMBLE, id::DRIFT],
    ),
    ("Envelope", &[id::ATTACK, id::RELEASE]),
    ("Tone", &[id::TONE, id::VIBRATO, id::BOW, id::BODY]),
    ("Output", &[id::VELOCITY, id::VOLUME]),
];

/// All parameters (index = id).
pub const PARAMS: [ParamInfo; 13] = musiton_core::params::grouped(
    [
        ParamInfo::new(id::LOW, "8' (cello)", 0.0, 1.0, 1.0),
        ParamInfo::new(id::HIGH, "4' (violin)", 0.0, 1.0, 0.5),
        ParamInfo::new(id::DETUNE, "Detune", 0.0, 30.0, 8.0).unit("ct"),
        ParamInfo::new(id::ATTACK, "Attack", 0.005, 4.0, 0.4)
            .log()
            .unit("s"),
        ParamInfo::new(id::RELEASE, "Release", 0.02, 6.0, 1.2)
            .log()
            .unit("s"),
        ParamInfo::new(id::TONE, "Tone", 300.0, 16_000.0, 4_000.0)
            .log()
            .unit("Hz"),
        ParamInfo::new(id::ENSEMBLE, "Ensemble", 0.0, 1.0, 0.7),
        ParamInfo::new(id::VELOCITY, "Velocity", 0.0, 1.0, 0.3),
        ParamInfo::new(id::VOLUME, "Volume", 0.0, 1.0, 0.7),
        ParamInfo::new(id::DRIFT, "Analog drift", 0.0, 1.0, 0.3),
        ParamInfo::new(id::VIBRATO, "Vibrato", 0.0, 1.0, 0.35),
        ParamInfo::new(id::BOW, "Bow noise", 0.0, 1.0, 0.25),
        ParamInfo::new(id::BODY, "Body", 0.0, 1.0, 0.5),
    ],
    GROUPS,
);

#[derive(Debug, Clone)]
struct StringVoice {
    /// How far its pitch is moved.
    tune: Tune,
    /// Its pan and filter.
    shade: Shade,
    pitch: f32,
    vel: f32,
    /// Two saws at 8' and two at 4' (detuned pairs).
    osc: [BlepOsc; 4],
    env: Adsr,
    drift: Drift<4>,
    /// Seconds since the note started, vibrato phase (turns) and rate (Hz).
    age: f32,
    vib: f32,
    vib_rate: f32,
    /// The bow's brightness filter (one-pole) and the bow-noise band-pass state.
    lp: f32,
    bow_lp: f32,
    bow_hp: f32,
}

impl Default for StringVoice {
    fn default() -> Self {
        Self {
            tune: Tune::default(),
            shade: Shade::default(),
            pitch: 0.0,
            vel: 0.0,
            osc: std::array::from_fn(|i| BlepOsc::with_phase(i as f32 * 0.31)),
            env: Adsr::default(),
            drift: Drift::default(),
            age: 0.0,
            vib: 0.0,
            vib_rate: 5.5,
            lp: 0.0,
            bow_lp: 0.0,
            bow_hp: 0.0,
        }
    }
}

impl Voice for StringVoice {
    fn tune(&mut self) -> &mut Tune {
        &mut self.tune
    }

    fn shade(&mut self) -> &mut Shade {
        &mut self.shade
    }

    fn release(&mut self) {
        self.env.gate_off();
    }

    fn is_active(&self) -> bool {
        self.env.is_active()
    }
}

/// Tone, body and ensemble of one side.
#[derive(Debug, Default)]
struct Side {
    tone: Svf,
    body: [Biquad; 3],
    lines: [DelayLine; 3],
}

impl Side {
    /// Tone and body; the result also goes into the ensemble's lines.
    #[inline]
    fn next(&mut self, x: f32, body: f32) -> f32 {
        let mut x = self.tone.process(x, FilterMode::LowPass) * HEADROOM;
        if body > 0.0 {
            let mut y = x;
            for f in &mut self.body {
                y = f.process(y);
            }
            x += (y - x) * body;
        }
        for line in &mut self.lines {
            line.push(x);
        }
        x
    }

    /// Becomes the same as `other` (does not allocate).
    fn follow(&mut self, other: &Self) {
        self.tone = other.tone.clone();
        self.body = other.body.clone();
        for (l, o) in self.lines.iter_mut().zip(&other.lines) {
            l.copy_from(o);
        }
    }
}

/// The string ensemble node (no inputs, stereo out).
#[derive(Debug)]
pub struct Strings {
    p: Params<13>,
    voices: Voices<StringVoice>,
    sample_rate: f32,
    /// Left and right behind the voices. The right one only runs while a note has a pan of
    /// its own (`wide`); without one both would play the same.
    sides: [Side; 2],
    wide: bool,
    noise: Noise,
    /// Slow and fast chorus LFO phases (turns).
    slow: f32,
    fast: f32,
    /// Seeds each note's drift.
    notes: u32,
    /// Samples rendered (times the drift's new targets).
    counter: u32,
}

impl Default for Strings {
    fn default() -> Self {
        Self {
            p: Params::new(&PARAMS),
            voices: Voices::default(),
            sample_rate: 48_000.0,
            sides: Default::default(),
            wide: false,
            noise: Noise::default(),
            slow: 0.0,
            fast: 0.0,
            notes: 0,
            counter: 0,
        }
    }
}

impl Strings {
    fn note_on(&mut self, key: u8, vel: f32) {
        let sens = self.p.target(id::VELOCITY);
        let drift = self.p.target(id::DRIFT) > 0.0;
        self.notes = self.notes.wrapping_add(1);
        let seed = self.notes;
        if let Some(v) = self.voices.note_on(key) {
            v.pitch = f32::from(key);
            v.vel = 1.0 - sens + sens * vel;
            v.age = 0.0;
            // Every player has a slightly different vibrato.
            v.vib_rate = 5.0 + (seed.wrapping_mul(2_654_435_761) >> 24) as f32 / 255.0;
            if drift {
                v.drift.note(seed);
                // A silent voice starts at random phases (free-running oscillators).
                if v.env.level() < 1e-4 {
                    for o in &mut v.osc {
                        *o = BlepOsc::with_phase(v.drift.random() * 0.5 + 0.5);
                    }
                }
            }
            v.env.gate_on();
        }
    }

    fn render(&mut self, io: &mut AudioIo, from: usize, to: usize) {
        let sr = self.sample_rate;
        let gain = self.voices.controllers.gain();
        let (a, r) = (self.p.target(id::ATTACK), self.p.target(id::RELEASE));
        for v in self.voices.all() {
            v.env.set(a, 0.1, 1.0, r, sr);
        }
        let drift_k = 1.0 / (Drift::<4>::TIME * sr);
        for i in from..to {
            self.p.tick();
            let p = &self.p;
            let (low, high) = (p.get(id::LOW), p.get(id::HIGH));
            let d = p.get(id::DETUNE) / 200.0;
            let drift = p.get(id::DRIFT);
            let retarget = self.counter.is_multiple_of(Drift::<4>::STEP);
            // Filter coefficients every 8 samples of the device's own count, not of the block, so the
            // sound does not depend on the device's buffer size.
            let filter_update = self.counter.is_multiple_of(8);
            self.counter = self.counter.wrapping_add(1);
            let vibrato = p.get(id::VIBRATO);
            let bow = p.get(id::BOW);
            let mut sum = [0.0_f32; 2];
            let mut panned = false;
            for v in self.voices.active() {
                let e = v.env.next_value() * v.vel;
                v.age += 1.0 / sr;
                v.vib = (v.vib + v.vib_rate / sr).fract();
                let onset = ((v.age - VIBRATO_DELAY) / VIBRATO_FADE).clamp(0.0, 1.0);
                let vib = sin_turns(v.vib) * VIBRATO_ST * vibrato * onset;
                v.tune.tick();
                let pitch = v.pitch
                    + v.tune.now
                    + vib
                    + v.drift.wander(retarget, drift_k) * Drift::<4>::WANDER * drift;
                let mut s = 0.0;
                for (k, (o, sc)) in v.osc.iter_mut().zip(v.drift.scatter).enumerate() {
                    let octave = if k < 2 { 0.0 } else { 12.0 };
                    let detune = if k % 2 == 0 { -d } else { d } + sc * Drift::<4>::SCATTER * drift;
                    let level = if k < 2 { low } else { high };
                    let x = o.next_sample(Wave::Saw, note_hz(pitch + octave + detune) / sr);
                    s += x * level;
                }
                // Bow noise: band-passed around 3 kHz, as loud as the bowing.
                let n = self.noise.next_sample();
                v.bow_lp += (n - v.bow_lp) * 0.35;
                v.bow_hp += (v.bow_lp - v.bow_hp) * 0.05;
                s += (v.bow_lp - v.bow_hp) * bow * 0.6;
                // The bow digs in: brighter as the note swells, and with a harder attack.
                let bright = 0.15 + 0.85 * (e / v.vel.max(1e-3)).min(1.0) * (0.5 + 0.5 * v.vel);
                v.lp += (s - v.lp) * bright;
                let y = v.lp * e;
                for (s, y) in sum.iter_mut().zip(v.shade.stereo([y, y], sr)) {
                    *s += y;
                }
                panned |= v.shade.is_panned();
            }
            let [left, right] = &mut self.sides;
            if panned && !self.wide {
                right.follow(left);
                self.wide = true;
            }
            if filter_update {
                left.tone.set(p.get(id::TONE), 0.1, sr);
                right.tone.set_like(&left.tone);
            }
            let body = p.get(id::BODY);
            let x = left.next(sum[0], body);
            let (x_r, lines_r) = if self.wide {
                (right.next(sum[1], body), &right.lines)
            } else {
                (x, &left.lines)
            };
            // Ensemble: three delay lines swept by a slow and a fast LFO, 120° apart.
            self.slow = (self.slow + 0.6 / sr).fract();
            self.fast = (self.fast + 5.8 / sr).fract();
            let depth = p.get(id::ENSEMBLE);
            let tap = |k: usize, lines: &[DelayLine; 3]| {
                let off = k as f32 / 3.0;
                let m = 0.8 * sin_turns(self.slow + off) + 0.2 * sin_turns(self.fast + off);
                let at = (CHORUS_BASE + CHORUS_DEPTH * depth * m) * sr;
                lines.get(k).map_or(0.0, |l| l.read(at))
            };
            let middle = tap(1, &left.lines);
            let middle_r = if self.wide { tap(1, lines_r) } else { middle };
            let wet_l = (tap(0, &left.lines) + 0.5 * middle) / 1.5;
            let wet_r = (tap(2, lines_r) + 0.5 * middle_r) / 1.5;
            let k = p.get(id::VOLUME) * gain;
            let out = [
                (x + (wet_l - x) * depth) * k,
                (x_r + (wet_r - x_r) * depth) * k,
            ];
            for (ch, y) in out.into_iter().enumerate() {
                if let Some(o) = io.output(ch).get_mut(i) {
                    *o = y;
                }
            }
        }
    }
}

impl AudioNode for Strings {
    fn is_idle(&self) -> bool {
        !self.voices.sounding()
    }

    fn skip(&mut self, ctx: &ProcessContext) {
        self.p.skip(ctx.frames);
        self.slow = advance_phase(self.slow, 0.6, ctx.frames, self.sample_rate);
        self.fast = advance_phase(self.fast, 5.8, ctx.frames, self.sample_rate);
        self.counter = self.counter.wrapping_add(ctx.frames as u32);
        let [left, _] = &mut self.sides;
        left.tone.set(self.p.get(id::TONE), 0.1, self.sample_rate);
        self.wide = false;
    }

    fn num_inputs(&self) -> usize {
        0
    }

    fn num_outputs(&self) -> usize {
        2
    }

    fn prepare(&mut self, sample_rate: f32, _max_block: usize) {
        self.sample_rate = sample_rate;
        self.p.prepare(sample_rate);
        self.voices.prepare(VOICES);
        let len = ((CHORUS_BASE + CHORUS_DEPTH) * sample_rate) as usize + 4;
        for side in &mut self.sides {
            for (f, &(hz, db, q)) in side.body.iter_mut().zip(&BODY) {
                f.set(Coefs::design(BandType::Bell, hz, db, q, sample_rate), false);
            }
            side.lines = std::array::from_fn(|_| DelayLine::new(len));
        }
    }

    fn process(&mut self, _ctx: &ProcessContext, io: &mut AudioIo, events: &[Event]) {
        let n = io.frames();
        split_block(
            self,
            n,
            events,
            |s, a, b| s.render(io, a, b),
            |s, e| {
                if let Some((key, vel)) = handle_event(&mut s.voices, &mut s.p, e) {
                    s.note_on(key, vel);
                }
            },
        );
    }

    fn reset(&mut self) {
        for v in self.voices.all() {
            *v = StringVoice::default();
        }
        for side in &mut self.sides {
            side.lines.iter_mut().for_each(DelayLine::clear);
            side.tone.reset();
            side.body.iter_mut().for_each(Biquad::reset);
        }
        self.wide = false;
    }

    fn params(&self) -> &[ParamInfo] {
        &PARAMS
    }

    fn set_param(&mut self, id: ParamId, value: f32) {
        self.p.set(id, value);
    }
}

/// Factory presets.
pub const PRESETS: &[(&str, &[(u64, f32)])] = &[
    ("Init", &[]),
    (
        "Lush strings",
        &[(id::ENSEMBLE, 1.0), (id::DETUNE, 12.0), (id::ATTACK, 0.8)],
    ),
    (
        "Dark pad",
        &[
            (id::HIGH, 0.0),
            (id::TONE, 1_200.0),
            (id::ATTACK, 1.5),
            (id::RELEASE, 2.5),
        ],
    ),
    (
        "Chamber strings",
        &[
            (id::LOW, 0.8),
            (id::HIGH, 0.6),
            (id::DETUNE, 5.0),
            (id::ENSEMBLE, 0.4),
            (id::TONE, 6_000.0),
            (id::VIBRATO, 0.5),
            (id::BOW, 0.4),
            (id::BODY, 0.9),
            (id::ATTACK, 0.25),
            (id::VELOCITY, 0.6),
        ],
    ),
    (
        "Solo cello",
        &[
            (id::LOW, 1.0),
            (id::HIGH, 0.0),
            (id::DETUNE, 2.0),
            (id::ENSEMBLE, 0.1),
            (id::TONE, 3_500.0),
            (id::VIBRATO, 0.7),
            (id::BOW, 0.5),
            (id::BODY, 1.0),
            (id::ATTACK, 0.18),
            (id::RELEASE, 0.5),
            (id::VELOCITY, 0.7),
        ],
    ),
    (
        "Marcato",
        &[
            (id::DETUNE, 6.0),
            (id::ATTACK, 0.02),
            (id::RELEASE, 0.25),
            (id::BOW, 0.5),
            (id::BODY, 0.8),
            (id::VIBRATO, 0.2),
            (id::VELOCITY, 0.8),
        ],
    ),
    (
        "String machine",
        &[
            (id::VIBRATO, 0.0),
            (id::BOW, 0.0),
            (id::BODY, 0.0),
            (id::ENSEMBLE, 1.0),
            (id::DETUNE, 10.0),
        ],
    ),
    (
        "Bright violins",
        &[
            (id::LOW, 0.3),
            (id::HIGH, 1.0),
            (id::TONE, 9_000.0),
            (id::ATTACK, 0.15),
        ],
    ),
];
