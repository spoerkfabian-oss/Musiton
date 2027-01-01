//! MIDI controllers: knobs linked to parameters ("Link to MIDI controller" on any knob of a
//! built-in device), and profiles of common controllers whose eight knobs move the first
//! eight knobs of the selected track's instrument (or its first device).

use musiton_core::ids::{DeviceId, TrackId};
use musiton_core::params::{ParamInfo, ParamKind};
use musiton_project::{DeviceSlot, Edit, MidiMap, Project};

/// A controller whose knobs Musiton knows: (part of the MIDI port name, display name, the
/// control change numbers of knobs 1 … 8 in the factory setting).
pub const PROFILES: [(&str, &str, [u8; 8]); 3] = [
    (
        "MPK mini",
        "Akai MPK mini",
        [70, 71, 72, 73, 74, 75, 76, 77],
    ),
    (
        "Launchkey",
        "Novation Launchkey",
        [21, 22, 23, 24, 25, 26, 27, 28],
    ),
    (
        "Minilab3",
        "Arturia MiniLab 3",
        [74, 71, 76, 77, 93, 18, 19, 16],
    ),
];

/// The profile for a MIDI port name (case-insensitive, spaces ignored).
pub fn profile_for(port: &str) -> Option<(&'static str, [u8; 8])> {
    let squash = |s: &str| s.to_lowercase().replace([' ', '-', '_'], "");
    let port = squash(port);
    PROFILES
        .iter()
        .find(|(key, _, _)| port.contains(&squash(key)))
        .map(|(_, name, knobs)| (*name, *knobs))
}

/// The parameters of a built-in device type (instrument, effect or MIDI effect).
fn params_of(type_id: &str) -> Option<&'static [ParamInfo]> {
    musiton_devices::instrument_type(type_id)
        .map(|t| t.params)
        .or_else(|| musiton_devices::effect_type(type_id).map(|t| t.params))
        .or_else(|| musiton_devices::midi_effect_type(type_id).map(|t| t.params))
}

/// Knob parameters (continuous ones) of a device, in panel order.
fn knob_params<'a>(
    d: &'a DeviceSlot,
    params: &'a [ParamInfo],
) -> impl Iterator<Item = &'a ParamInfo> {
    // A parallel device has only the knobs of its own paths, and its split frequencies only
    // when they do something.
    let splits = d.uses_bands() || !d.is_parallel();
    params
        .iter()
        .filter(|p| !matches!(p.kind, ParamKind::Toggle | ParamKind::Choice(_)))
        .filter(move |p| splits || musiton_core::parallel::id::slot_of(p.id.0).is_some())
        .filter(|p| d.param_label(p).is_some())
}

/// The value a controller position (0 … 127) gives `info`.
fn value(info: &ParamInfo, val: u8) -> f32 {
    info.from_normalized(f32::from(val.min(127)) / 127.0)
}

/// The undo steps for control change `cc` = `val`: every knob linked to it, plus (when
/// `cc` is one of the profile's `knobs`) knob *n* of the selected track's instrument.
pub fn edits(
    project: &Project,
    cc: u8,
    val: u8,
    knobs: Option<&[u8; 8]>,
    selected: Option<TrackId>,
) -> Vec<Edit> {
    let mut out = Vec::new();
    let mut set = |track: TrackId, device: DeviceId, info: &ParamInfo| {
        out.push(Edit::SetDeviceParam {
            track,
            device,
            param: info.id.0,
            value: Some(value(info, val)),
        });
    };
    for m in project.midi_maps.iter().filter(|m| m.cc == cc) {
        let Some(d) = project.track(m.track).and_then(|t| t.device(m.device)) else {
            continue;
        };
        if let Some(info) =
            params_of(d.type_id()).and_then(|ps| ps.iter().find(|p| p.id.0 == m.param))
        {
            set(m.track, m.device, info);
        }
    }
    let index = knobs.and_then(|k| k.iter().position(|&c| c == cc));
    if let (Some(i), Some(track)) = (index, selected.and_then(|id| project.track(id))) {
        let linked = |d: DeviceId, p: u64| {
            project
                .midi_maps
                .iter()
                .any(|m| m.device == d && m.param == p)
        };
        let target = track
            .devices
            .iter()
            .find_map(|d| Some((d, params_of(d.type_id())?)));
        if let Some((d, params)) = target {
            if let Some(info) = knob_params(d, params).nth(i) {
                if !linked(d.id, info.id.0) {
                    set(track.id, d.id, info);
                }
            }
        }
    }
    out
}

/// `maps` with `new` added, dropping older links on the same controller or knob: one
/// controller per knob and one knob per controller.
pub fn link(maps: &[MidiMap], new: MidiMap) -> Vec<MidiMap> {
    let mut out: Vec<MidiMap> = maps
        .iter()
        .filter(|m| m.cc != new.cc && !(m.device == new.device && m.param == new.param))
        .copied()
        .collect();
    out.push(new);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_devices::polysynth::id as ps;
    use musiton_project::{Track, TrackKind};

    fn project() -> Project {
        let mut p = Project::default();
        p.tracks.push(Track {
            id: TrackId(1),
            kind: TrackKind::Instrument,
            devices: vec![
                DeviceSlot::builtin(DeviceId(2), musiton_devices::POLYSYNTH),
                DeviceSlot::builtin(DeviceId(3), "reverb"),
            ],
            ..Track::default()
        });
        p
    }

    #[test]
    fn profiles_are_found_by_port_name() {
        assert_eq!(
            profile_for("MPK mini 3 0").map(|p| p.0),
            Some("Akai MPK mini")
        );
        assert_eq!(
            profile_for("Launchkey MK3 49 LKMK3 MIDI Port").map(|p| p.1[0]),
            Some(21)
        );
        assert_eq!(
            profile_for("Minilab3 MIDI").map(|p| p.0),
            Some("Arturia MiniLab 3")
        );
        assert!(profile_for("USB MIDI Interface").is_none());
    }

    #[test]
    fn a_linked_knob_follows_its_controller() {
        let mut p = project();
        p.midi_maps = link(
            &[],
            MidiMap {
                cc: 20,
                track: TrackId(1),
                device: DeviceId(2),
                param: ps::CUTOFF,
            },
        );
        let e = edits(&p, 20, 127, None, None);
        let cutoff = params_of(musiton_devices::POLYSYNTH)
            .and_then(|ps_| ps_.iter().find(|i| i.id.0 == ps::CUTOFF))
            .unwrap();
        assert_eq!(
            e,
            [Edit::SetDeviceParam {
                track: TrackId(1),
                device: DeviceId(2),
                param: ps::CUTOFF,
                value: Some(cutoff.max),
            }]
        );
        assert!(edits(&p, 21, 127, None, None).is_empty());
        // Linking another controller to the same knob replaces the old link.
        let maps = link(
            &p.midi_maps,
            MidiMap {
                cc: 30,
                ..p.midi_maps[0]
            },
        );
        assert_eq!(maps.len(), 1);
        assert_eq!(maps[0].cc, 30);
    }

    #[test]
    fn profile_knobs_move_the_selected_instrument() {
        let p = project();
        let knobs = [70, 71, 72, 73, 74, 75, 76, 77];
        let e = edits(&p, 72, 0, Some(&knobs), Some(TrackId(1)));
        let all = params_of(musiton_devices::POLYSYNTH).unwrap();
        let third = knob_params(&p.tracks[0].devices[0], all).nth(2).unwrap();
        assert_eq!(
            e,
            [Edit::SetDeviceParam {
                track: TrackId(1),
                device: DeviceId(2),
                param: third.id.0,
                value: Some(third.min),
            }]
        );
        assert!(edits(&p, 72, 0, Some(&knobs), None).is_empty());
    }

    #[test]
    fn profile_knobs_of_a_parallel_device_are_those_of_its_paths() {
        let names = |d: &DeviceSlot| -> Vec<&str> {
            let all = params_of(d.type_id()).unwrap();
            knob_params(d, all).map(|p| p.name).collect()
        };
        let d = DeviceSlot::parallel(DeviceId(1));
        assert_eq!(names(&d), ["Path 1 level", "Path 1 pan"]);
        let bands = names(&DeviceSlot::parallel_bands(DeviceId(1)));
        assert_eq!(bands.len(), 8);
        assert_eq!(bands[0], "Low split");
    }

    #[test]
    fn a_linked_midi_effect_knob_follows_its_controller() {
        let mut p = project();
        for (i, t) in musiton_devices::MIDI_EFFECTS.iter().enumerate() {
            let device = DeviceId(100 + i as u64);
            let slot = DeviceSlot::builtin(device, t.type_id);
            let Some(info) = knob_params(&slot, t.params).next() else {
                continue;
            };
            p.tracks[0]
                .midi_effects
                .push(DeviceSlot::builtin(device, t.type_id));
            p.midi_maps = link(
                &[],
                MidiMap {
                    cc: 40,
                    track: TrackId(1),
                    device,
                    param: info.id.0,
                },
            );
            assert_eq!(
                edits(&p, 40, 127, None, None),
                [Edit::SetDeviceParam {
                    track: TrackId(1),
                    device,
                    param: info.id.0,
                    value: Some(info.max),
                }],
                "{}",
                t.type_id
            );
        }
        // Profile knobs keep moving the instrument, not the MIDI effects in front of it.
        let knobs = [70, 71, 72, 73, 74, 75, 76, 77];
        let e = edits(&p, 70, 0, Some(&knobs), Some(TrackId(1)));
        assert!(e
            .iter()
            .all(|e| matches!(e, Edit::SetDeviceParam { device, .. } if *device == DeviceId(2))));
    }
}
