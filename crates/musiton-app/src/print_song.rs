//! `musiton --print-song <template | demo | file.musiton>`: prints a song as readable text
//! (tempo, tracks, devices, notes by bar.beat.sixteenth with note and chord names), so
//! songs can be reviewed without opening the window. Consecutive onsets with the same
//! keys are joined into one line ("×N"); length and velocity are those of the first.

use std::fmt::Write as _;
use std::path::Path;

use musiton_core::{Tick, PPQ};
use musiton_project::{Clip, DeviceKind, Project, Track};

/// Command-line switch.
pub const ARG: &str = "--print-song";

const NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

/// Chord shapes recognised: (intervals above the root, suffix).
const SHAPES: [(&[u8], &str); 28] = [
    (&[0, 4, 7], ""),
    (&[0, 3, 7], "m"),
    (&[0, 3, 6], "dim"),
    (&[0, 4, 8], "aug"),
    (&[0, 2, 7], "sus2"),
    (&[0, 5, 7], "sus4"),
    (&[0, 4, 7, 10], "7"),
    (&[0, 4, 7, 11], "maj7"),
    (&[0, 3, 7, 10], "m7"),
    (&[0, 3, 6, 10], "m7b5"),
    (&[0, 3, 6, 9], "dim7"),
    (&[0, 2, 4, 7], "add9"),
    (&[0, 2, 4, 7, 10], "9"),
    (&[0, 2, 4, 7, 11], "maj9"),
    (&[0, 2, 3, 7, 10], "m9"),
    (&[0, 4, 7, 9], "6"),
    (&[0, 3, 7, 9], "m6"),
    (&[0, 5, 7, 10], "7sus4"),
    (&[0, 2, 5, 7, 10], "9sus4"),
    (&[0, 2, 4, 7, 9], "6/9"),
    (&[0, 2, 3, 5, 7, 10], "m11"),
    (&[0, 2, 4, 7, 9, 10], "13"),
    (&[0, 4, 6, 7, 11], "maj7#11"),
    (&[0, 2, 4, 6, 7, 11], "maj9#11"),
    (&[0, 2, 3, 7], "m(add9)"),
    (&[0, 3, 7, 11], "m(maj7)"),
    (&[0, 1, 4, 7, 10], "7b9"),
    (&[0, 2, 7, 10], "7sus2"),
];

/// "C4"-style name of a MIDI key.
pub fn note_name(key: u8) -> String {
    format!(
        "{}{}",
        NAMES[usize::from(key % 12)],
        i32::from(key / 12) - 1
    )
}

/// The chord name of `keys` (e.g. "Am7", "C/E"), or `None` when no shape fits.
pub fn chord_name(keys: &[u8]) -> Option<String> {
    let mut classes: Vec<u8> = keys.iter().map(|k| k % 12).collect();
    classes.sort_unstable();
    classes.dedup();
    if classes.len() < 3 {
        return None;
    }
    let bass = keys.iter().min()? % 12;
    // The bass note as root first (A C E G is Am7, not C6/A).
    let roots = std::iter::once(bass).chain(classes.iter().copied().filter(|c| *c != bass));
    for root in roots {
        let mut rel: Vec<u8> = classes.iter().map(|c| (c + 12 - root) % 12).collect();
        rel.sort_unstable();
        if let Some((_, suffix)) = SHAPES.iter().find(|(s, _)| *s == rel.as_slice()) {
            let mut name = format!("{}{suffix}", NAMES[usize::from(root)]);
            if bass != root {
                let _ = write!(name, "/{}", NAMES[usize::from(bass)]);
            }
            return Some(name);
        }
    }
    None
}

/// A note length as a musical fraction ("1/4", "3/16", "2 bars").
fn length_name(ticks: i64, bar: i64) -> String {
    if ticks > 0 && ticks % bar == 0 {
        let n = ticks / bar;
        return format!("{n} bar{}", if n == 1 { "" } else { "s" });
    }
    let sixteenth = PPQ / 4;
    if ticks > 0 && ticks % sixteenth == 0 {
        let mut n = ticks / sixteenth;
        let mut d = 16;
        while n % 2 == 0 && d > 1 {
            n /= 2;
            d /= 2;
        }
        return format!("{n}/{d}");
    }
    format!("{ticks} ticks")
}

fn devices(t: &Track) -> String {
    t.devices
        .iter()
        .map(|d| match &d.kind {
            DeviceKind::Plugin { name, .. } => format!("{name} (plugin)"),
            _ => {
                let changed = match &d.kind {
                    DeviceKind::Builtin { params, .. } => params.len(),
                    _ => 0,
                };
                format!("{} ({changed} settings changed)", d.type_id())
            }
        })
        .collect::<Vec<_>>()
        .join(" → ")
}

/// The whole song as text.
pub fn describe(p: &Project) -> String {
    let mut out = String::new();
    let sig = p.time_sig;
    let bar = sig.ticks_per_bar();
    let _ = writeln!(
        out,
        "Song: {}/{} time, genre {}",
        sig.num,
        sig.den,
        p.genre.as_deref().unwrap_or("(all)")
    );
    let meter = p.meter();
    for c in meter.changes() {
        let _ = writeln!(
            out,
            "Time signature from bar {}: {}/{}",
            c.bar, c.sig.num, c.sig.den
        );
    }
    for pt in p.tempo.points() {
        let at = meter.bbt(pt.tick);
        let _ = writeln!(
            out,
            "Tempo at {}.{}: {:.1} BPM{}",
            at.bar,
            at.beat,
            pt.bpm,
            if pt.ramp { " (ramp to next)" } else { "" }
        );
    }
    let pos = |t: i64| {
        let b = meter.bbt(Tick(t));
        format!("{}.{}.{}", b.bar, b.beat, b.tick / (PPQ / 4) + 1)
    };
    for t in &p.tracks {
        let _ = writeln!(
            out,
            "\n== Track \"{}\" ({:?}, {:+.1} dB, pan {:+.2}{})",
            t.name,
            t.kind,
            t.strip.gain_db,
            t.strip.pan,
            if t.strip.mute { ", muted" } else { "" }
        );
        if !t.devices.is_empty() {
            let _ = writeln!(out, "Devices: {}", devices(t));
        }
        for c in &t.clips {
            match c {
                Clip::Audio(a) => {
                    let _ = writeln!(
                        out,
                        "Audio clip at {} for {}",
                        pos(a.start.0),
                        length_name(a.length.0, bar)
                    );
                }
                Clip::Midi(m) => {
                    let _ = writeln!(
                        out,
                        "MIDI clip at {} for {} ({} notes)",
                        pos(m.start.0),
                        length_name(m.length.0, bar),
                        m.notes.len()
                    );
                    let mut notes = m.notes.clone();
                    notes.sort_by_key(|n| (n.start.0, n.pitch));
                    // One line per onset; repeats of the same keys are joined.
                    let mut rows: Vec<(i64, Vec<u8>, String, String, usize)> = Vec::new();
                    let mut i = 0;
                    while let Some(first) = notes.get(i) {
                        let group: Vec<_> = notes[i..]
                            .iter()
                            .take_while(|n| n.start == first.start)
                            .collect();
                        i += group.len();
                        let keys: Vec<u8> = group.iter().map(|n| n.pitch).collect();
                        let lengths: Vec<i64> = group.iter().map(|n| n.length.0).collect();
                        let len = if lengths.iter().all(|l| *l == lengths[0]) {
                            length_name(lengths[0], bar)
                        } else {
                            "mixed".to_owned()
                        };
                        let vel: Vec<u8> = group.iter().map(|n| n.velocity).collect();
                        let vel = if vel.iter().all(|v| *v == vel[0]) {
                            vel[0].to_string()
                        } else {
                            format!("{vel:?}")
                        };
                        match rows.last_mut() {
                            Some(last) if last.1 == keys => last.4 += 1,
                            _ => rows.push((m.start.0 + first.start.0, keys, len, vel, 1)),
                        }
                    }
                    for (at, keys, len, vel, times) in rows {
                        let names: Vec<String> = keys.iter().map(|&k| note_name(k)).collect();
                        let _ = writeln!(
                            out,
                            "  {:<9} {:<28} {:<10} vel {}{}{}",
                            pos(at),
                            names.join(" "),
                            len,
                            vel,
                            if times > 1 {
                                format!("  ×{times}")
                            } else {
                                String::new()
                            },
                            chord_name(&keys).map_or(String::new(), |c| format!("   [{c}]")),
                        );
                    }
                }
            }
        }
    }
    out
}

/// Runs the switch: prints the song named by `what` and exits.
pub fn run(what: &str) -> ! {
    let project = if what.eq_ignore_ascii_case("demo") {
        Some(crate::demo::demo_project())
    } else if let Some(t) = crate::templates::TEMPLATES
        .iter()
        .find(|t| t.name.eq_ignore_ascii_case(what))
    {
        Some((t.build)())
    } else {
        musiton_project::load(Path::new(what)).ok()
    };
    match project {
        Some(p) => {
            print!("{}", describe(&p));
            std::process::exit(0)
        }
        None => {
            eprintln!("Not a template, \"demo\" or a readable song file: {what}");
            eprintln!("Templates:");
            for t in crate::templates::TEMPLATES {
                eprintln!("  {}", t.name);
            }
            std::process::exit(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chords_and_lengths_are_named() {
        assert_eq!(chord_name(&[60, 64, 67]).as_deref(), Some("C"));
        assert_eq!(chord_name(&[57, 60, 64, 67]).as_deref(), Some("Am7"));
        assert_eq!(chord_name(&[64, 67, 72]).as_deref(), Some("C/E"));
        assert_eq!(chord_name(&[60, 67]), None);
        assert_eq!(length_name(PPQ, 4 * PPQ), "1/4");
        assert_eq!(length_name(3 * PPQ / 4, 4 * PPQ), "3/16");
        assert_eq!(length_name(8 * PPQ, 4 * PPQ), "2 bars");
        assert_eq!(note_name(60), "C4");
    }

    #[test]
    fn every_template_prints() {
        for t in crate::templates::TEMPLATES {
            let text = describe(&(t.build)());
            assert!(text.contains("== Track"), "{}", t.name);
        }
    }
}
