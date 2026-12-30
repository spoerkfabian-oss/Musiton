//! An instrument track as sheet music: note values, voices, clefs, accidentals and beams.
//! Pure data; [`layout`] places it on paper.

pub mod layout;

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use musiton_core::ids::TrackId;
use musiton_core::scale::Scale;
use musiton_core::{Tick, TimeSig, PPQ};

use crate::{Clip, Project};

/// Most bars of a score (a wrong note far behind the song must not fill the memory).
const MAX_BARS: i64 = 2_000;
/// Where a piano score is split into two staves.
const MIDDLE_C: u8 = 60;

/// The clef of a staff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clef {
    /// Treble (G) clef.
    Treble,
    /// Treble clef, sounding an octave higher than written.
    TrebleUp,
    /// Bass (F) clef.
    Bass,
    /// Bass clef, sounding an octave lower than written.
    BassDown,
    /// Drums.
    Percussion,
}

impl Clef {
    /// The step (see [`Head::step`]) on the lowest line.
    pub fn bottom(self) -> i32 {
        match self {
            Self::Treble | Self::Percussion => 30,
            Self::TrebleUp => 37,
            Self::Bass => 18,
            Self::BassDown => 11,
        }
    }
}

/// Which staves a score has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Staves {
    /// What fits the notes.
    #[default]
    Auto,
    /// One staff with a treble clef.
    Treble,
    /// One staff with a bass clef.
    Bass,
    /// Two staves, split at middle C.
    Piano,
    /// A drum staff.
    Drums,
}

/// How a track is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScoreOptions {
    /// The staves.
    pub staves: Staves,
    /// Shortest note value: 8, 16 or 32.
    pub shortest: u8,
    /// With the lyrics.
    pub lyrics: bool,
    /// With the names of the chord lane.
    pub chords: bool,
}

impl Default for ScoreOptions {
    fn default() -> Self {
        Self {
            staves: Staves::Auto,
            shortest: 16,
            lyrics: true,
            chords: true,
        }
    }
}

/// A note value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Value {
    /// 0 = whole, 1 = half, 2 = quarter … 5 = 32nd.
    pub power: u8,
    /// Dots (0 or 1).
    pub dots: u8,
}

impl Value {
    fn of(ticks: i64) -> Option<Self> {
        (0..=5).find_map(|power| {
            let plain = (4 * PPQ) >> power;
            let dots = [plain, plain * 3 / 2].iter().position(|t| *t == ticks)?;
            Some(Self {
                power,
                dots: dots as u8,
            })
        })
    }

    /// Beams or flags it has.
    pub fn beams(self) -> usize {
        usize::from(self.power.saturating_sub(2))
    }
}

/// A note head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
    /// MIDI key.
    pub pitch: u8,
    /// Height as written: 7 per octave, C4 = 28.
    pub step: i32,
    /// Sharps (+) or flats (-) of the pitch.
    pub alter: i8,
    /// The accidental to print (0 = natural).
    pub accidental: Option<i8>,
    /// Goes on from the note before.
    pub tie_from: bool,
    /// Goes on in the next note.
    pub tie_to: bool,
    /// A cross instead of a head (cymbals).
    pub cross: bool,
}

/// A chord, a note or a rest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// Ticks after the start of the bar.
    pub pos: i64,
    /// Length in ticks.
    pub len: i64,
    /// Its value on paper.
    pub value: Value,
    /// Three in the time of two.
    pub triplet: bool,
    /// A rest for the whole bar.
    pub bar_rest: bool,
    /// Heads from low to high (none = a rest).
    pub heads: Vec<Head>,
    /// What is sung on it.
    pub lyric: String,
}

impl Event {
    /// Whether it is a rest.
    pub fn is_rest(&self) -> bool {
        self.heads.is_empty()
    }
}

/// A bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Measure {
    /// Number, from 1.
    pub number: i64,
    /// Start in the song.
    pub tick: Tick,
    /// The time signature.
    pub sig: TimeSig,
    /// Key signature: sharps (+) or flats (-).
    pub fifths: i8,
    /// Per staff two voices; the second is mostly empty and has no rests.
    pub staves: Vec<[Vec<Event>; 2]>,
    /// Chord names at their places (ticks after the start of the bar).
    pub chords: Vec<(i64, String)>,
}

impl Measure {
    /// Whether nothing is played in it.
    pub fn is_empty(&self) -> bool {
        let events = self.staves.iter().flatten().flatten();
        self.chords.is_empty() && events.clone().all(Event::is_rest)
    }
}

/// The sheet music of a track.
#[derive(Debug, Clone, PartialEq)]
pub struct Score {
    /// Name of the track.
    pub part: String,
    /// Tempo at the start (quarter notes per minute).
    pub bpm: f64,
    /// One clef per staff, from the top.
    pub clefs: Vec<Clef>,
    /// The bars.
    pub measures: Vec<Measure>,
}

/// A note with its place in the song.
#[derive(Debug, Clone)]
struct Played {
    start: i64,
    end: i64,
    pitch: u8,
    lyric: String,
}

/// Notes that start and end together.
#[derive(Debug, Clone)]
struct Struck {
    start: i64,
    end: i64,
    pitches: Vec<u8>,
    lyric: String,
}

impl Score {
    /// Writes track `id`; `None` if it is gone or has no notes.
    pub fn of(p: &Project, id: TrackId, options: &ScoreOptions) -> Option<Self> {
        let track = p.track(id)?;
        let meter = p.meter();
        let last_bar = meter.bar_tick(MAX_BARS).0;
        let mut notes = Vec::new();
        for clip in &track.clips {
            let Clip::Midi(m) = clip else { continue };
            for n in &m.notes {
                if n.start.0 < 0 || n.start.0 >= m.length.0 {
                    continue;
                }
                let start = m.start.0 + n.start.0;
                let end = (start + n.length.0).min(m.start.0 + m.length.0);
                if start >= 0 && end > start && end <= last_bar {
                    notes.push(Played {
                        start,
                        end,
                        pitch: n.pitch.min(127),
                        lyric: n.lyric.shown(),
                    });
                }
            }
        }
        let end = notes.iter().map(|n| n.end).max()?;
        let bars: Vec<(i64, Tick, TimeSig)> = (0..=meter.bar_index(Tick(end - 1)))
            .map(|b| (b, meter.bar_tick(b), meter.sig_of_bar(b)))
            .collect();
        let shortest = match options.shortest {
            value @ (8 | 32) => i64::from(value),
            _ => 16,
        };
        let grid = Grid::new(&bars, &notes, shortest);
        // A note just before the end must not be rounded out of the last bar.
        let last = bars.last().map_or(0, |b| b.1 .0 + b.2.ticks_per_bar());
        let latest = last - grid.at(last - 1).cell;
        for n in &mut notes {
            let start = grid.snap(n.start).min(latest);
            n.end = grid.snap(n.end).max(start + grid.at(start).cell);
            n.start = start;
        }
        notes.sort_by_key(|n| (n.start, n.pitch));
        notes.dedup_by_key(|n| (n.start, n.pitch));

        let drums = match options.staves {
            Staves::Auto => track.is_drums(),
            other => other == Staves::Drums,
        };
        let clefs = clefs(options.staves, drums, &notes);
        let guess = guessed_key(&notes);
        let mut parts: Vec<Vec<Played>> = vec![Vec::new(); clefs.len()];
        for n in notes {
            let lower = clefs.len() > 1 && n.pitch < MIDDLE_C;
            if let Some(part) = parts.get_mut(usize::from(lower)) {
                part.push(n);
            }
        }
        let voices: Vec<[Vec<Struck>; 2]> =
            parts.into_iter().map(|n| voices(n, &grid, drums)).collect();
        let mut measures = Vec::with_capacity(bars.len());
        for (bar, tick, sig) in bars {
            let fifths = match p.keys.at(tick) {
                _ if drums => 0,
                Some(scale) => fifths(&scale),
                None => guess,
            };
            let staves = voices.iter().map(|v| {
                let mut staff = [0, 1].map(|i| grid.bar(&v[i], tick.0, sig, i == 0));
                let empty = |v: &[Event]| v.iter().all(Event::is_rest);
                // A tied note stays in the voice it began in.
                let tied = |v: &[Event]| {
                    let mut heads = v.iter().flat_map(|e| &e.heads);
                    heads.any(|h| h.tie_from || h.tie_to)
                };
                if empty(&staff[0]) && tied(&staff[1]) {
                    staff = [Vec::new(), grid.bar(&v[1], tick.0, sig, true)];
                } else if empty(&staff[0]) && !empty(&staff[1]) {
                    staff = [grid.bar(&v[1], tick.0, sig, true), Vec::new()];
                }
                write_pitches(&mut staff, fifths, drums);
                if !options.lyrics {
                    for e in staff.iter_mut().flatten() {
                        e.lyric.clear();
                    }
                }
                staff
            });
            let staves = staves.collect();
            let end = tick.0 + sig.ticks_per_bar();
            let within = p.chords.iter().filter(|_| options.chords && !drums);
            let chords = within
                .filter(|c| (tick.0..end).contains(&c.tick.0))
                .map(|c| (c.tick.0 - tick.0, chord_name(c, fifths)))
                .collect();
            measures.push(Measure {
                number: bar + 1,
                tick,
                sig,
                fifths,
                staves,
                chords,
            });
        }
        Some(Self {
            part: track.name.clone(),
            bpm: p.tempo.bpm_at(0.0),
            clefs,
            measures,
        })
    }
}

/// Ticks of a beat as it is felt: a dotted quarter in 6/8, at least a quarter in 4/4.
fn beat(sig: TimeSig) -> i64 {
    let unit = sig.ticks_per_beat();
    if sig.den >= 8 && sig.num.is_multiple_of(3) {
        unit * 3
    } else {
        unit.min(PPQ)
    }
}

/// How one beat is divided.
#[derive(Debug, Clone, Copy)]
struct Beat {
    start: i64,
    len: i64,
    /// Smallest step.
    cell: i64,
    triplet: bool,
}

/// The beats of the song with their divisions.
struct Grid(Vec<Beat>);

impl Grid {
    /// Listens in every beat whether it is played straight or in triplets.
    fn new(bars: &[(i64, Tick, TimeSig)], notes: &[Played], shortest: i64) -> Self {
        let mut beats = Vec::new();
        for (_, tick, sig) in bars {
            let len = beat(*sig);
            let mut cell = 4 * PPQ / shortest;
            while cell > 1 && len % cell != 0 {
                cell /= 2;
            }
            for i in 0..sig.ticks_per_bar() / len {
                beats.push(Beat {
                    start: tick.0 + i * len,
                    len,
                    cell,
                    triplet: false,
                });
            }
        }
        let mut grid = Self(beats);
        let mut starts: BTreeMap<usize, Vec<i64>> = BTreeMap::new();
        for n in notes {
            let i = grid.index(n.start);
            starts.entry(i).or_default().push(n.start);
        }
        for (i, starts) in starts {
            let Some(b) = grid.0.get_mut(i).filter(|b| b.len == PPQ) else {
                continue;
            };
            let off = |cell: i64| {
                let miss = |t: &i64| {
                    let r = (t - b.start) % cell;
                    r.min(cell - r).pow(2)
                };
                starts.iter().map(miss).sum::<i64>() as f64 / starts.len() as f64
            };
            // Triplets must fit much better, not only a little.
            let (mut best, mut cell) = (off(b.cell), b.cell);
            for triplet in [PPQ / 3, PPQ / 6] {
                let miss = off(triplet);
                if best > 30.0 * 30.0 && miss < 0.25 * best && triplet * 2 >= b.cell {
                    (best, cell) = (miss, triplet);
                }
            }
            b.triplet = cell != b.cell;
            b.cell = cell;
        }
        grid
    }

    fn index(&self, tick: i64) -> usize {
        let i = self.0.partition_point(|b| b.start <= tick);
        i.saturating_sub(1)
    }

    /// The beat at `tick`.
    fn at(&self, tick: i64) -> Beat {
        let none = Beat {
            start: 0,
            len: PPQ,
            cell: PPQ / 4,
            triplet: false,
        };
        self.0.get(self.index(tick)).copied().unwrap_or(none)
    }

    fn snap(&self, tick: i64) -> i64 {
        let b = self.at(tick);
        let steps = (tick - b.start + b.cell / 2).div_euclid(b.cell);
        b.start + steps * b.cell
    }

    /// The bar that starts at `tick` with what is played in it. `rests`: fill the gaps.
    fn bar(&self, struck: &[Struck], tick: i64, sig: TimeSig, rests: bool) -> Vec<Event> {
        let len = sig.ticks_per_bar();
        let end = tick + len;
        let mut out = Vec::new();
        let mut at = tick;
        let first = struck.partition_point(|s| s.end <= tick);
        let here = struck.iter().skip(first).take_while(|s| s.start < end);
        for s in here {
            let (from, to) = (s.start.max(tick), s.end.min(end));
            if rests && from > at {
                self.write(None, at, from, tick, sig, &mut out);
            }
            self.write(Some(s), from, to, tick, sig, &mut out);
            at = to;
        }
        if out.is_empty() && rests {
            return vec![Event {
                pos: 0,
                len,
                value: Value { power: 0, dots: 0 },
                triplet: false,
                bar_rest: true,
                heads: Vec::new(),
                lyric: String::new(),
            }];
        }
        if rests && at < end {
            self.write(None, at, end, tick, sig, &mut out);
        }
        out
    }

    /// Writes `from..to` of `struck` (`None` = a rest) in the bar at `bar` with as many
    /// tied values as it needs.
    fn write(
        &self,
        struck: Option<&Struck>,
        from: i64,
        to: i64,
        bar: i64,
        sig: TimeSig,
        out: &mut Vec<Event>,
    ) {
        let mut at = from;
        while at < to {
            let (len, value, triplet) = self.value(at, to, bar, sig, struck.is_none());
            let heads = struck.map_or(Vec::new(), |s| {
                let head = |pitch: &u8| Head {
                    pitch: *pitch,
                    step: 0,
                    alter: 0,
                    accidental: None,
                    tie_from: at > s.start,
                    tie_to: at + len < s.end,
                    cross: false,
                };
                s.pitches.iter().map(head).collect()
            });
            let first = struck.filter(|s| s.start == at);
            out.push(Event {
                pos: at - bar,
                len,
                value,
                triplet,
                bar_rest: false,
                heads,
                lyric: first.map_or(String::new(), |s| s.lyric.clone()),
            });
            at += len;
        }
    }

    /// The longest value that may stand at `at` and does not reach over `to`.
    fn value(&self, at: i64, to: i64, bar: i64, sig: TimeSig, rest: bool) -> (i64, Value, bool) {
        let b = self.at(at);
        let beat_end = b.start + b.len;
        if b.triplet && (at > b.start || to < beat_end) {
            for len in [2 * PPQ / 3, PPQ / 3, PPQ / 6] {
                if at + len <= to.min(beat_end) && (at - b.start) % len.min(PPQ / 3) == 0 {
                    if let Some(value) = Value::of(len * 3 / 2) {
                        return (len, value, true);
                    }
                }
            }
        }
        // Straight values never reach into a beat of triplets.
        let mut limit = to;
        let next = self.0.iter().skip(self.index(at) + 1);
        if let Some(t) = next.take_while(|n| n.start < to).find(|n| n.triplet) {
            if to < t.start + t.len {
                limit = t.start;
            }
        }
        let (pos, on_beat) = (at - bar, at == b.start);
        let half_bar = (sig.num == 4 && sig.den == 4).then_some(2 * PPQ);
        let compound = b.len % (PPQ / 2 * 3) == 0;
        let allowed = |len: i64, dots: u8| {
            let end = at + len;
            if !on_beat {
                // A syncopation: eighth, quarter, eighth.
                let middle = !rest && !compound && len == PPQ && (at - b.start) * 2 == PPQ;
                return end <= beat_end || (middle && half_bar != Some(beat_end - bar));
            }
            if rest {
                let fits = pos % len == 0 || (compound && len == b.len);
                return fits && (dots == 0 || compound);
            }
            if compound && len > b.len {
                return len % b.len == 0;
            }
            match half_bar {
                Some(h) if pos > 0 && pos < h && pos + len > h => len >= h,
                _ => true,
            }
        };
        for power in 0..=5_u8 {
            for dots in [1, 0] {
                let plain = (4 * PPQ) >> power;
                let len = if dots == 1 { plain * 3 / 2 } else { plain };
                if at + len <= limit && allowed(len, dots) {
                    return (len, Value { power, dots }, false);
                }
            }
        }
        // Shorter than a 32nd: cannot come out of the grid, but must end.
        let value = Value { power: 5, dots: 0 };
        ((limit - at).max(1), value, false)
    }
}

/// Spreads the notes of a staff over two voices so that nothing overlaps within one.
fn voices(notes: Vec<Played>, grid: &Grid, drums: bool) -> [Vec<Struck>; 2] {
    let mut out: [Vec<Struck>; 2] = [Vec::new(), Vec::new()];
    let mut notes = notes.into_iter().peekable();
    while let Some(first) = notes.next() {
        let start = first.start;
        let mut set = vec![first];
        while let Some(n) = notes.next_if(|n| n.start == start) {
            set.push(n);
        }
        // Those that end with the highest one, and the rest. Drums share one stem.
        let top = set.last().map_or(start, |n| n.end);
        let (upper, lower): (Vec<_>, Vec<_>) = set.into_iter().partition(|n| drums || n.end == top);
        let mut groups = vec![upper];
        if !lower.is_empty() {
            groups.push(lower);
        }
        for (i, group) in groups.into_iter().enumerate() {
            let free = |v: &[Struck]| v.last().is_none_or(|s| s.end <= start);
            let voice = match (i, free(&out[0]), free(&out[1])) {
                _ if drums => 0,
                (0, true, _) => 0,
                (_, _, true) => 1,
                // Both sound: what is nearer to its end gives way.
                (0, _, _) => {
                    let end = |v: &[Struck]| v.last().map_or(0, |s| s.end);
                    usize::from(end(&out[1]) < end(&out[0]))
                }
                _ => 1,
            };
            let struck = Struck {
                start,
                end: group.iter().map(|n| n.end).max().unwrap_or(start),
                pitches: group.iter().map(|n| n.pitch).collect(),
                lyric: group
                    .iter()
                    .map(|n| n.lyric.clone())
                    .rfind(|l| !l.is_empty())
                    .unwrap_or_default(),
            };
            if let Some(last) = out[voice].last_mut() {
                if last.start == start {
                    last.pitches.extend(struck.pitches);
                    last.pitches.sort_unstable();
                    continue;
                }
                last.end = last.end.min(start);
            }
            out[voice].push(struck);
        }
    }
    // Notes are rarely held to the very end: a small gap is no rest.
    for v in &mut out {
        for i in 0..v.len() {
            let next = v.get(i + 1).map_or(i64::MAX, |n| n.start);
            let Some(s) = v.get_mut(i) else { continue };
            let last = grid.at(s.end - 1);
            let beat_end = last.start + last.len;
            if drums {
                // Only where a drum is hit counts.
                let first = grid.at(s.start);
                s.end = (first.start + first.len).min(next);
                continue;
            }
            let (len, gap) = (s.end - s.start, next - s.end);
            if gap > 0 && gap <= PPQ && len * 10 >= (len + gap) * 6 && !grid.at(s.start).triplet {
                s.end = next;
            } else if gap > 0 && len >= PPQ && beat_end - s.end <= last.cell {
                s.end = beat_end.min(next);
            }
        }
    }
    out
}

fn clefs(staves: Staves, drums: bool, notes: &[Played]) -> Vec<Clef> {
    if drums {
        return vec![Clef::Percussion];
    }
    let mut keys: Vec<u8> = notes.iter().map(|n| n.pitch).collect();
    keys.sort_unstable();
    let key = |part: usize| keys.get(keys.len() * part / 100).copied().unwrap_or(60);
    let (low, middle, high) = (key(5), key(50), key(95));
    let treble = if low >= 76 {
        Clef::TrebleUp
    } else {
        Clef::Treble
    };
    let bass = if high <= 48 {
        Clef::BassDown
    } else {
        Clef::Bass
    };
    match staves {
        Staves::Treble => vec![treble],
        Staves::Bass => vec![bass],
        Staves::Piano => vec![Clef::Treble, Clef::Bass],
        _ if low < 53 && high > 67 => vec![Clef::Treble, Clef::Bass],
        _ if middle < 57 => vec![bass],
        _ => vec![treble],
    }
}

/// Sharps (+) or flats (-) of the major key on pitch class `root`.
fn major_fifths(root: u8) -> i8 {
    ((i16::from(root % 12) * 7 + 6) % 12 - 6) as i8
}

/// Whether pitch class `pc` belongs to the key signature `fifths`.
fn in_key(pc: u8, fifths: i8) -> bool {
    (-1..=5).any(|k| class_of(fifths + k) == pc % 12)
}

/// The pitch class `line` fifths above C.
fn class_of(line: i8) -> u8 {
    (i16::from(line) * 7).rem_euclid(12) as u8
}

/// The key signature of a scale.
fn fifths(scale: &Scale) -> i8 {
    let has = |step: u8| scale.contains(60 + scale.root % 12 + step);
    if has(3) && !has(4) {
        // Minor; dorian has one sharp more, phrygian one flat more.
        let base = major_fifths((scale.root + 3) % 12);
        let fits = |f: i8| {
            (0..12)
                .filter(|s| has(*s) && in_key(scale.root + s, f))
                .count()
        };
        let near = [base, base + 1, base - 1].into_iter().enumerate();
        let best = near.max_by_key(|(i, f)| (fits(*f), std::cmp::Reverse(*i)));
        return best.map_or(base, |(_, f)| f.clamp(-7, 7));
    }
    let base = major_fifths(scale.root);
    let fits = |f: i8| {
        (0..12)
            .filter(|s| has(*s) && in_key(scale.root + s, f))
            .count()
    };
    let near = [base, base - 1, base + 1].into_iter().enumerate();
    let best = near.max_by_key(|(i, f)| (fits(*f), std::cmp::Reverse(*i)));
    best.map_or(base, |(_, f)| f.clamp(-7, 7))
}

/// The key signature that needs the fewest accidentals.
fn guessed_key(notes: &[Played]) -> i8 {
    let fits = |f: i8| {
        let inside = notes.iter().filter(|n| in_key(n.pitch, f));
        inside.map(|n| n.end - n.start).sum::<i64>()
    };
    let keys = [0, 1, -1, 2, -2, 3, -3, 4, -4, 5, -5, -6];
    let best = keys.into_iter().enumerate();
    let best = best.max_by_key(|(i, f)| (fits(*f), std::cmp::Reverse(*i)));
    best.map_or(0, |(_, f)| f)
}

/// The letter (0 = C … 6 = B) and accidental of a pitch class in a key.
fn spelled(pc: u8, fifths: i8) -> (i32, i8) {
    let line = (fifths - 3..=fifths + 8).find(|l| class_of(*l) == pc % 12);
    let line = i32::from(line.unwrap_or(0));
    // F C G D A E B on the line of fifths, from -1.
    let letter = [3, 0, 4, 1, 5, 2, 6][(line + 1).rem_euclid(7) as usize];
    (letter, (line + 1).div_euclid(7) as i8)
}

/// The accidental the key signature gives letter `letter`.
fn signature(letter: i32, fifths: i8) -> i8 {
    // Place in the order of sharps: F C G D A E B.
    let order = [1, 3, 5, 0, 2, 4, 6][letter.rem_euclid(7) as usize];
    match fifths {
        f if f > 0 && order < f => 1,
        f if f < 0 && 6 - order < -f => -1,
        _ => 0,
    }
}

/// A letter with its accidental.
fn letter_name(letter: i32, alter: i8) -> String {
    let name = ["C", "D", "E", "F", "G", "A", "B"][letter.rem_euclid(7) as usize];
    let sign = match alter {
        2 => "##",
        1 => "#",
        -1 => "b",
        -2 => "bb",
        _ => "",
    };
    format!("{name}{sign}")
}

fn chord_name(c: &crate::ChordMark, fifths: i8) -> String {
    let name = |pc: u8| {
        let (letter, alter) = spelled(pc, fifths);
        letter_name(letter, alter)
    };
    match c.bass.filter(|b| b % 12 != c.root % 12) {
        Some(b) => format!("{}{}/{}", name(c.root), c.shape, name(b)),
        None => format!("{}{}", name(c.root), c.shape),
    }
}

/// Where a drum stands (as in a treble clef), and whether it has a cross for a head.
fn drum(key: u8) -> (i32, bool) {
    match key {
        35 | 36 => (31, false),
        38 | 40 => (35, false),
        37 | 39 => (35, true),
        41 => (32, false),
        43 | 45 => (33, false),
        47 | 48 => (36, false),
        50 => (37, false),
        42 | 46 => (39, true),
        44 => (29, true),
        51 | 53 | 59 => (38, true),
        49 | 52 | 55 | 57 => (40, true),
        _ => (34, true),
    }
}

/// Gives the heads of a bar their heights and accidentals.
fn write_pitches(staff: &mut [Vec<Event>; 2], fifths: i8, drums: bool) {
    let mut events: Vec<&mut Event> = staff.iter_mut().flatten().collect();
    events.sort_by_key(|e| e.pos);
    let mut now: HashMap<i32, i8> = HashMap::new();
    for h in events.into_iter().flat_map(|e| e.heads.iter_mut()) {
        if drums {
            (h.step, h.cross) = drum(h.pitch);
            // Short sounds are not held.
            (h.tie_from, h.tie_to) = (false, false);
            continue;
        }
        let (letter, alter) = spelled(h.pitch, fifths);
        // B sharp belongs to the octave below, C flat to the one above.
        let octave = (i32::from(h.pitch) - i32::from(alter)).div_euclid(12) - 1;
        h.step = octave * 7 + letter;
        h.alter = alter;
        let before = now.get(&h.step).copied();
        if !h.tie_from && before.unwrap_or(signature(letter, fifths)) != alter {
            h.accidental = Some(alter);
            now.insert(h.step, alter);
        }
    }
}

/// The groups of `events` that share a beam (at least two events each).
pub fn beam_groups(events: &[Event], sig: TimeSig) -> Vec<Range<usize>> {
    let len = beat(sig).max(PPQ);
    groups(events, |a, b| {
        let beamed = |e: &Event| !e.is_rest() && e.value.beams() > 0;
        beamed(a) && beamed(b) && a.pos + a.len == b.pos && a.pos / len == b.pos / len
    })
}

/// The groups of `events` that share a triplet sign.
pub fn triplet_groups(events: &[Event]) -> Vec<Range<usize>> {
    let same = |a: &Event, b: &Event| a.triplet && b.triplet && a.pos / PPQ == b.pos / PPQ;
    groups(events, same)
}

fn groups(events: &[Event], same: impl Fn(&Event, &Event) -> bool) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut from = 0;
    for i in 1..=events.len() {
        let goes_on = events
            .get(i)
            .is_some_and(|b| events.get(i - 1).is_some_and(|a| same(a, b)));
        if !goes_on {
            if i - from > 1 {
                out.push(from..i);
            }
            from = i;
        }
    }
    out
}

#[cfg(test)]
mod tests;
