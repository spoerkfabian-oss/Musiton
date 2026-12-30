//! The chord lane and clips that follow it, for the remote control.

use musiton_project::accompany::{notes, Accompany, Energy, Part, MAX_OCTAVE, STYLES};
use musiton_project::{ChordMark, Clip, Edit, MidiClip, Project};
use serde_json::{json, Value};

use crate::ai::{beat_tick, find_clip, find_track, ChordSpec, TrackRef};

/// The edit that replaces the chord lane.
pub fn set_chords(p: &Project, chords: &[ChordSpec]) -> Result<(Edit, Value), String> {
    let mut marks = Vec::with_capacity(chords.len());
    for c in chords {
        let tick = beat_tick(&p.meter(), c.bar, c.beat)?;
        let mark = ChordMark::parse(tick, c.chord.trim());
        marks.push(mark.ok_or_else(|| format!("unknown chord {:?}", c.chord))?);
    }
    marks.sort_by_key(|m| m.tick);
    if marks.windows(2).any(|w| w[0].tick == w[1].tick) {
        return Err("two chords start at the same place".into());
    }
    let changes = json!({"chords": marks.len()});
    Ok((Edit::SetChords(marks), changes))
}

/// The chord lane, for the song listing.
pub fn chords_json(p: &Project) -> Vec<Value> {
    let meter = p.meter();
    let chord = |c: &ChordMark| json!({"bar": meter.bars_at(c.tick) + 1.0, "chord": c.name()});
    p.chords.iter().map(chord).collect()
}

/// How a clip follows the chords, for the song listing (`None` = it does not).
pub fn accompany_json(clip: &Clip) -> Option<Value> {
    let Clip::Midi(MidiClip {
        accompany: Some(a), ..
    }) = clip
    else {
        return None;
    };
    let energy = Energy::ALL.iter().find(|e| e.0 == a.energy);
    Some(
        json!({"part": a.part.name(), "style": a.style, "energy": energy.map(|e| e.1),
        "octave": a.octave}),
    )
}

/// What the `accompany` tool was asked for.
pub struct Settings {
    /// Name of the part, or "none".
    pub part: String,
    /// Name of the style.
    pub style: Option<String>,
    /// Name of the energy.
    pub energy: Option<String>,
    /// Octaves up or down.
    pub octave: Option<i8>,
}

/// The value called `name` in `all`.
fn named<T: Copy>(what: &str, name: &str, all: &[(T, &str)]) -> Result<T, String> {
    let found = all
        .iter()
        .find(|(_, n)| n.eq_ignore_ascii_case(name.trim()));
    found.map(|f| f.0).ok_or_else(|| {
        let names: Vec<&str> = all.iter().map(|a| a.1).collect();
        format!("unknown {what} {name:?}; use one of {}", names.join(", "))
    })
}

/// The edit that makes a clip an accompaniment (or ends that).
pub fn accompany(
    p: &Project,
    track: &TrackRef,
    clip: u64,
    s: &Settings,
) -> Result<(Edit, Value), String> {
    let track = find_track(p, track)?;
    let Clip::Midi(mut m) = find_clip(p, track, Some(clip), None)? else {
        return Err("only MIDI clips can be an accompaniment".into());
    };
    if s.part.trim().eq_ignore_ascii_case("none") {
        m.accompany = None;
    } else {
        let part = named("part", &s.part, &Part::ALL)?;
        let drums = p.tracks.iter().any(|t| t.id == track && t.has_drum_kit());
        if part == Part::Drums && !drums {
            return Err("Drums need a track with drums, drumrack or a drum kit (a plugin: \"Drums\" in the track's name)".into());
        }
        if p.chords.is_empty() && part != Part::Drums {
            return Err("the chord lane is empty; use set_chords first".into());
        }
        let old = m.accompany.take();
        let mut a = old.unwrap_or_else(|| Accompany::new(part, p.genre.as_deref()));
        a.part = part;
        if let Some(style) = &s.style {
            let styles: Vec<_> = STYLES.iter().map(|s| (s.name, s.name)).collect();
            a.style = named("style", style, &styles)?.to_owned();
        }
        if let Some(energy) = &s.energy {
            a.energy = named("energy", energy, &Energy::ALL)?;
        }
        if let Some(octave) = s.octave {
            if !(-MAX_OCTAVE..=MAX_OCTAVE).contains(&octave) {
                return Err(format!("octave goes from -{MAX_OCTAVE} to {MAX_OCTAVE}"));
            }
            a.octave = octave;
        }
        m.accompany = Some(a);
        m.notes = notes(p, &m);
    }
    let changes = json!({"notes": m.notes.len()});
    let clip = Clip::Midi(m);
    Ok((Edit::ReplaceClip { track, clip }, changes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::{edit_for, SongEdit};
    use musiton_project::UndoStack;

    #[test]
    fn a_clip_follows_the_chords_set_over_mcp() {
        let mut p = Project::default();
        let mut undo = UndoStack::new();
        let mut run = |p: &mut Project, call: Value| -> Result<Value, String> {
            let call: SongEdit = serde_json::from_value(call).unwrap();
            let (edit, out) = edit_for(p, call)?;
            undo.perform(p, edit, false).unwrap();
            Ok(out)
        };
        let track = json!({"action": "add_track", "name": "Low", "instrument": "polysynth"});
        run(&mut p, track).unwrap();
        let clip = json!({"action": "add_clip", "track": "Low", "bar": 1, "bars": 2, "notes": []});
        run(&mut p, clip).unwrap();
        let id = p.tracks[0].clips[0].id().0;
        let bass = json!({"action": "accompany", "track": "Low", "clip": id, "part": "bass",
            "style": "rock"});
        assert!(run(&mut p, bass.clone()).is_err(), "no chords yet");
        let beat = json!({"action": "accompany", "track": "Low", "clip": id, "part": "drums"});
        assert!(run(&mut p, beat).is_err(), "no drums");
        let kit = json!({"action": "add_track", "name": "Beat", "instrument": "drumrack"});
        run(&mut p, kit).unwrap();
        let clip = json!({"action": "add_clip", "track": "Beat", "bar": 1, "bars": 2, "notes": []});
        run(&mut p, clip).unwrap();
        let beat = json!({"action": "accompany", "track": "Beat",
            "clip": p.tracks[1].clips[0].id().0, "part": "drums"});
        let count = run(&mut p, beat).expect("drums need no chords");
        assert!(count["notes"].as_u64() > Some(8), "{count}");
        let chords = |names: [&str; 2]| {
            json!({"action": "set_chords", "chords": [{"bar": 2, "chord": names[1]},
                {"bar": 1, "chord": names[0]}]})
        };
        run(&mut p, chords(["Am", "F/C"])).unwrap();
        assert_eq!(chords_json(&p)[1], json!({"bar": 2.0, "chord": "F/C"}));
        assert!(run(&mut p, chords(["Am", "X"])).is_err());
        let far = json!({"action": "set_chords",
            "chords": [{"bar": 2, "beat": 1e30, "chord": "C"}]});
        assert!(run(&mut p, far).is_err());
        let out = run(&mut p, bass).unwrap();
        let first = |p: &Project| match &p.tracks[0].clips[0] {
            Clip::Midi(m) => (m.notes.len(), m.notes[0].pitch % 12),
            Clip::Audio(_) => panic!("audio"),
        };
        assert_eq!(out["notes"], first(&p).0);
        assert_eq!(first(&p).1, 9);
        run(&mut p, chords(["Dm", "F"])).unwrap();
        assert_eq!(first(&p).1, 2, "it follows");
        let mut set = |more: Value| {
            let mut call = json!({"action": "accompany", "track": "Low", "clip": id});
            let more = more.as_object().unwrap().clone();
            call.as_object_mut().unwrap().extend(more);
            run(&mut p, call).map(|_| accompany_json(&p.tracks[0].clips[0]))
        };
        let now = set(json!({"part": "Chords", "energy": "Calm", "octave": 1})).unwrap();
        let wanted = json!({"part": "Chords", "style": "Rock", "energy": "Calm", "octave": 1});
        assert_eq!(now, Some(wanted));
        assert!(set(json!({"part": "Chords", "octave": 3})).is_err());
        assert!(set(json!({"part": "Flute"})).is_err());
        assert_eq!(set(json!({"part": "none"})).unwrap(), None);
        assert!(first(&p).0 > 0, "the notes stay");
    }
}
