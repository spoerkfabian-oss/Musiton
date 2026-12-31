//! Time shaper: a pattern of up to 16 steps, each with something to do to the time of the
//! sound (repeat it, stop it like a tape, play it backwards, scratch it …) and a level.
//!
//! Neighbouring steps with the same action are one long one: a tape stop over four steps
//! slows down over all of them. What is heard is always the sound of a moment ago, so every
//! action is only a delay that changes with the beat; it depends on nothing but the song
//! position. Jumps back to the live sound cross-fade *before* the grid line, so what starts
//! on the line stays sharp.

use musiton_core::ids::ParamId;
use musiton_core::params::ParamInfo;
use musiton_engine::node::{AudioIo, AudioNode, Event, ProcessContext};

use super::song_clock::{Beats, SongClock};
use crate::voices::Params;

/// Steps of a pattern at most.
pub const STEPS: usize = 16;

const STEP: &[&str] = &["1/32", "1/16", "1/8", "1/4"];
/// [`STEP`] in beats.
const STEP_BEATS: [f64; 4] = [0.125, 0.25, 0.5, 1.0];

/// What a step does (stored by index: only append).
const ACTIONS: &[&str] = &[
    "Play",
    "Repeat 1/8",
    "Repeat 1/16",
    "Repeat 1/16 triplet",
    "Repeat 1/32",
    "Tape stop",
    "Speed up",
    "Reverse",
    "Half speed",
    "Scratch",
];

#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Action {
    #[default]
    Play,
    /// The first part of this many beats plays live, then again and again.
    Repeat(f64),
    TapeStop,
    SpeedUp,
    Reverse,
    HalfSpeed,
    Scratch,
}

const ALL: [Action; ACTIONS.len()] = [
    Action::Play,
    Action::Repeat(0.5),
    Action::Repeat(0.25),
    Action::Repeat(1.0 / 6.0),
    Action::Repeat(0.125),
    Action::TapeStop,
    Action::SpeedUp,
    Action::Reverse,
    Action::HalfSpeed,
    Action::Scratch,
];

/// A scratch goes back and forth once in this many beats, and this far.
const SCRATCH_BEATS: f64 = 0.5;
const SCRATCH_DEPTH: f64 = 0.3;

impl Action {
    /// How far back (beats) the sound is taken from, `t` beats into a run of `len` beats.
    fn delay(self, t: f64, len: f64) -> f64 {
        match self {
            Action::Play => 0.0,
            Action::Repeat(cell) => (t / cell).floor() * cell,
            // The speed falls from 1 to 0.
            Action::TapeStop => t * t / (2.0 * len),
            // It rises from 0 to 2, so it has caught up at the end.
            Action::SpeedUp => t - t * t / len,
            Action::Reverse => 2.0 * t,
            Action::HalfSpeed => 0.5 * t,
            Action::Scratch => {
                let turn = (t / SCRATCH_BEATS * std::f64::consts::TAU).cos();
                SCRATCH_DEPTH * 0.5 * (1.0 - turn)
            }
        }
    }
}

/// Parameter ids.
#[allow(missing_docs)]
pub mod id {
    pub const STEP: u64 = 0;
    pub const STEPS: u64 = 1;
    pub const SMOOTH: u64 = 2;
    pub const MIX: u64 = 3;
    /// Action of the first step; the others follow.
    pub const ACTION: u64 = 4;
    /// Level of the first step; the others follow.
    pub const LEVEL: u64 = 20;
}

const COUNT: usize = 4 + 2 * STEPS;

const NAMES: [[&str; STEPS]; 2] = [
    [
        "Action 1",
        "Action 2",
        "Action 3",
        "Action 4",
        "Action 5",
        "Action 6",
        "Action 7",
        "Action 8",
        "Action 9",
        "Action 10",
        "Action 11",
        "Action 12",
        "Action 13",
        "Action 14",
        "Action 15",
        "Action 16",
    ],
    [
        "Level 1", "Level 2", "Level 3", "Level 4", "Level 5", "Level 6", "Level 7", "Level 8",
        "Level 9", "Level 10", "Level 11", "Level 12", "Level 13", "Level 14", "Level 15",
        "Level 16",
    ],
];

/// Parameters.
pub const PARAMS: [ParamInfo; COUNT] = {
    let mut all = [ParamInfo::choice(id::STEP, "Step", STEP, 1); COUNT];
    all[1] = ParamInfo::new(id::STEPS, "Steps", 1.0, STEPS as f32, STEPS as f32).int();
    all[2] = ParamInfo::new(id::SMOOTH, "Smooth", 0.001, 0.2, 0.005)
        .log()
        .unit("s");
    all[3] = ParamInfo::new(id::MIX, "Mix", 0.0, 1.0, 1.0);
    let mut k = 0;
    while k < STEPS {
        let (action, level) = (id::ACTION + k as u64, id::LEVEL + k as u64);
        all[action as usize] = ParamInfo::choice(action, NAMES[0][k], ACTIONS, 0);
        all[level as usize] = ParamInfo::new(level, NAMES[1][k], 0.0, 1.0, 1.0);
        k += 1;
    }
    all
};

/// A preset from one letter per action (see the match) and one digit per level.
const fn pattern(
    step: f32,
    smooth: f32,
    actions: &[u8; STEPS],
    levels: &[u8; STEPS],
) -> [(u64, f32); 2 + 2 * STEPS] {
    let mut out = [(id::STEP, step); 2 + 2 * STEPS];
    out[1] = (id::SMOOTH, smooth);
    let mut k = 0;
    while k < STEPS {
        let action = match actions[k] {
            b'8' => 1.0,
            b'6' => 2.0,
            b't' => 3.0,
            b'3' => 4.0,
            b's' => 5.0,
            b'u' => 6.0,
            b'r' => 7.0,
            b'h' => 8.0,
            b'c' => 9.0,
            _ => 0.0,
        };
        out[2 + k] = (id::ACTION + k as u64, action);
        let level = (levels[k] - b'0') as f32 / 9.0;
        out[2 + STEPS + k] = (id::LEVEL + k as u64, level);
        k += 1;
    }
    out
}

const FULL: &[u8; STEPS] = b"9999999999999999";

/// Factory presets.
pub const PRESETS: super::presets::Presets = &[
    (
        "Tape stop, last beat",
        &pattern(1.0, 0.005, b"............ssss", FULL),
    ),
    (
        "Stutter, last beat",
        &pattern(1.0, 0.005, b"............6633", FULL),
    ),
    (
        "Roll into the drop",
        &pattern(2.0, 0.005, b"88888888666633tt", FULL),
    ),
    ("Half time", &pattern(2.0, 0.005, b"hhhhhhhhhhhhhhhh", FULL)),
    (
        "Reverse answer",
        &pattern(1.0, 0.005, b"........rrrr....", FULL),
    ),
    (
        "Scratch fill",
        &pattern(1.0, 0.005, b"........cccc..uu", FULL),
    ),
    (
        "Trance gate",
        &pattern(1.0, 0.005, b"................", b"9090990990909909"),
    ),
    (
        "Pumping on the beat",
        &pattern(1.0, 0.06, b"................", b"0479047904790479"),
    ),
    (
        "Glitch bar",
        &pattern(1.0, 0.003, b"..33..rr..t.66ss", b"9999909999909999"),
    ),
    (
        "Long tape stop",
        &pattern(2.0, 0.005, b"........ssssssss", FULL),
    ),
];

/// Cross-fade before a jump, and after a change of the pattern (seconds).
const FADE_SECS: f64 = 0.003;
/// The oldest sound that can be played (seconds): the longest pattern backwards at 120 bpm.
const MEMORY_SECS: f64 = 16.0;

/// The pattern as it is set.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Pattern {
    /// Length of a step in beats, and how many there are.
    step: f64,
    steps: usize,
    actions: [Action; STEPS],
}

impl Pattern {
    fn of(p: &Params<COUNT>) -> Self {
        Self {
            step: STEP_BEATS.get(p.index(id::STEP)).copied().unwrap_or(0.25),
            steps: p.index(id::STEPS).clamp(1, STEPS),
            actions: std::array::from_fn(|k| {
                let action = ALL.get(p.index(id::ACTION + k as u64));
                action.copied().unwrap_or_default()
            }),
        }
    }

    fn action(&self, k: usize) -> Action {
        self.actions.get(k).copied().unwrap_or_default()
    }

    /// The steps around `k` with the same action: first one and the one after the last.
    fn run(&self, k: usize) -> (usize, usize) {
        let same = |j: &usize| self.action(*j) == self.action(k);
        let before = (0..k).rev().take_while(same).count();
        let after = (k..self.steps).take_while(same).count();
        (k - before, k + after)
    }

    /// At `beat`: the step, the beats left in it, the delay in beats, and the beats left
    /// until the delay jumps with the delay after that.
    fn at(&self, beat: f64) -> Moment {
        let total = self.step * self.steps as f64;
        let pos = beat.rem_euclid(total);
        let k = ((pos / self.step) as usize).min(self.steps - 1);
        let left = ((k + 1) as f64 * self.step - pos).max(0.0);
        let action = self.action(k);
        let mut now = Moment {
            step: k,
            left,
            delay: 0.0,
            cell: None,
            jump: f64::INFINITY,
            after: 0.0,
        };
        if action == Action::Play {
            return now;
        }
        let (first, end) = self.run(k);
        let len = (end - first) as f64 * self.step;
        let t = (pos - first as f64 * self.step).clamp(0.0, len);
        now.delay = action.delay(t, len);
        now.jump = len - t;
        if let Action::Repeat(cell) = action {
            now.cell = Some(t - now.delay);
            let next = ((t / cell).floor() + 1.0) * cell;
            if next < len - 1e-9 {
                now.jump = next - t;
                now.after = next;
            }
        }
        now
    }
}

struct Moment {
    step: usize,
    left: f64,
    delay: f64,
    /// Beats since this repeat began.
    cell: Option<f64>,
    jump: f64,
    after: f64,
}

/// Hides the step where the pattern was changed or the song jumped: the difference to what
/// was heard last fades out.
#[derive(Debug, Clone, Copy, Default)]
struct Bridge {
    step: [f32; 2],
    left: u32,
}

/// The time shaper effect.
#[derive(Debug)]
pub struct TimeShaper {
    p: Params<COUNT>,
    sample_rate: f32,
    clock: SongClock,
    pattern: Pattern,
    /// The last seconds of the input: where the newest sample is, and how many are from
    /// this playback.
    memory: [Vec<f32>; 2],
    newest: usize,
    valid: usize,
    was_playing: bool,
    /// Beat the next sample should have.
    expected: Option<f64>,
    /// The last sample, and whether it was the untouched live sound.
    last: [f32; 2],
    was_live: bool,
    jumped: bool,
    bridge: Bridge,
    fade: u32,
}

impl Default for TimeShaper {
    fn default() -> Self {
        Self {
            p: Params::new(&PARAMS),
            sample_rate: 48_000.0,
            clock: SongClock::default(),
            pattern: Pattern::default(),
            memory: Default::default(),
            newest: 0,
            valid: 0,
            was_playing: false,
            expected: None,
            last: [0.0; 2],
            was_live: true,
            jumped: false,
            bridge: Bridge::default(),
            fade: 1,
        }
    }
}

impl TimeShaper {
    fn push(&mut self, x: [f32; 2]) {
        let len = self.memory[0].len();
        self.newest = if self.newest + 1 >= len {
            0
        } else {
            self.newest + 1
        };
        for (m, x) in self.memory.iter_mut().zip(x) {
            if let Some(slot) = m.get_mut(self.newest) {
                *slot = x;
            }
        }
        self.valid = (self.valid + 1).min(len);
    }

    /// The input `delay` samples ago (cubic interpolation; silence from before the start).
    #[inline]
    fn read(&self, delay: f64) -> [f32; 2] {
        let delay = delay.max(0.0);
        let back = delay.ceil() as usize;
        let t = (back as f64 - delay) as f32;
        let len = self.memory[0].len();
        // The memory ends softly.
        let gain = ((len as f64 - 4.0 - delay) / f64::from(self.fade)).clamp(0.0, 1.0) as f32;
        [0, 1].map(|ch| {
            // The sample `back - k` samples ago.
            let at = |k: isize| {
                let ago = back.saturating_add_signed(-k);
                if ago >= self.valid {
                    return 0.0;
                }
                let i = if ago <= self.newest {
                    self.newest - ago
                } else {
                    self.newest + len - ago
                };
                self.memory[ch].get(i).copied().unwrap_or(0.0)
            };
            let y1 = at(0);
            if t == 0.0 {
                return y1 * gain;
            }
            let (y0, y2, y3) = (at(-1), at(1), at(2));
            let a = -0.5 * y0 + 1.5 * y1 - 1.5 * y2 + 0.5 * y3;
            let b = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
            let c = -0.5 * y0 + 0.5 * y2;
            (((a * t + b) * t + c) * t + y1) * gain
        })
    }

    fn level(&self, step: usize) -> f32 {
        self.p.get(id::LEVEL + step as u64)
    }

    /// The sound at `beat`, where a beat has about `len` samples.
    fn sound(&mut self, beats: &Beats, beat: f64, len: f64) -> [f32; 2] {
        let now = self.pattern.at(beat);
        // `delay` in samples. A repeat that began at beat `cell` was a whole number of them
        // late then, so at a steady tempo it is an exact copy.
        let samples = |delay: f64, cell: Option<f64>| {
            if delay <= 0.0 {
                return 0.0;
            }
            let whole = cell.map_or(0.0, |cell| {
                let exact = beats.samples(cell - delay, cell);
                // Not at .5, where rounding would flip to and fro.
                (exact - 0.01).round() - exact
            });
            (beats.samples(beat - delay, beat) + whole).max(0.0)
        };
        let delay = samples(now.delay, now.cell.map(|t| beat - t));
        let mut y = self.read(delay);
        let fade = f64::from(self.fade);
        let left = now.jump * len;
        if left < fade {
            let share = (1.0 - left / fade) as f32;
            let cell = now.cell.map(|_| beat + now.jump);
            let next = self.read(samples(now.after, cell));
            for (y, n) in y.iter_mut().zip(next) {
                *y += (n - *y) * share;
            }
        }
        // The level moves to the next step's just before that begins.
        let mut level = self.level(now.step);
        let step = self.pattern.step * len;
        let glide = (f64::from(self.p.get(id::SMOOTH) * self.sample_rate)).clamp(1.0, step);
        let left = now.left * len;
        if left < glide {
            let next = self.level((now.step + 1) % self.pattern.steps.max(1));
            level += (next - level) * (1.0 - left / glide) as f32;
        }
        y = y.map(|y| y * level);
        let live = delay == 0.0 && now.jump * len >= fade && level == 1.0;
        // Between live and live there is nothing to hide.
        if std::mem::take(&mut self.jumped) && !(live && self.was_live) {
            self.bridge = Bridge {
                step: [self.last[0] - y[0], self.last[1] - y[1]],
                left: self.fade,
            };
        }
        self.was_live = live;
        if self.bridge.left > 0 {
            let share = self.bridge.left as f32 / self.fade as f32;
            self.bridge.left -= 1;
            for (y, step) in y.iter_mut().zip(self.bridge.step) {
                *y += step * share;
            }
        }
        self.last = y;
        y
    }
}

impl AudioNode for TimeShaper {
    fn num_inputs(&self) -> usize {
        2
    }

    fn num_outputs(&self) -> usize {
        2
    }

    fn prepare(&mut self, sample_rate: f32, _max_block: usize) {
        self.sample_rate = sample_rate;
        self.p.prepare(sample_rate);
        let rate = f64::from(sample_rate);
        self.fade = ((FADE_SECS * rate) as u32).max(1);
        let len = (MEMORY_SECS * rate) as usize + 4;
        self.memory = [vec![0.0; len], vec![0.0; len]];
        self.reset();
    }

    fn process(&mut self, ctx: &ProcessContext, io: &mut AudioIo, _events: &[Event]) {
        let n = io.frames();
        if ctx.playing && !self.was_playing {
            // Nothing from before the start is heard again.
            self.valid = 0;
            self.expected = None;
            self.bridge.left = 0;
            (self.last, self.was_live) = ([0.0; 2], true);
        }
        self.was_playing = ctx.playing;
        let pattern = Pattern::of(&self.p);
        if pattern != self.pattern {
            self.pattern = pattern;
            self.jumped = true;
        }
        let mut beats = self.clock.block(ctx, n);
        for i in 0..n {
            self.p.tick();
            let x = [0, 1].map(|ch| io.input(ch).get(i).copied().unwrap_or(0.0));
            self.push(x);
            let beat = beats.at(i);
            let per_sample = beats.per_sample().max(1e-9);
            if self
                .expected
                .is_some_and(|e| (e - beat).abs() > 4.0 * per_sample)
            {
                self.jumped = true;
            }
            self.expected = Some(beat + per_sample);
            let wet = self.sound(&beats, beat, 1.0 / per_sample);
            let mix = self.p.get(id::MIX);
            for ch in 0..2 {
                if let Some(o) = io.output(ch).get_mut(i) {
                    *o = x[ch] + (wet[ch] - x[ch]) * mix;
                }
            }
        }
    }

    fn reset(&mut self) {
        self.clock.reset();
        self.pattern = Pattern::of(&self.p);
        self.valid = 0;
        self.was_playing = false;
        self.expected = None;
        self.last = [0.0; 2];
        self.was_live = true;
        self.jumped = false;
        self.bridge = Bridge::default();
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
    use musiton_core::{MeterSegment, TempoMap, TempoPoint, Tick};

    fn set(actions: &[u8; STEPS]) -> Pattern {
        let mut p = Params::new(&PARAMS);
        for (id, v) in pattern(1.0, 0.005, actions, FULL) {
            p.set(ParamId(id), v);
        }
        Pattern::of(&p)
    }

    #[test]
    fn neighbouring_steps_with_one_action_are_one_long_one() {
        let p = set(b"....ssss66r.....");
        assert_eq!((p.run(5), p.run(9), p.run(10)), ((4, 8), (8, 10), (10, 11)));
        // The tape stands still at the end: half a beat behind, over one beat.
        assert!((p.at(1.999_999).delay - 0.5).abs() < 1e-3);
        assert_eq!(p.at(2.0).delay, 0.0);
        // The second sixteenth repeats the first; then the live sound is back.
        assert_eq!(p.at(2.3).delay, 0.25);
        assert_eq!(p.at(2.8).delay, 0.0);
        // The pattern starts again after a bar.
        assert_eq!(p.at(4.0 + 2.3).delay, p.at(2.3).delay);
    }

    /// A 110 Hz tone through the preset `name` in a song with `tempo`.
    fn render(name: &str, tempo: Vec<TempoPoint>, secs: usize, block: usize) -> Vec<f32> {
        const SR: f32 = 48_000.0;
        let mut fx = TimeShaper::default();
        let (_, values) = PRESETS.iter().find(|(n, _)| *n == name).unwrap();
        for &(id, v) in *values {
            fx.set_param(ParamId(id), v);
        }
        fx.prepare(SR, block);
        let tempo = TempoMap::from(tempo);
        let mut out = Vec::new();
        while out.len() < secs * SR as usize {
            let tone =
                |i| 0.5 * ((out.len() + i) as f32 * 110.0 / SR * std::f32::consts::TAU).sin();
            let ins = vec![(0..block).map(tone).collect::<Vec<f32>>(); 2];
            let mut outs = vec![vec![0.0; block]; 2];
            let ctx = ProcessContext {
                sample_rate: SR,
                frames: block,
                playing: true,
                sample_pos: out.len() as u64,
                tempo: &tempo,
                meter: MeterSegment::default(),
                key: None,
                metronome: None,
                inputs: &[],
                recording: false,
                punch: None,
                live_midi: &[],
            };
            fx.process(&ctx, &mut AudioIo::new(&ins, &mut outs, block), &[]);
            out.extend_from_slice(&outs[0]);
        }
        out.truncate(secs * SR as usize);
        out
    }

    fn steepest(x: &[f32]) -> f32 {
        x.windows(2).fold(0.0, |m, w| m.max((w[1] - w[0]).abs()))
    }

    #[test]
    fn a_change_of_tempo_does_not_click() {
        let at = |beat: i64, bpm| TempoPoint::step(Tick(beat * musiton_core::PPQ), bpm);
        let step = vec![at(0, 120.0), at(6, 90.0)];
        let ramp = vec![
            TempoPoint {
                ramp: true,
                ..at(0, 120.0)
            },
            at(8, 180.0),
        ];
        for tempo in [step, ramp] {
            for name in ["Half time", "Roll into the drop", "Long tape stop"] {
                let x = render(name, tempo.clone(), 5, 256);
                // The tone itself moves by 0.0072.
                assert!(steepest(&x) < 0.03, "{name}: {}", steepest(&x));
                assert_eq!(x, render(name, tempo.clone(), 5, 61), "{name}");
            }
        }
    }

    #[test]
    fn a_pattern_longer_than_the_memory_ends_softly() {
        let slow = vec![TempoPoint::step(Tick(0), 20.0)];
        let x = render("Half time", slow, 40, 480);
        assert!(steepest(&x) < 0.03, "{}", steepest(&x));
    }

    #[test]
    fn no_action_needs_sound_that_has_not_been_heard_yet() {
        for (action, name) in ALL.iter().zip(ACTIONS) {
            for len in [0.125, 0.25, 1.0, 16.0] {
                for i in 0..=1_000 {
                    let t = len * f64::from(i) / 1_000.0;
                    let d = action.delay(t, len);
                    assert!(d >= -1e-12, "{name}: {d} at {t} of {len}");
                }
            }
        }
    }
}
