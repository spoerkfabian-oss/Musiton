//! Tremolo and auto pan: an LFO moves the volume, in both channels together (tremolo) or
//! against each other (auto pan, "Spread"). Synced to the song it sits on the beat grid;
//! free it runs at a rate in Hz.

use musiton_core::ids::ParamId;
use musiton_core::modulation::LfoShape;
use musiton_core::params::ParamInfo;
use musiton_engine::node::{AudioIo, AudioNode, Event, ProcessContext};

use super::song_clock::SongClock;
use crate::voices::Params;

const DIVISIONS: &[&str] = &[
    "1 bar",
    "1/2",
    "1/4",
    "1/8",
    "1/16",
    "1/32",
    "1/4 dotted",
    "1/8 dotted",
    "1/4 triplet",
    "1/8 triplet",
    "1/16 triplet",
    "2 bars",
    "4 bars",
];
/// [`DIVISIONS`]: length in beats, or (negative) in bars.
const LENGTHS: [f64; 13] = [
    -1.0,
    2.0,
    1.0,
    0.5,
    0.25,
    0.125,
    1.5,
    0.75,
    2.0 / 3.0,
    1.0 / 3.0,
    1.0 / 6.0,
    -2.0,
    -4.0,
];
/// Same order as [`LfoShape::ALL`].
const SHAPES: &[&str] = &["Sine", "Triangle", "Saw up", "Saw down", "Square", "Random"];

/// Parameter ids.
#[allow(missing_docs)]
pub mod id {
    pub const DEPTH: u64 = 0;
    pub const SYNC: u64 = 1;
    pub const DIVISION: u64 = 2;
    pub const RATE: u64 = 3;
    pub const SHAPE: u64 = 4;
    pub const SPREAD: u64 = 5;
    pub const PHASE: u64 = 6;
    pub const SMOOTH: u64 = 7;
}

/// Parameters.
pub const PARAMS: [ParamInfo; 8] = [
    ParamInfo::new(id::DEPTH, "Depth", 0.0, 1.0, 0.5),
    ParamInfo::toggle(id::SYNC, "Tempo sync", true),
    ParamInfo::choice(id::DIVISION, "Division", DIVISIONS, 3),
    ParamInfo::new(id::RATE, "Rate", 0.05, 20.0, 4.0)
        .log()
        .unit("Hz"),
    ParamInfo::choice(id::SHAPE, "Shape", SHAPES, 0),
    ParamInfo::new(id::SPREAD, "Spread", 0.0, 1.0, 0.0),
    ParamInfo::new(id::PHASE, "Phase", 0.0, 1.0, 0.0),
    ParamInfo::new(id::SMOOTH, "Smooth", 0.0, 1.0, 0.1),
];

/// Factory presets.
pub const PRESETS: super::presets::Presets = &[
    ("Gentle 1/8", &[(id::DEPTH, 0.4)]),
    (
        "Wide auto pan",
        &[(id::DEPTH, 0.8), (id::DIVISION, 0.0), (id::SPREAD, 1.0)],
    ),
    (
        "Trance gate 1/16",
        &[(id::DEPTH, 1.0), (id::DIVISION, 4.0), (id::SHAPE, 4.0)],
    ),
    (
        "E-piano stereo",
        &[(id::SYNC, 0.0), (id::RATE, 5.5), (id::SPREAD, 1.0)],
    ),
    (
        "Surf amp",
        &[(id::DEPTH, 0.6), (id::SYNC, 0.0), (id::RATE, 7.0)],
    ),
    (
        "Swell 1/4",
        &[(id::DEPTH, 0.8), (id::DIVISION, 2.0), (id::SHAPE, 2.0)],
    ),
    (
        "Random pan 1/8",
        &[
            (id::DEPTH, 0.7),
            (id::SHAPE, 5.0),
            (id::SPREAD, 1.0),
            (id::SMOOTH, 0.2),
        ],
    ),
    (
        "Hat movement",
        &[(id::DEPTH, 0.5), (id::DIVISION, 6.0), (id::SPREAD, 1.0)],
    ),
    (
        "Gate 1/8 triplet",
        &[(id::DEPTH, 1.0), (id::DIVISION, 9.0), (id::SHAPE, 4.0)],
    ),
    (
        "Slow drift pan",
        &[(id::DEPTH, 0.6), (id::DIVISION, 12.0), (id::SPREAD, 1.0)],
    ),
];

/// LFO value −1..1 of the left and the right channel at `phase` (cycles). Sine and
/// triangle start at their top, so the beat is loudest. `spread` 1 puts the right channel
/// half a cycle later; random values are mirrored instead, so they pan too.
fn waves(shape: LfoShape, phase: f64, spread: f32) -> [f32; 2] {
    let top = match shape {
        LfoShape::Sine | LfoShape::Triangle => 0.25,
        _ => 0.0,
    };
    let left = shape.value(phase + top);
    if spread <= 0.0 {
        return [left; 2];
    }
    let right = match shape {
        LfoShape::Random => left * (1.0 - 2.0 * spread),
        _ => shape.value(phase + top + 0.5 * f64::from(spread)),
    };
    [left, right]
}

/// The tremolo / auto pan effect.
#[derive(Debug)]
pub struct Tremolo {
    p: Params<8>,
    sample_rate: f32,
    clock: SongClock,
    /// Phase (cycles) of the free-running LFO.
    free: f64,
    was_playing: bool,
    /// Smoothed gain per channel; `None` = start at the first target.
    gain: Option<[f32; 2]>,
}

impl Default for Tremolo {
    fn default() -> Self {
        Self {
            p: Params::new(&PARAMS),
            sample_rate: 48_000.0,
            clock: SongClock::default(),
            free: 0.0,
            was_playing: false,
            gain: None,
        }
    }
}

impl Tremolo {
    /// The free LFO takes its phase from the song position where playback starts (so an
    /// export sounds like playback), then runs on: rate changes never jump.
    fn follow(&mut self, ctx: &ProcessContext) {
        if ctx.playing && !self.was_playing {
            let seconds = ctx.sample_pos as f64 / f64::from(self.sample_rate);
            self.free = (seconds * f64::from(self.p.target(id::RATE))).rem_euclid(1.0e6);
        }
        self.was_playing = ctx.playing;
    }

    /// Moves on by `n` samples and hands over the gains of each; also while asleep.
    fn run(&mut self, ctx: &ProcessContext, n: usize, mut each: impl FnMut(usize, [f32; 2])) {
        let sr = f64::from(self.sample_rate);
        self.follow(ctx);
        let mut beats = self.clock.block(ctx, n);
        let bar = f64::from(ctx.meter.sig.num.max(1)) * 4.0 / f64::from(ctx.meter.sig.den.max(1));
        let period = match LENGTHS.get(self.p.index(id::DIVISION)) {
            Some(bars) if *bars < 0.0 => -bars * bar,
            Some(beats) => *beats,
            None => 0.5,
        };
        let sync = self.p.target(id::SYNC) > 0.5;
        let shape = LfoShape::ALL
            .get(self.p.index(id::SHAPE))
            .copied()
            .unwrap_or_default();
        // Edges take 2–42 ms (three time constants), so squares and jumps do not click.
        let edge = 0.002 + 0.04 * self.p.target(id::SMOOTH);
        let glide = 1.0 - (-3.0 / (edge * self.sample_rate)).exp();
        for i in 0..n {
            self.p.tick();
            let position = if sync {
                beats.at(i) / period
            } else {
                self.free
            };
            self.free += f64::from(self.p.get(id::RATE)) / sr;
            let phase = position + f64::from(self.p.get(id::PHASE));
            let depth = self.p.get(id::DEPTH);
            let target =
                waves(shape, phase, self.p.get(id::SPREAD)).map(|w| 1.0 - depth * 0.5 * (1.0 - w));
            let gain = self.gain.get_or_insert(target);
            for ch in 0..2 {
                let next = gain[ch] + (target[ch] - gain[ch]) * glide;
                gain[ch] = if (next - target[ch]).abs() < 1e-6 {
                    target[ch]
                } else {
                    next
                };
            }
            each(i, *gain);
        }
    }
}

impl AudioNode for Tremolo {
    fn sleeps_in_silence(&self) -> bool {
        true
    }

    fn skip(&mut self, ctx: &ProcessContext) {
        self.run(ctx, ctx.frames, |_, _| {});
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
        self.reset();
    }

    fn process(&mut self, ctx: &ProcessContext, io: &mut AudioIo, _events: &[Event]) {
        let n = io.frames();
        self.run(ctx, n, |i, gain| {
            for (ch, gain) in gain.into_iter().enumerate() {
                let x = io.input(ch).get(i).copied().unwrap_or(0.0);
                if let Some(o) = io.output(ch).get_mut(i) {
                    *o = x * gain;
                }
            }
        });
    }

    fn reset(&mut self) {
        self.clock.reset();
        self.free = 0.0;
        self.was_playing = false;
        self.gain = None;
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
    use musiton_core::{MeterSegment, TempoMap, TempoPoint, Tick, TimeSig};

    /// The gain of both channels from song position `from` on (constant input 1).
    fn gains(
        params: &[(u64, f32)],
        tempo: &TempoMap,
        from: u64,
        frames: usize,
        block: usize,
    ) -> [Vec<f32>; 2] {
        let mut t = Tremolo::default();
        for &(id, v) in params {
            t.set_param(ParamId(id), v);
        }
        t.prepare(48_000.0, block);
        run(&mut t, tempo, from, frames, block)
    }

    fn run(
        t: &mut Tremolo,
        tempo: &TempoMap,
        from: u64,
        frames: usize,
        block: usize,
    ) -> [Vec<f32>; 2] {
        run_in(t, tempo, 4, from, frames, block)
    }

    /// [`run`] in `num`/4 time.
    fn run_in(
        t: &mut Tremolo,
        tempo: &TempoMap,
        num: u8,
        from: u64,
        frames: usize,
        block: usize,
    ) -> [Vec<f32>; 2] {
        let mut out = [Vec::new(), Vec::new()];
        while out[0].len() < frames {
            let n = block.min(frames - out[0].len());
            let ins = [vec![1.0; n], vec![1.0; n]];
            let mut outs = vec![vec![0.0; n]; 2];
            let ctx = ProcessContext {
                sample_rate: 48_000.0,
                frames: n,
                playing: true,
                sample_pos: from + out[0].len() as u64,
                tempo,
                meter: MeterSegment::constant(TimeSig::new(num, 4)),
                key: None,
                metronome: false,
                inputs: &[],
                recording: false,
                punch: None,
                live_midi: &[],
            };
            t.process(&ctx, &mut AudioIo::new(&ins, &mut outs, n), &[]);
            for ch in 0..2 {
                out[ch].extend_from_slice(&outs[ch]);
            }
        }
        out
    }

    fn step(x: &[f32]) -> f32 {
        x.windows(2).fold(0.0, |m, w| m.max((w[1] - w[0]).abs()))
    }

    #[test]
    fn it_is_loudest_on_the_beat_and_softest_between() {
        let tempo = TempoMap::constant(120.0);
        // Depth 1, 1/4: one cycle per beat (24 000 samples).
        let p = [(id::DEPTH, 1.0), (id::DIVISION, 2.0), (id::SMOOTH, 0.0)];
        let [l, r] = gains(&p, &tempo, 0, 48_000, 256);
        assert_eq!(l, r);
        assert!(l[0] > 0.999 && l[24_000] > 0.99, "{} {}", l[0], l[24_000]);
        assert!(l[12_000] < 0.01, "{}", l[12_000]);
        assert!(l.iter().all(|g| (0.0..=1.0).contains(g)));
        // Depth 0 leaves the sound alone.
        let [flat, _] = gains(&[(id::DEPTH, 0.0)], &tempo, 0, 4_800, 256);
        assert!(flat.iter().all(|g| *g == 1.0));
    }

    #[test]
    fn a_bar_follows_the_time_signature() {
        let mut t = Tremolo::default();
        t.set_param(ParamId(id::DEPTH), 1.0);
        t.set_param(ParamId(id::DIVISION), 0.0);
        t.prepare(48_000.0, 256);
        // 3/4 at 120 BPM: a bar is 72 000 samples.
        let [l, _] = run_in(&mut t, &TempoMap::constant(120.0), 3, 0, 100_000, 256);
        assert!(l[36_000] < 0.01 && l[72_000] > 0.99);
    }

    #[test]
    fn full_spread_moves_the_channels_against_each_other() {
        let tempo = TempoMap::constant(120.0);
        for shape in [0.0, 1.0, 4.0, 5.0] {
            let p = [
                (id::DEPTH, 1.0),
                (id::DIVISION, 2.0),
                (id::SHAPE, shape),
                (id::SPREAD, 1.0),
            ];
            let [l, r] = gains(&p, &tempo, 0, 96_000, 256);
            for i in (3_000..96_000).step_by(977) {
                assert!((l[i] + r[i] - 1.0).abs() < 0.02, "shape {shape} at {i}");
            }
        }
    }

    #[test]
    fn the_grid_ignores_block_size_start_and_tempo_ramps() {
        let mut ramp = TempoPoint::step(Tick(0), 90.0);
        ramp.ramp = true;
        let end = TempoPoint::step(Tick(7_680), 160.0);
        let tempo = TempoMap::from_points(vec![ramp, end]);
        for p in [
            &[(id::DEPTH, 1.0)][..],
            &[(id::SYNC, 0.0), (id::SHAPE, 5.0)],
        ] {
            let [a, _] = gains(p, &tempo, 0, 96_000, 256);
            assert_eq!(a, gains(p, &tempo, 0, 96_000, 61)[0]);
            // Started later, it soon does the same as in the full render.
            let [late, _] = gains(p, &tempo, 48_000, 48_000, 256);
            for i in (4_800..48_000).step_by(101) {
                assert!((a[48_000 + i] - late[i]).abs() < 1e-3, "{p:?} at {i}");
            }
        }
    }

    #[test]
    fn squares_and_rate_jumps_do_not_click() {
        let tempo = TempoMap::constant(120.0);
        let gate = [(id::DEPTH, 1.0), (id::SHAPE, 4.0), (id::SMOOTH, 0.0)];
        // A 2 ms edge, not a jump from 1 to 0.
        assert!(step(&gains(&gate, &tempo, 0, 48_000, 256)[0]) < 0.04);
        let mut t = Tremolo::default();
        t.set_param(ParamId(id::DEPTH), 1.0);
        t.set_param(ParamId(id::SYNC), 0.0);
        t.prepare(48_000.0, 256);
        let mut x = run(&mut t, &tempo, 0, 24_064, 256)[0].clone();
        t.set_param(ParamId(id::RATE), 11.0);
        x.extend_from_slice(&run(&mut t, &tempo, 24_064, 24_064, 256)[0]);
        assert!(step(&x) < 0.002, "{}", step(&x));
    }
}
