//! Note generators: fill a range of a MIDI clip with generated notes (rhythms, euclidean
//! patterns, melodies in the scale, chord progressions, contours). Ideas from the MIDI
//! generators of other DAWs, no code. Every generator is deterministic: the same
//! parameters and seed always give the same notes. The result is ordinary notes; the
//! caller turns it into one undoable edit ([`merge_into`] + `Edit::ReplaceClip`).
//!
//! The name lists below ([`Generator::NAMES`], [`PROGRESSIONS`], [`Contour::NAMES`] …) are
//! used by name over MCP: only ever append to them.

use musiton_core::scale::Scale;
use musiton_core::time::{TimeSig, PPQ};

use crate::chords::{chord_at, ChordMark};
use crate::model::Note;
use crate::note_edit::MIN_NOTE;
use musiton_core::time::Tick;

/// At most this many notes are generated (a guard against huge clips with tiny steps).
pub const MAX_NOTES: usize = 4096;

/// Small deterministic random numbers (SplitMix64; integer only, so every platform gives
/// the same sequence).
struct Rng(u64);

impl Rng {
    fn new(seed: u64, salt: u64) -> Self {
        Self(seed ^ salt.wrapping_mul(0x9E37_79B9_7F4A_7C15))
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// 0.0 ≤ x < 1.0.
    fn unit(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }

    /// 0 ≤ x < n (0 for n = 0).
    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next_u64() % n as u64) as usize
        }
    }
}

/// What the generators may use of the song.
#[derive(Debug, Clone, Copy)]
pub struct Context<'a> {
    /// Scale the melodic generators stay in.
    pub scale: Scale,
    /// The song's chord lane (sorted, absolute ticks).
    pub chords: &'a [ChordMark],
    /// Where the clip starts in the song (to find chords and bar lines).
    pub clip_start: i64,
    /// The range to fill, relative to the clip (start inclusive, end exclusive).
    pub range: (i64, i64),
    /// Time signature at the clip.
    pub sig: TimeSig,
}

impl Context<'_> {
    fn beat(&self) -> i64 {
        self.sig.ticks_per_beat().max(1)
    }

    fn bar(&self) -> i64 {
        self.sig.ticks_per_bar().max(1)
    }

    /// Position of clip tick `t` inside its bar.
    fn in_bar(&self, t: i64) -> i64 {
        (self.clip_start + t).rem_euclid(self.bar())
    }

    /// Pitch classes of the chord at clip tick `t`, if the chord lane has one.
    fn chord_classes(&self, t: i64) -> Option<Vec<u8>> {
        chord_at(self.chords, Tick(self.clip_start + t)).map(ChordMark::pitch_classes)
    }

    /// Scale notes from `low` to `high` (inclusive).
    fn pool(&self, low: u8, high: u8) -> Vec<u8> {
        let (low, high) = (low.min(high), high.max(low).min(127));
        (low..=high).filter(|p| self.scale.contains(*p)).collect()
    }
}

/// Settings shared by all generators.
#[derive(Debug, Clone, PartialEq)]
pub struct GenParams {
    /// Which generator, with its own settings.
    pub generator: Generator,
    /// Random seed: the same seed gives the same notes.
    pub seed: u64,
    /// Grid step in ticks (the piano roll's snap; at least a 1/64 note).
    pub step: i64,
    /// Melodic generators prefer chord-lane tones on beats; Stacks plays the chord lane.
    pub follow_chords: bool,
}

/// The generators.
#[derive(Debug, Clone, PartialEq)]
pub enum Generator {
    /// One key, hits weighted towards strong beats.
    Rhythm(RhythmParams),
    /// Up to four euclidean patterns (e.g. kick, snare, hats).
    Euclid(EuclidParams),
    /// A melody in the scale (random walk, optional repeating motif).
    Seed(SeedParams),
    /// Chords from the chord lane or a progression.
    Stacks(StacksParams),
    /// Notes following a contour (rise, fall, wave …).
    Shape(ShapeParams),
}

impl Generator {
    /// Names, in the order of [`Generator::by_index`] (append only).
    pub const NAMES: [&'static str; 5] = ["Rhythm", "Euclid", "Seed", "Stacks", "Shape"];

    /// The generator with default settings by its index in [`Generator::NAMES`].
    pub fn by_index(i: usize) -> Option<Self> {
        Some(match i {
            0 => Self::Rhythm(RhythmParams::default()),
            1 => Self::Euclid(EuclidParams::default()),
            2 => Self::Seed(SeedParams::default()),
            3 => Self::Stacks(StacksParams::default()),
            4 => Self::Shape(ShapeParams::default()),
            _ => return None,
        })
    }

    /// Its index in [`Generator::NAMES`].
    pub fn index(&self) -> usize {
        match self {
            Self::Rhythm(_) => 0,
            Self::Euclid(_) => 1,
            Self::Seed(_) => 2,
            Self::Stacks(_) => 3,
            Self::Shape(_) => 4,
        }
    }

    /// Display name.
    pub fn name(&self) -> &'static str {
        Self::NAMES[self.index()]
    }
}

/// Settings of [`Generator::Rhythm`].
#[derive(Debug, Clone, PartialEq)]
pub struct RhythmParams {
    /// The key it plays.
    pub pitch: u8,
    /// How many grid steps get a hit (0–1).
    pub density: f32,
    /// How much louder strong beats are (0–1).
    pub accent: f32,
    /// 0 = hits follow the beat strictly, 1 = fully random.
    pub variation: f32,
    /// Note length as a part of the step (0–1).
    pub gate: f32,
}

impl Default for RhythmParams {
    fn default() -> Self {
        Self {
            pitch: 36,
            density: 0.5,
            accent: 0.5,
            variation: 0.3,
            gate: 0.5,
        }
    }
}

/// One pattern of [`Generator::Euclid`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EuclidVoice {
    /// Plays at all.
    pub on: bool,
    /// Its key.
    pub pitch: u8,
    /// Hits per cycle.
    pub hits: u8,
    /// Grid steps per cycle (1–32).
    pub steps: u8,
    /// Shifts the pattern later by this many steps.
    pub rotation: u8,
    /// Velocity 1–127.
    pub velocity: u8,
}

/// Settings of [`Generator::Euclid`].
#[derive(Debug, Clone, PartialEq)]
pub struct EuclidParams {
    /// Four patterns; by default kick, snare, closed and open hat (General MIDI keys).
    pub voices: [EuclidVoice; 4],
}

impl Default for EuclidParams {
    fn default() -> Self {
        let v = |on, pitch, hits, steps, rotation, velocity| EuclidVoice {
            on,
            pitch,
            hits,
            steps,
            rotation,
            velocity,
        };
        Self {
            voices: [
                v(true, 36, 4, 16, 0, 115),
                v(true, 38, 2, 16, 4, 105),
                v(true, 42, 7, 16, 0, 80),
                v(false, 46, 2, 16, 2, 90),
            ],
        }
    }
}

/// Note lengths [`SeedParams::lengths`] chooses from: 1/16, 1/8, 1/4, 1/2.
pub const SEED_LENGTHS: [(i64, &str); 4] = [
    (PPQ / 4, "1/16"),
    (PPQ / 2, "1/8"),
    (PPQ, "1/4"),
    (PPQ * 2, "1/2"),
];

/// Settings of [`Generator::Seed`].
#[derive(Debug, Clone, PartialEq)]
pub struct SeedParams {
    /// Lowest key.
    pub low: u8,
    /// Highest key.
    pub high: u8,
    /// Notes versus rests (0–1).
    pub density: f32,
    /// Which of [`SEED_LENGTHS`] may be used (all off = the grid step).
    pub lengths: [bool; 4],
    /// 0 = steps to the neighbouring scale note, 1 = mostly leaps.
    pub leap: f32,
    /// Length of a motif in bars that repeats with small changes (0 = no motif).
    pub motif_bars: u8,
    /// Quietest velocity.
    pub vel_low: u8,
    /// Loudest velocity.
    pub vel_high: u8,
}

impl Default for SeedParams {
    fn default() -> Self {
        Self {
            low: 60,
            high: 76,
            density: 0.75,
            lengths: [true, true, true, false],
            leap: 0.25,
            motif_bars: 2,
            vel_low: 80,
            vel_high: 110,
        }
    }
}

/// Chord progressions for [`Generator::Stacks`] as scale degrees (0 = the root's chord);
/// append only.
pub const PROGRESSIONS: [(&str, &[u8]); 8] = [
    ("I-V-vi-IV", &[0, 4, 5, 3]),
    ("vi-IV-I-V", &[5, 3, 0, 4]),
    ("I-vi-IV-V", &[0, 5, 3, 4]),
    ("ii-V-I", &[1, 4, 0, 0]),
    ("i-VI-III-VII", &[0, 5, 2, 6]),
    ("i-iv-v-i", &[0, 3, 4, 0]),
    ("i-VII-VI-VII", &[0, 6, 5, 6]),
    ("I-IV", &[0, 3]),
];

/// How [`Generator::Stacks`] stacks the chord tones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Voicing {
    /// All tones within an octave.
    Close,
    /// The second tone an octave up (wider, airier).
    Open,
}

impl Voicing {
    /// Names (append only).
    pub const NAMES: [&'static str; 2] = ["Close", "Open"];
    /// All voicings, in the order of [`Voicing::NAMES`].
    pub const ALL: [Self; 2] = [Self::Close, Self::Open];
}

/// When [`Generator::Stacks`] plays its chords.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StackRhythm {
    /// Held for the whole chord.
    Sustain,
    /// On every beat.
    Beats,
    /// Between the beats (house / reggae stabs).
    Offbeats,
    /// Every eighth note.
    Eighths,
}

impl StackRhythm {
    /// Names (append only).
    pub const NAMES: [&'static str; 4] = ["Sustain", "Beats", "Offbeats", "Eighths"];
    /// All rhythms, in the order of [`StackRhythm::NAMES`].
    pub const ALL: [Self; 4] = [Self::Sustain, Self::Beats, Self::Offbeats, Self::Eighths];
}

/// Settings of [`Generator::Stacks`].
#[derive(Debug, Clone, PartialEq)]
pub struct StacksParams {
    /// Index into [`PROGRESSIONS`] (used when the chord lane is empty or not followed).
    pub progression: usize,
    /// Bars per chord of the progression (1–4).
    pub bars_per_chord: u8,
    /// Tones per chord (3–5).
    pub size: u8,
    /// How the tones are stacked.
    pub voicing: Voicing,
    /// Each chord takes the inversion nearest the previous one.
    pub voice_leading: bool,
    /// The key chords stay around.
    pub center: u8,
    /// When the chords play.
    pub rhythm: StackRhythm,
}

impl Default for StacksParams {
    fn default() -> Self {
        Self {
            progression: 0,
            bars_per_chord: 1,
            size: 3,
            voicing: Voicing::Close,
            voice_leading: true,
            center: 60,
            rhythm: StackRhythm::Sustain,
        }
    }
}

/// The contour [`Generator::Shape`] follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Contour {
    /// Up.
    Rise,
    /// Down.
    Fall,
    /// Up and down.
    Arch,
    /// Down and up.
    Valley,
    /// A smooth wave.
    Wave,
    /// Straight up and down.
    Zigzag,
}

impl Contour {
    /// Names (append only).
    pub const NAMES: [&'static str; 6] = ["Rise", "Fall", "Arch", "Valley", "Wave", "Zigzag"];
    /// All contours, in the order of [`Contour::NAMES`].
    pub const ALL: [Self; 6] = [
        Self::Rise,
        Self::Fall,
        Self::Arch,
        Self::Valley,
        Self::Wave,
        Self::Zigzag,
    ];

    /// Height 0–1 at phase `x` (one cycle per 1.0).
    fn at(self, x: f32) -> f32 {
        let f = x.rem_euclid(1.0);
        let tri = 1.0 - (2.0 * f - 1.0).abs();
        match self {
            Self::Rise => f,
            Self::Fall => 1.0 - f,
            Self::Arch => (std::f32::consts::PI * f).sin(),
            Self::Valley => 1.0 - (std::f32::consts::PI * f).sin(),
            Self::Wave => 0.5 - 0.5 * (std::f32::consts::TAU * f).cos(),
            Self::Zigzag => tri,
        }
    }
}

/// Settings of [`Generator::Shape`].
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeParams {
    /// The contour.
    pub contour: Contour,
    /// Lowest key.
    pub low: u8,
    /// Highest key.
    pub high: u8,
    /// How often the contour repeats over the range.
    pub cycles: f32,
    /// Random deviation from the contour (0–1).
    pub jitter: f32,
    /// Repeated keys become one longer note.
    pub tie_repeats: bool,
}

impl Default for ShapeParams {
    fn default() -> Self {
        Self {
            contour: Contour::Arch,
            low: 60,
            high: 79,
            cycles: 1.0,
            jitter: 0.0,
            tie_repeats: true,
        }
    }
}

/// Generates the notes for `p` in `cx.range` (sorted by start, then key). Every note lies
/// inside the range, is at least [`MIN_NOTE`] long and has a velocity of 1–127.
pub fn generate(p: &GenParams, cx: &Context) -> Vec<Note> {
    let (from, to) = cx.range;
    if to - from < MIN_NOTE {
        return Vec::new();
    }
    let step = p.step.clamp(PPQ / 16, cx.bar() * 4);
    let mut notes = match &p.generator {
        Generator::Rhythm(r) => rhythm(r, p.seed, step, cx),
        Generator::Euclid(e) => euclid_notes(e, step, cx),
        Generator::Seed(s) => seed(s, p.seed, step, p.follow_chords, cx),
        Generator::Stacks(s) => stacks(s, p.seed, p.follow_chords, cx),
        Generator::Shape(s) => shape(s, p.seed, step, cx),
    };
    notes.retain(|n| n.start.0 >= from && n.length.0 >= MIN_NOTE && n.start.0 + n.length.0 <= to);
    for n in &mut notes {
        n.pitch = n.pitch.min(127);
        n.velocity = n.velocity.clamp(1, 127);
    }
    notes.sort_by_key(|n| (n.start, n.pitch));
    notes.dedup_by_key(|n| (n.start, n.pitch));
    notes.truncate(MAX_NOTES);
    notes
}

/// A note at `start` lasting `length`, cut at the range end.
fn note(pitch: u8, velocity: u8, start: i64, length: i64, cx: &Context) -> Note {
    Note {
        pitch,
        velocity,
        start: Tick(start),
        length: Tick(length.min(cx.range.1 - start)),
        channel: 0,
    }
}

/// Grid steps from the range start: (index, clip tick).
fn grid(step: i64, cx: &Context) -> impl Iterator<Item = (usize, i64)> {
    let (from, to) = cx.range;
    (0..)
        .map(move |k| (k, from + k as i64 * step))
        .take_while(move |(k, t)| *t < to && *k < MAX_NOTES)
}

/// How strong the grid position `t` is: bar 1.0, beat 0.75, half beat 0.5, else 0.3.
fn weight(t: i64, cx: &Context) -> f32 {
    let pos = cx.in_bar(t);
    let beat = cx.beat();
    if pos == 0 {
        1.0
    } else if pos % beat == 0 {
        0.75
    } else if pos % (beat / 2).max(1) == 0 {
        0.5
    } else {
        0.3
    }
}

fn to_vel(v: f32) -> u8 {
    v.round().clamp(1.0, 127.0) as u8
}

fn rhythm(r: &RhythmParams, seed: u64, step: i64, cx: &Context) -> Vec<Note> {
    let mut rng = Rng::new(seed, 1);
    let variation = r.variation.clamp(0.0, 1.0);
    let accent = r.accent.clamp(0.0, 1.0);
    let length = ((step as f32 * r.gate.clamp(0.0, 1.0)) as i64).max(MIN_NOTE);
    let mut out = Vec::new();
    for (_, t) in grid(step, cx) {
        let w = weight(t, cx);
        let (roll, wobble) = (rng.unit(), rng.unit());
        let score = (1.0 - variation) * w + variation * roll;
        if r.density < 1.0 && score <= 1.0 - r.density.clamp(0.0, 1.0) {
            continue;
        }
        let base = if w >= 0.75 {
            100.0 + accent * 27.0
        } else {
            100.0 - accent * 40.0
        };
        let vel = base + (wobble - 0.5) * 16.0 * variation;
        out.push(note(r.pitch, to_vel(vel), t, length, cx));
    }
    out
}

/// The euclidean pattern: `hits` spread as evenly as possible over `steps`, shifted later
/// by `rotation` steps. More hits than steps fills every step.
pub fn euclid(hits: u8, steps: u8, rotation: u8) -> Vec<bool> {
    let n = usize::from(steps.max(1));
    let hits = usize::from(hits).min(n);
    let rot = usize::from(rotation) % n;
    let base: Vec<bool> = (0..n).map(|k| (k * hits) % n < hits).collect();
    (0..n).map(|k| base[(k + n - rot) % n]).collect()
}

fn euclid_notes(e: &EuclidParams, step: i64, cx: &Context) -> Vec<Note> {
    let length = (step / 2).max(MIN_NOTE);
    let mut out = Vec::new();
    for v in e.voices.iter().filter(|v| v.on && v.hits > 0) {
        let pattern = euclid(v.hits, v.steps, v.rotation);
        for (k, t) in grid(step, cx) {
            if pattern.get(k % pattern.len()).copied().unwrap_or(false) {
                out.push(note(v.pitch, v.velocity, t, length, cx));
            }
        }
    }
    out
}

/// One note of a melody before it is placed: offset from the motif start, index into the
/// scale pool, length, velocity.
type Line = Vec<(i64, usize, i64, u8)>;

/// The pool index nearest `idx` whose key is a chord tone.
fn nearest_chord_tone(pool: &[u8], idx: usize, classes: &[u8]) -> usize {
    (0..pool.len())
        .filter(|&i| pool.get(i).is_some_and(|p| classes.contains(&(p % 12))))
        .min_by_key(|&i| (i.abs_diff(idx), i))
        .unwrap_or(idx)
}

fn seed(s: &SeedParams, seed: u64, step: i64, follow: bool, cx: &Context) -> Vec<Note> {
    let pool = cx.pool(s.low, s.high);
    if pool.is_empty() {
        return Vec::new();
    }
    let mut rng = Rng::new(seed, 2);
    let lengths: Vec<i64> = SEED_LENGTHS
        .iter()
        .zip(s.lengths)
        .filter_map(|((l, _), on)| on.then_some(*l))
        .collect();
    let (vlo, vhi) = (s.vel_low.min(s.vel_high), s.vel_high.max(s.vel_low));
    let (from, to) = cx.range;
    let span = if s.motif_bars == 0 {
        to - from
    } else {
        (cx.bar() * i64::from(s.motif_bars)).min(to - from)
    };
    // The motif: a random walk over the scale pool.
    let mut idx = pool.len() / 2;
    let mut line: Line = Vec::new();
    let mut t = 0;
    while t < span && line.len() < MAX_NOTES {
        let len = match lengths.len() {
            0 => step,
            n => lengths.get(rng.below(n)).copied().unwrap_or(step),
        };
        let (play, leap_roll, dir, size) = (rng.unit(), rng.unit(), rng.unit(), rng.below(3));
        if play < s.density.clamp(0.0, 1.0) {
            let jump = if leap_roll < s.leap.clamp(0.0, 1.0) {
                2 + size
            } else {
                usize::from(size > 0)
            };
            idx = if dir < 0.5 {
                idx.saturating_sub(jump)
            } else {
                (idx + jump).min(pool.len() - 1)
            };
            let vel = vlo + rng.below(usize::from(vhi - vlo) + 1) as u8;
            line.push((t, idx, len, vel));
        }
        t += len;
    }
    // Place the motif over the range; repeats change a quarter of their notes by a step.
    let mut out = Vec::new();
    let mut offset = from;
    let mut first = true;
    while offset < to && out.len() < MAX_NOTES {
        for &(t, i, len, vel) in &line {
            let start = offset + t;
            if start >= to {
                break;
            }
            let mut i = i;
            if !first && rng.unit() < 0.25 {
                i = if rng.unit() < 0.5 {
                    i.saturating_sub(1)
                } else {
                    (i + 1).min(pool.len() - 1)
                };
            }
            let on_beat = (cx.clip_start + start).rem_euclid(cx.beat()) == 0;
            if follow && on_beat {
                if let Some(classes) = cx.chord_classes(start) {
                    i = nearest_chord_tone(&pool, i, &classes);
                }
            }
            let accent = if cx.in_bar(start) == 0 { 10 } else { 0 };
            if let Some(&p) = pool.get(i) {
                out.push(note(p, vel.saturating_add(accent), start, len, cx));
            }
        }
        offset += span.max(1);
        first = false;
    }
    out
}

/// Keys of a chord with the pitch classes `classes` (root first) in close position from
/// the octave below `center`, and its inversions.
fn inversions(classes: &[u8], center: u8) -> Vec<Vec<u8>> {
    let root = i32::from(*classes.first().unwrap_or(&0));
    let base = (i32::from(center) - 6 - root).div_euclid(12) * 12 + root;
    let mut close: Vec<i32> = Vec::new();
    for &c in classes {
        let mut p = base + (i32::from(c) - root).rem_euclid(12);
        while close.last().is_some_and(|l| p <= *l) {
            p += 12;
        }
        close.push(p);
    }
    (0..close.len())
        .map(|k| {
            let mut v = close.clone();
            for p in v.iter_mut().take(k) {
                *p += 12;
            }
            v.sort_unstable();
            v.iter()
                .filter_map(|p| u8::try_from(*p).ok())
                .filter(|p| *p <= 127)
                .collect()
        })
        .collect()
}

/// Sum of the distances between the keys of two chords (sizes may differ).
fn movement(a: &[u8], b: &[u8]) -> u32 {
    let avg = |v: &[u8]| v.iter().map(|p| u32::from(*p)).sum::<u32>() / v.len().max(1) as u32;
    a.iter()
        .zip(b)
        .map(|(x, y)| u32::from(x.abs_diff(*y)))
        .sum::<u32>()
        + avg(a).abs_diff(avg(b))
}

fn stacks(s: &StacksParams, seed: u64, follow: bool, cx: &Context) -> Vec<Note> {
    let (from, to) = cx.range;
    let size = usize::from(s.size.clamp(3, 5));
    // Chord segments: (start, pitch classes).
    let mut segments: Vec<(i64, Vec<u8>)> = Vec::new();
    if follow && !cx.chords.is_empty() {
        if let Some(c) = cx.chord_classes(from) {
            segments.push((from, c));
        }
        for m in cx.chords {
            let t = m.tick.0 - cx.clip_start;
            if t > from && t < to {
                segments.push((t, m.pitch_classes()));
            }
        }
    }
    if segments.is_empty() {
        let degrees = PROGRESSIONS
            .get(s.progression)
            .map_or(PROGRESSIONS[0].1, |p| p.1);
        let len = cx.bar() * i64::from(s.bars_per_chord.clamp(1, 4));
        let steps = cx.scale.kind.steps;
        let mut t = from;
        let mut k = 0;
        while t < to && k < MAX_NOTES {
            let degree = usize::from(*degrees.get(k % degrees.len()).unwrap_or(&0));
            let n = steps.len().max(1);
            let root = cx.scale.root + steps.get(degree % n).copied().unwrap_or(0);
            let keys = cx.scale.chord(48 + root % 12, size);
            segments.push((t, keys.iter().map(|p| p % 12).collect()));
            t += len;
            k += 1;
        }
    }
    let mut rng = Rng::new(seed, 4);
    let mut out = Vec::new();
    let mut prev: Option<Vec<u8>> = None;
    for (i, (start, classes)) in segments.iter().enumerate() {
        let end = segments.get(i + 1).map_or(to, |s| s.0);
        let classes: Vec<u8> = classes.iter().take(size).copied().collect();
        let options = inversions(&classes, s.center);
        let chosen = match (&prev, s.voice_leading) {
            (Some(p), true) => options.iter().min_by_key(|o| movement(o, p)),
            _ => options.first(),
        };
        let Some(mut keys) = chosen.cloned() else {
            continue;
        };
        if s.voicing == Voicing::Open && keys.len() >= 3 {
            if let Some(k) = keys.get_mut(1) {
                *k = k.saturating_add(12).min(127);
            }
        }
        let beat = cx.beat();
        let (first, every, len) = match s.rhythm {
            StackRhythm::Sustain => (0, end - start, end - start),
            StackRhythm::Beats => (0, beat, beat * 9 / 10),
            StackRhythm::Offbeats => (beat / 2, beat, beat * 4 / 10),
            StackRhythm::Eighths => (0, beat / 2, beat * 4 / 10),
        };
        let mut t = start + first;
        while t < end && out.len() < MAX_NOTES {
            let vel = to_vel(88.0 + rng.unit() * 12.0 + if t == *start { 6.0 } else { 0.0 });
            for &k in &keys {
                out.push(note(k, vel, t, len.min(end - t), cx));
            }
            t += every.max(1);
        }
        prev = Some(keys);
    }
    out
}

fn shape(s: &ShapeParams, seed: u64, step: i64, cx: &Context) -> Vec<Note> {
    let pool = cx.pool(s.low, s.high);
    if pool.is_empty() {
        return Vec::new();
    }
    let mut rng = Rng::new(seed, 5);
    let (from, to) = cx.range;
    let total = (to - from).max(1) as f32;
    let top = (pool.len() - 1) as f32;
    let mut out: Vec<Note> = Vec::new();
    for (_, t) in grid(step, cx) {
        let x = (t - from) as f32 / total * s.cycles.clamp(0.25, 64.0);
        let jitter = (rng.unit() - 0.5) * s.jitter.clamp(0.0, 1.0);
        let v = (s.contour.at(x) + jitter).clamp(0.0, 1.0);
        let i = (v * top).round() as usize;
        let Some(&p) = pool.get(i) else { continue };
        let vel = to_vel(85.0 + 20.0 * weight(t, cx) - 10.0);
        match out.last_mut() {
            Some(last) if s.tie_repeats && last.pitch == p => {
                last.length = Tick(t + step - last.start.0)
            }
            _ => out.push(note(p, vel, t, step, cx)),
        }
    }
    for n in &mut out {
        n.length = Tick(n.length.0.min(to - n.start.0));
    }
    out
}

/// Whether [`merge_into`] replaces the notes in the range or adds to them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Notes starting inside the range are removed first.
    Replace,
    /// Generated notes are added; one on the same key and start as an old note is skipped.
    Add,
}

/// The clip's notes after putting `generated` into `range` of `existing`.
pub fn merge_into(
    existing: &[Note],
    generated: &[Note],
    mode: Mode,
    range: (i64, i64),
) -> Vec<Note> {
    let mut out: Vec<Note> = match mode {
        Mode::Replace => existing
            .iter()
            .filter(|n| n.start.0 < range.0 || n.start.0 >= range.1)
            .copied()
            .collect(),
        Mode::Add => existing.to_vec(),
    };
    for g in generated {
        if mode == Mode::Replace || !out.iter().any(|n| n.pitch == g.pitch && n.start == g.start) {
            out.push(*g);
        }
    }
    out.sort_by_key(|n| (n.start, n.pitch));
    out
}

#[cfg(test)]
mod tests;
