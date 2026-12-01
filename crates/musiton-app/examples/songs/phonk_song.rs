//! "Phonk song": an original 72-bar drift-phonk song (2:13, 130 BPM, F# minor) designed
//! by the four music-theory agents and reworked after the owner's feedback ("doesn't feel
//! like phonk, the cowbell is annoying"): the hook is a distorted, sliding 808 line, the
//! drums are hard Memphis drums (kick locked to the 808, big clap with reverb on 2 and 4,
//! straight hats with triplet rolls), a dark bell plays a sparse figure on top, and the
//! cowbell is only a quiet, short background tick. One dark loop F#m – F#m – D – G; the
//! beat drops at bar 9 (0:15); the outro repeats the intro so the song loops. The plan is in
//! the song notes (`git show 30b6bc6:NOTES.md`, "Phonk song").
//!
//! Bars are counted from 1 as in the plan; a step is a sixteenth (0 … 15).

use musiton_app::templates::{
    assemble, automate, automate_volume, master_bus, preset, Part, BAR, STEP,
};
use musiton_core::ids::MarkerId;
use musiton_core::Tick;
use musiton_devices::drums::id as dr;
use musiton_devices::effects::{
    autofilter, compressor, delay, ducker, reverb, saturation, transient,
};
use musiton_devices::polysynth::id as ps;
use musiton_project::Project;
use musiton_project::{Marker, Note};

/// Length of the song in bars.
pub const BARS: i64 = 72;

// Drum keys of the drum synth.
const KICK: u8 = 36;
const SNARE: u8 = 38;
const CLAP: u8 = 39;
const HAT: u8 = 42;
const OPEN_HAT: u8 = 46;
const CRASH: u8 = 49;

/// Start of sixteenth `step` of bar `bar` (bars counted from 1).
fn at(bar: i64, step: i64) -> i64 {
    (bar - 1) * BAR + step * STEP
}

fn note(pitch: u8, start: i64, len: i64, vel: u8) -> Note {
    musiton_app::templates::note(pitch, vel.clamp(1, 127), start, len.max(10))
}

/// Position of a bar in the four-bar loop (1 … 4).
fn pos(bar: i64) -> i64 {
    (bar - 1) % 4 + 1
}

/// Steps of the "hole" in every fourth bar: everything rests there.
fn in_hole(bar: i64, step: i64) -> bool {
    pos(bar) == 4 && (3..=5).contains(&step)
}

/// The drops (full beat).
fn drop_bar(bar: i64) -> bool {
    matches!(bar, 9..=24 | 41..=54 | 57..=64)
}

// ---- the 808 hook ---------------------------------------------------------------------

/// One bar of a line: (step, MIDI key, length in sixteenths, velocity).
type Line = &'static [(i64, u8, i64, u8)];

/// Bar 1 (F#m): up through the octave to C#3.
const H1: Line = &[
    (0, 30, 3, 127),
    (3, 42, 3, 110),
    (6, 42, 2, 100),
    (8, 45, 2, 110),
    (10, 49, 4, 120),
    (14, 47, 2, 100),
];
/// Bar 2 (F#m): falls chromatically back; C#2 at the end slides up into D2.
const H2: Line = &[
    (0, 45, 6, 115),
    (6, 43, 2, 100),
    (8, 42, 4, 110),
    (13, 37, 3, 105),
];
/// Bar 2 in drop 2b: rises instead, E3 slides down into D2.
const H2B: Line = &[
    (0, 45, 6, 115),
    (6, 47, 2, 100),
    (8, 49, 4, 110),
    (13, 52, 3, 105),
];
/// Bar 3 (D).
const H3: Line = &[
    (0, 38, 3, 127),
    (3, 50, 3, 110),
    (6, 50, 2, 100),
    (8, 49, 2, 110),
    (10, 45, 4, 115),
    (14, 47, 2, 100),
];
/// Bar 4 (G): the hole on steps 3–5, the peak D3, then a dive from G1 sliding into F#1.
const H4: Line = &[
    (0, 31, 3, 127),
    (6, 43, 2, 110),
    (8, 50, 3, 120),
    (11, 47, 1, 100),
    (12, 45, 2, 110),
    (14, 31, 2, 115),
];
/// Bar 4 with the hole filled by a flick (drop 2b and the last bar of the final).
const H4B: Line = &[
    (0, 31, 3, 127),
    (3, 52, 1, 100),
    (4, 54, 1, 115),
    (5, 52, 1, 105),
    (6, 43, 2, 110),
    (8, 50, 3, 120),
    (11, 47, 1, 100),
    (12, 45, 2, 110),
    (14, 31, 2, 115),
];
/// Bar 4 before the switch: stops after the peak.
const H4_CUT: Line = &[(0, 31, 3, 127), (6, 43, 2, 110), (8, 50, 3, 120)];

/// The hook bar of `bar` (`late`: the drop-2b variation).
fn hook(bar: i64, late: bool) -> Line {
    match pos(bar) {
        1 => H1,
        2 if late => H2B,
        2 => H2,
        3 => H3,
        _ if late => H4B,
        _ => H4,
    }
}

fn put(out: &mut Vec<Note>, bar: i64, line: Line, shift: i32, dv: i32) {
    for &(s, key, len, vel) in line {
        let key = (i32::from(key) + shift).clamp(0, 127) as u8;
        let vel = (i32::from(vel) + dv).clamp(1, 127) as u8;
        out.push(note(key, at(bar, s), len * STEP - 10, vel));
    }
}

/// Bars whose last note slides slowly into the next bar (the 808's long glides).
fn long_slide(bar: i64) -> bool {
    matches!(pos(bar), 2 | 4)
}

fn bass_notes() -> Vec<Note> {
    let mut out = Vec::new();
    for bar in 1..=BARS {
        match bar {
            // Intro and its copy: thinner (filtered, softer).
            1..=4 | 69..=72 => put(&mut out, bar, hook(bar, false), 0, -15),
            5..=7 | 9..=24 | 41..=48 | 65..=68 => put(&mut out, bar, hook(bar, false), 0, 0),
            8 => put(&mut out, bar, H4_CUT, 0, 0),
            49..=54 | 57..=63 => put(&mut out, bar, hook(bar, true), 0, 0),
            64 => put(&mut out, bar, H4B, 0, 0),
            // A ghost of the hook at the end of the break.
            31..=32 => put(&mut out, bar, hook(bar, false), 0, -35),
            // Build: an F# pedal, faster and faster.
            37..=38 => (0..16)
                .step_by(2)
                .for_each(|s| out.push(note(30, at(bar, s), 2 * STEP - 10, 100))),
            39 => (0..16).for_each(|s| out.push(note(30, at(bar, s), STEP - 10, 105))),
            40 => (0..10).for_each(|s| out.push(note(30, at(bar, s), STEP - 10, 110))),
            // Half-time: long notes.
            55 => out.push(note(30, at(bar, 0), 16 * STEP - 10, 120)),
            56 => out.push(note(31, at(bar, 0), 16 * STEP - 10, 120)),
            _ => {}
        }
    }
    out
}

// ---- top layers -----------------------------------------------------------------------

/// The dark bell's figure per loop position (bar 2 rests so the 808 answers).
fn bell_bar(bar: i64) -> Line {
    match pos(bar) {
        1 => &[
            (0, 78, 2, 90),
            (2, 73, 2, 75),
            (6, 74, 2, 80),
            (8, 73, 8, 75),
        ],
        2 => &[],
        3 => &[
            (0, 74, 2, 90),
            (2, 69, 2, 75),
            (6, 71, 2, 80),
            (8, 69, 8, 75),
        ],
        _ => &[(12, 79, 1, 60)],
    }
}

fn bell_notes() -> Vec<Note> {
    let mut out = Vec::new();
    for bar in 1..=BARS {
        match bar {
            // Silent at the end of bar 8 (the cut before the switch).
            8 => {}
            1..=24 | 41..=56 | 65..=72 => put(&mut out, bar, bell_bar(bar), 0, 0),
            // The final: the bell doubles the 808 hook two octaves up.
            57..=63 => put(&mut out, bar, hook(bar, true), 24, -50),
            64 => put(&mut out, bar, H4B, 24, -50),
            _ => {}
        }
    }
    out
}

/// Music box in the break: the 808's falling line, two octaves up and slow.
fn music_box_notes() -> Vec<Note> {
    let line: [(i64, i64, u8, i64); 5] = [
        (0, 0, 73, 8),
        (0, 8, 71, 8),
        (1, 0, 69, 12),
        (1, 12, 68, 4),
        (2, 0, 66, 16),
    ];
    let mut out = Vec::new();
    for start in [25, 29] {
        for &(b, s, key, len) in &line {
            out.push(note(key, at(start + b, s), len * STEP - 10, 85));
        }
    }
    out
}

/// The quiet cowbell tick: F#4 on steps 6 and 14 of the drops (not in hole bars).
fn cowbell_notes() -> Vec<Note> {
    let mut out = Vec::new();
    for bar in (1..=BARS).filter(|&b| drop_bar(b) && pos(b) != 4) {
        out.push(note(66, at(bar, 6), STEP - 10, 55));
        out.push(note(66, at(bar, 14), STEP - 10, 45));
    }
    out
}

// ---- chords ---------------------------------------------------------------------------

const F_SHARP_M: &[u8] = &[49, 54, 57];
const G_MAJOR: &[u8] = &[50, 55, 59];

fn pad_notes() -> Vec<Note> {
    let mut out = Vec::new();
    for bar in 1..=BARS {
        let chord = match bar {
            25..=32 => F_SHARP_M,
            // Build: F#m and G in turn, holding G into the drop.
            33..=40 if bar % 2 == 0 => G_MAJOR,
            33..=40 => F_SHARP_M,
            _ if pos(bar) == 4 => G_MAJOR,
            _ => F_SHARP_M,
        };
        let len = if bar == 8 || bar == 40 { 10 } else { 16 };
        for &k in chord {
            out.push(note(k, at(bar, 0), len * STEP - 10, 80));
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
        if !in_hole(bar, step) {
            self.notes.push(note(key, at(bar, step), STEP - 10, vel));
        }
    }

    /// `n` hits from `step`, `gap` ticks apart, velocity rising from `from` to `to`.
    fn roll(&mut self, key: u8, (bar, step): (i64, i64), n: i64, gap: i64, (from, to): (u8, u8)) {
        for k in 0..n {
            let v = i64::from(from) + (i64::from(to) - i64::from(from)) * k / (n - 1).max(1);
            self.notes
                .push(note(key, at(bar, step) + k * gap, gap - 10, v as u8));
        }
    }
}

/// Kick, clap (with a snare layered under it) and hats (with open hats and crashes).
fn drum_notes() -> (Vec<Note>, Vec<Note>, Vec<Note>) {
    let (mut kick, mut clap, mut hats) = (Kit::default(), Kit::default(), Kit::default());
    for bar in 1..=BARS {
        let odd = pos(bar) % 2 == 1;
        // The kick lands with the 808's downbeats.
        let kick_steps: &[(i64, u8)] = if odd {
            &[(0, 127), (6, 110), (10, 120)]
        } else {
            &[(0, 127), (8, 115)]
        };
        match bar {
            1..=4 | 69..=72 => {
                for s in (0..16).step_by(2) {
                    if !(bar % 4 == 0 && s >= 12) {
                        hats.hit(HAT, bar, s, if s % 4 == 0 { 70 } else { 35 });
                    }
                }
                if bar % 4 == 0 {
                    hats.roll(HAT, (bar, 12), 8, 120, (40, 100));
                }
                if matches!(bar, 3 | 4 | 71 | 72) {
                    clap.hit(CLAP, bar, 8, 110);
                }
            }
            5..=7 | 65..=68 => {
                if bar <= 66 {
                    for &(s, v) in kick_steps {
                        kick.hit(KICK, bar, s, v.min(110));
                    }
                }
                for s in [4, 12] {
                    clap.hit(CLAP, bar, s, 115);
                    clap.hit(SNARE, bar, s, 90);
                }
                for s in (0..16).step_by(2) {
                    if s == 14 && pos(bar) != 4 {
                        hats.hit(OPEN_HAT, bar, s, 95);
                    } else {
                        hats.hit(HAT, bar, s, if s % 4 == 0 { 100 } else { 45 });
                    }
                }
                if bar == 65 {
                    hats.hit(CRASH, bar, 0, 100);
                }
            }
            // The cut before the switch: steps 12–15 silent.
            8 => {
                kick.hit(KICK, bar, 0, 120);
                kick.hit(KICK, bar, 8, 110);
                for s in 0..12 {
                    clap.hit(SNARE, bar, s, (70 + s * 5) as u8);
                }
                for s in (0..12).step_by(2) {
                    hats.hit(HAT, bar, s, 90);
                }
            }
            _ if drop_bar(bar) => {
                let two = bar >= 41;
                let eighth = (bar - 8) % 8 == 0;
                for &(s, v) in kick_steps {
                    kick.hit(KICK, bar, s, v);
                }
                for s in [4, 12] {
                    clap.hit(CLAP, bar, s, 127);
                    clap.hit(SNARE, bar, s, 100);
                }
                if eighth {
                    for (s, v) in [(12, 70), (13, 90), (14, 105), (15, 127)] {
                        clap.hit(SNARE, bar, s, v);
                    }
                }
                if two && !odd {
                    clap.hit(CLAP, bar, 15, 60);
                }
                // Hats: eighths in drop 1, sixteenths in drop 2 and the final; rolls at the
                // end of the even bars (32nds in the fourth).
                let open: &[i64] = match bar {
                    57..=64 => &[2, 6, 10, 14],
                    41..=54 => &[6, 14],
                    _ if odd => &[14],
                    _ => &[],
                };
                let roll_from = if odd { 16 } else { 12 };
                let step = if two { 1 } else { 2 };
                for s in (0..roll_from).step_by(step) {
                    if open.contains(&s) && !eighth {
                        hats.hit(OPEN_HAT, bar, s, 95);
                        continue;
                    }
                    let v = match (two, s % 4) {
                        (_, 0) => 110,
                        (false, _) => 45,
                        (true, 2) => 80,
                        (true, _) => 35,
                    };
                    hats.hit(HAT, bar, s, v);
                }
                if !odd {
                    if pos(bar) == 4 {
                        hats.roll(HAT, (bar, 12), 8, 120, (40, 120));
                    } else {
                        hats.roll(HAT, (bar, 12), 6, 160, (45, 115));
                    }
                }
                if matches!(bar, 9 | 17 | 41 | 49 | 57 | 61) {
                    hats.hit(CRASH, bar, 0, 120);
                }
            }
            // Break: half-time clap, quarter then eighth hats.
            25..=32 => {
                if bar == 25 {
                    kick.hit(KICK, bar, 0, 120);
                    hats.hit(CRASH, bar, 0, 100);
                }
                clap.hit(CLAP, bar, 8, 105);
                let gap = if bar < 29 { 4 } else { 2 };
                for s in (0..16).step_by(gap) {
                    hats.hit(HAT, bar, s, if s % 4 == 0 { 60 } else { 35 });
                }
            }
            // Build: kick on quarters, snare roll getting faster; bar 40 silent from step 10.
            33..=40 => {
                if bar == 33 {
                    hats.hit(CRASH, bar, 0, 90);
                }
                if bar <= 38 {
                    for s in [0, 4, 8, 12] {
                        kick.hit(KICK, bar, s, 110);
                    }
                    clap.hit(CLAP, bar, 4, 100);
                    clap.hit(CLAP, bar, 12, 100);
                }
                match bar {
                    33..=36 => (0..16).step_by(2).for_each(|s| hats.hit(HAT, bar, s, 60)),
                    37..=39 => {
                        let v = [60, 75, 90][(bar - 37) as usize];
                        (0..16).for_each(|s| hats.hit(HAT, bar, s, v));
                    }
                    _ => (0..10).for_each(|s| hats.hit(HAT, bar, s, 100)),
                }
                match bar {
                    33..=36 => (0..4).for_each(|k| {
                        clap.hit(SNARE, bar, k * 4, (60 + ((bar - 33) * 4 + k) * 2) as u8);
                    }),
                    37..=38 => (0..8).for_each(|k| {
                        clap.hit(SNARE, bar, k * 2, (92 + (bar - 37) * 8 + k) as u8);
                    }),
                    39 => (0..16).for_each(|s| clap.hit(SNARE, bar, s, (108 + s) as u8)),
                    _ => clap.roll(SNARE, (bar, 0), 20, 120, (110, 127)),
                }
            }
            // Half-time.
            55..=56 => {
                kick.hit(KICK, bar, 0, 127);
                clap.hit(CLAP, bar, 8, 127);
                for s in (0..16).step_by(2) {
                    hats.hit(HAT, bar, s, 60);
                }
                if bar == 56 {
                    for (s, v) in [(12, 80), (13, 95), (14, 110), (15, 125)] {
                        clap.hit(SNARE, bar, s, v);
                    }
                }
            }
            _ => {}
        }
    }
    (kick.notes, clap.notes, hats.notes)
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

/// A low-pass auto filter without LFO at `cutoff` (automated where needed).
fn lowpass(cutoff: f32) -> Fx {
    (
        "autofilter",
        vec![
            (autofilter::id::MODE, 0.0),
            (autofilter::id::CUTOFF, cutoff),
            (autofilter::id::RESONANCE, 0.15),
            (autofilter::id::LFO_AMOUNT, 0.0),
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

/// Section names and their first bars (markers).
const SECTIONS: [(i64, &str); 12] = [
    (1, "Hook intro"),
    (5, "Pre-switch"),
    (9, "Drop 1 (switch)"),
    (17, "Drop 1b"),
    (25, "Break"),
    (33, "Build"),
    (41, "Drop 2"),
    (49, "Drop 2b"),
    (55, "Half-time"),
    (57, "Final"),
    (65, "Outro"),
    (69, "Outro (intro again)"),
];

/// The song.
pub fn phonk_song() -> Project {
    const POLY: &str = musiton_devices::POLYSYNTH;
    let mut project = assemble(Some("phonk"), 130.0, BARS, 1, || {
        let (kick, clap, hats) = drum_notes();
        vec![
            part(
                "Kick",
                [220, 70, 60],
                0.0,
                ("drums", "Phonk"),
                &[
                    (dr::KICK_TUNE, 46.0),
                    (dr::KICK_DECAY, 0.30),
                    (dr::KICK_PUNCH, 0.85),
                    (dr::KICK_CLICK, 0.55),
                    (dr::KICK_LEVEL, 1.0),
                ],
                vec![
                    ("transient", vec![(transient::id::ATTACK, 0.4)]),
                    (
                        "saturation",
                        vec![
                            (saturation::id::DRIVE, 16.0),
                            (saturation::id::KIND, 1.0),
                            (saturation::id::TONE, 9_000.0),
                            (saturation::id::OUTPUT, -8.0),
                        ],
                    ),
                ],
                kick,
            ),
            part(
                "Clap",
                [230, 110, 80],
                6.0,
                ("drums", "Phonk"),
                &[
                    (dr::CLAP_DECAY, 0.35),
                    (dr::CLAP_LEVEL, 1.0),
                    (dr::SNARE_TUNE, 190.0),
                    (dr::SNARE_TONE, 0.45),
                    (dr::SNARE_DECAY, 0.22),
                    (dr::SNARE_LEVEL, 0.75),
                ],
                vec![
                    drive(9.0, 2.0),
                    (
                        "compressor",
                        vec![
                            (compressor::id::THRESHOLD, -18.0),
                            (compressor::id::RATIO, 4.0),
                            (compressor::id::ATTACK, 0.01),
                            (compressor::id::RELEASE, 0.1),
                            (compressor::id::MAKEUP, 3.0),
                        ],
                    ),
                    (
                        "reverb",
                        vec![
                            (reverb::id::MIX, 0.32),
                            (reverb::id::DECAY, 1.8),
                            (reverb::id::SIZE, 1.2),
                            (reverb::id::PREDELAY, 0.015),
                            (reverb::id::DAMPING, 6_000.0),
                        ],
                    ),
                ],
                clap,
            ),
            part(
                "Hats",
                [230, 180, 90],
                5.0,
                ("drums", "Phonk"),
                &[
                    (dr::HAT_TONE, 8_500.0),
                    (dr::HAT_DECAY, 0.03),
                    (dr::OPEN_DECAY, 0.28),
                    (dr::HAT_LEVEL, 0.55),
                    (dr::CYMBAL_DECAY, 2.0),
                    (dr::CYMBAL_LEVEL, 0.5),
                ],
                vec![drive(6.0, 0.0), room(0.1)],
                hats,
            ),
            part(
                "808",
                [90, 170, 230],
                -9.0,
                (POLY, "Phonk 808"),
                &[(ps::GLIDE, 0.06), (ps::GLIDE_MODE, 0.0)],
                vec![
                    (
                        "compressor",
                        vec![
                            (compressor::id::THRESHOLD, -24.0),
                            (compressor::id::RATIO, 4.0),
                            (compressor::id::ATTACK, 0.0005),
                            (compressor::id::RELEASE, 0.06),
                            (compressor::id::SIDECHAIN, 1.0),
                        ],
                    ),
                    drive(14.0, 2.0),
                    lowpass(16_000.0),
                ],
                bass_notes(),
            ),
            part(
                "Bell",
                [180, 160, 240],
                -3.0,
                ("fm", "Bell"),
                &[],
                vec![lowpass(3_000.0), room(0.4)],
                bell_notes(),
            ),
            part(
                "Pad",
                [110, 200, 170],
                -10.0,
                ("strings", "Dark pad"),
                &[],
                vec![
                    (
                        "ducker",
                        vec![
                            (ducker::id::DEPTH, 6.0),
                            (ducker::id::RATE, 0.0),
                            (ducker::id::RELEASE, 0.12),
                        ],
                    ),
                    room(0.3),
                ],
                pad_notes(),
            ),
            part(
                "Music box",
                [230, 220, 140],
                -4.0,
                ("mallets", "Music box"),
                &[],
                vec![
                    (
                        "delay",
                        vec![
                            (delay::id::SYNC, 1.0),
                            (delay::id::DIVISION, 7.0),
                            (delay::id::FEEDBACK, 0.3),
                            (delay::id::MIX, 0.2),
                        ],
                    ),
                    room(0.4),
                ],
                music_box_notes(),
            ),
            part(
                "Cowbell",
                [240, 200, 60],
                -12.0,
                (POLY, "Phonk cowbell"),
                // Short and dark: a tick, not a melody.
                &[(ps::AMP_D, 0.1), (ps::AMP_R, 0.05), (ps::CUTOFF, 1_800.0)],
                vec![drive(4.0, 0.0), room(0.15)],
                cowbell_notes(),
            ),
            part(
                "Riser",
                [200, 200, 200],
                -14.0,
                (POLY, "Riser"),
                &[],
                vec![room(0.3)],
                vec![
                    note(60, at(5, 0), 58 * STEP - 10, 100),
                    note(60, at(33, 0), 122 * STEP - 10, 100),
                ],
            ),
        ]
    });
    // The 808 ducks a little under the kick (its compressor listens to the kick track).
    let kick = project
        .tracks
        .iter()
        .find(|t| t.name == "Kick")
        .map(|t| t.id);
    if let Some(t) = project.tracks.iter_mut().find(|t| t.name == "808") {
        if let Some(c) = t.devices.get_mut(1) {
            c.sidechain = kick;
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
    master_bus(&mut project, 14.0);
    project
}

/// The 808's filter and long glides, the riser, the pad's level and pumping.
fn automation(project: &mut Project) {
    // Bar positions as in the plan (bar n starts at n − 1).
    let pts = |v: &[(f64, f32)]| v.iter().map(|&(x, y)| (x - 1.0, y)).collect::<Vec<_>>();
    automate(
        project,
        "Riser",
        0,
        ps::CUTOFF,
        &pts(&[
            (5.0, 300.0),
            (8.625, 12_000.0),
            (33.0, 300.0),
            (40.625, 12_000.0),
        ]),
    );
    automate_volume(
        project,
        "Riser",
        &pts(&[
            (1.0, -60.0),
            (5.0, -30.0),
            (8.6, 0.0),
            (8.625, -60.0),
            (33.0, -30.0),
            (40.6, 0.0),
            (40.625, -60.0),
        ]),
    );
    // 808: sounds as if through a phone in the intro, opens for the switch, closes again
    // for the outro.
    automate(
        project,
        "808",
        3,
        autofilter::id::CUTOFF,
        &pts(&[
            (1.0, 1_500.0),
            (5.0, 1_500.0),
            (8.625, 16_000.0),
            (65.0, 16_000.0),
            (69.0, 1_500.0),
        ]),
    );
    // The long slides at the end of every second bar: glide 0.06 s → 0.2 s from step 13
    // to the next bar's second sixteenth.
    let mut glide = vec![(1.0, 0.06)];
    for bar in (1..BARS).filter(|&b| long_slide(b)) {
        let b = bar as f64;
        glide.extend([
            (b + 12.9 / 16.0, 0.06),
            (b + 13.0 / 16.0, 0.2),
            (b + 1.0 + 1.0 / 16.0, 0.2),
            (b + 1.0 + 1.1 / 16.0, 0.06),
        ]);
    }
    automate(project, "808", 0, ps::GLIDE, &pts(&glide));
    automate_volume(
        project,
        "Pad",
        &pts(&[
            (1.0, -6.0),
            (8.6, -6.0),
            (8.625, -60.0),
            (9.0, 0.0),
            (24.99, 0.0),
            (25.0, 3.0),
            (32.99, 3.0),
            (33.0, 0.0),
            (40.6, 3.0),
            (40.625, -60.0),
            (41.0, 0.0),
            (65.0, 0.0),
            (69.0, -6.0),
        ]),
    );
    automate(
        project,
        "Pad",
        1,
        ducker::id::DEPTH,
        &pts(&[
            (1.0, 0.0),
            (9.0, 6.0),
            (25.0, 0.0),
            (41.0, 6.0),
            (65.0, 0.0),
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
    fn the_808_carries_the_hook_and_the_beat_drops_at_bar_9() {
        let p = phonk_song();
        let bass = notes(&p, "808");
        assert_eq!(bass.iter().map(|n| n.start.0).min(), Some(0));
        // No kick before the pre-switch; the kick lands on 808 notes in the drops.
        let kicks: Vec<i64> = notes(&p, "Kick").iter().map(|n| n.start.0).collect();
        assert!(kicks.iter().all(|&k| k >= 4 * BAR));
        for k in kicks.iter().filter(|&&k| (8 * BAR..24 * BAR).contains(&k)) {
            assert!(
                bass.iter().any(|n| n.start.0 == *k),
                "kick at {k} without 808"
            );
        }
        // The hole: nothing starts on steps 3–5 of bar 12 (a fourth bar).
        for t in &p.tracks {
            let Some(Clip::Midi(m)) = t.clips.first() else {
                continue;
            };
            assert!(
                m.notes
                    .iter()
                    .all(|n| !(11 * BAR + 3 * STEP..11 * BAR + 6 * STEP).contains(&n.start.0)),
                "{}",
                t.name
            );
            // The cut before the switch: nothing starts in bar 8 from step 12.
            assert!(
                m.notes
                    .iter()
                    .all(|n| !(7 * BAR + 12 * STEP..8 * BAR).contains(&n.start.0)),
                "{}",
                t.name
            );
        }
        // Quiet, short cowbell: only two ticks a bar in the drops.
        let cowbell = notes(&p, "Cowbell");
        assert!(cowbell
            .iter()
            .all(|n| n.length.0 < STEP && n.velocity <= 55));
        // No bright major colour: no D# or G# anywhere in the pad.
        assert!(notes(&p, "Pad")
            .iter()
            .all(|n| n.pitch % 12 != 3 && n.pitch % 12 != 8));
        // The outro repeats the intro, so the song loops.
        let intro: Vec<(i64, u8)> = bass
            .iter()
            .filter(|n| n.start.0 < 4 * BAR)
            .map(|n| (n.start.0, n.pitch))
            .collect();
        let outro: Vec<(i64, u8)> = bass
            .iter()
            .filter(|n| n.start.0 >= 68 * BAR)
            .map(|n| (n.start.0 - 68 * BAR, n.pitch))
            .collect();
        assert_eq!(intro, outro);
        assert_eq!(p.markers.len(), SECTIONS.len());
    }
}
