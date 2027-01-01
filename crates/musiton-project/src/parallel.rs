//! Parallel effect paths in a track's device list.
//!
//! The list stays flat: a "parallel" device names its paths, and an effect inside a path
//! says so in [`DeviceSlot::path`]. Automation, modulators, plugins and sidechains find
//! such an effect like every other one. The effects of a path play in the order of the
//! list; where they stand between the others does not matter. Paths cannot be nested.

use musiton_core::ids::{DeviceId, TrackId};
use musiton_core::parallel::{id, NEW_PATH_DB, SLOTS, TYPE_ID};
use musiton_core::params::ParamInfo;
use serde::{Deserialize, Serialize};

use crate::{DeviceKind, DeviceSlot, Edit, ParamTarget, Project};

/// One path of a parallel device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParallelPath {
    /// Its place among the device's parameters; stays the same as long as the path exists.
    pub slot: u8,
    /// Name.
    pub name: String,
}

/// The path an effect is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PathRef {
    /// The parallel device.
    pub device: DeviceId,
    /// The path's slot.
    pub slot: u8,
}

impl DeviceSlot {
    /// A parallel device with the untouched sound as its only path.
    pub fn parallel(id: DeviceId) -> Self {
        Self {
            paths: vec![ParallelPath {
                slot: 0,
                name: "Original".to_owned(),
            }],
            ..Self::builtin(id, TYPE_ID)
        }
    }

    /// A parallel device whose three paths hear the lows, the mids and the highs.
    pub fn parallel_bands(id: DeviceId) -> Self {
        let names = ["Lows", "Mids", "Highs"];
        let mut d = Self::builtin(id, TYPE_ID);
        for (slot, name) in (0..).zip(names) {
            d.paths.push(ParallelPath {
                slot,
                name: name.to_owned(),
            });
            d.set_param(id::hears(slot), Some(f32::from(slot) + 1.0));
        }
        d
    }

    /// Whether it is a parallel device.
    pub fn is_parallel(&self) -> bool {
        matches!(&self.kind, DeviceKind::Builtin { type_id, .. } if type_id == TYPE_ID)
    }

    /// What the user calls its parameter `p`: in a parallel device the path's own name
    /// instead of its number, and nothing for a path that does not exist.
    pub fn param_label(&self, p: &ParamInfo) -> Option<String> {
        let slot = id::slot_of(p.id.0).filter(|_| self.is_parallel());
        let Some(slot) = slot else {
            return Some(p.name.to_owned());
        };
        let path = self.paths.iter().find(|x| x.slot == slot)?;
        let what = p.name.rsplit(' ').next().unwrap_or(p.name);
        Some(format!("{} {what}", path.name))
    }

    /// Whether some path hears only the lows, mids or highs.
    pub fn uses_bands(&self) -> bool {
        let hears = |p: &ParallelPath| self.param(id::hears(p.slot)).unwrap_or(0.0);
        self.paths.iter().any(|p| hears(p) > 0.5)
    }

    /// The first name like "Path 2" or "Path 3" that no path has yet.
    pub fn free_path_name(&self) -> String {
        let taken = |name: &String| self.paths.iter().any(|p| p.name == *name);
        let mut names = (self.paths.len() + 1..).map(|n| format!("Path {n}"));
        names.find(|name| !taken(name)).unwrap_or_default()
    }

    /// Adds a quiet path called `name`; returns its slot, or `None` if all are taken.
    pub fn add_path(&mut self, name: &str) -> Option<u8> {
        let taken = |slot: &u8| self.paths.iter().any(|p| p.slot == *slot);
        let slot = (0..SLOTS as u8).find(|s| !taken(s))?;
        self.paths.push(ParallelPath {
            slot,
            name: name.to_owned(),
        });
        self.forget_path_params(slot);
        self.set_param(id::level(slot), Some(NEW_PATH_DB));
        Some(slot)
    }

    fn forget_path_params(&mut self, slot: u8) {
        if let DeviceKind::Builtin { params, .. } = &mut self.kind {
            params.retain(|(p, _)| id::slot_of(*p) != Some(slot));
        }
    }
}

/// Where `d` plays: its path, or `None` for the track's main chain. An effect whose path
/// does not exist plays in the main chain.
pub fn place_of(devices: &[DeviceSlot], d: &DeviceSlot) -> Option<PathRef> {
    let at = d.path.filter(|_| !d.is_parallel())?;
    let parent = devices.iter().find(|x| x.id == at.device)?;
    let there = parent.is_parallel() && parent.paths.iter().any(|p| p.slot == at.slot);
    there.then_some(at)
}

/// The places in `devices` of the effects in `place` (`None` = the main chain), in the
/// order they play.
pub fn chain_at(devices: &[DeviceSlot], place: Option<PathRef>) -> Vec<usize> {
    let here = |d: &DeviceSlot| place_of(devices, d) == place;
    (0..devices.len()).filter(|&i| here(&devices[i])).collect()
}

/// Removes device `id`, a parallel device with everything in its paths.
pub fn remove_device(devices: &mut Vec<DeviceSlot>, id: DeviceId) {
    devices.retain(|d| d.id != id && d.path.is_none_or(|p| p.device != id));
}

/// Takes device `id` out of `devices`, a parallel device with everything in its paths (it
/// comes first). Out of its path, a single effect belongs to the main chain.
pub fn take_device(devices: &mut Vec<DeviceSlot>, id: DeviceId) -> Vec<DeviceSlot> {
    let Some(i) = devices.iter().position(|d| d.id == id) else {
        return Vec::new();
    };
    let mut first = devices.remove(i);
    first.path = None;
    let (inside, rest) = std::mem::take(devices)
        .into_iter()
        .partition(|d| d.path.is_some_and(|p| p.device == id));
    *devices = rest;
    let mut out: Vec<DeviceSlot> = inside;
    out.insert(0, first);
    out
}

/// The edit that removes path `slot` of parallel device `device` with its effects, and the
/// automation, modulation and MIDI links of its knobs (a later path can get the same slot).
/// `None` if there is no such path.
pub fn remove_path_edit(p: &Project, track: TrackId, device: DeviceId, slot: u8) -> Option<Edit> {
    let t = p.track(track)?;
    let mut devices = t.devices.clone();
    let d = devices.iter_mut().find(|d| d.id == device)?;
    let at = d.paths.iter().position(|x| x.slot == slot)?;
    d.paths.remove(at);
    d.forget_path_params(slot);
    devices.retain(|d| d.path != Some(PathRef { device, slot }));
    let gone = |x: &ParamTarget| {
        matches!(x, ParamTarget::Device { device: d, param }
            if *d == device && id::slot_of(*param) == Some(slot))
    };
    let mut lanes = t.automation.clone();
    lanes.retain(|l| !gone(&l.target));
    let mut modulators = t.modulators.clone();
    for m in &mut modulators {
        m.targets.retain(|x| !gone(&x.target));
    }
    let mut maps = p.midi_maps.clone();
    maps.retain(|m| !(m.device == device && id::slot_of(m.param) == Some(slot)));
    let mut edits = vec![Edit::SetDevices { track, devices }];
    if lanes != t.automation {
        edits.push(Edit::SetAutomation { track, lanes });
    }
    if modulators != t.modulators {
        edits.push(Edit::SetModulators { track, modulators });
    }
    if maps != p.midi_maps {
        edits.push(Edit::SetMidiMaps(maps));
    }
    // The step is called after its last part.
    edits.reverse();
    Some(Edit::Batch(edits))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AutomationLane, Track};

    /// eq (1), parallel (2) with "Original" and "Dirty" holding saturation (3) and eq (4),
    /// limiter (5).
    fn chain() -> Vec<DeviceSlot> {
        let mut group = DeviceSlot::parallel(DeviceId(2));
        let slot = group.add_path("Dirty").unwrap();
        let path = Some(PathRef {
            device: DeviceId(2),
            slot,
        });
        let fx = |id, ty, path| DeviceSlot {
            path,
            ..DeviceSlot::builtin(DeviceId(id), ty)
        };
        vec![
            fx(1, "eq", None),
            group,
            fx(3, "saturation", path),
            fx(4, "eq", path),
            fx(5, "limiter", None),
        ]
    }

    fn dirty() -> Option<PathRef> {
        Some(PathRef {
            device: DeviceId(2),
            slot: 1,
        })
    }

    #[test]
    fn effects_play_where_they_belong() {
        let mut c = chain();
        assert_eq!(chain_at(&c, None), [0, 1, 4]);
        assert_eq!(chain_at(&c, dirty()), [2, 3]);
        // Without its path an effect goes back to the main chain, and nothing nests.
        c[1].paths.truncate(1);
        assert_eq!(chain_at(&c, None), [0, 1, 2, 3, 4]);
        let mut c = chain();
        c[2] = DeviceSlot {
            path: dirty(),
            ..DeviceSlot::parallel(DeviceId(3))
        };
        assert_eq!(chain_at(&c, None), [0, 1, 2, 4]);
    }

    #[test]
    fn a_new_path_is_quiet_and_there_are_sixteen() {
        let mut d = DeviceSlot::parallel(DeviceId(2));
        assert_eq!(d.param(id::level(0)), None);
        for n in 1..SLOTS as u8 {
            assert_eq!(d.add_path("More"), Some(n));
            assert_eq!(d.param(id::level(n)), Some(NEW_PATH_DB));
        }
        assert_eq!(d.add_path("One too many"), None);
        d.paths.remove(4);
        assert_eq!(d.add_path("Again"), Some(4));
    }

    #[test]
    fn a_parallel_device_leaves_with_its_paths() {
        let ids = |c: &[DeviceSlot]| c.iter().map(|d| d.id.0).collect::<Vec<_>>();
        let mut c = chain();
        remove_device(&mut c, DeviceId(2));
        assert_eq!(ids(&c), [1, 5]);
        let mut c = chain();
        assert_eq!(ids(&take_device(&mut c, DeviceId(2))), [2, 3, 4]);
        assert_eq!(ids(&c), [1, 5]);
        let mut c = chain();
        let one = take_device(&mut c, DeviceId(4));
        assert_eq!((ids(&one), one[0].path), (vec![4], None));
        assert_eq!(ids(&c), [1, 2, 3, 5]);
        assert!(take_device(&mut c, DeviceId(99)).is_empty());
    }

    #[test]
    fn a_removed_path_takes_its_effects_and_its_automation_along() {
        let lane = |param| AutomationLane {
            target: ParamTarget::Device {
                device: DeviceId(2),
                param,
            },
            points: Vec::new(),
            mode: crate::AutoMode::default(),
        };
        let mut p = Project::default();
        p.tracks.push(Track {
            id: TrackId(1),
            devices: chain(),
            automation: vec![lane(id::level(0)), lane(id::level(1)), lane(id::LOW_SPLIT)],
            ..Track::default()
        });
        let before = p.clone();
        let mut edit = remove_path_edit(&p, TrackId(1), DeviceId(2), 1).unwrap();
        assert_eq!(edit.label(), "Devices");
        edit.apply(&mut p).unwrap();
        let t = &p.tracks[0];
        assert_eq!(t.devices.len(), 3);
        assert_eq!(t.devices[1].param(id::level(1)), None);
        assert_eq!(t.automation, [lane(id::level(0)), lane(id::LOW_SPLIT)]);
        // Undo brings everything back.
        edit.apply(&mut p).unwrap();
        assert_eq!(p, before);
        assert!(remove_path_edit(&p, TrackId(1), DeviceId(2), 9).is_none());
    }

    #[test]
    fn a_copied_track_has_its_own_paths_and_files_stay_small() {
        let mut p = Project::default();
        p.tracks.push(Track {
            id: TrackId(1),
            devices: chain(),
            ..Track::default()
        });
        p.next_id = 50;
        let (copy, _) = p.duplicate_track(TrackId(1)).unwrap();
        let group = copy.devices[1].id;
        assert_ne!(group, DeviceId(2));
        let inside = chain_at(
            &copy.devices,
            Some(PathRef {
                device: group,
                slot: 1,
            }),
        );
        assert_eq!(inside, [2, 3]);
        // Devices without paths are written as before.
        let plain = ron::to_string(&DeviceSlot::builtin(DeviceId(1), "eq")).unwrap();
        assert!(!plain.contains("path"), "{plain}");
        let text = ron::to_string(&copy).unwrap();
        assert_eq!(ron::from_str::<Track>(&text).unwrap(), copy);
    }

    #[test]
    fn a_new_path_gets_a_name_of_its_own() {
        let mut d = DeviceSlot::parallel(DeviceId(1));
        for name in ["Path 2", "Path 3"] {
            assert_eq!(d.free_path_name(), name);
            d.add_path(name);
        }
        d.paths.remove(1);
        assert_eq!(d.free_path_name(), "Path 4");
        assert!(!d.uses_bands());
        assert!(DeviceSlot::parallel_bands(DeviceId(1)).uses_bands());
    }
}
