//! Beat repeat: at the end of every interval (a beat, a bar, 4 bars …) it catches a short
//! slice of the sound and repeats it on a grid: stutters, rolls and fills that always land
//! on the beat.
//!
//! The first grid cell of a repeat window plays live while it is recorded, the later cells
//! replay it. Every splice cross-fades *before* the grid line, using the few milliseconds
//! heard before the slice, so the attack on the line stays as sharp as the original.

use musiton_core::ids::ParamId;
use musiton_core::params::ParamInfo;
use musiton_core::{MeterSegment, PPQ};
use musiton_dsp::filter::{FilterMode, Svf};
use musiton_dsp::resample::cubic;
use musiton_engine::midi_fx::hash;
use musiton_engine::node::{AudioIo, AudioNode, Event, ProcessContext};

use crate::voices::Params;

const EVERY: &[&str] = &["1/4", "1/2", "1 bar", "2 bars", "4 bars", "8 bars"];
const LENGTHS: &[&str] = &["1/8", "1/4", "1/2", "3/4", "1 bar", "2 bars"];
const GRIDS: &[&str] = &[
    "1/4",
    "1/8",
    "1/16",
    "1/32",
    "1/64",
    "1/8 triplet",
    "1/16 triplet",
    "1/32 triplet",
];

/// A note value of the lists above.
#[derive(Clone, Copy)]
enum Span {
    Ticks(i64),
    Bars(i64),
}

impl Span {
    fn ticks(self, bar: i64) -> i64 {
        match self {
            Span::Ticks(t) => t,
            Span::Bars(n) => n * bar,
        }
    }
}

/// [`EVERY`] as lengths.
const EVERY_SPANS: [Span; 6] = [
    Span::Ticks(PPQ),
    Span::Ticks(2 * PPQ),
    Span::Bars(1),
    Span::Bars(2),
    Span::Bars(4),
    Span::Bars(8),
];
/// [`LENGTHS`] as lengths.
const LENGTH_SPANS: [Span; 6] = [
    Span::Ticks(PPQ / 2),
    Span::Ticks(PPQ),
    Span::Ticks(2 * PPQ),
    Span::Ticks(3 * PPQ),
    Span::Bars(1),
    Span::Bars(2),
];
/// [`GRIDS`] in ticks.
const GRID_TICKS: [i64; 8] = [
    PPQ,
    PPQ / 2,
    PPQ / 4,
    PPQ / 8,
    PPQ / 16,
    PPQ / 3,
    PPQ / 6,
    PPQ / 12,
];

/// Parameter ids.
#[allow(missing_docs)]
pub mod id {
    pub const EVERY: u64 = 0;
    pub const LENGTH: u64 = 1;
    pub const SHIFT: u64 = 2;
    pub const GRID: u64 = 3;
    pub const CHANCE: u64 = 4;
    pub const SEED: u64 = 5;
    pub const FADE: u64 = 6;
    pub const PITCH: u64 = 7;
    pub const TONE: u64 = 8;
    pub const GATE: u64 = 9;
    pub const HOLD: u64 = 10;
    pub const MIX: u64 = 11;
}

/// Tone at its top is off.
const TONE_OFF: f32 = 20_000.0;

/// Parameters.
pub const PARAMS: [ParamInfo; 12] = [
    ParamInfo::choice(id::EVERY, "Every", EVERY, 2),
    ParamInfo::choice(id::LENGTH, "Length", LENGTHS, 1),
    ParamInfo::new(id::SHIFT, "Shift", 0.0, 15.0, 0.0)
        .int()
        .unit("x 1/16"),
    ParamInfo::choice(id::GRID, "Grid", GRIDS, 2),
    ParamInfo::new(id::CHANCE, "Chance", 0.0, 1.0, 1.0),
    ParamInfo::new(id::SEED, "Seed", 0.0, 99.0, 0.0).int(),
    ParamInfo::new(id::FADE, "Fade", 0.0, 1.0, 0.0),
    ParamInfo::new(id::PITCH, "Pitch", -12.0, 12.0, 0.0).unit("st"),
    ParamInfo::new(id::TONE, "Tone", 500.0, TONE_OFF, TONE_OFF)
        .log()
        .unit("Hz"),
    ParamInfo::new(id::GATE, "Gate", 0.1, 1.0, 1.0),
    ParamInfo::toggle(id::HOLD, "Hold", false),
    ParamInfo::new(id::MIX, "Mix", 0.0, 1.0, 1.0),
];

/// Factory presets.
pub const PRESETS: super::presets::Presets = &[
    (
        "Last beat 1/16",
        &[(id::EVERY, 3.0), (id::LENGTH, 1.0), (id::GRID, 2.0)],
    ),
    (
        "Fill every 4 bars",
        &[(id::EVERY, 4.0), (id::LENGTH, 2.0), (id::GRID, 2.0)],
    ),
    (
        "Triplet roll",
        &[(id::EVERY, 3.0), (id::LENGTH, 2.0), (id::GRID, 6.0)],
    ),
    (
        "Rising build",
        &[
            (id::EVERY, 5.0),
            (id::LENGTH, 4.0),
            (id::GRID, 2.0),
            (id::PITCH, 0.8),
        ],
    ),
    (
        "Falling stop",
        &[
            (id::EVERY, 4.0),
            (id::LENGTH, 1.0),
            (id::GRID, 3.0),
            (id::FADE, 0.1),
            (id::PITCH, -2.0),
        ],
    ),
    (
        "Glitch 1/32",
        &[
            (id::GRID, 3.0),
            (id::CHANCE, 0.6),
            (id::FADE, 0.1),
            (id::GATE, 0.7),
        ],
    ),
    (
        "Random stutters",
        &[
            (id::EVERY, 1.0),
            (id::LENGTH, 0.0),
            (id::GRID, 3.0),
            (id::CHANCE, 0.35),
        ],
    ),
    (
        "Dub fade",
        &[
            (id::EVERY, 3.0),
            (id::LENGTH, 2.0),
            (id::GRID, 1.0),
            (id::FADE, 0.35),
            (id::TONE, 3_000.0),
        ],
    ),
    (
        "Kick roll 1/8",
        &[
            (id::EVERY, 4.0),
            (id::LENGTH, 2.0),
            (id::GRID, 1.0),
            (id::GATE, 0.9),
        ],
    ),
    ("Hold to repeat", &[(id::CHANCE, 0.0), (id::GRID, 2.0)]),
];

/// Cross-fade at every splice.
const FADE_SECS: f32 = 0.003;
/// The total pitch change stays within ±2 octaves, so a slice plays at most 4 × as fast.
const MAX_SHIFT: f32 = 24.0;
const MAX_RATE: usize = 4;
/// The longest slice: a quarter note at the slowest tempo.
const MAX_SLICE_SECS: f64 = 60.0 / musiton_core::time::BPM_RANGE.0;
/// A slice that ends this many samples before its cell (rounding) is not looped again.
const ROUNDING: u64 = 8;
/// Upper limit of events handled at one sample (more follow at the next sample).
const MAX_EVENTS: usize = 8;

/// A stretch of song time in which a slice repeats (absolute ticks).
#[derive(Debug, Clone, Copy, Default)]
struct Region {
    /// Its first grid line; the grid counts from here.
    origin: i64,
    /// Its end; `None` = until "Hold" is switched off.
    end: Option<i64>,
    /// Decides with the seed whether this region plays (start of its interval).
    key: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Until the grid line where the next region (or its first complete cell) starts.
    Waiting,
    /// The first cell plays live and is recorded.
    Capture,
    /// Later cells replay it.
    Repeat,
    /// Fading back to the live sound just before the region ends.
    Ending,
}

/// One playback of the slice.
#[derive(Debug, Clone, Default)]
struct Voice {
    /// Read position in the slice (negative = the sound before it).
    pos: f64,
    rate: f64,
    gain: f32,
    /// Share of the output.
    weight: f32,
    /// Samples since the start of its grid cell, and the cell's length.
    time: f32,
    cell: f32,
    /// How far the gate is open: moves by a cross-fade at most, however "Gate" is turned.
    open: f32,
    /// The slice ends a little before its cell does: fade out instead of looping it.
    ends: bool,
    tone: [Svf; 2],
}

/// The recorded slice with the sound just before and after it.
#[derive(Debug, Default)]
struct Slice {
    audio: [Vec<f32>; 2],
    /// Samples before the slice starts.
    lead_in: usize,
    /// Valid samples in `audio`.
    filled: usize,
    len: usize,
    recording: bool,
    /// Samples at the start of `audio` from before a jump (not to be played).
    gap: usize,
}

impl Slice {
    fn push(&mut self, x: [f32; 2]) {
        let full = (2 * self.lead_in + self.len).min(self.audio[0].len());
        if !self.recording || self.filled >= full {
            self.recording = false;
            return;
        }
        for (audio, x) in self.audio.iter_mut().zip(x) {
            if let Some(slot) = audio.get_mut(self.filled) {
                *slot = x;
            }
        }
        self.filled += 1;
    }

    #[inline]
    fn read(&self, ch: usize, pos: f64) -> f32 {
        let audio = self.audio.get(ch).and_then(|a| a.get(..self.filled));
        cubic(audio.unwrap_or(&[]), pos + self.lead_in as f64)
    }
}

/// The last few milliseconds of the input.
#[derive(Debug, Default)]
struct History {
    audio: [Vec<f32>; 2],
    at: usize,
    /// Samples heard since the last jump (older ones are not used).
    valid: usize,
}

impl History {
    fn push(&mut self, x: [f32; 2]) {
        let len = self.audio[0].len();
        for (audio, x) in self.audio.iter_mut().zip(x) {
            if let Some(slot) = audio.get_mut(self.at) {
                *slot = x;
            }
        }
        self.at = if self.at + 1 >= len { 0 } else { self.at + 1 };
        self.valid = (self.valid + 1).min(len);
    }
}

/// Sound of the voices that fades out over a new start (rendered ahead, so the slice can
/// be recorded again at once).
#[derive(Debug, Default)]
struct Tail {
    audio: [Vec<f32>; 2],
    at: usize,
    end: usize,
}

/// A slice that is shorter than its cell by less than this share is not looped.
const SHORT: f64 = 0.25;

/// The beat repeat effect.
#[derive(Debug)]
pub struct BeatRepeat {
    p: Params<12>,
    sample_rate: f32,
    /// Cross-fade length in samples.
    fade: usize,
    /// Song position and tick where the next block should start (`None` = after a stop).
    expected: Option<(u64, f64)>,
    meter: MeterSegment,
    /// A knob changed which region comes next.
    replan: bool,
    was_held: bool,
    region: Region,
    phase: Phase,
    /// The region was entered in its middle (after a jump).
    joined: bool,
    /// Grid cell playing now or (while its fade-in runs) next: ticks and samples. While
    /// waiting, the end is where the wait ends.
    cell_tick: i64,
    cell_end_tick: i64,
    cell_start: u64,
    cell_end: u64,
    /// Song position of the next thing to do.
    next: u64,
    /// Cells since the region's start.
    count: i32,
    slice: Slice,
    history: History,
    voices: [Voice; 4],
    /// The voice fading in or playing; `None` = the live sound.
    active: Option<usize>,
    /// Share of the live sound.
    dry: f32,
    /// How fast the active voice (or the live sound) comes in, per sample.
    step: f32,
    tail: Tail,
    /// Cutoff the voices' filters are set to.
    tone: f32,
}

impl Default for BeatRepeat {
    fn default() -> Self {
        Self {
            p: Params::new(&PARAMS),
            sample_rate: 48_000.0,
            fade: 1,
            expected: None,
            meter: MeterSegment::default(),
            replan: false,
            was_held: false,
            region: Region::default(),
            phase: Phase::Waiting,
            joined: false,
            cell_tick: 0,
            cell_end_tick: 0,
            cell_start: 0,
            cell_end: 0,
            next: 0,
            count: 0,
            slice: Slice::default(),
            history: History::default(),
            voices: Default::default(),
            active: None,
            dry: 1.0,
            step: 1.0,
            tail: Tail::default(),
            tone: 0.0,
        }
    }
}

/// Song sample of an absolute tick.
fn sample_at(ctx: &ProcessContext, tick: i64) -> u64 {
    let s = ctx
        .tempo
        .tick_to_sample(tick as f64, f64::from(ctx.sample_rate));
    s.round().max(0.0) as u64
}

fn tick_at(ctx: &ProcessContext, sample: u64) -> f64 {
    ctx.tempo
        .sample_to_tick(sample as f64, f64::from(ctx.sample_rate))
}

impl BeatRepeat {
    fn grid(&self) -> i64 {
        let g = GRID_TICKS.get(self.p.index(id::GRID));
        g.copied().unwrap_or(PPQ / 4)
    }

    fn held(&self) -> bool {
        self.p.target(id::HOLD) > 0.5
    }

    /// Where the region ends now ("Hold" keeps it open).
    fn region_end(&self) -> Option<i64> {
        self.region.end.filter(|_| !self.held())
    }

    /// Whether the region plays: the same answer every time the song passes it.
    fn lucky(&self) -> bool {
        let h = hash(self.p.index(id::SEED) as u64, self.region.key as u64);
        let roll = (h >> 40) as f32 / (1u64 << 24) as f32;
        self.region.end.is_none() || roll < self.p.target(id::CHANCE)
    }

    /// The first grid line of `origin` whose sample is not before `from`.
    fn line_from(&self, ctx: &ProcessContext, origin: i64, from: u64) -> i64 {
        let grid = self.grid();
        let since = tick_at(ctx, from) - origin as f64;
        let line = origin + (since / grid as f64).floor().max(0.0) as i64 * grid;
        if sample_at(ctx, line) < from {
            line + grid
        } else {
            line
        }
    }

    /// Waits for the next region that starts at `from` or later; with `join` also for the
    /// first complete cell left in a region that `from` lies in.
    fn plan(&mut self, ctx: &ProcessContext, from: u64, join: bool) {
        let start = ctx.meter.tick;
        self.phase = Phase::Waiting;
        self.joined = join;
        self.replan = false;
        if self.held() {
            let line = self.line_from(ctx, start, from);
            self.region = Region {
                origin: line,
                end: None,
                key: line,
            };
            self.wait_for(ctx, line);
            return;
        }
        let bar = ctx.meter.sig.ticks_per_bar().max(1);
        let span = |spans: &[Span; 6], id| {
            let s = spans.get(self.p.index(id)).copied();
            s.unwrap_or(Span::Bars(1)).ticks(bar).max(1)
        };
        let every = span(&EVERY_SPANS, id::EVERY);
        let length = span(&LENGTH_SPANS, id::LENGTH).min(every);
        let shift = (self.p.index(id::SHIFT) as i64 * PPQ / 4).min(every - length);
        let now = ((tick_at(ctx, from) - start as f64) / every as f64).floor() as i64;
        for k in (now - 1).max(0)..=now + 2 {
            let key = start + k * every;
            let end = key + every - shift;
            let origin = end - length;
            let line = if join {
                self.line_from(ctx, origin, from)
            } else {
                origin
            };
            if line < end && sample_at(ctx, line) >= from {
                self.region = Region {
                    origin,
                    end: Some(end),
                    key,
                };
                self.wait_for(ctx, line);
                return;
            }
        }
        // Not reached for a song position inside the current time signature: look again.
        self.wait_for(ctx, start + (now + 1).max(1) * every);
    }

    fn wait_for(&mut self, ctx: &ProcessContext, line: i64) {
        self.cell_end_tick = line;
        self.cell_end = sample_at(ctx, line);
        self.next = self.cell_end;
    }

    /// Works out where the cell that starts at `cell_tick` ends: at the next grid line, or
    /// when that is before `earliest` (the grid got finer meanwhile), at the first one after.
    fn schedule_cell(&mut self, ctx: &ProcessContext, earliest: u64) {
        let grid = self.grid();
        let origin = self.region.origin;
        let next = origin + ((self.cell_tick - origin).div_euclid(grid) + 1) * grid;
        let line = next.max(self.line_from(ctx, origin, earliest));
        self.cell_end_tick = self.region_end().map_or(line, |end| line.min(end));
        self.cell_end = sample_at(ctx, self.cell_end_tick).max(self.cell_start + 1);
        let len = self.cell_end - self.cell_start;
        self.next = self.cell_end - (self.fade as u64).min(len / 2);
    }

    /// Follows changes since the last block: jumps, tempo and time signature, "Hold".
    fn follow(&mut self, ctx: &ProcessContext) {
        let pos = ctx.sample_pos;
        let tick = tick_at(ctx, pos);
        let jumped = !self
            .expected
            .is_some_and(|(p, t)| p == pos && (t - tick).abs() < 1.0);
        let held = self.held();
        let released = self.was_held && !held;
        let pressed = held && !self.was_held;
        self.was_held = held;
        if jumped {
            self.history.valid = 0;
            self.meter = ctx.meter;
            self.go_live();
            self.plan(ctx, pos, true);
            return;
        }
        let new_meter = self.meter != ctx.meter;
        self.meter = ctx.meter;
        match self.phase {
            Phase::Waiting => {
                if new_meter || self.replan || pressed || released {
                    self.plan(ctx, pos, new_meter || self.joined);
                } else if sample_at(ctx, self.cell_end_tick) != self.cell_end {
                    self.wait_for(ctx, self.cell_end_tick); // The tempo ahead changed.
                }
            }
            Phase::Capture | Phase::Repeat => {
                // There must be time left for a cross-fade before the next cell.
                let soon = pos + self.fade as u64;
                let over = self
                    .region
                    .end
                    .is_none_or(|end| sample_at(ctx, end) <= soon);
                if released && over {
                    self.go_live();
                    self.plan(ctx, pos, false);
                } else if released || pressed {
                    self.schedule_cell(ctx, soon);
                    if self.phase == Phase::Capture {
                        self.slice.len = (self.cell_end - self.cell_start) as usize;
                    }
                }
            }
            Phase::Ending => {}
        }
    }

    /// Does what is due at song position `pos`.
    fn advance(&mut self, ctx: &ProcessContext, pos: u64) {
        match self.phase {
            Phase::Waiting => {
                if !self.lucky() {
                    self.plan(ctx, pos + 1, false);
                    return;
                }
                self.phase = Phase::Capture;
                self.cell_tick = self.cell_end_tick;
                self.cell_start = pos;
                let cells = (self.cell_tick - self.region.origin) / self.grid();
                self.count = cells.clamp(0, 1 << 20) as i32;
                self.schedule_cell(ctx, 0);
                self.start_recording((self.cell_end - self.cell_start) as usize);
            }
            Phase::Capture | Phase::Repeat => {
                let lead = (self.cell_end.saturating_sub(pos) as usize).clamp(1, self.fade);
                if self
                    .region_end()
                    .is_some_and(|end| self.cell_end_tick >= end)
                {
                    self.fade_to_live(lead);
                    self.phase = Phase::Ending;
                    self.next = self.cell_end;
                    return;
                }
                if self.phase == Phase::Capture {
                    self.complete_lead_in();
                    self.phase = Phase::Repeat;
                }
                self.count = self.count.saturating_add(1);
                self.cell_tick = self.cell_end_tick;
                self.cell_start = self.cell_end;
                self.schedule_cell(ctx, 0);
                self.start_cell(lead);
            }
            Phase::Ending => {
                self.slice.recording = false;
                self.plan(ctx, pos, false);
            }
        }
    }

    /// Records a slice of `len` samples from now on, with the sound just before it.
    fn start_recording(&mut self, len: usize) {
        let lead_in = self.slice.lead_in;
        for (audio, past) in self.slice.audio.iter_mut().zip(&self.history.audio) {
            // The history is a ring of `lead_in` samples; its oldest one is at `at`.
            let (new, old) = past.split_at(self.history.at.min(past.len()));
            for (slot, x) in audio.iter_mut().zip(old.iter().chain(new)) {
                *slot = *x;
            }
        }
        self.slice.filled = lead_in;
        self.slice.len = len;
        self.slice.recording = true;
        self.slice.gap = lead_in - self.history.valid.min(lead_in);
    }

    /// Right after a jump there is too little sound before the slice to fade in with:
    /// mirrors what follows into the gap, which joins without a step.
    fn complete_lead_in(&mut self) {
        let gap = self.slice.gap;
        let last = self.slice.filled.saturating_sub(1);
        for audio in &mut self.slice.audio {
            for k in 1..=gap {
                let x = audio.get((gap + k).min(last)).copied().unwrap_or(0.0);
                if let Some(slot) = audio.get_mut(gap - k) {
                    *slot = x;
                }
            }
        }
    }

    /// Starts the voice of the next cell, `lead` samples before its grid line.
    fn start_cell(&mut self, lead: usize) {
        let shift = (self.p.target(id::PITCH) * self.count as f32).clamp(-MAX_SHIFT, MAX_SHIFT);
        let rate = f64::from(shift / 12.0).exp2();
        let gain = (1.0 - self.p.target(id::FADE)).powi(self.count);
        self.start_voice(
            Voice {
                pos: -(lead as f64) * rate,
                rate,
                // Below −100 dB it is silence (and never a slow denormal number).
                gain: if gain < 1e-5 { 0.0 } else { gain },
                time: -(lead as f32),
                cell: (self.cell_end - self.cell_start) as f32,
                open: 1.0,
                ..Voice::default()
            },
            lead,
        );
    }

    /// Fades `voice` in over `lead` samples and everything else out.
    fn start_voice(&mut self, mut voice: Voice, lead: usize) {
        for f in &mut voice.tone {
            f.set(self.tone, 0.0, self.sample_rate);
        }
        let free = self
            .voices
            .iter()
            .enumerate()
            .filter(|(i, _)| Some(*i) != self.active)
            .min_by(|a, b| a.1.weight.total_cmp(&b.1.weight))
            .map(|(i, _)| i);
        if let Some(slot) = free.and_then(|i| self.voices.get_mut(i)) {
            *slot = voice;
            self.active = free;
            self.step = 1.0 / lead.max(1) as f32;
        }
    }

    /// Back to the live sound over `lead` samples: renders the voices' way out ahead.
    fn fade_to_live(&mut self, lead: usize) {
        if self.active.is_none() {
            return;
        }
        let lead = lead.clamp(1, self.fade);
        let left = self.tail.end.saturating_sub(self.tail.at);
        for ch in &mut self.tail.audio {
            ch.copy_within(self.tail.at..self.tail.at + left, 0);
            if let Some(rest) = ch.get_mut(left..) {
                rest.fill(0.0);
            }
        }
        self.tail.at = 0;
        self.tail.end = left.max(lead);
        for i in 0..lead {
            let fade = (lead - 1 - i) as f32 / lead as f32;
            let x = self.voices_sum();
            for ch in 0..2 {
                if let Some(slot) = self.tail.audio[ch].get_mut(i) {
                    *slot += x[ch] * fade;
                }
            }
        }
        for v in &mut self.voices {
            v.weight = 0.0;
        }
        self.active = None;
        self.step = (1.0 - self.dry) / lead as f32;
    }

    /// Back to the live sound at once (a jump, a stop, "Hold" released).
    fn go_live(&mut self) {
        self.fade_to_live(self.fade);
        self.slice.recording = false;
    }

    /// The next sample of all voices together.
    fn voices_sum(&mut self) -> [f32; 2] {
        let gate = self.p.get(id::GATE);
        // Fades the filter in below its top, so "off" leaves the sound untouched.
        let filtered = ((TONE_OFF - self.tone) / 2_000.0).clamp(0.0, 1.0);
        let fade = self.fade as f32;
        let mut sum = [0.0; 2];
        for v in &mut self.voices {
            if v.weight <= 0.0 {
                continue;
            }
            // A full gate never closes; shorter ones close before the next line.
            let open = if v.ends {
                0.0
            } else {
                ((gate * (v.cell + fade) - v.time) / fade).clamp(0.0, 1.0)
            };
            v.open += (open - v.open).clamp(-1.0 / fade, 1.0 / fade);
            let gain = v.gain * v.weight * v.open;
            for ch in 0..2 {
                let mut x = self.slice.read(ch, v.pos);
                if filtered > 0.0 {
                    x += (v.tone[ch].process(x, FilterMode::LowPass) - x) * filtered;
                }
                sum[ch] += x * gain;
            }
            v.pos += v.rate;
            v.time += 1.0;
        }
        sum
    }

    /// Loops the slice when it ends well inside its cell (a longer grid, a high pitch).
    /// When only a little is missing (a slowing tempo), it fades out instead: its start
    /// would be heard twice, just before the grid line and on it.
    fn loop_slice(&mut self, pos: u64) {
        let Some(v) = self.active.and_then(|i| self.voices.get_mut(i)) else {
            return;
        };
        let len = self.slice.len as f64;
        let lead = (self.fade as f64).min(len / (2.0 * v.rate)).max(1.0);
        let left = self.cell_end.saturating_sub(pos);
        if !v.ends && v.pos + lead * v.rate >= len && left > lead as u64 + ROUNDING {
            if (left as f64 - lead) * v.rate < len * SHORT {
                v.ends = true;
                return;
            }
            let again = Voice {
                pos: v.pos - len,
                weight: 0.0,
                tone: Default::default(),
                ..v.clone()
            };
            self.start_voice(again, lead as usize);
        }
    }

    /// Moves the shares of the live sound and the voices one sample on.
    fn cross_fade(&mut self) {
        let Some(active) = self.active else {
            self.dry += self.step;
            if self.dry > 0.9999 {
                self.dry = 1.0;
            }
            return;
        };
        let old = self.voices.get(active).map_or(1.0, |v| v.weight);
        if old >= 1.0 {
            return;
        }
        let new = if old + self.step > 0.9999 {
            1.0
        } else {
            old + self.step
        };
        let others = (1.0 - new) / (1.0 - old);
        self.dry *= others;
        for (i, v) in self.voices.iter_mut().enumerate() {
            v.weight = if i == active { new } else { v.weight * others };
        }
    }

    /// One sample: the live sound `x` in, the effect's sound out.
    fn render(&mut self, x: [f32; 2]) -> [f32; 2] {
        self.cross_fade();
        let tail = self.tail.at < self.tail.end;
        if self.active.is_none() && self.dry >= 1.0 && !tail {
            return x;
        }
        let tone = self.p.get(id::TONE);
        if tone != self.tone {
            self.tone = tone;
            for f in self.voices.iter_mut().flat_map(|v| &mut v.tone) {
                f.set(tone, 0.0, self.sample_rate);
            }
        }
        let mut wet = self.voices_sum();
        for ch in 0..2 {
            wet[ch] += x[ch] * self.dry;
            if tail {
                wet[ch] += self.tail.audio[ch]
                    .get(self.tail.at)
                    .copied()
                    .unwrap_or(0.0);
            }
        }
        if tail {
            self.tail.at += 1;
        }
        let mix = self.p.get(id::MIX);
        if mix >= 1.0 {
            return wet;
        }
        [x[0] + (wet[0] - x[0]) * mix, x[1] + (wet[1] - x[1]) * mix]
    }
}

impl AudioNode for BeatRepeat {
    fn num_inputs(&self) -> usize {
        2
    }

    fn num_outputs(&self) -> usize {
        2
    }

    fn prepare(&mut self, sample_rate: f32, _max_block: usize) {
        self.sample_rate = sample_rate;
        self.p.prepare(sample_rate);
        self.fade = ((FADE_SECS * sample_rate) as usize).max(1);
        // Enough to read 4 × as fast during a cross-fade, plus the interpolation's reach.
        let lead_in = MAX_RATE * (self.fade + ROUNDING as usize) + 4;
        let slice = (MAX_SLICE_SECS * f64::from(sample_rate)).ceil() as usize + 2;
        let stereo = |len: usize| [vec![0.0; len], vec![0.0; len]];
        self.slice = Slice {
            audio: stereo(slice + 2 * lead_in),
            lead_in,
            ..Slice::default()
        };
        self.history.audio = stereo(lead_in);
        self.tail.audio = stereo(self.fade);
        self.reset();
    }

    fn process(&mut self, ctx: &ProcessContext, io: &mut AudioIo, _events: &[Event]) {
        let n = io.frames();
        if ctx.playing {
            self.follow(ctx);
        } else if self.expected.take().is_some() {
            self.go_live();
        }
        for i in 0..n {
            self.p.tick();
            let x = [0, 1].map(|ch| io.input(ch).get(i).copied().unwrap_or(0.0));
            if ctx.playing {
                let pos = ctx.sample_pos + i as u64;
                for _ in 0..MAX_EVENTS {
                    if pos < self.next {
                        break;
                    }
                    self.advance(ctx, pos);
                }
                self.slice.push(x);
                self.loop_slice(pos);
                self.history.push(x);
            }
            let y = self.render(x);
            for (ch, y) in y.into_iter().enumerate() {
                if let Some(o) = io.output(ch).get_mut(i) {
                    *o = y;
                }
            }
        }
        if ctx.playing {
            let end = ctx.sample_pos + n as u64;
            self.expected = Some((end, tick_at(ctx, end)));
        }
    }

    fn reset(&mut self) {
        self.expected = None;
        self.phase = Phase::Waiting;
        self.replan = false;
        self.slice.filled = 0;
        self.slice.recording = false;
        self.history.at = 0;
        self.history.valid = 0;
        self.voices = Default::default();
        self.active = None;
        self.dry = 1.0;
        self.tail.at = 0;
        self.tail.end = 0;
        self.tone = 0.0;
    }

    fn params(&self) -> &[ParamInfo] {
        &PARAMS
    }

    fn set_param(&mut self, id: ParamId, value: f32) {
        let before = self.p.target(id.0);
        self.p.set(id, value);
        if matches!(id.0, id::EVERY | id::LENGTH | id::SHIFT | id::GRID)
            && self.p.target(id.0) != before
        {
            self.replan = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_core::{TempoMap, TempoPoint, Tick, TimeSig};

    const SR: f32 = 48_000.0;

    /// A song to play the effect in.
    struct Song {
        tempo: TempoMap,
        meter: MeterSegment,
        block: usize,
    }

    impl Song {
        fn new(bpm: f64) -> Self {
            Self {
                tempo: TempoMap::constant(bpm),
                meter: MeterSegment::default(),
                block: 256,
            }
        }

        fn effect(&self, params: &[(u64, f32)]) -> BeatRepeat {
            let mut fx = BeatRepeat::default();
            for &(id, v) in params {
                fx.set_param(ParamId(id), v);
            }
            fx.prepare(SR, self.block);
            fx
        }

        /// Plays `input` (left; the right channel is its negative) from song sample `from`.
        fn play(&self, fx: &mut BeatRepeat, input: &[f32], from: u64, playing: bool) -> Vec<f32> {
            let mut out = Vec::new();
            for x in input.chunks(self.block) {
                let n = x.len();
                let ins = [x.to_vec(), x.iter().map(|v| -v).collect()];
                let mut outs = vec![vec![0.0; n]; 2];
                let ctx = ProcessContext {
                    sample_rate: SR,
                    frames: n,
                    playing,
                    sample_pos: from + if playing { out.len() as u64 } else { 0 },
                    tempo: &self.tempo,
                    meter: self.meter,
                    key: None,
                    metronome: false,
                    inputs: &[],
                    recording: false,
                    punch: None,
                    live_midi: &[],
                };
                fx.process(&ctx, &mut AudioIo::new(&ins, &mut outs, n), &[]);
                assert!(outs[0].iter().zip(&outs[1]).all(|(l, r)| *l == -*r));
                out.extend_from_slice(&outs[0]);
            }
            out
        }

        fn render(&self, params: &[(u64, f32)], input: &[f32]) -> Vec<f32> {
            self.play(&mut self.effect(params), input, 0, true)
        }
    }

    /// Noise that never repeats by itself.
    fn noise(n: usize) -> Vec<f32> {
        let mut noise = musiton_dsp::osc::Noise::default();
        (0..n).map(|_| 0.5 * noise.next_sample()).collect()
    }

    fn sine(hz: f32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| 0.5 * (std::f32::consts::TAU * hz * i as f32 / SR).sin())
            .collect()
    }

    fn step(x: &[f32]) -> f32 {
        x.windows(2).fold(0.0, |m, w| m.max((w[1] - w[0]).abs()))
    }

    /// Largest difference of two stretches.
    fn diff(a: &[f32], b: &[f32]) -> f32 {
        assert_eq!(a.len(), b.len());
        a.iter().zip(b).fold(0.0, |m, (a, b)| m.max((a - b).abs()))
    }

    const FADE: usize = 144;

    #[test]
    fn the_last_beat_of_the_bar_repeats_its_first_sixteenth() {
        // 120 BPM: a beat is 24 000 samples, a sixteenth 6 000. Beat 4 starts at 72 000.
        let x = noise(100_000);
        let y = Song::new(120.0).render(&[], &x);
        assert_eq!(y[..78_000 - FADE], x[..78_000 - FADE], "live until then");
        for cell in 1..4 {
            let at = 72_000 + cell * 6_000;
            // From the very first sample of the grid line: attacks stay sharp.
            let d = diff(&y[at..at + 6_000 - FADE], &x[72_000..78_000 - FADE]);
            assert!(d < 1e-6, "cell {cell}: {d}");
        }
        assert_eq!(y[96_000..], x[96_000..], "live again on the downbeat");
    }

    #[test]
    fn windows_end_with_the_bar_in_three_four_and_shift_moves_them_earlier() {
        let mut song = Song::new(120.0);
        song.meter = MeterSegment::constant(TimeSig::new(3, 4));
        let x = noise(80_000);
        // Beat 3 of the first bar.
        let y = song.render(&[], &x);
        assert_eq!(y[..54_000 - FADE], x[..54_000 - FADE]);
        assert!(diff(&y[54_000..59_000], &x[48_000..53_000]) < 1e-6);
        assert_eq!(y[72_000..], x[72_000..]);
        // Two sixteenths earlier.
        let y = song.render(&[(id::SHIFT, 2.0)], &x);
        assert!(diff(&y[42_000..47_000], &x[36_000..41_000]) < 1e-6);
        assert_eq!(y[60_000..], x[60_000..]);
        // A window longer than its interval fills it, however far it is shifted.
        let all = [
            (id::EVERY, 0.0),
            (id::LENGTH, 5.0),
            (id::SHIFT, 15.0),
            (id::GRID, 1.0),
        ];
        let y = song.render(&all, &x);
        for beat in 0..3 {
            let at = beat * 24_000;
            assert!(diff(&y[at + 12_000..at + 23_000], &x[at..at + 11_000]) < 1e-6);
        }
    }

    #[test]
    fn tempo_ramps_and_block_sizes_do_not_change_it() {
        let mut ramp = TempoPoint::step(Tick(0), 90.0);
        ramp.ramp = true;
        let end = TempoPoint::step(Tick(7_680), 170.0);
        let mut song = Song::new(120.0);
        song.tempo = TempoMap::from_points(vec![ramp, end]);
        let x = noise(150_000);
        let p = [
            (id::EVERY, 1.0),
            (id::GRID, 6.0),
            (id::PITCH, 1.5),
            (id::FADE, 0.1),
            (id::TONE, 6_000.0),
            (id::GATE, 0.8),
        ];
        let a = song.render(&p, &x);
        assert!(diff(&a, &x) > 0.1);
        for block in [61, 1_024] {
            song.block = block;
            assert_eq!(a, song.render(&p, &x), "block {block}");
        }
    }

    #[test]
    fn a_jump_goes_live_and_repeats_the_first_complete_cell_after_it() {
        let song = Song::new(120.0);
        let mut fx = song.effect(&[]);
        let x = noise(90_112);
        song.play(&mut fx, &x[..80_128], 0, true);
        // Back to sample 73 000, inside the window: its next line is at 78 000.
        let fresh = sine(330.0, 23_000);
        let y = song.play(&mut fx, &fresh, 73_000, true);
        let from = 78_000 - 73_000;
        assert_eq!(
            y[FADE..from + 6_000 - FADE],
            fresh[FADE..from + 6_000 - FADE]
        );
        let d = diff(&y[from + 6_000..from + 11_000], &fresh[from..from + 5_000]);
        assert!(d < 1e-6, "{d}");
        assert!(step(&y[FADE..]) < 0.05, "{}", step(&y[FADE..]));
        // A start inside the window does the same.
        let late = song.play(&mut song.effect(&[]), &fresh, 73_000, true);
        assert_eq!(late[FADE..], y[FADE..]);
        // A loop that starts with a window has no sound before it to fade in with.
        let tone: Vec<f32> = sine(110.0, 24_000).iter().map(|v| v + 0.3).collect();
        let y = song.play(&mut song.effect(&[]), &tone, 72_000, true);
        assert!(step(&y) < 0.03, "{}", step(&y));
    }

    #[test]
    fn stopped_it_passes_the_sound_through_unchanged() {
        let song = Song::new(120.0);
        let x = noise(30_000);
        let hold = [(id::HOLD, 1.0)];
        let mut fx = song.effect(&hold);
        assert_eq!(song.play(&mut fx, &x, 72_000, false), x);
        // Also right after it repeated, but for the fade.
        song.play(&mut fx, &x[..27_000], 72_000, true);
        let y = song.play(&mut fx, &x, 99_000, false);
        assert_eq!(y[FADE..], x[FADE..]);
        assert!(diff(&y[..8], &x[..8]) > 1e-3, "it was repeating");
    }

    #[test]
    fn chance_picks_the_same_windows_every_time() {
        let song = Song::new(240.0);
        let x = noise(480_000); // 40 beats of 12 000 samples
        let p = |chance, seed| {
            [
                (id::EVERY, 0.0),
                (id::LENGTH, 0.0),
                (id::GRID, 3.0),
                (id::CHANCE, chance),
                (id::SEED, seed),
            ]
        };
        let picks = |chance, seed| -> Vec<bool> {
            let y = song.render(&p(chance, seed), &x);
            (0..40)
                .map(|b| y[b * 12_000..][..12_000] != x[b * 12_000..][..12_000])
                .collect()
        };
        let half = picks(0.5, 0.0);
        let hits = half.iter().filter(|h| **h).count();
        assert!((10..=30).contains(&hits), "{hits} of 40");
        assert_eq!(half, picks(0.5, 0.0));
        assert_ne!(half, picks(0.5, 1.0));
        assert!(picks(0.0, 0.0).iter().all(|h| !h));
        assert!(picks(1.0, 0.0).iter().all(|h| *h));
    }

    #[test]
    fn splices_loops_and_gates_do_not_click() {
        let song = Song::new(120.0);
        let x = sine(220.0, 192_000);
        let still = step(&x);
        for more in [
            &[][..],
            &[(id::GRID, 5.0)],
            &[(id::GRID, 7.0), (id::PITCH, 12.0)],
            &[(id::PITCH, -5.0), (id::GATE, 0.5)],
            &[(id::TONE, 900.0), (id::FADE, 0.4)],
        ] {
            let p = [&[(id::EVERY, 1.0), (id::LENGTH, 1.0)], more].concat();
            let y = song.render(&p, &x);
            // Pitched up two octaves the sine itself is four times as steep.
            let limit = if p.contains(&(id::PITCH, 12.0)) {
                4.0 * still
            } else {
                still
            };
            assert!(step(&y) < limit + 0.02, "{more:?}: {} vs {limit}", step(&y));
        }
    }

    #[test]
    fn a_grid_change_applies_at_the_next_cell_and_longer_cells_loop() {
        let song = Song::new(120.0);
        let mut fx = song.effect(&[(id::LENGTH, 2.0)]);
        let x = noise(96_000);
        // The window is beats 3 and 4 (from 48 000); the change falls into its second cell.
        let mut y = song.play(&mut fx, &x[..56_064], 0, true);
        fx.set_param(ParamId(id::GRID), 0.0);
        y.extend(song.play(&mut fx, &x[56_064..], 56_064, true));
        let slice = &x[48_000..54_000];
        for at in [54_000, 60_000, 66_000, 72_000, 78_000, 84_000, 90_000] {
            let d = diff(&y[at..at + 6_000 - FADE], &slice[..6_000 - FADE]);
            assert!(d < 1e-6, "at {at}: {d}");
        }
        // The other way round: from quarters to sixteenths.
        let mut fx = song.effect(&[(id::LENGTH, 2.0), (id::GRID, 1.0)]);
        let mut y = song.play(&mut fx, &x[..64_000], 0, true);
        fx.set_param(ParamId(id::GRID), 2.0);
        y.extend(song.play(&mut fx, &x[64_000..], 64_000, true));
        for at in [72_000, 78_000, 84_000, 90_000] {
            let d = diff(&y[at..at + 6_000 - FADE], &slice[..6_000 - FADE]);
            assert!(d < 1e-6, "at {at}: {d}");
        }
    }

    #[test]
    fn hold_repeats_from_the_next_grid_line_until_it_is_released() {
        let song = Song::new(120.0);
        let mut fx = song.effect(&[(id::CHANCE, 0.0)]);
        let x = noise(120_000);
        let mut y = song.play(&mut fx, &x[..7_936], 0, true);
        fx.set_param(ParamId(id::HOLD), 1.0);
        y.extend(song.play(&mut fx, &x[7_936..102_400], 7_936, true));
        fx.set_param(ParamId(id::HOLD), 0.0);
        y.extend(song.play(&mut fx, &x[102_400..], 102_400, true));
        assert_eq!(y[..18_000 - FADE], x[..18_000 - FADE]);
        for cell in 3..17 {
            let at = cell * 6_000;
            let d = diff(&y[at..at + 6_000 - FADE], &x[12_000..18_000 - FADE]);
            assert!(d < 1e-6, "cell {cell}: {d}");
        }
        assert_eq!(y[102_400 + FADE..], x[102_400 + FADE..]);
    }

    #[test]
    fn repeats_get_quieter_and_change_pitch() {
        let song = Song::new(120.0);
        let x = sine(400.0, 96_000);
        let p = [(id::GRID, 1.0), (id::LENGTH, 2.0)];
        let level = |y: &[f32], cell: usize| {
            y[48_000 + cell * 12_000..][2_000..10_000]
                .iter()
                .fold(0.0_f32, |m, v| m.max(v.abs()))
        };
        let y = song.render(&[&p[..], &[(id::FADE, 0.5)]].concat(), &x);
        for (cell, want) in [(0, 0.5), (1, 0.25), (2, 0.125), (3, 0.0625)] {
            assert!((level(&y, cell) - want).abs() < 1e-3, "cell {cell}");
        }
        // Rising zero crossings of the second repeat: an octave up is twice as many.
        let y = song.render(&[&p[..], &[(id::PITCH, 6.0)]].concat(), &x);
        let crossings = |cell: usize| {
            y[48_000 + cell * 12_000..][..12_000]
                .windows(2)
                .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
                .count()
        };
        assert!((99..=101).contains(&crossings(0)), "{}", crossings(0));
        assert!((197..=203).contains(&crossings(2)), "{}", crossings(2));
    }

    #[test]
    fn hold_after_a_finer_grid_in_the_same_cell_does_not_click() {
        let song = Song::new(120.0);
        let x = sine(110.0, 120_000);
        // Window: beats 3 and 4 (from 48 000), cells of 24 000: once while the first cell
        // is recorded, once while it repeats.
        for grid_at in [51_200, 76_800] {
            for hold in [1.0, 0.0] {
                let p = [(id::LENGTH, 2.0), (id::GRID, 0.0), (id::HOLD, 1.0 - hold)];
                let mut fx = song.effect(&p);
                let hold_at = grid_at + 3_072;
                let mut y = song.play(&mut fx, &x[..grid_at], 0, true);
                fx.set_param(ParamId(id::GRID), 2.0);
                y.extend(song.play(&mut fx, &x[grid_at..hold_at], grid_at as u64, true));
                fx.set_param(ParamId(id::HOLD), hold);
                y.extend(song.play(&mut fx, &x[hold_at..], hold_at as u64, true));
                assert!(step(&y) < 0.02, "hold {hold} at {hold_at}: {}", step(&y));
            }
        }
    }

    #[test]
    fn turning_the_gate_during_a_repeat_does_not_click() {
        let song = Song::new(120.0);
        let x = sine(110.0, 100_000);
        for (from, to) in [(0.3, 1.0), (1.0, 0.3), (1.0, 0.5)] {
            let p = [(id::LENGTH, 2.0), (id::GRID, 0.0), (id::GATE, from)];
            let mut fx = song.effect(&p);
            // In the middle of the repeated cell (72 000 … 96 000).
            let mut y = song.play(&mut fx, &x[..84_224], 0, true);
            fx.set_param(ParamId(id::GATE), to);
            y.extend(song.play(&mut fx, &x[84_224..], 84_224, true));
            assert!(step(&y) < 0.02, "{from} to {to}: {}", step(&y));
        }
    }

    #[test]
    fn a_slowing_tempo_plays_each_hit_once_per_cell() {
        let mut ramp = TempoPoint::step(Tick(0), 140.0);
        ramp.ramp = true;
        let mut song = Song::new(120.0);
        song.tempo = TempoMap::from_points(vec![ramp, TempoPoint::step(Tick(8 * PPQ), 90.0)]);
        let line = |tick: i64| {
            song.tempo
                .tick_to_sample(tick as f64, f64::from(SR))
                .round() as usize
        };
        // Beats 3 and 4 repeat a sixteenth that starts with one short hit.
        let (start, end) = (line(2 * PPQ), line(4 * PPQ));
        let mut x = vec![0.0; end + 1_000];
        x[start..start + 40].fill(0.5);
        let y = song.render(&[(id::LENGTH, 2.0), (id::GRID, 2.0)], &x);
        let hits: Vec<usize> = (1..end)
            .filter(|&i| y[i] > 0.25 && y[i - 1] <= 0.25)
            .collect();
        let lines: Vec<usize> = (0..8).map(|k| line(2 * PPQ + k * PPQ / 4)).collect();
        assert_eq!(hits, lines);
    }
}
