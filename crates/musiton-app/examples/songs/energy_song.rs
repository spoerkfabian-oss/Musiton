//! "Energy": an original 96-bar festival song (2:34, 150 BPM, F minor) designed by the
//! four music-theory agents as a hybrid of big room and euphoric hardstyle: drop 1 is a
//! big-room drop (punchy kick, offbeat bass, screaming octave-flick riff, "Hey" stabs),
//! the breakdown reveals a singable anthem, drop 2 is a hardstyle drop (distorted kick
//! with a reverse-bass tail, supersaw anthem), and after a fake-out the final lifts the
//! key a semitone to F# minor and lets the riff answer the anthem. Plan: song notes
//! (`git show 30b6bc6:NOTES.md`, "Energy").
//!
//! Bars are counted from 1 as in the plan; a step is a sixteenth (0 … 15).

use musiton_app::templates::{
    assemble, automate, automate_volume, master_bus, preset, Part, BAR, STEP,
};
use musiton_core::ids::MarkerId;
use musiton_core::Tick;
use musiton_devices::drums::id as dr;
use musiton_devices::effects::{autofilter, compressor, delay, reverb, saturation, transient};
use musiton_devices::polysynth::id as ps;
use musiton_project::Project;
use musiton_project::{Marker, Note};

/// Length of the song in bars.
pub const BARS: i64 = 96;

const KICK: u8 = 36;
const SNARE: u8 = 38;
const CLAP: u8 = 39;
const HAT: u8 = 42;
const LOW_TOM: u8 = 45;
const OPEN_HAT: u8 = 46;
const HIGH_TOM: u8 = 48;
const CRASH: u8 = 49;

fn at(bar: i64, step: i64) -> i64 {
    (bar - 1) * BAR + step * STEP
}

fn note(pitch: u8, start: i64, len: i64, vel: u8) -> Note {
    musiton_app::templates::note(pitch, vel.clamp(1, 127), start, len.max(10))
}

/// The final (from bar 77) is a semitone higher.
fn lift(bar: i64) -> i32 {
    i32::from(bar >= 77)
}

/// Adds `line` (step, key, length in sixteenths, velocity) at `bar`, `shift` semitones
/// up (plus the final's key lift), velocities changed by `dv`.
fn put(out: &mut Vec<Note>, bar: i64, line: &[(i64, u8, i64, u8)], shift: i32, dv: i32) {
    for &(s, key, len, vel) in line {
        let key = (i32::from(key) + shift + lift(bar)).clamp(0, 127) as u8;
        let vel = (i32::from(vel) + dv).clamp(1, 127) as u8;
        out.push(note(key, at(bar, s), len * STEP - 10, vel));
    }
}

// ---- harmony --------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Chord {
    Fm,
    Db,
    Ab,
    Eb,
    C,
}

impl Chord {
    /// Supersaw / strings voicing (low pair + upper triad).
    fn voicing(self) -> &'static [u8] {
        match self {
            Chord::Fm => &[53, 60, 65, 68, 72],
            Chord::Db => &[49, 56, 65, 68, 73],
            Chord::Ab => &[44, 51, 63, 68, 72],
            Chord::Eb => &[51, 58, 63, 67, 70],
            Chord::C => &[48, 55, 64, 67, 72],
        }
    }

    /// Root in octave 1–2 (the reverse-bass tail).
    fn low(self) -> u8 {
        match self {
            Chord::Fm => 29,
            Chord::Db => 37,
            Chord::Ab => 32,
            Chord::Eb => 39,
            Chord::C => 36,
        }
    }
}

use Chord::{Ab, Db, Eb, Fm, C};

/// The riff's loop (intro and drop 1).
const RIFF_LOOP: [Chord; 4] = [Fm, Db, Ab, Eb];
/// The anthem's eight bars.
const ANTHEM: [Chord; 8] = [Fm, Db, Ab, Eb, Fm, Db, Eb, C];

/// The chord of `bar`.
fn chord(bar: i64) -> Chord {
    let i = |from: i64, len: i64| ((bar - from) % len) as usize;
    match bar {
        1..=8 | 17..=32 => RIFF_LOOP[i(1, 4)],
        9..=16 => [Db, Eb, Db, Eb, Db, Eb, C, C][i(9, 8)],
        33..=48 | 57..=72 => ANTHEM[i(1, 8)],
        77..=92 => ANTHEM[i(77, 8)],
        49..=56 => [Fm, Db, Ab, Eb, Db, Eb, C, C][i(49, 8)],
        73..=76 => [Db, Eb, C, C][i(73, 4)],
        _ => Fm,
    }
}

// ---- melodies -------------------------------------------------------------------------

type Line = &'static [(i64, u8, i64, u8)];

/// The big-room riff: octave flicks between the beats, call and response.
const RIFF: [Line; 4] = [
    &[
        (0, 65, 1, 127),
        (2, 65, 1, 110),
        (3, 77, 1, 127),
        (6, 65, 1, 110),
        (7, 77, 1, 127),
        (10, 75, 2, 127),
        (14, 72, 2, 115),
    ],
    &[
        (2, 65, 1, 110),
        (3, 77, 1, 127),
        (6, 65, 1, 110),
        (7, 77, 1, 127),
        (10, 80, 2, 127),
        (13, 79, 1, 100),
        (14, 77, 2, 120),
    ],
    &[
        (0, 65, 1, 127),
        (2, 65, 1, 110),
        (3, 77, 1, 127),
        (6, 65, 1, 110),
        (7, 77, 1, 127),
        (10, 75, 2, 127),
        (14, 72, 2, 115),
    ],
    &[
        (0, 63, 1, 127),
        (2, 63, 1, 110),
        (3, 75, 1, 127),
        (6, 63, 1, 110),
        (7, 75, 1, 127),
        (10, 79, 2, 127),
    ],
];
/// The response without the scream (intro teaser): Eb5 instead of Ab5.
const RIFF_TEASE_2: Line = &[
    (2, 65, 1, 110),
    (3, 77, 1, 127),
    (6, 65, 1, 110),
    (7, 77, 1, 127),
    (10, 75, 2, 120),
    (13, 79, 1, 100),
    (14, 77, 2, 115),
];
/// Only the octave flicks.
const FLICKS: Line = &[
    (0, 65, 1, 120),
    (2, 65, 1, 105),
    (3, 77, 1, 120),
    (6, 65, 1, 105),
    (7, 77, 1, 120),
];

/// The hardstyle anthem, eight bars (rhythm 4-4-6-2 answered by 6-2-8).
const ANTHEM_LINE: [Line; 8] = [
    &[
        (0, 65, 4, 120),
        (4, 68, 4, 115),
        (8, 72, 6, 125),
        (14, 70, 2, 110),
    ],
    &[(0, 68, 6, 120), (6, 65, 2, 110), (8, 68, 8, 120)],
    &[
        (0, 68, 4, 120),
        (4, 72, 4, 115),
        (8, 75, 6, 125),
        (14, 73, 2, 110),
    ],
    &[(0, 70, 6, 120), (6, 67, 2, 110), (8, 70, 8, 120)],
    &[
        (0, 72, 4, 120),
        (4, 77, 4, 127),
        (8, 75, 4, 120),
        (12, 72, 4, 115),
    ],
    &[
        (0, 73, 6, 120),
        (6, 72, 2, 110),
        (8, 68, 4, 115),
        (12, 65, 4, 110),
    ],
    &[
        (0, 67, 4, 115),
        (4, 70, 4, 115),
        (8, 75, 4, 125),
        (12, 73, 4, 115),
    ],
    &[(0, 72, 12, 125)],
];
/// The anthem slowly, for the piano in break A.
const ANTHEM_SLOW: [Line; 8] = [
    &[(0, 65, 4, 95), (4, 68, 4, 90), (8, 72, 8, 95)],
    &[(0, 68, 8, 95), (8, 65, 8, 90)],
    &[(0, 68, 4, 95), (4, 72, 4, 90), (8, 75, 8, 95)],
    &[(0, 70, 16, 95)],
    &[(0, 72, 4, 95), (4, 77, 4, 100), (8, 75, 8, 95)],
    &[(0, 73, 8, 95), (8, 68, 8, 90)],
    &[(0, 67, 4, 90), (4, 70, 4, 90), (8, 75, 8, 95)],
    &[(0, 72, 16, 95)],
];

fn anthem_bar(bar: i64, from: i64) -> Line {
    ANTHEM_LINE[((bar - from) % 8) as usize]
}

fn riff_notes() -> (Vec<Note>, Vec<Note>, Vec<Note>) {
    let (mut riff, mut low, mut hey) = (Vec::new(), Vec::new(), Vec::new());
    let hey_chord = |out: &mut Vec<Note>, bar: i64| {
        let c: &[u8] = match chord(bar) {
            Eb => &[63, 67, 70],
            C => &[64, 67, 72],
            _ => &[65, 68, 72],
        };
        let line: Vec<(i64, u8, i64, u8)> = c.iter().map(|&k| (14, k, 2, 127)).collect();
        for &(s, k, l, v) in &line {
            out.push(note(
                (i32::from(k) + lift(bar)) as u8,
                at(bar, s),
                l * STEP - 10,
                v,
            ));
        }
    };
    for bar in 1..=BARS {
        let p = ((bar - 1) % 4) as usize;
        match bar {
            1..=4 if p.is_multiple_of(2) => put(&mut riff, bar, RIFF[0], 0, -20),
            5..=8 => put(
                &mut riff,
                bar,
                if p == 1 { RIFF_TEASE_2 } else { RIFF[p] },
                0,
                -10,
            ),
            9..=12 => put(&mut riff, bar, FLICKS, 0, -10),
            13..=14 => {
                put(&mut riff, bar, FLICKS, 0, -5);
                put(&mut riff, bar, &[(10, 75, 2, 120)], 0, 0);
            }
            15 => put(&mut riff, bar, RIFF[0], 0, 0),
            16 => {
                for s in 0..12 {
                    let k = if s % 2 == 0 { 77 } else { 89 };
                    riff.push(note(k, at(bar, s), STEP - 10, (80 + s * 4) as u8));
                }
            }
            17..=32 => {
                put(&mut riff, bar, RIFF[p], 0, 0);
                if bar >= 25 {
                    put(&mut low, bar, RIFF[p], -12, -10);
                }
                if p == 3 {
                    hey_chord(&mut hey, bar);
                }
            }
            // Final: the riff answers the anthem in its 4th and 8th bars, with the "Hey".
            77..=92 if (bar - 77) % 4 == 3 => {
                put(&mut riff, bar, &[(12, 77, 1, 127), (13, 89, 1, 127)], 0, 0);
                hey_chord(&mut hey, bar);
            }
            // The end: the riff's head softly on the piano is in `piano_notes`.
            _ => {}
        }
    }
    (riff, low, hey)
}

fn anthem_notes() -> Vec<Note> {
    let mut out = Vec::new();
    for bar in 1..=BARS {
        match bar {
            49..=55 => put(&mut out, bar, anthem_bar(bar, 49), 0, -10),
            // The build's last bar an octave up; beat 4 silent.
            56 => put(&mut out, bar, &[(0, 84, 12, 120)], 0, 0),
            57..=64 => put(&mut out, bar, anthem_bar(bar, 57), 0, 0),
            77..=84 => put(&mut out, bar, anthem_bar(bar, 77), 0, 0),
            65..=72 | 85..=92 => {
                let from = if bar < 77 { 57 } else { 77 };
                put(&mut out, bar, anthem_bar(bar, from), 0, 0);
                put(&mut out, bar, anthem_bar(bar, from), 12, -15);
            }
            // Fake-out: the anthem's last three bars alone.
            73..=75 => put(&mut out, bar, ANTHEM_LINE[(bar - 73 + 5) as usize], 0, 0),
            _ => {}
        }
    }
    out
}

fn pluck_notes() -> Vec<Note> {
    let mut out = Vec::new();
    // Drop 1b: a sixteenth arpeggio of the chord, an octave above the voicing's top.
    for bar in 25..=32 {
        let top = &chord(bar).voicing()[2..];
        for s in 0..16 {
            let k = top[(s % 3) as usize] + 12;
            out.push(note(
                k,
                at(bar, s),
                STEP - 20,
                if s % 4 == 0 { 85 } else { 65 },
            ));
        }
    }
    for bar in 41..=48 {
        put(&mut out, bar, anthem_bar(bar, 41), 0, -10);
    }
    out
}

fn piano_notes() -> Vec<Note> {
    let mut out = Vec::new();
    for bar in 33..=48 {
        let i = ((bar - 33) % 8) as usize;
        // Break A: the anthem slowly; break B: an octave lower under the pluck.
        let shift = if bar >= 41 { -12 } else { 0 };
        put(&mut out, bar, ANTHEM_SLOW[i], shift, 0);
        let c = chord(bar);
        out.push(note(c.low() + 12, at(bar, 0), 16 * STEP - 10, 85));
        for &k in &c.voicing()[2..] {
            out.push(note(k - 12, at(bar, 0), 16 * STEP - 10, 70));
        }
    }
    // The end: the riff's head softly, then the last chord.
    put(
        &mut out,
        93,
        &[(0, 65, 2, 90), (4, 72, 2, 80), (8, 77, 8, 85)],
        0,
        0,
    );
    put(&mut out, 95, RIFF[0], 0, -50);
    out
}

/// Held supersaw chords (break B, drop 2, final) and the last chord.
fn chord_notes() -> Vec<Note> {
    let mut out = Vec::new();
    for bar in (17..=32).chain(41..=48).chain(57..=72).chain(77..=92) {
        for &k in chord(bar).voicing() {
            out.push(note(
                (i32::from(k) + lift(bar)) as u8,
                at(bar, 0),
                16 * STEP - 10,
                95,
            ));
        }
    }
    for &k in &[54, 61, 66, 69, 73] {
        out.push(note(k, at(93, 0), 32 * STEP - 10, 100));
    }
    out
}

fn string_notes() -> Vec<Note> {
    let mut out = Vec::new();
    for bar in (17..=48).chain(57..=72).chain(77..=92) {
        let c = chord(bar);
        let l = lift(bar);
        out.push(note(
            (i32::from(c.low()) + 12 + l) as u8,
            at(bar, 0),
            16 * STEP - 10,
            85,
        ));
        for &k in &c.voicing()[2..] {
            out.push(note(
                (i32::from(k) + 12 + l) as u8,
                at(bar, 0),
                16 * STEP - 10,
                80,
            ));
        }
    }
    for &k in &[42, 66, 69, 73] {
        out.push(note(k, at(93, 0), 32 * STEP - 10, 90));
    }
    out
}

/// Big-room bass on the offbeats (intro from bar 5, drop 1).
fn bass_notes() -> Vec<Note> {
    let mut out = Vec::new();
    for bar in (5..=8).chain(17..=32) {
        let root = match chord(bar) {
            Fm => 41,
            Db => 37,
            Ab => 44,
            Eb => 39,
            C => 36,
        };
        let p4 = (bar - 1) % 4 == 3;
        for s in [2, 6, 10, 14] {
            let k = if p4 && s == 14 { root + 12 } else { root };
            out.push(note(k, at(bar, s), 2 * STEP - 10, 127));
        }
    }
    out
}

/// Reverse-bass tails between the hardstyle kicks (drop 2, final).
fn tail_notes() -> Vec<Note> {
    let mut out = Vec::new();
    for bar in (57..=72).chain(77..=92) {
        let root = (i32::from(chord(bar).low()) + lift(bar)) as u8;
        for s in [2, 6, 10, 14] {
            // The kick stop in bar 64: no tails in its second half.
            if bar == 64 && s >= 8 {
                continue;
            }
            out.push(note(root, at(bar, s), 2 * STEP - 10, 127));
        }
    }
    out
}

/// One note per bar of each build, three semitones apart, gliding (E dim7 into F).
fn pitch_riser_notes() -> Vec<Note> {
    const STEPS: [u8; 8] = [52, 55, 58, 61, 64, 67, 70, 73];
    let mut out = Vec::new();
    for (start, from) in [(9, 0), (49, 0), (73, 4)] {
        for (k, &key) in STEPS[from..].iter().enumerate() {
            let bar = start + k as i64;
            let len = if k + from == 7 || (start == 73 && k == 3) {
                12
            } else {
                16
            };
            out.push(note(key, at(bar, 0), len * STEP, 100));
        }
    }
    out
}

// ---- drums ----------------------------------------------------------------------------

#[derive(Default)]
struct Kit {
    notes: Vec<Note>,
}

impl Kit {
    fn hit(&mut self, key: u8, bar: i64, step: i64, vel: u8) {
        self.notes.push(note(key, at(bar, step), STEP - 10, vel));
    }

    /// `n` hits from step `step` of `bar`, `gap` ticks apart, velocity `from` → `to`.
    fn roll(&mut self, key: u8, (bar, step): (i64, i64), n: i64, gap: i64, (from, to): (u8, u8)) {
        for k in 0..n {
            let v = i64::from(from) + (i64::from(to) - i64::from(from)) * k / (n - 1).max(1);
            self.notes
                .push(note(key, at(bar, step) + k * gap, gap - 10, v as u8));
        }
    }
}

/// Snare roll and kick of a build ending at `last` (bars `last-7 ..= last`); the
/// kick in its last two bars is played by `last_kick`.
fn build(roll: &mut Kit, kick: &mut Kit, hs: &mut Kit, last: i64) {
    let first = last - 7;
    for bar in first..=last {
        let k = bar - first;
        let (n, gap) = match k {
            0..=3 => (4, 4 * STEP),
            4..=5 => (8, 2 * STEP),
            6 => (16, STEP),
            _ => (24, STEP / 2),
        };
        let v0 = (70 + k * 7) as u8;
        roll.roll(SNARE, (bar, 0), n, gap, (v0, v0 + 7));
        // Kick: quarters, rest, eighths, sixteenths over three beats.
        let target = if last == 56 && k >= 6 {
            &mut *hs
        } else {
            &mut *kick
        };
        match k {
            0..=3 => (0..16)
                .step_by(4)
                .for_each(|s| target.hit(KICK, bar, s, 127)),
            6 => (0..16)
                .step_by(2)
                .for_each(|s| target.hit(KICK, bar, s, 120)),
            7 => (0..12).for_each(|s| target.hit(KICK, bar, s, 120)),
            _ => {}
        }
    }
}

/// Fills on steps 12–15: toms and a clap on 15.
fn fill(top: &mut Kit, bar: i64) {
    for (s, k, v) in [
        (12, HIGH_TOM, 127),
        (13, LOW_TOM, 100),
        (14, HIGH_TOM, 127),
        (15, LOW_TOM, 100),
    ] {
        top.hit(k, bar, s, v);
    }
    top.hit(CLAP, bar, 15, 127);
}

/// Big-room kick, hardstyle kick, top kit and roll.
fn drum_notes() -> [Vec<Note>; 4] {
    let (mut br, mut hs, mut top, mut roll) = (
        Kit::default(),
        Kit::default(),
        Kit::default(),
        Kit::default(),
    );
    build(&mut roll, &mut br, &mut hs, 16);
    build(&mut roll, &mut br, &mut hs, 56);
    for bar in 1..=BARS {
        let p4 = (bar - 1) % 4 == 3;
        match bar {
            1..=8 => {
                (0..16).step_by(4).for_each(|s| br.hit(KICK, bar, s, 127));
                if bar >= 5 {
                    top.hit(CLAP, bar, 4, 127);
                }
                top.hit(CLAP, bar, 12, 127);
                for s in [2, 6, 10, 14] {
                    if bar >= 5 {
                        top.hit(OPEN_HAT, bar, s, 115);
                    } else {
                        top.hit(HAT, bar, s, 80);
                    }
                }
                if bar == 8 {
                    top.roll(CLAP, (8, 12), 4, STEP, (40, 127));
                }
            }
            // Drop 1: big room.
            17..=32 => {
                (0..16).step_by(4).for_each(|s| br.hit(KICK, bar, s, 127));
                for s in [4, 12] {
                    top.hit(CLAP, bar, s, 127);
                    top.hit(SNARE, bar, s, 90);
                }
                for s in [2, 6, 10, 14] {
                    top.hit(OPEN_HAT, bar, s, 120);
                }
                for s in [3, 7, 11, 15] {
                    top.hit(HAT, bar, s, 45);
                }
                if bar == 17 || bar == 25 {
                    top.hit(CRASH, bar, 0, 120);
                }
                if p4 {
                    top.hit(CLAP, bar, 14, 127);
                    top.hit(SNARE, bar, 14, 127);
                }
                if bar % 8 == 0 {
                    fill(&mut top, bar);
                }
            }
            // Break.
            33 => top.hit(CRASH, bar, 0, 110),
            41..=46 => {
                top.hit(CLAP, bar, 4, 60);
                top.hit(CLAP, bar, 12, 60);
                (0..16).step_by(2).for_each(|s| top.hit(HAT, bar, s, 40));
            }
            47 => top.roll(CLAP, (47, 0), 8, 2 * STEP, (60, 95)),
            48 => top.roll(CLAP, (48, 0), 12, STEP, (95, 127)),
            // Drop 2 and the final: hardstyle.
            57..=72 | 77..=92 => {
                let fin = bar >= 77;
                for s in (0..16).step_by(4) {
                    if bar == 64 && s >= 8 {
                        continue;
                    }
                    hs.hit(KICK, bar, s, 127);
                }
                if bar == 64 {
                    for s in [12, 13, 14] {
                        hs.hit(KICK, bar, s, 127);
                    }
                }
                let clap = if fin { 127 } else { 100 };
                top.hit(CLAP, bar, 4, clap);
                top.hit(CLAP, bar, 12, clap);
                if fin {
                    top.hit(SNARE, bar, 4, 90);
                    top.hit(SNARE, bar, 12, 90);
                }
                for s in 0..16 {
                    if s % 4 == 2 {
                        top.hit(OPEN_HAT, bar, s, if fin { 120 } else { 90 });
                    } else if s % 2 == 1 {
                        top.hit(HAT, bar, s, 70);
                    } else if s % 4 == 0 && s > 0 {
                        top.hit(HAT, bar, s, 35);
                    }
                }
                let crash = matches!(bar, 57 | 65) || (fin && (bar - 77) % 4 == 0);
                if crash {
                    top.hit(CRASH, bar, 0, 120);
                }
                if matches!(bar, 72 | 84 | 92) {
                    fill(&mut top, bar);
                }
            }
            // Fake-out: the anthem alone, then a fast roll; beat 4 of bar 76 silent.
            75 => roll.roll(SNARE, (75, 0), 16, STEP, (70, 100)),
            76 => roll.roll(SNARE, (76, 0), 24, STEP / 2, (100, 127)),
            93 => {
                hs.hit(KICK, bar, 0, 127);
                top.hit(CRASH, bar, 0, 127);
            }
            _ => {}
        }
    }
    [br.notes, hs.notes, top.notes, roll.notes]
}

// ---- the song -------------------------------------------------------------------------

type Fx = (&'static str, Vec<(u64, f32)>);

fn room(mix: f32) -> Fx {
    ("reverb", vec![(reverb::id::MIX, mix)])
}

fn drive(db: f32, kind: f32) -> Fx {
    (
        "saturation",
        vec![(saturation::id::DRIVE, db), (saturation::id::KIND, kind)],
    )
}

/// A compressor keyed by a kick track (the source is set after building).
fn pump(threshold: f32, ratio: f32, release: f32) -> Fx {
    (
        "compressor",
        vec![
            (compressor::id::THRESHOLD, threshold),
            (compressor::id::RATIO, ratio),
            (compressor::id::ATTACK, 0.0005),
            (compressor::id::RELEASE, release),
            (compressor::id::SIDECHAIN, 1.0),
        ],
    )
}

fn filter(mode: f32, cutoff: f32) -> Fx {
    (
        "autofilter",
        vec![
            (autofilter::id::MODE, mode),
            (autofilter::id::CUTOFF, cutoff),
            (autofilter::id::RESONANCE, 0.2),
            (autofilter::id::LFO_AMOUNT, 0.0),
        ],
    )
}

fn dotted_delay(mix: f32) -> Fx {
    (
        "delay",
        vec![
            (delay::id::SYNC, 1.0),
            (delay::id::DIVISION, 7.0),
            (delay::id::FEEDBACK, 0.3),
            (delay::id::MIX, mix),
        ],
    )
}

fn part(
    name: &'static str,
    color: [u8; 3],
    trim_db: f32,
    (instrument, preset_name): (&'static str, &str),
    extra: &[(u64, f32)],
    effects: Vec<Fx>,
    notes: Vec<Note>,
) -> Part {
    let mut params = preset(instrument, preset_name);
    params.extend_from_slice(extra);
    Part {
        name,
        color,
        trim_db,
        instrument,
        params,
        effects,
        notes,
    }
}

const SECTIONS: [(i64, &str); 13] = [
    (1, "Intro"),
    (9, "Build 1"),
    (17, "Drop 1 (big room)"),
    (25, "Drop 1b"),
    (33, "Break A"),
    (41, "Break B"),
    (49, "Build 2"),
    (57, "Drop 2 (hardstyle)"),
    (65, "Drop 2b"),
    (73, "Fake-out"),
    (77, "Final (F# minor)"),
    (85, "Final b"),
    (93, "End"),
];

/// The song.
pub fn energy_song() -> Project {
    const POLY: &str = musiton_devices::POLYSYNTH;
    let mut project = assemble(Some("edm"), 150.0, BARS, 1, || {
        let [br, hs, top, roll] = drum_notes();
        let (riff, riff_low, hey) = riff_notes();
        vec![
            part(
                "BR kick",
                [220, 70, 60],
                0.0,
                ("drums", "Big room"),
                &[
                    (dr::KICK_TUNE, 44.0),
                    (dr::KICK_DECAY, 0.32),
                    (dr::KICK_PUNCH, 1.0),
                    (dr::KICK_CLICK, 0.7),
                ],
                vec![
                    ("transient", vec![(transient::id::ATTACK, 0.3)]),
                    (
                        "saturation",
                        vec![
                            (saturation::id::DRIVE, 12.0),
                            (saturation::id::KIND, 1.0),
                            (saturation::id::TONE, 10_000.0),
                            (saturation::id::OUTPUT, -8.0),
                        ],
                    ),
                    // High-pass for the intro's opening sweep.
                    filter(1.0, 40.0),
                ],
                br,
            ),
            part(
                "HS kick",
                [240, 60, 40],
                -4.0,
                ("drums", "Tekk"),
                &[
                    (dr::KICK_TUNE, 44.0),
                    (dr::KICK_DECAY, 0.25),
                    (dr::KICK_PUNCH, 1.0),
                    (dr::KICK_CLICK, 1.0),
                ],
                vec![
                    (
                        "saturation",
                        vec![
                            (saturation::id::DRIVE, 28.0),
                            (saturation::id::KIND, 1.0),
                            (saturation::id::TONE, 6_000.0),
                            (saturation::id::OUTPUT, -12.0),
                        ],
                    ),
                    drive(10.0, 2.0),
                    (
                        "compressor",
                        vec![
                            (compressor::id::THRESHOLD, -10.0),
                            (compressor::id::RATIO, 4.0),
                            (compressor::id::ATTACK, 0.001),
                            (compressor::id::RELEASE, 0.05),
                        ],
                    ),
                ],
                hs,
            ),
            part(
                "Top",
                [230, 150, 80],
                6.0,
                ("drums", "Big room"),
                &[
                    (dr::CLAP_DECAY, 0.3),
                    (dr::CLAP_LEVEL, 1.0),
                    (dr::SNARE_DECAY, 0.18),
                    (dr::HAT_LEVEL, 0.8),
                    (dr::OPEN_DECAY, 0.22),
                    (dr::CYMBAL_DECAY, 2.2),
                    (dr::CYMBAL_LEVEL, 0.6),
                ],
                vec![
                    ("compressor", vec![(compressor::id::THRESHOLD, -14.0)]),
                    room(0.18),
                ],
                top,
            ),
            part(
                "Roll",
                [230, 200, 120],
                0.0,
                ("drums", "Big room"),
                &[(dr::SNARE_TUNE, 230.0)],
                vec![room(0.2)],
                roll,
            ),
            part(
                "Bass",
                [90, 170, 230],
                -2.0,
                (POLY, "EDM bass"),
                &[],
                vec![pump(-32.0, 10.0, 0.12)],
                bass_notes(),
            ),
            part(
                "Tail",
                [60, 120, 230],
                -4.0,
                (POLY, "Sine sub"),
                &[
                    (ps::OSC2_WAVE, 0.0),
                    (ps::OSC2_SEMI, 12.0),
                    (ps::OSC2_LEVEL, 0.35),
                    (ps::AMP_A, 0.16),
                    (ps::AMP_S, 1.0),
                    (ps::AMP_R, 0.01),
                    (ps::PITCH_ENV, -5.0),
                    (ps::PITCH_DECAY, 0.15),
                    (ps::CUTOFF, 600.0),
                    (ps::FILTER_ENV, 0.5),
                    (ps::FILT_A, 0.16),
                    (ps::DRIVE, 0.8),
                    (ps::DRIVE_TYPE, 1.0),
                ],
                vec![(
                    "saturation",
                    vec![
                        (saturation::id::DRIVE, 18.0),
                        (saturation::id::KIND, 1.0),
                        (saturation::id::TONE, 5_000.0),
                    ],
                )],
                tail_notes(),
            ),
            part(
                "Riff",
                [250, 210, 70],
                3.0,
                (POLY, "Big room lead"),
                &[],
                vec![pump(-32.0, 10.0, 0.12), filter(0.0, 800.0), room(0.2)],
                riff,
            ),
            part(
                "Riff 2",
                [240, 180, 60],
                -3.0,
                (POLY, "Big room riff"),
                &[],
                vec![pump(-32.0, 10.0, 0.12), room(0.2)],
                riff_low,
            ),
            part(
                "Hey",
                [250, 120, 90],
                -3.0,
                (POLY, "Brass"),
                &[],
                vec![drive(6.0, 0.0), room(0.25)],
                hey,
            ),
            part(
                "Anthem",
                [170, 110, 240],
                3.0,
                (POLY, "Hyper supersaw"),
                &[],
                vec![
                    pump(-18.0, 3.0, 0.1),
                    filter(0.0, 16_000.0),
                    dotted_delay(0.15),
                    room(0.3),
                ],
                anthem_notes(),
            ),
            part(
                "Chords",
                [140, 120, 230],
                -2.0,
                (POLY, "Euphoric supersaw"),
                &[],
                vec![
                    pump(-24.0, 4.0, 0.12),
                    pump(-18.0, 3.0, 0.1),
                    filter(0.0, 16_000.0),
                    room(0.3),
                ],
                chord_notes(),
            ),
            part(
                "Pluck",
                [250, 150, 90],
                0.0,
                (POLY, "Melodic pluck"),
                &[],
                vec![dotted_delay(0.25), room(0.25)],
                pluck_notes(),
            ),
            part(
                "Piano",
                [200, 200, 220],
                -6.0,
                ("epiano", "Bright"),
                &[],
                vec![room(0.35)],
                piano_notes(),
            ),
            part(
                "Strings",
                [110, 200, 170],
                -2.0,
                ("strings", "Lush strings"),
                &[],
                vec![pump(-18.0, 3.0, 0.1), room(0.3)],
                string_notes(),
            ),
            part(
                "Riser",
                [200, 200, 200],
                -14.0,
                (POLY, "Riser"),
                &[],
                vec![room(0.3)],
                vec![
                    note(60, at(9, 0), 124 * STEP, 100),
                    note(60, at(49, 0), 124 * STEP, 100),
                    note(60, at(73, 0), 60 * STEP, 100),
                ],
            ),
            part(
                "Pitch riser",
                [220, 220, 220],
                -12.0,
                (POLY, "Supersaw"),
                &[(ps::GLIDE, 1.6), (ps::GLIDE_MODE, 0.0)],
                vec![room(0.3)],
                pitch_riser_notes(),
            ),
        ]
    });
    // Pumping: the big-room tracks follow the big-room kick, the hardstyle ones the
    // hardstyle kick (a compressor whose kick is silent does nothing).
    let id = |name: &str| project.tracks.iter().find(|t| t.name == name).map(|t| t.id);
    let (br, hs) = (id("BR kick"), id("HS kick"));
    for t in &mut project.tracks {
        let src = match t.name.as_str() {
            "Bass" | "Riff" | "Riff 2" => br,
            "Anthem" | "Chords" | "Strings" => hs,
            _ => continue,
        };
        if let Some(c) = t.devices.get_mut(1) {
            c.sidechain = src;
        }
        // The chords pump with both kicks: big room in drop 1, hardstyle in drop 2.
        if t.name == "Chords" {
            if let Some(c) = t.devices.get_mut(1) {
                c.sidechain = br;
            }
            if let Some(c) = t.devices.get_mut(2) {
                c.sidechain = hs;
            }
        }
    }
    automation(&mut project);
    project.markers = SECTIONS
        .iter()
        .enumerate()
        .map(|(i, &(bar, name))| Marker {
            id: MarkerId(i as u64 + 1),
            tick: Tick(at(bar, 0)),
            name: name.to_owned(),
        })
        .collect();
    project.loop_enabled = false;
    master_bus(&mut project, 20.0);
    project
}

/// Risers, filter sweeps, the roll's swell, the kick's pitch-up and the final's key.
fn automation(project: &mut Project) {
    let pts = |v: &[(f64, f32)]| v.iter().map(|&(x, y)| (x - 1.0, y)).collect::<Vec<_>>();
    // Riser: 300 Hz → 12 kHz and −30 → 0 dB up to beat 4 of each build's last bar.
    let mut cut = Vec::new();
    let mut vol = vec![(1.0, -60.0)];
    for (a, b) in [(9.0, 16.75), (49.0, 56.75), (73.0, 76.75)] {
        cut.extend([(a, 300.0), (b, 12_000.0)]);
        vol.extend([(a, -30.0), (b - 0.01, 0.0), (b, -60.0)]);
    }
    automate(project, "Riser", 0, ps::CUTOFF, &pts(&cut));
    automate_volume(project, "Riser", &pts(&vol));
    automate_volume(
        project,
        "Pitch riser",
        &pts(&[
            (1.0, -60.0),
            (9.0, -24.0),
            (16.74, 0.0),
            (16.75, -60.0),
            (49.0, -24.0),
            (56.74, 0.0),
            (56.75, -60.0),
            (73.0, -12.0),
            (76.74, 0.0),
            (76.75, -60.0),
        ]),
    );
    automate_volume(
        project,
        "Roll",
        &pts(&[
            (9.0, -18.0),
            (16.75, 0.0),
            (49.0, -18.0),
            (56.75, 0.0),
            (75.0, -10.0),
            (76.75, 0.0),
        ]),
    );
    // Strings softer in the break, full in the drops.
    automate_volume(
        project,
        "Strings",
        &pts(&[
            (1.0, -6.0),
            (16.95, -6.0),
            (17.0, 0.0),
            (32.95, 0.0),
            (33.0, -6.0),
            (56.9, -6.0),
            (57.0, 0.0),
        ]),
    );
    // Big-room kick: high-pass sweeping down in the intro (slot 3 = auto filter).
    automate(
        project,
        "BR kick",
        3,
        autofilter::id::CUTOFF,
        &pts(&[(1.0, 300.0), (5.0, 40.0)]),
    );
    // The riff opens up through the intro and build 1.
    automate(
        project,
        "Riff",
        2,
        autofilter::id::CUTOFF,
        &pts(&[
            (1.0, 800.0),
            (8.9, 3_000.0),
            (9.0, 500.0),
            (16.75, 9_000.0),
            (17.0, 16_000.0),
        ]),
    );
    // Build 2 opens the anthem and the chords.
    automate(
        project,
        "Anthem",
        2,
        autofilter::id::CUTOFF,
        &pts(&[
            (1.0, 400.0),
            (49.0, 400.0),
            (56.75, 12_000.0),
            (57.0, 16_000.0),
        ]),
    );
    automate(
        project,
        "Chords",
        3,
        autofilter::id::CUTOFF,
        &pts(&[
            (1.0, 1_200.0),
            (16.95, 1_200.0),
            (17.0, 16_000.0),
            (32.95, 16_000.0),
            (33.0, 1_200.0),
            (41.0, 1_200.0),
            (48.9, 2_000.0),
            (49.0, 300.0),
            (56.75, 12_000.0),
            (57.0, 16_000.0),
        ]),
    );
    // Hardstyle kick: pitch-up at the end of build 2, then F (44 Hz), F# in the final.
    automate(
        project,
        "HS kick",
        0,
        dr::KICK_TUNE,
        &pts(&[
            (1.0, 44.0),
            (55.0, 44.0),
            (56.75, 110.0),
            (57.0, 44.0),
            (76.9, 44.0),
            (77.0, 46.25),
        ]),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_project::Clip;

    fn notes(p: &Project, name: &str) -> Vec<Note> {
        p.tracks
            .iter()
            .find(|t| t.name == name)
            .and_then(|t| match t.clips.first() {
                Some(Clip::Midi(m)) => Some(m.notes.clone()),
                _ => None,
            })
            .unwrap_or_default()
    }

    #[test]
    fn two_drops_a_silent_beat_before_each_and_a_lifted_final() {
        let p = energy_song();
        // The beat before each drop is silent on every track.
        for bar in [16, 56, 76] {
            let quiet = at(bar, 12)..at(bar + 1, 0);
            for t in &p.tracks {
                let Some(Clip::Midi(m)) = t.clips.first() else {
                    continue;
                };
                assert!(
                    m.notes.iter().all(|n| !quiet.contains(&n.start.0)),
                    "{} in bar {bar}",
                    t.name
                );
            }
        }
        // Drop 1 is big room (big-room kick on every beat), drop 2 hardstyle.
        let br = notes(&p, "BR kick");
        let hs = notes(&p, "HS kick");
        assert!((0..4).all(|b| br.iter().any(|n| n.start.0 == at(17, b * 4))));
        assert!((0..4).all(|b| hs.iter().any(|n| n.start.0 == at(57, b * 4))));
        assert!(br.iter().all(|n| n.start.0 < at(57, 0)));
        // The anthem enters the song in the break (piano) before drop 2; the anthem
        // track itself starts with build 2.
        let first = |name: &str| notes(&p, name).iter().map(|n| n.start.0).min();
        assert_eq!(first("Piano"), Some(at(33, 0)));
        assert_eq!(first("Anthem"), Some(at(49, 0)));
        // Drop 1 has chords under the riff.
        assert!(notes(&p, "Chords").iter().any(|n| n.start.0 == at(17, 0)));
        // The final is a semitone up: the anthem's first note F4 → F#4.
        let anthem = notes(&p, "Anthem");
        assert!(anthem
            .iter()
            .any(|n| n.start.0 == at(57, 0) && n.pitch == 65));
        assert!(anthem
            .iter()
            .any(|n| n.start.0 == at(77, 0) && n.pitch == 66));
        assert_eq!(p.markers.len(), SECTIONS.len());
    }
}
