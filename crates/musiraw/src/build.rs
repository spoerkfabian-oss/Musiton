//! Turns a MusiRaw song into a Musiton song: the Raw chord track ("Raw chords"), the sub
//! and the drums, built with the Raw template parts so the sound is the approved one;
//! each section becomes a marker.

use musiton_app::templates::{
    assemble, chord_velocity, drums, key, note, raw_chord_part, raw_sub_part, Part, STEP,
};
use musiton_core::ids::{DeviceId, MarkerId, TrackId};
use musiton_core::Tick;
use musiton_devices::effects::{limiter, reverb};
use musiton_devices::polysynth::id as ps;
use musiton_project::{
    ChannelStrip, DeviceSlot, Marker, Note, OutputRoute, Project, Track, TrackKind,
};

use crate::song::{RawSong, Style};

/// Name of the chord track (MusiRaw plays and records chords on it).
pub const CHORD_TRACK: &str = "Raw chords";

/// Sixteenths of the Raw rhythm in a bar: (step, length), gapless, accented on the beats.
const RAW_RHYTHM: [(i64, i64); 12] = [
    (0, 1),
    (1, 1),
    (2, 2),
    (4, 1),
    (5, 1),
    (6, 2),
    (8, 1),
    (9, 1),
    (10, 2),
    (12, 1),
    (13, 1),
    (14, 2),
];

/// Chord notes of `voicing` from step `at` for `len` steps in style `style`.
pub fn chord_notes(style: Style, voicing: &[u8], at: i64, len: i64) -> Vec<Note> {
    let mut out = Vec::new();
    if style == Style::Raw {
        let end = at + len;
        for bar_start in (at.div_euclid(16) * 16..end).step_by(16) {
            for (s, l) in RAW_RHYTHM {
                let step = bar_start + s;
                if step < at || step >= end {
                    continue;
                }
                // Ends just before the next one, so every sixteenth glides out of the last.
                let length = l.min(end - step) * STEP - STEP / 8;
                let accent = if s % 4 == 0 { 0 } else { 12 };
                out.extend(voicing.iter().map(|&p| {
                    note(
                        p,
                        chord_velocity(p).saturating_sub(accent),
                        step * STEP,
                        length,
                    )
                }));
            }
        }
    } else {
        // Held, ending a little early so the next chord slides out of it.
        let length = len * STEP - STEP / 4;
        out.extend(
            voicing
                .iter()
                .map(|&p| note(p, chord_velocity(p), at * STEP, length)),
        );
    }
    out
}

/// Drum notes of one bar starting at step `at` (cut at step `end`).
fn drum_bar(style: Style, at: i64, end: i64) -> Vec<Note> {
    let (kick, snare, hats): (&[i64], &[i64], &[i64]) = if style == Style::Slowed {
        (&[0, 6], &[8], &[4, 12])
    } else {
        (&[0, 10], &[8], &[2, 6, 10, 14])
    };
    let mut out = Vec::new();
    for (steps, pitch, vel) in [
        (kick, key::KICK, 120),
        (snare, key::SNARE, 110),
        (hats, key::HAT, 70),
    ] {
        for &s in steps {
            if at + s < end {
                out.push(note(pitch, vel, (at + s) * STEP, STEP - 10));
            }
        }
    }
    out
}

/// The Musiton song for `song`.
pub fn project(song: &RawSong) -> Project {
    let c = song.controls;
    let glide = song.style.glide() * 2.0_f32.powf(4.0 * c.glide - 2.0);
    let (mut keys, mut sub, mut beat) = (Vec::new(), Vec::new(), Vec::new());
    let mut markers = Vec::new();
    for (n, (i, start)) in song.timeline().into_iter().enumerate() {
        let section = &song.sections[i];
        let start = i64::from(start) * 4;
        markers.push(Marker {
            id: MarkerId(n as u64 + 1),
            tick: Tick(start * STEP),
            name: section.name.clone(),
        });
        let mut at = start;
        for slot in &section.chords {
            let len = i64::from(slot.beats) * 4;
            let voicing = slot.chord.voicing();
            keys.extend(chord_notes(song.style, &voicing, at, len));
            if let Some(&root) = voicing.first() {
                sub.push(note(root - 12, 100, at * STEP, len * STEP - STEP / 4));
            }
            at += len;
        }
        if section.drums && song.style != Style::Ambient {
            for bar in (start..at).step_by(16) {
                beat.extend(drum_bar(song.style, bar, at));
            }
        }
    }
    let bars = (i64::from(song.beats()) * 4 + 15) / 16;
    let sounds = song.sounds.clone();
    let ambient = song.style == Style::Ambient;
    let mut project = assemble(
        Some("raw"),
        f64::from(song.bpm.clamp(40.0, 240.0)),
        bars.max(1),
        1,
        || {
            let mut chords = raw_chord_part(keys.clone(), glide);
            if sounds.chords != "Raw stab" {
                // Another Raw sound, still in just intonation like the Raw stab.
                chords.params =
                    musiton_app::templates::preset(musiton_devices::POLYSYNTH, &sounds.chords);
                chords.params.extend([
                    (ps::JUST, 1.0),
                    (ps::JUST_KEYS, 2.0),
                    (ps::TUNING, 1.0),
                    (ps::GLIDE, glide),
                    (ps::GLIDE_MODE, 1.0),
                ]);
            }
            chords.name = CHORD_TRACK;
            chords.params.extend([
                (
                    ps::CUTOFF,
                    2_000.0 * 9.0_f32.powf(c.brightness.clamp(0.0, 1.0)),
                ),
                (ps::OSC2_LEVEL, c.body.clamp(0.0, 1.0)),
            ]);
            let base_room = if ambient { 0.45 } else { 0.25 };
            if let Some(room) = chords.effects.last_mut() {
                *room = (
                    "reverb",
                    vec![
                        (reverb::id::MIX, (base_room * c.room * 2.4).clamp(0.0, 0.8)),
                        (reverb::id::DECAY, if ambient { 3.0 } else { 1.5 }),
                    ],
                );
            }
            let mut low = raw_sub_part(sub.clone(), glide);
            if sounds.sub != "Sine sub" {
                low.params =
                    musiton_app::templates::preset(musiton_devices::POLYSYNTH, &sounds.sub);
                low.params.push((ps::GLIDE, glide));
            }
            low.trim_db = -20.0 + 24.0 * c.sub.clamp(0.0, 1.0);
            let mut parts: Vec<Part> = vec![chords, low];
            if sounds.drums != "None" && !beat.is_empty() {
                parts.push(drums("Drums", &sounds.drums, beat.clone(), 8.0));
            }
            parts
        },
    );
    project.loop_enabled = false;
    project.markers = markers;
    if song.loud {
        loud_master(&mut project);
    }
    // Scale 0 is major, 1 minor.
    musiton_app::templates::in_key(project, song.key % 12, u8::from(song.minor))
}

/// Gain into the limiter of the "Loud" switch, in dB.
const LOUD_DRIVE_DB: f32 = 6.0;

/// Routes every track into a "Master bus" with a limiter: louder, peaks at −0.3 dBFS. Only
/// a limiter, so the Raw sound keeps its mono centre and its tone.
fn loud_master(project: &mut Project) {
    let id = TrackId(project.alloc_id());
    let mut lim = DeviceSlot::builtin(DeviceId(project.alloc_id()), "limiter");
    lim.set_param(limiter::id::INPUT, Some(LOUD_DRIVE_DB));
    lim.set_param(limiter::id::CEILING, Some(-0.3));
    lim.set_param(limiter::id::RELEASE, Some(0.05));
    for t in &mut project.tracks {
        t.output = OutputRoute::Bus(id);
    }
    project.tracks.push(Track {
        id,
        name: "Master bus".to_owned(),
        color: [120, 120, 120],
        kind: TrackKind::Bus,
        devices: vec![lim],
        // Makes up the −3 dB centre pan law of this strip and the master strip, so the
        // limiter's ceiling is the song's peak.
        strip: ChannelStrip {
            gain_db: 6.0,
            ..ChannelStrip::default()
        },
        ..Track::default()
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_app::templates::BAR;
    use musiton_project::Clip;

    fn notes(p: &Project, track: &str) -> Vec<Note> {
        p.tracks
            .iter()
            .find(|t| t.name == track)
            .and_then(|t| match t.clips.first() {
                Some(Clip::Midi(m)) => Some(m.notes.clone()),
                _ => None,
            })
            .unwrap_or_default()
    }

    fn render(song: &RawSong) -> (f32, f32) {
        let mix = musiton_app::export::render_project(
            &project(song),
            &musiton_app::assets::AssetStore::default(),
            &musiton_app::engine_graph::PluginNodes::default(),
            0,
            48_000 * 6,
            &|_| {},
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap();
        let all: Vec<f32> = mix.iter().flatten().copied().collect();
        let peak = all.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
        let rms = (all.iter().map(|s| s * s).sum::<f32>() / all.len() as f32).sqrt();
        (20.0 * peak.log10(), 20.0 * rms.log10())
    }

    #[test]
    fn loud_raises_the_level_and_keeps_the_peak_under_the_ceiling() {
        let quiet = render(&RawSong::default());
        let loud = render(&RawSong {
            loud: true,
            ..RawSong::default()
        });
        assert!(loud.0 <= -0.2, "peak {:.2} dB", loud.0);
        assert!(
            loud.1 > quiet.1 + 3.0,
            "rms {:.1} → {:.1} dB",
            quiet.1,
            loud.1
        );
    }

    #[test]
    fn the_default_song_becomes_raw_chords_sub_drums_and_markers() {
        let song = RawSong::default();
        let p = project(&song);
        assert_eq!(p.genre.as_deref(), Some("raw"));
        assert_eq!(p.markers.len(), 5);
        assert_eq!(p.markers[1].tick, Tick(4 * BAR));
        let chords = notes(&p, CHORD_TRACK);
        // 20 bars × 12 sixteenths × 7 voices.
        assert_eq!(chords.len(), 20 * 12 * 7);
        assert_eq!(notes(&p, "Sub").len(), 20, "one per chord");
        // The intro has no drums: the first kick is in bar 5.
        let first_kick = notes(&p, "Drums").iter().map(|n| n.start.0).min();
        assert_eq!(first_kick, Some(4 * BAR));
        // The first chord is the measured B shape.
        let mut first: Vec<u8> = chords
            .iter()
            .filter(|n| n.start.0 == 0)
            .map(|n| n.pitch)
            .collect();
        first.sort_unstable();
        assert_eq!(first, musiton_app::templates::RAW_B);
    }

    #[test]
    fn held_styles_slide_and_ambient_has_no_drums() {
        let mut song = RawSong {
            style: Style::Ambient,
            ..RawSong::default()
        };
        let p = project(&song);
        assert!(notes(&p, "Drums").is_empty());
        assert_eq!(notes(&p, CHORD_TRACK).len(), 20 * 7);
        song.style = Style::Slowed;
        song.sounds.chords = "Raw reese".into();
        let p = project(&song);
        let kicks: Vec<i64> = notes(&p, "Drums")
            .iter()
            .filter(|n| n.pitch == key::KICK && n.start.0 < 5 * BAR)
            .map(|n| n.start.0)
            .collect();
        assert_eq!(kicks, vec![4 * BAR, 4 * BAR + 6 * STEP]);
    }
}
