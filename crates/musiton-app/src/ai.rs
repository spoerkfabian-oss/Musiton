//! Song edits for AI control (`musiton --mcp`, through the control port): add tracks,
//! instruments, effects, clips and notes, buses, outputs, sends and sidechains, set
//! parameters, mix and tempo. Each edit becomes one undo step, so a person can take back
//! whatever an assistant did.

use std::collections::BTreeMap;

use musiton_core::ids::{ClipId, DeviceId, TrackId};
use musiton_core::params::{ParamInfo, ParamKind};
use musiton_core::{TempoMap, Tick, PPQ};
use musiton_project::{
    Clip, DeviceSlot, Edit, MidiClip, Note, OutputRoute, Project, SendRoute, Track, TrackKind,
};
use serde::Deserialize;
use serde_json::{json, Value};

/// A track by id or by name.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum TrackRef {
    /// Track id.
    Id(u64),
    /// Track name (first match, case-insensitive).
    Name(String),
}

/// A key as a MIDI number or a name ("C4", "F#2", "Bb3").
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Pitch {
    /// MIDI key 0..127.
    Key(u8),
    /// Note name with octave (C4 = 60).
    Name(String),
}

fn one() -> f64 {
    1.0
}

fn velocity() -> u8 {
    100
}

/// One note, placed in beats from the clip start.
#[derive(Debug, Clone, Deserialize)]
pub struct NoteSpec {
    /// The key.
    pub pitch: Pitch,
    /// Start in beats from the clip start.
    pub beat: f64,
    /// Length in beats (default 1).
    #[serde(default = "one")]
    pub length: f64,
    /// Velocity 1..127 (default 100).
    #[serde(default = "velocity")]
    pub velocity: u8,
}

/// One change to the song.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum SongEdit {
    /// A new instrument track (or an audio track without `instrument`).
    AddTrack {
        /// Track name.
        name: String,
        /// Built-in instrument type id ("polysynth", "fm", …).
        #[serde(default)]
        instrument: Option<String>,
        /// Factory preset name.
        #[serde(default)]
        preset: Option<String>,
    },
    /// Delete a track.
    RemoveTrack {
        /// The track.
        track: TrackRef,
    },
    /// Replace an instrument track's instrument.
    SetInstrument {
        /// The track.
        track: TrackRef,
        /// Instrument type id.
        instrument: String,
        /// Factory preset name.
        #[serde(default)]
        preset: Option<String>,
    },
    /// Add an effect at the end of a track's chain.
    AddEffect {
        /// The track.
        track: TrackRef,
        /// Effect type id ("eq", "reverb", …).
        effect: String,
        /// Factory preset of the effect (see `get_catalog`); `params` then change single values.
        #[serde(default)]
        preset: Option<String>,
        /// Parameter values by name.
        #[serde(default)]
        params: BTreeMap<String, Value>,
    },
    /// Append all devices of an effect-chain preset to a track.
    AddChain {
        /// The track.
        track: TrackRef,
        /// Chain preset name (see `get_catalog`).
        chain: String,
    },
    /// Remove a device (index in the chain; 0 is the instrument on instrument tracks).
    RemoveDevice {
        /// The track.
        track: TrackRef,
        /// Index in the chain.
        device: usize,
    },
    /// Set a device parameter by name, in its own units (Hz, dB, %, or an option name).
    SetParam {
        /// The track.
        track: TrackRef,
        /// Index in the chain.
        device: usize,
        /// Parameter name.
        param: String,
        /// Value.
        value: Value,
    },
    /// Track volume, pan and mute.
    SetMix {
        /// The track.
        track: TrackRef,
        /// Volume in dB.
        #[serde(default)]
        volume_db: Option<f32>,
        /// Pan −1..1.
        #[serde(default)]
        pan: Option<f32>,
        /// Mute.
        #[serde(default)]
        mute: Option<bool>,
    },
    /// A new MIDI clip with notes.
    AddClip {
        /// The track.
        track: TrackRef,
        /// Start bar (1 = song start).
        bar: f64,
        /// Length in bars.
        bars: f64,
        /// The notes.
        #[serde(default)]
        notes: Vec<NoteSpec>,
    },
    /// Replace the notes of a MIDI clip.
    SetNotes {
        /// The track.
        track: TrackRef,
        /// Clip id.
        clip: u64,
        /// The notes.
        notes: Vec<NoteSpec>,
    },
    /// Delete a clip.
    RemoveClip {
        /// The track.
        track: TrackRef,
        /// Clip id.
        clip: u64,
    },
    /// One tempo for the whole song.
    SetTempo {
        /// Beats per minute.
        bpm: f64,
    },
    /// A new bus track at the end (like the arrangement's "+ Bus").
    AddBus {
        /// Track name.
        name: String,
    },
    /// Route a track's output to a bus or back to the master.
    SetOutput {
        /// The track.
        track: TrackRef,
        /// A bus track, or "master".
        output: TrackRef,
    },
    /// Choose the track a compressor's or gate's sidechain listens to.
    SetSidechain {
        /// The track.
        track: TrackRef,
        /// Index of the effect in the chain.
        device: usize,
        /// Source track; `None` (null) or "off" turns the sidechain off.
        #[serde(default)]
        source: Option<TrackRef>,
    },
    /// Add a send to a bus, or change the level of an existing one.
    AddSend {
        /// The sending track.
        track: TrackRef,
        /// The receiving bus track.
        bus: TrackRef,
        /// Send level in dB (default −6).
        #[serde(default)]
        level_db: Option<f32>,
        /// Taken before the fader.
        #[serde(default)]
        pre_fader: Option<bool>,
    },
}

/// Whether `r` names the master channel rather than a track.
fn is_master(r: &TrackRef) -> bool {
    matches!(r, TrackRef::Name(n) if n.eq_ignore_ascii_case("master"))
}

/// Whether `r` means "no track" ("off" / "none").
fn is_off(r: &TrackRef) -> bool {
    matches!(r, TrackRef::Name(n) if n.eq_ignore_ascii_case("off") || n.eq_ignore_ascii_case("none"))
}

/// The bus track `r` names, checked: a bus that `from` may route to without a loop.
fn find_bus(p: &Project, from: TrackId, r: &TrackRef) -> Result<TrackId, String> {
    let bus = find_track(p, r)?;
    let b = p.track(bus).ok_or("no track")?;
    if b.kind != TrackKind::Bus {
        return Err(format!("{} is not a bus track", b.name));
    }
    if !p.valid_bus_targets(from).contains(&bus) {
        return Err(format!(
            "routing into {} would create a feedback loop",
            b.name
        ));
    }
    Ok(bus)
}

/// MIDI key of a note name ("C4" = 60, "F#2", "Bb3", "C-1").
pub fn parse_pitch(p: &Pitch) -> Result<u8, String> {
    let name = match p {
        Pitch::Key(k) if *k <= 127 => return Ok(*k),
        Pitch::Key(k) => return Err(format!("key {k} is above 127")),
        Pitch::Name(n) => n.trim(),
    };
    let bad = || format!("not a note name: {name}");
    let mut chars = name.chars();
    let letter = chars.next().ok_or_else(bad)?.to_ascii_uppercase();
    let base: i32 = match letter {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return Err(bad()),
    };
    let rest: String = chars.collect();
    let shift = rest
        .chars()
        .take_while(|c| *c == '#' || *c == 'b')
        .fold(0, |s, c| s + if c == '#' { 1 } else { -1 });
    let octave: i32 = rest
        .trim_start_matches(['#', 'b'])
        .parse()
        .map_err(|_| bad())?;
    let key = (octave + 1) * 12 + base + shift;
    u8::try_from(key)
        .ok()
        .filter(|k| *k <= 127)
        .ok_or_else(|| format!("{name} is outside the MIDI range"))
}

fn find_track(p: &Project, r: &TrackRef) -> Result<TrackId, String> {
    let t = match r {
        TrackRef::Id(id) => p.track(TrackId(*id)),
        TrackRef::Name(n) => p.tracks.iter().find(|t| t.name.eq_ignore_ascii_case(n)),
    };
    t.map(|t| t.id).ok_or_else(|| format!("no track {r:?}"))
}

fn notes(specs: &[NoteSpec], length: i64) -> Result<Vec<Note>, String> {
    specs
        .iter()
        .map(|n| {
            let start = (n.beat * PPQ as f64).round() as i64;
            let len = (n.length * PPQ as f64).round().max(1.0) as i64;
            if start < 0 || start >= length {
                return Err(format!("note at beat {} is outside the clip", n.beat));
            }
            Ok(Note {
                pitch: parse_pitch(&n.pitch)?,
                velocity: n.velocity.clamp(1, 127),
                start: Tick(start),
                length: Tick(len.min(length - start)),
                channel: 0,
            })
        })
        .collect()
}

fn instrument_slot(p: &mut Project, ty: &str, preset: Option<&str>) -> Result<DeviceSlot, String> {
    let t = musiton_devices::instrument_type(ty).ok_or_else(|| {
        format!(
            "unknown instrument {ty}; choose from {}",
            musiton_devices::INSTRUMENTS.map(|t| t.type_id).join(", ")
        )
    })?;
    let mut slot = DeviceSlot::builtin(DeviceId(p.alloc_id()), t.type_id);
    if let Some(name) = preset {
        let (_, values) = t
            .presets
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .ok_or_else(|| format!("{ty} has no preset {name}"))?;
        for &(id, v) in *values {
            slot.set_param(id, Some(v));
        }
    }
    Ok(slot)
}

/// The value `value` means for `info` (a number in its units, an option name, on/off).
fn param_value(info: &ParamInfo, value: &Value) -> Result<f32, String> {
    let v = match (value, info.kind) {
        (Value::Bool(b), _) => f32::from(u8::from(*b)),
        (Value::String(s), ParamKind::Choice(opts)) => opts
            .iter()
            .position(|o| o.eq_ignore_ascii_case(s))
            .ok_or_else(|| format!("{} is one of {}", info.name, opts.join(", ")))?
            as f32,
        (Value::String(s), ParamKind::Toggle) => f32::from(u8::from(matches!(
            s.to_ascii_lowercase().as_str(),
            "on" | "true" | "yes" | "1"
        ))),
        (Value::Number(n), _) => n.as_f64().unwrap_or(0.0) as f32,
        _ => return Err(format!("no value for {}: {value}", info.name)),
    };
    Ok(v.clamp(info.min, info.max))
}

/// The parameters of the device at `index` on `t`.
fn device_params(t: &Track, index: usize) -> Result<(&DeviceSlot, &'static [ParamInfo]), String> {
    let d = t
        .devices
        .get(index)
        .ok_or_else(|| format!("{} has no device {index}", t.name))?;
    let instrument = index == 0 && t.kind == TrackKind::Instrument;
    let params = if instrument {
        musiton_devices::instrument_type(d.type_id()).map(|x| x.params)
    } else {
        musiton_devices::effect_type(d.type_id()).map(|x| x.params)
    };
    Ok((d, params.ok_or("plugin parameters cannot be set by name")?))
}

/// The undo step for `edit` and what to tell the caller (new ids).
pub fn edit_for(p: &mut Project, edit: SongEdit) -> Result<(Edit, Value), String> {
    let meter = p.meter();
    Ok(match edit {
        SongEdit::AddTrack {
            name,
            instrument,
            preset,
        } => {
            let id = TrackId(p.alloc_id());
            let (kind, devices) = match instrument {
                Some(ty) => (
                    TrackKind::Instrument,
                    vec![instrument_slot(p, &ty, preset.as_deref())?],
                ),
                None => (TrackKind::Audio, Vec::new()),
            };
            let colors = &musiton_ui::arrange::TRACK_COLORS;
            let track = Track {
                id,
                name,
                kind,
                color: colors[p.tracks.len() % colors.len()],
                devices,
                ..Track::default()
            };
            (
                Edit::AddTrack {
                    index: p.tracks.len(),
                    track: Some(track),
                },
                json!({"track": id.0}),
            )
        }
        SongEdit::RemoveTrack { track } => (
            Edit::RemoveTrack {
                id: find_track(p, &track)?,
                removed: None,
            },
            json!({}),
        ),
        SongEdit::SetInstrument {
            track,
            instrument,
            preset,
        } => {
            let id = find_track(p, &track)?;
            let slot = instrument_slot(p, &instrument, preset.as_deref())?;
            let t = p.track(id).ok_or("no track")?;
            if t.kind != TrackKind::Instrument {
                return Err(format!("{} is not an instrument track", t.name));
            }
            let mut devices = t.devices.clone();
            match devices.first_mut() {
                Some(first) => *first = slot,
                None => devices.push(slot),
            }
            (Edit::SetDevices { track: id, devices }, json!({}))
        }
        SongEdit::AddChain { track, chain } => {
            let id = find_track(p, &track)?;
            let c = musiton_devices::chains::chain(&chain).ok_or_else(|| {
                format!(
                    "unknown chain {chain}; choose from {}",
                    musiton_devices::chains::CHAINS
                        .iter()
                        .map(|c| c.name)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })?;
            let mut devices = p.track(id).ok_or("no track")?.devices.clone();
            let first = devices.len();
            for (type_id, values) in c.devices()? {
                let mut slot = DeviceSlot::builtin(DeviceId(p.alloc_id()), type_id);
                for (param, v) in values {
                    slot.set_param(param, Some(v));
                }
                devices.push(slot);
            }
            let count = devices.len() - first;
            (
                Edit::SetDevices { track: id, devices },
                json!({"first_device": first, "devices": count}),
            )
        }
        SongEdit::AddEffect {
            track,
            effect,
            preset,
            params,
        } => {
            let id = find_track(p, &track)?;
            let ty = musiton_devices::effect_type(&effect).ok_or_else(|| {
                format!(
                    "unknown effect {effect}; choose from {}",
                    musiton_devices::EFFECTS.map(|t| t.type_id).join(", ")
                )
            })?;
            let mut slot = DeviceSlot::builtin(DeviceId(p.alloc_id()), ty.type_id);
            if let Some(name) = &preset {
                let (_, values) = ty
                    .presets
                    .iter()
                    .find(|(n, _)| n.eq_ignore_ascii_case(name))
                    .ok_or_else(|| format!("{effect} has no preset {name}"))?;
                for &(id, v) in *values {
                    slot.set_param(id, Some(v));
                }
            }
            for (name, value) in &params {
                let info = ty
                    .params
                    .iter()
                    .find(|i| i.name.eq_ignore_ascii_case(name))
                    .ok_or_else(|| format!("{effect} has no parameter {name}"))?;
                slot.set_param(info.id.0, Some(param_value(info, value)?));
            }
            let t = p.track(id).ok_or("no track")?;
            let mut devices = t.devices.clone();
            devices.push(slot);
            let index = devices.len() - 1;
            (
                Edit::SetDevices { track: id, devices },
                json!({"device": index}),
            )
        }
        SongEdit::RemoveDevice { track, device } => {
            let id = find_track(p, &track)?;
            let t = p.track(id).ok_or("no track")?;
            if device >= t.devices.len() {
                return Err(format!("{} has no device {device}", t.name));
            }
            let mut devices = t.devices.clone();
            devices.remove(device);
            (Edit::SetDevices { track: id, devices }, json!({}))
        }
        SongEdit::SetParam {
            track,
            device,
            param,
            value,
        } => {
            let id = find_track(p, &track)?;
            let t = p.track(id).ok_or("no track")?;
            let (d, params) = device_params(t, device)?;
            let info = params
                .iter()
                .find(|i| i.name.eq_ignore_ascii_case(&param))
                .ok_or_else(|| {
                    format!(
                        "no parameter {param}; it has {}",
                        params.iter().map(|i| i.name).collect::<Vec<_>>().join(", ")
                    )
                })?;
            let v = param_value(info, &value)?;
            (
                Edit::SetDeviceParam {
                    track: id,
                    device: d.id,
                    param: info.id.0,
                    value: (v != info.default).then_some(v),
                },
                json!({"value": v}),
            )
        }
        SongEdit::SetMix {
            track,
            volume_db,
            pan,
            mute,
        } => {
            let id = find_track(p, &track)?;
            let mut strip = p.track(id).ok_or("no track")?.strip.clone();
            if let Some(v) = volume_db {
                strip.gain_db = v.clamp(-60.0, 6.0);
            }
            if let Some(v) = pan {
                strip.pan = v.clamp(-1.0, 1.0);
            }
            if let Some(v) = mute {
                strip.mute = v;
            }
            (
                Edit::SetStrip {
                    track: Some(id),
                    strip,
                },
                json!({}),
            )
        }
        SongEdit::AddClip {
            track,
            bar: at,
            bars,
            notes: specs,
        } => {
            let id = find_track(p, &track)?;
            if at < 1.0 || bars <= 0.0 {
                return Err("bar starts at 1 and the clip needs a length".into());
            }
            let start = meter.at_bars(at - 1.0);
            let length = meter.at_bars(at - 1.0 + bars).0 - start.0;
            let clip = ClipId(p.alloc_id());
            let midi = MidiClip {
                id: clip,
                start,
                length: Tick(length),
                notes: notes(&specs, length)?,
                cc: Vec::new(),
            };
            (
                Edit::AddClip {
                    track: id,
                    clip: Some(Clip::Midi(midi)),
                },
                json!({"clip": clip.0}),
            )
        }
        SongEdit::SetNotes {
            track,
            clip,
            notes: specs,
        } => {
            let id = find_track(p, &track)?;
            let t = p.track(id).ok_or("no track")?;
            let Some(Clip::Midi(old)) = t.clips.iter().find(|c| c.id() == ClipId(clip)) else {
                return Err(format!("{} has no MIDI clip {clip}", t.name));
            };
            let mut new = old.clone();
            new.notes = notes(&specs, new.length.0)?;
            (
                Edit::ReplaceClip {
                    track: id,
                    clip: Clip::Midi(new),
                },
                json!({}),
            )
        }
        SongEdit::RemoveClip { track, clip } => (
            Edit::RemoveClip {
                track: find_track(p, &track)?,
                clip: ClipId(clip),
                removed: None,
            },
            json!({}),
        ),
        SongEdit::SetTempo { bpm } => {
            if !(20.0..=400.0).contains(&bpm) {
                return Err("tempo must be 20–400 BPM".into());
            }
            (Edit::SetTempo(TempoMap::constant(bpm)), json!({}))
        }
        SongEdit::AddBus { name } => {
            let id = TrackId(p.alloc_id());
            let colors = &musiton_ui::arrange::TRACK_COLORS;
            let track = Track {
                id,
                name,
                kind: TrackKind::Bus,
                color: colors[p.tracks.len() % colors.len()],
                ..Track::default()
            };
            (
                Edit::AddTrack {
                    index: p.tracks.len(),
                    track: Some(track),
                },
                json!({"track": id.0}),
            )
        }
        SongEdit::SetOutput { track, output } => {
            let id = find_track(p, &track)?;
            let output = if is_master(&output) {
                OutputRoute::Master
            } else {
                OutputRoute::Bus(find_bus(p, id, &output)?)
            };
            (Edit::SetOutput { id, output }, json!({}))
        }
        SongEdit::SetSidechain {
            track,
            device,
            source,
        } => {
            let id = find_track(p, &track)?;
            let source = match source.filter(|s| !is_off(s)) {
                Some(s) => Some(find_track(p, &s)?),
                None => None,
            };
            let t = p.track(id).ok_or("no track")?;
            let d = t
                .devices
                .get(device)
                .ok_or_else(|| format!("{} has no device {device}", t.name))?;
            let instrument = device == 0 && t.kind == TrackKind::Instrument;
            let takes_sidechain = !instrument
                && musiton_devices::effect_type(d.type_id())
                    .is_some_and(|ty| ty.sidechain_param.is_some());
            if !takes_sidechain {
                return Err(format!(
                    "device {device} ({}) has no sidechain input; compressor and gate do",
                    d.type_id()
                ));
            }
            if let Some(src) = source {
                if !p.sidechain_ok(id, src) {
                    return Err(format!(
                        "{} cannot feed this sidechain (same track, folder, or a feedback loop)",
                        p.track(src).map_or("?", |x| x.name.as_str())
                    ));
                }
            }
            let mut devices = t.devices.clone();
            if let Some(x) = devices.get_mut(device) {
                x.sidechain = source;
            }
            (
                Edit::SetDevices { track: id, devices },
                json!({"sidechain": source.map(|s| s.0)}),
            )
        }
        SongEdit::AddSend {
            track,
            bus,
            level_db,
            pre_fader,
        } => {
            let id = find_track(p, &track)?;
            let bus = find_bus(p, id, &bus)?;
            let mut strip = p.track(id).ok_or("no track")?.strip.clone();
            let i = match strip.sends.iter().position(|s| s.target == bus) {
                Some(i) => i,
                None => {
                    strip.sends.push(SendRoute {
                        target: bus,
                        ..SendRoute::default()
                    });
                    strip.sends.len() - 1
                }
            };
            if let Some(s) = strip.sends.get_mut(i) {
                if let Some(v) = level_db {
                    s.level_db = v.clamp(-60.0, 6.0);
                }
                if let Some(v) = pre_fader {
                    s.pre_fader = v;
                }
            }
            (
                Edit::SetStrip {
                    track: Some(id),
                    strip,
                },
                json!({}),
            )
        }
    })
}

/// Where `t`'s output goes: "master" or the bus as `{"id", "name"}`.
pub fn output_json(p: &Project, t: &Track) -> Value {
    match t.output {
        OutputRoute::Master => json!("master"),
        OutputRoute::Bus(b) => json!({"id": b.0, "name": p.track(b).map(|x| x.name.as_str())}),
    }
}

/// `t`'s sends as `[{"bus", "name", "level_db", "pre_fader"}]`.
pub fn sends_json(p: &Project, t: &Track) -> Value {
    t.strip
        .sends
        .iter()
        .map(|s| {
            json!({"bus": s.target.0, "name": p.track(s.target).map(|x| x.name.as_str()),
                "level_db": s.level_db, "pre_fader": s.pre_fader})
        })
        .collect()
}

/// The sidechain source of `d` as `{"id", "name"}`, or null.
pub fn sidechain_json(p: &Project, d: &DeviceSlot) -> Value {
    d.sidechain.map_or(
        Value::Null,
        |s| json!({"id": s.0, "name": p.track(s).map(|x| x.name.as_str())}),
    )
}

/// Every built-in instrument and effect with its parameters (name, range, unit, options)
/// and preset names, for an assistant to choose from.
pub fn catalog() -> Value {
    let params = |ps: &[ParamInfo]| -> Vec<Value> {
        ps.iter()
            .map(|i| {
                let mut v = json!({"name": i.name, "min": i.min, "max": i.max,
                    "default": i.default, "unit": i.unit});
                if let ParamKind::Choice(o) = i.kind {
                    v["options"] = json!(o);
                }
                v
            })
            .collect()
    };
    json!({
        "instruments": musiton_devices::INSTRUMENTS.iter().map(|t| json!({
            "type": t.type_id, "name": t.name, "params": params(t.params),
            "presets": t.presets.iter().map(|(n, _)| *n).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "effects": musiton_devices::EFFECTS.iter().map(|t| json!({
            "type": t.type_id, "name": t.name, "params": params(t.params),
            "presets": t.presets.iter().map(|(n, _)| *n).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "chains": musiton_devices::chains::CHAINS.iter().map(|c| json!({
            "name": c.name, "about": c.about, "genres": c.genres,
            "effects": c.steps.iter().map(|s| match s {
                musiton_devices::chains::Step::Preset(e, p) => json!({"effect": e, "preset": p}),
                musiton_devices::chains::Step::Params(e, _) => json!({"effect": e}),
            }).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(p: &mut Project, json: Value) -> Value {
        let e: SongEdit = serde_json::from_value(json).unwrap();
        let (mut edit, out) = edit_for(p, e).unwrap();
        edit.apply(p).unwrap();
        out
    }

    #[test]
    fn effect_presets_and_chains_can_be_added() {
        let mut p = Project::default();
        let t = apply(
            &mut p,
            json!({"action": "add_track", "name": "Lead", "instrument": "polysynth"}),
        )["track"]
            .as_u64()
            .unwrap();
        // A preset, with one value changed by name.
        apply(
            &mut p,
            json!({"action": "add_effect", "track": t, "effect": "reverb",
                "preset": "plate", "params": {"mix": 0.5}}),
        );
        let d = &p.track(TrackId(t)).unwrap().devices[1];
        let musiton_project::DeviceKind::Builtin { params, .. } = &d.kind else {
            panic!("builtin")
        };
        assert!(params.contains(&(0, 1.8)) && params.contains(&(4, 0.5)));
        let out = apply(
            &mut p,
            json!({"action": "add_chain", "track": t, "chain": "Festival saw lead chain"}),
        );
        assert_eq!(
            (out["first_device"].as_u64(), out["devices"].as_u64()),
            (Some(2), Some(5))
        );
        assert_eq!(p.track(TrackId(t)).unwrap().devices.len(), 7);
        let bad = |e: Value| {
            let e: SongEdit = serde_json::from_value(e).unwrap();
            edit_for(&mut p.clone(), e).map(|_| ()).unwrap_err()
        };
        assert!(bad(
            json!({"action": "add_effect", "track": t, "effect": "reverb", "preset": "nope"})
        )
        .contains("no preset"));
        assert!(
            bad(json!({"action": "add_chain", "track": t, "chain": "nope"}))
                .contains("unknown chain")
        );
        let cat = catalog();
        assert!(cat["effects"][0]["presets"].as_array().unwrap().len() >= 4);
        assert!(cat["chains"].as_array().unwrap().len() >= 13);
    }

    #[test]
    fn note_names() {
        assert_eq!(parse_pitch(&Pitch::Name("C4".into())), Ok(60));
        assert_eq!(parse_pitch(&Pitch::Name("F#2".into())), Ok(42));
        assert_eq!(parse_pitch(&Pitch::Name("Bb3".into())), Ok(58));
        assert_eq!(parse_pitch(&Pitch::Name("C-1".into())), Ok(0));
        assert!(parse_pitch(&Pitch::Name("H4".into())).is_err());
        assert!(parse_pitch(&Pitch::Key(200)).is_err());
    }

    #[test]
    fn an_assistant_builds_a_small_song() {
        let mut p = Project::default();
        let t = apply(
            &mut p,
            json!({"action": "add_track", "name": "Keys", "instrument": "epiano"}),
        )["track"]
            .as_u64()
            .unwrap();
        let clip = apply(
            &mut p,
            json!({"action": "add_clip", "track": "keys", "bar": 2, "bars": 1, "notes": [
                {"pitch": "C4", "beat": 0, "length": 2},
                {"pitch": 64, "beat": 0, "length": 2, "velocity": 90},
                {"pitch": "G4", "beat": 2}]}),
        )["clip"]
            .as_u64()
            .unwrap();
        let fx = apply(
            &mut p,
            json!({"action": "add_effect", "track": t, "effect": "reverb"}),
        )["device"]
            .as_u64()
            .unwrap();
        assert_eq!(fx, 1);
        let track = p.track(TrackId(t)).unwrap();
        let Clip::Midi(m) = &track.clips[0] else {
            panic!("midi clip expected")
        };
        assert_eq!(m.id.0, clip);
        assert_eq!(m.start.0, 4 * PPQ);
        assert_eq!(m.notes.len(), 3);
        assert_eq!(m.notes[2].start.0, 2 * PPQ);
        let name = musiton_devices::EFFECTS
            .iter()
            .find(|e| e.type_id == "reverb")
            .unwrap()
            .params[0]
            .name;
        apply(
            &mut p,
            json!({"action": "set_param", "track": t, "device": 1, "param": name, "value": 1e9}),
        );
        apply(&mut p, json!({"action": "set_tempo", "bpm": 140}));
        assert_eq!(p.tempo.bpm_at(0.0), 140.0);
        let bad: SongEdit = serde_json::from_value(
            json!({"action": "add_clip", "track": "nope", "bar": 1, "bars": 1}),
        )
        .unwrap();
        assert!(edit_for(&mut p, bad).is_err());
        assert!(catalog()["instruments"].as_array().unwrap().len() >= 12);
    }

    fn try_apply(p: &mut Project, json: Value) -> Result<Value, String> {
        let e: SongEdit = serde_json::from_value(json).unwrap();
        let (mut edit, out) = edit_for(p, e)?;
        edit.apply(p).unwrap();
        Ok(out)
    }

    #[test]
    fn an_assistant_routes_buses_sends_and_sidechains() {
        let mut p = Project::default();
        let id = |v: Value| v["track"].as_u64().unwrap();
        let kick = id(apply(
            &mut p,
            json!({"action": "add_track", "name": "Kick", "instrument": "drums"}),
        ));
        let bass = id(apply(
            &mut p,
            json!({"action": "add_track", "name": "Bass", "instrument": "acid"}),
        ));
        let bus = id(apply(&mut p, json!({"action": "add_bus", "name": "Drums"})));
        let fx = id(apply(&mut p, json!({"action": "add_bus", "name": "Space"})));
        assert_eq!(p.track(TrackId(bus)).unwrap().kind, TrackKind::Bus);

        // Output to a bus by name, then back to the master.
        apply(
            &mut p,
            json!({"action": "set_output", "track": "kick", "output": "drums"}),
        );
        assert_eq!(
            p.track(TrackId(kick)).unwrap().output,
            OutputRoute::Bus(TrackId(bus))
        );
        // Only buses, and no loops.
        assert!(try_apply(
            &mut p,
            json!({"action": "set_output", "track": "kick", "output": bass}),
        )
        .is_err());
        assert!(try_apply(
            &mut p,
            json!({"action": "set_output", "track": bus, "output": bus}),
        )
        .is_err());
        apply(
            &mut p,
            json!({"action": "set_output", "track": kick, "output": "Master"}),
        );
        assert_eq!(p.track(TrackId(kick)).unwrap().output, OutputRoute::Master);

        // A send, then a level change on the same send.
        apply(
            &mut p,
            json!({"action": "add_send", "track": "Bass", "bus": "Space"}),
        );
        apply(
            &mut p,
            json!({"action": "add_send", "track": "Bass", "bus": fx, "level_db": -12, "pre_fader": true}),
        );
        let sends = &p.track(TrackId(bass)).unwrap().strip.sends;
        assert_eq!(sends.len(), 1);
        assert_eq!(sends[0].target, TrackId(fx));
        assert_eq!(sends[0].level_db, -12.0);
        assert!(sends[0].pre_fader);

        // Sidechain: the bass compressor listens to the kick.
        let comp = apply(
            &mut p,
            json!({"action": "add_effect", "track": "Bass", "effect": "compressor"}),
        )["device"]
            .as_u64()
            .unwrap();
        let out = apply(
            &mut p,
            json!({"action": "set_sidechain", "track": "Bass", "device": comp, "source": "Kick"}),
        );
        assert_eq!(out["sidechain"], kick);
        let slot = |p: &Project| p.track(TrackId(bass)).unwrap().devices[comp as usize].sidechain;
        assert_eq!(slot(&p), Some(TrackId(kick)));
        // The instrument has no sidechain; a track cannot listen to itself.
        assert!(try_apply(
            &mut p,
            json!({"action": "set_sidechain", "track": "Bass", "device": 0, "source": "Kick"}),
        )
        .is_err());
        assert!(try_apply(
            &mut p,
            json!({"action": "set_sidechain", "track": "Bass", "device": comp, "source": "Bass"}),
        )
        .is_err());
        // null clears it, and undo puts the source back.
        let e: SongEdit = serde_json::from_value(
            json!({"action": "set_sidechain", "track": bass, "device": comp, "source": null}),
        )
        .unwrap();
        let (mut edit, _) = edit_for(&mut p, e).unwrap();
        edit.apply(&mut p).unwrap();
        assert_eq!(slot(&p), None);
        edit.revert(&mut p).unwrap();
        assert_eq!(slot(&p), Some(TrackId(kick)));
        apply(
            &mut p,
            json!({"action": "set_sidechain", "track": bass, "device": comp, "source": "off"}),
        );
        assert_eq!(slot(&p), None);
    }
}
