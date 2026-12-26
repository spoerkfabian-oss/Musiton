//! Undoable edits. Every change to a [`Project`] made by the user goes through an [`Edit`].

use musiton_core::ids::{AssetId, ClipId, DeviceId, MarkerId, TrackId};
use musiton_core::{MeterChange, TempoMap, Tick, TimeSig};

use crate::accompany::{follow, Before};
use crate::links;
use crate::{
    Asset, AutomationLane, ChannelStrip, Clip, DeviceSlot, Marker, Modulator, OutputRoute, Project,
    RecordSetup, Track, Video,
};

/// Most undo steps kept.
const MAX_UNDO: usize = 1000;

/// An edit failed because its target no longer exists or an index is invalid.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EditError {
    /// No track with this id.
    #[error("track not found")]
    NoTrack,
    /// No clip with this id.
    #[error("clip not found")]
    NoClip,
    /// No device with this id.
    #[error("device not found")]
    NoDevice,
    /// No marker with this id.
    #[error("marker not found")]
    NoMarker,
    /// No audio file with this id.
    #[error("audio file not found")]
    NoAsset,
    /// Index out of range.
    #[error("invalid position")]
    BadIndex,
    /// It would change the locked part of a frozen track.
    #[error("the track is frozen (right-click it → Unfreeze)")]
    Frozen,
    /// The edit was already applied (internal error).
    #[error("edit is in the wrong state")]
    State,
}

/// A reversible change. "Set" edits swap the stored value with the project's, so applying
/// and reverting are the same operation; "Add"/"Remove" edits hold the moved object.
#[derive(Debug, Clone, PartialEq)]
pub enum Edit {
    /// Insert a track at `index`.
    AddTrack {
        /// Position in the track list.
        index: usize,
        /// The track (held while not in the project).
        track: Option<Track>,
    },
    /// Remove a track.
    RemoveTrack {
        /// Which track.
        id: TrackId,
        /// Where it was and the track itself (filled by apply).
        removed: Option<(usize, Track)>,
    },
    /// Move a track from one position to another.
    MoveTrack {
        /// Old index.
        from: usize,
        /// New index.
        to: usize,
    },
    /// Rename a track.
    RenameTrack {
        /// Which track.
        id: TrackId,
        /// New (after apply: old) name.
        name: String,
    },
    /// Recolour a track.
    SetTrackColor {
        /// Which track.
        id: TrackId,
        /// New (after apply: old) colour.
        color: [u8; 3],
    },
    /// Change volume/pan/mute/solo of a track (`None` = master).
    SetStrip {
        /// Which track; `None` is the master.
        track: Option<TrackId>,
        /// New (after apply: old) values.
        strip: ChannelStrip,
    },
    /// Add a clip to a track.
    AddClip {
        /// Which track.
        track: TrackId,
        /// The clip (held while not in the project).
        clip: Option<Clip>,
    },
    /// Remove a clip.
    RemoveClip {
        /// Which track.
        track: TrackId,
        /// Which clip.
        clip: ClipId,
        /// Where it was and the clip itself (filled by apply).
        removed: Option<(usize, Clip)>,
    },
    /// Move a clip in time.
    MoveClip {
        /// Which track.
        track: TrackId,
        /// Which clip.
        clip: ClipId,
        /// New (after apply: old) start.
        start: Tick,
    },
    /// Replace the tempo map.
    SetTempo(TempoMap),
    /// Replace the time signature at the song start.
    SetTimeSig(TimeSig),
    /// Replace the later time signature changes.
    SetMeterChanges(Vec<MeterChange>),
    /// Change the loop range.
    SetLoop(Option<(Tick, Tick)>),
    /// Add a marker.
    AddMarker(Option<Marker>),
    /// Remove a marker.
    RemoveMarker {
        /// Which marker.
        id: MarkerId,
        /// Where it was and the marker (filled by apply).
        removed: Option<(usize, Marker)>,
    },
    /// Replace a clip with an edited version (same id): trim, fades, gain, position.
    ReplaceClip {
        /// Which track.
        track: TrackId,
        /// New (after apply: old) clip.
        clip: Clip,
    },
    /// Move a clip to another track (appended there).
    MoveClipToTrack {
        /// Which clip.
        clip: ClipId,
        /// Current track.
        from: TrackId,
        /// New track.
        to: TrackId,
        /// Index in the old track (filled by apply).
        index: Option<usize>,
    },
    /// Change where a track's output goes.
    SetOutput {
        /// Which track.
        id: TrackId,
        /// New (after apply: old) route.
        output: OutputRoute,
    },
    /// Change arm, monitoring or input of a track.
    SetRecord {
        /// Which track.
        id: TrackId,
        /// New (after apply: old) settings.
        record: RecordSetup,
    },
    /// Replace a track's whole device chain (add/remove/reorder devices, presets).
    SetDevices {
        /// Which track.
        track: TrackId,
        /// New (after apply: old) chain.
        devices: Vec<DeviceSlot>,
    },
    /// Replace a track's MIDI effects (add/remove/reorder/bypass, presets).
    SetMidiEffects {
        /// Which track.
        track: TrackId,
        /// New (after apply: old) MIDI effects.
        devices: Vec<DeviceSlot>,
    },
    /// Change one device parameter (`None` = back to the default).
    SetDeviceParam {
        /// Which track.
        track: TrackId,
        /// Which device.
        device: DeviceId,
        /// Parameter id.
        param: u64,
        /// New (after apply: old) value.
        value: Option<f32>,
    },
    /// Replace a track's automation lanes.
    SetAutomation {
        /// Which track.
        track: TrackId,
        /// New (after apply: old) lanes.
        lanes: Vec<AutomationLane>,
    },
    /// Replace a track's modulators.
    SetModulators {
        /// Which track.
        track: TrackId,
        /// New (after apply: old) modulators.
        modulators: Vec<Modulator>,
    },
    /// Freeze a track (it plays this rendering) or unfreeze it (`None`).
    SetFrozen {
        /// Which track.
        track: TrackId,
        /// New (after apply: old) rendering.
        frozen: Option<Box<crate::Frozen>>,
    },
    /// Replace the looper pads.
    SetPads(Vec<Option<crate::Pad>>),
    /// Change the punch range.
    SetPunch(Option<(Tick, Tick)>),
    /// Add an audio file to the asset list.
    AddAsset(Option<Asset>),
    /// Put a track into a folder (`None` = top level).
    SetParent {
        /// The track.
        id: TrackId,
        /// Its folder.
        parent: Option<TrackId>,
    },
    /// Point an audio file entry at another file (relative to the project folder).
    RelinkAsset {
        /// The asset.
        id: AssetId,
        /// Its new path.
        file: String,
    },
    /// Set, move or remove the video.
    SetVideo(Option<Video>),
    /// Replace the MIDI controller links.
    SetMidiMaps(Vec<crate::MidiMap>),
    /// Replace the chord lane.
    SetChords(Vec<crate::ChordMark>),
    /// Replace the song's key and its changes.
    SetKeys(musiton_core::scale::SongKeys),
    /// Replace the notes about the song.
    SetNotepad(String),
    /// Replace the whole song (restoring a saved version).
    ReplaceProject(Box<crate::Project>),
    /// Several edits as one undo step (applied in order, reverted in reverse order).
    Batch(Vec<Edit>),
}

impl Edit {
    /// Short description for the Edit menu ("Undo Rename track").
    pub fn label(&self) -> &'static str {
        match self {
            Edit::AddTrack { .. } => "Add track",
            Edit::RemoveTrack { .. } => "Delete track",
            Edit::MoveTrack { .. } => "Move track",
            Edit::RenameTrack { .. } => "Rename track",
            Edit::SetTrackColor { .. } => "Track colour",
            Edit::SetStrip { .. } => "Mixer change",
            Edit::AddClip { .. } => "Add clip",
            Edit::RemoveClip { .. } => "Delete clip",
            Edit::MoveClip { .. } => "Move clip",
            Edit::SetTempo(_) => "Tempo change",
            Edit::SetTimeSig(_) | Edit::SetMeterChanges(_) => "Time signature",
            Edit::SetLoop(_) => "Loop range",
            Edit::AddMarker(_) => "Add marker",
            Edit::RemoveMarker { .. } => "Delete marker",
            Edit::ReplaceClip { .. } => "Edit clip",
            Edit::MoveClipToTrack { .. } => "Move clip",
            Edit::AddAsset(_) => "Import audio",
            Edit::RelinkAsset { .. } => "Relink audio file",
            Edit::SetParent { .. } => "Move into folder",
            Edit::SetVideo(_) => "Video",
            Edit::SetOutput { .. } => "Output routing",
            Edit::SetRecord { .. } => "Record setup",
            Edit::SetDevices { .. } => "Devices",
            Edit::SetMidiEffects { .. } => "MIDI effects",
            Edit::SetAutomation { .. } => "Automation",
            Edit::SetModulators { .. } => "Modulators",
            Edit::SetDeviceParam { .. } => "Parameter change",
            Edit::SetFrozen { .. } => "Freeze / unfreeze track",
            Edit::SetPads(_) => "Pads",
            Edit::SetPunch(_) => "Punch range",
            Edit::ReplaceProject(_) => "Whole-song change",
            Edit::SetChords(_) => "Chords",
            Edit::SetKeys(_) => "Key",
            Edit::SetNotepad(_) => "Song notes",
            Edit::SetMidiMaps(_) => "MIDI controller link",
            Edit::Batch(edits) => edits.last().map_or("Edit", Edit::label),
        }
    }

    /// Whether `next` changes the same value, so both can become one undo step.
    fn merges_with(&self, next: &Edit) -> bool {
        match (self, next) {
            (Edit::RenameTrack { id: a, .. }, Edit::RenameTrack { id: b, .. })
            | (Edit::SetTrackColor { id: a, .. }, Edit::SetTrackColor { id: b, .. }) => a == b,
            (Edit::SetStrip { track: a, .. }, Edit::SetStrip { track: b, .. }) => a == b,
            (Edit::SetAutomation { track: a, .. }, Edit::SetAutomation { track: b, .. })
            | (Edit::SetModulators { track: a, .. }, Edit::SetModulators { track: b, .. }) => {
                a == b
            }
            (
                Edit::SetDeviceParam {
                    track: a,
                    device: d1,
                    param: p1,
                    ..
                },
                Edit::SetDeviceParam {
                    track: b,
                    device: d2,
                    param: p2,
                    ..
                },
            ) => a == b && d1 == d2 && p1 == p2,
            (Edit::MoveClip { clip: a, .. }, Edit::MoveClip { clip: b, .. }) => a == b,
            (Edit::ReplaceClip { clip: a, .. }, Edit::ReplaceClip { clip: b, .. }) => {
                a.id() == b.id()
            }
            (Edit::Batch(a), Edit::Batch(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.merges_with(y))
            }
            (Edit::SetTempo(_), Edit::SetTempo(_))
            | (Edit::SetTimeSig(_), Edit::SetTimeSig(_))
            | (Edit::SetMeterChanges(_), Edit::SetMeterChanges(_))
            | (Edit::SetLoop(_), Edit::SetLoop(_))
            | (Edit::SetPunch(_), Edit::SetPunch(_))
            | (Edit::SetVideo(_), Edit::SetVideo(_))
            | (Edit::SetNotepad(_), Edit::SetNotepad(_)) => true,
            _ => false,
        }
    }

    /// Whether its clips have other links than those in `p`.
    fn changes_links(&self, p: &Project) -> bool {
        match self {
            Edit::ReplaceClip { track, clip } => p
                .track(*track)
                .and_then(|t| t.clips.iter().find(|c| c.id() == clip.id()))
                .is_some_and(|c| c.link() != clip.link()),
            Edit::Batch(edits) => edits.iter().any(|e| e.changes_links(p)),
            _ => false,
        }
    }

    /// Applies the edit.
    pub fn apply(&mut self, p: &mut Project) -> Result<(), EditError> {
        match self {
            Edit::AddTrack { index, track } => {
                if *index > p.tracks.len() {
                    return Err(EditError::BadIndex);
                }
                let t = track.take().ok_or(EditError::State)?;
                p.tracks.insert(*index, t);
            }
            Edit::RemoveTrack { id, removed } => {
                let i = p.track_index(*id).ok_or(EditError::NoTrack)?;
                *removed = Some((i, p.tracks.remove(i)));
            }
            Edit::MoveTrack { from, to } => move_item(&mut p.tracks, *from, *to)?,
            Edit::AddClip { track, clip } => {
                p.track(*track).ok_or(EditError::NoTrack)?;
                let mut c = clip.take().ok_or(EditError::State)?;
                links::check(p, &mut c);
                let t = p.track_mut(*track).ok_or(EditError::NoTrack)?;
                t.clips.push(c);
            }
            Edit::RemoveClip {
                track,
                clip,
                removed,
            } => {
                let t = p.track_mut(*track).ok_or(EditError::NoTrack)?;
                let i = t
                    .clips
                    .iter()
                    .position(|c| c.id() == *clip)
                    .ok_or(EditError::NoClip)?;
                *removed = Some((i, t.clips.remove(i)));
            }
            Edit::AddMarker(marker) => p.markers.push(marker.take().ok_or(EditError::State)?),
            Edit::RemoveMarker { id, removed } => {
                let i = p
                    .markers
                    .iter()
                    .position(|m| m.id == *id)
                    .ok_or(EditError::NoMarker)?;
                *removed = Some((i, p.markers.remove(i)));
            }
            Edit::MoveClipToTrack {
                clip,
                from,
                to,
                index,
            } => {
                p.track(*to).ok_or(EditError::NoTrack)?;
                let src = p.track_mut(*from).ok_or(EditError::NoTrack)?;
                let i = src
                    .clips
                    .iter()
                    .position(|c| c.id() == *clip)
                    .ok_or(EditError::NoClip)?;
                let c = src.clips.remove(i);
                *index = Some(i);
                p.track_mut(*to).ok_or(EditError::NoTrack)?.clips.push(c);
            }
            Edit::AddAsset(asset) => p.assets.push(asset.take().ok_or(EditError::State)?),
            Edit::Batch(edits) => {
                let mut applied = 0;
                let mut failed = None;
                for e in edits.iter_mut() {
                    if let Err(err) = e.apply(p) {
                        failed = Some(err);
                        break;
                    }
                    applied += 1;
                }
                if let Some(err) = failed {
                    for done in edits.iter_mut().take(applied).rev() {
                        done.revert(p)?;
                    }
                    return Err(err);
                }
            }
            _ => self.swap(p)?,
        }
        Ok(())
    }

    /// Undoes the edit (must have been applied).
    pub fn revert(&mut self, p: &mut Project) -> Result<(), EditError> {
        match self {
            Edit::AddTrack { index, track } => {
                if *index >= p.tracks.len() {
                    return Err(EditError::BadIndex);
                }
                *track = Some(p.tracks.remove(*index));
            }
            Edit::RemoveTrack { removed, .. } => {
                // Check before taking, so a failed revert leaves the edit intact.
                if removed.as_ref().is_some_and(|(i, _)| *i > p.tracks.len()) {
                    return Err(EditError::BadIndex);
                }
                let (i, t) = removed.take().ok_or(EditError::State)?;
                p.tracks.insert(i, t);
            }
            Edit::MoveTrack { from, to } => move_item(&mut p.tracks, *to, *from)?,
            Edit::AddClip { track, clip } => {
                let t = p.track_mut(*track).ok_or(EditError::NoTrack)?;
                *clip = Some(t.clips.pop().ok_or(EditError::NoClip)?);
            }
            Edit::RemoveClip { track, removed, .. } => {
                let t = p.track_mut(*track).ok_or(EditError::NoTrack)?;
                if removed.as_ref().is_some_and(|(i, _)| *i > t.clips.len()) {
                    return Err(EditError::BadIndex);
                }
                let (i, c) = removed.take().ok_or(EditError::State)?;
                t.clips.insert(i, c);
            }
            Edit::AddMarker(marker) => *marker = Some(p.markers.pop().ok_or(EditError::NoMarker)?),
            Edit::RemoveMarker { removed, .. } => {
                if removed.as_ref().is_some_and(|(i, _)| *i > p.markers.len()) {
                    return Err(EditError::BadIndex);
                }
                let (i, m) = removed.take().ok_or(EditError::State)?;
                p.markers.insert(i, m);
            }
            Edit::MoveClipToTrack {
                clip,
                from,
                to,
                index,
            } => {
                // Every check first: a failed revert changes nothing.
                let at = (*index).ok_or(EditError::State)?;
                if at > p.track(*from).ok_or(EditError::NoTrack)?.clips.len() {
                    return Err(EditError::BadIndex);
                }
                let dst = p.track_mut(*to).ok_or(EditError::NoTrack)?;
                let i = dst
                    .clips
                    .iter()
                    .position(|c| c.id() == *clip)
                    .ok_or(EditError::NoClip)?;
                let c = dst.clips.remove(i);
                let src = p.track_mut(*from).ok_or(EditError::NoTrack)?;
                *index = None;
                src.clips.insert(at.min(src.clips.len()), c);
            }
            Edit::AddAsset(asset) => *asset = Some(p.assets.pop().ok_or(EditError::State)?),
            Edit::Batch(edits) => {
                // All or nothing: if one part fails, the parts already reverted are
                // applied again, so the project is as before.
                for i in (0..edits.len()).rev() {
                    let Some(e) = edits.get_mut(i) else {
                        continue;
                    };
                    if let Err(err) = e.revert(p) {
                        for e in edits.iter_mut().skip(i + 1) {
                            let _ = e.apply(p);
                        }
                        return Err(err);
                    }
                }
            }
            _ => self.swap(p)?,
        }
        Ok(())
    }

    /// Exchanges the stored value with the project's (self-inverse "Set" edits).
    fn swap(&mut self, p: &mut Project) -> Result<(), EditError> {
        match self {
            Edit::RenameTrack { id, name } => {
                let t = p.track_mut(*id).ok_or(EditError::NoTrack)?;
                std::mem::swap(&mut t.name, name);
            }
            Edit::SetTrackColor { id, color } => {
                let t = p.track_mut(*id).ok_or(EditError::NoTrack)?;
                std::mem::swap(&mut t.color, color);
            }
            Edit::SetStrip { track, strip } => {
                let s = match track {
                    Some(id) => &mut p.track_mut(*id).ok_or(EditError::NoTrack)?.strip,
                    None => &mut p.master,
                };
                std::mem::swap(s, strip);
            }
            Edit::MoveClip { track, clip, start } => {
                let t = p.track_mut(*track).ok_or(EditError::NoTrack)?;
                let c = t
                    .clips
                    .iter_mut()
                    .find(|c| c.id() == *clip)
                    .ok_or(EditError::NoClip)?;
                let old = c.start();
                c.set_start(*start);
                *start = old;
            }
            Edit::SetTempo(map) => std::mem::swap(&mut p.tempo, map),
            Edit::SetTimeSig(sig) => std::mem::swap(&mut p.time_sig, sig),
            Edit::SetMeterChanges(changes) => std::mem::swap(&mut p.meter_changes, changes),
            Edit::ReplaceProject(other) => std::mem::swap(p, other.as_mut()),
            Edit::SetChords(chords) => std::mem::swap(&mut p.chords, chords),
            Edit::SetKeys(keys) => std::mem::swap(&mut p.keys, keys),
            Edit::SetNotepad(text) => std::mem::swap(&mut p.notepad, text),
            Edit::SetMidiMaps(maps) => std::mem::swap(&mut p.midi_maps, maps),
            Edit::SetLoop(range) => std::mem::swap(&mut p.loop_range, range),
            Edit::SetRecord { id, record } => {
                let t = p.track_mut(*id).ok_or(EditError::NoTrack)?;
                std::mem::swap(&mut t.record, record);
            }
            Edit::SetPunch(range) => std::mem::swap(&mut p.punch_range, range),
            Edit::SetVideo(video) => std::mem::swap(&mut p.video, video),
            Edit::SetParent { id, parent } => {
                let t = p.track_mut(*id).ok_or(EditError::NoTrack)?;
                std::mem::swap(&mut t.parent, parent);
            }
            Edit::RelinkAsset { id, file } => {
                let a = p
                    .assets
                    .iter_mut()
                    .find(|a| a.id == *id)
                    .ok_or(EditError::NoAsset)?;
                std::mem::swap(&mut a.file, file);
            }
            Edit::SetModulators { track, modulators } => {
                let t = p.track_mut(*track).ok_or(EditError::NoTrack)?;
                std::mem::swap(&mut t.modulators, modulators);
            }
            Edit::SetFrozen { track, frozen } => {
                let t = p.track_mut(*track).ok_or(EditError::NoTrack)?;
                std::mem::swap(&mut t.frozen, frozen);
            }
            Edit::SetPads(pads) => std::mem::swap(&mut p.pads, pads),
            Edit::SetAutomation { track, lanes } => {
                let t = p.track_mut(*track).ok_or(EditError::NoTrack)?;
                std::mem::swap(&mut t.automation, lanes);
            }
            Edit::SetDevices { track, devices } => {
                let t = p.track_mut(*track).ok_or(EditError::NoTrack)?;
                std::mem::swap(&mut t.devices, devices);
            }
            Edit::SetMidiEffects { track, devices } => {
                let t = p.track_mut(*track).ok_or(EditError::NoTrack)?;
                std::mem::swap(&mut t.midi_effects, devices);
            }
            Edit::SetDeviceParam {
                track,
                device,
                param,
                value,
            } => {
                let t = p.track_mut(*track).ok_or(EditError::NoTrack)?;
                let d = t.device_mut(*device).ok_or(EditError::NoDevice)?;
                *value = d.set_param(*param, *value);
            }
            Edit::SetOutput { id, output } => {
                let t = p.track_mut(*id).ok_or(EditError::NoTrack)?;
                std::mem::swap(&mut t.output, output);
            }
            Edit::ReplaceClip { track, clip } => {
                // Clips that follow the chords are never linked.
                if let Clip::Midi(m) = clip {
                    m.link = m.link.filter(|_| m.accompany.is_none());
                }
                let t = p.track(*track).ok_or(EditError::NoTrack)?;
                let c = t
                    .clips
                    .iter()
                    .find(|c| c.id() == clip.id())
                    .ok_or(EditError::NoClip)?;
                let same_link = c.link() == clip.link();
                let new_content = !links::same_content(c, clip);
                if !same_link {
                    links::check(p, clip);
                }
                let t = p.track_mut(*track).ok_or(EditError::NoTrack)?;
                let mut clips = t.clips.iter_mut();
                let c = clips
                    .find(|c| c.id() == clip.id())
                    .ok_or(EditError::NoClip)?;
                std::mem::swap(c, clip);
                // Undoing it writes the old content to all copies in the same way: before
                // the change they all had it.
                if same_link && new_content && clip.link().is_some() {
                    links::update_copies(p, *track, clip.id());
                }
            }
            _ => return Err(EditError::State),
        }
        Ok(())
    }
}

fn move_item<T>(v: &mut Vec<T>, from: usize, to: usize) -> Result<(), EditError> {
    if from >= v.len() || to >= v.len() {
        return Err(EditError::BadIndex);
    }
    let item = v.remove(from);
    v.insert(to, item);
    Ok(())
}

/// Undo/redo history plus "unsaved changes" tracking.
#[derive(Debug, Default)]
pub struct UndoStack {
    done: Vec<Edit>,
    undone: Vec<Edit>,
    /// `done.len()` when the project was last saved; `None` if that state is unreachable.
    saved_at: Option<usize>,
}

impl UndoStack {
    /// Empty history; the current state counts as saved.
    pub fn new() -> Self {
        Self {
            saved_at: Some(0),
            ..Self::default()
        }
    }

    /// Applies `edit` and records it. With `merge`, an edit that changes the same value as
    /// the previous one (e.g. while dragging a fader) joins it into one undo step.
    pub fn perform(
        &mut self,
        p: &mut Project,
        mut edit: Edit,
        merge: bool,
    ) -> Result<(), EditError> {
        // Linking or unlinking a clip is a step of its own: the step before or after it may
        // change the clips it was linked to. (The last step holds the links before it.)
        let links = |e: &Edit| e.changes_links(p);
        if crate::freeze::locked_track(&edit, p).is_some() {
            return Err(EditError::Frozen);
        }
        let merge = merge && !links(&edit) && !self.done.last().is_some_and(links);
        let before = Before::of(p);
        edit.apply(p)?;
        follow(p, &before);
        self.undone.clear();
        if merge && self.done.last().is_some_and(|last| last.merges_with(&edit)) {
            // The previous edit still holds the value from before the first change.
            if self.saved_at == Some(self.done.len()) {
                self.saved_at = None;
            }
            return Ok(());
        }
        if self.saved_at.is_some_and(|s| s > self.done.len()) {
            self.saved_at = None;
        }
        self.done.push(edit);
        if self.done.len() > MAX_UNDO {
            self.done.remove(0);
            self.saved_at = self.saved_at.and_then(|s| s.checked_sub(1));
        }
        Ok(())
    }

    /// Undoes the last edit. Returns its label, or `None` if there is nothing to undo.
    pub fn undo(&mut self, p: &mut Project) -> Result<Option<&'static str>, EditError> {
        let Some(mut edit) = self.done.pop() else {
            return Ok(None);
        };
        let label = edit.label();
        let before = Before::of(p);
        if let Err(e) = edit.revert(p) {
            // Keep the step: the project is unchanged (batches roll back).
            self.done.push(edit);
            return Err(e);
        }
        follow(p, &before);
        self.undone.push(edit);
        Ok(Some(label))
    }

    /// Redoes the last undone edit.
    pub fn redo(&mut self, p: &mut Project) -> Result<Option<&'static str>, EditError> {
        let Some(mut edit) = self.undone.pop() else {
            return Ok(None);
        };
        let label = edit.label();
        let before = Before::of(p);
        if let Err(e) = edit.apply(p) {
            self.undone.push(edit);
            return Err(e);
        }
        follow(p, &before);
        self.done.push(edit);
        Ok(Some(label))
    }

    /// Label of the edit [`Self::undo`] would undo.
    pub fn undo_label(&self) -> Option<&'static str> {
        self.done.last().map(Edit::label)
    }

    /// Label of the edit [`Self::redo`] would redo.
    pub fn redo_label(&self) -> Option<&'static str> {
        self.undone.last().map(Edit::label)
    }

    /// Labels of the steps that can be undone (oldest first) and of those that can be
    /// redone (next redo first).
    pub fn history(&self) -> (Vec<&'static str>, Vec<&'static str>) {
        (
            self.done.iter().map(Edit::label).collect(),
            self.undone.iter().rev().map(Edit::label).collect(),
        )
    }

    /// Undoes or redoes until `steps` edits are applied (clamped to the history). Stops at
    /// the first edit that fails.
    pub fn jump_to(&mut self, p: &mut Project, steps: usize) -> Result<(), EditError> {
        while self.done.len() > steps {
            if self.undo(p)?.is_none() {
                break;
            }
        }
        while self.done.len() < steps {
            if self.redo(p)?.is_none() {
                break;
            }
        }
        Ok(())
    }

    /// Remember the current state as saved.
    pub fn mark_saved(&mut self) {
        self.saved_at = Some(self.done.len());
    }

    /// `true` if the project differs from the last saved state.
    pub fn is_dirty(&self) -> bool {
        self.saved_at != Some(self.done.len())
    }
}
