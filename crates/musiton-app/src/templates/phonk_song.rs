//! "Phonk song": an original 72-bar drift-phonk song (2:13, 130 BPM, F# minor) designed
//! by the four music-theory agents to go viral under short videos: a pitched-cowbell hook
//! in a 3-3-2 rhythm from second 0, the beat slamming in at bar 9 (0:15) together with a
//! colour chord (B major instead of B minor), a one-beat "hole" in every fourth hook bar,
//! and an outro that repeats the intro so the song loops. The full plan is in NOTES.md
//! ("Phonk song").
//!
//! Bars are counted from 1 as in the plan; a step is a sixteenth (0 … 15).

use super::{assemble, automate, automate_volume, master_bus, preset, Part, Project, BAR, STEP};
use musiton_core::ids::MarkerId;
use musiton_core::Tick;
use musiton_devices::drums::id as dr;
use musiton_devices::effects::{autofilter, compressor, delay, ducker, reverb, saturation};
use musiton_devices::polysynth::id as ps;
use musiton_project::{Marker, Note};

/// Length of the song in bars.
pub const BARS: i64 = 72;

// Drum keys of the drum synth.
const KICK: u8 = 36;
const RIM: u8 = 37;
const SNARE: u8 = 38;
const CLAP: u8 = 39;
const HAT: u8 = 42;
const LOW_TOM: u8 = 45;
const OPEN_HAT: u8 = 46;
const HIGH_TOM: u8 = 48;
const CRASH: u8 = 49;
const COWBELL: u8 = 56;

/// Start of sixteenth `step` of bar `bar` (bars counted from 1).
fn at(bar: i64, step: i64) -> i64 {
    (bar - 1) * BAR + step * STEP
}

fn note(pitch: u8, start: i64, len: i64, vel: u8) -> Note {
    super::note(pitch, vel.clamp(1, 127), start, len.max(10))
}

/// Position of a bar in the four-bar loop (1 … 4).
fn pos(bar: i64) -> i64 {
    (bar - 1) % 4 + 1
}

// ---- the hook -------------------------------------------------------------------------

/// One hook bar: (step, MIDI key, length in sixteenths, velocity).
type HookBar = &'static [(i64, u8, i64, u8)];

const A: HookBar = &[
    (0, 73, 3, 110),
    (3, 73, 3, 100),
    (6, 69, 2, 110),
    (8, 73, 2, 110),
    (10, 71, 2, 105),
    (12, 69, 4, 105),
];
const B: HookBar = &[
    (0, 66, 3, 110),
    (3, 66, 3, 100),
    (6, 69, 2, 110),
    (8, 73, 4, 110),
];
/// Bar 2 of the hook from bar 49: ends on E5 (the ninth of D).
const B2: HookBar = &[
    (0, 66, 3, 110),
    (3, 66, 3, 100),
    (6, 69, 2, 110),
    (8, 76, 4, 115),
];
/// Bar 3 in the drops: the colour note D#.
const C: HookBar = &[
    (0, 75, 3, 115),
    (3, 75, 3, 100),
    (6, 71, 2, 110),
    (8, 75, 2, 110),
    (10, 73, 2, 105),
    (12, 71, 4, 105),
];
/// Bar 3 before the switch: D natural (B minor).
const CV: HookBar = &[
    (0, 74, 3, 115),
    (3, 74, 3, 100),
    (6, 71, 2, 110),
    (8, 74, 2, 110),
    (10, 73, 2, 105),
    (12, 71, 4, 105),
];
/// Bar 4 with the hole on steps 3–5.
const D: HookBar = &[
    (0, 78, 3, 115),
    (6, 78, 2, 110),
    (8, 76, 2, 110),
    (10, 73, 2, 105),
    (12, 71, 4, 100),
];
/// Bar 4 before the switch: stops after E5, then silence.
const D_CUT: HookBar = &[(0, 78, 3, 115), (6, 78, 2, 110), (8, 76, 2, 110)];
/// Bar 64: the hole filled once (F#5 G#5 F#5), the song's only G#5.
const D_FILL: HookBar = &[
    (0, 78, 3, 115),
    (3, 78, 1, 100),
    (4, 80, 1, 115),
    (5, 78, 1, 105),
    (6, 78, 2, 110),
    (8, 76, 2, 110),
    (10, 73, 2, 105),
    (12, 71, 4, 100),
];

/// The hook bar for `bar`: verse (`verse` = B minor in bar 3) or drop, with the late
/// bar-2 ending from bar 49 when `late` is set.
fn hook_bar(bar: i64, verse: bool, late: bool) -> HookBar {
    match pos(bar) {
        1 => A,
        2 if late && bar >= 49 => B2,
        2 => B,
        3 if verse => CV,
        3 => C,
        _ => D,
    }
}

/// Adds hook bar `h` at `bar`, moved by `shift` semitones, velocities changed by `dv`.
fn put_hook(out: &mut Vec<Note>, bar: i64, h: HookBar, shift: i32, dv: i32) {
    for &(s, key, len, vel) in h {
        let key = (i32::from(key) + shift).clamp(0, 127) as u8;
        let vel = (i32::from(vel) + dv).clamp(1, 127) as u8;
        out.push(note(key, at(bar, s), len * STEP - 10, vel));
    }
}

fn cowbell_notes() -> Vec<Note> {
    let mut out = Vec::new();
    for bar in 1..=BARS {
        match bar {
            1..=4 | 69..=72 => put_hook(&mut out, bar, hook_bar(bar, true, false), 0, 0),
            5..=7 => put_hook(&mut out, bar, hook_bar(bar, true, false), 0, 0),
            8 => put_hook(&mut out, bar, D_CUT, 0, 0),
            9..=24 | 41..=48 | 65..=68 => {
                put_hook(&mut out, bar, hook_bar(bar, false, false), 0, 0);
            }
            33..=38 => {
                let vel = 90 + 5 * (bar - 33) as u8;
                for s in [0, 3, 6] {
                    out.push(note(73, at(bar, s), 2 * STEP - 10, vel));
                }
            }
            39 => (0..16)
                .step_by(2)
                .for_each(|s| out.push(note(73, at(bar, s), STEP - 10, 115))),
            40 => (0..10).for_each(|s| out.push(note(73, at(bar, s), STEP - 10, 120))),
            49..=63 => put_hook(&mut out, bar, hook_bar(bar, false, true), 0, 0),
            64 => put_hook(&mut out, bar, D_FILL, 0, 0),
            _ => {}
        }
    }
    out
}

/// The pluck doubling the hook (17–24, 41–64).
fn pluck_notes() -> Vec<Note> {
    let mut out = Vec::new();
    for bar in (17..=24).chain(41..=64) {
        let h = if bar == 64 {
            D_FILL
        } else {
            hook_bar(bar, false, true)
        };
        put_hook(&mut out, bar, h, 0, 0);
    }
    out
}

/// The supersaw an octave above the hook in the final section (57–64).
fn supersaw_notes() -> Vec<Note> {
    let mut out = Vec::new();
    for bar in 57..=64 {
        let h = if bar == 64 {
            D_FILL
        } else {
            hook_bar(bar, false, true)
        };
        put_hook(&mut out, bar, h, 12, -12);
    }
    out
}

/// Kalimba in the break: a slow falling counter-line, then the hook (softer).
fn kalimba_notes() -> Vec<Note> {
    let mut out = vec![
        note(78, at(25, 0), 12 * STEP - 10, 95),
        note(76, at(25, 12), 4 * STEP - 10, 85),
        note(76, at(26, 0), 16 * STEP - 10, 90),
        note(74, at(27, 0), 12 * STEP - 10, 95),
        note(73, at(27, 12), 4 * STEP - 10, 85),
        note(71, at(28, 0), 16 * STEP - 10, 90),
    ];
    for bar in 29..=32 {
        put_hook(&mut out, bar, hook_bar(bar, true, false), 0, -10);
    }
    out
}

// ---- chords ---------------------------------------------------------------------------

const F_SHARP_M7: &[u8] = &[54, 57, 61, 64];
const D_MAJ9: &[u8] = &[50, 54, 57, 61, 64];
const B_ADD9: &[u8] = &[54, 59, 61, 63];
const B_M_ADD9: &[u8] = &[54, 59, 61, 62];
const E_ADD9: &[u8] = &[52, 56, 59, 66];
const A_OVER_C_SHARP: &[u8] = &[49, 57, 61, 64];
const C_SHARP_7SUS4: &[u8] = &[49, 56, 59, 66];

/// The pad chord of `bar`.
fn chord_of(bar: i64) -> &'static [u8] {
    let p = pos(bar);
    match bar {
        25..=32 => [D_MAJ9, A_OVER_C_SHARP, B_M_ADD9, E_ADD9][p as usize - 1],
        33..=40 => [D_MAJ9, E_ADD9, F_SHARP_M7, C_SHARP_7SUS4][p as usize - 1],
        1..=8 | 69..=72 => [F_SHARP_M7, D_MAJ9, B_M_ADD9, E_ADD9][p as usize - 1],
        _ => [F_SHARP_M7, D_MAJ9, B_ADD9, E_ADD9][p as usize - 1],
    }
}

fn pad_notes() -> Vec<Note> {
    let mut out = Vec::new();
    for bar in 1..=BARS {
        // Shortened before the cut of bars 8 and 40.
        let len = if bar == 8 || bar == 40 { 10 } else { 16 };
        for &k in chord_of(bar) {
            out.push(note(k, at(bar, 0), len * STEP - 10, 80));
        }
    }
    out
}

/// Pluck stabs in drop 2 (41–54, 57–64), one step after the kicks.
fn stab_notes() -> Vec<Note> {
    let mut out = Vec::new();
    for bar in (41..=54).chain(57..=64) {
        let voicing: &[u8] = match pos(bar) {
            1 => &[57, 61, 64],
            2 => &[54, 57, 61],
            3 => &[54, 59, 63],
            _ => &[56, 59, 64],
        };
        for s in [1, 4, 7, 11, 14] {
            if pos(bar) == 4 && s == 4 {
                continue; // the hole
            }
            for &k in voicing {
                out.push(note(k, at(bar, s), STEP - 10, 85));
            }
        }
    }
    out
}

// ---- 808 ------------------------------------------------------------------------------

const F_SHARP1: u8 = 30;
const B1: u8 = 35;
const C_SHARP2: u8 = 37;
const D2: u8 = 38;
const E2: u8 = 40;
const F_SHARP2: u8 = 42;

fn bass_notes() -> Vec<Note> {
    let mut out = Vec::new();
    let mut put = |bar: i64, s: i64, key: u8, len: i64, vel: u8| {
        out.push(note(key, at(bar, s), len * STEP - 10, vel));
    };
    for bar in 1..=BARS {
        match bar {
            5..=8 => {
                let root = [F_SHARP1, D2, B1, E2][pos(bar) as usize - 1];
                put(bar, 0, root, if bar == 8 { 3 } else { 6 }, 110);
                put(bar, 6, root, 4, 105);
            }
            25 => put(bar, 0, D2, 16, 115),
            55 => put(bar, 0, B1, 16, 115),
            56 => {
                put(bar, 0, E2, 3, 115);
                put(bar, 6, E2, 7, 112);
                put(bar, 13, C_SHARP2, 3, 105);
            }
            37..=38 => (0..16)
                .step_by(2)
                .for_each(|s| put(bar, s, C_SHARP2, 2, 100)),
            39 => (0..16).for_each(|s| put(bar, s, C_SHARP2, 1, 105)),
            40 => (0..10).for_each(|s| put(bar, s, C_SHARP2, 1, 110)),
            9..=24 | 41..=54 | 57..=68 => {
                let last = bar != 68;
                match pos(bar) {
                    1 => {
                        put(bar, 0, F_SHARP2, 3, 115);
                        put(bar, 3, F_SHARP1, 3, 110);
                        put(bar, 6, F_SHARP1, 4, 112);
                        put(bar, 10, F_SHARP1, 3, 115);
                        if last {
                            put(bar, 13, F_SHARP2, 3, 105);
                        }
                    }
                    2 => {
                        for (s, len, vel) in [(0, 3, 115), (3, 3, 110), (6, 4, 112), (10, 3, 115)] {
                            put(bar, s, D2, len, vel);
                        }
                        // Slides up a fourth into B1 (the 808 glides between notes).
                        put(bar, 13, F_SHARP1, 3, 105);
                    }
                    3 => {
                        for (s, len, vel) in [
                            (0, 3, 115),
                            (3, 3, 110),
                            (6, 4, 112),
                            (10, 3, 115),
                            (13, 3, 105),
                        ] {
                            put(bar, s, B1, len, vel);
                        }
                    }
                    _ => {
                        // The hole: nothing on steps 3–5.
                        put(bar, 0, E2, 3, 115);
                        put(bar, 6, E2, 4, 112);
                        put(bar, 10, E2, 3, 115);
                        if last {
                            // Slides up into F#2 at the next bar.
                            put(bar, 13, C_SHARP2, 3, 105);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    out
}

// ---- drums ----------------------------------------------------------------------------

/// Collects drum hits.
#[derive(Default)]
struct Kit {
    notes: Vec<Note>,
}

impl Kit {
    fn hit(&mut self, key: u8, bar: i64, step: i64, vel: u8) {
        self.notes.push(note(key, at(bar, step), STEP - 10, vel));
    }

    /// A hit `ticks` after `step`, `len` ticks long.
    fn hit_at(&mut self, key: u8, bar: i64, step: i64, ticks: i64, len: i64, vel: u8) {
        self.notes.push(note(key, at(bar, step) + ticks, len, vel));
    }

    /// A closed hat: odd steps swing 19 ticks late.
    fn hat(&mut self, bar: i64, step: i64, vel: u8) {
        let swing = if step % 2 == 1 { 19 } else { 0 };
        self.hit_at(HAT, bar, step, swing, STEP - 20, vel);
    }
}

/// The drop's sixteenth hats: 100 on the beat, 80 on the eighths, 55 between.
fn drop_hat_vel(step: i64) -> u8 {
    match step % 4 {
        0 => 100,
        2 => 80,
        _ => 55,
    }
}

/// Kick (own track) and the rest of the kit.
fn drum_notes() -> (Vec<Note>, Vec<Note>) {
    let mut kick = Kit::default();
    let mut kit = Kit::default();
    for bar in 1..=BARS {
        let p4 = pos(bar) == 4;
        match bar {
            // Intro (and its copy at the end).
            1..=4 | 69..=72 => {
                for s in (0..16).step_by(2) {
                    if p4 && s == 4 {
                        continue;
                    }
                    kit.hat(bar, s, if s % 4 == 0 { 70 } else { 50 });
                }
                if bar == 4 {
                    kick.hit(KICK, bar, 14, 65);
                    kick.hit(KICK, bar, 15, 105);
                }
            }
            // Pre-switch.
            5..=7 => {
                kick.hit(KICK, bar, 0, 120);
                kick.hit(KICK, bar, 6, 105);
                kit.hit(CLAP, bar, 4, 95);
                kit.hit(CLAP, bar, 12, 95);
                for s in (0..16).step_by(2) {
                    kit.hat(bar, s, if s % 4 == 0 { 100 } else { 60 });
                }
                if bar == 6 {
                    kit.hat(bar, 15, 60);
                }
                if bar == 7 {
                    for (k, s) in (0..16).step_by(2).enumerate() {
                        kit.hit(SNARE, bar, s, 60 + 4 * k as u8);
                    }
                }
            }
            // The fill before the switch; steps 10–15 silent.
            8 => {
                kick.hit(KICK, bar, 0, 120);
                kick.hit(KICK, bar, 6, 105);
                for (s, v) in [(0, 100), (2, 60), (6, 60), (8, 100)] {
                    kit.hat(bar, s, v);
                }
                for (s, v) in [70, 76, 82, 88, 94, 100, 106, 115].into_iter().enumerate() {
                    kit.hit(SNARE, bar, s as i64, v);
                }
                kit.hit(HIGH_TOM, bar, 8, 110);
                kit.hit(LOW_TOM, bar, 9, 110);
            }
            // Drop 1, drop 2 and the final.
            9..=24 | 41..=54 | 57..=64 => {
                let two = bar >= 41;
                let fill = matches!(bar, 16 | 24 | 48 | 64);
                let even = bar % 2 == 0;
                // Kick.
                for (s, v) in [(0, 127), (3, 110), (6, 115), (10, 120), (13, 100)] {
                    if (p4 && s == 3) || (fill && s == 13) {
                        continue;
                    }
                    kick.hit(KICK, bar, s, v);
                }
                if two && even {
                    kick.hit(KICK, bar, 15, 90);
                }
                // Clap.
                if fill {
                    for (s, v) in [(12, 60), (13, 75), (14, 90), (15, 110)] {
                        kit.hit(CLAP, bar, s, v);
                    }
                } else {
                    if !p4 {
                        kit.hit(CLAP, bar, 4, 118);
                    }
                    kit.hit(CLAP, bar, 12, 118);
                    if two {
                        kit.hit(CLAP, bar, 11, 70);
                    }
                }
                // Snare ghosts and layer.
                kit.hit(SNARE, bar, 7, 40);
                kit.hit(SNARE, bar, 12, 90);
                if !fill {
                    kit.hit(SNARE, bar, 15, 45);
                }
                // Open hats replace the closed hat on their steps.
                let open: &[i64] = match bar {
                    17..=24 if !p4 => &[14],
                    41..=54 if !even => &[14],
                    57..=64 if !even => &[2, 6, 10, 14],
                    57..=64 => &[2, 6, 10],
                    _ => &[],
                };
                for &s in open {
                    kit.hit(OPEN_HAT, bar, s, 85);
                }
                // Closed hats.
                let roll_from = if two && even {
                    Some(12) // 6-note roll over steps 12–15
                } else if p4 {
                    Some(14) // triplet over steps 14–15
                } else {
                    None
                };
                for s in 0..16 {
                    if (p4 && (3..=5).contains(&s))
                        || open.contains(&s)
                        || roll_from.is_some_and(|r| s >= r)
                    {
                        continue;
                    }
                    kit.hat(bar, s, drop_hat_vel(s));
                }
                match roll_from {
                    Some(12) => {
                        for (k, v) in [55, 64, 73, 82, 91, 100].into_iter().enumerate() {
                            kit.hit_at(HAT, bar, 12, 160 * k as i64, 140, v);
                        }
                    }
                    Some(_) => {
                        for (k, v) in [60, 75, 90].into_iter().enumerate() {
                            kit.hit_at(HAT, bar, 14, 160 * k as i64, 150, v);
                        }
                    }
                    None => {}
                }
                // Crashes.
                let crash = match bar {
                    9 | 41 => Some(120),
                    17 | 49 | 61 => Some(110),
                    57 => Some(127),
                    _ => None,
                };
                if let Some(v) = crash {
                    kit.hit(CRASH, bar, 0, v);
                }
            }
            // Break.
            25..=32 => {
                if bar == 25 {
                    kick.hit(KICK, bar, 0, 120);
                    kit.hit(CRASH, bar, 0, 100);
                }
                kit.hit(CLAP, bar, 12, 80);
                if bar != 32 {
                    kit.hit(RIM, bar, 3, 65);
                }
                kit.hit(RIM, bar, 10, 65);
                if bar == 32 {
                    for (s, v) in [(12, 50), (13, 60), (14, 70), (15, 80)] {
                        kit.hit(RIM, bar, s, v);
                    }
                }
                kit.hit(COWBELL, bar, 6, 60);
                kit.hit(COWBELL, bar, 14, 60);
                for s in [0, 4, 8, 12] {
                    if (bar == 28 || bar == 32) && s == 4 {
                        continue;
                    }
                    kit.hat(bar, s, 50);
                }
            }
            // Build-up; bar 40 is silent from step 10.
            33..=40 => {
                if bar == 33 {
                    kit.hit(CRASH, bar, 0, 90);
                }
                if bar <= 38 {
                    for s in [0, 4, 8, 12] {
                        kick.hit(KICK, bar, s, 110);
                    }
                    kit.hit(CLAP, bar, 4, 90);
                    kit.hit(CLAP, bar, 12, 90);
                }
                match bar {
                    33..=36 => (0..16).step_by(2).for_each(|s| kit.hat(bar, s, 60)),
                    37..=39 => {
                        let v = [60, 75, 90][(bar - 37) as usize];
                        (0..16).for_each(|s| kit.hat(bar, s, v));
                    }
                    _ => (0..10).for_each(|s| kit.hat(bar, s, 100)),
                }
                // Snare roll: quarters, eighths, sixteenths, 32nds, getting louder.
                match bar {
                    33..=36 => {
                        for k in 0..4 {
                            let i = (bar - 33) * 4 + k;
                            kit.hit(SNARE, bar, k * 4, (60 + i * 2) as u8);
                        }
                    }
                    37..=38 => {
                        for k in 0..8 {
                            let i = (bar - 37) * 8 + k;
                            kit.hit(SNARE, bar, k * 2, (92 + i) as u8);
                        }
                    }
                    39 => (0..16).for_each(|s| kit.hit(SNARE, bar, s, (108 + s) as u8)),
                    _ => {
                        for k in 0..20 {
                            let v = 110 + (k * 17 / 19) as u8;
                            kit.hit_at(SNARE, bar, 0, k * 120, 110, v);
                        }
                    }
                }
            }
            // Half-time.
            55..=56 => {
                kick.hit(KICK, bar, 0, 127);
                kit.hit(CLAP, bar, 8, 118);
                for s in (0..16).step_by(2) {
                    if bar == 56 && s == 4 {
                        continue;
                    }
                    kit.hat(bar, s, 80);
                }
                if bar == 56 {
                    for (s, v) in [(12, 80), (13, 95), (14, 110), (15, 125)] {
                        kit.hit(SNARE, bar, s, v);
                    }
                }
            }
            // Outro A.
            65..=68 => {
                if bar == 65 {
                    kit.hit(CRASH, bar, 0, 100);
                    kick.hit(KICK, bar, 0, 120);
                }
                for s in (0..16).step_by(2) {
                    if bar == 68 && s == 4 {
                        continue;
                    }
                    kit.hat(bar, s, if s % 4 == 0 { 70 } else { 50 });
                }
                if bar != 68 {
                    kit.hit(CLAP, bar, 4, 90);
                }
                kit.hit(CLAP, bar, 12, 90);
            }
            _ => {}
        }
    }
    (kick.notes, kit.notes)
}

// ---- the song -------------------------------------------------------------------------

/// Delay synced to a dotted eighth.
fn dotted_delay(mix: f32, feedback: f32) -> (&'static str, Vec<(u64, f32)>) {
    (
        "delay",
        vec![
            (delay::id::SYNC, 1.0),
            (delay::id::DIVISION, 7.0),
            (delay::id::FEEDBACK, feedback),
            (delay::id::MIX, mix),
        ],
    )
}

fn room(mix: f32) -> (&'static str, Vec<(u64, f32)>) {
    ("reverb", vec![(reverb::id::MIX, mix)])
}

fn drive(db: f32, kind: f32) -> (&'static str, Vec<(u64, f32)>) {
    (
        "saturation",
        vec![(saturation::id::DRIVE, db), (saturation::id::KIND, kind)],
    )
}

/// A low-pass auto filter without LFO (its cutoff is automated).
fn sweep() -> (&'static str, Vec<(u64, f32)>) {
    (
        "autofilter",
        vec![
            (autofilter::id::MODE, 0.0),
            (autofilter::id::CUTOFF, 16_000.0),
            (autofilter::id::RESONANCE, 0.2),
            (autofilter::id::LFO_AMOUNT, 0.0),
        ],
    )
}

fn pump() -> (&'static str, Vec<(u64, f32)>) {
    (
        "ducker",
        vec![
            (ducker::id::DEPTH, 6.0),
            (ducker::id::RATE, 0.0),
            (ducker::id::RELEASE, 0.12),
        ],
    )
}

fn synth(
    name: &'static str,
    color: [u8; 3],
    trim_db: f32,
    preset_name: &str,
    extra: &[(u64, f32)],
    effects: Vec<(&'static str, Vec<(u64, f32)>)>,
    notes: Vec<Note>,
) -> Part {
    let mut params = preset(musiton_devices::POLYSYNTH, preset_name);
    params.extend_from_slice(extra);
    Part {
        name,
        color,
        trim_db,
        instrument: musiton_devices::POLYSYNTH,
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
    let mut project = assemble(Some("phonk"), 130.0, BARS, 1, || {
        let (kick, kit) = drum_notes();
        vec![
            Part {
                name: "Kick",
                color: [220, 70, 60],
                trim_db: 0.0,
                instrument: "drums",
                params: {
                    let mut p = preset("drums", "Phonk");
                    p.extend([(dr::KICK_CLICK, 0.5), (dr::KICK_DECAY, 0.35)]);
                    p
                },
                effects: vec![drive(12.0, 0.0)],
                notes: kick,
            },
            Part {
                name: "Drums",
                color: [220, 90, 80],
                trim_db: 4.0,
                instrument: "drums",
                params: preset("drums", "Phonk"),
                effects: vec![
                    ("compressor", vec![(compressor::id::THRESHOLD, -14.0)]),
                    room(0.15),
                ],
                notes: kit,
            },
            synth(
                "808",
                [90, 170, 230],
                -7.0,
                "Phonk 808",
                &[(ps::GLIDE, 0.09)],
                vec![
                    (
                        "compressor",
                        vec![
                            (compressor::id::THRESHOLD, -32.0),
                            (compressor::id::RATIO, 10.0),
                            (compressor::id::ATTACK, 0.0005),
                            (compressor::id::RELEASE, 0.06),
                            (compressor::id::SIDECHAIN, 1.0),
                        ],
                    ),
                    drive(14.0, 2.0),
                    sweep(),
                ],
                bass_notes(),
            ),
            synth(
                "Cowbell",
                [240, 200, 60],
                5.0,
                "Phonk cowbell",
                &[],
                vec![
                    drive(10.0, 1.0),
                    sweep(),
                    dotted_delay(0.2, 0.3),
                    room(0.25),
                ],
                cowbell_notes(),
            ),
            synth(
                "Hook pluck",
                [250, 150, 90],
                0.0,
                "Melodic pluck",
                &[(ps::AMP_R, 0.2)],
                vec![dotted_delay(0.15, 0.3), room(0.25)],
                pluck_notes(),
            ),
            synth(
                "Stabs",
                [200, 120, 220],
                -6.0,
                "Pluck",
                &[],
                vec![pump(), room(0.2)],
                stab_notes(),
            ),
            synth(
                "Supersaw",
                [170, 110, 240],
                -8.0,
                "Euphoric supersaw",
                &[],
                vec![pump(), room(0.3)],
                supersaw_notes(),
            ),
            synth(
                "Pad",
                [110, 200, 170],
                -8.0,
                "Warm pad",
                &[],
                vec![pump(), room(0.3)],
                pad_notes(),
            ),
            Part {
                name: "Kalimba",
                color: [230, 220, 140],
                trim_db: 0.0,
                instrument: "mallets",
                params: preset("mallets", "Kalimba"),
                effects: vec![dotted_delay(0.25, 0.3), room(0.35)],
                notes: kalimba_notes(),
            },
            synth(
                "Riser",
                [200, 200, 200],
                -14.0,
                "Riser",
                &[],
                vec![room(0.3)],
                vec![
                    note(60, at(5, 0), 58 * STEP - 10, 100),
                    note(60, at(33, 0), 122 * STEP - 10, 100),
                ],
            ),
        ]
    });
    // The 808 ducks under the kick (its compressor listens to the kick track).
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
    master_bus(&mut project, 20.0);
    project
}

/// Filter sweeps, the riser, the pre-drop cuts and the pad's pumping.
fn automation(project: &mut Project) {
    // Bar positions as in the plan (bar n starts at n − 1).
    let b = |x: f64| x - 1.0;
    let pts = |v: &[(f64, f32)]| v.iter().map(|&(x, y)| (b(x), y)).collect::<Vec<_>>();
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
    // 808: low-passed in the pre-switch, open from the switch, closing in the outro.
    automate(
        project,
        "808",
        3,
        autofilter::id::CUTOFF,
        &pts(&[
            (1.0, 150.0),
            (5.0, 150.0),
            (8.625, 2_000.0),
            (9.0, 16_000.0),
            (65.0, 16_000.0),
            (69.0, 150.0),
        ]),
    );
    // Cowbell: closes for the build and opens into drop 2.
    automate(
        project,
        "Cowbell",
        2,
        autofilter::id::CUTOFF,
        &pts(&[
            (1.0, 16_000.0),
            (33.0, 600.0),
            (40.625, 12_000.0),
            (41.0, 16_000.0),
        ]),
    );
    // Cowbell echo off from the first cut until the outro.
    automate(
        project,
        "Cowbell",
        3,
        delay::id::MIX,
        &pts(&[
            (1.0, 0.2),
            (8.6, 0.2),
            (8.625, 0.0),
            (65.0, 0.0),
            (65.01, 0.2),
        ]),
    );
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
    // The pad pumps only in the drops.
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
    fn the_hook_starts_at_once_and_the_beat_drops_at_bar_9() {
        let p = phonk_song();
        let cowbell = notes(&p, "Cowbell");
        assert_eq!(cowbell.iter().map(|n| n.start.0).min(), Some(0));
        let kicks: Vec<i64> = notes(&p, "Kick").iter().map(|n| n.start.0).collect();
        // Before the switch only the pickup and the pre-switch kicks.
        assert!(kicks.iter().all(|&k| k >= 3 * BAR + 14 * STEP));
        assert!(kicks.contains(&(8 * BAR)));
        // The hole: no kick, 808 or clap on steps 3–5 of bar 12 (a fourth hook bar).
        for track in ["Kick", "808", "Drums"] {
            assert!(
                notes(&p, track).iter().all(|n| {
                    let s = n.start.0 - 11 * BAR;
                    !(3 * STEP..6 * STEP).contains(&s)
                }),
                "{track}"
            );
        }
        // The cut before the switch: nothing starts in bar 8 from step 10.
        for t in &p.tracks {
            let Some(Clip::Midi(m)) = t.clips.first() else {
                continue;
            };
            assert!(
                m.notes
                    .iter()
                    .all(|n| !(7 * BAR + 10 * STEP..8 * BAR).contains(&n.start.0)),
                "{}",
                t.name
            );
        }
        // The colour chord: D natural before the switch, D# in the drops.
        let pad = notes(&p, "Pad");
        assert!(pad.iter().any(|n| n.start.0 == 2 * BAR && n.pitch == 62));
        assert!(pad.iter().any(|n| n.start.0 == 10 * BAR && n.pitch == 63));
        // The outro repeats the intro, so the song loops.
        let intro: Vec<(i64, u8)> = cowbell
            .iter()
            .filter(|n| n.start.0 < 4 * BAR)
            .map(|n| (n.start.0, n.pitch))
            .collect();
        let outro: Vec<(i64, u8)> = cowbell
            .iter()
            .filter(|n| n.start.0 >= 68 * BAR)
            .map(|n| (n.start.0 - 68 * BAR, n.pitch))
            .collect();
        assert_eq!(intro, outro);
        assert_eq!(p.markers.len(), SECTIONS.len());
    }
}
