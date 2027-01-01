//! Undo/redo and save/load round trips.

use musiton_core::ids::{AssetId, ClipId, DeviceId, LinkId, MarkerId, TrackId};
use musiton_core::scale::KeyMark;
use musiton_core::{SamplePos, TempoMap, TempoPoint, Tick, TimeSig};
use musiton_project::snap::Snap;
use musiton_project::{
    clip_edit, links, load, project_dir_for, save, time_edit, AudioClip, ChannelStrip, Clip,
    DeviceSlot, Edit, Marker, MidiClip, Note, Project, ProjectError, Track, TrackKind, UndoStack,
};
use proptest::prelude::*;

/// A random user action; turned into an [`Edit`] against the current project.
#[derive(Debug, Clone)]
enum Op {
    AddTrack(usize, u8),
    RemoveTrack(usize),
    MoveTrack(usize, usize),
    Rename(usize, String),
    Color(usize, [u8; 3]),
    Strip(Option<usize>, f32, f32, bool, bool),
    AddAudioClip(usize, i64, i64),
    AddMidiClip(usize, i64, Vec<(u8, u8, i64, i64)>),
    RemoveClip(usize, usize),
    MoveClip(usize, usize, i64),
    Tempo(Vec<(i64, f64)>),
    TimeSig(u8, u8),
    Loop(Option<(i64, i64)>),
    AddMarker(i64, String),
    RemoveMarker(usize),
    TrimClip(usize, usize, i64, f32),
    ClipToTrack(usize, usize, usize),
    AddAsset(String),
    BatchMove(usize, i64),
    MidiEffects(usize, Vec<(bool, u64, f32)>),
    MidiEffectParam(usize, usize, u64, Option<f32>),
    Keys(Vec<(i64, u8, u8)>),
    LinkedCopy(usize, usize, usize, i64),
    Content(usize, usize, u8),
    Unlink(usize, usize),
    /// An old copy with its link comes back with other content.
    StaleCopy(usize, usize, u8),
    SplitClip(usize, usize, i64),
    TrimStart(usize, usize, i64),
    DuplicateTrack(usize),
    InsertTime(i64, i64),
    DuplicateTime(i64, i64),
}

fn op() -> impl Strategy<Value = Op> {
    let i = 0usize..8;
    prop_oneof![
        (i.clone(), 0u8..4).prop_map(|(a, k)| Op::AddTrack(a, k)),
        i.clone().prop_map(Op::RemoveTrack),
        (i.clone(), i.clone()).prop_map(|(a, b)| Op::MoveTrack(a, b)),
        (i.clone(), "[a-zA-Z ]{0,12}").prop_map(|(a, n)| Op::Rename(a, n)),
        (i.clone(), any::<[u8; 3]>()).prop_map(|(a, c)| Op::Color(a, c)),
        (
            proptest::option::of(i.clone()),
            -60.0f32..6.0,
            -1.0f32..1.0,
            any::<bool>(),
            any::<bool>()
        )
            .prop_map(|(t, g, p, m, s)| Op::Strip(t, g, p, m, s)),
        (i.clone(), 0i64..100_000, 1i64..50_000).prop_map(|(t, s, l)| Op::AddAudioClip(t, s, l)),
        (
            i.clone(),
            0i64..100_000,
            prop::collection::vec((0u8..128, 1u8..128, 0i64..3840, 1i64..960), 0..6)
        )
            .prop_map(|(t, s, n)| Op::AddMidiClip(t, s, n)),
        (i.clone(), i.clone()).prop_map(|(t, c)| Op::RemoveClip(t, c)),
        (i.clone(), i.clone(), 0i64..100_000).prop_map(|(t, c, s)| Op::MoveClip(t, c, s)),
        prop::collection::vec((0i64..50_000, 20.0f64..300.0), 0..4).prop_map(Op::Tempo),
        (1u8..16, 0u8..5).prop_map(|(n, d)| Op::TimeSig(n, 1 << d)),
        proptest::option::of((0i64..10_000, 1i64..10_000)).prop_map(Op::Loop),
        (0i64..100_000, "[a-z]{1,8}").prop_map(|(t, n)| Op::AddMarker(t, n)),
        i.clone().prop_map(Op::RemoveMarker),
        (i.clone(), i.clone(), 0i64..5000, -24.0f32..6.0)
            .prop_map(|(t, c, d, g)| Op::TrimClip(t, c, d, g)),
        (i.clone(), i.clone(), i.clone()).prop_map(|(a, c, b)| Op::ClipToTrack(a, c, b)),
        "[a-z]{1,8}".prop_map(Op::AddAsset),
        (i.clone(), 0i64..10_000).prop_map(|(t, d)| Op::BatchMove(t, d)),
        (
            i.clone(),
            prop::collection::vec((any::<bool>(), 0u64..8, 0.0f32..1.0), 0..4)
        )
            .prop_map(|(t, fx)| Op::MidiEffects(t, fx)),
        (i.clone(), i.clone(), i.clone(), 0i64..100_000)
            .prop_map(|(t, c, to, s)| Op::LinkedCopy(t, c, to, s)),
        (i.clone(), i.clone(), i.clone(), 0i64..100_000)
            .prop_map(|(t, c, to, s)| Op::LinkedCopy(t, c, to, s)),
        (i.clone(), i.clone(), 0u8..128).prop_map(|(t, c, v)| Op::Content(t, c, v)),
        (i.clone(), i.clone(), 0u8..128).prop_map(|(t, c, v)| Op::Content(t, c, v)),
        (i.clone(), i.clone()).prop_map(|(t, c)| Op::Unlink(t, c)),
        (i.clone(), i.clone(), 0u8..128).prop_map(|(t, c, v)| Op::StaleCopy(t, c, v)),
        (i.clone(), i.clone(), 0i64..4000).prop_map(|(t, c, d)| Op::SplitClip(t, c, d)),
        (i.clone(), i.clone(), 0i64..4000).prop_map(|(t, c, d)| Op::TrimStart(t, c, d)),
        i.clone().prop_map(Op::DuplicateTrack),
        (0i64..100_000, 1i64..5000).prop_map(|(a, l)| Op::InsertTime(a, l)),
        (0i64..100_000, 1i64..20_000).prop_map(|(a, l)| Op::DuplicateTime(a, l)),
        (i.clone(), i, 0u64..8, proptest::option::of(0.0f32..1.0))
            .prop_map(|(t, d, k, v)| Op::MidiEffectParam(t, d, k, v)),
        prop::collection::vec((0i64..50_000, 0u8..12, 0u8..10), 0..4).prop_map(Op::Keys),
    ]
}

fn track_id(p: &Project, i: usize) -> Option<TrackId> {
    (!p.tracks.is_empty()).then(|| p.tracks[i % p.tracks.len()].id)
}

fn clip_id(p: &Project, t: TrackId, c: usize) -> Option<ClipId> {
    let clips = &p.track(t)?.clips;
    (!clips.is_empty()).then(|| clips[c % clips.len()].id())
}

fn clip_at(p: &Project, t: usize, c: usize) -> Option<(TrackId, Clip)> {
    let track = track_id(p, t)?;
    let id = clip_id(p, track, c)?;
    let clip = p.track(track)?.clips.iter().find(|x| x.id() == id)?;
    Some((track, clip.clone()))
}

/// Changes what linked clips share.
fn change_content(clip: &mut Clip, value: u8) {
    match clip {
        Clip::Audio(a) => a.gain_db = -f32::from(value),
        Clip::Midi(m) => m.notes.push(Note {
            pitch: value,
            velocity: 1,
            start: Tick(i64::from(value)),
            length: Tick(1),
            channel: 0,
            lyric: Default::default(),
            bend: Default::default(),
            skip: 0,
            shade: Default::default(),
        }),
    }
}

/// Linked clips always have the same content.
fn in_sync(p: &Project) -> bool {
    p.tracks.iter().flat_map(|t| &t.clips).all(|a| {
        a.link()
            .is_none_or(|l| links::members(p, l).all(|(_, b)| links::same_content(a, b)))
    })
}

/// Builds an edit for `op`, or `None` if it doesn't apply (e.g. no tracks yet).
fn to_edit(p: &mut Project, op: Op) -> Option<Edit> {
    Some(match op {
        Op::LinkedCopy(t, c, to, start) => {
            let clip = clip_at(p, t, c)?;
            let to = track_id(p, to)?;
            let copy = [(to, clip.1)];
            let (edits, _) = links::linked_copies(p, &copy, |c| c.set_start(Tick(start)));
            Edit::Batch(edits)
        }
        Op::Content(t, c, value) => {
            let (track, mut clip) = clip_at(p, t, c)?;
            change_content(&mut clip, value);
            Edit::ReplaceClip { track, clip }
        }
        Op::Unlink(t, c) => {
            let clips = [clip_at(p, t, c)?];
            Edit::Batch(links::unlink(p, &clips))
        }
        Op::StaleCopy(t, c, value) => {
            let (track, mut clip) = clip_at(p, t, c)?;
            let link = clip.link();
            clip.set_id(ClipId(p.alloc_id()));
            clip.set_link(link);
            change_content(&mut clip, value);
            let clip = Some(clip);
            Edit::AddClip { track, clip }
        }
        Op::SplitClip(t, c, d) => {
            let (track, clip) = clip_at(p, t, c)?;
            let at = Tick(clip.start().0 + d);
            let id = ClipId(p.alloc_id());
            let (left, right) = clip_edit::split(&clip, at, id, &p.tempo, 48_000.0)?;
            Edit::Batch(vec![
                Edit::ReplaceClip { track, clip: left },
                Edit::AddClip {
                    track,
                    clip: Some(right),
                },
            ])
        }
        Op::TrimStart(t, c, d) => {
            let (track, clip) = clip_at(p, t, c)?;
            let (snap, meter) = (Snap::Off, p.meter());
            let clip = clip_edit::trimmed_start(&clip, d as f64, snap, &meter, &p.tempo, 48_000.0);
            Edit::ReplaceClip { track, clip }
        }
        Op::DuplicateTrack(t) => {
            let id = track_id(p, t)?;
            let index = p.track_index(id)?;
            let (copy, _) = p.duplicate_track(id)?;
            let track = Some(copy);
            Edit::AddTrack { index, track }
        }
        Op::InsertTime(at, len) => {
            Edit::ReplaceProject(Box::new(time_edit::insert_time(p, Tick(at), len, &|_| {
                48_000.0
            })))
        }
        Op::DuplicateTime(from, len) => Edit::ReplaceProject(Box::new(time_edit::duplicate_time(
            p,
            Tick(from),
            Tick(from + len),
            &|_| 48_000.0,
        ))),
        Op::Keys(marks) => {
            let marks = marks.into_iter().map(|(t, root, scale)| KeyMark {
                tick: Tick(t),
                root,
                scale,
            });
            Edit::SetKeys(marks.collect::<Vec<_>>().into())
        }
        Op::AddTrack(i, k) => {
            let id = TrackId(p.alloc_id());
            let kind = [
                TrackKind::Audio,
                TrackKind::Instrument,
                TrackKind::Bus,
                TrackKind::Folder,
            ][k as usize % 4];
            Edit::AddTrack {
                index: i % (p.tracks.len() + 1),
                track: Some(Track {
                    id,
                    name: format!("Track {}", id.0),
                    kind,
                    ..Track::default()
                }),
            }
        }
        Op::RemoveTrack(i) => Edit::RemoveTrack {
            id: track_id(p, i)?,
            removed: None,
        },
        Op::MoveTrack(a, b) => {
            let n = p.tracks.len();
            (n > 0).then_some(())?;
            Edit::MoveTrack {
                from: a % n,
                to: b % n,
            }
        }
        Op::Rename(i, name) => Edit::RenameTrack {
            id: track_id(p, i)?,
            name,
        },
        Op::Color(i, color) => Edit::SetTrackColor {
            id: track_id(p, i)?,
            color,
        },
        Op::Strip(t, gain_db, pan, mute, solo) => Edit::SetStrip {
            track: match t {
                Some(i) => Some(track_id(p, i)?),
                None => None,
            },
            strip: ChannelStrip {
                gain_db,
                pan,
                mute,
                solo,
                ..ChannelStrip::default()
            },
        },
        Op::AddAudioClip(t, start, length) => {
            let track = track_id(p, t)?;
            Edit::AddClip {
                track,
                clip: Some(Clip::Audio(AudioClip {
                    id: ClipId(p.alloc_id()),
                    asset: AssetId(1),
                    start: Tick(start),
                    length: Tick(length),
                    source_offset: SamplePos(start as u64),
                    gain_db: -3.5,
                    fade_in: Tick(10),
                    fade_out: Tick(20),
                    decay: Tick(0),
                    sustain_db: 0.0,
                    muted: false,
                    warp: None,
                    link: None,
                })),
            }
        }
        Op::AddMidiClip(t, start, notes) => {
            let track = track_id(p, t)?;
            Edit::AddClip {
                track,
                clip: Some(Clip::Midi(MidiClip {
                    id: ClipId(p.alloc_id()),
                    start: Tick(start),
                    length: Tick(3840),
                    notes: notes
                        .into_iter()
                        .map(|(pitch, velocity, s, l)| Note {
                            pitch,
                            velocity,
                            start: Tick(s),
                            length: Tick(l),
                            channel: 0,
                            lyric: Default::default(),
                            bend: Default::default(),
                            skip: 0,
                            shade: Default::default(),
                        })
                        .collect(),
                    cc: Vec::new(),
                    link: None,
                    accompany: None,
                })),
            }
        }
        Op::RemoveClip(t, c) => {
            let track = track_id(p, t)?;
            Edit::RemoveClip {
                track,
                clip: clip_id(p, track, c)?,
                removed: None,
            }
        }
        Op::MoveClip(t, c, start) => {
            let track = track_id(p, t)?;
            Edit::MoveClip {
                track,
                clip: clip_id(p, track, c)?,
                start: Tick(start),
            }
        }
        Op::Tempo(points) => Edit::SetTempo(TempoMap::from_points(
            points
                .into_iter()
                .map(|(t, bpm)| TempoPoint::step(Tick(t), bpm))
                .collect(),
        )),
        Op::TimeSig(n, d) => Edit::SetTimeSig(TimeSig::new(n, d)),
        Op::Loop(r) => Edit::SetLoop(r.map(|(a, l)| (Tick(a), Tick(a + l)))),
        Op::AddMarker(t, name) => Edit::AddMarker(Some(Marker {
            id: MarkerId(p.alloc_id()),
            tick: Tick(t),
            name,
        })),
        Op::TrimClip(t, c, d, g) => {
            let track = track_id(p, t)?;
            let id = clip_id(p, track, c)?;
            let mut clip = p.track(track)?.clips.iter().find(|x| x.id() == id)?.clone();
            match &mut clip {
                Clip::Audio(a) => {
                    a.start = Tick(a.start.0 + d);
                    a.source_offset = SamplePos(a.source_offset.0 + d as u64);
                    a.gain_db = g;
                }
                Clip::Midi(m) => m.length = Tick(m.length.0 + d),
            }
            Edit::ReplaceClip { track, clip }
        }
        Op::ClipToTrack(a, c, b) => {
            let from = track_id(p, a)?;
            Edit::MoveClipToTrack {
                clip: clip_id(p, from, c)?,
                from,
                to: track_id(p, b)?,
                index: None,
            }
        }
        Op::AddAsset(name) => Edit::AddAsset(Some(musiton_project::Asset {
            id: AssetId(p.alloc_id()),
            file: format!("audio/{name}.wav"),
        })),
        Op::BatchMove(t, d) => {
            let track = track_id(p, t)?;
            let edits: Vec<Edit> = p
                .track(track)?
                .clips
                .iter()
                .map(|c| Edit::MoveClip {
                    track,
                    clip: c.id(),
                    start: Tick(c.start().0 + d),
                })
                .collect();
            (!edits.is_empty()).then_some(())?;
            Edit::Batch(edits)
        }
        Op::MidiEffects(t, fx) => {
            let track = track_id(p, t)?;
            let devices = fx
                .into_iter()
                .map(|(bypass, param, value)| {
                    let mut d = DeviceSlot::builtin(DeviceId(p.alloc_id()), "arp");
                    d.bypass = bypass;
                    d.set_param(param, Some(value));
                    d
                })
                .collect();
            Edit::SetMidiEffects { track, devices }
        }
        Op::MidiEffectParam(t, d, param, value) => {
            let track = track_id(p, t)?;
            let fx = &p.track(track)?.midi_effects;
            (!fx.is_empty()).then_some(())?;
            Edit::SetDeviceParam {
                track,
                device: fx[d % fx.len()].id,
                param,
                value,
            }
        }
        Op::RemoveMarker(i) => {
            let n = p.markers.len();
            (n > 0).then_some(())?;
            Edit::RemoveMarker {
                id: p.markers[i % n].id,
                removed: None,
            }
        }
    })
}

/// The id counter is not undone on purpose (ids are never reused); ignore it.
fn same_content(a: &Project, b: &Project) -> bool {
    let mut b = b.clone();
    b.next_id = a.next_id;
    *a == b
}

fn temp_dir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("musiton-proj-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn hundred_random_edits_then_undo_all_restores_original(
        ops in prop::collection::vec(op(), 100),
        merge in prop::collection::vec(any::<bool>(), 100),
    ) {
        let mut p = Project::default();
        let original = p.clone();
        let mut undo = UndoStack::new();
        let mut steps = 0;
        for (op, m) in ops.into_iter().zip(merge) {
            if let Some(edit) = to_edit(&mut p, op) {
                undo.perform(&mut p, edit, m).unwrap();
                prop_assert!(in_sync(&p));
                steps += 1;
            }
        }
        let edited = p.clone();
        prop_assert!(steps > 0);

        // Save/load round trip of the edited project.
        let dir = temp_dir(&format!("rt{}", edited.next_id));
        let path = dir.join("song.musiton");
        save(&edited, &path).unwrap();
        prop_assert_eq!(&load(&path).unwrap(), &edited);
        let _ = std::fs::remove_dir_all(&dir);

        while undo.undo(&mut p).unwrap().is_some() {
            prop_assert!(in_sync(&p));
        }
        prop_assert!(same_content(&original, &p));
        while undo.redo(&mut p).unwrap().is_some() {}
        prop_assert!(same_content(&edited, &p));
    }
}

#[test]
fn dirty_flag_follows_save_point() {
    let mut p = Project::default();
    let mut u = UndoStack::new();
    assert!(!u.is_dirty());
    u.perform(&mut p, Edit::SetTimeSig(TimeSig::new(3, 4)), false)
        .unwrap();
    assert!(u.is_dirty());
    u.mark_saved();
    assert!(!u.is_dirty());
    u.undo(&mut p).unwrap();
    assert!(u.is_dirty());
    u.redo(&mut p).unwrap();
    assert!(!u.is_dirty());
    // A merged change after saving makes the project dirty again.
    u.perform(&mut p, Edit::SetTimeSig(TimeSig::new(5, 4)), true)
        .unwrap();
    assert!(u.is_dirty());
    assert_eq!(u.undo_label(), Some("Time signature"));
    u.undo(&mut p).unwrap();
    assert_eq!(p.time_sig, TimeSig::default());
}

#[test]
fn merged_drag_is_one_undo_step() {
    let mut p = Project::default();
    let mut u = UndoStack::new();
    for bpm in [121.0, 125.0, 130.0] {
        u.perform(&mut p, Edit::SetTempo(TempoMap::constant(bpm)), true)
            .unwrap();
    }
    assert_eq!(p.tempo, TempoMap::constant(130.0));
    u.undo(&mut p).unwrap();
    assert_eq!(p.tempo, TempoMap::default());
    assert!(u.undo(&mut p).unwrap().is_none());
}

#[test]
fn failed_edit_changes_nothing() {
    let mut p = Project::default();
    let mut u = UndoStack::new();
    let before = p.clone();
    let err = u.perform(
        &mut p,
        Edit::RenameTrack {
            id: TrackId(42),
            name: "x".into(),
        },
        false,
    );
    assert!(err.is_err());
    assert_eq!(p, before);
    assert!(!u.is_dirty());
}

#[test]
fn file_layout_and_version_checks() {
    let dir = temp_dir("layout");
    let chosen = dir.join("MySong.musiton");
    let path = project_dir_for(&chosen);
    assert_eq!(path, dir.join("MySong").join("MySong.musiton"));
    // Choosing inside a folder that already has the song's name doesn't nest again.
    assert_eq!(project_dir_for(&path), path);

    save(&Project::default(), &path).unwrap();
    for sub in ["audio", "peaks", "plugins", "autosave"] {
        assert!(path.parent().unwrap().join(sub).is_dir());
    }
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("version: 1"));

    std::fs::write(&path, text.replace("version: 1", "version: 99")).unwrap();
    assert!(matches!(load(&path), Err(ProjectError::TooNew(99))));
    std::fs::write(&path, "Project(tracks: [oops").unwrap();
    assert!(matches!(load(&path), Err(ProjectError::Parse(_))));
    // Unknown fields from newer minor additions and missing fields are tolerated.
    std::fs::write(&path, "(version: 1, metronome: false, future_thing: 3)").unwrap();
    let p = load(&path).unwrap();
    assert!(!p.metronome);
    assert_eq!(p.sample_rate, 48_000);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn files_name_links_only_where_there_are_some() {
    let dir = temp_dir("links");
    let path = dir.join("song.musiton");
    let midi = |id, start| {
        Clip::Midi(MidiClip {
            id: ClipId(id),
            start: Tick(start),
            length: Tick(3840),
            ..MidiClip::default()
        })
    };
    let mut p = Project::default();
    p.tracks.push(Track {
        id: TrackId(1),
        clips: vec![midi(2, 0), midi(3, 3840), midi(4, 7680)],
        ..Track::default()
    });
    save(&p, &path).unwrap();
    assert!(!std::fs::read_to_string(&path).unwrap().contains("link"));
    // Another program changed one of three linked clips: it is loaded as it is, unlinked.
    for c in &mut p.tracks[0].clips {
        c.set_link(Some(LinkId(5)));
    }
    change_content(&mut p.tracks[0].clips[1], 60);
    save(&p, &path).unwrap();
    let loaded = load(&path).unwrap();
    let links: Vec<_> = loaded.tracks[0].clips.iter().map(Clip::link).collect();
    assert_eq!(links, [Some(LinkId(5)), None, Some(LinkId(5))]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn failing_batch_rolls_back() {
    let mut p = Project::default();
    let mut u = UndoStack::new();
    let id = TrackId(p.alloc_id());
    u.perform(
        &mut p,
        Edit::AddTrack {
            index: 0,
            track: Some(Track {
                id,
                ..Track::default()
            }),
        },
        false,
    )
    .unwrap();
    let before = p.clone();
    let batch = Edit::Batch(vec![
        Edit::RenameTrack {
            id,
            name: "new".into(),
        },
        Edit::RenameTrack {
            id: TrackId(999),
            name: "x".into(),
        },
    ]);
    assert!(u.perform(&mut p, batch, false).is_err());
    assert_eq!(p, before);
}

fn bus(id: u64) -> Track {
    Track {
        id: TrackId(id),
        kind: TrackKind::Bus,
        ..Track::default()
    }
}

#[test]
fn routing_loops_are_detected_and_solo_follows_routing() {
    use musiton_project::{OutputRoute, SendRoute};
    let mut p = Project::default();
    let mut drums = Track {
        id: TrackId(1),
        output: OutputRoute::Bus(TrackId(10)),
        ..Track::default()
    };
    drums.strip.sends.push(SendRoute {
        target: TrackId(11),
        ..SendRoute::default()
    });
    let mut drum_bus = bus(10);
    drum_bus.output = OutputRoute::Bus(TrackId(12));
    let mut reverb = bus(11);
    reverb.strip.solo_safe = true;
    p.tracks = vec![
        drums,
        drum_bus,
        reverb,
        bus(12),
        Track {
            id: TrackId(2),
            ..Track::default()
        },
    ];

    assert!(p.feeds(TrackId(1), TrackId(12)));
    assert!(!p.feeds(TrackId(12), TrackId(1)));
    // Bus 12 is downstream of bus 10, so 12 may not route back into 10.
    assert!(!p.valid_bus_targets(TrackId(12)).contains(&TrackId(10)));
    assert!(p.valid_bus_targets(TrackId(10)).contains(&TrackId(11)));
    assert!(!p.valid_bus_targets(TrackId(10)).contains(&TrackId(10)));

    // Solo the drums: the drum bus chain and the solo-safe reverb stay, track 2 goes silent.
    p.track_mut(TrackId(1)).unwrap().strip.solo = true;
    for (id, heard) in [(1, true), (10, true), (12, true), (11, true), (2, false)] {
        assert_eq!(p.audible(TrackId(id)), heard, "track {id}");
    }
    // Solo the drum bus: its source (drums) stays audible.
    p.track_mut(TrackId(1)).unwrap().strip.solo = false;
    p.track_mut(TrackId(10)).unwrap().strip.solo = true;
    assert!(p.audible(TrackId(1)));
    assert!(!p.audible(TrackId(2)));
    p.track_mut(TrackId(1)).unwrap().strip.mute = true;
    assert!(!p.audible(TrackId(1)));
}

#[test]
fn device_params_undo_back_to_default() {
    use musiton_core::ids::DeviceId;
    use musiton_project::DeviceSlot;
    let mut p = Project::default();
    let mut u = UndoStack::new();
    let mut t = Track {
        id: TrackId(1),
        kind: TrackKind::Instrument,
        ..Track::default()
    };
    t.devices
        .push(DeviceSlot::builtin(DeviceId(2), "polysynth"));
    p.tracks.push(t);
    let set = |v| Edit::SetDeviceParam {
        track: TrackId(1),
        device: DeviceId(2),
        param: 8,
        value: v,
    };
    u.perform(&mut p, set(Some(500.0)), false).unwrap();
    u.perform(&mut p, set(Some(800.0)), true).unwrap();
    assert_eq!(p.tracks[0].devices[0].param(8), Some(800.0));
    u.undo(&mut p).unwrap();
    assert_eq!(p.tracks[0].devices[0].param(8), None);
    assert!(u
        .perform(
            &mut p,
            Edit::SetDeviceParam {
                track: TrackId(1),
                device: DeviceId(9),
                param: 1,
                value: None
            },
            false
        )
        .is_err());
}

#[test]
fn automation_values_interpolate_with_curves() {
    use musiton_project::{AutoMode, AutoPoint, AutomationLane, ParamTarget};
    let lane = AutomationLane {
        target: ParamTarget::Volume,
        mode: AutoMode::Read,
        points: vec![
            AutoPoint {
                tick: Tick(0),
                value: 0.0,
                curve: 0.0,
            },
            AutoPoint {
                tick: Tick(1000),
                value: 1.0,
                curve: 1.0,
            },
            AutoPoint {
                tick: Tick(2000),
                value: 0.0,
                curve: 0.0,
            },
        ],
    };
    assert_eq!(lane.value_at(-5.0), Some(0.0));
    assert!((lane.value_at(500.0).unwrap() - 0.5).abs() < 1e-6);
    // Curve 1 → x^4 on the second segment going down from 1 to 0.
    assert!((lane.value_at(1500.0).unwrap() - (1.0 - 0.5f32.powi(4))).abs() < 1e-5);
    assert_eq!(lane.value_at(9999.0), Some(0.0));
    assert_eq!(
        AutomationLane {
            points: vec![],
            ..lane
        }
        .value_at(0.0),
        None
    );
}

#[test]
fn folder_mute_and_solo_apply_to_the_tracks_inside() {
    let mut p = Project::default();
    let track = |id, kind, parent: Option<u64>| Track {
        id: TrackId(id),
        kind,
        parent: parent.map(TrackId),
        ..Track::default()
    };
    p.tracks = vec![
        track(1, TrackKind::Folder, None),
        track(2, TrackKind::Folder, Some(1)),
        track(3, TrackKind::Audio, Some(2)),
        track(4, TrackKind::Audio, Some(1)),
        track(5, TrackKind::Audio, None),
    ];
    assert_eq!(p.depth(TrackId(3)), 2);
    assert_eq!(
        p.ancestors(TrackId(3)).collect::<Vec<_>>(),
        [TrackId(2), TrackId(1)]
    );
    // Solo the inner folder: only track 3 plays.
    p.track_mut(TrackId(2)).unwrap().strip.solo = true;
    for (id, heard) in [(3, true), (4, false), (5, false)] {
        assert_eq!(p.audible(TrackId(id)), heard, "track {id}");
    }
    p.track_mut(TrackId(2)).unwrap().strip.solo = false;
    // Mute the outer folder: 3 and 4 are silent, 5 plays.
    p.track_mut(TrackId(1)).unwrap().strip.mute = true;
    for (id, heard) in [(3, false), (4, false), (5, true)] {
        assert_eq!(p.audible(TrackId(id)), heard, "track {id}");
    }
    // A cycle (corrupt file) does not hang.
    p.track_mut(TrackId(1)).unwrap().parent = Some(TrackId(3));
    assert!(p.depth(TrackId(3)) <= p.tracks.len());
}

#[test]
fn video_is_saved_and_undoable() {
    let mut p = Project::default();
    let mut undo = UndoStack::new();
    let video = musiton_project::Video {
        file: "C:\\Films\\cut.mp4".into(),
        offset_secs: 1.5,
        duration_secs: 62.5,
    };
    undo.perform(&mut p, Edit::SetVideo(Some(video.clone())), false)
        .unwrap();
    // Dragging the start is one undo step.
    for offset in [2.0, 2.5] {
        let moved = musiton_project::Video {
            offset_secs: offset,
            ..video.clone()
        };
        undo.perform(&mut p, Edit::SetVideo(Some(moved)), true)
            .unwrap();
    }
    assert_eq!(p.video.as_ref().map(|v| v.offset_secs), Some(2.5));

    let dir = temp_dir("video");
    let path = dir.join("song.musiton");
    save(&p, &path).unwrap();
    assert_eq!(load(&path).unwrap(), p);
    let _ = std::fs::remove_dir_all(&dir);

    undo.undo(&mut p).unwrap();
    assert_eq!(p.video, None);
    // Projects without a video do not mention it in the file.
    save(&p, &path).unwrap();
    assert!(!std::fs::read_to_string(&path).unwrap().contains("video"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn duplicated_track_gets_new_ids_and_keeps_its_automation() {
    use musiton_core::ids::DeviceId;
    use musiton_project::{AutomationLane, DeviceSlot, ParamTarget};
    let mut p = Project::default();
    let device = DeviceId(p.alloc_id());
    let target = ParamTarget::Device { device, param: 3 };
    let id = TrackId(p.alloc_id());
    let clip = ClipId(p.alloc_id());
    p.tracks.push(Track {
        id,
        name: "Lead".into(),
        kind: TrackKind::Instrument,
        devices: vec![DeviceSlot::builtin(device, "polysynth")],
        clips: vec![Clip::Midi(MidiClip {
            id: clip,
            start: Tick(0),
            length: Tick(3840),
            notes: Vec::new(),
            cc: Vec::new(),
            link: None,
            accompany: None,
        })],
        automation: vec![AutomationLane {
            target,
            points: Vec::new(),
            mode: Default::default(),
        }],
        ..Track::default()
    });
    p.tracks[0].record.armed = true;
    let (copy, devices) = p.duplicate_track(id).unwrap();
    assert_ne!(copy.id, id);
    assert_eq!(copy.name, "Lead copy");
    assert!(!copy.record.armed);
    assert_ne!(copy.clips[0].id(), p.tracks[0].clips[0].id());
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].0, device);
    assert_eq!(copy.devices[0].id, devices[0].1);
    assert_eq!(
        copy.automation[0].target,
        ParamTarget::Device {
            device: devices[0].1,
            param: 3
        }
    );
    assert!(p.duplicate_track(TrackId(999)).is_none());
}

#[test]
fn history_lists_steps_and_jumps_between_them() {
    let mut p = Project::default();
    let mut undo = UndoStack::new();
    for name in ["a", "b", "c"] {
        let id = TrackId(p.alloc_id());
        let track = Track {
            id,
            name: name.into(),
            ..Track::default()
        };
        let index = p.tracks.len();
        undo.perform(
            &mut p,
            Edit::AddTrack {
                index,
                track: Some(track),
            },
            false,
        )
        .unwrap();
    }
    let (done, undone) = undo.history();
    assert_eq!(done.len(), 3);
    assert!(undone.is_empty());
    undo.jump_to(&mut p, 1).unwrap();
    assert_eq!(p.tracks.len(), 1);
    assert_eq!(undo.history().0.len(), 1);
    assert_eq!(undo.history().1.len(), 2);
    undo.jump_to(&mut p, 3).unwrap();
    assert_eq!(p.tracks.len(), 3);
    undo.jump_to(&mut p, 99).unwrap();
    assert_eq!(p.tracks.len(), 3);
    undo.jump_to(&mut p, 0).unwrap();
    assert!(p.tracks.is_empty());
}

#[test]
fn modulators_undo_and_follow_a_duplicated_track() {
    use musiton_core::ids::DeviceId;
    use musiton_project::{DeviceSlot, ModKind, ModTarget, Modulator, ParamTarget};
    let mut p = Project::default();
    let id = TrackId(p.alloc_id());
    let dev = DeviceId(p.alloc_id());
    p.tracks.push(Track {
        id,
        kind: TrackKind::Instrument,
        devices: vec![DeviceSlot::builtin(dev, "polysynth")],
        ..Track::default()
    });
    let mut m = Modulator::new(ModKind::Macro { value: 0.3 });
    m.targets.push(ModTarget {
        target: ParamTarget::Device {
            device: dev,
            param: 8,
        },
        amount: 0.5,
    });
    let mut undo = UndoStack::default();
    undo.perform(
        &mut p,
        Edit::SetModulators {
            track: id,
            modulators: vec![m],
        },
        false,
    )
    .unwrap();
    assert_eq!(p.track(id).unwrap().modulators.len(), 1);
    let (copy, map) = p.duplicate_track(id).unwrap();
    let new_dev = map[0].1;
    assert_eq!(
        copy.modulators[0].targets[0].target,
        ParamTarget::Device {
            device: new_dev,
            param: 8
        }
    );
    undo.undo(&mut p).unwrap();
    assert!(p.track(id).unwrap().modulators.is_empty());
}

#[test]
fn restoring_a_version_is_one_undo_step() {
    let mut p = Project::default();
    p.tracks.push(Track {
        id: TrackId(1),
        name: "Now".into(),
        ..Track::default()
    });
    let old = Project {
        tempo: TempoMap::constant(90.0),
        ..Project::default()
    };
    let now = p.clone();
    let mut undo = UndoStack::new();
    undo.perform(&mut p, Edit::ReplaceProject(Box::new(old.clone())), false)
        .unwrap();
    assert_eq!(p, old);
    undo.undo(&mut p).unwrap();
    assert_eq!(p, now);
    undo.redo(&mut p).unwrap();
    assert_eq!(p, old);
}

#[test]
fn a_failed_undo_keeps_the_step_and_leaves_the_song_unchanged() {
    let mut p = Project::default();
    p.tracks.push(Track {
        id: TrackId(1),
        name: "A".into(),
        ..Track::default()
    });
    let mut undo = UndoStack::default();
    undo.perform(
        &mut p,
        Edit::Batch(vec![
            Edit::RenameTrack {
                id: TrackId(1),
                name: "B".into(),
            },
            Edit::AddMarker(Some(Marker {
                id: MarkerId(2),
                tick: Tick(0),
                name: "M".into(),
            })),
        ]),
        false,
    )
    .unwrap();
    // Something outside the undo history removes the track: reverting the rename fails
    // after the marker was already taken away.
    p.tracks.clear();
    let before = p.clone();
    assert!(undo.undo(&mut p).is_err());
    assert_eq!(p, before, "the marker must be back");
    assert!(
        undo.undo_label().is_some(),
        "the step must stay in the history"
    );
}

/// A song using most of the format as it was on 2026-12-01 (format version 1).
fn full_song() -> Project {
    use musiton_core::ids::DeviceId;
    use musiton_core::MeterChange;
    use musiton_project::{
        AutoMode, AutoPoint, AutomationLane, CcEvent, ChordMark, DeviceSlot, MidiMap, ParamTarget,
        Warp,
    };
    let mut p = Project {
        tempo: TempoMap::from_points(vec![
            TempoPoint {
                tick: Tick(0),
                bpm: 120.0,
                ramp: true,
            },
            TempoPoint::step(Tick(7680), 140.0),
        ]),
        meter_changes: vec![MeterChange {
            bar: 4,
            sig: TimeSig::new(3, 4),
        }],
        ..Project::default()
    };
    p.assets.push(musiton_project::Asset {
        id: AssetId(10),
        file: "audio/loop.wav".into(),
    });
    p.tracks.push(Track {
        id: TrackId(1),
        name: "Keys".into(),
        kind: TrackKind::Instrument,
        devices: vec![
            DeviceSlot::builtin(DeviceId(2), "polysynth"),
            DeviceSlot::builtin(DeviceId(3), "reverb"),
        ],
        clips: vec![Clip::Midi(MidiClip {
            id: ClipId(4),
            start: Tick(0),
            length: Tick(3840),
            notes: vec![Note {
                pitch: 60,
                velocity: 100,
                start: Tick(0),
                length: Tick(960),
                channel: 0,
                lyric: Default::default(),
                bend: Default::default(),
                skip: 0,
                shade: Default::default(),
            }],
            cc: vec![CcEvent {
                tick: Tick(0),
                controller: 64,
                value: 127,
                channel: 0,
            }],
            link: None,
            accompany: None,
        })],
        automation: vec![AutomationLane {
            target: ParamTarget::Volume,
            points: vec![AutoPoint {
                tick: Tick(0),
                value: 0.5,
                curve: 0.3,
            }],
            mode: AutoMode::default(),
        }],
        ..Track::default()
    });
    p.tracks.push(Track {
        id: TrackId(5),
        name: "Loop".into(),
        kind: TrackKind::Audio,
        clips: vec![Clip::Audio(AudioClip {
            id: ClipId(6),
            asset: AssetId(10),
            start: Tick(960),
            length: Tick(1920),
            source_offset: SamplePos(4800),
            gain_db: -3.0,
            fade_in: Tick(10),
            fade_out: Tick(20),
            decay: Tick(480),
            sustain_db: -6.0,
            muted: false,
            warp: Some(Warp::new(100.0)),
            link: None,
        })],
        ..Track::default()
    });
    p.markers.push(Marker {
        id: MarkerId(7),
        tick: Tick(3840),
        name: "Verse".into(),
    });
    p.chords.push(ChordMark {
        tick: Tick(0),
        root: 9,
        shape: "m".into(),
        bass: None,
    });
    p.midi_maps.push(MidiMap {
        cc: 74,
        track: TrackId(1),
        device: DeviceId(2),
        param: 3,
    });
    p.loop_range = Some((Tick(0), Tick(3840)));
    p.loop_enabled = true;
    p.next_id = 20;
    p
}

/// Writes the fixture (run once when the format grows:
/// `cargo test -p musiton-project --test project write_fixture -- --ignored`, then add a
/// new fixture file next to the old ones instead of replacing them).
#[test]
#[ignore = "writes tests/fixtures; run by hand when the format grows"]
fn write_fixture() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/format-1-2026-12-01.musiton");
    musiton_project::write_file(&full_song(), &path).unwrap();
}

#[test]
fn songs_saved_by_older_builds_still_load() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/format-1-2026-12-01.musiton");
    let p = load(&path).expect("the frozen song must load");
    assert_eq!(p, full_song());
}

/// A song from before sample zones had a root key and ranges (`(key, asset)` only) loads
/// with every new field at its default, and saves back without them.
#[test]
fn old_sample_zones_load_with_defaults_and_save_unchanged() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/format-1-2026-12-01.musiton");
    let text = std::fs::read_to_string(&path)
        .unwrap()
        .replace("\r\n", "\n");
    let old = text.replacen(
        "type_id: \"polysynth\",\n                        params: [],\n                        samples: [],",
        "type_id: \"sampler\",\n                        params: [],\n                        samples: [(key: 60, asset: 10), (key: 36, asset: 11)],",
        1,
    );
    assert_ne!(old, text, "the fixture changed shape; adjust this test");
    let dir = temp_dir("old-zones");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("old.musiton");
    std::fs::write(&file, &old).unwrap();
    let p = load(&file).expect("an old-format zone must load");
    let zones = p
        .tracks
        .iter()
        .flat_map(|t| t.devices.iter())
        .find(|d| d.type_id() == "sampler")
        .unwrap()
        .samples()
        .to_vec();
    assert_eq!(zones.len(), 2);
    assert_eq!(zones[0], musiton_project::SampleZone::new(60, AssetId(10)));
    assert_eq!(zones[1].key, 36);
    assert!(zones.iter().all(|z| !z.is_mapped() && z.tune == 0.0));
    // Written back, the new fields do not appear: older builds still read the file.
    let out = dir.join("new.musiton");
    musiton_project::write_file(&p, &out).unwrap();
    let written = std::fs::read_to_string(&out).unwrap();
    assert!(!written.contains("root_key") && !written.contains("lo_key"));
    assert!(written.contains("key: 60"));
    // A mapped zone survives a round trip.
    let mut q = p.clone();
    for t in &mut q.tracks {
        for d in &mut t.devices {
            if let musiton_project::DeviceKind::Builtin { samples, .. } = &mut d.kind {
                if let Some(z) = samples.first_mut() {
                    z.root_key = Some(48);
                    z.lo_key = Some(40);
                    z.hi_vel = Some(100);
                    z.tune = -12.5;
                }
            }
        }
    }
    musiton_project::write_file(&q, &out).unwrap();
    assert_eq!(load(&out).unwrap(), q);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A song saved before MIDI effects existed loads with none and saves back byte for byte
/// (the new list is left out of the file while it is empty).
#[test]
fn songs_without_midi_effects_save_back_unchanged() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/format-1-2026-12-01.musiton");
    let text = std::fs::read_to_string(&path).unwrap();
    let p = load(&path).unwrap();
    assert!(p.tracks.iter().all(|t| t.midi_effects.is_empty()));
    let dir = temp_dir("no-midi-fx");
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("again.musiton");
    musiton_project::write_file(&p, &out).unwrap();
    let written = std::fs::read_to_string(&out).unwrap();
    assert_eq!(written.replace("\r\n", "\n"), text.replace("\r\n", "\n"));
    assert!(!written.contains("midi_effects"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn midi_effects_round_trip_undo_and_follow_a_duplicated_track() {
    use musiton_project::ParamTarget;
    let mut p = full_song();
    p.next_id = p.next_id.max(32);
    let mut u = UndoStack::new();
    let mut arp = DeviceSlot::builtin(DeviceId(30), "arp");
    arp.set_param(1, Some(4.0));
    let mut chord = DeviceSlot::builtin(DeviceId(31), "chord");
    chord.bypass = true;
    let before = p.clone();
    u.perform(
        &mut p,
        Edit::SetMidiEffects {
            track: TrackId(1),
            devices: vec![arp, chord],
        },
        false,
    )
    .unwrap();
    assert_eq!(u.undo_label(), Some("MIDI effects"));
    // Knob changes find the MIDI effect, not only the device chain.
    u.perform(
        &mut p,
        Edit::SetDeviceParam {
            track: TrackId(1),
            device: DeviceId(31),
            param: 2,
            value: Some(7.0),
        },
        false,
    )
    .unwrap();
    let t = p.track(TrackId(1)).unwrap();
    assert_eq!(t.device(DeviceId(31)).and_then(|d| d.param(2)), Some(7.0));
    assert!(t.is_midi_effect(DeviceId(30)) && !t.is_midi_effect(DeviceId(2)));
    assert_eq!(
        t.device(DeviceId(2)).map(DeviceSlot::type_id),
        Some("polysynth")
    );

    // Save/load keeps them in order with bypass and knobs.
    let dir = temp_dir("midi-fx");
    let path = dir.join("song.musiton");
    save(&p, &path).unwrap();
    assert!(std::fs::read_to_string(&path)
        .unwrap()
        .contains("midi_effects"));
    assert_eq!(load(&path).unwrap(), p);
    let _ = std::fs::remove_dir_all(&dir);

    // A duplicated track gets new ids for its MIDI effects and its automation follows.
    p.tracks[0]
        .automation
        .push(musiton_project::AutomationLane {
            target: ParamTarget::Device {
                device: DeviceId(30),
                param: 1,
            },
            points: Vec::new(),
            mode: Default::default(),
        });
    let (copy, map) = p.duplicate_track(TrackId(1)).unwrap();
    let new_arp = map.iter().find(|(old, _)| *old == DeviceId(30)).unwrap().1;
    assert_eq!(copy.midi_effects[0].id, new_arp);
    assert_ne!(copy.midi_effects[1].id, DeviceId(31));
    assert!(copy.automation.iter().any(|l| l.target
        == ParamTarget::Device {
            device: new_arp,
            param: 1
        }));

    p.tracks[0].automation.pop();
    while u.undo(&mut p).unwrap().is_some() {}
    assert!(same_content(&before, &p));
}

#[test]
fn a_song_without_a_key_is_saved_as_before() {
    let mut p = Project::default();
    let text = ron::to_string(&p).unwrap();
    assert!(!text.contains("keys"));
    let mark = |tick, root| KeyMark {
        tick: Tick(tick),
        root,
        scale: 1,
    };
    p.keys = vec![mark(0, 9), mark(3_840, 4)].into();
    let text = ron::to_string(&p).unwrap();
    let back: Project = ron::from_str(&text).unwrap();
    assert_eq!(back.keys, p.keys);
}

#[test]
fn files_written_at_the_same_time_stay_whole() {
    let dir = std::env::temp_dir().join(format!("musiton-atomic-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("song.musiton");
    std::thread::scope(|s| {
        for t in 0..4_u8 {
            let path = &path;
            s.spawn(move || {
                let bytes = vec![b'a' + t; 50_000];
                for _ in 0..10 {
                    // Windows may refuse a rename that meets another one; the file must
                    // still be whole.
                    let written = musiton_project::write_atomic(path, &bytes);
                    assert!(written.is_ok() || cfg!(windows), "{written:?}");
                }
            });
        }
    });
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(bytes.len(), 50_000);
    assert!(bytes.iter().all(|b| *b == bytes[0]), "two writes got mixed");
    let files = std::fs::read_dir(&dir).unwrap().count();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(files, 1, "no temp files are left");
}

#[test]
fn saving_removes_old_temp_files_of_the_same_song_only() {
    let dir = temp_dir("leftovers");
    std::fs::create_dir_all(&dir).unwrap();
    let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3 * 86_400);
    let make = |name: &str, old: bool| {
        let f = std::fs::File::create(dir.join(name)).unwrap();
        if old {
            f.set_modified(long_ago).unwrap();
        }
    };
    make("song.musiton.12-3.tmp", true);
    make("song.musiton.99-0.tmp", false);
    make("other.musiton.12-3.tmp", true);
    make("song.musiton.mine.tmp", true);
    save(&Project::default(), &dir.join("song.musiton")).unwrap();
    let there = |name: &str| dir.join(name).exists();
    assert!(!there("song.musiton.12-3.tmp"), "a leftover");
    assert!(there("song.musiton.99-0.tmp"), "maybe being written");
    assert!(there("other.musiton.12-3.tmp") && there("song.musiton.mine.tmp"));
    let _ = std::fs::remove_dir_all(&dir);
}
