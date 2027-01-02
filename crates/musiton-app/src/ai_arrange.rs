//! Arranging in the assistant's language: order, colour and folder of tracks, devices on and
//! off and in another order, clip length, level and fades, loop, markers, time signatures,
//! tempo changes, modulators, and audio files as clips.

use musiton_core::ids::{AssetId, ClipId, MarkerId};
use musiton_core::modulation::{Adsr, LfoRate, LfoShape};
use musiton_core::time::{MeterChange, TempoPoint, TimeSig, BPM_RANGE};
use musiton_core::{TempoMap, Tick};
use musiton_project::clip_edit;
use musiton_project::snap::Snap;
use musiton_project::{
    Asset, AudioClip, Clip, DeviceSlot, Edit, Marker, ModKind, ModTarget, Modulator, Project,
    Track, TrackKind,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::ai::{beat_tick, find_clip, find_track, is_off, param_target, SamplesEdit, TrackRef};

type Done = Result<(Edit, Value), String>;

/// What `edit_track` changes; what is missing stays.
#[derive(Debug, Clone, Deserialize)]
pub struct TrackChange {
    /// The track.
    pub track: TrackRef,
    /// "#rrggbb".
    #[serde(default)]
    pub color: Option<String>,
    /// Its place among all tracks (1 = the top).
    #[serde(default)]
    pub position: Option<usize>,
    /// The folder it goes into, or "none".
    #[serde(default)]
    pub folder: Option<TrackRef>,
}

fn color(text: &str) -> Result<[u8; 3], String> {
    let bad = || format!("{text} is not a colour like #3a7bd5");
    let hex = text.trim().trim_start_matches('#');
    if hex.len() != 6 {
        return Err(bad());
    }
    let n = u32::from_str_radix(hex, 16).map_err(|_| bad())?;
    let [_, r, g, b] = n.to_be_bytes();
    Ok([r, g, b])
}

pub(crate) fn edit_track(p: &Project, c: &TrackChange) -> Done {
    let id = find_track(p, &c.track)?;
    let mut edits = Vec::new();
    if let Some(text) = &c.color {
        let color = color(text)?;
        edits.push(Edit::SetTrackColor { id, color });
    }
    // The order after the folder's own moves decides where the track is then.
    let mut moved = p.clone();
    if let Some(folder) = &c.folder {
        let folder = match is_off(folder) {
            true => None,
            false => Some(find_track(p, folder)?),
        };
        if let Some(f) = folder {
            let t = p.track(f).ok_or("no track")?;
            if t.kind != TrackKind::Folder {
                return Err(format!("{} is not a folder", t.name));
            }
        }
        let edit = musiton_ui::arrange::folder_edit(p, id, folder)
            .ok_or("a folder cannot go into itself")?;
        edit.clone().apply(&mut moved).map_err(|e| e.to_string())?;
        edits.push(edit);
    }
    if let Some(place) = c.position {
        let to = place.checked_sub(1).ok_or("position starts at 1")?;
        if let Some(edit) = musiton_ui::arrange::place_edit(&moved, id, to) {
            edit.clone().apply(&mut moved).map_err(|e| e.to_string())?;
            edits.push(edit);
        }
    }
    let position = moved.track_index(id).map(|i| i + 1);
    if edits.is_empty() && c.position.is_none() {
        return Err("nothing to change: give a color, position or folder".into());
    }
    Ok((Edit::Batch(edits), json!({"position": position})))
}

pub(crate) fn add_folder(p: &mut Project, name: String) -> Done {
    let index = p.tracks.len();
    let track = musiton_ui::arrange::new_track(p, name, TrackKind::Folder, index);
    let out = json!({"track": track.id.0});
    let track = Some(track);
    Ok((Edit::AddTrack { index, track }, out))
}

/// What `edit_device` changes.
#[derive(Debug, Clone, Deserialize)]
pub struct DeviceChange {
    /// The track.
    pub track: TrackRef,
    /// Index in the chain.
    pub device: usize,
    /// It is a MIDI effect.
    #[serde(default)]
    pub midi: bool,
    /// Switch it on or off.
    #[serde(default)]
    pub on: Option<bool>,
    /// Its new index.
    #[serde(default)]
    pub to: Option<usize>,
}

pub(crate) fn edit_device(p: &Project, c: &DeviceChange) -> Done {
    let id = find_track(p, &c.track)?;
    let t = p.track(id).ok_or("no track")?;
    let mut devices: Vec<DeviceSlot> = if c.midi {
        t.midi_effects.clone()
    } else {
        t.devices.clone()
    };
    let Some(d) = devices.get_mut(c.device) else {
        return Err(format!("{} has no device {}", t.name, c.device));
    };
    if c.on.is_none() && c.to.is_none() {
        return Err("nothing to change: give on or to".into());
    }
    if let Some(on) = c.on {
        d.bypass = !on;
    }
    if let Some(to) = c.to {
        let instrument = !c.midi && t.kind == TrackKind::Instrument;
        if instrument && (c.device == 0 || to == 0) {
            return Err("the instrument stays at index 0".into());
        }
        if to >= devices.len() {
            return Err(format!("the last index is {}", devices.len() - 1));
        }
        if devices[c.device].path != devices[to].path {
            return Err("both places must be in the same path".into());
        }
        let d = devices.remove(c.device);
        devices.insert(to, d);
    }
    let edit = if c.midi {
        Edit::SetMidiEffects { track: id, devices }
    } else {
        Edit::SetDevices { track: id, devices }
    };
    Ok((edit, json!({"device": c.to.unwrap_or(c.device)})))
}

/// What `edit_clip` changes.
#[derive(Debug, Clone, Deserialize)]
pub struct ClipChange {
    /// The track.
    pub track: TrackRef,
    /// Clip id.
    #[serde(default)]
    pub clip: Option<u64>,
    /// Or the bar it is at.
    #[serde(default)]
    pub bar: Option<f64>,
    /// New length in bars.
    #[serde(default)]
    pub bars: Option<f64>,
    /// Level of an audio clip (dB).
    #[serde(default)]
    pub gain_db: Option<f32>,
    /// Fade-in of an audio clip in beats.
    #[serde(default)]
    pub fade_in: Option<f64>,
    /// Fade-out of an audio clip in beats.
    #[serde(default)]
    pub fade_out: Option<f64>,
    /// An audio clip is silent.
    #[serde(default)]
    pub muted: Option<bool>,
    /// Cut it in two at this bar.
    #[serde(default)]
    pub split_at: Option<f64>,
    /// Frames and sample rate of the clip's audio file, when the app knows them: a clip does
    /// not get longer than its file, and is cut at the right place in it.
    #[serde(skip)]
    pub file: Option<(usize, u32)>,
}

pub(crate) fn edit_clip(p: &mut Project, c: &ClipChange) -> Done {
    let track = find_track(p, &c.track)?;
    let old = find_clip(p, track, c.clip, c.bar)?;
    let meter = p.meter();
    let rate = f64::from(c.file.map_or(p.sample_rate, |(_, rate)| rate).max(1));
    let mut clip = old.clone();
    if let Some(bars) = c.bars {
        if !(bars > 0.0 && bars <= 10_000.0) {
            return Err("bars must be above 0".into());
        }
        let end = meter.at_bars(meter.bars_at(clip.start()) + bars);
        let delta = (end.0 - clip.end().0) as f64;
        clip = clip_edit::trimmed_end(
            &clip,
            delta,
            Snap::Off,
            &meter,
            &p.tempo,
            rate,
            c.file.map(|(frames, _)| frames),
        );
    }
    let audio = c.gain_db.is_some() || c.muted.is_some();
    let fades = c.fade_in.is_some() || c.fade_out.is_some();
    match &mut clip {
        Clip::Audio(a) => {
            a.gain_db = c.gain_db.map_or(a.gain_db, |g| g.clamp(-60.0, 24.0));
            a.muted = c.muted.unwrap_or(a.muted);
            let ticks = |beats: f64| crate::ai::ticks_of(beats.max(0.0));
            // Both together never reach beyond the clip; the fade-in goes first.
            let fade_in = c.fade_in.map_or(a.fade_in.0, ticks).min(a.length.0);
            let fade_out = c.fade_out.map_or(a.fade_out.0, ticks);
            a.fade_in = Tick(fade_in);
            a.fade_out = Tick(fade_out.min(a.length.0 - fade_in));
        }
        Clip::Midi(_) if audio || fades => {
            return Err("only audio clips have a level, fades and mute".into());
        }
        Clip::Midi(_) => {}
    }
    let mut out = json!({"clip": clip.id().0});
    let mut edits = Vec::new();
    if let Some(bar) = c.split_at {
        let at = beat_tick(&meter, bar, 0.0)?;
        let right = ClipId(p.alloc_id());
        let (l, r) = clip_edit::split(&clip, at, right, &p.tempo, rate)
            .ok_or_else(|| format!("bar {bar} is not inside the clip"))?;
        out["right_clip"] = json!(right.0);
        clip = l;
        let clip = Some(r);
        edits.push(Edit::AddClip { track, clip });
    }
    if clip == old && edits.is_empty() {
        return Err("nothing to change".into());
    }
    edits.insert(0, Edit::ReplaceClip { track, clip });
    Ok((Edit::Batch(edits), out))
}

pub(crate) fn set_loop(p: &Project, bar: Option<f64>, bars: Option<f64>) -> Done {
    let range = match (bar, bars) {
        (None, None) => None,
        (Some(bar), Some(bars)) if bars > 0.0 => {
            let meter = p.meter();
            let start = beat_tick(&meter, bar, 0.0)?;
            Some((start, beat_tick(&meter, bar + bars, 0.0)?))
        }
        _ => return Err("give bar and bars (above 0), or neither to switch the loop off".into()),
    };
    Ok((Edit::SetLoop(range), json!({})))
}

/// A named place in the song.
#[derive(Debug, Clone, Deserialize)]
pub struct MarkerSpec {
    /// Bar (1 = song start).
    pub bar: f64,
    /// Name.
    pub name: String,
}

pub(crate) fn set_markers(p: &mut Project, markers: &[MarkerSpec]) -> Done {
    let meter = p.meter();
    let gone = p.markers.iter().map(|m| m.id);
    let mut edits: Vec<Edit> = gone
        .map(|id| Edit::RemoveMarker { id, removed: None })
        .collect();
    for m in markers {
        let tick = beat_tick(&meter, m.bar, 0.0)?;
        let id = MarkerId(p.alloc_id());
        let name = m.name.clone();
        edits.push(Edit::AddMarker(Some(Marker { id, tick, name })));
    }
    Ok((Edit::Batch(edits), json!({"markers": markers.len()})))
}

pub(crate) fn set_time_signature(p: &Project, beats: u8, unit: u8, bar: Option<i64>) -> Done {
    if !(1..=32).contains(&beats) || ![1, 2, 4, 8, 16, 32].contains(&unit) {
        return Err("a time signature is 1–32 over 1, 2, 4, 8, 16 or 32".into());
    }
    let sig = TimeSig::new(beats, unit);
    let bar = bar.unwrap_or(1);
    if !(1..=1_000_000).contains(&bar) {
        return Err("bar goes from 1 to 1000000".into());
    }
    if bar == 1 {
        return Ok((Edit::SetTimeSig(sig), json!({})));
    }
    let mut changes = p.meter_changes.clone();
    changes.retain(|c| c.bar != bar);
    changes.push(MeterChange { bar, sig });
    changes.sort_by_key(|c| c.bar);
    Ok((Edit::SetMeterChanges(changes), json!({})))
}

/// The tempo of the whole song, or from `bar` on; with `ramp` it glides to the next change.
pub(crate) fn set_tempo(p: &Project, bpm: f64, bar: Option<f64>, ramp: bool) -> Done {
    if !(BPM_RANGE.0..=BPM_RANGE.1).contains(&bpm) {
        return Err(format!("tempo must be {}–{} BPM", BPM_RANGE.0, BPM_RANGE.1));
    }
    let Some(bar) = bar else {
        if ramp {
            return Err("a ramp needs the bar where it starts".into());
        }
        return Ok((Edit::SetTempo(TempoMap::constant(bpm)), json!({})));
    };
    let tick = beat_tick(&p.meter(), bar, 0.0)?;
    let mut points = p.tempo.points().to_vec();
    points.retain(|x| x.tick != tick);
    if ramp && points.iter().all(|x| x.tick < tick) {
        return Err("no later tempo change to glide to: add that one first".into());
    }
    points.push(TempoPoint { tick, bpm, ramp });
    Ok((Edit::SetTempo(TempoMap::from_points(points)), json!({})))
}

/// What a modulator moves.
#[derive(Debug, Clone, Deserialize)]
pub struct TargetSpec {
    /// Index of the device; without one the parameter is "volume" or "pan".
    #[serde(default)]
    pub device: Option<usize>,
    /// The device is a MIDI effect.
    #[serde(default)]
    pub midi: bool,
    /// Parameter name.
    pub param: String,
    /// How far, as a share of the knob's way (−1..1).
    pub amount: f32,
}

/// What `set_modulator` does.
#[derive(Debug, Clone, Deserialize)]
pub struct ModulatorChange {
    /// The track.
    pub track: TrackRef,
    /// Which one to change; without it a new one is made.
    #[serde(default)]
    pub index: Option<usize>,
    /// Remove it.
    #[serde(default)]
    pub remove: bool,
    /// "lfo", "envelope" or "macro" (new ones need it).
    #[serde(default)]
    pub kind: Option<String>,
    /// LFO: its shape.
    #[serde(default)]
    pub shape: Option<String>,
    /// LFO: beats per cycle.
    #[serde(default)]
    pub beats: Option<f32>,
    /// LFO: cycles per second instead.
    #[serde(default)]
    pub hz: Option<f32>,
    /// Envelope: attack, decay and release in seconds, sustain 0..1.
    #[serde(default)]
    pub attack: Option<f32>,
    /// See `attack`.
    #[serde(default)]
    pub decay: Option<f32>,
    /// See `attack`.
    #[serde(default)]
    pub sustain: Option<f32>,
    /// See `attack`.
    #[serde(default)]
    pub release: Option<f32>,
    /// Macro: where its knob is, 0..1.
    #[serde(default)]
    pub value: Option<f32>,
    /// What it moves, in place of what it moved before.
    #[serde(default)]
    pub targets: Option<Vec<TargetSpec>>,
}

fn new_kind(name: &str) -> Result<ModKind, String> {
    Ok(match name.to_ascii_lowercase().as_str() {
        "lfo" => ModKind::Lfo {
            shape: LfoShape::default(),
            rate: LfoRate::default(),
            phase: 0.0,
        },
        "envelope" => ModKind::Envelope(Adsr::default()),
        "macro" => ModKind::Macro { value: 0.0 },
        _ => return Err(format!("no modulator {name}; lfo, envelope or macro")),
    })
}

pub(crate) fn set_modulator(p: &Project, c: &ModulatorChange) -> Done {
    let track = find_track(p, &c.track)?;
    let t = p.track(track).ok_or("no track")?;
    let mut modulators = t.modulators.clone();
    if let Some(i) = c.index.filter(|i| *i >= modulators.len()) {
        return Err(format!("{} has no modulator {i}", t.name));
    }
    if c.remove {
        modulators.remove(c.index.ok_or("give the index of the modulator to remove")?);
        return Ok((Edit::SetModulators { track, modulators }, json!({})));
    }
    let index = match c.index {
        Some(i) => i,
        None => {
            let kind = c.kind.as_deref().ok_or("a new modulator needs a kind")?;
            modulators.push(Modulator::new(new_kind(kind)?));
            modulators.len() - 1
        }
    };
    let m = &mut modulators[index];
    if let (Some(_), Some(kind)) = (c.index, &c.kind) {
        let kind = new_kind(kind)?;
        if kind.label() != m.kind.label() {
            m.kind = kind;
        }
    }
    match &mut m.kind {
        ModKind::Lfo { shape, rate, .. } => {
            if let Some(name) = &c.shape {
                let plain = |s: &str| s.to_lowercase().replace([' ', '_', '-'], "");
                let mut all = LfoShape::ALL.into_iter();
                *shape = all
                    .find(|s| plain(&format!("{s:?}")) == plain(name))
                    .ok_or_else(|| format!("no shape {name}; one of {}", names(&LfoShape::ALL)))?;
            }
            match (c.beats, c.hz) {
                (Some(_), Some(_)) => return Err("give beats or hz, not both".into()),
                (Some(b), None) => *rate = LfoRate::Beats(b.clamp(0.0625, 256.0)),
                (None, Some(hz)) => *rate = LfoRate::Hz(hz.clamp(0.01, 50.0)),
                (None, None) => {}
            }
        }
        ModKind::Envelope(e) => {
            let secs = |new: Option<f32>, old: f32| new.map_or(old, |x| x.clamp(0.0, 20.0));
            e.attack = secs(c.attack, e.attack);
            e.decay = secs(c.decay, e.decay);
            e.release = secs(c.release, e.release);
            e.sustain = c.sustain.map_or(e.sustain, |x| x.clamp(0.0, 1.0));
        }
        ModKind::Macro { value } => {
            *value = c.value.map_or(*value, |x| x.clamp(0.0, 1.0));
        }
    }
    if let Some(targets) = &c.targets {
        m.targets = targets
            .iter()
            .map(|s| {
                let (target, _) = param_target(t, s.device.map(|d| (d, s.midi)), &s.param)?;
                let amount = s.amount.clamp(-1.0, 1.0);
                Ok(ModTarget { target, amount })
            })
            .collect::<Result<_, String>>()?;
    }
    Ok((
        Edit::SetModulators { track, modulators },
        json!({"modulator": index}),
    ))
}

fn names<T: std::fmt::Debug>(all: &[T]) -> String {
    let names: Vec<String> = all.iter().map(|x| format!("{x:?}")).collect();
    names.join(", ")
}

/// The modulators of a track, as `set_modulator` counts them.
pub fn modulators_json(t: &Track) -> Value {
    let one = |(i, m): (usize, &Modulator)| {
        json!({"index": i, "kind": m.kind.label(), "settings": format!("{:?}", m.kind),
            "targets": m.targets.len()})
    };
    t.modulators.iter().enumerate().map(one).collect()
}

/// Markers and loop of the song, as `set_markers` and `set_loop` take them.
pub fn places_json(p: &Project) -> Value {
    let meter = p.meter();
    let bar = |t: Tick| meter.bars_at(t) + 1.0;
    let markers: Vec<Value> = p
        .markers
        .iter()
        .map(|m| json!({"bar": bar(m.tick), "name": m.name}))
        .collect();
    let range = p
        .loop_range
        .map(|(a, b)| json!({"bar": bar(a), "bars": bar(b) - bar(a)}));
    json!({"markers": markers, "loop": range})
}

/// Copies the audio file at `path` into the song folder `dir` and puts it at `bar` of an audio
/// track, or of a new one named after the file.
pub fn import_audio(
    p: &mut Project,
    dir: Option<&std::path::Path>,
    path: &str,
    track: Option<&TrackRef>,
    bar: f64,
) -> Result<SamplesEdit, String> {
    let file = std::path::Path::new(path);
    if !file.is_absolute() || !file.is_file() {
        return Err(format!("{path} is not the absolute path of a file"));
    }
    let start = beat_tick(&p.meter(), bar, 0.0)?;
    let on = track.map(|t| find_track(p, t)).transpose()?;
    if let Some(t) = on.and_then(|id| p.track(id)) {
        if t.kind != TrackKind::Audio {
            return Err(format!("{} is not an audio track", t.name));
        }
    }
    let dir = dir.ok_or(
        "the song is not saved yet: audio files are copied into the song folder, so save the \
         song first (save tool with a path)",
    )?;
    let im = musiton_io::file::import_audio(file, dir, p.sample_rate)
        .map_err(|e| format!("{path}: {e}"))?;
    let asset = AssetId(p.alloc_id());
    let clip = ClipId(p.alloc_id());
    let mut edits = vec![Edit::AddAsset(Some(Asset {
        id: asset,
        file: im.rel_path.clone(),
    }))];
    let track = match on {
        Some(id) => id,
        None => {
            let index = p.tracks.len();
            let name = file.file_stem().map(|s| s.to_string_lossy().into_owned());
            let name = name.unwrap_or_else(|| "Audio".into());
            let track = musiton_ui::arrange::new_track(p, name, TrackKind::Audio, index);
            let id = track.id;
            let track = Some(track);
            edits.push(Edit::AddTrack { index, track });
            id
        }
    };
    let secs = im.audio.frames() as f64 / f64::from(p.sample_rate.max(1));
    let from = p.tempo.tick_to_seconds(start.0 as f64);
    let end = p.tempo.seconds_to_tick(from + secs).round() as i64;
    edits.push(Edit::AddClip {
        track,
        clip: Some(Clip::Audio(AudioClip {
            id: clip,
            asset,
            start,
            length: Tick((end - start.0).max(1)),
            ..AudioClip::default()
        })),
    });
    let answer = json!({"track": track.0, "clip": clip.0, "file": im.rel_path, "seconds": secs});
    Ok(SamplesEdit {
        edit: Edit::Batch(edits),
        audio: vec![(asset, im.audio)],
        answer,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::{edit_for, SongEdit};
    use musiton_core::PPQ;

    /// Does one edit of the assistant; the edit must be undoable.
    fn run(p: &mut Project, edit: Value) -> Result<Value, String> {
        let parsed: SongEdit = serde_json::from_value(edit).unwrap();
        let mut with_ids = p.clone();
        let (mut edit, out) = edit_for(&mut with_ids, parsed)?;
        p.next_id = with_ids.next_id;
        let before = p.clone();
        edit.apply(p).unwrap();
        let after = p.clone();
        edit.revert(p).unwrap();
        assert_eq!(*p, before, "undo");
        edit.apply(p).unwrap();
        assert_eq!(*p, after, "redo");
        Ok(out)
    }

    fn song() -> Project {
        let mut p = Project::default();
        for name in ["Keys", "Bass", "Lead"] {
            let add = json!({"action": "add_track", "name": name, "instrument": "polysynth"});
            run(&mut p, add).unwrap();
        }
        p
    }

    fn order(p: &Project) -> Vec<&str> {
        p.tracks.iter().map(|t| t.name.as_str()).collect()
    }

    #[test]
    fn tracks_move_get_a_colour_and_go_into_folders() {
        let mut p = song();
        run(&mut p, json!({"action": "add_folder", "name": "Synths"})).unwrap();
        run(
            &mut p,
            json!({"action": "edit_track", "track": "Lead", "position": 1, "color": "#0a14FF"}),
        )
        .unwrap();
        assert_eq!(order(&p), ["Lead", "Keys", "Bass", "Synths"]);
        assert_eq!(p.tracks[0].color, [10, 20, 255]);
        run(
            &mut p,
            json!({"action": "edit_track", "track": "Keys", "folder": "Synths"}),
        )
        .unwrap();
        assert_eq!(order(&p), ["Lead", "Bass", "Synths", "Keys"]);
        assert_eq!(p.tracks[3].parent, Some(p.tracks[2].id));
        run(
            &mut p,
            json!({"action": "edit_track", "track": "Keys", "folder": "none"}),
        )
        .unwrap();
        assert_eq!(p.tracks[3].parent, None);
        // A folder takes its tracks along, and nothing lands between them.
        run(
            &mut p,
            json!({"action": "edit_track", "track": "Keys", "folder": "Synths"}),
        )
        .unwrap();
        run(
            &mut p,
            json!({"action": "edit_track", "track": "Synths", "position": 1}),
        )
        .unwrap();
        assert_eq!(order(&p), ["Synths", "Keys", "Lead", "Bass"]);
        let out = run(
            &mut p,
            json!({"action": "edit_track", "track": "Bass", "position": 2}),
        )
        .unwrap();
        assert_eq!(out["position"], 1);
        assert_eq!(order(&p), ["Bass", "Synths", "Keys", "Lead"]);
        run(
            &mut p,
            json!({"action": "edit_track", "track": "Keys", "position": 1}),
        )
        .unwrap();
        assert_eq!(
            order(&p),
            ["Bass", "Synths", "Keys", "Lead"],
            "it stays in its folder"
        );
        for bad in [
            json!({"action": "edit_track", "track": "Keys", "folder": "Bass"}),
            json!({"action": "edit_track", "track": "Synths", "folder": "Synths"}),
            json!({"action": "edit_track", "track": "Keys", "color": "red"}),
            json!({"action": "edit_track", "track": "Keys", "position": 0}),
            json!({"action": "edit_track", "track": "Keys"}),
        ] {
            assert!(run(&mut p, bad.clone()).is_err(), "{bad}");
        }
    }

    #[test]
    fn devices_change_places_and_are_switched_off() {
        let mut p = song();
        for e in ["eq", "delay", "reverb"] {
            run(
                &mut p,
                json!({"action": "add_effect", "track": "Keys", "effect": e}),
            )
            .unwrap();
        }
        run(
            &mut p,
            json!({"action": "edit_device", "track": "Keys", "device": 3, "to": 1, "on": false}),
        )
        .unwrap();
        let d = &p.tracks[0].devices;
        let types: Vec<&str> = d.iter().map(DeviceSlot::type_id).collect();
        assert_eq!(types, ["polysynth", "reverb", "eq", "delay"]);
        assert!(d[1].bypass && !d[2].bypass);
        for (device, to) in [(0, 2), (2, 0), (1, 4), (9, 1)] {
            let bad = json!({"action": "edit_device", "track": "Keys", "device": device, "to": to});
            assert!(run(&mut p, bad).is_err(), "{device} {to}");
        }
    }

    #[test]
    fn clips_are_resized_split_and_faded() {
        let mut p = song();
        run(
            &mut p,
            json!({"action": "add_clip", "track": "Keys", "bar": 3, "bars": 2,
            "notes": [{"pitch": 60, "beat": 0}, {"pitch": 62, "beat": 5}]}),
        )
        .unwrap();
        run(
            &mut p,
            json!({"action": "edit_clip", "track": "Keys", "bar": 3, "bars": 4}),
        )
        .unwrap();
        assert_eq!(p.tracks[0].clips[0].length(), Tick(16 * PPQ));
        let out = run(
            &mut p,
            json!({"action": "edit_clip", "track": "Keys", "bar": 3, "split_at": 4}),
        )
        .unwrap();
        let clips = &p.tracks[0].clips;
        assert_eq!(clips.len(), 2);
        assert_eq!(json!(clips[1].id().0), out["right_clip"]);
        assert_eq!(
            (clips[0].length(), clips[1].length()),
            (Tick(4 * PPQ), Tick(12 * PPQ))
        );
        for bad in [
            json!({"action": "edit_clip", "track": "Keys", "bar": 3, "gain_db": -3}),
            json!({"action": "edit_clip", "track": "Keys", "bar": 3, "split_at": 9}),
            json!({"action": "edit_clip", "track": "Keys", "bar": 3, "bars": 0}),
            json!({"action": "edit_clip", "track": "Keys", "bar": 3}),
        ] {
            assert!(run(&mut p, bad.clone()).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_audio_file_becomes_a_clip_with_level_and_fades() {
        let dir = std::env::temp_dir().join(format!("musiton_ai_arrange_{}", std::process::id()));
        let song_dir = dir.join("song");
        std::fs::create_dir_all(&song_dir).unwrap();
        let file = dir.join("hit.wav");
        let audio = musiton_core::audio::AudioData {
            sample_rate: 48_000,
            channels: vec![vec![0.1; 48_000]],
        };
        musiton_io::file::write_wav(&audio, &file).unwrap();
        let path = file.to_str().unwrap();
        let mut p = song();
        assert!(
            import_audio(&mut p, None, path, None, 1.0).is_err(),
            "not saved"
        );
        let keys = TrackRef::Name("Keys".into());
        assert!(import_audio(&mut p, Some(&song_dir), path, Some(&keys), 1.0).is_err());
        let mut done = import_audio(&mut p, Some(&song_dir), path, None, 2.0).unwrap();
        done.edit.apply(&mut p).unwrap();
        assert_eq!(p.tracks[3].name, "hit");
        // One second at 120 BPM is two beats.
        assert_eq!(p.tracks[3].clips[0].length(), Tick(2 * PPQ));
        run(
            &mut p,
            json!({"action": "edit_clip", "track": "hit", "bar": 2, "gain_db": -6,
            "fade_in": 1.5, "fade_out": 1, "muted": true}),
        )
        .unwrap();
        // Not longer than its file, when its length is known.
        let change = ClipChange {
            bars: Some(16.0),
            file: Some((48_000, 48_000)),
            ..serde_json::from_value(json!({"track": "hit", "bar": 2})).unwrap()
        };
        let edit = edit_clip(&mut p.clone(), &change);
        assert!(edit.is_err(), "already as long as the file");
        // A file at half the rate: one beat (half a second) into it are 12 000 frames.
        let change = ClipChange {
            bars: None,
            split_at: Some(2.25),
            file: Some((24_000, 24_000)),
            ..change
        };
        let mut cut = p.clone();
        edit_clip(&mut cut, &change)
            .unwrap()
            .0
            .apply(&mut cut)
            .unwrap();
        let Clip::Audio(right) = &cut.tracks[3].clips[1] else {
            panic!("audio clip");
        };
        assert_eq!(right.source_offset.0, 12_000);
        let Clip::Audio(a) = &p.tracks[3].clips[0] else {
            panic!("audio clip");
        };
        assert_eq!((a.gain_db, a.muted), (-6.0, true));
        assert_eq!((a.fade_in.0, a.fade_out.0), (PPQ * 3 / 2, PPQ / 2));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn loop_markers_meter_and_tempo() {
        let mut p = song();
        run(
            &mut p,
            json!({"action": "set_time_signature", "beats": 3, "unit": 4, "bar": 3}),
        )
        .unwrap();
        run(&mut p, json!({"action": "set_loop", "bar": 2, "bars": 2})).unwrap();
        // Bar 2 has four beats, bar 3 three.
        assert_eq!(p.loop_range, Some((Tick(4 * PPQ), Tick(11 * PPQ))));
        run(&mut p, json!({"action": "set_loop"})).unwrap();
        assert_eq!(p.loop_range, None);
        for n in [2, 1] {
            let all: Vec<Value> = (0..n)
                .map(|i| json!({"bar": i + 1, "name": "Drop"}))
                .collect();
            run(&mut p, json!({"action": "set_markers", "markers": all})).unwrap();
            assert_eq!(p.markers.len(), n);
        }
        let ramp = json!({"action": "set_tempo", "bpm": 120, "bar": 1, "ramp": true});
        assert!(run(&mut p, ramp.clone()).is_err(), "nothing to glide to");
        let later = json!({"action": "set_tempo", "bpm": 140, "bar": 3});
        run(&mut p, later).unwrap();
        run(&mut p, ramp).unwrap();
        let middle = p.tempo.bpm_at(4.0 * PPQ as f64);
        assert!((middle - 130.0).abs() < 1e-6, "{middle}");
        run(&mut p, json!({"action": "set_tempo", "bpm": 90})).unwrap();
        assert_eq!(p.tempo.points().len(), 1);
        for bad in [
            json!({"action": "set_tempo", "bpm": 5}),
            json!({"action": "set_tempo", "bpm": 100, "ramp": true}),
            json!({"action": "set_time_signature", "beats": 4, "unit": 5}),
            json!({"action": "set_time_signature", "beats": 3, "unit": 4, "bar": i64::MAX}),
            json!({"action": "set_loop", "bar": 2}),
        ] {
            assert!(run(&mut p, bad.clone()).is_err(), "{bad}");
        }
    }

    #[test]
    fn modulators_are_made_changed_and_removed() {
        let mut p = song();
        run(
            &mut p,
            json!({"action": "add_effect", "track": "Keys", "effect": "delay"}),
        )
        .unwrap();
        run(&mut p, json!({"action": "set_modulator", "track": "Keys", "kind": "lfo", "shape": "saw up",
            "beats": 0.5, "targets": [{"device": 1, "param": "Mix", "amount": 0.4}, {"param": "pan", "amount": -2}]})).unwrap();
        let m = &p.tracks[0].modulators[0];
        assert_eq!(m.targets.len(), 2);
        assert_eq!(m.targets[1].amount, -1.0);
        assert!(
            matches!(m.kind, ModKind::Lfo { shape: LfoShape::SawUp, rate: LfoRate::Beats(b), .. } if b == 0.5)
        );
        run(
            &mut p,
            json!({"action": "set_modulator", "track": "Keys", "index": 0, "hz": 3}),
        )
        .unwrap();
        let m = &p.tracks[0].modulators[0];
        assert!(
            matches!(m.kind, ModKind::Lfo { shape: LfoShape::SawUp, rate: LfoRate::Hz(h), .. } if h == 3.0)
        );
        assert_eq!(m.targets.len(), 2, "what is not named stays");
        assert!(run(&mut p, json!({"action": "set_modulator", "track": "Keys"})).is_err());
        assert!(run(
            &mut p,
            json!({"action": "set_modulator", "track": "Keys", "index": 4, "hz": 3})
        )
        .is_err());
        run(
            &mut p,
            json!({"action": "set_modulator", "track": "Keys", "index": 0, "remove": true}),
        )
        .unwrap();
        assert!(p.tracks[0].modulators.is_empty());
    }
}
