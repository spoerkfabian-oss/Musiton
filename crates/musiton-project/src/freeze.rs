//! Frozen tracks: a track that plays a rendering of itself instead of its instrument and
//! effects. What was rendered is locked until the track is unfrozen; the mixer (volume, pan,
//! mute, solo, sends) stays free.

use std::collections::HashSet;

use musiton_core::ids::{AssetId, TrackId};
use musiton_core::scale::SongKeys;
use musiton_core::{MeterChange, TempoMap, TimeSig};
use serde::{Deserialize, Serialize};

use crate::{
    AutomationLane, ChannelStrip, ChordMark, Clip, Edit, ModTarget, OutputRoute, ParamTarget,
    Project, Track, TrackKind,
};

/// The rendering a frozen track plays, from the start of the song on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Frozen {
    /// The rendered audio (stereo, before the fader).
    pub asset: AssetId,
    /// Tempo it was rendered with.
    tempo: TempoMap,
    /// Song key it was rendered with.
    #[serde(default, skip_serializing_if = "SongKeys::is_empty")]
    keys: SongKeys,
    /// Chords it was rendered with, for clips that follow them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    chords: Vec<ChordMark>,
    /// Time signature it was rendered with, which those clips follow, too.
    #[serde(default)]
    time_sig: TimeSig,
    /// Its changes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    meter_changes: Vec<MeterChange>,
}

impl Frozen {
    /// `asset` as the rendering of a track of `p` as it is now.
    pub fn new(p: &Project, asset: AssetId) -> Self {
        Self {
            asset,
            tempo: p.tempo.clone(),
            keys: p.keys.clone(),
            chords: p.chords.clone(),
            time_sig: p.time_sig,
            meter_changes: p.meter_changes.clone(),
        }
    }
}

impl Track {
    /// Its rendering, if it is frozen and the rendering still fits the song. After a change
    /// of tempo (or of the key, which instruments and MIDI effects may follow, or of the
    /// chords and the meter under clips that follow them) the track plays its instrument and
    /// effects again until it is frozen anew.
    pub fn plays_frozen<'a>(&'a self, p: &Project) -> Option<&'a Frozen> {
        self.frozen
            .as_deref()
            .filter(|f| f.tempo == p.tempo)
            .filter(|f| self.kind != TrackKind::Instrument || f.keys == p.keys)
            .filter(|f| {
                let same = f.chords == p.chords
                    && f.time_sig == p.time_sig
                    && f.meter_changes == p.meter_changes;
                let follows = |c: &Clip| matches!(c, Clip::Midi(m) if m.accompany.is_some());
                same || !self.clips.iter().any(follows)
            })
    }

    /// Whether it can be frozen: it makes a sound of its own.
    pub fn can_freeze(&self) -> bool {
        matches!(self.kind, TrackKind::Audio | TrackKind::Instrument) && !self.clips.is_empty()
    }
}

/// The song to render for freezing `track`: only this track is heard, before its fader.
/// The tracks that steer its sidechains play as always, but into a muted bus. `None` if it
/// cannot be frozen.
pub fn solo_song(p: &Project, track: TrackId) -> Option<Project> {
    let mut song = p.clone();
    let t = song.track_mut(track).filter(|t| t.can_freeze())?;
    t.frozen = None;
    t.parent = None;
    t.output = OutputRoute::Master;
    t.automation = device_lanes(&t.automation).cloned().collect();
    for m in &mut t.modulators {
        m.targets.retain(is_device_target);
    }
    let needed = steering(&song, track);
    song.tracks.retain(|t| needed.contains(&t.id));
    let unheard = TrackId(song.alloc_id());
    for t in &mut song.tracks {
        t.record = crate::RecordSetup::default();
        if t.id == track {
            t.strip = ChannelStrip::default();
            continue;
        }
        t.strip.solo = false;
        t.strip.sends.retain(|s| needed.contains(&s.target));
        if !matches!(t.output, OutputRoute::Bus(b) if needed.contains(&b)) {
            t.output = OutputRoute::Bus(unheard);
        }
    }
    if song.tracks.len() > 1 {
        song.tracks.push(Track {
            id: unheard,
            kind: TrackKind::Bus,
            strip: ChannelStrip {
                mute: true,
                ..ChannelStrip::default()
            },
            ..Track::default()
        });
    }
    song.master = ChannelStrip::default();
    song.metronome = false;
    Some(song)
}

fn is_device_target(t: &ModTarget) -> bool {
    !is_mixer_target(&t.target)
}

/// `track` and the tracks that steer its sidechains, with all that feeds them.
fn steering(p: &Project, track: TrackId) -> HashSet<TrackId> {
    let mut needed = HashSet::from([track]);
    let mut open = vec![track];
    while let Some(t) = open.pop().and_then(|id| p.track(id)) {
        let sidechains = t.devices.iter().filter_map(|d| d.sidechain);
        let sources = p.tracks.iter().map(|s| s.id);
        let sources = sources.filter(|s| t.kind == TrackKind::Bus && p.feeds(*s, t.id));
        for id in sidechains.chain(sources) {
            if needed.insert(id) {
                open.push(id);
            }
        }
    }
    needed
}

/// Whether `target` belongs to the mixer, which stays free (volume and pan).
pub fn is_mixer_target(target: &ParamTarget) -> bool {
    !matches!(target, ParamTarget::Device { .. })
}

/// The lanes that move instrument and effects.
fn device_lanes(lanes: &[AutomationLane]) -> impl Iterator<Item = &AutomationLane> {
    lanes.iter().filter(|l| !is_mixer_target(&l.target))
}

/// The first frozen track whose locked part `edit` would change.
pub fn locked_track(edit: &Edit, p: &Project) -> Option<TrackId> {
    locked(edit, p, &mut HashSet::new())
}

/// `freed` holds the tracks that the same step unfreezes.
fn locked(edit: &Edit, p: &Project, freed: &mut HashSet<TrackId>) -> Option<TrackId> {
    let frozen = |id: &TrackId| {
        let t = p.track(*id).filter(|t| t.frozen.is_some())?;
        (!freed.contains(id)).then_some(t)
    };
    match edit {
        Edit::Batch(edits) => edits.iter().find_map(|e| locked(e, p, freed)),
        Edit::SetFrozen {
            track,
            frozen: None,
        } => {
            freed.insert(*track);
            None
        }
        Edit::AddClip { track, .. }
        | Edit::RemoveClip { track, .. }
        | Edit::MoveClip { track, .. }
        | Edit::ReplaceClip { track, .. }
        | Edit::SetDevices { track, .. }
        | Edit::SetMidiEffects { track, .. }
        | Edit::SetDeviceParam { track, .. }
        | Edit::SetModulators { track, .. } => frozen(track).map(|t| t.id),
        Edit::MoveClipToTrack { from, to, .. } => frozen(from).or(frozen(to)).map(|t| t.id),
        // A recording could not be stored.
        Edit::SetRecord { id, record } => frozen(id).filter(|_| record.armed).map(|t| t.id),
        Edit::SetAutomation { track, lanes } => {
            let t = frozen(track)?;
            device_lanes(lanes)
                .ne(device_lanes(&t.automation))
                .then_some(t.id)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AutoPoint, DeviceSlot, EditError, MidiClip, RecordSetup, UndoStack};
    use musiton_core::ids::{ClipId, DeviceId};
    use musiton_core::Tick;

    fn song() -> Project {
        let clip = |id| {
            crate::Clip::Midi(MidiClip {
                id: ClipId(id),
                start: Tick(0),
                length: Tick(960),
                notes: Vec::new(),
                cc: Vec::new(),
                link: None,
                accompany: None,
            })
        };
        let track = |id, name: &str| Track {
            id: TrackId(id),
            name: name.to_owned(),
            kind: TrackKind::Instrument,
            clips: vec![clip(id + 10)],
            devices: vec![DeviceSlot::builtin(DeviceId(id + 20), "polysynth")],
            ..Track::default()
        };
        Project {
            tracks: vec![track(1, "a"), track(2, "b")],
            next_id: 100,
            ..Project::default()
        }
    }

    fn freeze(p: &Project, track: u64) -> Edit {
        Edit::SetFrozen {
            track: TrackId(track),
            frozen: Some(Box::new(Frozen::new(p, AssetId(50)))),
        }
    }

    #[test]
    fn a_frozen_track_keeps_its_sound_but_its_mixer_is_free() {
        let (mut p, mut u) = (song(), UndoStack::new());
        let edit = freeze(&p, 1);
        u.perform(&mut p, edit, false).unwrap();
        let (t, other) = (TrackId(1), TrackId(2));
        let lane = |target| AutomationLane {
            target,
            points: vec![AutoPoint {
                tick: Tick(0),
                value: 0.5,
                curve: 0.0,
            }],
            mode: Default::default(),
        };
        let knob = |track| Edit::SetDeviceParam {
            track,
            device: DeviceId(if track == t { 21 } else { 22 }),
            param: 8,
            value: Some(500.0),
        };
        let device = ParamTarget::Device {
            device: DeviceId(21),
            param: 8,
        };
        let armed = RecordSetup {
            armed: true,
            ..RecordSetup::default()
        };
        let locked = [
            knob(t),
            Edit::RemoveClip {
                track: t,
                clip: ClipId(11),
                removed: None,
            },
            Edit::MoveClipToTrack {
                clip: ClipId(12),
                from: other,
                to: t,
                index: None,
            },
            Edit::SetAutomation {
                track: t,
                lanes: vec![lane(device)],
            },
            Edit::SetRecord {
                id: t,
                record: armed,
            },
            Edit::Batch(vec![knob(other), knob(t)]),
        ];
        let before = p.clone();
        for edit in locked {
            assert_eq!(
                u.perform(&mut p, edit.clone(), false),
                Err(EditError::Frozen),
                "{edit:?}"
            );
            assert_eq!(p, before);
        }
        let free = [
            knob(other),
            Edit::SetStrip {
                track: Some(t),
                strip: ChannelStrip {
                    gain_db: -6.0,
                    ..ChannelStrip::default()
                },
            },
            Edit::SetAutomation {
                track: t,
                lanes: vec![lane(ParamTarget::Volume)],
            },
            // Unfreezing and changing in one step.
            Edit::Batch(vec![
                Edit::SetFrozen {
                    track: t,
                    frozen: None,
                },
                knob(t),
            ]),
        ];
        for edit in free {
            u.perform(&mut p, edit, false).unwrap();
        }
        // Undo walks back through all of it, also into the frozen state.
        while u.undo(&mut p).unwrap().is_some() {}
        assert_eq!(p, song());
    }

    use crate::accompany::{Accompany, Part};

    #[test]
    fn another_tempo_makes_the_rendering_useless() {
        let mut p = song();
        freeze(&p, 1).apply(&mut p).unwrap();
        assert!(p.tracks[0].plays_frozen(&p).is_some());
        let old = p.tempo.clone();
        p.tempo = TempoMap::constant(99.0);
        assert!(p.tracks[0].plays_frozen(&p).is_none());
        p.tempo = old;
        assert!(p.tracks[0].plays_frozen(&p).is_some());
        // Instruments can follow the song's key.
        let free = std::mem::replace(
            &mut p.keys,
            vec![musiton_core::scale::KeyMark {
                tick: Tick(0),
                root: 2,
                scale: 0,
            }]
            .into(),
        );
        assert!(p.tracks[0].plays_frozen(&p).is_none());
        p.keys = free;
        // The chords matter only to clips that follow them.
        p.chords = vec![ChordMark {
            tick: Tick(0),
            root: 0,
            shape: String::new(),
            bass: None,
        }];
        assert!(p.tracks[0].plays_frozen(&p).is_some());
        let clips = p.tracks[0].clips.clone();
        p.tracks[0].clips = vec![Clip::Midi(crate::MidiClip {
            accompany: Some(Accompany::new(Part::Bass, None)),
            ..Default::default()
        })];
        assert!(p.tracks[0].plays_frozen(&p).is_none());
        p.tracks[0].clips = clips;
        p.chords.clear();
        // It survives saving; songs without frozen tracks do not mention it.
        let text = ron::to_string(&p).unwrap();
        assert_eq!(ron::from_str::<Project>(&text).unwrap(), p);
        assert!(!ron::to_string(&song()).unwrap().contains("frozen"));
    }

    #[test]
    fn the_song_to_render_holds_only_what_is_heard() {
        let mut p = song();
        p.tracks[0].strip.mute = true;
        p.tracks[0].strip.gain_db = -20.0;
        p.master.gain_db = -3.0;
        let solo = solo_song(&p, TrackId(1)).unwrap();
        assert_eq!(solo.tracks.len(), 1);
        assert!(solo.audible(TrackId(1)));
        assert_eq!(solo.tracks[0].strip.gain_db, 0.0);
        assert_eq!(solo.master, ChannelStrip::default());
        p.tracks[0].devices[0].sidechain = Some(TrackId(2));
        // The source plays into a muted bus of its own.
        assert_eq!(solo_song(&p, TrackId(1)).unwrap().tracks.len(), 3);
        // A bus as the source needs the tracks that play into it, but no others.
        for (id, kind) in [(3, TrackKind::Bus), (4, TrackKind::Instrument)] {
            p.tracks.push(Track {
                id: TrackId(id),
                kind,
                ..Track::default()
            });
        }
        p.tracks[0].devices[0].sidechain = Some(TrackId(3));
        p.tracks[1].strip.sends = vec![crate::SendRoute {
            target: TrackId(3),
            ..Default::default()
        }];
        let solo = solo_song(&p, TrackId(1)).unwrap();
        let ids: Vec<u64> = solo.tracks.iter().map(|t| t.id.0).collect();
        let unheard = TrackId(p.next_id);
        assert_eq!(ids, [1, 2, 3, unheard.0]);
        assert_eq!(solo.tracks[1].strip.sends, p.tracks[1].strip.sends);
        assert_eq!(solo.tracks[1].output, OutputRoute::Bus(unheard));
        assert_eq!(solo.tracks[2].output, OutputRoute::Bus(unheard));
        assert!(!solo.audible(unheard));
        p.tracks[0].clips.clear();
        assert!(solo_song(&p, TrackId(1)).is_none());
    }
}
