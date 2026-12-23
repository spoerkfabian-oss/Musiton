//! Moving a song's notes along when its key changes.

use musiton_core::scale::SongKeys;
use musiton_core::Tick;

use crate::{Clip, Edit, Project, Track, TrackKind};

impl Track {
    /// Whether the track plays drums: its keys are sounds, not pitches.
    pub fn is_drums(&self) -> bool {
        let first = self.devices.first();
        let drum_mode = |d: &crate::DeviceSlot| {
            d.type_id() == "sampler" && d.param(SAMPLER_DRUM_MODE).is_some_and(|v| v >= 0.5)
        };
        if first.is_some_and(|d| ["drums", "drumrack"].contains(&d.type_id()) || drum_mode(d)) {
            return true;
        }
        let n = self.name.to_lowercase();
        [
            "drum", "kick", "snare", "hat", "clap", "perc", "cymbal", "tom",
        ]
        .iter()
        .any(|w| n.contains(w))
    }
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
    let mut edits = Vec::new();
    let instruments = p.tracks.iter().filter(|t| t.kind == TrackKind::Instrument);
    for t in instruments.filter(|t| !t.is_drums()) {
        for c in &t.clips {
            let Clip::Midi(m) = c else { continue };
            let mut clip = m.clone();
            for n in clip.notes.iter_mut().filter(|n| n.channel != GM_DRUMS) {
                n.pitch = moved(Tick(m.start.0 + n.start.0), n.pitch);
            }
            if clip.notes != m.notes {
                edits.push(Edit::ReplaceClip {
                    track: t.id,
                    clip: Clip::Midi(clip),
                });
            }
        }
    }
    let mut chords = p.chords.clone();
    for c in &mut chords {
        // As keys in the middle of the keyboard: no octave to run out of.
        c.root = moved(c.tick, 60 + c.root % 12) % 12;
        c.bass = c.bass.map(|b| moved(c.tick, 60 + b % 12) % 12);
    }
    if chords != p.chords {
        edits.push(Edit::SetChords(chords));
    }
    edits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ChordMark, DeviceSlot, MidiClip, Note};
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
}
