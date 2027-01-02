//! Edits that keep the links between tracks and devices whole: when a track is deleted, and
//! when devices move to another track.

use musiton_core::ids::{DeviceId, TrackId};

use crate::{Edit, MidiMap, Modulator, OutputRoute, ParamTarget, Project};

/// The edit that deletes track `id` and, in the same undo step, every link to it: outputs to
/// this bus go to the master, sends to it and sidechains from it end, MIDI links go. What was
/// in this folder moves into the folder around it. `None` if there is no such track.
pub fn remove_track_edit(p: &Project, id: TrackId) -> Option<Edit> {
    let gone = p.track(id)?;
    let mut edits = Vec::new();
    for t in p.tracks.iter().filter(|t| t.id != id) {
        if t.output == OutputRoute::Bus(id) {
            let output = OutputRoute::Master;
            edits.push(Edit::SetOutput { id: t.id, output });
        }
        if t.strip.sends.iter().any(|s| s.target == id) {
            let mut strip = t.strip.clone();
            strip.sends.retain(|s| s.target != id);
            edits.push(Edit::SetStrip {
                track: Some(t.id),
                strip,
            });
        }
        // The devices of a frozen track are locked; its audio has the sidechain in it.
        if t.frozen.is_none() && t.devices.iter().any(|d| d.sidechain == Some(id)) {
            let mut devices = t.devices.clone();
            for d in &mut devices {
                d.sidechain = d.sidechain.filter(|s| *s != id);
            }
            let track = t.id;
            edits.push(Edit::SetDevices { track, devices });
        }
        if t.parent == Some(id) {
            let parent = gone.parent;
            edits.push(Edit::SetParent { id: t.id, parent });
        }
    }
    let maps: Vec<MidiMap> = p
        .midi_maps
        .iter()
        .filter(|m| m.track != id)
        .cloned()
        .collect();
    if maps.len() != p.midi_maps.len() {
        edits.push(Edit::SetMidiMaps(maps));
    }
    // The step is called after its last part.
    edits.push(Edit::RemoveTrack { id, removed: None });
    Some(Edit::Batch(edits))
}

/// The edits that take the automation, modulation and MIDI links of `devices` along when
/// they move from one track to another.
pub fn carry_controls_edits(
    p: &Project,
    from: TrackId,
    to: TrackId,
    devices: &[DeviceId],
) -> Vec<Edit> {
    let (Some(src), Some(dst)) = (p.track(from), p.track(to)) else {
        return Vec::new();
    };
    if from == to {
        return Vec::new();
    }
    let moves = |t: &ParamTarget| matches!(t, ParamTarget::Device { device, .. } if devices.contains(device));
    let mut edits = Vec::new();
    let (carried, stay): (Vec<_>, Vec<_>) = src
        .automation
        .iter()
        .cloned()
        .partition(|l| moves(&l.target));
    if !carried.is_empty() {
        let lanes = stay;
        edits.push(Edit::SetAutomation { track: from, lanes });
        let lanes = dst.automation.iter().cloned().chain(carried).collect();
        edits.push(Edit::SetAutomation { track: to, lanes });
    }
    // A modulator that also moves knobs that stay is there on both tracks afterwards.
    let (mut stay, mut modulators) = (src.modulators.clone(), dst.modulators.clone());
    for m in &mut stay {
        let (targets, rest): (Vec<_>, Vec<_>) =
            m.targets.iter().cloned().partition(|t| moves(&t.target));
        if !targets.is_empty() {
            modulators.push(Modulator {
                kind: m.kind.clone(),
                targets,
            });
            m.targets = rest;
        }
    }
    if modulators.len() != dst.modulators.len() {
        edits.push(Edit::SetModulators {
            track: from,
            modulators: stay,
        });
        edits.push(Edit::SetModulators {
            track: to,
            modulators,
        });
    }
    let mut maps = p.midi_maps.clone();
    for m in &mut maps {
        if m.track == from && devices.contains(&m.device) {
            m.track = to;
        }
    }
    if maps != p.midi_maps {
        edits.push(Edit::SetMidiMaps(maps));
    }
    edits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        AutoPoint, AutomationLane, DeviceSlot, ModKind, ModTarget, SendRoute, Track, TrackKind,
    };
    use musiton_core::Tick;

    fn track(id: u64, kind: TrackKind) -> Track {
        Track {
            id: TrackId(id),
            kind,
            ..Track::default()
        }
    }

    fn knob(device: u64) -> ParamTarget {
        ParamTarget::Device {
            device: DeviceId(device),
            param: 1,
        }
    }

    #[test]
    fn a_deleted_track_leaves_no_links_and_undo_brings_them_back() {
        let mut lead = track(1, TrackKind::Audio);
        lead.output = OutputRoute::Bus(TrackId(9));
        lead.parent = Some(TrackId(9));
        lead.strip.sends = vec![
            SendRoute {
                target: TrackId(9),
                ..SendRoute::default()
            },
            SendRoute {
                target: TrackId(8),
                ..SendRoute::default()
            },
        ];
        let mut duck = DeviceSlot::builtin(DeviceId(5), "compressor");
        duck.sidechain = Some(TrackId(9));
        lead.devices.push(duck);
        let mut gone = track(9, TrackKind::Bus);
        gone.parent = Some(TrackId(7));
        let mut p = Project {
            tracks: vec![
                track(7, TrackKind::Folder),
                gone,
                lead,
                track(8, TrackKind::Bus),
            ],
            midi_maps: vec![MidiMap {
                cc: 1,
                track: TrackId(9),
                device: DeviceId(6),
                param: 0,
            }],
            ..Project::default()
        };
        let before = p.clone();
        let mut e = remove_track_edit(&p, TrackId(9)).unwrap();
        assert_eq!(e.label(), "Delete track");
        e.apply(&mut p).unwrap();
        let t = p.track(TrackId(1)).unwrap();
        assert_eq!(t.output, OutputRoute::Master);
        assert_eq!(t.strip.sends.len(), 1);
        assert_eq!(t.devices[0].sidechain, None);
        assert_eq!(t.parent, Some(TrackId(7)));
        assert!(p.midi_maps.is_empty() && p.track(TrackId(9)).is_none());
        e.revert(&mut p).unwrap();
        assert_eq!(p, before);
        assert!(remove_track_edit(&p, TrackId(99)).is_none());
    }

    #[test]
    fn a_moved_device_keeps_its_automation_modulation_and_midi_links() {
        let lane = |device| AutomationLane {
            target: knob(device),
            points: vec![AutoPoint {
                tick: Tick(0),
                value: 0.5,
                curve: 0.0,
            }],
            mode: Default::default(),
        };
        let mut a = track(1, TrackKind::Audio);
        a.automation = vec![lane(5), lane(6)];
        let target = |d| ModTarget {
            target: knob(d),
            amount: 0.3,
        };
        a.modulators = vec![Modulator {
            kind: ModKind::Macro { value: 0.2 },
            targets: vec![target(5), target(6)],
        }];
        let mut p = Project {
            tracks: vec![a, track(2, TrackKind::Audio)],
            midi_maps: vec![MidiMap {
                cc: 1,
                track: TrackId(1),
                device: DeviceId(5),
                param: 1,
            }],
            ..Project::default()
        };
        for mut e in carry_controls_edits(&p, TrackId(1), TrackId(2), &[DeviceId(5)]) {
            e.apply(&mut p).unwrap();
        }
        let (a, b) = (&p.tracks[0], &p.tracks[1]);
        assert_eq!((a.automation.len(), b.automation.len()), (1, 1));
        assert_eq!(b.automation[0].target, knob(5));
        assert_eq!(a.modulators[0].targets, [target(6)]);
        assert_eq!(b.modulators[0].targets, [target(5)]);
        assert_eq!(p.midi_maps[0].track, TrackId(2));
        assert!(carry_controls_edits(&p, TrackId(1), TrackId(2), &[DeviceId(77)]).is_empty());
    }
}
