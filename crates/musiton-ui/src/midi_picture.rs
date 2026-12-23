//! Live pictures of the MIDI effects (see [`crate::device_picture`]): the arpeggio as a step
//! grid, the chord on a keyboard, the scale's keys, the velocity curve, the random ranges
//! and the note length against one beat. Parameters are found by name, so the pictures
//! follow the effects' own parameter lists.

use musiton_core::params::{ParamInfo, ParamKind};
use musiton_core::scale::{Scale, SCALES};

use crate::device_picture::{Ink, Look, Picture};

/// The parameter called `name` (case ignored; else the first whose name starts with it).
fn param<'a>(look: &Look<'a>, name: &str) -> Option<&'a ParamInfo> {
    let name = name.to_lowercase();
    look.params
        .iter()
        .find(|p| p.name.to_lowercase() == name)
        .or_else(|| {
            look.params
                .iter()
                .find(|p| p.name.to_lowercase().starts_with(&name))
        })
}

/// Current value of the parameter called `name`.
fn get(look: &Look, name: &str) -> Option<f32> {
    param(look, name).map(|p| (look.value)(p))
}

/// Current value of a percentage parameter as a fraction (stored as 0..100 % or 0..1).
fn fraction(look: &Look, name: &str, default: f32) -> f32 {
    param(look, name).map_or(default, |p| {
        let v = (look.value)(p);
        if p.max > 2.5 {
            v / 100.0
        } else {
            v
        }
    })
}

/// Index and label of the chosen option of a choice parameter.
fn choice(look: &Look, name: &str) -> Option<(usize, &'static str)> {
    let p = param(look, name)?;
    let ParamKind::Choice(opts) = p.kind else {
        return None;
    };
    let i = (look.value)(p).round().max(0.0) as usize;
    opts.get(i).map(|o| (i, *o))
}

/// Length in beats of a note value such as "1/16", "1/8T", "1/8 triplet", "1/4D",
/// "1/4 dotted", "1 bar", "4 bars".
pub(crate) fn note_beats(label: &str) -> Option<f32> {
    let label = label.trim();
    let mut words = label.split_whitespace();
    let first = words.next()?;
    let rest = words.next().unwrap_or("");
    if rest.starts_with("bar") {
        return Some(4.0 * first.parse::<f32>().ok()?);
    }
    let (frac, mark) = match first.strip_suffix(['T', 't']) {
        Some(f) => (f, "triplet"),
        None => match first.strip_suffix(['D', 'd', '.']) {
            Some(f) => (f, "dotted"),
            None => (first, rest),
        },
    };
    let (num, den) = frac.split_once('/')?;
    let base = 4.0 * num.parse::<f32>().ok()? / den.parse::<f32>().ok()?.max(1.0);
    Some(match mark {
        "triplet" => base * 2.0 / 3.0,
        "dotted" => base * 1.5,
        _ => base,
    })
}

/// The pictures of MIDI effect `look.type_id`, `None` when it is not a MIDI effect.
pub fn pictures(look: &Look) -> Option<Vec<Picture>> {
    Some(vec![match look.type_id {
        "arp" => arp(look),
        "chord" => chord(look),
        "scale" => scale(look),
        "velocity" => velocity(look),
        "random" => random(look),
        "notelength" => note_length(look),
        _ => return None,
    }])
}

/// The chord the arpeggiator is shown playing (C-E-G).
const ARP_CHORD: [i32; 3] = [0, 4, 7];

/// The order of steps (offsets above C) for arpeggiator mode `mode` over `notes`
/// (ascending); each step is one note, or every note for "Chord".
fn arp_order(mode: &str, notes: &[i32]) -> Vec<Vec<i32>> {
    let up: Vec<Vec<i32>> = notes.iter().map(|n| vec![*n]).collect();
    let down: Vec<Vec<i32>> = up.iter().rev().cloned().collect();
    let inner = |v: &[Vec<i32>]| v.get(1..v.len().saturating_sub(1)).unwrap_or(&[]).to_vec();
    let mode = mode.to_lowercase();
    match mode.as_str() {
        "down" => down,
        "up-down" | "updown" | "up/down" => [up.clone(), inner(&down)].concat(),
        "down-up" | "downup" | "down/up" => [down.clone(), inner(&up)].concat(),
        "chord" => vec![notes.to_vec()],
        "random" => {
            // A fixed shuffle (the effect's own order changes with every step).
            let mut v = up;
            let n = v.len();
            for i in (1..n).rev() {
                let j = (i as u32).wrapping_mul(2_654_435_761) as usize % (i + 1);
                v.swap(i, j);
            }
            v
        }
        _ => up,
    }
}

/// Step grid of C-E-G arpeggiated: each step a bar at its pitch, as long as the gate, odd
/// steps late by the swing; a dot on the step playing now.
fn arp(look: &Look) -> Picture {
    let octaves = get(look, "Octaves").unwrap_or(1.0).round().clamp(1.0, 4.0) as i32;
    let notes: Vec<i32> = (0..octaves)
        .flat_map(|o| ARP_CHORD.iter().map(move |n| n + 12 * o))
        .collect();
    let mode = choice(look, "Mode").map_or("Up", |(_, m)| m);
    let order = arp_order(mode, &notes);
    let step = choice(look, "Rate")
        .and_then(|(_, r)| note_beats(r))
        .unwrap_or(0.25)
        .max(1e-3);
    let gate = fraction(look, "Gate", 0.5).clamp(0.0, 2.0);
    let swing = fraction(look, "Swing", 0.0).clamp(0.0, 1.0);
    // At least 8 steps and whole cycles, at most 32 steps.
    let cycle = order.len().max(1);
    let steps = (cycle * 8usize.div_ceil(cycle)).clamp(1, 32);
    let top = (12 * octaves) as f32;
    let y = |n: i32| 0.08 + 0.84 * n as f32 / top;
    let start = |k: usize| {
        let late = if k % 2 == 1 { swing * 2.0 / 3.0 } else { 0.0 };
        (k as f32 + late) / steps as f32
    };
    let mut p = Picture::new("Arpeggio");
    // Beat lines.
    let beats = steps as f32 * step;
    let mut b = 1.0;
    while b < beats && b < 64.0 {
        let x = b / beats;
        p = p.line(Ink::Guide, vec![[x, 0.0], [x, 0.04]]);
        b += 1.0;
    }
    for k in 0..steps {
        let x0 = start(k);
        let x1 = (x0 + gate / steps as f32).min(1.0);
        for n in order.get(k % cycle).into_iter().flatten() {
            p = p.line(Ink::Main, vec![[x0, y(*n)], [x1.max(x0), y(*n)]]);
        }
    }
    if let Some(t) = look.time {
        let pos = t as f32 * look.bpm.max(1.0) / 60.0 / step;
        let k = (pos.max(0.0) as usize) % steps;
        let n = order
            .get(k % cycle)
            .and_then(|s| s.first())
            .copied()
            .unwrap_or(0);
        p.dot = Some([start(k), y(n)]);
    }
    p
}

/// Keys drawn on the keyboard pictures: three octaves from C3.
const KEYS_FROM: i32 = 48;
/// Number of keys drawn.
const KEYS: i32 = 36;

/// A keyboard: every key a short tick (black keys shorter), the `played` key as a thin
/// line and the `sounding` keys as tall bars.
fn keyboard(title: &'static str, played: Option<i32>, sounding: &[i32]) -> Picture {
    let x = |k: i32| (k - KEYS_FROM) as f32 / (KEYS - 1) as f32;
    let mut p = Picture::new(title);
    for k in KEYS_FROM..KEYS_FROM + KEYS {
        let black = matches!(k % 12, 1 | 3 | 6 | 8 | 10);
        p = p.line(
            Ink::Guide,
            vec![[x(k), 0.0], [x(k), if black { 0.08 } else { 0.14 }]],
        );
    }
    if let Some(k) = played.filter(|k| (KEYS_FROM..KEYS_FROM + KEYS).contains(k)) {
        p = p.line(Ink::Alt, vec![[x(k), 0.0], [x(k), 1.0]]);
    }
    for &k in sounding {
        if (KEYS_FROM..KEYS_FROM + KEYS).contains(&k) {
            p = p.line(Ink::Main, vec![[x(k), 0.0], [x(k), 0.85]]);
        }
    }
    p
}

/// The scale chosen by the "Key" and "Scale" parameters (C major without them).
fn chosen_scale(look: &Look) -> Scale {
    if let Some(song) = look
        .key
        .filter(|_| get(look, "Follow song key").is_some_and(|v| v > 0.5))
    {
        return song;
    }
    let root = get(look, "Key").unwrap_or(0.0).round().clamp(0.0, 11.0) as u8;
    let kind = choice(look, "Scale")
        .and_then(|(i, _)| SCALES.get(i))
        .copied()
        .unwrap_or(SCALES[0]);
    Scale { root, kind }
}

/// The notes a played C4 (or the key's root) turns into.
fn chord(look: &Look) -> Picture {
    let scale_mode = choice(look, "Mode").is_some_and(|(i, m)| i == 1 || m.contains("Scale"));
    if !scale_mode {
        let mut keys = vec![60];
        for n in 1..=6 {
            let shift = param(look, &format!("Shift {n}")).map_or(0.0, |p| (look.value)(p));
            if shift.round() != 0.0 {
                keys.push(60 + shift.round() as i32);
            }
        }
        return keyboard("Chord", Some(60), &keys);
    }
    let sc = chosen_scale(look);
    let played = 60 + i32::from(sc.root);
    let kind = choice(look, "Chord type").map_or("Triad", |(_, k)| k);
    let mut keys: Vec<i32> = match kind {
        "Sus2" => vec![0, 2, 7],
        "Sus4" => vec![0, 5, 7],
        "Power" => vec![0, 7],
        "Octaves" => vec![0, 12],
        _ => {
            let size = match kind {
                "7th" => 4,
                "9th" => 5,
                _ => 3,
            };
            let mut out = [0u8; 6];
            let n = sc.chord_into(played as u8, size, &mut out);
            out.iter().take(n).map(|k| i32::from(*k) - played).collect()
        }
    };
    let inversion = get(look, "Inversion").unwrap_or(0.0).round().max(0.0) as usize;
    for i in 0..inversion.min(keys.len().saturating_sub(1)) {
        if let Some(k) = keys.get_mut(i) {
            *k += 12;
        }
    }
    let keys: Vec<i32> = keys.into_iter().map(|k| played + k).collect();
    keyboard("Chord", Some(played), &keys)
}

/// The twelve keys: those in the scale as bars (the root tallest), the others as ticks.
fn scale(look: &Look) -> Picture {
    let sc = chosen_scale(look);
    let transpose = get(look, "Transpose").unwrap_or(0.0).round() as i32;
    let mut p = Picture::new("Scale");
    for pc in 0..12u8 {
        let x = (f32::from(pc) + 0.5) / 12.0;
        let (ink, h) = if sc.is_root(pc) {
            (Ink::Main, 0.9)
        } else if sc.contains(pc) {
            (Ink::Main, 0.6)
        } else {
            (Ink::Guide, 0.12)
        };
        p = p.line(ink, vec![[x, 0.0], [x, h]]);
    }
    if transpose != 0 {
        let x =
            (f32::from(sc.root) + transpose.rem_euclid(12) as f32 + 0.5).rem_euclid(12.0) / 12.0;
        p = p.line(Ink::Alt, vec![[x, 0.0], [x, 1.0]]);
    }
    p
}

/// Played velocity (x) → velocity sent on (y), with the straight line as a guide.
fn velocity(look: &Look) -> Picture {
    let curve = fraction(look, "Curve", 0.0).clamp(-1.0, 1.0);
    let lo = get(look, "Out min").unwrap_or(1.0).clamp(0.0, 127.0) / 127.0;
    let hi = get(look, "Out max").unwrap_or(127.0).clamp(0.0, 127.0) / 127.0;
    let fixed = look
        .params
        .iter()
        .find(|p| p.kind == ParamKind::Toggle && p.name.to_lowercase().starts_with("fixed"))
        .is_some_and(|p| (look.value)(p) > 0.5);
    let fixed_value = get(look, "Fixed value").unwrap_or(100.0).clamp(0.0, 127.0) / 127.0;
    // Positive curve: soft notes come out louder; negative: quieter.
    let exponent = 2.0_f32.powf(-2.0 * curve);
    let p = Picture::new("Velocity").line(Ink::Guide, vec![[0.0, 0.0], [1.0, 1.0]]);
    if fixed {
        return p.line(Ink::Main, vec![[0.0, fixed_value], [1.0, fixed_value]]);
    }
    p.curve(Ink::Main, 96, move |x| lo + (hi - lo) * x.powf(exponent))
}

/// How far the notes may move: chance, pitch, velocity and timing as bars (pitch and
/// velocity both ways from the centre line).
fn random(look: &Look) -> Picture {
    let chance = fraction(look, "Chance", 1.0).clamp(0.0, 1.0);
    let range = |name: &str, default_max: f32| {
        param(look, name).map_or(0.0, |p| {
            let max = if p.max > 0.0 { p.max } else { default_max };
            ((look.value)(p) / max).clamp(0.0, 1.0)
        })
    };
    let pitch = range("Pitch range", 24.0);
    let vel = range("Velocity range", 64.0);
    let delay = range("Timing", 50.0);
    let both = |y: f32, r: f32| vec![[0.5 - 0.5 * r, y], [0.5 + 0.5 * r, y]];
    Picture::new("Randomness")
        .line(Ink::Guide, vec![[0.5, 0.0], [0.5, 1.0]])
        .line(Ink::Main, vec![[0.0, 0.85], [chance, 0.85]])
        .line(Ink::Main, both(0.6, pitch))
        .line(Ink::Alt, both(0.35, vel))
        .line(Ink::Main, vec![[0.5, 0.1], [0.5 + 0.5 * delay, 0.1]])
}

/// The note as it leaves the effect (bar) against one beat (guide); "Stretch" against a
/// note played one beat long.
fn note_length(look: &Look) -> Picture {
    let mode = choice(look, "Mode").map_or("Synced", |(_, m)| m);
    let beat_secs = 60.0 / look.bpm.max(1.0);
    let beats = if mode.starts_with("Time") {
        get(look, "Time").unwrap_or(250.0) / 1000.0 / beat_secs
    } else if mode.starts_with("Stretch") {
        fraction(look, "Stretch", 2.0)
    } else {
        ["Length", "Synced", "Note"]
            .iter()
            .find_map(|n| choice(look, n).and_then(|(_, l)| note_beats(l)))
            .unwrap_or(0.25)
    }
    .max(0.0);
    // Two beats wide, or wider for long notes.
    let span = (beats * 1.1).max(2.0);
    let x = |b: f32| (b / span).clamp(0.0, 1.0);
    Picture::new("Note length")
        .line(Ink::Guide, vec![[0.0, 0.3], [x(1.0), 0.3]])
        .line(Ink::Guide, vec![[x(1.0), 0.2], [x(1.0), 0.4]])
        .line(Ink::Main, vec![[0.0, 0.65], [x(beats), 0.65]])
}

#[cfg(test)]
mod tests {
    use super::*;

    const ARP: [ParamInfo; 5] = [
        ParamInfo::choice(
            0,
            "Mode",
            &[
                "Up",
                "Down",
                "Up-down",
                "Down-up",
                "Random",
                "As played",
                "Chord",
            ],
            0,
        ),
        ParamInfo::choice(
            1,
            "Rate",
            &[
                "1/4", "1/4T", "1/8", "1/8T", "1/16", "1/16T", "1/32", "1/32T",
            ],
            4,
        ),
        ParamInfo::new(2, "Octaves", 1.0, 4.0, 1.0).int(),
        ParamInfo::new(3, "Gate", 5.0, 200.0, 50.0).unit("%"),
        ParamInfo::new(4, "Swing", 0.0, 100.0, 0.0).unit("%"),
    ];

    const CHORD: [ParamInfo; 7] = [
        ParamInfo::choice(0, "Mode", &["Intervals", "Scale chord"], 0),
        ParamInfo::new(1, "Shift 1", -24.0, 24.0, 4.0),
        ParamInfo::new(2, "Shift 2", -24.0, 24.0, 7.0),
        ParamInfo::choice(3, "Key", &["C", "C#", "D"], 0),
        ParamInfo::choice(4, "Scale", &["Major", "Minor"], 0),
        ParamInfo::choice(
            5,
            "Chord type",
            &["Triad", "7th", "9th", "Sus2", "Sus4", "Power", "Octaves"],
            0,
        ),
        ParamInfo::new(6, "Inversion", 0.0, 3.0, 0.0).int(),
    ];

    const OTHERS: [ParamInfo; 13] = [
        ParamInfo::new(0, "Transpose", -12.0, 12.0, 0.0),
        ParamInfo::new(1, "Curve", -100.0, 100.0, 0.0),
        ParamInfo::new(2, "Out min", 1.0, 127.0, 1.0),
        ParamInfo::new(3, "Out max", 1.0, 127.0, 127.0),
        ParamInfo::toggle(4, "Fixed", false),
        ParamInfo::new(5, "Fixed value", 1.0, 127.0, 100.0),
        ParamInfo::new(6, "Chance", 0.0, 100.0, 50.0),
        ParamInfo::new(7, "Pitch range", 0.0, 24.0, 0.0),
        ParamInfo::new(8, "Velocity range", 0.0, 64.0, 0.0),
        ParamInfo::new(9, "Timing delay", 0.0, 50.0, 0.0),
        ParamInfo::choice(10, "Mode", &["Synced", "Time", "Stretch"], 0),
        ParamInfo::new(11, "Time", 10.0, 5000.0, 250.0),
        ParamInfo::new(12, "Stretch", 100.0, 800.0, 200.0),
    ];

    fn look<'a>(
        type_id: &'a str,
        params: &'a [ParamInfo],
        value: &'a dyn Fn(&ParamInfo) -> f32,
    ) -> Look<'a> {
        Look {
            type_id,
            params,
            value,
            bpm: 120.0,
            time: Some(1.3),
            beat: Some(2.6),
            bar: 4.0,
            key: None,
        }
    }

    #[test]
    fn note_values_are_read_in_beats() {
        assert_eq!(note_beats("1/16"), Some(0.25));
        assert_eq!(note_beats("1/8T"), Some(1.0 / 3.0));
        assert_eq!(note_beats("1/4 dotted"), Some(1.5));
        assert_eq!(note_beats("4 bars"), Some(16.0));
        assert_eq!(note_beats("1 bar"), Some(4.0));
        assert_eq!(note_beats("Off"), None);
    }

    #[test]
    fn arp_modes_order_the_steps() {
        let n = [0, 4, 7];
        let flat = |m: &str| arp_order(m, &n).concat();
        assert_eq!(flat("Up"), [0, 4, 7]);
        assert_eq!(flat("Down"), [7, 4, 0]);
        assert_eq!(flat("Up-down"), [0, 4, 7, 4]);
        assert_eq!(flat("Down-up"), [7, 4, 0, 4]);
        assert_eq!(arp_order("Chord", &n), [vec![0, 4, 7]]);
        let mut r = flat("Random");
        r.sort_unstable();
        assert_eq!(r, [0, 4, 7]);
    }

    #[test]
    fn arp_steps_follow_octaves_gate_and_swing() {
        let value = |p: &ParamInfo| match p.name {
            "Octaves" => 2.0,
            "Swing" => 50.0,
            "Gate" => 100.0,
            _ => p.default,
        };
        let pics = pictures(&look("arp", &ARP, &value)).unwrap();
        let notes: Vec<&crate::device_picture::Line> = pics[0]
            .lines
            .iter()
            .filter(|l| l.ink == Ink::Main)
            .collect();
        // Six notes (two octaves of C-E-G) give 12 steps (whole cycles, at least 8).
        assert_eq!(notes.len(), 12);
        let step = 1.0 / 12.0;
        // Full gate: as long as a step; the second step starts a third of a step late.
        assert!((notes[0].points[1][0] - step).abs() < 1e-5);
        assert!((notes[1].points[0][0] - step * (1.0 + 1.0 / 3.0)).abs() < 1e-5);
        assert!(
            notes[5].points[0][1] > notes[2].points[0][1],
            "the upper octave is higher"
        );
        assert!(pics[0].dot.is_some());
    }

    #[test]
    fn chord_and_scale_show_the_right_keys() {
        let value = |p: &ParamInfo| p.default;
        let pics = pictures(&look("chord", &CHORD, &value)).unwrap();
        let main = pics[0].lines.iter().filter(|l| l.ink == Ink::Main).count();
        assert_eq!(main, 3, "C plus two shifts");
        let scale_mode = |p: &ParamInfo| match p.name {
            "Mode" => 1.0,
            "Chord type" => 1.0,
            _ => p.default,
        };
        let pics = pictures(&look("chord", &CHORD, &scale_mode)).unwrap();
        let main = pics[0].lines.iter().filter(|l| l.ink == Ink::Main).count();
        assert_eq!(main, 4, "a 7th chord has four notes");
        let pics = pictures(&look("scale", &CHORD, &value)).unwrap();
        let in_scale = pics[0].lines.iter().filter(|l| l.ink == Ink::Main).count();
        assert_eq!(in_scale, 7, "C major has seven keys");
    }

    #[test]
    fn every_point_is_inside_the_picture() {
        let all = [ARP.as_slice(), &CHORD, &OTHERS].concat();
        type Pick = fn(&ParamInfo) -> f32;
        let picks: [Pick; 3] = [|p| p.min, |p| p.max, |p| p.default];
        for id in ["arp", "chord", "scale", "velocity", "random", "notelength"] {
            for (k, pick) in picks.iter().enumerate() {
                for params in [&all[..], &[]] {
                    let pics = pictures(&look(id, params, pick)).unwrap();
                    assert_eq!(pics.len(), 1);
                    for p in pics[0]
                        .lines
                        .iter()
                        .flat_map(|l| &l.points)
                        .chain(&pics[0].dot)
                    {
                        assert!(
                            (0.0..=1.0).contains(&p[0]) && (0.0..=1.0).contains(&p[1]),
                            "{id} ({k}): {p:?}"
                        );
                    }
                }
            }
        }
        assert!(pictures(&look("reverb", &all, &|p| p.default)).is_none());
    }
}
