//! Linked clips: copies that share their content ([`crate::MidiClip::link`]). Each copy keeps
//! its own full content, so everything that reads clips works as with any other clip; a
//! changed copy is written to the others by [`Edit::ReplaceClip`], the one way clips change.
//!
//! Shared: notes and controllers; audio file, offset, warp, gain and envelope. Every copy
//! has its own place, length, fades and mute.

use musiton_core::ids::{ClipId, LinkId, TrackId};
use std::collections::{HashMap, HashSet};

use crate::{clip_edit, AudioClip, Clip, Edit, MidiClip, Project};

/// Whether two clips have the same shared content.
pub fn same_content(a: &Clip, b: &Clip) -> bool {
    match (a, b) {
        (Clip::Midi(a), Clip::Midi(b)) => a.notes == b.notes && a.cc == b.cc,
        (Clip::Audio(a), Clip::Audio(b)) => {
            (a.asset, a.source_offset, a.gain_db, &a.warp)
                == (b.asset, b.source_offset, b.gain_db, &b.warp)
                && (a.decay, a.sustain_db) == (b.decay, b.sustain_db)
        }
        _ => false,
    }
}

/// Gives `to` the shared content of `from` (clips of the same kind).
fn copy_content(from: &Clip, to: &mut Clip) {
    match (from, to) {
        (Clip::Midi(from), Clip::Midi(to)) => {
            to.notes.clone_from(&from.notes);
            to.cc.clone_from(&from.cc);
        }
        (Clip::Audio(from), Clip::Audio(to)) => {
            to.asset = from.asset;
            to.source_offset = from.source_offset;
            to.gain_db = from.gain_db;
            to.decay = from.decay;
            to.sustain_db = from.sustain_db;
            to.warp.clone_from(&from.warp);
        }
        _ => {}
    }
}

/// All clips with `link`, with their tracks.
pub fn members(p: &Project, link: LinkId) -> impl Iterator<Item = (TrackId, &Clip)> {
    let clips = p
        .tracks
        .iter()
        .flat_map(|t| t.clips.iter().map(|c| (t.id, c)));
    clips.filter(move |(_, c)| c.link() == Some(link))
}

/// Whether `clip` is linked to at least one other clip.
pub fn is_linked(p: &Project, clip: &Clip) -> bool {
    clip.link()
        .is_some_and(|l| members(p, l).any(|(_, c)| c.id() != clip.id()))
}

/// The links that hold more than one clip together.
pub fn active(p: &Project) -> HashSet<LinkId> {
    let mut seen = HashSet::new();
    let clips = p.tracks.iter().flat_map(|t| &t.clips);
    let links = clips.filter_map(Clip::link);
    links.filter(|l| !seen.insert(*l)).collect()
}

/// Writes the content of clip `id` to the clips linked to it.
pub(crate) fn update_copies(p: &mut Project, track: TrackId, id: ClipId) {
    let changed = p
        .track(track)
        .and_then(|t| t.clips.iter().find(|c| c.id() == id));
    let Some(changed) = changed.cloned() else {
        return;
    };
    let clips = p.tracks.iter_mut().flat_map(|t| &mut t.clips);
    for c in clips.filter(|c| c.link() == changed.link() && c.id() != id) {
        copy_content(&changed, c);
    }
}

/// Unlinks `clip`, which comes into the project or into another group, when the clips with
/// its link have other content by now (an old copy from the clipboard).
pub(crate) fn check(p: &Project, clip: &mut Clip) {
    let Some(link) = clip.link() else {
        return;
    };
    let id = clip.id();
    if members(p, link).any(|(_, c)| c.id() != id && !same_content(c, clip)) {
        clip.set_link(None);
    }
}

/// Unlinks clips that do not have the content of the first clip with their link (a file
/// changed by another program).
pub(crate) fn repair(p: &mut Project) {
    let mut first: HashMap<LinkId, Clip> = HashMap::new();
    for c in p.tracks.iter_mut().flat_map(|t| &mut t.clips) {
        let Some(link) = c.link() else { continue };
        let leader = first.entry(link).or_insert_with(|| c.clone());
        if !same_content(leader, c) {
            c.set_link(None);
        }
    }
}

/// Links that copies of several clips get: clips that were linked among each other stay so,
/// apart from the ones they were copied from.
#[derive(Default)]
pub(crate) struct FreshLinks(HashMap<LinkId, LinkId>);

impl FreshLinks {
    /// The link for a copy of a clip with link `old`.
    pub(crate) fn of(&mut self, p: &mut Project, old: Option<LinkId>) -> Option<LinkId> {
        old.map(|old| *self.0.entry(old).or_insert_with(|| LinkId(p.alloc_id())))
    }
}

/// The edits that add linked copies of `clips` to the tracks named with them, changed by
/// `place` (position, length), and the ids of the copies. They get the content the clips
/// have in the song now, also when `clips` are older (clipboard). A clip that is gone from
/// the song is copied as it was, linked to the clips it was linked to, if there are any.
pub fn linked_copies(
    p: &mut Project,
    clips: &[(TrackId, Clip)],
    mut place: impl FnMut(&mut Clip),
) -> (Vec<Edit>, Vec<ClipId>) {
    let mut edits = Vec::new();
    let mut ids = Vec::new();
    // Clips linked by an edit of this list.
    let mut linked: HashMap<ClipId, LinkId> = HashMap::new();
    for (track, clip) in clips {
        let mut all = p
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter().map(|c| (t.id, c)));
        let original = all.find(|(_, c)| c.id() == clip.id());
        let source = original.or_else(|| members(p, clip.link()?).next());
        let source = source.map(|(t, c)| (t, c.clone()));
        let mut copy = clip.clone();
        copy.set_id(ClipId(p.alloc_id()));
        if let Some((on, mut source)) = source {
            copy_content(&source, &mut copy);
            let known = source.link().or_else(|| linked.get(&source.id()).copied());
            let link = known.unwrap_or_else(|| {
                let link = LinkId(p.alloc_id());
                linked.insert(source.id(), link);
                source.set_link(Some(link));
                edits.push(Edit::ReplaceClip {
                    track: on,
                    clip: source,
                });
                link
            });
            copy.set_link(Some(link));
        }
        place(&mut copy);
        ids.push(copy.id());
        edits.push(Edit::AddClip {
            track: *track,
            clip: Some(copy),
        });
    }
    (edits, ids)
}

/// The edits that make those of `clips` that have linked copies independent of them.
pub fn unlink(p: &Project, clips: &[(TrackId, Clip)]) -> Vec<Edit> {
    let active = active(p);
    let linked = clips.iter();
    let linked = linked.filter(|(_, c)| c.link().is_some_and(|l| active.contains(&l)));
    linked
        .map(|(track, c)| {
            let mut clip = c.clone();
            clip.set_link(None);
            Edit::ReplaceClip {
                track: *track,
                clip,
            }
        })
        .collect()
}

/// The edits that warp clip `a` and the clips linked to it at file tempo `bpm` (`None` =
/// off, see [`clip_edit::with_warp`]): each keeps the audio it covers.
pub fn warp(p: &Project, track: TrackId, a: &AudioClip, bpm: Option<f64>) -> Vec<Edit> {
    let sr = f64::from(p.sample_rate);
    let edit = |track: TrackId, a: &AudioClip| Edit::ReplaceClip {
        track,
        clip: Clip::Audio(clip_edit::with_warp(a, bpm, &p.tempo, sr)),
    };
    let others = a.link.into_iter().flat_map(|l| members(p, l));
    let others = others.filter_map(|(t, c)| match c {
        Clip::Audio(c) if c.id != a.id => Some(edit(t, c)),
        _ => None,
    });
    std::iter::once(edit(track, a)).chain(others).collect()
}

/// Puts the notes of `old` that lie behind its end back into `new`, which was made from
/// scratch for the same clip: longer copies play them.
pub fn keep_hidden_notes(old: &MidiClip, new: &mut MidiClip) {
    if old.link.is_some() {
        let hidden = old.notes.iter().filter(|n| n.start >= new.length);
        new.notes.extend(hidden);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Note, Track, UndoStack, Warp};
    use musiton_core::Tick;

    fn note(pitch: u8) -> Note {
        Note {
            pitch,
            velocity: 100,
            start: Tick(0),
            length: Tick(240),
            channel: 0,
            lyric: Default::default(),
            bend: Default::default(),
            skip: 0,
            shade: Default::default(),
        }
    }

    fn song() -> Project {
        let mut p = Project::default();
        let midi = MidiClip {
            id: ClipId(p.alloc_id()),
            length: Tick(3840),
            notes: vec![note(60)],
            ..MidiClip::default()
        };
        let audio = AudioClip {
            id: ClipId(p.alloc_id()),
            length: Tick(3840),
            ..AudioClip::default()
        };
        let id = TrackId(p.alloc_id());
        p.tracks.push(Track {
            id,
            clips: vec![Clip::Midi(midi), Clip::Audio(audio)],
            ..Track::default()
        });
        p
    }

    /// Adds a linked copy of clip `i` of the only track, one bar later per clip.
    fn copy(p: &mut Project, u: &mut UndoStack, i: usize) -> usize {
        let t = p.tracks[0].id;
        let clip = p.tracks[0].clips[i].clone();
        let at = Tick(3840 * p.tracks[0].clips.len() as i64);
        let (edits, _) = linked_copies(p, &[(t, clip)], |c| c.set_start(at));
        u.perform(p, Edit::Batch(edits), false).unwrap();
        p.tracks[0].clips.len() - 1
    }

    fn change(p: &mut Project, u: &mut UndoStack, i: usize, f: impl FnOnce(&mut Clip)) {
        let mut clip = p.tracks[0].clips[i].clone();
        f(&mut clip);
        let track = p.tracks[0].id;
        u.perform(p, Edit::ReplaceClip { track, clip }, false)
            .unwrap();
    }

    fn pitches(p: &Project) -> Vec<u8> {
        let clips = p.tracks[0].clips.iter();
        clips
            .filter_map(|c| match c {
                Clip::Midi(m) => m.notes.first().map(|n| n.pitch),
                Clip::Audio(_) => None,
            })
            .collect()
    }

    fn set_pitch(pitch: u8) -> impl FnOnce(&mut Clip) {
        move |c| {
            if let Clip::Midi(m) = c {
                m.notes[0].pitch = pitch;
            }
        }
    }

    #[test]
    fn a_change_reaches_all_linked_copies_and_undo_takes_it_back() {
        let mut p = song();
        let mut u = UndoStack::new();
        let a = copy(&mut p, &mut u, 0);
        let b = copy(&mut p, &mut u, a);
        assert!(is_linked(&p, &p.tracks[0].clips[0]));
        assert_eq!(active(&p).len(), 1);
        let before = p.clone();
        change(&mut p, &mut u, b, set_pitch(67));
        assert_eq!(pitches(&p), [67, 67, 67]);
        u.undo(&mut p).unwrap();
        assert_eq!(p, before);
        u.redo(&mut p).unwrap();
        // The length is each copy's own.
        change(&mut p, &mut u, a, |c| {
            if let Clip::Midi(m) = c {
                m.length = Tick(960);
            }
        });
        let lengths: Vec<i64> = p.tracks[0].clips.iter().map(|c| c.length().0).collect();
        assert_eq!(lengths, [3840, 3840, 960, 3840]);
        // An unlinked one goes its own way.
        let edits = unlink(&p, &[(p.tracks[0].id, p.tracks[0].clips[a].clone())]);
        u.perform(&mut p, Edit::Batch(edits), false).unwrap();
        change(&mut p, &mut u, a, set_pitch(50));
        change(&mut p, &mut u, 0, set_pitch(51));
        assert_eq!(pitches(&p), [51, 50, 51]);
    }

    #[test]
    fn an_old_copy_from_the_clipboard_gets_the_content_of_now() {
        let mut p = song();
        let mut u = UndoStack::new();
        copy(&mut p, &mut u, 0);
        let old = p.tracks[0].clips[0].clone();
        change(&mut p, &mut u, 0, set_pitch(72));
        let t = p.tracks[0].id;
        let (edits, ids) = linked_copies(&mut p, &[(t, old.clone())], |_| {});
        u.perform(&mut p, Edit::Batch(edits), false).unwrap();
        assert_eq!(pitches(&p), [72, 72, 72]);
        let pasted = p.tracks[0].clips.iter().find(|c| c.id() == ids[0]);
        assert_eq!(pasted.unwrap().link(), old.link());
        // Also when the clip itself was cut and only its copies are there.
        let removed = None;
        let clip = old.id();
        let cut = Edit::RemoveClip {
            track: t,
            clip,
            removed,
        };
        u.perform(&mut p, cut, false).unwrap();
        let (edits, _) = linked_copies(&mut p, &[(t, old.clone())], |_| {});
        u.perform(&mut p, Edit::Batch(edits), false).unwrap();
        assert_eq!(pitches(&p), [72, 72, 72]);
        // Put in with its old content and link, it is independent.
        let mut stale = old.clone();
        stale.set_id(ClipId(999));
        stale.set_link(old.link());
        let clip = Some(stale);
        u.perform(&mut p, Edit::AddClip { track: t, clip }, false)
            .unwrap();
        assert_eq!(p.tracks[0].clips.last().unwrap().link(), None);
        assert_eq!(pitches(&p), [72, 72, 72, 60]);
    }

    #[test]
    fn a_clip_without_copies_is_not_unlinked() {
        let mut p = song();
        p.tracks[0].clips[0].set_link(Some(LinkId(77)));
        let clip = (p.tracks[0].id, p.tracks[0].clips[0].clone());
        assert!(unlink(&p, &[clip]).is_empty());
    }

    #[test]
    fn unlinking_never_joins_the_undo_step_of_a_change() {
        let mut p = song();
        let mut u = UndoStack::new();
        copy(&mut p, &mut u, 0);
        let before = p.clone();
        let track = p.tracks[0].id;
        for (pitch, linked) in [(61, true), (62, true), (63, false)] {
            let mut clip = p.tracks[0].clips[0].clone();
            set_pitch(pitch)(&mut clip);
            if !linked {
                clip.set_link(None);
            }
            u.perform(&mut p, Edit::ReplaceClip { track, clip }, true)
                .unwrap();
        }
        assert_eq!(pitches(&p), [63, 62]);
        // Nor does a change after it join the unlinking.
        let mut clip = p.tracks[0].clips[0].clone();
        set_pitch(64)(&mut clip);
        u.perform(&mut p, Edit::ReplaceClip { track, clip }, true)
            .unwrap();
        u.undo(&mut p).unwrap();
        assert_eq!(pitches(&p), [63, 62]);
        u.undo(&mut p).unwrap();
        assert_eq!(pitches(&p), [62, 62]);
        u.undo(&mut p).unwrap();
        assert_eq!(p, before);
    }

    #[test]
    fn warping_keeps_the_audio_each_copy_covers() {
        let mut p = song();
        let mut u = UndoStack::new();
        let short = copy(&mut p, &mut u, 1);
        change(&mut p, &mut u, short, |c| {
            if let Clip::Audio(a) = c {
                a.length = Tick(1920);
            }
        });
        let before = p.clone();
        let track = p.tracks[0].id;
        for (bpm, merge) in [(100.0, false), (60.0, true)] {
            let Clip::Audio(a) = p.tracks[0].clips[1].clone() else {
                panic!("audio");
            };
            let edits = warp(&p, track, &a, Some(bpm));
            u.perform(&mut p, Edit::Batch(edits), merge).unwrap();
        }
        let state: Vec<_> = p.tracks[0].clips.iter().skip(1).collect();
        let lengths: Vec<i64> = state.iter().map(|c| c.length().0).collect();
        assert_eq!(lengths, [1920, 960], "half the tempo of the song");
        for c in state {
            assert!(matches!(c, Clip::Audio(a) if a.warp == Some(Warp::new(60.0))));
        }
        u.undo(&mut p).unwrap();
        assert_eq!(p, before);
    }

    #[test]
    fn a_key_change_unlinks_only_clips_that_become_different() {
        use musiton_core::scale::KeyMark;
        let key = |bar: i64, root| KeyMark {
            tick: Tick(bar * 3840),
            root,
            scale: 0,
        };
        let mut p = song();
        p.tracks[0].kind = crate::TrackKind::Instrument;
        p.keys = vec![key(0, 0)].into();
        let mut u = UndoStack::new();
        // Clips in bars 1, 3 and 4 (bar 2 is the audio clip's place in the list).
        copy(&mut p, &mut u, 0);
        copy(&mut p, &mut u, 0);
        let before = p.clone();
        // D from the start, E from bar 4 on.
        let edits = crate::keys::transpose_edits(&p, &vec![key(0, 2), key(3, 4)].into());
        u.perform(&mut p, Edit::Batch(edits), false).unwrap();
        assert_eq!(pitches(&p), [62, 62, 64]);
        let clips = &p.tracks[0].clips;
        let linked: Vec<bool> = clips.iter().map(|c| is_linked(&p, c)).collect();
        assert_eq!(linked, [true, false, true, false]);
        u.undo(&mut p).unwrap();
        assert_eq!(p, before);
    }

    #[test]
    fn a_key_change_keeps_the_biggest_group_and_ignores_silent_notes() {
        use musiton_core::scale::KeyMark;
        let key = |bar: i64, root| KeyMark {
            tick: Tick(bar * 3840),
            root,
            scale: 0,
        };
        let mut p = song();
        p.tracks[0].kind = crate::TrackKind::Instrument;
        p.tracks[0].clips.remove(1);
        p.keys = vec![key(0, 0)].into();
        if let Clip::Midi(m) = &mut p.tracks[0].clips[0] {
            m.notes.push(Note {
                start: Tick(1920),
                ..note(64)
            });
        }
        let mut u = UndoStack::new();
        for _ in 0..3 {
            copy(&mut p, &mut u, 0);
        }
        // Clip 2 ends in the middle of its bar; the new key starts there, in its silent part.
        change(&mut p, &mut u, 1, |c| {
            if let Clip::Midi(m) = c {
                m.length = Tick(1920);
            }
        });
        let half = KeyMark {
            tick: Tick(3840 + 1920),
            ..key(0, 0)
        };
        let new = vec![key(0, 2), half, key(2, 2)].into();
        let edits = crate::keys::transpose_edits(&p, &new);
        u.perform(&mut p, Edit::Batch(edits), false).unwrap();
        assert_eq!(pitches(&p), [62; 4]);
        assert!(p.tracks[0].clips.iter().all(|c| is_linked(&p, c)));
        // One clip before the change, three after it: the three stay together.
        let new = vec![key(0, 2), key(1, 4)].into();
        let edits = crate::keys::transpose_edits(&p, &new);
        u.perform(&mut p, Edit::Batch(edits), false).unwrap();
        let clips = &p.tracks[0].clips;
        let linked: Vec<bool> = clips.iter().map(|c| is_linked(&p, c)).collect();
        assert_eq!(linked, [false, true, true, true]);
    }

    #[test]
    fn copies_of_tracks_and_time_are_linked_among_each_other_only() {
        let mut p = song();
        let mut u = UndoStack::new();
        copy(&mut p, &mut u, 0);
        let track = p.tracks[0].id;
        let old = p.tracks[0].clips[0].link();
        let (copy, _) = p.duplicate_track(track).unwrap();
        let links: Vec<_> = copy.clips.iter().map(Clip::link).collect();
        assert!(links[0].is_some() && links[0] != old);
        assert_eq!((links[1], links[2]), (None, links[0]));

        let longer = crate::time_edit::duplicate_time(&p, Tick(0), Tick(3 * 3840), &|_| 48_000.0);
        let counts: Vec<usize> = active(&longer)
            .into_iter()
            .map(|l| members(&longer, l).count())
            .collect();
        assert_eq!(counts, [2, 2]);
    }

    #[test]
    fn notes_behind_the_end_of_a_short_copy_stay() {
        let old = MidiClip {
            length: Tick(960),
            notes: vec![
                note(60),
                Note {
                    start: Tick(960),
                    ..note(64)
                },
            ],
            link: Some(LinkId(1)),
            ..MidiClip::default()
        };
        let mut new = MidiClip {
            notes: vec![note(72)],
            ..old.clone()
        };
        keep_hidden_notes(&old, &mut new);
        assert_eq!(
            new.notes.iter().map(|n| n.pitch).collect::<Vec<_>>(),
            [72, 64]
        );
    }
}
