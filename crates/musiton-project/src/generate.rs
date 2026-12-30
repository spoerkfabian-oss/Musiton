//! Note generators: fill a range of a MIDI clip with generated notes (rhythms, euclidean
//! patterns, melodies in the scale, chord progressions, contours). Ideas from the MIDI
//! generators of other DAWs, no code. Every generator is deterministic: the same
//! parameters and seed always give the same notes. The result is ordinary notes; the
//! caller turns it into one undoable edit ([`merge_into`] + `Edit::ReplaceClip`).
//!
//! The name lists below ([`Generator::NAMES`], [`PROGRESSIONS`], [`Contour::NAMES`] …) are
//! used by name over MCP: only ever append to them.

use musiton_core::scale::{Scale, SCALES};
use musiton_core::time::{TimeSig, PPQ};

use crate::chords::{chord_at, ChordMark};
use crate::model::Note;
use crate::note_edit::MIN_NOTE;
use musiton_core::time::Tick;

/// At most this many notes are generated (a guard against huge clips with tiny steps).
pub const MAX_NOTES: usize = 4096;

/// Small deterministic random numbers (SplitMix64; integer only, so every platform gives
/// the same sequence).
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(seed: u64, salt: u64) -> Self {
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
    pub(crate) fn unit(&mut self) -> f32 {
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
    /// Where the clip starts in the song (to find chords).
    pub clip_start: i64,
    /// A bar line at or before the clip start (bars of `sig` follow it).
    pub bar_origin: i64,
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

    /// Clip tick `t` counted from [`Context::bar_origin`].
    fn pos(&self, t: i64) -> i64 {
        self.clip_start + t - self.bar_origin
    }

    /// Position of clip tick `t` inside its bar.
    fn in_bar(&self, t: i64) -> i64 {
        self.pos(t).rem_euclid(self.bar())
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
            pitch: 42,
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
                v(true, 42, 8, 16, 0, 80),
                v(false, 46, 4, 16, 2, 90),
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
            high: 74,
            density: 0.8,
            lengths: [false, true, true, false],
            leap: 0.25,
            motif_bars: 2,
            vel_low: 80,
            vel_high: 110,
        }
    }
}

/// Chord progressions for [`Generator::Stacks`] as scale degrees (0 = the root's chord);
/// append only.
pub const PROGRESSIONS: [(&str, &[u8]); 10] = [
    ("I-V-vi-IV", &[0, 4, 5, 3]),
    ("vi-IV-I-V", &[5, 3, 0, 4]),
    ("I-vi-IV-V", &[0, 5, 3, 4]),
    ("ii-V-I", &[1, 4, 0, 0]),
    ("i-VI-III-VII", &[0, 5, 2, 6]),
    ("i-iv-v-i", &[0, 3, 4, 0]),
    ("i-VII-VI-VII", &[0, 6, 5, 6]),
    ("I-IV", &[0, 3]),
    ("ii-V-I-vi", &[1, 4, 0, 5]),
    ("i-VI-iv-V", &[0, 5, 3, 4]),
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
    /// How often the contour repeats in two bars.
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
            high: 74,
            cycles: 1.0,
            jitter: 0.15,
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
        Generator::Euclid(e) => euclid_notes(e, p.seed, step, cx),
        Generator::Seed(s) => seed(s, p.seed, step, p.follow_chords, cx),
        Generator::Stacks(s) => stacks(s, p.seed, p.follow_chords, cx),
        Generator::Shape(s) => shape(s, p.seed, step, p.follow_chords, cx),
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
        lyric: Default::default(),
        bend: Default::default(),
        skip: 0,
        shade: Default::default(),
    }
}

/// The grid steps inside the range, on the bar's grid: (step number counted from the bar
/// line before the clip, clip tick).
fn grid<'a>(step: i64, cx: &Context<'a>) -> impl Iterator<Item = (i64, i64)> + 'a {
    let cx = *cx;
    let (from, to) = cx.range;
    let off = cx.pos(from).rem_euclid(step);
    let first = if off == 0 { from } else { from + step - off };
    (0..)
        .map(move |k| first + k * step)
        .take_while(move |t| *t < to)
        .take(MAX_NOTES)
        .map(move |t| (cx.pos(t).div_euclid(step), t))
}

/// How strong clip tick `t` is: bar 1.0, beat 0.75, half beat 0.5, else 0.3.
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

/// `i` moved back into `0..len` by bouncing off the ends.
fn reflect(i: i64, len: usize) -> usize {
    let top = len.saturating_sub(1) as i64;
    let i = if i < 0 { -i } else { i };
    let i = if i > top { 2 * top - i } else { i };
    i.clamp(0, top) as usize
}

fn rhythm(r: &RhythmParams, seed: u64, step: i64, cx: &Context) -> Vec<Note> {
    let variation = r.variation.clamp(0.0, 1.0);
    let accent = r.accent.clamp(0.0, 1.0);
    let density = r.density.clamp(0.0, 1.0);
    let length = ((step as f32 * r.gate.clamp(0.0, 1.0)) as i64).max(MIN_NOTE);
    let per_bar = (cx.bar() / step).max(1);
    let mut out = Vec::new();
    for (k, t) in grid(step, cx) {
        let w = weight(t, cx);
        let (bar, slot) = (k.div_euclid(per_bar), k.rem_euclid(per_bar));
        // The same rolls every bar make a groove; the second half of every 4th bar is a
        // small fill with more variation.
        let fill = bar.rem_euclid(4) == 3 && slot * 2 >= per_bar;
        let salt = if fill {
            5000 + (bar as u64) * 64 + slot as u64
        } else {
            1000 + slot as u64
        };
        let mut rng = Rng::new(seed, salt);
        let var = if fill {
            (variation + 0.3).min(1.0)
        } else {
            variation
        };
        let (roll, wobble) = (rng.unit(), rng.unit());
        let score = (1.0 - var) * w + var * roll;
        if density < 1.0 && score <= 1.0 - density {
            continue;
        }
        // Bar 127, beat, off-beat eighth, sixteenth: softer the more accent.
        let base = 127.0 - accent * (1.0 - w) * 110.0;
        let spread = (16.0 * variation).max(if r.pitch == 36 { 0.0 } else { 6.0 });
        out.push(note(
            r.pitch,
            to_vel(base + (wobble - 0.5) * spread),
            t,
            length,
            cx,
        ));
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

/// General MIDI keys the euclid voices treat specially.
const KICK: u8 = 36;
const CLOSED_HAT: u8 = 42;
const OPEN_HAT: u8 = 46;

fn euclid_notes(e: &EuclidParams, seed: u64, step: i64, cx: &Context) -> Vec<Note> {
    let length = (step / 2).max(MIN_NOTE);
    let hit = |pattern: &[bool], k: i64| {
        pattern
            .get(k.rem_euclid(pattern.len().max(1) as i64) as usize)
            .copied()
            .unwrap_or(false)
    };
    let on = |v: &&EuclidVoice| v.on && v.hits > 0;
    // An open hat cuts the closed hat on the same step.
    let open: Vec<Vec<bool>> = e
        .voices
        .iter()
        .filter(on)
        .filter(|v| v.pitch == OPEN_HAT)
        .map(|v| euclid(v.hits, v.steps, v.rotation))
        .collect();
    let mut out = Vec::new();
    for (i, v) in e.voices.iter().enumerate().filter(|(_, v)| on(v)) {
        let pattern = euclid(v.hits, v.steps, v.rotation);
        // Busy voices (hats, percussion) get accents; only the kick stays exact.
        let busy = usize::from(v.hits) * 4 > usize::from(v.steps);
        let mut rng = Rng::new(seed, 30 + i as u64);
        for (k, t) in grid(step, cx) {
            let human = rng.unit() - 0.5;
            if !hit(&pattern, k) || (v.pitch == CLOSED_HAT && open.iter().any(|o| hit(o, k))) {
                continue;
            }
            let vel = f32::from(v.velocity);
            let vel = if busy {
                vel * (0.7 + 0.3 * weight(t, cx)) + human * 8.0
            } else if v.pitch == KICK {
                vel
            } else {
                vel + human * 4.0
            };
            out.push(note(v.pitch, to_vel(vel), t, length, cx));
        }
    }
    out
}

/// One note of a melody before it is placed: offset from the motif start, index into the
/// scale pool, length.
type Line = Vec<(i64, usize, i64)>;

/// The pool index nearest `idx` whose key is in `classes`.
fn nearest_chord_tone(pool: &[u8], idx: usize, classes: &[u8]) -> usize {
    (0..pool.len())
        .filter(|&i| pool.get(i).is_some_and(|p| classes.contains(&(p % 12))))
        .min_by_key(|&i| (i.abs_diff(idx), i))
        .unwrap_or(idx)
}

/// A rhythm cell `len` long from the allowed note lengths (eighths most often; a
/// sixteenth comes in pairs, so the next note is back on the eighth grid).
fn cell(lengths: &[i64], len: i64, rng: &mut Rng) -> Vec<i64> {
    let weight = |l: i64| -> usize {
        if l < PPQ / 2 {
            2
        } else if l == PPQ / 2 {
            5
        } else {
            3
        }
    };
    let mut out = Vec::new();
    let mut left = len;
    while left > 0 && out.len() < 64 {
        let fits: Vec<i64> = lengths.iter().copied().filter(|l| *l <= left).collect();
        let total: usize = fits.iter().map(|l| weight(*l)).sum();
        let mut pick = rng.below(total);
        let Some(l) = fits.iter().copied().find(|l| {
            let w = weight(*l);
            let found = pick < w;
            pick = pick.saturating_sub(w);
            found
        }) else {
            out.push(left);
            break;
        };
        let pair = l < PPQ / 2 && left >= 2 * l;
        out.push(l);
        left -= l;
        if pair {
            out.push(l);
            left -= l;
        }
    }
    out
}

fn seed(s: &SeedParams, seed: u64, step: i64, follow: bool, cx: &Context) -> Vec<Note> {
    let pool = cx.pool(s.low, s.high);
    if pool.is_empty() {
        return Vec::new();
    }
    let mut rng = Rng::new(seed, 2);
    let mut lengths: Vec<i64> = SEED_LENGTHS
        .iter()
        .zip(s.lengths)
        .filter_map(|((l, _), on)| on.then_some(*l))
        .collect();
    if lengths.is_empty() {
        lengths.push(step);
    }
    let (vlo, vhi) = (
        f32::from(s.vel_low.min(s.vel_high)),
        f32::from(s.vel_high.max(s.vel_low)),
    );
    let (beat, bar) = (cx.beat(), cx.bar());
    // The melody starts on the first eighth of the bar grid in the range.
    let (from, to) = {
        let (from, to) = cx.range;
        let off = cx.pos(from).rem_euclid(PPQ / 2);
        let start = if off == 0 { from } else { from + PPQ / 2 - off };
        (if start + MIN_NOTE <= to { start } else { from }, to)
    };
    let span = if s.motif_bars == 0 {
        to - from
    } else {
        (bar * i64::from(s.motif_bars)).min(to - from)
    }
    .max(1);
    // The last beat of a phrase is a breath.
    let end = if span >= 2 * beat { span - beat } else { span };
    let centre = pool.len() / 2;
    let mut idx = match cx.chord_classes(from).filter(|_| follow) {
        Some(c) => nearest_chord_tone(&pool, centre, &c),
        None => centre,
    };
    // Two rhythm cells (odd and even bars of the motif), repeated through it.
    let cell_len = lengths.iter().copied().max().unwrap_or(beat).max(beat);
    let cells = [
        cell(&lengths, cell_len, &mut rng),
        cell(&lengths, cell_len, &mut rng),
    ];
    let density = s.density.clamp(0.0, 1.0);
    let leap = s.leap.clamp(0.0, 1.0);
    let mut line: Line = Vec::new();
    let (mut t, mut last_dir, mut last_jump) = (0, 1i64, 0i64);
    'walk: while t < end {
        let cells_here = cells
            .get(((t / bar) % 2) as usize)
            .map_or(&[][..], |c| &c[..]);
        if cells_here.is_empty() {
            break;
        }
        for &len in cells_here {
            if t >= end || line.len() >= MAX_NOTES {
                break 'walk;
            }
            let len = len.min(end - t);
            let (play, r_leap, r_rep, r_dir, size) = (
                rng.unit(),
                rng.unit(),
                rng.unit(),
                rng.unit(),
                rng.below(3) as i64,
            );
            if line.is_empty() || play < density {
                if !line.is_empty() {
                    // After a leap, step back; otherwise mostly steps, pulled to the middle.
                    let (dir, jump) = if last_jump >= 2 {
                        (-last_dir, 1)
                    } else {
                        let jump = if r_leap < leap {
                            2 + size
                        } else if r_rep < 0.12 {
                            0
                        } else {
                            1
                        };
                        let pull = (centre as f32 - idx as f32) / pool.len() as f32;
                        (if r_dir < 0.5 + 0.35 * pull { 1 } else { -1 }, jump)
                    };
                    idx = reflect(idx as i64 + dir * jump, pool.len());
                    (last_dir, last_jump) = (dir, jump);
                }
                line.push((t, idx, len));
            }
            t += len;
        }
    }
    // The last note lasts until the breath.
    if let Some(last) = line.last_mut() {
        last.2 = (end - last.0).max(last.2.min(span - last.0));
    }
    // Place the motif over the range: the 2nd copy repeats it, the 3rd moves it up, the
    // 4th changes its last two notes. Phrases end like question and answer.
    let steps = cx.scale.kind.steps;
    let degree =
        |i: usize| (cx.scale.root + steps.get(i % steps.len().max(1)).copied().unwrap_or(0)) % 12;
    let mut out = Vec::new();
    let mut offset = from;
    let mut copy = 0;
    while offset < to && out.len() < MAX_NOTES {
        let shift = if copy % 4 == 2 {
            1 + rng.below(2) as i64
        } else {
            0
        };
        let final_copy = offset + span >= to;
        for (n, &(t, i, len)) in line.iter().enumerate() {
            let start = offset + t;
            if start >= to {
                break;
            }
            let is_last = line.get(n + 1).is_none_or(|next| offset + next.0 >= to);
            let mut i = reflect(i as i64 + shift, pool.len());
            if copy % 4 == 3 && n + 2 >= line.len() {
                let d = if rng.unit() < 0.5 { -1 } else { 1 };
                i = reflect(i as i64 + d, pool.len());
            }
            let chord = cx.chord_classes(start).filter(|_| follow);
            if is_last {
                let targets = if final_copy {
                    vec![degree(0)]
                } else if copy % 2 == 0 {
                    vec![degree(1), degree(4)]
                } else {
                    vec![degree(0), degree(2)]
                };
                let wanted = match chord {
                    Some(c) => {
                        let both: Vec<u8> =
                            targets.iter().copied().filter(|x| c.contains(x)).collect();
                        if both.is_empty() {
                            c
                        } else {
                            both
                        }
                    }
                    None => targets,
                };
                i = nearest_chord_tone(&pool, i, &wanted);
            } else if cx.pos(start).rem_euclid(beat) == 0 {
                if let Some(c) = chord {
                    i = nearest_chord_tone(&pool, i, &c);
                }
            }
            let w = weight(start, cx);
            let vel =
                vlo + (vhi - vlo) * w + (rng.unit() - 0.5) * 8.0 - if is_last { 8.0 } else { 0.0 };
            if let Some(&p) = pool.get(i) {
                out.push(note(p, to_vel(vel), start, len, cx));
            }
        }
        offset += span;
        copy += 1;
    }
    out
}

/// The tones of a chord with the pitch classes `classes` (root first) in stacking order —
/// root, third (or sus), fifth, seventh or sixth, then the extensions — cut to `size` by
/// leaving out extensions first, then the fifth.
pub(crate) fn chord_tones(classes: &[u8], size: usize) -> Vec<u8> {
    let Some(&root) = classes.first() else {
        return Vec::new();
    };
    let rel = |c: u8| (c % 12 + 12 - root % 12) % 12;
    let has = |i: u8| classes.iter().any(|c| rel(*c) == i);
    let third = [4u8, 3, 5, 2].into_iter().find(|i| has(*i));
    let fifth = [7u8, 6, 8].into_iter().find(|i| has(*i));
    let seventh = [10u8, 11, 9].into_iter().find(|i| has(*i));
    let mut ext: Vec<u8> = classes
        .iter()
        .map(|c| rel(*c))
        .filter(|i| *i != 0 && Some(*i) != third && Some(*i) != fifth && Some(*i) != seventh)
        .collect();
    ext.sort_unstable();
    ext.dedup();
    let total = 1
        + usize::from(third.is_some())
        + usize::from(fifth.is_some())
        + usize::from(seventh.is_some())
        + ext.len();
    let mut drop = total.saturating_sub(size.max(1));
    let cut = drop.min(ext.len());
    ext.truncate(ext.len() - cut);
    drop -= cut;
    let fifth = fifth.filter(|_| drop == 0);
    let mut order = vec![0];
    order.extend(third);
    order.extend(fifth);
    order.extend(seventh);
    order.extend(ext);
    order.truncate(size.max(1));
    order.iter().map(|i| (root + i) % 12).collect()
}

/// Close-position voicings of `classes` (stacking order) around `center`: every inversion
/// in two octaves whose lowest key is not below `center - 12`.
fn voicings(classes: &[u8], center: u8) -> Vec<Vec<u8>> {
    let Some(&first) = classes.first() else {
        return Vec::new();
    };
    let root = i32::from(first);
    let center = i32::from(center);
    let base = (center - 1 - root).div_euclid(12) * 12 + root;
    let mut close: Vec<i32> = Vec::new();
    for &c in classes {
        let mut p = base + (i32::from(c) - root).rem_euclid(12);
        while close.last().is_some_and(|l| p <= *l) {
            p += 12;
        }
        close.push(p);
    }
    let in_range = |v: &[i32]| v.iter().all(|p| (0..=127).contains(p));
    let mut out = Vec::new();
    for shift in [0, -12] {
        for k in 0..close.len() {
            let mut v: Vec<i32> = close.iter().map(|p| p + shift).collect();
            for p in v.iter_mut().take(k) {
                *p += 12;
            }
            v.sort_unstable();
            if in_range(&v) && v.first().is_some_and(|l| *l >= center - 12) {
                out.push(v.iter().map(|p| *p as u8).collect());
            }
        }
    }
    // A center near either end of the keyboard: the close voicing moved by whole octaves
    // until it fits, so no chord is left out.
    if out.is_empty() {
        let mut v = close;
        while v.first().is_some_and(|l| *l < 0) {
            v.iter_mut().for_each(|p| *p += 12);
        }
        while v.last().is_some_and(|h| *h > 127) && v.first().is_some_and(|l| *l >= 12) {
            v.iter_mut().for_each(|p| *p -= 12);
        }
        if in_range(&v) {
            out.push(v.iter().map(|p| *p as u8).collect());
        }
    }
    out
}

/// The chord of `classes` around `center`, nearest to the chord `before` it.
pub(crate) fn voiced(classes: &[u8], center: u8, before: Option<&[u8]>) -> Option<Vec<u8>> {
    let score = |o: &Vec<u8>| {
        let off = average(o).abs_diff(i32::from(center));
        before.map_or(off, |b| movement(o, b) + off / 2)
    };
    voicings(classes, center).into_iter().min_by_key(score)
}

/// Average key of a chord.
fn average(v: &[u8]) -> i32 {
    v.iter().map(|p| i32::from(*p)).sum::<i32>() / v.len().max(1) as i32
}

/// Sum of the distances between the keys of two chords (sizes may differ).
fn movement(a: &[u8], b: &[u8]) -> u32 {
    a.iter()
        .zip(b)
        .map(|(x, y)| u32::from(x.abs_diff(*y)))
        .sum::<u32>()
        + average(a).abs_diff(average(b))
}

/// Pitch classes of the progression's chord on scale degree `degree`, followed by
/// `next` (stacking order).
fn degree_chord(scale: Scale, degree: usize, next: usize, size: usize) -> Vec<u8> {
    // Pentatonic and blues scales build their chords from the major or minor scale.
    let parent = if scale.kind.steps.len() == 7 {
        scale
    } else {
        Scale {
            root: scale.root,
            kind: if scale.kind.steps.contains(&4) {
                SCALES[0]
            } else {
                SCALES[1]
            },
        }
    };
    let steps = parent.kind.steps;
    let root_of = |d: usize| 48 + (parent.root + steps.get(d % 7).copied().unwrap_or(0)) % 12;
    let odd = |d: usize| {
        let triad = parent.chord(root_of(d), 3);
        matches!(
            (triad.get(1).zip(triad.first()), triad.get(2).zip(triad.first())),
            (Some((t, r)), Some((f, _))) if matches!((t - r, f - r), (3, 6) | (4, 8))
        )
    };
    // A diminished or augmented chord is swapped for the chord a third below, or for the
    // chord on the fifth when that one is odd too (harmonic minor).
    let degree = match (odd(degree), odd((degree + 5) % 7)) {
        (false, _) => degree,
        (true, false) => (degree + 5) % 7,
        (true, true) => 4,
    };
    let mut keys = parent.chord(root_of(degree), size);
    // A 9th a semitone above the root rubs: take the 11th instead.
    if let (Some(&r), Some(ninth)) = (keys.first(), keys.get(4).copied()) {
        if (ninth - r) % 12 == 1 {
            if let (Some(k), Some(&eleventh)) = (keys.get_mut(4), parent.chord(r, 6).get(5)) {
                *k = eleventh;
            }
        }
    }
    // In minor keys the chord on the fifth before the root gets a major third.
    let minor = steps.get(2) == Some(&3);
    if minor && degree == 4 && next == 0 {
        let root = keys.first().copied();
        if let (Some(r), Some(third)) = (root, keys.get_mut(1)) {
            if *third - r == 3 {
                *third += 1;
            }
        }
    }
    keys.iter().map(|k| k % 12).collect()
}

fn stacks(s: &StacksParams, seed: u64, follow: bool, cx: &Context) -> Vec<Note> {
    let (from, to) = cx.range;
    let size = usize::from(s.size.clamp(3, 5));
    // Chord segments: (start, pitch classes in stacking order).
    let mut segments: Vec<(i64, Vec<u8>)> = Vec::new();
    let without_bass = |m: &ChordMark| chord_tones(&m.above_bass(), size);
    if follow && !cx.chords.is_empty() {
        if let Some(m) = chord_at(cx.chords, Tick(cx.clip_start + from)) {
            segments.push((from, without_bass(m)));
        }
        for m in cx.chords {
            let t = m.tick.0 - cx.clip_start;
            if t > from && t < to {
                segments.push((t, without_bass(m)));
            }
        }
    }
    // The progression plays where the chord lane has no chord yet: the whole range, or up
    // to the lane's first chord in it.
    let until = segments.first().map_or(to, |s| s.0);
    if until > from {
        let degrees = PROGRESSIONS
            .get(s.progression)
            .map_or(PROGRESSIONS[0].1, |p| p.1);
        let len = cx.bar() * i64::from(s.bars_per_chord.clamp(1, 4));
        let at = |k: i64| {
            let n = degrees.len().max(1) as i64;
            usize::from(*degrees.get(k.rem_euclid(n) as usize).unwrap_or(&0))
        };
        // Chords change on bar lines, counted from the bar before the clip.
        let mut fill = Vec::new();
        let mut t = from;
        while t < until && fill.len() < MAX_NOTES {
            let k = cx.pos(t).div_euclid(len);
            fill.push((t, degree_chord(cx.scale, at(k), at(k + 1), size)));
            t = (k + 1) * len - (cx.clip_start - cx.bar_origin);
        }
        segments.splice(0..0, fill);
    }
    let mut rng = Rng::new(seed, 4);
    let mut out = Vec::new();
    let mut prev: Option<Vec<u8>> = None;
    for (i, (start, classes)) in segments.iter().enumerate() {
        let end = segments.get(i + 1).map_or(to, |s| s.0);
        let before = prev.as_deref().filter(|_| s.voice_leading);
        let Some(close) = voiced(classes, s.center, before) else {
            continue;
        };
        let mut keys = close.clone();
        if s.voicing == Voicing::Open && keys.len() >= 3 {
            if let Some(k) = keys.get_mut(1) {
                *k = k.saturating_add(12).min(127);
            }
        }
        // Hits on the beat grid of the bar (not of the chord's start).
        let (beat, eighth) = (cx.beat(), PPQ / 2);
        let (offset, every, len) = match s.rhythm {
            StackRhythm::Sustain => (0, end - start, end - start),
            StackRhythm::Beats => (0, beat, beat * 9 / 10),
            StackRhythm::Offbeats => (eighth, PPQ, PPQ * 4 / 10),
            StackRhythm::Eighths => (0, eighth, PPQ * 4 / 10),
        };
        let every = every.max(1);
        let phase = (cx.pos(*start) - offset).rem_euclid(every);
        let mut t = if s.rhythm == StackRhythm::Sustain || phase == 0 {
            *start
        } else {
            start + every - phase
        };
        let top = keys.iter().copied().max();
        let mut first = true;
        while t < end && out.len() < MAX_NOTES {
            let vel = 88.0 + rng.unit() * 12.0 + if first { 6.0 } else { 0.0 };
            for &k in &keys {
                let v = vel + if Some(k) == top { 4.0 } else { 0.0 };
                out.push(note(k, to_vel(v), t, len.min(end - t), cx));
            }
            first = false;
            t += every;
        }
        prev = Some(close);
    }
    out
}

fn shape(s: &ShapeParams, seed: u64, step: i64, follow: bool, cx: &Context) -> Vec<Note> {
    let pool = cx.pool(s.low, s.high);
    if pool.is_empty() {
        return Vec::new();
    }
    let step = step.max(PPQ / 2);
    let mut rng = Rng::new(seed, 5);
    let (from, beat) = (cx.range.0, cx.beat());
    let cycle = (2 * cx.bar()) as f32 / s.cycles.clamp(0.25, 64.0);
    let top = (pool.len() - 1) as f32;
    let mut out: Vec<Note> = Vec::new();
    for (_, t) in grid(step, cx) {
        let jitter = (rng.unit() - 0.5) * s.jitter.clamp(0.0, 1.0);
        let x = (t - from) as f32 / cycle;
        // The last eighth of each cycle is a breath.
        if x.rem_euclid(1.0) >= 0.875 {
            continue;
        }
        let v = (s.contour.at(x) + jitter).clamp(0.0, 1.0);
        let mut i = (v * top).round() as usize;
        let on_beat = cx.pos(t).rem_euclid(beat) == 0;
        if let Some(c) = cx.chord_classes(t).filter(|_| follow && on_beat) {
            i = nearest_chord_tone(&pool, i, &c);
        }
        let Some(&p) = pool.get(i) else { continue };
        let vel = to_vel(75.0 + 20.0 * weight(t, cx) + if v > 0.9 { 6.0 } else { 0.0 });
        match out.last_mut() {
            // Repeats are tied, but never across a beat.
            Some(last)
                if s.tie_repeats
                    && last.pitch == p
                    && last.start.0 + last.length.0 == t
                    && !on_beat =>
            {
                last.length = Tick(last.length.0 + step);
            }
            _ => out.push(note(p, vel, t, step, cx)),
        }
    }
    let to = cx.range.1;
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
