//! Undo steps for devices dropped from the browser and MIDI effects dragged between tracks.

use musiton_core::ids::{DeviceId, TrackId};
use musiton_project::{references, DeviceSlot, Edit, Project, Track, TrackKind};
use musiton_ui::{DeviceDrop, DeviceRole};

/// Makes a new scale or chord effect follow the song's key, unless it came with a key of its
/// own (a preset, or values the assistant gave). The key at the start of the song becomes
/// its own key too, for when it stops following.
pub fn follow_song_key(p: &Project, slot: &mut DeviceSlot) {
    use musiton_devices::midi_fx::{chord, scale};
    let (key, kind, follow) = match slot.type_id() {
        "scale" => (scale::id::KEY, scale::id::SCALE, scale::id::FOLLOW),
        "chord" => (chord::id::KEY, chord::id::SCALE, chord::id::FOLLOW),
        _ => return,
    };
    if [key, kind, follow].iter().any(|i| slot.param(*i).is_some()) {
        return;
    }
    slot.set_param(follow, Some(1.0));
    if let Some(first) = p.keys.marks().first() {
        slot.set_param(key, Some(f32::from(first.root)));
        slot.set_param(kind, Some(f32::from(first.scale)));
    }
}

/// The edit that puts `drop` on `track`: an instrument replaces an instrument track's
/// instrument, a MIDI effect joins the end of an instrument track's MIDI effects, an effect
/// the end of any track's chain. Otherwise (no track, or one that cannot take it) a new
/// track is made for it, after `track`: an instrument track for an instrument or a MIDI
/// effect (playing the default instrument), an audio track for an effect.
/// Returns the edit and the new device's id.
pub fn drop_device_edit(
    p: &mut Project,
    track: Option<TrackId>,
    drop: &DeviceDrop,
) -> (Edit, DeviceId) {
    let id = DeviceId(p.alloc_id());
    (edit_with(p, track, drop, id), id)
}

fn edit_with(p: &mut Project, track: Option<TrackId>, drop: &DeviceDrop, id: DeviceId) -> Edit {
    let mut slot = drop.slot.clone();
    slot.id = id;
    follow_song_key(p, &mut slot);
    let target = track.and_then(|t| p.track(t)).filter(|t| match drop.role {
        DeviceRole::Instrument | DeviceRole::MidiEffect => t.kind == TrackKind::Instrument,
        DeviceRole::Effect => t.kind != TrackKind::Folder,
    });
    if let Some(t) = target {
        return match drop.role {
            DeviceRole::MidiEffect => {
                let mut devices = t.midi_effects.clone();
                devices.push(slot);
                Edit::SetMidiEffects {
                    track: t.id,
                    devices,
                }
            }
            DeviceRole::Instrument => {
                let mut devices = t.devices.clone();
                match devices.first_mut() {
                    Some(first) => *first = slot,
                    None => devices.push(slot),
                }
                Edit::SetDevices {
                    track: t.id,
                    devices,
                }
            }
            DeviceRole::Effect => {
                let mut devices = t.devices.clone();
                devices.push(slot);
                Edit::SetDevices {
                    track: t.id,
                    devices,
                }
            }
        };
    }
    let index = track
        .and_then(|t| p.track_index(t))
        .map_or(p.tracks.len(), |i| i + 1);
    let n = p.tracks.len();
    let (kind, devices, midi_effects) = match drop.role {
        DeviceRole::Instrument => (TrackKind::Instrument, vec![slot], Vec::new()),
        DeviceRole::MidiEffect => {
            let synth = DeviceSlot::builtin(DeviceId(p.alloc_id()), musiton_devices::POLYSYNTH);
            (TrackKind::Instrument, vec![synth], vec![slot])
        }
        DeviceRole::Effect => (TrackKind::Audio, vec![slot], Vec::new()),
    };
    Edit::AddTrack {
        index,
        track: Some(Track {
            devices,
            midi_effects,
            ..musiton_ui::arrange::new_track(p, drop.name.clone(), kind, n)
        }),
    }
}

/// The edit that moves MIDI effect `device` from track `from` to the end of the MIDI
/// effects of `to`; `None` when `to` is not an instrument track (or nothing is found).
pub fn move_midi_effect_edit(
    p: &Project,
    from: TrackId,
    device: DeviceId,
    to: TrackId,
) -> Option<Edit> {
    let src = p.track(from)?;
    let dst = p.track(to).filter(|t| t.kind == TrackKind::Instrument)?;
    if from == to {
        return None;
    }
    let mut src_fx = src.midi_effects.clone();
    let i = src_fx.iter().position(|d| d.id == device)?;
    let slot = src_fx.remove(i);
    let mut dst_fx = dst.midi_effects.clone();
    dst_fx.push(slot);
    let mut edits = references::carry_controls_edits(p, from, to, &[device]);
    edits.extend([
        Edit::SetMidiEffects {
            track: from,
            devices: src_fx,
        },
        Edit::SetMidiEffects {
            track: to,
            devices: dst_fx,
        },
    ]);
    Some(Edit::Batch(edits))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song() -> Project {
        let mut p = Project::default();
        for (id, kind) in [(1, TrackKind::Instrument), (2, TrackKind::Audio)] {
            let n = p.tracks.len();
            let mut t = musiton_ui::arrange::new_track(&mut p, format!("T{id}"), kind, n);
            t.id = TrackId(id);
            if kind == TrackKind::Instrument {
                t.devices.push(DeviceSlot::builtin(
                    DeviceId(10),
                    musiton_devices::POLYSYNTH,
                ));
                t.midi_effects
                    .push(DeviceSlot::builtin(DeviceId(11), "arp"));
            }
            p.tracks.push(t);
        }
        p.next_id = 100;
        p
    }

    fn drop(role: DeviceRole, type_id: &str) -> DeviceDrop {
        DeviceDrop {
            slot: DeviceSlot::builtin(DeviceId(0), type_id),
            role,
            name: "Chords".into(),
            plugin_preset: None,
        }
    }

    #[test]
    fn a_dropped_midi_effect_joins_an_instrument_track_or_makes_one() {
        let mut p = song();
        let (mut e, _) = drop_device_edit(
            &mut p,
            Some(TrackId(1)),
            &drop(DeviceRole::MidiEffect, "chord"),
        );
        e.apply(&mut p).unwrap();
        let t = p.track(TrackId(1)).unwrap();
        let types: Vec<&str> = t.midi_effects.iter().map(DeviceSlot::type_id).collect();
        assert_eq!(types, ["arp", "chord"]);
        assert_eq!(t.devices.len(), 1, "the instrument stays");

        // On an audio track (or empty space) it gets a new instrument track of its own.
        for target in [Some(TrackId(2)), None] {
            let mut q = song();
            let (mut e, _) =
                drop_device_edit(&mut q, target, &drop(DeviceRole::MidiEffect, "chord"));
            e.apply(&mut q).unwrap();
            let new = q.tracks.last().unwrap();
            assert_eq!(
                (new.kind, new.name.as_str()),
                (TrackKind::Instrument, "Chords")
            );
            assert_eq!(new.devices[0].type_id(), musiton_devices::POLYSYNTH);
            assert_eq!(new.midi_effects[0].type_id(), "chord");
            assert_ne!(new.midi_effects[0].id, new.devices[0].id);
        }

        // Instruments and effects behave as before.
        let (mut e, _) = drop_device_edit(
            &mut p,
            Some(TrackId(1)),
            &drop(DeviceRole::Effect, "reverb"),
        );
        e.apply(&mut p).unwrap();
        let (mut e, _) = drop_device_edit(
            &mut p,
            Some(TrackId(1)),
            &drop(DeviceRole::Instrument, "fm"),
        );
        e.apply(&mut p).unwrap();
        let t = p.track(TrackId(1)).unwrap();
        let types: Vec<&str> = t.devices.iter().map(DeviceSlot::type_id).collect();
        assert_eq!(types, ["fm", "reverb"]);
        assert_eq!(t.midi_effects.len(), 2);
    }

    #[test]
    fn midi_effects_move_only_to_instrument_tracks() {
        let mut p = song();
        assert!(move_midi_effect_edit(&p, TrackId(1), DeviceId(11), TrackId(2)).is_none());
        assert!(move_midi_effect_edit(&p, TrackId(1), DeviceId(11), TrackId(1)).is_none());
        let n = p.tracks.len();
        let mut other =
            musiton_ui::arrange::new_track(&mut p, "Pad".into(), TrackKind::Instrument, n);
        other.id = TrackId(3);
        p.tracks.push(other);
        let mut e = move_midi_effect_edit(&p, TrackId(1), DeviceId(11), TrackId(3)).unwrap();
        e.apply(&mut p).unwrap();
        assert!(p.track(TrackId(1)).unwrap().midi_effects.is_empty());
        assert_eq!(
            p.track(TrackId(3)).unwrap().midi_effects[0].id,
            DeviceId(11)
        );
        e.revert(&mut p).unwrap();
        assert_eq!(
            p.track(TrackId(1)).unwrap().midi_effects[0].id,
            DeviceId(11)
        );
    }

    #[test]
    fn new_scale_effects_follow_the_song_key_unless_they_have_their_own() {
        use musiton_devices::midi_fx::scale::id;
        let mut p = Project::default();
        let new = |p: &Project, params: &[(u64, f32)]| {
            let mut d = DeviceSlot::builtin(DeviceId(50), "scale");
            for (i, v) in params {
                d.set_param(*i, Some(*v));
            }
            follow_song_key(p, &mut d);
            [id::KEY, id::SCALE, id::FOLLOW].map(|i| d.param(i))
        };
        // Also before the song has a key: it follows as soon as there is one.
        assert_eq!(new(&p, &[]), [None, None, Some(1.0)]);
        p.keys = vec![musiton_core::scale::KeyMark {
            tick: musiton_core::Tick(0),
            root: 9,
            scale: 1,
        }]
        .into();
        assert_eq!(new(&p, &[]), [Some(9.0), Some(1.0), Some(1.0)]);
        assert_eq!(new(&p, &[(id::SCALE, 4.0)]), [None, Some(4.0), None]);
        let mut other = DeviceSlot::builtin(DeviceId(51), "arp");
        let before = other.clone();
        follow_song_key(&p, &mut other);
        assert_eq!(other, before);
        assert_eq!(
            musiton_project::keys::SAMPLER_DRUM_MODE,
            musiton_devices::sampler::id::DRUM
        );
    }
}
