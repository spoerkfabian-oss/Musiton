//! Parallel effect paths in the assistant's language: adding, finding and listing them.

use musiton_core::ids::DeviceId;
use musiton_project::parallel::remove_path_edit;
use musiton_project::{DeviceSlot, Edit, PathRef, Project, Track};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::ai::{find_track, TrackRef};

/// A path of a parallel device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PathSpec {
    /// Index of the parallel device in the track's chain.
    pub device: usize,
    /// Name of the path, or its number (1 = the first).
    pub path: String,
}

fn parallel_at(t: &Track, index: usize) -> Result<&DeviceSlot, String> {
    let d = t.devices.get(index).filter(|d| d.is_parallel());
    d.ok_or_else(|| format!("device {index} of {} is not a parallel device", t.name))
}

/// The path `spec` means on `t`.
pub(crate) fn find_path(t: &Track, spec: &PathSpec) -> Result<PathRef, String> {
    let d = parallel_at(t, spec.device)?;
    let named = d
        .paths
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(&spec.path));
    let number = || spec.path.parse::<u8>().ok()?.checked_sub(1);
    let found = named.or_else(|| {
        let slot = number()?;
        d.paths.iter().find(|p| p.slot == slot)
    });
    let slot = found.map(|p| p.slot).ok_or_else(|| {
        let names: Vec<&str> = d.paths.iter().map(|p| p.name.as_str()).collect();
        format!("no path {}; it has {}", spec.path, names.join(", "))
    })?;
    Ok(PathRef { device: d.id, slot })
}

/// Adds a parallel device to the end of `track`'s chain.
pub(crate) fn add_parallel(
    p: &mut Project,
    track: &TrackRef,
    bands: bool,
) -> Result<(Edit, Value), String> {
    let id = find_track(p, track)?;
    let new = DeviceId(p.alloc_id());
    let d = if bands {
        DeviceSlot::parallel_bands(new)
    } else {
        DeviceSlot::parallel(new)
    };
    let mut devices = p.track(id).ok_or("no track")?.devices.clone();
    let out = json!({"device": devices.len(), "paths": names(&d)});
    devices.push(d);
    Ok((Edit::SetDevices { track: id, devices }, out))
}

/// Adds a path called `name` to the parallel device at `index`.
pub(crate) fn add_path(
    p: &Project,
    track: &TrackRef,
    index: usize,
    name: &str,
) -> Result<(Edit, Value), String> {
    let id = find_track(p, track)?;
    let t = p.track(id).ok_or("no track")?;
    let mut d = parallel_at(t, index)?.clone();
    let name = name.trim();
    if name.is_empty() {
        return Err("a path needs a name".into());
    }
    let slot = d.add_path(name).ok_or("this device has all its paths")?;
    let mut devices = t.devices.clone();
    devices[index] = d;
    let out = json!({"path": slot + 1});
    Ok((Edit::SetDevices { track: id, devices }, out))
}

/// Removes a path with its effects.
pub(crate) fn remove_path(
    p: &Project,
    track: &TrackRef,
    spec: &PathSpec,
) -> Result<(Edit, Value), String> {
    let id = find_track(p, track)?;
    let t = p.track(id).ok_or("no track")?;
    let at = find_path(t, spec)?;
    if parallel_at(t, spec.device)?.paths.len() == 1 {
        return Err("the last path stays; remove the device instead".into());
    }
    let edit = remove_path_edit(p, id, at.device, at.slot).ok_or("no such path")?;
    Ok((edit, json!({})))
}

fn names(d: &DeviceSlot) -> Value {
    let path = |p: &musiton_project::ParallelPath| json!({"path": p.slot + 1, "name": p.name});
    d.paths.iter().map(path).collect()
}

/// The paths of a parallel device as `[{"path", "name"}]` (`null` for other devices).
pub fn paths_json(d: &DeviceSlot) -> Value {
    d.is_parallel().then(|| names(d)).into()
}

/// The path `d` is in as `{"device", "path"}` (`null` in the main chain).
pub fn in_path_json(t: &Track, d: &DeviceSlot) -> Value {
    let at = musiton_project::parallel::place_of(&t.devices, d);
    let device = |at: PathRef| t.devices.iter().position(|x| x.id == at.device);
    at.map(|at| json!({"device": device(at), "path": at.slot + 1}))
        .into()
}
