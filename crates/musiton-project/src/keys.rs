//! Moving a song's notes along when its key changes.

use musiton_core::ids::LinkId;
use musiton_core::scale::SongKeys;
use musiton_core::Tick;
use std::collections::HashMap;

use crate::{ChordMark, Clip, Edit, Note, Project, Track, TrackKind};

impl Track {
    /// Whether the track plays drums: its keys are sounds, not pitches.
    pub fn is_drums(&self) -> bool {
        self.has_drum_device() || names_drums(&self.name)
    }

    fn has_drum_device(&self) -> bool {
        self.devices.first().is_some_and(|d| match d.type_id() {
            "drums" | "drumrack" => true,
            "sampler" => d.param(SAMPLER_DRUM_MODE).is_some_and(|v| v >= 0.5),
            _ => d.sfz().is_some_and(is_drum_kit),
        })
    }

    /// Whether the track has a whole drum kit, a drum on each key: a synth on a track called
    /// "Kick" has none, a plugin or sample instrument is taken at the track's word.
    pub fn has_drum_kit(&self) -> bool {
        let first = self.devices.first();
        let unknown = first.is_some_and(|d| d.is_plugin() || d.sfz().is_some());
        self.has_drum_device() || (unknown && names_drums(&self.name))
    }
}

/// Whether a sample instrument (path of an SFZ file, or "file.sf2#bank:program") is a drum
/// kit: bank 128 of a SoundFont, or called one.
fn is_drum_kit(path: &str) -> bool {
    match path.rsplit_once('#') {
        Some((_, preset)) if preset.starts_with("128:") => true,
        _ => names_drums(path.rsplit(['/', '\\']).next().unwrap_or(path)),
    }
}

/// Whether a word of `name` is a drum ("Hi-hat", "Kick 2", "DrumKit", but not "Phantom" or
/// "Chat").
fn names_drums(name: &str) -> bool {
    let lower = name.to_lowercase();
    let mut words = lower.split(|c: char| !c.is_alphabetic());
    words.any(|w| {
        let one = w.strip_suffix('s').unwrap_or(w);
        let starts = ["drum", "kick", "snare", "clap", "perc", "cymbal", "hihat"];
        ["hat", "tom", "openhat", "closedhat"].contains(&one)
            || starts.iter().any(|d| w.starts_with(d))
            || one.ends_with("drum")
    })
}

/// The sampler's "Drum mode" parameter (`sampler::id::DRUM` of the devices crate).
pub const SAMPLER_DRUM_MODE: u64 = 11;

/// General MIDI channel of the drums (0-based).
const GM_DRUMS: u8 = 9;

/// The edits that move notes and chords from the keys the song has to `new` (see
/// [`musiton_core::scale::Scale::transpose`]); drums stay. Empty when nothing changes.
pub fn transpose_edits(p: &Project, new: &SongKeys) -> Vec<Edit> {
    let moved = |tick: Tick, pitch: u8| match (p.keys.at(tick), new.at(tick)) {
        (Some(from), Some(to)) if from != to => from.transpose(pitch, &to),
        _ => pitch,
    };
    let mut clips = Vec::new();
    for t in &p.tracks {
        let pitched = t.kind == TrackKind::Instrument && !t.is_drums();
        for c in &t.clips {
            let Clip::Midi(m) = c else { continue };
            let mut clip = m.clone();
            let notes = clip.notes.iter_mut();
            for n in notes.filter(|n| pitched && n.channel != GM_DRUMS) {
                // Notes behind the end of the clip are only heard in linked copies: they
                // go with the end of what is heard here.
                let at = n.start.0.min(m.length.0 - 1).max(0);
                n.pitch = moved(Tick(m.start.0 + at), n.pitch);
            }
            clips.push((t.id, m, clip));
        }
    }
    // Linked clips stay linked when they still have the same notes, which depends on the
    // keys at their places: the most common notes of a group keep the link.
    let mut groups: HashMap<LinkId, Vec<(Vec<Note>, usize)>> = HashMap::new();
    for (_, _, clip) in &clips {
        let Some(link) = clip.link else { continue };
        let results = groups.entry(link).or_default();
        match results.iter_mut().find(|(notes, _)| *notes == clip.notes) {
            Some((_, count)) => *count += 1,
            None => results.push((clip.notes.clone(), 1)),
        }
    }
    let mut edits = Vec::new();
    for (track, old, mut clip) in clips {
        let results = clip.link.and_then(|l| groups.get(&l));
        let kept = results.and_then(|r| r.iter().rev().max_by_key(|(_, count)| *count));
        if kept.is_some_and(|(notes, _)| *notes != clip.notes) {
            clip.link = None;
        }
        if clip != *old {
            edits.push(Edit::ReplaceClip {
                track,
                clip: Clip::Midi(clip),
            });
        }
    }
    let chords = transpose_chords(p, new);
    if chords != p.chords {
        edits.push(Edit::SetChords(chords));
    }
    edits
}

/// The chord lane moved from the song's keys to `new`. A chord that sounds on over a key
/// change is written again there when it becomes another one.
fn transpose_chords(p: &Project, new: &SongKeys) -> Vec<ChordMark> {
    let at = |c: &ChordMark, tick: Tick| match (p.keys.at(tick), new.at(tick)) {
        (Some(from), Some(to)) if from != to => c.transposed(&from, &to),
        _ => c.clone(),
    };
    let changes = p.keys.marks().iter().chain(new.marks()).map(|m| m.tick);
    let mut chords = Vec::with_capacity(p.chords.len());
    for (i, c) in p.chords.iter().enumerate() {
        let end = p.chords.get(i + 1).map_or(Tick(i64::MAX), |n| n.tick);
        let mut within: Vec<Tick> = changes
            .clone()
            .filter(|t| *t > c.tick && *t < end)
            .collect();
        within.sort_unstable();
        chords.push(at(c, c.tick));
        for tick in within {
            let moved = ChordMark {
                tick,
                ..at(c, tick)
            };
            let same = |l: &ChordMark| {
                (l.root, &l.shape, l.bass) == (moved.root, &moved.shape, moved.bass)
            };
            if !chords.last().is_some_and(same) {
                chords.push(moved);
            }
        }
    }
    chords
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DeviceSlot, MidiClip, Note};
    use musiton_core::ids::{ClipId, DeviceId, TrackId};
    use musiton_core::scale::KeyMark;

    fn key(tick: i64, root: u8, scale: u8) -> KeyMark {
        KeyMark {
            tick: Tick(tick),
            root,
            scale,
        }
    }

    #[test]
    fn notes_and_chords_follow_a_key_change_but_drums_stay() {
        let mut p = Project::default();
        let note = |start, pitch| Note {
            pitch,
            velocity: 100,
            start: Tick(start),
            length: Tick(480),
            channel: 0,
            lyric: Default::default(),
            bend: Default::default(),
            skip: 0,
            shade: Default::default(),
        };
        for (i, device) in ["polysynth", "drumrack"].iter().enumerate() {
            let i = i as u64;
            p.tracks.push(Track {
                id: TrackId(10 + i),
                name: "Beat".into(),
                kind: TrackKind::Instrument,
                devices: vec![DeviceSlot::builtin(DeviceId(20 + i), device)],
                clips: vec![Clip::Midi(MidiClip {
                    id: ClipId(30 + i),
                    start: Tick(3_840),
                    length: Tick(7_680),
                    notes: vec![note(0, 57), note(3_840, 57)],
                    cc: vec![],
                    link: None,
                    accompany: None,
                })],
                ..Track::default()
            });
        }
        p.chords.push(ChordMark {
            tick: Tick(7_680),
            root: 9,
            shape: "m".into(),
            bass: None,
        });
        p.keys = vec![key(0, 9, 1)].into();
        // From the second note on B minor.
        let new = p.keys.with(key(7_680, 11, 1));
        let edits = transpose_edits(&p, &new);
        assert_eq!(edits.len(), 2, "{edits:?}");
        let Edit::ReplaceClip {
            track,
            clip: Clip::Midi(m),
        } = &edits[0]
        else {
            panic!("{edits:?}");
        };
        assert_eq!(*track, TrackId(10));
        assert_eq!([m.notes[0].pitch, m.notes[1].pitch], [57, 59]);
        assert!(matches!(&edits[1], Edit::SetChords(c) if c[0].root == 11));
        // A first key has nothing to move from.
        p.keys = SongKeys::default();
        assert!(transpose_edits(&p, &new).is_empty());
    }

    #[test]
    fn chords_become_what_their_notes_become() {
        let chord = |tick, root, shape: &str| ChordMark {
            tick: Tick(tick),
            root,
            shape: shape.into(),
            bass: None,
        };
        let names = |p: &Project, new: &SongKeys| -> Vec<(i64, String)> {
            let moved = transpose_chords(p, new);
            moved.iter().map(|c| (c.tick.0, c.name())).collect()
        };
        let mut p = Project {
            keys: vec![key(0, 0, 0)].into(),
            chords: vec![chord(0, 0, ""), chord(960, 9, "m"), chord(1_920, 7, "7")],
            ..Project::default()
        };
        // C major to C minor: C E G → C Eb G, A C E → Ab C Eb, G B D F → G Bb D F.
        let c_minor = SongKeys::from(vec![key(0, 0, 1)]);
        let want = [(0, "Cm"), (960, "G#"), (1_920, "Gm7")].map(|(t, n)| (t, n.to_owned()));
        assert_eq!(names(&p, &c_minor), want);
        // One chord sounding on over a key change.
        p.keys = vec![key(0, 9, 1)].into();
        p.chords = vec![chord(0, 9, "m")];
        let later = p.keys.with(key(3_840, 11, 1));
        let want = [(0, "Am"), (3_840, "Bm")].map(|(t, n)| (t, n.to_owned()));
        assert_eq!(names(&p, &later), want);
    }

    #[test]
    fn drums_are_known_by_their_device_or_a_whole_word() {
        let track = |name: &str, device: &str| Track {
            name: name.into(),
            devices: vec![DeviceSlot::builtin(DeviceId(1), device)],
            ..Track::default()
        };
        assert!(track("Beat", "drumrack").has_drum_kit());
        for name in [
            "Hi-hat",
            "Kick 2",
            "Toms",
            "DrumKit",
            "Steeldrum",
            "HiHats",
            "808 Claps",
        ] {
            assert!(track(name, "polysynth").is_drums(), "{name}");
            assert!(!track(name, "polysynth").has_drum_kit(), "{name}");
        }
        for name in [
            "Phantom Bass",
            "Bottom",
            "Custom",
            "Atom",
            "Chat",
            "What",
            "",
        ] {
            assert!(!track(name, "polysynth").is_drums(), "{name}");
        }
        let kit = |path: &str| {
            let mut t = track("Beat", "sfz");
            if let crate::DeviceKind::Builtin { sfz, .. } = &mut t.devices[0].kind {
                *sfz = Some(path.into());
            }
            t.is_drums()
        };
        assert!(kit("C:\\GM.sf2#128:0") && kit("/lib/Drum Kit.sfz"));
        assert!(!kit("/drums/GM.sf2#0:128") && !kit("/lib/Piano.sfz"));
    }
}
