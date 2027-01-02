//! Song edits for AI control (`musiton --mcp`, through the control port): add tracks,
//! instruments, effects, clips and notes, buses, outputs, sends and sidechains, set
//! parameters, mix and tempo. Each edit becomes one undo step, so a person can take back
//! whatever an assistant did.

use std::collections::BTreeMap;

use crate::ai_arrange;
use crate::ai_notes::Part;
use crate::ai_paths::PathSpec;
use musiton_core::bend::{BendPoint, NoteBend, Vibrato, FULL, MAX_POINTS};
use musiton_core::ids::{ClipId, DeviceId, TrackId};
use musiton_core::params::{ParamInfo, ParamKind};
use musiton_core::scale::{KeyMark, SCALES};
use musiton_core::shade::NoteShade;
use musiton_core::{Tick, PPQ};
use musiton_project::links;
use musiton_project::lyrics::{self, Syllable};
use musiton_project::{
    AutoMode, AutoPoint, AutomationLane, Clip, DeviceSlot, Edit, MidiClip, Note, OutputRoute,
    ParamTarget, Project, SendRoute, Track, TrackKind,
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

fn yes() -> bool {
    true
}

fn velocity() -> u8 {
    100
}

fn always() -> u8 {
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
    /// Syllable sung on it.
    #[serde(default)]
    pub lyric: Option<String>,
    /// Points of its pitch curve: position in the note (0..1), semitones from the key.
    #[serde(default)]
    pub bend: Vec<(f32, f32)>,
    /// How often it is played (percent, default 100).
    #[serde(default = "always")]
    pub chance: u8,
    /// Its own pan, -100 (left) to 100 (right).
    #[serde(default)]
    pub pan: i8,
    /// Its own filter, -100 (dark) to 100 (thin).
    #[serde(default)]
    pub tone: i8,
    /// Wobble of its pitch.
    #[serde(default)]
    pub vibrato: Option<VibratoSpec>,
}

/// A chord on the chord lane; it lasts until the next one.
#[derive(Debug, Clone, Deserialize)]
pub struct ChordSpec {
    /// Bar (1 = song start).
    pub bar: f64,
    /// Beats after the start of the bar (default 0).
    #[serde(default)]
    pub beat: f64,
    /// Its name, e.g. "Am7" or "C/E".
    pub chord: String,
}

/// Vibrato of a note.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct VibratoSpec {
    /// Depth up and down.
    pub semitones: f32,
    /// Speed (default 5.5).
    #[serde(default = "vibrato_hz")]
    pub hz: f32,
    /// Where in the note it starts, 0..1 (default 0).
    #[serde(default)]
    pub from: f32,
}

fn vibrato_hz() -> f32 {
    5.5
}

/// One automation point: a position and a value in the parameter's own units.
#[derive(Debug, Clone, Deserialize)]
pub struct AutoSpec {
    /// Bar (1 = song start).
    pub bar: f64,
    /// Beats after the start of the bar (default 0).
    #[serde(default)]
    pub beat: f64,
    /// Value in the parameter's units, or an option name.
    pub value: Value,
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
    /// Replace an instrument track's instrument (or load a sample instrument with `sfz`).
    SetInstrument {
        /// The track.
        track: TrackRef,
        /// Instrument type id (default "sfz" when `sfz` is given).
        #[serde(default)]
        instrument: Option<String>,
        /// An installed instrument plugin instead (see `plugins` in `get_catalog`).
        #[serde(default)]
        plugin: Option<String>,
        /// Factory preset name.
        #[serde(default)]
        preset: Option<String>,
        /// Absolute path of an `.sfz` instrument or `.sf2` SoundFont to load.
        #[serde(default)]
        sfz: Option<String>,
        /// SoundFont bank (default 0; 128 = drum kits).
        #[serde(default)]
        bank: Option<u16>,
        /// SoundFont program (default 0).
        #[serde(default)]
        program: Option<u16>,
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
        /// Put it into this path of a parallel device instead of the main chain.
        #[serde(default)]
        path: Option<PathSpec>,
    },
    /// Add a parallel device at the end of a track's chain: its paths each get the sound,
    /// run it through effects of their own and are mixed again.
    AddParallel {
        /// The track.
        track: TrackRef,
        /// Three paths for the lows, mids and highs instead of one for everything.
        #[serde(default)]
        bands: bool,
    },
    /// Add a quiet path to a parallel device.
    AddPath {
        /// The track.
        track: TrackRef,
        /// Index of the parallel device in the chain.
        device: usize,
        /// Name of the path.
        name: String,
    },
    /// Remove a path of a parallel device with its effects.
    RemovePath {
        /// The track.
        track: TrackRef,
        /// The path.
        path: PathSpec,
    },
    /// Add a MIDI effect (arpeggiator, chord, …) at the end of an instrument track's MIDI
    /// effects, which change the notes before the instrument plays them.
    AddMidiEffect {
        /// The track.
        track: TrackRef,
        /// MIDI effect type id ("arp", "chord", …).
        effect: String,
        /// Factory preset (see `get_catalog`); `params` then change single values.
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
        /// Index in the chain (with `midi`: among the MIDI effects).
        device: usize,
        /// The device is a MIDI effect.
        #[serde(default)]
        midi: bool,
    },
    /// Set a device parameter by name, in its own units (Hz, dB, %, or an option name).
    SetParam {
        /// The track.
        track: TrackRef,
        /// Index in the chain (with `midi`: among the MIDI effects).
        device: usize,
        /// Parameter name.
        param: String,
        /// Value.
        value: Value,
        /// The device is a MIDI effect.
        #[serde(default)]
        midi: bool,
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
        /// Solo.
        #[serde(default)]
        solo: Option<bool>,
    },
    /// Rename a track.
    RenameTrack {
        /// The track.
        track: TrackRef,
        /// The new name.
        name: String,
    },
    /// Move a clip in time, and optionally to another track.
    MoveClip {
        /// The track the clip is on.
        track: TrackRef,
        /// Clip id.
        #[serde(default)]
        clip: Option<u64>,
        /// Or: the clip that starts at or covers this bar.
        #[serde(default)]
        bar: Option<f64>,
        /// New start bar.
        to_bar: f64,
        /// Move it to this track too.
        #[serde(default)]
        to_track: Option<TrackRef>,
    },
    /// Copy a clip to another position (and optionally another track).
    DuplicateClip {
        /// The track the clip is on.
        track: TrackRef,
        /// Clip id.
        #[serde(default)]
        clip: Option<u64>,
        /// Or: the clip that starts at or covers this bar.
        #[serde(default)]
        bar: Option<f64>,
        /// Start bar of the copy.
        to_bar: f64,
        /// Put the copy on this track (default: the same).
        #[serde(default)]
        to_track: Option<TrackRef>,
        /// Link the copy to the clip: a change to one changes both.
        #[serde(default)]
        linked: bool,
    },
    /// Make a linked clip independent of its copies.
    UnlinkClip {
        /// The track the clip is on.
        track: TrackRef,
        /// Clip id.
        #[serde(default)]
        clip: Option<u64>,
        /// Or: the clip that starts at or covers this bar.
        #[serde(default)]
        bar: Option<f64>,
    },
    /// Replace the automation lane of one parameter.
    SetAutomation {
        /// The track.
        track: TrackRef,
        /// Index in the chain; leave out for the track's "volume" or "pan".
        #[serde(default)]
        device: Option<usize>,
        /// Parameter name.
        param: String,
        /// The points (empty removes the lane).
        points: Vec<AutoSpec>,
        /// The device is a MIDI effect.
        #[serde(default)]
        midi: bool,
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
    /// Write lyrics under the notes of a MIDI clip.
    SetLyrics {
        /// The track.
        track: TrackRef,
        /// Clip id.
        clip: u64,
        /// The words (see `musiton_project::lyrics`).
        text: String,
    },
    /// Replace the notes about the song.
    SetSongNotes {
        /// The new text.
        text: String,
    },
    /// Cut notes into a rhythm.
    ChopNotes {
        /// The track.
        track: TrackRef,
        /// Clip id.
        clip: u64,
        /// Step length ("1/16", "1/8T"; default 1/16).
        #[serde(default)]
        step: Option<String>,
        /// Rhythm name (default Even).
        #[serde(default)]
        rhythm: Option<String>,
        /// Range start in beats from the clip start.
        #[serde(default)]
        from_beat: Option<f64>,
        /// Range end in beats.
        #[serde(default)]
        to_beat: Option<f64>,
    },
    /// Give notes a groove.
    GrooveNotes {
        /// The track.
        track: TrackRef,
        /// Clip id.
        clip: u64,
        /// Name of a ready groove.
        #[serde(default)]
        groove: Option<String>,
        /// Instead: id of the MIDI clip whose groove it is.
        #[serde(default)]
        from_clip: Option<u64>,
        /// How much of its timing (0 to 1, default 1).
        #[serde(default)]
        timing: Option<f32>,
        /// How much of its loudness (0 to 1, default 1).
        #[serde(default)]
        velocity: Option<f32>,
        /// Range start in beats from the clip start.
        #[serde(default)]
        from_beat: Option<f64>,
        /// Range end in beats.
        #[serde(default)]
        to_beat: Option<f64>,
    },
    /// Make a phrase longer or shorter.
    StretchNotes {
        /// The track.
        track: TrackRef,
        /// Clip id.
        clip: u64,
        /// How many times as long.
        factor: f64,
        /// Range start in beats from the clip start.
        #[serde(default)]
        from_beat: Option<f64>,
        /// Range end in beats.
        #[serde(default)]
        to_beat: Option<f64>,
    },
    /// Fill a MIDI clip (or a beat range of it) with generated notes.
    GenerateNotes {
        /// The track.
        track: TrackRef,
        /// Clip id.
        clip: u64,
        /// Generator name: rhythm, euclid, seed, stacks or shape.
        generator: String,
        /// Random seed (same seed = same notes).
        #[serde(default)]
        seed: u64,
        /// "replace" (default) or "add".
        #[serde(default)]
        mode: Option<String>,
        /// Range start in beats from the clip start.
        #[serde(default)]
        from_beat: Option<f64>,
        /// Range end in beats.
        #[serde(default)]
        to_beat: Option<f64>,
        /// Key root ("A", "F#").
        #[serde(default)]
        key: Option<String>,
        /// Scale name ("Minor").
        #[serde(default)]
        scale: Option<String>,
        /// Grid step ("1/16").
        #[serde(default)]
        step: Option<String>,
        /// Follow the chord lane (default true).
        #[serde(default = "yes")]
        follow_chords: bool,
        /// The generator's own settings.
        #[serde(default)]
        params: Value,
    },
    /// Replace the chord lane.
    SetChords {
        /// The chords.
        chords: Vec<ChordSpec>,
    },
    /// Let a MIDI clip follow the chord lane.
    Accompany {
        /// The track.
        track: TrackRef,
        /// Clip id.
        clip: u64,
        /// Bass, Chords, Arpeggio or none.
        part: String,
        /// Name of the style (default: the one that fits the song's genre).
        #[serde(default)]
        style: Option<String>,
        /// Calm, Normal (default) or Lively.
        #[serde(default)]
        energy: Option<String>,
        /// Octaves up or down.
        #[serde(default)]
        octave: Option<i8>,
    },
    /// Delete a clip.
    RemoveClip {
        /// The track.
        track: TrackRef,
        /// Clip id.
        clip: u64,
    },
    /// Set the song's key or a key change.
    SetKey {
        /// Root, e.g. "A" or "F#"; "none" removes the key.
        key: String,
        /// Scale name (default Major).
        #[serde(default)]
        scale: Option<String>,
        /// Bar the key starts at (default: the start of the song).
        #[serde(default)]
        bar: Option<i64>,
        /// Move notes and chords to the new key too.
        #[serde(default)]
        move_notes: bool,
    },
    /// The tempo of the song, or from a bar on.
    SetTempo {
        /// Beats per minute.
        bpm: f64,
        /// From this bar on (default: the whole song gets one tempo).
        #[serde(default)]
        bar: Option<f64>,
        /// Glide to the next tempo change.
        #[serde(default)]
        ramp: bool,
    },
    /// Colour, place and folder of a track.
    EditTrack(crate::ai_arrange::TrackChange),
    /// A new folder for tracks.
    AddFolder {
        /// Its name.
        name: String,
    },
    /// Switch a device on or off, or move it in its chain.
    EditDevice(crate::ai_arrange::DeviceChange),
    /// Length, level, fades and mute of a clip, or cut it in two.
    EditClip(crate::ai_arrange::ClipChange),
    /// The loop range; without values there is none.
    SetLoop {
        /// Where it starts.
        #[serde(default)]
        bar: Option<f64>,
        /// Its length.
        #[serde(default)]
        bars: Option<f64>,
    },
    /// Replace all markers.
    SetMarkers {
        /// The new ones.
        markers: Vec<crate::ai_arrange::MarkerSpec>,
    },
    /// The time signature of the song, or from a bar on.
    SetTimeSignature {
        /// Beats per bar.
        beats: u8,
        /// Note value of a beat (4 = quarter).
        unit: u8,
        /// From this bar on (default 1).
        #[serde(default)]
        bar: Option<i64>,
    },
    /// Make, change or remove a modulator.
    SetModulator(crate::ai_arrange::ModulatorChange),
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
    /// Choose the track that the sidechain of an effect (compressor, gate, multiband)
    /// listens to.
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
pub(crate) fn is_off(r: &TrackRef) -> bool {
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

pub(crate) fn find_track(p: &Project, r: &TrackRef) -> Result<TrackId, String> {
    let t = match r {
        // A track can also be called "808".
        TrackRef::Id(id) => p.track(TrackId(*id)).or_else(|| {
            let name = id.to_string();
            p.tracks.iter().find(|t| t.name == name)
        }),
        TrackRef::Name(n) => p.tracks.iter().find(|t| t.name.eq_ignore_ascii_case(n)),
    };
    t.map(|t| t.id).ok_or_else(|| format!("no track {r:?}"))
}

/// The lyrics of a clip as text (`None` = it has none).
pub fn lyrics_json(clip: &Clip) -> Option<String> {
    let Clip::Midi(m) = clip else {
        return None;
    };
    Some(lyrics::text(&m.notes, &lyrics::heard(m))).filter(|t| !t.is_empty())
}

/// How the pitch of a note written over MCP moves.
fn note_bend(n: &NoteSpec) -> Result<NoteBend, String> {
    if n.bend.len() > MAX_POINTS {
        return Err(format!(
            "the bend of the note at beat {} has more than {MAX_POINTS} points",
            n.beat
        ));
    }
    let share = |x: f32| (x.clamp(0.0, 1.0) * f32::from(FULL)).round() as u16;
    let points: Vec<BendPoint> = n
        .bend
        .iter()
        .map(|&(at, semitones)| BendPoint {
            at: share(at),
            cents: (semitones * 100.0).round() as i16,
        })
        .collect();
    let mut bend = NoteBend::new(&points);
    if let Some(v) = n.vibrato {
        bend.vibrato = Vibrato {
            cents: (v.semitones.clamp(0.0, 2.0) * 100.0).round() as u16,
            rate: (v.hz.clamp(1.0, 12.0) * 10.0).round() as u16,
            from: share(v.from),
        };
    }
    Ok(bend)
}

fn notes(specs: &[NoteSpec], length: i64) -> Result<Vec<Note>, String> {
    specs
        .iter()
        .map(|n| {
            let start = ticks_of(n.beat);
            let len = ticks_of(n.length).max(1);
            if start < 0 || start >= length {
                return Err(format!("note at beat {} is outside the clip", n.beat));
            }
            Ok(Note {
                pitch: parse_pitch(&n.pitch)?,
                velocity: n.velocity.clamp(1, 127),
                start: Tick(start),
                length: Tick(len.min(length - start)),
                channel: 0,
                lyric: n.lyric.as_deref().map(Syllable::one).unwrap_or_default(),
                bend: note_bend(n)?,
                skip: 100 - n.chance.clamp(1, 100),
                shade: NoteShade {
                    pan: n.pan,
                    tone: n.tone,
                }
                .clamped(),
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

/// The parameters of the device at `index` on `t` (with `midi`: of its MIDI effect there).
fn device_params(
    t: &Track,
    index: usize,
    midi: bool,
) -> Result<(&DeviceSlot, &'static [ParamInfo]), String> {
    if midi {
        let d = t
            .midi_effects
            .get(index)
            .ok_or_else(|| format!("{} has no MIDI effect {index}", t.name))?;
        let params = musiton_devices::midi_effect_type(d.type_id()).map(|x| x.params);
        return Ok((d, params.ok_or("unknown MIDI effect")?));
    }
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
    Ok((d, params.ok_or("this device is a plugin")?))
}

/// The parameter of `d` called `name`. In a parallel device "Path 2 level" and "Dirty level"
/// are the same, and a path that does not exist has no parameters.
fn named_param(
    d: &DeviceSlot,
    params: &'static [ParamInfo],
    name: &str,
) -> Result<&'static ParamInfo, String> {
    let there = || params.iter().filter_map(|p| Some((p, d.param_label(p)?)));
    let mut all = there();
    if let Some((p, _)) = all.find(|(p, _)| p.name.eq_ignore_ascii_case(name)) {
        return Ok(p);
    }
    let found = there().find(|(_, label)| label.eq_ignore_ascii_case(name));
    found.map(|(p, _)| p).ok_or_else(|| {
        let names: Vec<&str> = there().map(|(p, _)| p.name).collect();
        format!("no parameter {name}; it has {}", names.join(", "))
    })
}

/// `beats` in ticks, within what can still be added to a place.
pub(crate) fn ticks_of(beats: f64) -> i64 {
    (beats.clamp(-1e9, 1e9) * PPQ as f64).round() as i64
}

/// The start of bar `bar` (1 = song start).
fn bar_tick(meter: &musiton_core::Meter, bar: f64) -> Result<Tick, String> {
    if !bar.is_finite() || bar < 1.0 {
        return Err("bar starts at 1".into());
    }
    Ok(meter.at_bars(bar - 1.0))
}

/// The place `beat` beats after the start of `bar`.
pub(crate) fn beat_tick(meter: &musiton_core::Meter, bar: f64, beat: f64) -> Result<Tick, String> {
    if beat < 0.0 {
        return Err("beat cannot be negative".into());
    }
    if !(bar <= MAX_PLACE && beat <= MAX_PLACE) {
        return Err(format!("bar and beat go up to {MAX_PLACE}"));
    }
    Ok(Tick(bar_tick(meter, bar)?.0 + ticks_of(beat)))
}

/// Last bar or beat understood; no song is that long.
const MAX_PLACE: f64 = 1_000_000.0;

/// The clip of track `t` with id `clip`, or the one starting at (else covering) `bar`.
pub(crate) fn find_clip(
    p: &Project,
    t: TrackId,
    clip: Option<u64>,
    bar: Option<f64>,
) -> Result<Clip, String> {
    let track = p.track(t).ok_or("no track")?;
    match (clip, bar) {
        (Some(id), _) => track
            .clips
            .iter()
            .find(|c| c.id() == ClipId(id))
            .cloned()
            .ok_or_else(|| format!("{} has no clip {id}", track.name)),
        (None, Some(b)) => {
            let at = bar_tick(&p.meter(), b)?;
            let found: Vec<&Clip> = track
                .clips
                .iter()
                .filter(|c| c.start() <= at && at < c.end())
                .collect();
            let exact: Vec<&&Clip> = found.iter().filter(|c| c.start() == at).collect();
            match (exact.as_slice(), found.as_slice()) {
                ([c], _) => Ok((***c).clone()),
                ([], [c]) => Ok((*c).clone()),
                ([], []) => Err(format!("{} has no clip at bar {b}", track.name)),
                _ => Err(format!(
                    "{} has several clips at bar {b}: give the clip id",
                    track.name
                )),
            }
        }
        (None, None) => Err("give a clip id or a bar".into()),
    }
}

/// Whether `clip` may live on track `to`: MIDI clips on instrument tracks, audio clips on
/// audio tracks.
fn check_clip_target(p: &Project, clip: &Clip, to: TrackId) -> Result<(), String> {
    let t = p.track(to).ok_or("no track")?;
    match (clip, t.kind) {
        (Clip::Midi(_), TrackKind::Instrument) | (Clip::Audio(_), TrackKind::Audio) => Ok(()),
        (Clip::Midi(_), _) => Err(format!("{} is not an instrument track", t.name)),
        (Clip::Audio(_), _) => Err(format!("{} is not an audio track", t.name)),
    }
}

/// The instrument path stored for an `.sfz` file or an `.sf2` SoundFont preset: the file
/// must exist (absolute path), and an SFZ must be readable.
fn sample_instrument_path(
    path: &str,
    bank: Option<u16>,
    program: Option<u16>,
) -> Result<String, String> {
    let file = std::path::Path::new(path);
    if !file.is_absolute() {
        return Err(format!("sfz needs an absolute path, not {path}"));
    }
    if !file.is_file() {
        return Err(format!("{path} does not exist"));
    }
    let ext = file
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase());
    match ext.as_deref() {
        Some("sfz") => {
            musiton_io::sfz::read_sfz(file).map_err(|e| format!("cannot read {path}: {e}"))?;
            Ok(path.to_owned())
        }
        Some("sf2") => Ok(crate::assets::sf2_path(
            file,
            bank.unwrap_or(0),
            program.unwrap_or(0),
        )),
        _ => Err("the file must be .sfz or .sf2".into()),
    }
}

/// The device at `index` on `track` (with `midi`: its MIDI effect there), if both exist.
pub fn find_device<'a>(
    p: &'a Project,
    track: &TrackRef,
    index: usize,
    midi: bool,
) -> Option<&'a DeviceSlot> {
    let t = p.track(find_track(p, track).ok()?)?;
    if midi {
        t.midi_effects.get(index)
    } else {
        t.devices.get(index)
    }
}

/// `t`'s MIDI effects as `[{"index", "id", "type", "name", "bypass"}]` (the `index` that
/// `get_params`, `set_param` and `remove_device` take with `midi: true`).
pub fn midi_effects_json(t: &Track) -> Value {
    t.midi_effects
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let name = musiton_devices::midi_effect_type(d.type_id()).map(|x| x.name);
            json!({"index": i, "id": d.id.0, "type": d.type_id(), "name": name,
                "bypass": d.bypass})
        })
        .collect()
}

/// `t`'s automation lanes as `[{"device", "param", "points": [{"bar", "beat", "value"}]}]`
/// (value in the parameter's units where the built-in device is known).
pub fn automation_json(p: &Project, t: &Track) -> Value {
    let meter = p.meter();
    t.automation
        .iter()
        .map(|l| {
            let info = match l.target {
                ParamTarget::Volume => {
                    Some(("volume".to_owned(), None, musiton_project::VOLUME_PARAM))
                }
                ParamTarget::Pan => Some(("pan".to_owned(), None, musiton_project::PAN_PARAM)),
                ParamTarget::Device { device, param } => {
                    let midi = t.is_midi_effect(device);
                    let list = if midi { &t.midi_effects } else { &t.devices };
                    list.iter().position(|d| d.id == device).and_then(|i| {
                        let (_, infos) = device_params(t, i, midi).ok()?;
                        let x = infos.iter().find(|x| x.id.0 == param)?;
                        Some((x.name.to_owned(), Some((i, midi)), *x))
                    })
                }
            };
            let points: Vec<Value> = l
                .points
                .iter()
                .map(|pt| {
                    let at = meter.bbt(pt.tick);
                    let beat = at.beat as f64 - 1.0 + at.tick as f64 / PPQ as f64;
                    json!({"bar": at.bar, "beat": (beat * 1000.0).round() / 1000.0,
                        "value": info.as_ref().map(|(_, _, i)| i.from_normalized(pt.value))
                            .unwrap_or(pt.value)})
                })
                .collect();
            let device = info.as_ref().and_then(|(_, d, _)| *d);
            let mut lane = json!({"param": info.as_ref().map(|(n, _, _)| n.clone()),
                "device": device.map(|(i, _)| i), "points": points});
            if device.is_some_and(|(_, midi)| midi) {
                lane["midi"] = json!(true);
            }
            lane
        })
        .collect()
}

/// One short text per automation lane ("Cutoff on device 0: 3 points").
pub fn automation_lines(t: &Track) -> Vec<String> {
    let lanes = automation_json(&Project::default(), t);
    lanes
        .as_array()
        .into_iter()
        .flatten()
        .map(|l| {
            let name = l["param"].as_str().unwrap_or("?");
            let n = l["points"].as_array().map_or(0, Vec::len);
            match (l["device"].as_u64(), l["midi"].as_bool().unwrap_or(false)) {
                (Some(d), true) => format!("{name} on MIDI effect {d} ({n} points)"),
                (Some(d), false) => format!("{name} on device {d} ({n} points)"),
                (None, _) => format!("{name} ({n} points)"),
            }
        })
        .collect()
}

/// Every parameter of the device at `index` on `track` (with `midi`: of its MIDI effect
/// there) with its current value (own units), default, range and unit, for `get_params`.
pub fn params_json(
    p: &Project,
    track: &TrackRef,
    index: usize,
    midi: bool,
) -> Result<Value, String> {
    let id = find_track(p, track)?;
    let t = p.track(id).ok_or("no track")?;
    let (d, infos) = device_params(t, index, midi)?;
    let params: Vec<Value> = infos
        .iter()
        .filter(|i| d.param_label(i).is_some())
        .map(|i| {
            let changed = d.param(i.id.0);
            let v = changed.unwrap_or(i.default);
            let mut o = json!({"name": i.name, "value": v, "text": i.format(v),
                "default": i.default, "min": i.min, "max": i.max, "unit": i.unit,
                "changed": changed.is_some()});
            if let ParamKind::Choice(opts) = i.kind {
                o["options"] = json!(opts);
                o["option"] = json!(opts.get(v.round().max(0.0) as usize));
            }
            o
        })
        .collect();
    let mut answer = json!({"track": id.0, "device": index, "type": d.type_id(), "params": params});
    if midi {
        answer["midi"] = json!(true);
        answer["bypass"] = json!(d.bypass);
    }
    let samples = samples_json(p, d);
    if !samples.is_null() {
        answer["samples"] = samples;
    }
    Ok(answer)
}

/// One zone of the MCP `set_samples` tool.
#[derive(Debug, Clone, Deserialize)]
pub struct ZoneSpec {
    /// Absolute path of the audio file (copied into the song folder).
    pub path: String,
    /// Key at which the sample sounds at its original pitch.
    pub root_key: Pitch,
    /// Lowest key (default 0).
    #[serde(default)]
    pub lo_key: Option<Pitch>,
    /// Highest key (default 127).
    #[serde(default)]
    pub hi_key: Option<Pitch>,
    /// Lowest velocity 1..127 (default 1).
    #[serde(default)]
    pub lo_vel: Option<u8>,
    /// Highest velocity 1..127 (default 127).
    #[serde(default)]
    pub hi_vel: Option<u8>,
    /// Fine tuning in cents, -1200..1200 (default 0).
    #[serde(default)]
    pub tune: Option<f32>,
}

/// Checks the zones of `set_samples` and turns them into project zones (asset ids are
/// filled in later).
fn checked_zones(zones: &[ZoneSpec]) -> Result<Vec<musiton_project::SampleZone>, String> {
    if zones.is_empty() {
        return Err("give at least one zone".into());
    }
    let mut out = Vec::new();
    for (i, z) in zones.iter().enumerate() {
        let n = i + 1;
        let key = |p: &Pitch| parse_pitch(p).map_err(|e| format!("zone {n}: {e}"));
        let root = key(&z.root_key)?;
        let lo = z.lo_key.as_ref().map(key).transpose()?;
        let hi = z.hi_key.as_ref().map(key).transpose()?;
        if lo.unwrap_or(0) > hi.unwrap_or(127) {
            return Err(format!("zone {n}: lo_key is above hi_key"));
        }
        for (name, v) in [("lo_vel", z.lo_vel), ("hi_vel", z.hi_vel)] {
            if v.is_some_and(|v| !(1..=127).contains(&v)) {
                return Err(format!("zone {n}: {name} must be 1..127"));
            }
        }
        if z.lo_vel.unwrap_or(1) > z.hi_vel.unwrap_or(127) {
            return Err(format!("zone {n}: lo_vel is above hi_vel"));
        }
        let tune = z.tune.unwrap_or(0.0);
        if !tune.is_finite() || tune.abs() > 1200.0 {
            return Err(format!("zone {n}: tune must be -1200..1200 cents"));
        }
        let mut zone = musiton_project::SampleZone::new(root, musiton_core::ids::AssetId(0));
        zone.root_key = Some(root);
        zone.lo_key = lo;
        zone.hi_key = hi;
        zone.lo_vel = z.lo_vel;
        zone.hi_vel = z.hi_vel;
        zone.tune = tune;
        out.push(zone);
    }
    Ok(out)
}

/// Drum rack pads take a plain key (36–51) per file; ranges, velocities and tune belong
/// to samplers.
fn check_rack_zones(zones: &[musiton_project::SampleZone]) -> Result<(), String> {
    use musiton_devices::drum_rack::{pad_of, FIRST_KEY, PADS};
    for (i, z) in zones.iter().enumerate() {
        let n = i + 1;
        if zones
            .get(..i)
            .is_some_and(|before| before.iter().any(|b| b.key == z.key))
        {
            return Err(format!("zone {n}: pad key {} is given twice", z.key));
        }
        if pad_of(z.key).is_none() {
            return Err(format!(
                "zone {n}: drum rack pads are keys {FIRST_KEY}..{} (pad 1 = C2)",
                usize::from(FIRST_KEY) + PADS - 1
            ));
        }
        if z.lo_key.is_some() || z.hi_key.is_some() || z.lo_vel.is_some() || z.hi_vel.is_some() {
            return Err(format!(
                "zone {n}: a drum rack pad plays one file on its key: leave out lo_key, \
                 hi_key, lo_vel and hi_vel"
            ));
        }
        if z.tune != 0.0 {
            return Err(format!(
                "zone {n}: tune a drum rack pad with its \"Pad N tune\" parameter"
            ));
        }
    }
    Ok(())
}

/// What `set_samples` did: the undo step, the decoded audio to load into the asset store
/// and the answer.
pub struct SamplesEdit {
    /// The undo step (assets and the track's devices).
    pub edit: Edit,
    /// Imported audio by asset id.
    pub audio: Vec<(musiton_core::ids::AssetId, musiton_core::audio::AudioData)>,
    /// The answer for the caller.
    pub answer: Value,
}

/// Imports the files of `zones` into the song folder `dir` (the same code path as the
/// GUI's "Load sample") and makes them the zones of the track's Sampler (device `device`,
/// default 0, which becomes a Sampler if it is another instrument). With `replace` the
/// old zones go, otherwise the new ones are added.
pub fn set_samples(
    p: &mut Project,
    dir: Option<&std::path::Path>,
    track: &TrackRef,
    device: Option<usize>,
    zones: &[ZoneSpec],
    replace: bool,
) -> Result<SamplesEdit, String> {
    let id = find_track(p, track)?;
    let t = p.track(id).ok_or("no track")?;
    let index = device.unwrap_or(0);
    let room = t
        .devices
        .get(index)
        .is_some_and(|d| d.type_id() == musiton_devices::CONVOLUTION);
    if t.kind != TrackKind::Instrument && !room {
        return Err(format!("{} is not an instrument track", t.name));
    }
    let zones_in = checked_zones(zones)?;
    let mut devices = t.devices.clone();
    let rack = devices
        .get(index)
        .is_some_and(|d| d.type_id() == musiton_devices::DRUM_RACK);
    if rack {
        check_rack_zones(&zones_in)?;
    }
    let grains = devices
        .get(index)
        .is_some_and(|d| d.type_id() == musiton_devices::GRANULAR);
    if grains && zones_in.len() != 1 {
        return Err("a Granular instrument plays one sample".into());
    }
    if room && zones_in.len() != 1 {
        return Err("a Convolution reverb takes one recording of a room".into());
    }
    let replaced = match devices.get(index) {
        Some(d) if d.type_id() == musiton_devices::SAMPLER || rack || grains || room => None,
        Some(d) if index == 0 => Some(d.type_id().to_owned()),
        None if index == devices.len() && index == 0 => Some(String::new()),
        _ => {
            return Err(format!(
            "device {index} of {} is not a Sampler (only the instrument at index 0 is replaced)",
            t.name
        ))
        }
    };
    let Some(dir) = dir else {
        return Err(
            "the song is not saved yet: samples are copied into the song folder, so \
                    save the song first (save tool with a path)"
                .into(),
        );
    };
    for z in zones {
        let f = std::path::Path::new(&z.path);
        if !f.is_absolute() {
            return Err(format!("{}: the path must be absolute", z.path));
        }
        if !f.is_file() {
            return Err(format!("{}: no such file", z.path));
        }
    }
    // Every file is imported before anything changes; the same file twice is one asset.
    let mut imported: Vec<(String, musiton_core::ids::AssetId, String)> = Vec::new();
    let mut audio = Vec::new();
    let mut edits = Vec::new();
    let mut root = None;
    let mut out_zones = Vec::new();
    let mut new_zones = Vec::new();
    for (z, mut zone) in zones.iter().zip(zones_in) {
        let (asset, file) = match imported.iter().find(|(path, ..)| *path == z.path) {
            Some((_, a, f)) => (*a, f.clone()),
            None => {
                let im = musiton_io::file::import_audio(
                    std::path::Path::new(&z.path),
                    dir,
                    p.sample_rate,
                )
                .map_err(|e| format!("{}: {e}", z.path))?;
                let a = musiton_core::ids::AssetId(p.alloc_id());
                edits.push(Edit::AddAsset(Some(musiton_project::Asset {
                    id: a,
                    file: im.rel_path.clone(),
                })));
                audio.push((a, im.audio));
                imported.push((z.path.clone(), a, im.rel_path.clone()));
                (a, im.rel_path)
            }
        };
        zone.asset = asset;
        if rack {
            // A pad zone is a plain key: the pad's knobs tune and shape it.
            zone = musiton_project::SampleZone::new(zone.key, asset);
            out_zones.push(json!({"file": file, "key": zone.key,
                "pad": musiton_devices::drum_rack::pad_of(zone.key).map(|p| p + 1)}));
        } else if grains {
            // One sample on all keys: its root key is a knob of the instrument.
            root = zone.root_key;
            zone = musiton_project::SampleZone::new(60, asset);
            out_zones.push(json!({"file": file, "root_key": root}));
        } else if room {
            zone = musiton_project::SampleZone::new(60, asset);
            out_zones.push(json!({"file": file}));
        } else {
            out_zones.push(
                json!({"file": file, "root_key": zone.root_key, "lo_key": zone.lo_key.unwrap_or(0),
                "hi_key": zone.hi_key.unwrap_or(127), "lo_vel": zone.lo_vel.unwrap_or(1),
                "hi_vel": zone.hi_vel.unwrap_or(127), "tune": zone.tune}),
            );
        }
        new_zones.push(zone);
    }
    if replaced.is_some() {
        let slot = DeviceSlot::builtin(DeviceId(p.alloc_id()), musiton_devices::SAMPLER);
        match devices.first_mut() {
            Some(x) => *x = slot,
            None => devices.push(slot),
        }
    }
    if let Some(d) = devices.get_mut(index).filter(|_| rack) {
        use musiton_devices::drum_rack::{id, pad_of, sound};
        for pad in new_zones.iter().filter_map(|z| pad_of(z.key)) {
            d.set_param(id::pad(pad, id::SOUND), Some(f32::from(sound::SAMPLE)));
        }
    }
    if let (Some(d), Some(root)) = (devices.get_mut(index), root) {
        d.set_param(musiton_devices::granular::id::ROOT, Some(f32::from(root)));
    }
    if let Some(musiton_project::DeviceKind::Builtin { samples, .. }) =
        devices.get_mut(index).map(|d| &mut d.kind)
    {
        // A drum rack replaces per pad: its other pads keep their files.
        if grains || room || (replace && !rack) {
            samples.clear();
        } else {
            // A zone with the same root key and range (or the same pad) is replaced,
            // not doubled, also when one of them only leaves out what is the default.
            let place = |z: &musiton_project::SampleZone| {
                let keys = (z.lo_key.unwrap_or(0), z.hi_key.unwrap_or(127));
                let velocities = (z.lo_vel.unwrap_or(1), z.hi_vel.unwrap_or(127));
                (z.root_key, keys, velocities)
            };
            samples.retain(|old| {
                !new_zones.iter().any(|n| {
                    if rack {
                        n.key == old.key
                    } else {
                        place(n) == place(old)
                    }
                })
            });
        }
        samples.extend(new_zones);
    }
    edits.push(Edit::SetDevices { track: id, devices });
    let mut answer = json!({"track": id.0, "device": index, "zones": out_zones});
    if let Some(old) = replaced {
        answer["replaced_instrument"] = json!(if old.is_empty() { "none" } else { &old });
    }
    Ok(SamplesEdit {
        edit: Edit::Batch(edits),
        audio,
        answer,
    })
}

/// The sample zones of a Sampler as JSON, with the defaults filled in (what the sampler
/// will play); `Null` for devices without zones.
pub fn samples_json(p: &Project, d: &DeviceSlot) -> Value {
    let zones = d.samples();
    if zones.is_empty() {
        return Value::Null;
    }
    if d.type_id() == musiton_devices::DRUM_RACK {
        return zones
            .iter()
            .map(|z| {
                let file = p.assets.iter().find(|a| a.id == z.asset).map(|a| &a.file);
                json!({"file": file, "key": z.key,
                    "pad": musiton_devices::drum_rack::pad_of(z.key).map(|p| p + 1)})
            })
            .collect();
    }
    let drum = d.type_id() == musiton_devices::SAMPLER
        && d.param(musiton_devices::sampler::id::DRUM).unwrap_or(0.0) > 0.5;
    let root_param = musiton_devices::root_param(d.type_id())
        .and_then(|id| d.param(id))
        .unwrap_or(60.0)
        .round();
    zones
        .iter()
        .map(|z| {
            let file = p
                .assets
                .iter()
                .find(|a| a.id == z.asset)
                .map(|a| a.file.clone());
            let (lo, hi) = if drum && !z.is_mapped() {
                (z.key, z.key)
            } else {
                (z.lo_key.unwrap_or(0), z.hi_key.unwrap_or(127))
            };
            json!({"file": file, "key": z.key,
                "root_key": z.root_key.map_or(root_param, f32::from),
                "lo_key": lo, "hi_key": hi,
                "lo_vel": z.lo_vel.unwrap_or(1), "hi_vel": z.hi_vel.unwrap_or(127),
                "tune": z.tune, "mapped": z.is_mapped()})
        })
        .collect()
}

/// The undo step for `edit` and what to tell the caller (new ids). Refused when the song
/// would need a repair afterwards: places beyond the longest song or values that are no
/// number, which opening it again would change.
pub fn edit_for(p: &mut Project, edit: SongEdit) -> Result<(Edit, Value), String> {
    let before = musiton_project::damage(p);
    let (edit, out) = build_edit(p, edit)?;
    let mut after = p.clone();
    edit.clone().apply(&mut after).map_err(|e| e.to_string())?;
    let damage = musiton_project::damage(&after);
    if damage != before {
        return Err(format!("not possible: {}", damage.join(", ")));
    }
    Ok((edit, out))
}

fn build_edit(p: &mut Project, edit: SongEdit) -> Result<(Edit, Value), String> {
    let meter = p.meter();
    Ok(match edit {
        SongEdit::AddTrack {
            name,
            instrument,
            preset,
        } => add_track_edit(p, name, instrument, preset)?,
        SongEdit::RemoveTrack { track } => (
            musiton_project::references::remove_track_edit(p, find_track(p, &track)?)
                .ok_or("no such track")?,
            json!({}),
        ),
        SongEdit::SetInstrument {
            track,
            instrument,
            plugin: None,
            preset,
            sfz,
            bank,
            program,
        } => set_instrument_edit(p, track, instrument, preset, sfz, bank, program)?,
        SongEdit::SetInstrument {
            plugin: Some(_), ..
        } => return Err("plugins need the running app".into()),
        SongEdit::AddChain { track, chain } => add_chain_edit(p, track, chain)?,
        SongEdit::AddEffect {
            track,
            effect,
            preset,
            params,
            path,
        } => add_effect_edit(p, track, effect, preset, (params, path))?,
        SongEdit::AddParallel { track, bands } => crate::ai_paths::add_parallel(p, &track, bands)?,
        SongEdit::AddPath {
            track,
            device,
            name,
        } => crate::ai_paths::add_path(p, &track, device, &name)?,
        SongEdit::RemovePath { track, path } => crate::ai_paths::remove_path(p, &track, &path)?,
        SongEdit::AddMidiEffect {
            track,
            effect,
            preset,
            params,
        } => add_midi_effect_edit(p, track, effect, preset, params)?,
        SongEdit::RemoveDevice {
            track,
            device,
            midi,
        } => {
            let id = find_track(p, &track)?;
            let t = p.track(id).ok_or("no track")?;
            let list = if midi { &t.midi_effects } else { &t.devices };
            if device >= list.len() {
                let what = if midi { "MIDI effect" } else { "device" };
                return Err(format!("{} has no {what} {device}", t.name));
            }
            let mut devices = list.clone();
            let gone = devices[device].id;
            musiton_project::parallel::remove_device(&mut devices, gone);
            let edit = if midi {
                Edit::SetMidiEffects { track: id, devices }
            } else {
                Edit::SetDevices { track: id, devices }
            };
            (edit, json!({}))
        }
        SongEdit::SetParam {
            track,
            device,
            param,
            value,
            midi,
        } => set_param_edit(p, track, (device, midi), param, value)?,
        SongEdit::SetMix {
            track,
            volume_db,
            pan,
            mute,
            solo,
        } => set_mix_edit(p, track, volume_db, pan, mute, solo)?,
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
                link: None,
                accompany: None,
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
            links::keep_hidden_notes(old, &mut new);
            (
                Edit::ReplaceClip {
                    track: id,
                    clip: Clip::Midi(new),
                },
                json!({}),
            )
        }
        SongEdit::SetLyrics { track, clip, text } => {
            let id = find_track(p, &track)?;
            let t = p.track(id).ok_or("no track")?;
            let Some(Clip::Midi(old)) = t.clips.iter().find(|c| c.id() == ClipId(clip)) else {
                return Err(format!("{} has no MIDI clip {clip}", t.name));
            };
            let mut new = old.clone();
            let shown = lyrics::heard(&new);
            let left_over = lyrics::set(&mut new.notes, &shown, &text);
            (
                Edit::ReplaceClip {
                    track: id,
                    clip: Clip::Midi(new),
                },
                json!({"syllables_without_note": left_over}),
            )
        }
        SongEdit::SetSongNotes { text } => (Edit::SetNotepad(text), json!({})),
        SongEdit::ChopNotes {
            track,
            clip,
            step,
            rhythm,
            from_beat,
            to_beat,
        } => {
            let part = Part {
                track,
                clip,
                from_beat,
                to_beat,
            };
            crate::ai_notes::chop_edit(p, &part, step.as_deref(), rhythm.as_deref())?
        }
        SongEdit::GrooveNotes {
            track,
            clip,
            groove,
            from_clip,
            timing,
            velocity,
            from_beat,
            to_beat,
        } => {
            let part = Part {
                track,
                clip,
                from_beat,
                to_beat,
            };
            let amount = musiton_project::groove::Amount {
                timing: timing.unwrap_or(1.0),
                velocity: velocity.unwrap_or(1.0),
            };
            crate::ai_notes::groove_edit(p, &part, groove.as_deref(), from_clip, amount)?
        }
        SongEdit::StretchNotes {
            track,
            clip,
            factor,
            from_beat,
            to_beat,
        } => {
            let part = Part {
                track,
                clip,
                from_beat,
                to_beat,
            };
            crate::ai_notes::stretch_edit(p, &part, factor)?
        }
        SongEdit::GenerateNotes {
            track,
            clip,
            generator,
            seed,
            mode,
            from_beat,
            to_beat,
            key,
            scale,
            step,
            follow_chords,
            params,
        } => crate::ai_generate::generate_edit(
            p,
            crate::ai_generate::Request {
                track,
                clip,
                generator,
                seed,
                mode,
                from_beat,
                to_beat,
                key,
                scale,
                step,
                follow_chords,
                params,
            },
        )?,
        SongEdit::SetChords { chords } => crate::ai_chords::set_chords(p, &chords)?,
        SongEdit::Accompany {
            track,
            clip,
            part,
            style,
            energy,
            octave,
        } => {
            let settings = crate::ai_chords::Settings {
                part,
                style,
                energy,
                octave,
            };
            crate::ai_chords::accompany(p, &track, clip, &settings)?
        }
        SongEdit::RemoveClip { track, clip } => (
            Edit::RemoveClip {
                track: find_track(p, &track)?,
                clip: ClipId(clip),
                removed: None,
            },
            json!({}),
        ),
        SongEdit::SetKey {
            key,
            scale,
            bar,
            move_notes,
        } => {
            if bar.is_some_and(|b| b < 1) {
                return Err("bars start at 1".into());
            }
            let first = bar.unwrap_or(1) - 1;
            let tick = p.meter().bar_tick(first);
            let keys = if key.trim().eq_ignore_ascii_case("none") {
                // Marks can also be inside a bar (set with a finer grid).
                let end = p.meter().bar_tick(first + 1);
                let mut keys = p.keys.clone();
                if bar.is_none() {
                    keys = Default::default();
                }
                for m in p.keys.marks().iter().filter(|_| bar.is_some()) {
                    if m.tick >= tick && m.tick < end {
                        keys = keys.without(m.tick);
                    }
                }
                if keys == p.keys {
                    return Err(match bar {
                        Some(b) => format!("there is no key change in bar {b}"),
                        None => "the song has no key".into(),
                    });
                }
                keys
            } else {
                let wanted = crate::ai_generate::scale_of(Some(&key), scale.as_deref())?;
                let index = SCALES.iter().position(|s| *s == wanted.kind).unwrap_or(0);
                // The first key of a song always starts it.
                p.keys.with(KeyMark {
                    tick,
                    root: wanted.root,
                    scale: index as u8,
                })
            };
            let list: Vec<Value> = keys
                .marks()
                .iter()
                .map(|m| {
                    json!({"bar": p.meter().bar_index(m.tick) + 1,
                        "key": m.scale().map(|s| s.name())})
                })
                .collect();
            (
                crate::app_key::key_edit(p, keys, move_notes),
                json!({"keys": list}),
            )
        }
        SongEdit::SetTempo { bpm, bar, ramp } => ai_arrange::set_tempo(p, bpm, bar, ramp)?,
        SongEdit::EditTrack(c) => ai_arrange::edit_track(p, &c)?,
        SongEdit::AddFolder { name } => ai_arrange::add_folder(p, name)?,
        SongEdit::EditDevice(c) => ai_arrange::edit_device(p, &c)?,
        SongEdit::EditClip(c) => ai_arrange::edit_clip(p, &c)?,
        SongEdit::SetLoop { bar, bars } => ai_arrange::set_loop(p, bar, bars)?,
        SongEdit::SetMarkers { markers } => ai_arrange::set_markers(p, &markers)?,
        SongEdit::SetTimeSignature { beats, unit, bar } => {
            ai_arrange::set_time_signature(p, beats, unit, bar)?
        }
        SongEdit::SetModulator(c) => ai_arrange::set_modulator(p, &c)?,
        SongEdit::RenameTrack { track, name } => {
            let name = name.trim().to_owned();
            if name.is_empty() {
                return Err("the track needs a name".into());
            }
            (
                Edit::RenameTrack {
                    id: find_track(p, &track)?,
                    name,
                },
                json!({}),
            )
        }
        SongEdit::MoveClip {
            track,
            clip,
            bar,
            to_bar,
            to_track,
        } => move_clip_edit(p, track, clip, bar, to_bar, to_track)?,
        SongEdit::DuplicateClip {
            track,
            clip,
            bar,
            to_bar,
            to_track,
            linked,
        } => duplicate_clip_edit(p, track, clip, bar, to_bar, to_track, linked)?,
        SongEdit::UnlinkClip { track, clip, bar } => {
            let id = find_track(p, &track)?;
            let clip = find_clip(p, id, clip, bar)?;
            if !links::is_linked(p, &clip) {
                return Err(format!("clip {} is not linked", clip.id().0));
            }
            let changes = json!({"clip": clip.id().0});
            (Edit::Batch(links::unlink(p, &[(id, clip)])), changes)
        }
        SongEdit::SetAutomation {
            track,
            device,
            param,
            points,
            midi,
        } => set_automation_edit(p, track, device.map(|d| (d, midi)), param, points)?,
        SongEdit::AddBus { name } => {
            let n = p.tracks.len();
            let track = musiton_ui::arrange::new_track(p, name, TrackKind::Bus, n);
            let id = track.id;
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
        } => set_sidechain_edit(p, track, device, source)?,
        SongEdit::AddSend {
            track,
            bus,
            level_db,
            pre_fader,
        } => add_send_edit(p, track, bus, level_db, pre_fader)?,
    })
}

/// [`edit_for`] for [`SongEdit::AddTrack`].
fn add_track_edit(
    p: &mut Project,
    name: String,
    instrument: Option<String>,
    preset: Option<String>,
) -> Result<(Edit, Value), String> {
    let (kind, devices) = match instrument {
        Some(ty) => (
            TrackKind::Instrument,
            vec![instrument_slot(p, &ty, preset.as_deref())?],
        ),
        None => (TrackKind::Audio, Vec::new()),
    };
    let n = p.tracks.len();
    let track = Track {
        devices,
        ..musiton_ui::arrange::new_track(p, name, kind, n)
    };
    let id = track.id;
    Ok((
        Edit::AddTrack {
            index: p.tracks.len(),
            track: Some(track),
        },
        json!({"track": id.0}),
    ))
}

/// [`edit_for`] for [`SongEdit::SetParam`].
/// `device` is (index, is a MIDI effect).
fn set_param_edit(
    p: &mut Project,
    track: TrackRef,
    device: (usize, bool),
    param: String,
    value: Value,
) -> Result<(Edit, Value), String> {
    let id = find_track(p, &track)?;
    let t = p.track(id).ok_or("no track")?;
    let (d, params) = device_params(t, device.0, device.1)?;
    let info = named_param(d, params, &param)?;
    let v = param_value(info, &value)?;
    let room = d.type_id() == musiton_devices::CONVOLUTION
        && info.id.0 == musiton_devices::effects::convolution::id::ROOM;
    if room && !d.samples().is_empty() {
        // The chosen room takes the place of the recording.
        let mut devices = t.devices.clone();
        for x in devices.iter_mut().filter(|x| x.id == d.id) {
            x.set_param(info.id.0, Some(v));
            if let musiton_project::DeviceKind::Builtin { samples, .. } = &mut x.kind {
                samples.clear();
            }
        }
        return Ok((Edit::SetDevices { track: id, devices }, json!({"value": v})));
    }
    Ok((
        Edit::SetDeviceParam {
            track: id,
            device: d.id,
            param: info.id.0,
            value: (v != info.default).then_some(v),
        },
        json!({"value": v}),
    ))
}

/// [`edit_for`] for [`SongEdit::SetMix`].
fn set_mix_edit(
    p: &mut Project,
    track: TrackRef,
    volume_db: Option<f32>,
    pan: Option<f32>,
    mute: Option<bool>,
    solo: Option<bool>,
) -> Result<(Edit, Value), String> {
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
    if let Some(v) = solo {
        strip.solo = v;
    }
    Ok((
        Edit::SetStrip {
            track: Some(id),
            strip,
        },
        json!({}),
    ))
}

/// [`edit_for`] for [`SongEdit::MoveClip`].
fn move_clip_edit(
    p: &mut Project,
    track: TrackRef,
    clip: Option<u64>,
    bar: Option<f64>,
    to_bar: f64,
    to_track: Option<TrackRef>,
) -> Result<(Edit, Value), String> {
    let meter = p.meter();
    let id = find_track(p, &track)?;
    let c = find_clip(p, id, clip, bar)?;
    let start = bar_tick(&meter, to_bar)?;
    let to = to_track.map(|r| find_track(p, &r)).transpose()?;
    let mut edits = Vec::new();
    let mut on = id;
    if let Some(to) = to.filter(|t| *t != id) {
        check_clip_target(p, &c, to)?;
        edits.push(Edit::MoveClipToTrack {
            clip: c.id(),
            from: id,
            to,
            index: None,
        });
        on = to;
    }
    edits.push(Edit::MoveClip {
        track: on,
        clip: c.id(),
        start,
    });
    Ok((Edit::Batch(edits), json!({"clip": c.id().0, "track": on.0})))
}

/// [`edit_for`] for [`SongEdit::DuplicateClip`].
fn duplicate_clip_edit(
    p: &mut Project,
    track: TrackRef,
    clip: Option<u64>,
    bar: Option<f64>,
    to_bar: f64,
    to_track: Option<TrackRef>,
    linked: bool,
) -> Result<(Edit, Value), String> {
    let meter = p.meter();
    let id = find_track(p, &track)?;
    let mut copy = find_clip(p, id, clip, bar)?;
    let start = bar_tick(&meter, to_bar)?;
    let on = match to_track {
        Some(r) => find_track(p, &r)?,
        None => id,
    };
    check_clip_target(p, &copy, on)?;
    if linked {
        let (edits, ids) = links::linked_copies(p, &[(on, copy)], |c| c.set_start(start));
        let new = ids.first().map(|c| c.0);
        return Ok((Edit::Batch(edits), json!({"clip": new, "track": on.0})));
    }
    let new = ClipId(p.alloc_id());
    copy.set_id(new);
    copy.set_start(start);
    Ok((
        Edit::AddClip {
            track: on,
            clip: Some(copy),
        },
        json!({"clip": new.0, "track": on.0}),
    ))
}

/// [`edit_for`] for [`SongEdit::SetInstrument`].
fn set_instrument_edit(
    p: &mut Project,
    track: TrackRef,
    instrument: Option<String>,
    preset: Option<String>,
    sfz: Option<String>,
    bank: Option<u16>,
    program: Option<u16>,
) -> Result<(Edit, Value), String> {
    let id = find_track(p, &track)?;
    let ty = match (&instrument, &sfz) {
        (Some(i), Some(_)) if i != musiton_devices::SFZ => {
            return Err(format!(
                "sfz needs the instrument \"{}\" (Sample instrument), not {i}",
                musiton_devices::SFZ
            ))
        }
        (_, Some(_)) => musiton_devices::SFZ.to_owned(),
        (Some(i), None) => i.clone(),
        (None, None) => return Err("give an instrument or an sfz path".into()),
    };
    let mut slot = instrument_slot(p, &ty, preset.as_deref())?;
    if let Some(path) = &sfz {
        let path = sample_instrument_path(path, bank, program)?;
        if let musiton_project::DeviceKind::Builtin { sfz, .. } = &mut slot.kind {
            *sfz = Some(path);
        }
    }
    let t = p.track(id).ok_or("no track")?;
    if t.kind != TrackKind::Instrument {
        return Err(format!("{} is not an instrument track", t.name));
    }
    // A drum rack that stays one keeps its pad files under the new kit, as in the panel.
    let rack = |d: &DeviceSlot| d.type_id() == musiton_devices::DRUM_RACK;
    if let Some(old) = t.devices.first().filter(|d| rack(d) && rack(&slot)) {
        crate::drum_rack_layout().keep_sample_pads(&mut slot, old.samples());
    }
    let mut devices = t.devices.clone();
    match devices.first_mut() {
        Some(first) => *first = slot,
        None => devices.push(slot),
    }
    Ok((Edit::SetDevices { track: id, devices }, json!({})))
}

/// [`edit_for`] for [`SongEdit::AddChain`].
fn add_chain_edit(
    p: &mut Project,
    track: TrackRef,
    chain: String,
) -> Result<(Edit, Value), String> {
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
    Ok((
        Edit::SetDevices { track: id, devices },
        json!({"first_device": first, "devices": count}),
    ))
}

/// [`edit_for`] for [`SongEdit::AddEffect`].
fn add_effect_edit(
    p: &mut Project,
    track: TrackRef,
    effect: String,
    preset: Option<String>,
    (params, path): (BTreeMap<String, Value>, Option<PathSpec>),
) -> Result<(Edit, Value), String> {
    let id = find_track(p, &track)?;
    let ty = musiton_devices::EFFECTS
        .iter()
        .find(|t| t.type_id == effect);
    let ty = ty.ok_or_else(|| {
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
    if let Some(path) = &path {
        slot.path = Some(crate::ai_paths::find_path(t, path)?);
    }
    let mut devices = t.devices.clone();
    devices.push(slot);
    let index = devices.len() - 1;
    Ok((
        Edit::SetDevices { track: id, devices },
        json!({"device": index}),
    ))
}

/// [`edit_for`] for [`SongEdit::AddMidiEffect`].
fn add_midi_effect_edit(
    p: &mut Project,
    track: TrackRef,
    effect: String,
    preset: Option<String>,
    params: BTreeMap<String, Value>,
) -> Result<(Edit, Value), String> {
    let id = find_track(p, &track)?;
    let t = p.track(id).ok_or("no track")?;
    if t.kind != TrackKind::Instrument {
        return Err(format!(
            "{} is not an instrument track; MIDI effects need one",
            t.name
        ));
    }
    let ty = musiton_devices::midi_effect_type(&effect).ok_or_else(|| {
        let all: Vec<&str> = musiton_devices::MIDI_EFFECTS
            .iter()
            .map(|t| t.type_id)
            .collect();
        format!(
            "unknown MIDI effect {effect}; choose from {}",
            all.join(", ")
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
    crate::device_edits::follow_song_key(p, &mut slot);
    let t = p.track(id).ok_or("no track")?;
    let mut devices = t.midi_effects.clone();
    devices.push(slot);
    let index = devices.len() - 1;
    Ok((
        Edit::SetMidiEffects { track: id, devices },
        json!({"device": index, "midi": true}),
    ))
}

/// The parameter called `param` of a device (index, whether it is a MIDI effect), or without
/// one the track's volume or pan.
pub(crate) fn param_target(
    t: &Track,
    device: Option<(usize, bool)>,
    param: &str,
) -> Result<(ParamTarget, &'static ParamInfo), String> {
    Ok(match device {
        Some((i, midi)) => {
            let (d, params) = device_params(t, i, midi)?;
            let info = named_param(d, params, param)?;
            if musiton_devices::fixed_params(d.type_id()).contains(&info.id.0) {
                return Err(format!("{} cannot be automated", info.name));
            }
            (
                ParamTarget::Device {
                    device: d.id,
                    param: info.id.0,
                },
                info,
            )
        }
        None if param.eq_ignore_ascii_case("volume") => {
            (ParamTarget::Volume, &musiton_project::VOLUME_PARAM)
        }
        None if param.eq_ignore_ascii_case("pan") => {
            (ParamTarget::Pan, &musiton_project::PAN_PARAM)
        }
        None => return Err("without a device the parameter is \"volume\" or \"pan\"".into()),
    })
}

/// [`edit_for`] for [`SongEdit::SetAutomation`].
/// `device` is (index, is a MIDI effect), `None` for volume or pan.
fn set_automation_edit(
    p: &mut Project,
    track: TrackRef,
    device: Option<(usize, bool)>,
    param: String,
    points: Vec<AutoSpec>,
) -> Result<(Edit, Value), String> {
    let id = find_track(p, &track)?;
    let t = p.track(id).ok_or("no track")?;
    let (target, info) = param_target(t, device, &param)?;
    let value = |v: &Value| param_value(info, v).map(|v| info.to_normalized(v));
    lane_edit(p, id, target, &points, &value)
}

/// Replaces the automation lane of `target` on track `id` with `points`; `normalized` turns
/// a point's value into 0..1.
pub(crate) fn lane_edit(
    p: &Project,
    id: TrackId,
    target: ParamTarget,
    points: &[AutoSpec],
    normalized: &dyn Fn(&Value) -> Result<f32, String>,
) -> Result<(Edit, Value), String> {
    let meter = p.meter();
    let t = p.track(id).ok_or("no track")?;
    let mut pts = Vec::new();
    for s in points {
        pts.push(AutoPoint {
            tick: beat_tick(&meter, s.bar, s.beat)?,
            value: normalized(&s.value)?,
            curve: 0.0,
        });
    }
    pts.sort_by_key(|x| x.tick);
    pts.dedup_by_key(|x| x.tick);
    let mut lanes = t.automation.clone();
    let n = pts.len();
    match lanes.iter().position(|l| l.target == target) {
        Some(i) if pts.is_empty() => {
            lanes.remove(i);
        }
        Some(i) => {
            lanes[i].points = pts;
            lanes[i].mode = AutoMode::Read;
        }
        None if pts.is_empty() => {
            return Err("there is no automation lane for that parameter".into())
        }
        None => lanes.push(AutomationLane {
            target,
            points: pts,
            mode: AutoMode::Read,
        }),
    }
    Ok((
        Edit::SetAutomation { track: id, lanes },
        json!({"points": n}),
    ))
}

/// [`edit_for`] for [`SongEdit::SetSidechain`].
fn set_sidechain_edit(
    p: &mut Project,
    track: TrackRef,
    device: usize,
    source: Option<TrackRef>,
) -> Result<(Edit, Value), String> {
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
        && musiton_devices::effect_type(d.type_id()).is_some_and(|ty| ty.sidechain_param.is_some());
    if !takes_sidechain {
        return Err(format!(
            "device {device} ({}) has no sidechain input; compressor, gate and multiband do",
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
    Ok((
        Edit::SetDevices { track: id, devices },
        json!({"sidechain": source.map(|s| s.0)}),
    ))
}

/// [`edit_for`] for [`SongEdit::AddSend`].
fn add_send_edit(
    p: &mut Project,
    track: TrackRef,
    bus: TrackRef,
    level_db: Option<f32>,
    pre_fader: Option<bool>,
) -> Result<(Edit, Value), String> {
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
    Ok((
        Edit::SetStrip {
            track: Some(id),
            strip,
        },
        json!({}),
    ))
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
        "midi_effects": musiton_devices::MIDI_EFFECTS.iter().map(|t| json!({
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
    fn a_new_kit_keeps_the_drum_rack_pads_that_have_a_sample() {
        use musiton_devices::drum_rack::{id, sound};
        let mut p = Project::default();
        let t = apply(
            &mut p,
            json!({"action": "add_track", "name": "Beat", "instrument": "drumrack"}),
        )["track"]
            .as_u64()
            .unwrap();
        // Pad 2 (key 37) plays a file.
        let zone = musiton_project::SampleZone {
            key: 37,
            asset: musiton_core::ids::AssetId(9),
            root_key: None,
            lo_key: None,
            hi_key: None,
            lo_vel: None,
            hi_vel: None,
            tune: 0.0,
        };
        let rack = &mut p.track_mut(TrackId(t)).unwrap().devices[0];
        if let musiton_project::DeviceKind::Builtin { samples, .. } = &mut rack.kind {
            samples.push(zone);
        }
        rack.set_param(id::pad(1, id::SOUND), Some(f32::from(sound::SAMPLE)));
        apply(
            &mut p,
            json!({"action": "set_instrument", "track": t, "instrument": "drumrack",
                "preset": "808 kit"}),
        );
        let kit = musiton_devices::instrument_type(musiton_devices::DRUM_RACK)
            .and_then(|ty| ty.presets.iter().find(|(n, _)| *n == "808 kit"))
            .map(|(_, values)| *values)
            .unwrap();
        let kit_value = |param: u64| kit.iter().find(|(i, _)| *i == param).map(|(_, v)| *v);
        let d = &p.track(TrackId(t)).unwrap().devices[0];
        assert_eq!(d.samples(), &[zone]);
        assert_eq!(
            d.param(id::pad(1, id::SOUND)),
            Some(f32::from(sound::SAMPLE))
        );
        let kick = id::pad(0, id::SOUND);
        assert_eq!(d.param(kick), kit_value(kick));
        // Another instrument type starts without the rack's files.
        apply(
            &mut p,
            json!({"action": "set_instrument", "track": t, "instrument": "polysynth"}),
        );
        assert!(p.track(TrackId(t)).unwrap().devices[0].samples().is_empty());
    }

    #[test]
    fn generated_notes_fill_a_clip_range_in_one_step() {
        let mut p = Project::default();
        let t = apply(
            &mut p,
            json!({"action": "add_track", "name": "Drums", "instrument": "drums"}),
        )["track"]
            .as_u64()
            .unwrap();
        let c = apply(
            &mut p,
            json!({"action": "add_clip", "track": t, "bar": 1, "bars": 2,
                "notes": [{"pitch": "C5", "beat": 6}]}),
        )["clip"]
            .as_u64()
            .unwrap();
        let out = apply(
            &mut p,
            json!({"action": "generate_notes", "track": t, "clip": c, "generator": "euclid",
                "to_beat": 4}),
        );
        let Some(Clip::Midi(m)) = p.track(TrackId(t)).unwrap().clips.first() else {
            panic!("midi clip")
        };
        // Bar 1 has the default beat, bar 2 keeps its note.
        assert_eq!(out["notes"].as_u64(), Some(m.notes.len() as u64 - 1));
        assert!(m
            .notes
            .iter()
            .any(|n| n.pitch == 72 && n.start == Tick(6 * PPQ)));
        assert!(m.notes.iter().all(|n| n.start.0 < 4 * PPQ || n.pitch == 72));
        assert_eq!(m.notes.iter().filter(|n| n.pitch == 36).count(), 4);
        let bad = |e: Value| {
            let e: SongEdit = serde_json::from_value(e).unwrap();
            edit_for(&mut p.clone(), e).map(|_| ()).unwrap_err()
        };
        assert!(
            bad(json!({"action": "generate_notes", "track": t, "clip": c,
            "generator": "seed", "from_beat": 9}))
            .contains("range")
        );
        assert!(
            bad(json!({"action": "generate_notes", "track": t, "clip": c,
            "generator": "seed", "scale": "Nope"}))
            .contains("unknown scale")
        );
    }

    #[test]
    fn choosing_a_room_drops_the_recording_and_rooms_are_not_automated() {
        let mut p = Project::default();
        let added = json!({"action": "add_track", "name": "Lead", "instrument": "polysynth"});
        let t = apply(&mut p, added)["track"].as_u64().unwrap();
        let effect = json!({"action": "add_effect", "track": t, "effect": "convolution"});
        apply(&mut p, effect);
        let id = TrackId(t);
        let mut devices = p.track(id).unwrap().devices.clone();
        if let musiton_project::DeviceKind::Builtin { samples, .. } = &mut devices[1].kind {
            let asset = musiton_core::ids::AssetId(99);
            samples.push(musiton_project::SampleZone::new(60, asset));
        }
        p.tracks[0].devices = devices;
        let set = |param: &str, value: Value| {
            json!({"action": "set_param", "track": t, "device": 1,
                "param": param, "value": value})
        };
        apply(&mut p, set("Mix", json!(0.5)));
        assert_eq!(p.track(id).unwrap().devices[1].samples().len(), 1);
        apply(&mut p, set("Room", json!("Church")));
        let d = &p.track(id).unwrap().devices[1];
        assert!(d.samples().is_empty());
        let room = musiton_devices::effects::convolution::id::ROOM;
        assert_eq!(d.param(room), Some(4.0));
        let lane = json!({"action": "set_automation", "track": t, "device": 1,
            "param": "Room", "points": [{"bar": 1.0, "value": "Church"}]});
        let lane: SongEdit = serde_json::from_value(lane).unwrap();
        let refused = edit_for(&mut p, lane).map(|_| ()).unwrap_err();
        assert!(refused.contains("cannot be automated"), "{refused}");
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
    fn midi_effects_are_added_set_listed_and_removed() {
        let mut p = Project::default();
        let t = apply(
            &mut p,
            json!({"action": "add_track", "name": "Keys", "instrument": "polysynth"}),
        )["track"]
            .as_u64()
            .unwrap();
        let audio = apply(&mut p, json!({"action": "add_track", "name": "Vox"}))["track"]
            .as_u64()
            .unwrap();
        let bad = |p: &Project, e: Value| {
            let e: SongEdit = serde_json::from_value(e).unwrap();
            edit_for(&mut p.clone(), e).map(|_| ()).unwrap_err()
        };
        assert!(bad(
            &p,
            json!({"action": "add_midi_effect", "track": t, "effect": "nope"})
        )
        .contains("unknown MIDI effect"));
        assert!(bad(
            &p,
            json!({"action": "add_midi_effect", "track": audio, "effect": "arp"})
        )
        .contains("not an instrument track"));
        assert!(bad(
            &p,
            json!({"action": "remove_device", "track": t, "device": 0, "midi": true})
        )
        .contains("no MIDI effect 0"));
        assert_eq!(
            catalog()["midi_effects"].as_array().map(Vec::len),
            Some(musiton_devices::MIDI_EFFECTS.len())
        );

        // Every MIDI effect type: add (with its last preset and a knob by name), read back,
        // set, then remove; the instrument chain is never touched.
        for ty in musiton_devices::MIDI_EFFECTS {
            let preset = ty.presets.last().map(|(n, _)| *n);
            let knob = ty.params.first().map(|i| (i.name, i.max));
            let mut edit = json!({"action": "add_midi_effect", "track": "keys",
                "effect": ty.type_id, "preset": preset});
            if let Some((name, max)) = knob {
                edit["params"] = json!({ name: max });
            }
            let out = apply(&mut p, edit);
            assert_eq!(out["midi"], true);
            let index = out["device"].as_u64().unwrap() as usize;
            let track = p.track(TrackId(t)).unwrap();
            assert_eq!(track.devices.len(), 1, "{}", ty.type_id);
            assert_eq!(track.midi_effects[index].type_id(), ty.type_id);
            assert_eq!(midi_effects_json(track)[index]["type"], ty.type_id);
            let r = params_json(&p, &TrackRef::Id(t), index, true).unwrap();
            assert_eq!(
                (r["type"].as_str(), r["midi"].as_bool()),
                (Some(ty.type_id), Some(true))
            );
            if let Some((name, max)) = knob {
                assert_eq!(r["params"][0]["value"].as_f64(), Some(f64::from(max)));
                apply(
                    &mut p,
                    json!({"action": "set_param", "track": t, "device": index, "midi": true,
                        "param": name, "value": max}),
                );
                apply(
                    &mut p,
                    json!({"action": "set_automation", "track": t, "device": index,
                        "midi": true, "param": name, "points": [{"bar": 1, "value": max}]}),
                );
                let track = p.track(TrackId(t)).unwrap();
                let lanes = automation_json(&p, track);
                let lane = lanes.as_array().unwrap().last().unwrap();
                assert_eq!(
                    (lane["device"].as_u64(), lane["midi"].as_bool()),
                    (Some(index as u64), Some(true))
                );
            }
            apply(
                &mut p,
                json!({"action": "remove_device", "track": t, "device": index, "midi": true}),
            );
            let track = p.track(TrackId(t)).unwrap();
            assert!(track.midi_effects.is_empty());
            assert_eq!(track.devices.len(), 1);
        }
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

    #[test]
    fn an_assistant_loads_sample_instruments() {
        let dir = std::env::temp_dir().join(format!("musiton-ai-sfz-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sfz = dir.join("piano.sfz");
        std::fs::write(&sfz, "<region> sample=a.wav pitch_keycenter=60\n").unwrap();
        let sf2 = dir.join("gm.sf2");
        std::fs::write(&sf2, b"RIFF").unwrap();
        let mut p = Project::default();
        let t = apply(
            &mut p,
            json!({"action": "add_track", "name": "Keys", "instrument": "polysynth"}),
        )["track"]
            .as_u64()
            .unwrap();
        let path = sfz.to_string_lossy().into_owned();
        let sfz_of = |p: &Project| {
            let d = &p.track(TrackId(t)).unwrap().devices[0];
            (d.type_id().to_owned(), d.sfz().map(str::to_owned))
        };
        apply(
            &mut p,
            json!({"action": "set_instrument", "track": "Keys", "sfz": path}),
        );
        assert_eq!(sfz_of(&p), ("sfz".to_owned(), Some(path.clone())));
        // A SoundFont is stored like the file picker does: file#bank:program.
        let sf2_path = sf2.to_string_lossy().into_owned();
        apply(
            &mut p,
            json!({"action": "set_instrument", "track": t, "sfz": sf2_path, "bank": 128, "program": 25}),
        );
        let stored = sfz_of(&p).1.unwrap();
        assert_eq!(
            crate::assets::parse_sf2_path(&stored),
            Some((sf2.clone(), 128, 25))
        );
        // Mistakes are explained and change nothing.
        for bad in [
            json!({"track": t, "sfz": "relative/x.sfz"}),
            json!({"track": t, "sfz": dir.join("none.sfz").to_string_lossy()}),
            json!({"track": t, "sfz": dir.join("x.wav").to_string_lossy()}),
            json!({"track": t, "instrument": "polysynth", "sfz": path}),
            json!({"track": t}),
        ] {
            let mut j = bad;
            j["action"] = json!("set_instrument");
            assert!(try_apply(&mut p, j.clone()).is_err(), "{j}");
        }
        assert_eq!(sfz_of(&p).1.as_deref(), Some(stored.as_str()));
        // Undo: the old instrument comes back.
        let e: SongEdit = serde_json::from_value(
            json!({"action": "set_instrument", "track": t, "instrument": "fm"}),
        )
        .unwrap();
        let (mut edit, _) = edit_for(&mut p, e).unwrap();
        edit.apply(&mut p).unwrap();
        assert_eq!(sfz_of(&p), ("fm".to_owned(), None));
        edit.revert(&mut p).unwrap();
        assert_eq!(sfz_of(&p).1.as_deref(), Some(stored.as_str()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_assistant_solos_renames_moves_and_copies() {
        let mut p = Project::default();
        let id = |v: Value| v["track"].as_u64().unwrap();
        let a = id(apply(
            &mut p,
            json!({"action": "add_track", "name": "A", "instrument": "polysynth"}),
        ));
        let b = id(apply(
            &mut p,
            json!({"action": "add_track", "name": "B", "instrument": "fm"}),
        ));
        let audio = id(apply(&mut p, json!({"action": "add_track", "name": "Vox"})));
        apply(
            &mut p,
            json!({"action": "set_mix", "track": "A", "solo": true, "mute": false}),
        );
        let strip = |p: &Project| p.track(TrackId(a)).unwrap().strip.clone();
        assert!(strip(&p).solo && !strip(&p).mute);
        apply(
            &mut p,
            json!({"action": "set_mix", "track": a, "mute": true}),
        );
        assert!(strip(&p).solo && strip(&p).mute, "solo is kept");
        apply(
            &mut p,
            json!({"action": "rename_track", "track": "a", "name": " Lead "}),
        );
        assert_eq!(p.track(TrackId(a)).unwrap().name, "Lead");
        assert!(try_apply(
            &mut p,
            json!({"action": "rename_track", "track": a, "name": " "})
        )
        .is_err());

        let clip = apply(
            &mut p,
            json!({"action": "add_clip", "track": "Lead", "bar": 2, "bars": 2,
                "notes": [{"pitch": "C4", "beat": 0}]}),
        )["clip"]
            .as_u64()
            .unwrap();
        let clips = |p: &Project, t: u64| -> Vec<(u64, i64)> {
            p.track(TrackId(t))
                .unwrap()
                .clips
                .iter()
                .map(|c| (c.id().0, c.start().0))
                .collect()
        };
        let bar = 4 * PPQ;
        // Move by clip id, then by a bar the clip covers.
        apply(
            &mut p,
            json!({"action": "move_clip", "track": a, "clip": clip, "to_bar": 5}),
        );
        assert_eq!(clips(&p, a), vec![(clip, 4 * bar)]);
        let out = apply(
            &mut p,
            json!({"action": "move_clip", "track": "Lead", "bar": 6, "to_bar": 1}),
        );
        assert_eq!(out["clip"], clip);
        assert_eq!(clips(&p, a), vec![(clip, 0)]);
        // To another track: one undo step puts it back on both counts.
        let e: SongEdit = serde_json::from_value(json!({"action": "move_clip", "track": a,
            "clip": clip, "to_bar": 3, "to_track": "B"}))
        .unwrap();
        let (mut edit, out) = edit_for(&mut p, e).unwrap();
        assert_eq!(out["track"], b);
        edit.apply(&mut p).unwrap();
        assert!(clips(&p, a).is_empty());
        assert_eq!(clips(&p, b), vec![(clip, 2 * bar)]);
        edit.revert(&mut p).unwrap();
        assert_eq!(clips(&p, a), vec![(clip, 0)]);
        assert!(clips(&p, b).is_empty());
        // A MIDI clip does not go to an audio track; missing or unclear clips are errors.
        assert!(try_apply(
            &mut p,
            json!({"action": "move_clip", "track": a, "clip": clip, "to_bar": 1, "to_track": audio}),
        )
        .is_err());
        assert!(try_apply(
            &mut p,
            json!({"action": "move_clip", "track": a, "bar": 9, "to_bar": 1})
        )
        .is_err());
        assert!(try_apply(
            &mut p,
            json!({"action": "move_clip", "track": a, "to_bar": 1})
        )
        .is_err());
        assert!(try_apply(
            &mut p,
            json!({"action": "move_clip", "track": a, "clip": clip, "to_bar": 0})
        )
        .is_err());

        // Duplicate: a new id, the notes, and the original stays.
        let out = apply(
            &mut p,
            json!({"action": "duplicate_clip", "track": "Lead", "clip": clip, "to_bar": 3, "to_track": "B"}),
        );
        let copy = out["clip"].as_u64().unwrap();
        assert_ne!(copy, clip);
        assert_eq!(clips(&p, a), vec![(clip, 0)]);
        assert_eq!(clips(&p, b), vec![(copy, 2 * bar)]);
        let Clip::Midi(m) = &p.track(TrackId(b)).unwrap().clips[0] else {
            panic!("midi")
        };
        assert_eq!(m.notes.len(), 1);
        apply(
            &mut p,
            json!({"action": "duplicate_clip", "track": "Lead", "bar": 1, "to_bar": 9}),
        );
        assert_eq!(clips(&p, a).len(), 2);
    }

    #[test]
    fn an_assistant_links_and_unlinks_clips() {
        let mut p = Project::default();
        let t = apply(
            &mut p,
            json!({"action": "add_track", "name": "Lead", "instrument": "polysynth", "preset": null}),
        )["track"]
            .as_u64()
            .unwrap();
        let note = |pitch: u8| json!([{"pitch": pitch, "beat": 0, "length": 1}]);
        let clip = apply(
            &mut p,
            json!({"action": "add_clip", "track": t, "bar": 1, "bars": 1, "notes": note(60)}),
        )["clip"]
            .as_u64()
            .unwrap();
        let copy = apply(
            &mut p,
            json!({"action": "duplicate_clip", "track": t, "clip": clip, "to_bar": 2, "linked": true}),
        )["clip"]
            .as_u64()
            .unwrap();
        let pitches = |p: &Project| -> Vec<u8> {
            let clips = p.tracks[0].clips.iter();
            clips
                .filter_map(|c| match c {
                    Clip::Midi(m) => Some(m.notes[0].pitch),
                    Clip::Audio(_) => None,
                })
                .collect()
        };
        let set = |p: &mut Project, pitch: u8| {
            apply(
                p,
                json!({"action": "set_notes", "track": t, "clip": copy, "notes": note(pitch)}),
            );
        };
        set(&mut p, 64);
        assert_eq!(pitches(&p), [64, 64]);
        let unlink = json!({"action": "unlink_clip", "track": t, "bar": 2});
        apply(&mut p, unlink.clone());
        set(&mut p, 67);
        assert_eq!(pitches(&p), [64, 67]);
        assert!(try_apply(&mut p, unlink).is_err());
    }

    #[test]
    fn an_assistant_reads_parameters_and_writes_automation() {
        let mut p = Project::default();
        let t = apply(
            &mut p,
            json!({"action": "add_track", "name": "Pad", "instrument": "polysynth", "preset": null}),
        )["track"]
            .as_u64()
            .unwrap();
        let fx = apply(
            &mut p,
            json!({"action": "add_effect", "track": t, "effect": "eq"}),
        )["device"]
            .as_u64()
            .unwrap() as usize;
        let ty = musiton_devices::effect_type("eq").unwrap();
        let first = ty.params[0];
        apply(
            &mut p,
            json!({"action": "set_param", "track": t, "device": fx, "param": first.name, "value": first.max}),
        );
        let r = params_json(&p, &TrackRef::Name("pad".into()), fx, false).unwrap();
        assert_eq!(r["type"], "eq");
        let params = r["params"].as_array().unwrap();
        assert_eq!(params.len(), ty.params.len());
        assert_eq!(params[0]["name"], first.name);
        assert_eq!(params[0]["value"].as_f64().unwrap() as f32, first.max);
        assert_eq!(params[0]["changed"], true);
        assert!(params[1..].iter().all(|x| x["changed"] == false));
        assert!(params[0]["text"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(params_json(&p, &TrackRef::Id(t), 9, false).is_err());
        assert!(params_json(&p, &TrackRef::Name("none".into()), 0, false).is_err());
        // Instruments list theirs too.
        let r = params_json(&p, &TrackRef::Id(t), 0, false).unwrap();
        assert_eq!(
            r["params"].as_array().unwrap().len(),
            musiton_devices::instrument_type("polysynth")
                .unwrap()
                .params
                .len()
        );

        // Automation: points at bar + beat, values in the parameter's units.
        let out = apply(
            &mut p,
            json!({"action": "set_automation", "track": t, "device": fx, "param": first.name,
                "points": [{"bar": 3, "beat": 2, "value": first.max}, {"bar": 1, "value": first.min}]}),
        );
        assert_eq!(out["points"], 2);
        let lane = &p.track(TrackId(t)).unwrap().automation[0];
        assert_eq!(lane.points[0].tick, Tick(0), "sorted");
        assert_eq!(lane.points[1].tick, Tick(2 * 4 * PPQ + 2 * PPQ));
        assert_eq!(lane.points[0].value, 0.0);
        assert_eq!(lane.points[1].value, 1.0);
        let json = automation_json(&p, p.track(TrackId(t)).unwrap());
        assert_eq!(json[0]["param"], first.name);
        assert_eq!(json[0]["points"][1]["bar"], 3);
        assert_eq!(json[0]["points"][1]["beat"], 2.0);
        // A second call replaces the lane; the fader works without a device.
        apply(
            &mut p,
            json!({"action": "set_automation", "track": t, "device": fx, "param": first.name,
                "points": [{"bar": 1, "value": first.default}]}),
        );
        apply(
            &mut p,
            json!({"action": "set_automation", "track": t, "param": "volume",
                "points": [{"bar": 1, "value": 0}, {"bar": 5, "value": -60}]}),
        );
        let lanes = &p.track(TrackId(t)).unwrap().automation;
        assert_eq!(lanes.len(), 2);
        assert_eq!(lanes[0].points.len(), 1);
        assert_eq!(lanes[1].target, ParamTarget::Volume);
        // No points removes the lane (and undo brings it back).
        let e: SongEdit = serde_json::from_value(json!({"action": "set_automation", "track": t,
            "param": "volume", "points": []}))
        .unwrap();
        let (mut edit, _) = edit_for(&mut p, e).unwrap();
        edit.apply(&mut p).unwrap();
        assert_eq!(p.track(TrackId(t)).unwrap().automation.len(), 1);
        edit.revert(&mut p).unwrap();
        assert_eq!(p.track(TrackId(t)).unwrap().automation.len(), 2);
        for bad in [
            json!({"track": t, "device": fx, "param": "Nope", "points": []}),
            json!({"track": t, "param": "Gain", "points": []}),
            json!({"track": t, "device": 7, "param": "x", "points": []}),
            json!({"track": t, "param": "pan", "points": []}),
            json!({"track": t, "param": "volume", "points": [{"bar": 0, "value": 0}]}),
        ] {
            let mut j = bad;
            j["action"] = json!("set_automation");
            assert!(try_apply(&mut p, j.clone()).is_err(), "{j}");
        }
    }

    fn wav(dir: &std::path::Path, name: &str) -> String {
        let audio = musiton_core::audio::AudioData {
            sample_rate: 48_000,
            channels: vec![vec![0.25; 4_800]],
        };
        let path = dir.join(name);
        musiton_io::file::write_wav(&audio, &path).unwrap();
        path.to_string_lossy().into_owned()
    }

    /// `set_samples`: refused for an unsaved song, validates zones, imports the files like
    /// the GUI, stores root key / ranges / tune, replaces or adds, shows them in get_params.
    #[test]
    fn set_samples_imports_zones_and_reports_them() {
        let base = std::env::temp_dir().join(format!("musiton-ai-zones-{}", std::process::id()));
        let (src, song) = (base.join("src"), base.join("song"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&song).unwrap();
        let (a, b) = (wav(&src, "low.wav"), wav(&src, "high.wav"));
        let mut p = Project::default();
        let t = apply(
            &mut p,
            json!({"action": "add_track", "name": "Keys", "instrument": "polysynth"}),
        )["track"]
            .as_u64()
            .unwrap();
        let zones = |v: Value| -> Vec<ZoneSpec> { serde_json::from_value(v).unwrap() };
        let two = zones(json!([
            {"path": a, "root_key": "C3", "lo_key": 0, "hi_key": 59, "tune": 10.0},
            {"path": b, "root_key": 72, "lo_key": "C4", "hi_vel": 100}
        ]));
        let track = TrackRef::Id(t);

        // Not saved yet: a clear error and nothing changed.
        let e = set_samples(&mut p, None, &track, None, &two, true)
            .err()
            .unwrap();
        assert!(e.contains("not saved") && e.contains("song folder"), "{e}");
        assert!(p.assets.is_empty());

        // Bad zones.
        for bad in [
            json!([]),
            json!([{"path": a, "root_key": 60, "lo_key": 70, "hi_key": 60}]),
            json!([{"path": a, "root_key": 60, "lo_vel": 0}]),
            json!([{"path": a, "root_key": 60, "tune": 5000}]),
            json!([{"path": "relative.wav", "root_key": 60}]),
            json!([{"path": src.join("none.wav").to_string_lossy(), "root_key": 60}]),
            json!([{"path": a, "root_key": 200}]),
        ] {
            assert!(
                set_samples(&mut p, Some(&song), &track, None, &zones(bad), true).is_err(),
                "should refuse"
            );
        }
        assert!(p.assets.is_empty());

        // Good zones: the polysynth becomes a Sampler, files are copied into audio/.
        let done = set_samples(&mut p, Some(&song), &track, None, &two, true).unwrap();
        done.edit.clone().apply(&mut p).unwrap();
        assert_eq!(done.audio.len(), 2);
        assert!(song.join("audio/low.wav").is_file() && song.join("audio/high.wav").is_file());
        assert_eq!(done.answer["replaced_instrument"], "polysynth");
        let d = &p.track(TrackId(t)).unwrap().devices[0];
        assert_eq!(d.type_id(), musiton_devices::SAMPLER);
        let z = d.samples();
        assert_eq!(z.len(), 2);
        assert_eq!(
            (z[0].root_key, z[0].lo_key, z[0].hi_key, z[0].tune),
            (Some(48), Some(0), Some(59), 10.0)
        );
        assert_eq!(
            (z[1].root_key, z[1].lo_key, z[1].hi_key, z[1].hi_vel),
            (Some(72), Some(60), None, Some(100))
        );
        assert_ne!(z[0].asset, z[1].asset);

        // The zones show in get_params with their defaults filled in.
        let j = params_json(&p, &track, 0, false).unwrap();
        assert_eq!(j["samples"][1]["hi_key"], 127);
        assert_eq!(j["samples"][1]["lo_key"], 60);
        assert_eq!(j["samples"][0]["root_key"], 48.0);
        assert_eq!(j["samples"][1]["file"], "audio/high.wav");

        // Without replace the new zone is added; with replace the old ones go.
        let one = zones(json!([{"path": a, "root_key": 36, "hi_key": 35}]));
        let done = set_samples(&mut p, Some(&song), &track, None, &one, false).unwrap();
        assert!(done.answer.get("replaced_instrument").is_none());
        done.edit.clone().apply(&mut p).unwrap();
        assert_eq!(p.track(TrackId(t)).unwrap().devices[0].samples().len(), 3);
        // The same zone again with its defaults written out takes its place.
        let same = zones(
            json!([{"path": a, "root_key": 36, "lo_key": 0, "hi_key": 35,
            "lo_vel": 1, "hi_vel": 127}]),
        );
        let done = set_samples(&mut p, Some(&song), &track, None, &same, false).unwrap();
        done.edit.clone().apply(&mut p).unwrap();
        assert_eq!(p.track(TrackId(t)).unwrap().devices[0].samples().len(), 3);
        let done = set_samples(&mut p, Some(&song), &track, Some(0), &one, true).unwrap();
        done.edit.clone().apply(&mut p).unwrap();
        assert_eq!(p.track(TrackId(t)).unwrap().devices[0].samples().len(), 1);
        // Another device index that is no Sampler is refused.
        assert!(set_samples(&mut p, Some(&song), &track, Some(3), &one, true).is_err());

        // A Granular instrument keeps its type and takes one sample with its root key.
        let set = json!({"action": "set_instrument", "track": "Keys", "instrument": "granular"});
        apply(&mut p, set);
        assert!(set_samples(&mut p, Some(&song), &track, None, &two, true).is_err());
        for _ in 0..2 {
            let done = set_samples(&mut p, Some(&song), &track, None, &one, false).unwrap();
            assert!(done.answer.get("replaced_instrument").is_none());
            done.edit.clone().apply(&mut p).unwrap();
        }
        let d = &p.track(TrackId(t)).unwrap().devices[0];
        assert_eq!(d.type_id(), musiton_devices::GRANULAR);
        assert_eq!(d.samples().len(), 1);
        assert_eq!(d.param(musiton_devices::granular::id::ROOT), Some(36.0));
        assert_eq!(samples_json(&p, d)[0]["root_key"], 36.0);

        // A drum rack keeps its type: files go onto pads, whose sound becomes Sample.
        apply(
            &mut p,
            json!({"action": "set_instrument", "track": t, "instrument": "drumrack"}),
        );
        for bad in [
            json!([{"path": a, "root_key": 60}]),
            json!([{"path": a, "root_key": 38, "hi_key": 40}]),
            json!([{"path": a, "root_key": 38, "tune": 20}]),
            json!([{"path": a, "root_key": 38}, {"path": b, "root_key": 38}]),
        ] {
            let e = set_samples(&mut p, Some(&song), &track, None, &zones(bad), true);
            assert!(e.is_err(), "should refuse");
        }
        let pads = zones(json!([{"path": a, "root_key": "D2"}, {"path": b, "root_key": 39}]));
        let done = set_samples(&mut p, Some(&song), &track, None, &pads, true).unwrap();
        assert!(done.answer.get("replaced_instrument").is_none());
        assert_eq!(done.answer["zones"][0]["pad"], 3);
        done.edit.clone().apply(&mut p).unwrap();
        let d = &p.track(TrackId(t)).unwrap().devices[0];
        assert_eq!(d.type_id(), musiton_devices::DRUM_RACK);
        assert_eq!(d.samples().len(), 2);
        use musiton_devices::drum_rack::{id, sound};
        let sample = Some(f32::from(sound::SAMPLE));
        assert_eq!(d.param(id::pad(2, id::SOUND)), sample);
        assert_eq!(d.param(id::pad(3, id::SOUND)), sample);
        let one_pad = zones(json!([{"path": b, "root_key": 38}]));
        let done = set_samples(&mut p, Some(&song), &track, None, &one_pad, false).unwrap();
        done.edit.clone().apply(&mut p).unwrap();
        assert_eq!(p.track(TrackId(t)).unwrap().devices[0].samples().len(), 2);
        let j = params_json(&p, &track, 0, false).unwrap();
        assert_eq!(j["samples"][1]["pad"], 3);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn notes_can_bend_and_wobble() {
        let mut p = Project::default();
        apply(
            &mut p,
            json!({"action": "add_track", "name": "Lead", "instrument": "polysynth"}),
        );
        let clip = |notes: Value| json!({"action": "add_clip", "track": "Lead", "bar": 1, "bars": 1, "notes": notes});
        apply(
            &mut p,
            clip(json!([
                {"pitch": 60, "beat": 0, "bend": [[0, -2], [0.2, 0]], "chance": 40, "pan": -120, "tone": 30},
                {"pitch": 62, "beat": 1, "vibrato": {"semitones": 0.3, "from": 0.5}},
                {"pitch": 64, "beat": 2}
            ])),
        );
        let Clip::Midi(m) = &p.tracks[0].clips[0] else {
            panic!("no MIDI clip");
        };
        assert_eq!((m.notes[0].skip, m.notes[1].skip), (60, 0));
        let shade = m.notes[0].shade;
        assert_eq!((shade.pan, shade.tone), (-100, 30));
        assert!(m.notes[1].shade.is_plain());
        let at = |i: usize, x| m.notes[i].bend.curve(x);
        assert_eq!((at(0, 0.0), at(0, 0.2), at(0, 1.0)), (-2.0, 0.0, 0.0));
        let v = m.notes[1].bend.vibrato;
        assert_eq!((v.cents, v.rate, v.from), (30, 55, 500));
        assert!(m.notes[2].bend.is_plain());
        let many = clip(json!([{"pitch": 60, "beat": 0, "bend": vec![[0.5, 1.0]; 9]}]));
        let edit: SongEdit = serde_json::from_value(many).unwrap();
        assert!(edit_for(&mut p, edit).is_err());
    }

    #[test]
    fn lyrics_and_song_notes_are_written() {
        let mut p = Project::default();
        apply(
            &mut p,
            json!({"action": "add_track", "name": "Voice", "instrument": "polysynth"}),
        );
        apply(
            &mut p,
            json!({"action": "add_clip", "track": "Voice", "bar": 1, "bars": 1, "notes": [
                {"pitch": 60, "beat": 0, "lyric": "Twin-"}, {"pitch": 60, "beat": 1, "lyric": "kle"},
                {"pitch": 67, "beat": 2}]}),
        );
        let lyrics = |p: &Project| lyrics_json(&p.tracks[0].clips[0]);
        assert_eq!(lyrics(&p).as_deref(), Some("Twin-kle"));
        let clip = p.tracks[0].clips[0].id().0;
        let set = |p: &mut Project, text: &str| {
            apply(
                p,
                json!({"action": "set_lyrics", "track": "Voice", "clip": clip, "text": text}),
            )
        };
        let out = set(&mut p, "lit-tle star here");
        assert_eq!(out["syllables_without_note"], 1);
        assert_eq!(lyrics(&p).as_deref(), Some("lit-tle star"));
        set(&mut p, "");
        assert_eq!(lyrics(&p), None);
        apply(
            &mut p,
            json!({"action": "set_song_notes", "text": "louder\nchorus"}),
        );
        assert_eq!(p.notepad, "louder\nchorus");
    }

    #[test]
    fn the_key_is_set_changed_and_removed() {
        let mut p = Project::default();
        let keys = |p: &Project| -> Vec<(i64, String)> {
            let marks = p.keys.marks().iter();
            marks
                .map(|m| (m.tick.0 / (4 * PPQ) + 1, m.scale().unwrap().name()))
                .collect()
        };
        let set = |p: &mut Project, args: Value| {
            let mut edit = json!({"action": "set_key"});
            for (k, v) in args.as_object().unwrap() {
                edit[k] = v.clone();
            }
            apply(p, edit)
        };
        set(&mut p, json!({"key": "a", "scale": "minor"}));
        set(&mut p, json!({"key": "C", "bar": 9}));
        assert_eq!(keys(&p), [(1, "A Minor".into()), (9, "C Major".into())]);
        let text = crate::print_song::describe(&p);
        assert!(text.contains("Key: A Minor; from bar 9: C Major"), "{text}");
        // A new scale effect follows, one with a key of its own does not.
        apply(
            &mut p,
            json!({"action": "add_track", "name": "Keys", "instrument": "polysynth"}),
        );
        for (params, follows) in [(json!({}), true), (json!({"Key": "D"}), false)] {
            apply(
                &mut p,
                json!({"action": "add_midi_effect", "track": "Keys", "effect": "scale",
                    "params": params}),
            );
            let fx = p.tracks[0].midi_effects.last().unwrap();
            let on = fx.param(musiton_devices::midi_fx::scale::id::FOLLOW) == Some(1.0);
            assert_eq!(on, follows);
        }
        set(&mut p, json!({"key": "none", "bar": 9}));
        assert_eq!(keys(&p), [(1, "A Minor".into())]);
        let nothing: SongEdit =
            serde_json::from_value(json!({"action": "set_key", "key": "none", "bar": 9})).unwrap();
        assert!(edit_for(&mut p, nothing).is_err());
        set(&mut p, json!({"key": "none"}));
        assert!(p.keys.is_empty());
    }

    #[test]
    fn notes_are_chopped_and_stretched() {
        let mut p = Project::default();
        apply(
            &mut p,
            json!({"action": "add_track", "name": "Keys", "instrument": "polysynth"}),
        );
        apply(
            &mut p,
            json!({"action": "add_clip", "track": "Keys", "bar": 1, "bars": 1, "notes": [
                {"pitch": 60, "beat": 0, "beats": 1}, {"pitch": 62, "beat": 1, "beats": 1}]}),
        );
        let clip = p.tracks[0].clips[0].id().0;
        let spans = |p: &Project| -> Vec<(i64, i64)> {
            let Clip::Midi(m) = &p.tracks[0].clips[0] else {
                panic!("no MIDI clip");
            };
            let mut v: Vec<_> = m.notes.iter().map(|n| (n.start.0, n.length.0)).collect();
            v.sort_unstable();
            v
        };
        let edit = |action: &str, more: Value| {
            let mut e = json!({"action": action, "track": "Keys", "clip": clip});
            for (k, v) in more.as_object().unwrap() {
                e[k] = v.clone();
            }
            e
        };
        // Only the first beat, into triplets.
        apply(
            &mut p,
            edit("chop_notes", json!({"step": "1/8T", "to_beat": 1})),
        );
        assert_eq!(spans(&p), [(0, 320), (320, 320), (640, 320), (960, 960)]);
        apply(&mut p, edit("stretch_notes", json!({"factor": 0.5})));
        assert_eq!(spans(&p), [(0, 160), (160, 160), (320, 160), (480, 480)]);
        apply(
            &mut p,
            edit(
                "groove_notes",
                json!({"groove": "shuffle 1/8", "from_beat": 0.5}),
            ),
        );
        assert_eq!(spans(&p)[3], (640, 480));
        for bad in [
            edit("chop_notes", json!({"rhythm": "5+5"})),
            edit("chop_notes", json!({"from_beat": 3})),
            edit("groove_notes", json!({"groove": "Polka"})),
            edit("groove_notes", json!({"from_clip": 999})),
            edit("groove_notes", json!({})),
            edit("stretch_notes", json!({"factor": 10})),
            edit("stretch_notes", json!({"factor": 0})),
            edit("stretch_notes", json!({"factor": 1})),
            edit("chop_notes", json!({"step": "1/1"})),
        ] {
            let e: SongEdit = serde_json::from_value(bad.clone()).unwrap();
            assert!(edit_for(&mut p, e).is_err(), "{bad}");
        }
    }
}
