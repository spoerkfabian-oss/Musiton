//! `musiton --print-song <template | demo | file.musiton>`: prints a song as readable text
//! (tempo, tracks, devices, notes by bar.beat.sixteenth with note and chord names), so
//! songs can be reviewed without opening the window. Consecutive onsets with the same
//! keys are joined into one line ("×N"); length and velocity are those of the first.

use std::fmt::Write as _;
use std::path::Path;

use musiton_core::{Tick, PPQ};
use musiton_project::{Clip, DeviceKind, OutputRoute, Project, Track};

/// Command-line switch.
pub const ARG: &str = "--print-song";

/// The chord name of `keys` (e.g. "Am7", "C/E"), or `None` when no shape fits.
pub fn chord_name(keys: &[u8]) -> Option<String> {
    musiton_project::ChordMark::detect(Tick(0), keys).map(|c| c.name())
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

/// The name of track `id` ("?" when it is gone).
fn track_name(p: &Project, id: musiton_core::ids::TrackId) -> &str {
    p.track(id).map_or("?", |t| t.name.as_str())
}

/// The device chain of `t`, its MIDI effects first ("MIDI arp (…) → polysynth (…) → …").
fn devices(p: &Project, t: &Track) -> String {
    let midi = t.midi_effects.iter().map(|d| {
        let state = if d.bypass { ", bypassed" } else { "" };
        format!(
            "MIDI {} ({} settings changed{state})",
            d.type_id(),
            d.params().len()
        )
    });
    let chain = t.devices.iter().map(|d| {
        let text = match &d.kind {
            DeviceKind::Plugin { name, .. } => format!("{name} (plugin)"),
            DeviceKind::Builtin { params, sfz, .. } => {
                let file = sfz.as_deref().map_or(String::new(), |f| {
                    let f = f.rsplit(['/', '\\']).next().unwrap_or(f);
                    format!(", file {f}")
                });
                format!("{} ({} settings changed{file})", d.type_id(), params.len())
            }
        };
        let text = match d.sidechain {
            Some(s) => format!("{text} [sidechain from \"{}\"]", track_name(p, s)),
            None => text,
        };
        let parent = d.path.and_then(|at| {
            let parent = t.devices.iter().find(|x| x.id == at.device)?;
            parent.paths.iter().find(|x| x.slot == at.slot)
        });
        match parent {
            Some(path) => format!("{text} [in path \"{}\"]", path.name),
            None => text,
        }
    });
    midi.chain(chain).collect::<Vec<_>>().join(" → ")
}

/// Output and sends of `t`, or `None` when it only goes to the master.
fn routing(p: &Project, t: &Track) -> Option<String> {
    let mut parts = Vec::new();
    if let OutputRoute::Bus(b) = t.output {
        parts.push(format!("output to bus \"{}\"", track_name(p, b)));
    }
    for s in &t.strip.sends {
        parts.push(format!(
            "send to \"{}\" {:+.1} dB{}",
            track_name(p, s.target),
            s.level_db,
            if s.pre_fader { " pre-fader" } else { "" }
        ));
    }
    (!parts.is_empty()).then(|| parts.join(", "))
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
    let keys = p.keys.marks().iter().filter_map(|m| {
        let name = m.scale()?.name();
        Some(match meter.bar_index(m.tick) {
            0 => name,
            bar => format!("from bar {}: {name}", bar + 1),
        })
    });
    let keys: Vec<String> = keys.collect();
    if !keys.is_empty() {
        let _ = writeln!(out, "Key: {}", keys.join("; "));
    }
    if !p.chords.is_empty() {
        let lane: Vec<String> = p
            .chords
            .iter()
            .map(|c| {
                let at = meter.bbt(c.tick);
                format!("{} ({}.{})", c.name(), at.bar, at.beat)
            })
            .collect();
        let _ = writeln!(out, "Chord lane: {}", lane.join(", "));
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
            "\n== Track \"{}\" ({:?}, {:+.1} dB, pan {:+.2}{}{})",
            t.name,
            t.kind,
            t.strip.gain_db,
            t.strip.pan,
            if t.strip.mute { ", muted" } else { "" },
            if t.strip.solo { ", soloed" } else { "" }
        );
        if !t.automation.is_empty() {
            let lanes: Vec<String> = crate::ai::automation_lines(t);
            let _ = writeln!(out, "Automation: {}", lanes.join(", "));
        }
        if let Some(r) = routing(p, t) {
            let _ = writeln!(out, "Routing: {r}");
        }
        if !t.devices.is_empty() || !t.midi_effects.is_empty() {
            let _ = writeln!(out, "Devices: {}", devices(p, t));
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
                        let names: Vec<String> =
                            keys.iter().map(|&k| musiton_project::key_name(k)).collect();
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
        assert_eq!(musiton_project::key_name(60), "C4");
    }

    #[test]
    fn midi_effects_are_printed_before_the_instrument() {
        use musiton_core::ids::{DeviceId, TrackId};
        use musiton_project::{DeviceSlot, TrackKind};
        let mut arp = DeviceSlot::builtin(DeviceId(5), "arp");
        arp.set_param(1, Some(2.0));
        let mut chord = DeviceSlot::builtin(DeviceId(6), "chord");
        chord.bypass = true;
        let p = Project {
            tracks: vec![Track {
                id: TrackId(1),
                name: "Lead".into(),
                kind: TrackKind::Instrument,
                devices: vec![DeviceSlot::builtin(DeviceId(2), "polysynth")],
                midi_effects: vec![arp, chord],
                ..Track::default()
            }],
            ..Project::default()
        };
        assert!(describe(&p).contains(
            "Devices: MIDI arp (1 settings changed) → MIDI chord (0 settings changed, \
             bypassed) → polysynth (0 settings changed)"
        ));
    }

    #[test]
    fn routing_and_sidechains_are_printed() {
        use musiton_core::ids::{DeviceId, TrackId};
        use musiton_project::{DeviceSlot, SendRoute, TrackKind};
        let mut p = Project::default();
        let mut comp = DeviceSlot::builtin(DeviceId(10), "compressor");
        comp.sidechain = Some(TrackId(1));
        let mut bass = Track {
            id: TrackId(2),
            name: "Bass".into(),
            output: OutputRoute::Bus(TrackId(3)),
            devices: vec![comp],
            ..Track::default()
        };
        bass.strip.sends.push(SendRoute {
            target: TrackId(3),
            level_db: -12.0,
            pre_fader: true,
        });
        p.tracks = vec![
            Track {
                id: TrackId(1),
                name: "Kick".into(),
                ..Track::default()
            },
            bass,
            Track {
                id: TrackId(3),
                name: "Low".into(),
                kind: TrackKind::Bus,
                ..Track::default()
            },
        ];
        let text = describe(&p);
        assert!(text.contains("Routing: output to bus \"Low\", send to \"Low\" -12.0 dB pre-fader"));
        assert!(text.contains("compressor (0 settings changed) [sidechain from \"Kick\"]"));
    }

    #[test]
    fn every_template_prints() {
        for t in crate::templates::TEMPLATES {
            let text = describe(&(t.build)());
            assert!(text.contains("== Track"), "{}", t.name);
        }
    }
}
