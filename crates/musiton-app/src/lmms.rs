//! Import of LMMS songs (`.mmp` and the packed `.mmpz`): tracks, notes, beats, samples,
//! tempo, volume and pan. LMMS instruments and effects do not exist here: samples play in the
//! sampler, drum sounds in the drum synth, everything else in the synth that comes nearest.
//! What was left out is written into the song's notes.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::io::Read;
use std::path::{Path, PathBuf};

use musiton_core::ids::{AssetId, ClipId, DeviceId, LinkId};
use musiton_core::{units, SamplePos, TempoMap, TempoPoint, Tick, TimeSig, PPQ};
use musiton_devices::{polysynth, sampler};
use musiton_project::{
    Asset, AudioClip, Clip, DeviceKind, DeviceSlot, MidiClip, Note, Project, SampleZone, Track,
    TrackKind,
};
use musiton_ui::arrange::new_track;

use crate::xml::{parse, Node};

/// File name extensions of LMMS songs.
pub const EXTENSIONS: [&str; 2] = ["mmp", "mmpz"];

/// LMMS counts 48 ticks per quarter note.
const TICK: i64 = PPQ / 48;
/// Ticks of LMMS in a 4/4 bar.
const BAR: i64 = 192;
/// Positions behind this (LMMS ticks) are taken for damage: about 10,000 bars.
const MAX_POS: f64 = 1_920_000.0;
/// Largest unpacked song file.
const MAX_XML: u64 = 512 * 1024 * 1024;
/// Length of a drum hit that rings on by itself.
const HIT: i64 = PPQ / 4;
/// Most notes a song may have once its beats are written out.
const MAX_NOTES: usize = 2_000_000;

/// Reads the LMMS song at `path` into a new song in `song_dir` (its samples are converted
/// into `song_dir/audio/` at `rate`).
pub fn import(path: &Path, song_dir: &Path, rate: u32) -> Result<Project, String> {
    import_with(path, song_dir, rate, sample_folders(path))
}

fn import_with(
    path: &Path,
    song_dir: &Path,
    rate: u32,
    folders: Vec<PathBuf>,
) -> Result<Project, String> {
    let root = parse(&read_xml(path)?, "lmms-project")?;
    let song = root.child("song").ok_or("the file holds no song")?;
    std::fs::create_dir_all(song_dir).map_err(|e| e.to_string())?;
    let mut p = Project {
        sample_rate: rate,
        loop_enabled: false,
        ..Project::default()
    };
    let head = Node::default();
    let head = root.child("head").unwrap_or(&head);
    read_head(head, song, &mut p);
    let mut import = Import {
        p,
        rate,
        song_dir,
        folders,
        assets: HashMap::new(),
        mixer: read_mixer(song),
        master_pitch: pos(head, "masterpitch").unwrap_or(0),
        left_out: LeftOut::default(),
        room: MAX_NOTES,
    };
    import.tracks(song);
    if import.room == 0 {
        return Err("the song has too many notes".to_owned());
    }
    import.left_out.count(song, head);
    let Import {
        mut p, left_out, ..
    } = import;
    p.notepad = left_out.text(path, song);
    musiton_project::repair(&mut p);
    Ok(p)
}

/// The XML of a song file: plain, or packed behind its length (`.mmpz`).
fn read_xml(path: &Path) -> Result<String, String> {
    if std::fs::metadata(path).map_err(|e| e.to_string())?.len() > MAX_XML {
        return Err("the file is too large".to_owned());
    }
    let data = musiton_core::files::read(path, MAX_XML).map_err(|e| e.to_string())?;
    let is_text = data
        .iter()
        .find(|b| !b.is_ascii_whitespace() && !matches!(b, 0xEF | 0xBB | 0xBF))
        .is_some_and(|b| *b == b'<');
    let xml = if is_text {
        data
    } else {
        let packed = data.get(4..).ok_or("the file is empty")?;
        let mut xml = Vec::new();
        flate2::read::ZlibDecoder::new(packed)
            .take(MAX_XML)
            .read_to_end(&mut xml)
            .map_err(|e| format!("the file is damaged ({e})"))?;
        xml
    };
    String::from_utf8(xml).map_err(|_| "the file is damaged (no text)".to_owned())
}

/// Where LMMS keeps samples: next to the song and in its usual folders.
fn sample_folders(song: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(dir) = song.parent() {
        dirs.push(dir.to_path_buf());
        dirs.push(dir.join("samples"));
        // "lmms/projects" and "lmms/samples" lie side by side.
        if let Some(lmms) = dir.parent() {
            dirs.push(lmms.join("samples"));
        }
    }
    if let Some(user) = directories::UserDirs::new() {
        dirs.push(user.home_dir().join("lmms/samples"));
        if let Some(documents) = user.document_dir() {
            dirs.push(documents.join("lmms/samples"));
        }
    }
    let installed = [
        "/usr/share/lmms/samples",
        "/usr/local/share/lmms/samples",
        "/var/lib/flatpak/app/io.lmms.LMMS/current/active/files/share/lmms/samples",
        "C:/Program Files/LMMS/data/samples",
        "C:/Program Files (x86)/LMMS/data/samples",
    ];
    dirs.extend(installed.map(PathBuf::from));
    dirs
}

/// The setting `key`: an attribute, or an element of its own once it is automated.
fn value(node: &Node, key: &str) -> Option<f64> {
    let v = node
        .num(key)
        .or_else(|| node.child(key).and_then(|c| c.num("value")))?;
    v.is_finite().then_some(v)
}

fn is_on(node: &Node, key: &str) -> bool {
    value(node, key).is_some_and(|v| v != 0.0)
}

/// A whole number: a position, a length (LMMS ticks) or a key.
fn pos(node: &Node, key: &str) -> Option<i64> {
    value(node, key).map(|v| v.clamp(-MAX_POS, MAX_POS) as i64)
}

/// The elements of `node` with the old or the new name (LMMS 1.3 renamed the clips).
fn either<'a>(node: &'a Node, names: [&'a str; 2]) -> impl Iterator<Item = &'a Node> + 'a {
    node.children
        .iter()
        .filter(move |c| names.contains(&c.name.as_str()))
}

fn gain_db(gain: f64) -> f32 {
    units::gain_to_db(gain as f32).clamp(-96.0, 12.0)
}

/// Tempo with its automation, time signature, loop and master volume.
fn read_head(head: &Node, song: &Node, p: &mut Project) {
    let bpm = |v: f64| v.clamp(10.0, 999.0);
    p.tempo = TempoMap::constant(bpm(value(head, "bpm").unwrap_or(140.0)));
    p.time_sig = TimeSig::new(
        value(head, "timesig_numerator").unwrap_or(4.0) as u8,
        value(head, "timesig_denominator").unwrap_or(4.0) as u8,
    );
    if let Some(id) = head.child("bpm").and_then(|b| b.attr("id")) {
        let mut points = Vec::new();
        for clip in automation(song).filter(|c| c.all("object").any(|o| o.attr("id") == Some(id))) {
            let start = pos(clip, "pos").unwrap_or(0);
            for t in clip.all("time") {
                if let (Some(at), Some(v)) = (pos(t, "pos"), value(t, "value")) {
                    let mut point = TempoPoint::step(Tick((start + at).max(0) * TICK), bpm(v));
                    point.ramp = value(clip, "prog").unwrap_or(0.0) > 0.0;
                    points.push(point);
                }
            }
        }
        if let Some(first) = points.iter().map(|t| t.tick).min() {
            if first.0 > 0 {
                points.push(TempoPoint::step(Tick(0), p.tempo.bpm_at(0.0)));
            }
            p.tempo = TempoMap::from_points(points);
        }
    }
    let master_channel = mixer_channels(song).find(|c| c.attr("num") == Some("0"));
    let gain = value(head, "mastervol").unwrap_or(100.0) / 100.0
        * master_channel
            .and_then(|c| value(c, "volume"))
            .unwrap_or(1.0);
    p.master.gain_db = gain_db(gain);
    if let Some(timeline) = song.child("timeline") {
        let ends = (pos(timeline, "lp0pos"), pos(timeline, "lp1pos"));
        if let (Some(from @ 0..), Some(to)) = ends {
            if to > from {
                p.loop_range = Some((Tick(from * TICK), Tick(to * TICK)));
                p.loop_enabled = is_on(timeline, "lpstate");
            }
        }
    }
}

/// All automation clips of the song.
fn automation(song: &Node) -> impl Iterator<Item = &Node> {
    let containers = song.child("trackcontainer").into_iter().chain([song]);
    containers
        .flat_map(|c| c.all("track"))
        .flat_map(|t| either(t, ["automationpattern", "automationclip"]))
}

fn mixer_channels(song: &Node) -> impl Iterator<Item = &Node> {
    either(song, ["fxmixer", "mixer"]).flat_map(|m| either(m, ["fxchannel", "mixerchannel"]))
}

/// Volume of each mixer channel on its way to the master (0 = muted).
fn read_mixer(song: &Node) -> HashMap<i64, f64> {
    let channels: HashMap<i64, &Node> = mixer_channels(song)
        .filter_map(|c| Some((pos(c, "num")?, c)))
        .collect();
    type Gains = HashMap<i64, f64>;
    fn gain(channels: &HashMap<i64, &Node>, known: &mut Gains, num: i64, depth: usize) -> f64 {
        // The volume of the master is the one of the song.
        let Some(c) = channels.get(&num).filter(|_| num != 0) else {
            return 1.0;
        };
        if let Some(gain) = known.get(&num) {
            return *gain;
        }
        // Counts while the ways behind it are followed: a circle leads nowhere.
        known.insert(num, 0.0);
        if depth > 64 || is_on(c, "muted") {
            return 0.0;
        }
        let gain = value(c, "volume").unwrap_or(1.0) * sent(channels, known, c, depth);
        known.insert(num, gain);
        gain
    }
    fn sent(channels: &HashMap<i64, &Node>, known: &mut Gains, c: &Node, depth: usize) -> f64 {
        // Before version 1.0 every channel went to the master.
        if c.child("send").is_none() {
            return 1.0;
        }
        // Parallel ways are there for their effects, which are left out: only the loudest
        // counts, or the same sound would play several times.
        c.all("send")
            .map(|s| {
                let to = pos(s, "channel").unwrap_or(0);
                value(s, "amount").unwrap_or(1.0) * gain(channels, known, to, depth + 1)
            })
            .fold(0.0, f64::max)
    }
    let mut known = Gains::new();
    for num in channels.keys() {
        gain(&channels, &mut known, *num, 0);
    }
    known
}

/// How a track turns LMMS notes into its own.
struct Sound {
    /// Added to every key, or the one key that all notes play (drum synth).
    keys: Keys,
    /// Length of the notes of the beat editor, which have none.
    step: i64,
    /// Volume of the sample.
    gain: f64,
}

enum Keys {
    Shift(i64),
    Drum(u8),
}

/// A clip in the making; times in ticks of Musiton, notes relative to it.
struct Part {
    start: i64,
    length: i64,
    notes: Vec<Note>,
    /// The beat it repeats from the beginning.
    beat: Option<usize>,
}

struct Import<'a> {
    p: Project,
    rate: u32,
    song_dir: &'a Path,
    folders: Vec<PathBuf>,
    /// Stored samples: source and cut → asset and its length in seconds.
    assets: HashMap<String, Option<(AssetId, f64)>>,
    mixer: HashMap<i64, f64>,
    master_pitch: i64,
    left_out: LeftOut,
    /// How many notes may still be added.
    room: usize,
}

impl Import<'_> {
    fn tracks(&mut self, song: &Node) {
        let Some(container) = song.child("trackcontainer") else {
            return;
        };
        let beats: Vec<&Node> = container
            .all("track")
            .filter(|t| t.attr("type") == Some("1"))
            .collect();
        let mut beat_tracks_done = false;
        for t in container.all("track") {
            match t.attr("type") {
                Some("0") => self.instrument_track(t, None),
                // The first beat track holds the instruments of all of them.
                Some("1") if !beat_tracks_done => {
                    beat_tracks_done = true;
                    let inner = beats
                        .iter()
                        .flat_map(|b| either(b, ["bbtrack", "patterntrack"]))
                        .find_map(|b| b.child("trackcontainer"));
                    for t in inner.iter().flat_map(|c| c.all("track")) {
                        if t.attr("type") == Some("0") {
                            self.instrument_track(t, Some(&beats));
                        }
                    }
                }
                Some("2") => self.sample_track(t),
                _ => {}
            }
        }
    }

    /// Adds a track with the name, volume and pan of `t` (`settings` holds the latter).
    fn track(&mut self, t: &Node, settings: &Node, kind: TrackKind) -> Track {
        let name = t.attr("name").unwrap_or("Track").to_owned();
        let n = self.p.tracks.len();
        let mut track = new_track(&mut self.p, name, kind, n);
        let channel = pos(settings, "fxch").or_else(|| pos(settings, "mixch"));
        let mixer = channel.and_then(|c| self.mixer.get(&c)).copied();
        let mixer = mixer.unwrap_or(1.0);
        let volume = value(settings, "vol").unwrap_or(100.0) / 100.0;
        track.strip.gain_db = gain_db(volume * if mixer > 0.0 { mixer } else { 1.0 });
        track.strip.pan = (value(settings, "pan").unwrap_or(0.0) / 100.0).clamp(-1.0, 1.0) as f32;
        track.strip.mute = is_on(t, "muted") || mixer <= 0.0;
        track
    }

    /// Adds an instrument track with its own clips, or with those of the `beats` it plays in.
    fn instrument_track(&mut self, t: &Node, beats: Option<&[&Node]>) {
        let empty = Node::default();
        let settings = t.child("instrumenttrack").unwrap_or(&empty);
        let patterns: Vec<&Node> = either(t, ["pattern", "midiclip"]).collect();
        if let Some(beats) = beats {
            let has_notes = |p: &&Node| p.child("note").is_some();
            let played = beats.iter().zip(&patterns).any(|(beat, pattern)| {
                let mut clips = either(beat, ["bbtco", "patternclip"]);
                has_notes(pattern) && !is_on(beat, "muted") && clips.any(|c| !is_on(c, "muted"))
            });
            if !played {
                if patterns.iter().any(has_notes) {
                    let name = t.attr("name").unwrap_or("Track");
                    self.left_out.unused.push(name.to_owned());
                }
                return;
            }
        }
        let mut track = self.track(t, settings, TrackKind::Instrument);
        let (device, sound) = self.instrument(settings, &track.name);
        track.strip.gain_db = (track.strip.gain_db + gain_db(sound.gain)).clamp(-96.0, 12.0);
        let bar = self.p.time_sig.ticks_per_bar();
        let parts: Vec<Part> = match beats {
            None => patterns
                .iter()
                .filter(|c| self.left_out.is_heard(c))
                .map(|c| {
                    let length = pos(c, "len").filter(|l| *l > 0);
                    let length = length.map_or_else(|| natural_length(c, bar), |l| l * TICK);
                    let mut notes = notes(c, &sound, pos(c, "off").unwrap_or(0) * TICK);
                    notes.retain(|n| n.start.0 < length);
                    Part {
                        start: pos(c, "pos").unwrap_or(0) * TICK,
                        length,
                        notes,
                        beat: None,
                    }
                })
                .collect(),
            Some(beats) => {
                // All beats are as long as their longest instrument.
                let all = beats.iter().enumerate();
                all.filter_map(|(i, beat)| Some((i, *beat, *patterns.get(i)?)))
                    .flat_map(|(i, beat, pattern)| {
                        let length = beat_length(beats, i, bar);
                        let once = notes(pattern, &sound, 0);
                        if once.is_empty() || is_on(beat, "muted") {
                            return Vec::new();
                        }
                        either(beat, ["bbtco", "patternclip"])
                            .filter(|c| self.left_out.is_heard(c))
                            .map(|c| {
                                let clip = pos(c, "len").unwrap_or(BAR) * TICK;
                                let offset = pos(c, "off").unwrap_or(0) * TICK;
                                let times = (clip / length.max(1)).max(0) as usize + 2;
                                self.room = self.room.saturating_sub(times * once.len());
                                let clip = if self.room == 0 { 0 } else { clip };
                                Part {
                                    start: pos(c, "pos").unwrap_or(0) * TICK,
                                    length: clip,
                                    notes: repeat(&once, length, clip, offset),
                                    beat: (offset == 0).then_some(i),
                                }
                            })
                            .collect()
                    })
                    .collect()
            }
        };
        track.clips = self.clips(parts);
        track.devices.push(device);
        self.p.tracks.push(track);
    }

    /// Makes clips. Overlapping parts become one; repetitions of the same beat are linked,
    /// so that a change in one changes all, as in LMMS.
    fn clips(&mut self, mut parts: Vec<Part>) -> Vec<Clip> {
        parts.retain(|p| p.length > 0 && p.start >= 0);
        parts.sort_by_key(|p| p.start);
        let mut merged: Vec<Part> = Vec::new();
        for part in parts {
            match merged.last_mut() {
                Some(last) if part.start < last.start + last.length => {
                    let shift = part.start - last.start;
                    last.notes.extend(part.notes.into_iter().map(|mut n| {
                        n.start.0 += shift;
                        n
                    }));
                    last.length = last.length.max(shift + part.length);
                    last.beat = None;
                }
                _ => merged.push(part),
            }
        }
        // The longest repetition holds the notes of all.
        let mut longest: HashMap<usize, (i64, usize, Vec<Note>)> = HashMap::new();
        for part in &merged {
            if let Some(beat) = part.beat {
                let e = longest.entry(beat).or_insert((0, 0, Vec::new()));
                e.1 += 1;
                if part.length > e.0 {
                    e.0 = part.length;
                    e.2.clone_from(&part.notes);
                }
            }
        }
        let mut links: HashMap<usize, LinkId> = HashMap::new();
        merged
            .into_iter()
            .map(|part| {
                let shared = part
                    .beat
                    .and_then(|b| Some((b, longest.get(&b).filter(|l| l.1 > 1)?)));
                let (notes, link) = match shared {
                    Some((beat, (_, _, notes))) => {
                        self.room = self.room.saturating_sub(notes.len());
                        let link = *links
                            .entry(beat)
                            .or_insert_with(|| LinkId(self.p.alloc_id()));
                        let notes = if self.room == 0 { &Vec::new() } else { notes };
                        (notes.clone(), Some(link))
                    }
                    None => (part.notes, None),
                };
                Clip::Midi(MidiClip {
                    id: ClipId(self.p.alloc_id()),
                    start: Tick(part.start),
                    length: Tick(part.length),
                    notes,
                    cc: Vec::new(),
                    link,
                    accompany: None,
                })
            })
            .collect()
    }

    /// The device that comes nearest to the LMMS instrument of a track.
    fn instrument(&mut self, settings: &Node, track: &str) -> (DeviceSlot, Sound) {
        let instrument = settings.child("instrument");
        let name = instrument.and_then(|i| i.attr("name")).unwrap_or("");
        let empty = Node::default();
        let own = instrument
            .and_then(|i| i.child(name).or_else(|| i.children.first()))
            .unwrap_or(&empty);
        let master = if value(settings, "usemasterpitch").unwrap_or(1.0) != 0.0 {
            self.master_pitch
        } else {
            0
        };
        // The base note plays 440 Hz, whatever number the file version gives it.
        let base = pos(settings, "basenote").unwrap_or(57);
        let shift = 69 - base + master;
        let cents = value(settings, "pitch").unwrap_or(0.0);
        let cents = cents.clamp(-12_000.0, 12_000.0);
        let gain = value(own, "amp").filter(|_| name == "audiofileprocessor");
        let gain = gain.unwrap_or(100.0) / 100.0;
        let plain = |keys| Sound {
            keys,
            step: HIT,
            gain,
        };
        match name {
            "audiofileprocessor" => {
                let src = own.attr("src").unwrap_or("");
                if let Some((asset, seconds)) = self.sample(src, own) {
                    let mut slot = self.device(musiton_devices::SAMPLER);
                    if let DeviceKind::Builtin { samples, .. } = &mut slot.kind {
                        samples.push(SampleZone {
                            key: 69,
                            asset,
                            root_key: None,
                            lo_key: None,
                            hi_key: None,
                            lo_vel: None,
                            hi_vel: None,
                            tune: 0.0,
                        });
                    }
                    let mut set = |id: u64, v: f64| slot.set_param(id, Some(v as f32));
                    set(sampler::id::ROOT, 69.0);
                    if cents != 0.0 {
                        set(sampler::id::TUNE, (cents / 100.0).clamp(-24.0, 24.0));
                    }
                    let (start, end) = cut(own);
                    if is_on(own, "looped") {
                        let from = value(own, "lframe").unwrap_or(start);
                        let from = (from - start) / (end - start);
                        set(sampler::id::LOOP, 1.0);
                        set(sampler::id::LOOP_START, from.clamp(0.0, 0.99));
                    }
                    let [a, d, s, r] = envelope(settings);
                    set(sampler::id::ATTACK, a.clamp(0.001, 5.0));
                    set(sampler::id::DECAY, d.clamp(0.001, 5.0));
                    set(sampler::id::SUSTAIN, s);
                    set(sampler::id::RELEASE, r.clamp(0.01, 10.0));
                    let step = (seconds * self.p.tempo.bpm_at(0.0) / 60.0 * PPQ as f64) as i64;
                    let sound = Sound {
                        keys: Keys::Shift(shift),
                        step: step.clamp(HIT / 4, 64 * PPQ),
                        gain,
                    };
                    return (slot, sound);
                }
                if let Some(key) = drum_key(src) {
                    let used = "drum synth instead of missing samples";
                    self.left_out.replaced(used, track);
                    return (self.device("drums"), plain(Keys::Drum(key)));
                }
                self.left_out.missing(src, track);
                // A synth can stand in for a tone, but not for a loop or a noise: silence.
                if !is_tone(src) {
                    let mut slot = self.device(musiton_devices::SAMPLER);
                    slot.set_param(sampler::id::ROOT, Some(69.0));
                    return (slot, plain(Keys::Shift(shift)));
                }
            }
            "kicker" => return (self.device("drums"), plain(Keys::Drum(36))),
            "sf2player" => {
                let src = own.attr("src").unwrap_or("");
                if let Some(file) = self.find(src) {
                    let number = |key| value(own, key).unwrap_or(0.0).clamp(0.0, 128.0) as u16;
                    let preset = crate::assets::sf2_path(&file, number("bank"), number("patch"));
                    let mut slot = self.device(musiton_devices::SFZ);
                    if let DeviceKind::Builtin { sfz, .. } = &mut slot.kind {
                        *sfz = Some(preset);
                    }
                    return (slot, plain(Keys::Shift(shift)));
                }
                self.left_out.missing(src, track);
            }
            "tripleoscillator" => {
                let slot = self.triple_oscillator(own, settings);
                return (
                    slot,
                    plain(Keys::Shift(shift + pos(own, "coarse0").unwrap_or(0))),
                );
            }
            _ => {}
        }
        let (type_id, shown) = match name {
            "lb302" => ("acid", "LB302"),
            "organic" => ("organ", "Organic"),
            "vibedstrings" => ("pluck", "Vibed"),
            "malletsstk" => ("mallets", "Mallets"),
            "audiofileprocessor" | "sf2player" => (musiton_devices::POLYSYNTH, ""),
            other => (musiton_devices::POLYSYNTH, other),
        };
        if !shown.is_empty() {
            self.left_out.replaced(shown, track);
            // A synth that made a drum: its track is mostly named after it.
            if let Some(key) = drum_named(track) {
                return (self.device("drums"), plain(Keys::Drum(key)));
            }
        }
        let mut slot = self.device(type_id);
        if type_id == musiton_devices::POLYSYNTH {
            synth_envelope(&mut slot, settings);
        }
        (
            slot,
            plain(Keys::Shift(shift + (cents / 100.0).round() as i64)),
        )
    }

    fn device(&mut self, type_id: &str) -> DeviceSlot {
        DeviceSlot::builtin(DeviceId(self.p.alloc_id()), type_id)
    }

    /// Three oscillators, as far as the polysynth can follow.
    fn triple_oscillator(&mut self, own: &Node, settings: &Node) -> DeviceSlot {
        use polysynth::id;
        let mut slot = self.device(musiton_devices::POLYSYNTH);
        let of = |key: &str, i: usize| value(own, &format!("{key}{i}"));
        let level = |i| (of("vol", i).unwrap_or(33.0) / 100.0).clamp(0.0, 1.0);
        // LMMS: sine, triangle, saw, square, moog saw, exponential, noise, own wave.
        let wave = |i| match of("wavetype", i).unwrap_or(0.0) as i64 {
            0 | 5 => 3.0,
            1 => 2.0,
            3 => 1.0,
            _ => 0.0,
        };
        let semi = |i| {
            let up = of("coarse", i).unwrap_or(0.0) - of("coarse", 0).unwrap_or(0.0);
            up.clamp(-24.0, 24.0)
        };
        let fine = |i| {
            let both = of("finel", i).unwrap_or(0.0) + of("finer", i).unwrap_or(0.0);
            both / 2.0
        };
        let settings_of_osc = [
            (id::OSC1_WAVE, wave(0)),
            (id::OSC1_LEVEL, level(0)),
            (id::OSC2_WAVE, wave(1)),
            (id::OSC2_LEVEL, level(1)),
            (id::OSC2_SEMI, semi(1)),
            (id::OSC2_DETUNE, (fine(1) - fine(0)).clamp(-50.0, 50.0)),
            (id::OSC3_LEVEL, level(2)),
            (id::OSC3_SEMI, semi(2).round()),
        ];
        for (id, v) in settings_of_osc {
            slot.set_param(id, Some(v as f32));
        }
        synth_envelope(&mut slot, settings);
        slot
    }

    /// Adds a track with samples placed in the song.
    fn sample_track(&mut self, t: &Node) {
        let empty = Node::default();
        let settings = t.child("sampletrack").unwrap_or(&empty);
        let mut track = self.track(t, settings, TrackKind::Audio);
        for c in either(t, ["sampletco", "sampleclip"]) {
            let (Some(at @ 0..), Some(length)) = (pos(c, "pos"), pos(c, "len")) else {
                continue;
            };
            let src = c.attr("src").unwrap_or("");
            if length <= 0 || src.is_empty() || !self.left_out.is_heard(c) {
                continue;
            }
            let Some((asset, seconds)) = self.sample(src, &empty) else {
                self.left_out.missing(src, &track.name);
                continue;
            };
            let start = at * TICK;
            let from = self.p.tempo.tick_to_seconds(start as f64);
            // A negative offset hides the beginning of the sample.
            let hidden = (-pos(c, "off").unwrap_or(0)).max(0) * TICK;
            let skipped = self.p.tempo.tick_to_seconds((start + hidden) as f64) - from;
            let end = self.p.tempo.seconds_to_tick(from + seconds - skipped) as i64;
            let length = (length * TICK).min(end - start);
            if length <= 0 {
                continue;
            }
            track.clips.push(Clip::Audio(AudioClip {
                id: ClipId(self.p.alloc_id()),
                asset,
                start: Tick(start),
                length: Tick(length),
                source_offset: SamplePos((skipped * f64::from(self.rate)) as u64),
                gain_db: 0.0,
                fade_in: Tick(0),
                fade_out: Tick(0),
                decay: Tick(0),
                sustain_db: 0.0,
                muted: false,
                warp: None,
                link: None,
            }));
        }
        self.p.tracks.push(track);
    }

    /// Stores the sample `src`, cut and reversed as `settings` say.
    fn sample(&mut self, src: &str, settings: &Node) -> Option<(AssetId, f64)> {
        let (start, end) = cut(settings);
        let reversed = is_on(settings, "reversed");
        let key = format!("{src}|{start}|{end}|{reversed}");
        if let Some(known) = self.assets.get(&key) {
            return *known;
        }
        let stored = self.find(src).and_then(|file| {
            let mut audio = musiton_io::file::decode_file(&file).ok()?;
            let frames = audio.frames() as f64;
            let range = (frames * start) as usize..(frames * end) as usize;
            for c in &mut audio.channels {
                *c = c.get(range.clone())?.to_vec();
                if reversed {
                    c.reverse();
                }
            }
            let stem = file.file_stem()?.to_string_lossy();
            let done =
                musiton_io::file::store_audio(audio, &stem, self.song_dir, self.rate).ok()?;
            let id = AssetId(self.p.alloc_id());
            self.p.assets.push(Asset {
                id,
                file: done.rel_path,
            });
            let seconds = done.audio.frames() as f64 / f64::from(done.audio.sample_rate);
            Some((id, seconds))
        });
        self.assets.insert(key, stored);
        stored
    }

    /// Looks for a file that LMMS names in its own way ("factorysample:drums/kick01.ogg").
    fn find(&self, src: &str) -> Option<PathBuf> {
        // Two letters or more before the colon: a prefix, not a Windows drive.
        let name = match src.split_once(':') {
            Some((prefix, rest)) if prefix.len() > 1 => rest,
            _ => src,
        };
        let name = name.replace('\\', "/");
        let short = name.rsplit('/').next().filter(|n| !n.is_empty())?;
        let full = Path::new(&name);
        if full.is_absolute() && full.is_file() {
            return Some(full.to_path_buf());
        }
        [name.as_str(), short].iter().find_map(|n| {
            let there = self.folders.iter().map(|f| f.join(n));
            there.into_iter().find(|p| p.is_file())
        })
    }
}

/// The part of a sample that plays (0..1).
fn cut(settings: &Node) -> (f64, f64) {
    let start = value(settings, "sframe").unwrap_or(0.0).clamp(0.0, 1.0);
    let end = value(settings, "eframe").unwrap_or(1.0).clamp(0.0, 1.0);
    if end > start {
        (start, end)
    } else {
        (0.0, 1.0)
    }
}

/// Attack, decay, release (seconds) and sustain of a track's volume envelope.
fn envelope(settings: &Node) -> [f64; 4] {
    let e = settings.child("eldata").and_then(|e| e.child("elvol"));
    let Some((e, amount)) = e.and_then(|e| Some((e, value(e, "amt")?))) else {
        return [0.001, 0.001, 1.0, 0.01];
    };
    if amount <= 0.0 {
        return [0.001, 0.001, 1.0, 0.01];
    }
    // The knobs are squared and reach five seconds.
    let unit = if is_on(e, "x100") { 0.05 } else { 5.0 };
    let time = |key| value(e, key).unwrap_or(0.0).powi(2) * unit;
    let sustain = 1.0 - amount + amount * value(e, "sustain").unwrap_or(0.5);
    let decay = time("hold") + time("dec");
    [time("att"), decay, sustain.clamp(0.0, 1.0), time("rel")]
}

/// Volume envelope and filter of a track, for the polysynth.
fn synth_envelope(slot: &mut DeviceSlot, settings: &Node) {
    use polysynth::id;
    let [a, d, s, r] = envelope(settings);
    let mut set = |id: u64, v: f64| slot.set_param(id, Some(v as f32));
    set(id::AMP_A, a.clamp(0.002, 5.0));
    set(id::AMP_D, d.clamp(0.001, 5.0));
    set(id::AMP_S, s);
    set(id::AMP_R, r.clamp(0.02, 10.0));
    let filter = settings.child("eldata").filter(|e| is_on(e, "fwet"));
    if let Some(e) = filter {
        let mode = value(e, "ftype").unwrap_or(0.0);
        set(id::FILTER_MODE, if mode <= 2.0 { mode } else { 0.0 });
        let cutoff = value(e, "fcut").unwrap_or(14_000.0);
        set(id::CUTOFF, cutoff.clamp(20.0, 20_000.0));
        set(id::FILTER_ENV, 0.0);
    }
}

/// The drum a sample is named after, as a key of the drum synth.
fn drum_key(src: &str) -> Option<u8> {
    let name = src.replace('\\', "/").to_lowercase();
    let file = name.rsplit('/').next().unwrap_or("");
    let has = |words: &[&str]| words.iter().any(|w| file.contains(w));
    let word = |w: &str| file.split(|c: char| !c.is_alphabetic()).any(|x| x == w);
    Some(if has(&["hat"]) || word("hh") {
        let open = has(&["open", "hat_o", "hato"]);
        if open {
            46
        } else {
            42
        }
    } else if has(&["shaker", "tambourine"]) {
        42
    } else if has(&["kick", "_kik", "bassdrum", "bass_drum"]) || word("bd") {
        36
    } else if has(&["snare", "_snr"]) || word("sd") {
        38
    } else if has(&["clap"]) {
        39
    } else if word("rim") || has(&["rimshot", "stick"]) {
        37
    } else if has(&["crash", "cymbal"]) || word("cym") || word("ride") {
        49
    } else if has(&["cowbell"]) {
        56
    } else if has(&["tom_h", "tom_hi"]) {
        48
    } else if has(&["tom_l", "floor"]) {
        41
    } else if word("tom") || has(&["tom0"]) {
        45
    } else {
        return None;
    })
}

/// The drum a synth track is named after. Only whole words count, and nothing that also
/// names a tone: "Prime Lead" is no rim, and its melody must stay.
fn drum_named(track: &str) -> Option<u8> {
    let name = track.to_lowercase();
    if is_tone(&name) {
        return None;
    }
    let mut words = name.split(|c: char| !c.is_alphabetic());
    words.find_map(|w| match w {
        "kick" | "kicks" | "bd" => Some(36),
        "snare" | "snares" | "sd" => Some(38),
        "clap" | "claps" => Some(39),
        "rim" | "rimshot" => Some(37),
        "hat" | "hats" | "hihat" | "hihats" | "hh" if name.contains("open") => Some(46),
        "hat" | "hats" | "hihat" | "hihats" | "hh" | "shaker" => Some(42),
        "tom" | "toms" => Some(45),
        "crash" | "cymbal" | "cymbals" | "ride" => Some(49),
        _ => None,
    })
}

/// Whether a sample is an instrument tone, going by the folders of LMMS and its name.
fn is_tone(src: &str) -> bool {
    let name = src.to_lowercase();
    let tones = [
        "instruments",
        "strings",
        "pad",
        "bass",
        "piano",
        "organ",
        "lead",
        "guitar",
        "synth",
    ];
    !name.contains("drumsynth/") && tones.iter().any(|t| name.contains(t))
}

/// The notes of a pattern in ticks of Musiton, moved by `offset`.
fn notes(pattern: &Node, sound: &Sound, offset: i64) -> Vec<Note> {
    pattern
        .all("note")
        .filter_map(|n| {
            let start = pos(n, "pos")? * TICK + offset;
            let length = pos(n, "len")? * TICK;
            let volume = value(n, "vol").unwrap_or(100.0);
            if start < 0 || volume <= 0.0 {
                return None;
            }
            // Notes of the beat editor: a negative length, later a type.
            let step = length <= 0 || n.attr("type") == Some("1");
            Some(Note {
                pitch: match sound.keys {
                    Keys::Drum(key) => key,
                    Keys::Shift(by) => (pos(n, "key")? + by).clamp(0, 127) as u8,
                },
                velocity: volume.round().clamp(1.0, 127.0) as u8,
                start: Tick(start),
                length: Tick(if step { sound.step } else { length }),
                channel: 0,
                lyric: Default::default(),
                bend: Default::default(),
                skip: 0,
                shade: Default::default(),
            })
        })
        .collect()
}

/// Length of a pattern that does not say it: whole bars around its steps or notes.
fn natural_length(pattern: &Node, bar: i64) -> i64 {
    let steps = if pattern.attr("type") == Some("1") {
        0
    } else {
        pos(pattern, "steps").unwrap_or(16) * bar / 16
    };
    let end = pattern
        .all("note")
        .filter_map(|n| Some((pos(n, "pos")? + pos(n, "len")?.max(1)) * TICK))
        .fold(steps.max(1), i64::max);
    (end + bar - 1) / bar * bar
}

/// Length of beat number `i`.
fn beat_length(beats: &[&Node], i: usize, bar: i64) -> i64 {
    beats
        .iter()
        .flat_map(|b| either(b, ["bbtrack", "patterntrack"]))
        .filter_map(|b| b.child("trackcontainer"))
        .flat_map(|c| c.all("track"))
        .filter_map(|t| either(t, ["pattern", "midiclip"]).nth(i))
        .map(|pattern| natural_length(pattern, bar))
        .max()
        .unwrap_or(bar)
}

/// Repeats the notes of a beat of `length` over a clip, the first time from `offset` on.
fn repeat(once: &[Note], length: i64, clip: i64, offset: i64) -> Vec<Note> {
    let length = length.max(1);
    let first = offset.rem_euclid(length) - length;
    (0..)
        .map(|i| first + i * length)
        .take_while(|at| *at < clip)
        .flat_map(|at| {
            once.iter().filter_map(move |n| {
                let start = at + n.start.0;
                (start >= 0 && start < clip).then_some(Note {
                    start: Tick(start),
                    ..*n
                })
            })
        })
        .collect()
}

/// What could not be taken over.
#[derive(Default)]
struct LeftOut {
    /// LMMS instrument → tracks that now sound different.
    replaced: BTreeMap<String, Vec<String>>,
    /// Missing file → tracks.
    missing: BTreeMap<String, Vec<String>>,
    /// Instruments of the beat editor that the song never plays.
    unused: Vec<String>,
    muted: usize,
    effects: usize,
    automation: usize,
}

impl LeftOut {
    fn replaced(&mut self, instrument: &str, track: &str) {
        let tracks = self.replaced.entry(instrument.to_owned()).or_default();
        tracks.push(track.to_owned());
    }

    fn missing(&mut self, file: &str, track: &str) {
        let file = if file.is_empty() { "(no file)" } else { file };
        let tracks = self.missing.entry(file.to_owned()).or_default();
        tracks.push(track.to_owned());
    }

    /// Whether a clip plays; muted ones are counted.
    fn is_heard(&mut self, clip: &Node) -> bool {
        let muted = is_on(clip, "muted");
        self.muted += usize::from(muted);
        !muted
    }

    /// Counts the effects and the automation of the song.
    fn count(&mut self, song: &Node, head: &Node) {
        fn effects(node: &Node) -> usize {
            let here = node.all("effect").count();
            here + node.children.iter().map(effects).sum::<usize>()
        }
        self.effects = effects(song);
        let tempo = head.child("bpm").and_then(|b| b.attr("id"));
        self.automation = automation(song)
            .filter(|c| c.all("object").any(|o| o.attr("id") != tempo))
            .count();
    }

    /// The report and the notes that were in the song.
    fn text(&self, path: &Path, song: &Node) -> String {
        let file = path.file_name().unwrap_or_default().to_string_lossy();
        let mut out = format!("Imported from LMMS ({file}).\n");
        let list = |tracks: &[String]| {
            let mut names = tracks.to_vec();
            names.dedup();
            names.join(", ")
        };
        for (instrument, tracks) in &self.replaced {
            let _ = writeln!(out, "- Other sound ({instrument}): {}", list(tracks));
        }
        for (file, tracks) in &self.missing {
            let _ = writeln!(out, "- Missing file {file}: {}", list(tracks));
        }
        if !self.unused.is_empty() {
            let _ = writeln!(out, "- Left out, never played: {}", list(&self.unused));
        }
        for (count, what) in [
            (self.effects, "effects"),
            (self.automation, "automation clips"),
            (self.muted, "muted clips"),
        ] {
            if count > 0 {
                let _ = writeln!(out, "- Left out: {count} {what}");
            }
        }
        let own = song.child("projectnotes").map(|n| plain_text(&n.text));
        if let Some(own) = own.filter(|t| !t.is_empty()) {
            let _ = write!(out, "\n{own}\n");
        }
        out
    }
}

/// The text of the HTML that LMMS keeps notes in.
fn plain_text(html: &str) -> String {
    let body = html.split_once("<body").map_or(html, |(_, b)| b);
    let body = if body.len() < html.len() {
        body.split_once('>').map_or("", |(_, b)| b)
    } else {
        body
    };
    let mut out = String::new();
    let mut rest = body;
    while let Some((text, tag)) = rest.split_once('<') {
        out.push_str(&text.replace(['\n', '\r'], ""));
        let Some((name, after)) = tag.split_once('>') else {
            rest = "";
            break;
        };
        if name.starts_with("/p") || name.starts_with("br") {
            out.push('\n');
        }
        rest = after;
    }
    out.push_str(rest);
    let out = out
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&");
    out.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SONG: &str = r#"<?xml version="1.0"?>
<!DOCTYPE lmms-project>
<lmms-project version="1.0" creatorversion="1.2.0" type="song">
 <head timesig_numerator="4" timesig_denominator="4" mastervol="50" masterpitch="0">
  <bpm id="7" value="120" scale_type="linear"/>
 </head>
 <song>
  <trackcontainer type="song">
   <track type="1" name="Beat A" muted="0"><bbtrack><trackcontainer type="bbtrackcontainer">
     <track type="0" name="Kick" muted="0">
      <instrumenttrack vol="100" pan="0" basenote="57" fxch="1"><instrument name="audiofileprocessor">
       <audiofileprocessor src="factorysample:drums/kick01.ogg" sframe="0" eframe="1"/></instrument></instrumenttrack>
      <pattern type="0" steps="16" pos="0" len="192"><note pos="0" len="-192" key="57" vol="100"/><note pos="96" len="-192" key="57" vol="80"/></pattern>
      <pattern type="0" steps="16" pos="192" len="192"/>
     </track>
     <track type="0" name="Blip" muted="0">
      <instrumenttrack vol="100" pan="-50" basenote="57" fxch="0"><instrument name="audiofileprocessor">
       <audiofileprocessor src="usersample:blip.wav" sframe="0.5" eframe="1" reversed="1" amp="50"/></instrument></instrumenttrack>
      <pattern type="0" steps="32" pos="0" len="384"><note pos="48" len="-192" key="69" vol="100"/></pattern>
      <pattern type="0" steps="16" pos="192" len="192"><note pos="0" len="-192" key="57" vol="100"/></pattern>
     </track></trackcontainer></bbtrack>
     <bbtco pos="0" len="768" muted="0"/><bbtco pos="1536" len="192" muted="0"/><bbtco pos="1920" len="192" muted="1"/>
   </track>
   <track type="1" name="Beat B" muted="0"><bbtrack/><bbtco pos="960" len="192"/></track>
   <track type="0" name="Lead" muted="0">
    <instrumenttrack basenote="69" pan="0" mixch="2"><vol id="9" value="200"/>
     <instrument name="tripleoscillator"><tripleoscillator wavetype0="3" vol0="60" coarse0="-12" wavetype1="2" vol1="0" vol2="0"/></instrument>
     <eldata fwet="1" ftype="1" fcut="800"><elvol amt="1" att="0.5" dec="0" hold="0" sustain="0.25" rel="0.1"/></eldata>
     <fxchain><effect name="x"/></fxchain>
    </instrumenttrack>
    <midiclip pos="192" len="192" off="0"><note pos="0" len="48" key="69" vol="200"/><note pos="24" len="24" key="81" vol="0"/></midiclip>
   </track>
   <track type="0" name="Hard Snare" muted="1"><instrumenttrack basenote="57" fxch="3"><instrument name="zynaddsubfx"/></instrumenttrack></track>
   <track type="2" name="Loop" muted="0"><sampletrack vol="100" pan="0"/>
    <sampletco pos="192" len="1920" src="blip.wav"/><sampletco pos="0" len="48" src="gone.wav"/></track>
   <track type="5"><automationpattern pos="0" len="192"><time pos="0" value="1"/><object id="9"/></automationpattern></track>
  </trackcontainer>
  <track type="6"><automationpattern pos="384" prog="0"><time pos="0" value="60"/><object id="7"/></automationpattern></track>
  <fxmixer><fxchannel num="0" volume="1"/><fxchannel num="1" volume="0.5"><send channel="2" amount="1"/><send channel="3" amount="0.5"/></fxchannel>
   <fxchannel num="2" volume="0.5"><send channel="0" amount="1"/></fxchannel>
   <fxchannel num="3" volume="0.5"/></fxmixer>
  <projectnotes><![CDATA[<html><head><style>p{}</style></head><body style="x"><p>Hello &amp; bye</p><p>Two</p></body></html>]]></projectnotes>
  <timeline lp0pos="0" lp1pos="384" lpstate="1"/>
 </song>
</lmms-project>"#;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("musiton-lmms-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // One second: first half silent, then a ramp.
        let blip = (0..48_000).map(|i| if i < 24_000 { 0.0 } else { i as f32 / 48_000.0 });
        let blip = musiton_core::audio::AudioData {
            channels: vec![blip.collect()],
            sample_rate: 48_000,
        };
        musiton_io::file::write_wav(&blip, &dir.join("blip.wav")).unwrap();
        dir
    }

    fn song(name: &str, data: &[u8]) -> Result<Project, String> {
        let dir = folder(name);
        let file = dir.join("Test.mmpz");
        std::fs::write(&file, data).unwrap();
        let song = import_with(&file, &dir.join("Test"), 48_000, vec![dir.clone()]);
        let _ = std::fs::remove_dir_all(&dir);
        song
    }

    fn midi(p: &Project, track: &str) -> Vec<MidiClip> {
        let t = p.tracks.iter().find(|t| t.name == track).unwrap();
        let clips = t.clips.iter().filter_map(|c| match c {
            Clip::Midi(m) => Some(m.clone()),
            Clip::Audio(_) => None,
        });
        clips.collect()
    }

    fn device<'a>(p: &'a Project, track: &str) -> &'a DeviceSlot {
        let t = p.tracks.iter().find(|t| t.name == track).unwrap();
        &t.devices[0]
    }

    #[test]
    fn a_song_arrives_with_beats_notes_samples_and_mix() {
        let p = song("all", SONG.as_bytes()).unwrap();
        let names: Vec<&str> = p.tracks.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["Kick", "Blip", "Lead", "Hard Snare", "Loop"]);
        // Tempo 120, from bar 3 on 60; loop over two bars; master at half.
        assert_eq!(p.tempo.bpm_at(0.0), 120.0);
        assert_eq!(p.tempo.bpm_at((2 * 4 * PPQ) as f64), 60.0);
        assert_eq!(p.loop_range, Some((Tick(0), Tick(8 * PPQ))));
        assert!(p.loop_enabled);
        assert!((p.master.gain_db + 6.02).abs() < 0.01);

        // The beat lasts two bars (its longest instrument) and fills four bars, then one.
        // The missing kick sample plays in the drum synth.
        assert_eq!(device(&p, "Kick").type_id(), "drums");
        let kick = midi(&p, "Kick");
        let starts = |c: &MidiClip| c.notes.iter().map(|n| n.start.0 / PPQ).collect::<Vec<_>>();
        assert_eq!(kick.len(), 2);
        assert_eq!((kick[0].start.0, kick[0].length.0), (0, 16 * PPQ));
        assert_eq!(starts(&kick[0]), [0, 2, 8, 10]);
        assert_eq!((kick[1].start.0, kick[1].length.0), (32 * PPQ, 4 * PPQ));
        assert!(kick[0].notes.iter().all(|n| n.pitch == 36));
        assert_eq!(kick[0].notes[1].velocity, 80);
        // Both repetitions are linked and hold the same notes.
        assert!(kick[0].link.is_some());
        assert_eq!(kick[0].link, kick[1].link);
        assert_eq!(kick[0].notes, kick[1].notes);
        // Two mixer channels at half volume lie on its way.
        assert!((p.tracks[0].strip.gain_db + 12.04).abs() < 0.01);

        // The second half of the sample, reversed; an octave above its own pitch.
        let blip = midi(&p, "Blip");
        assert_eq!(blip.len(), 3);
        assert_eq!(blip[1].start.0, 20 * PPQ);
        assert_eq!(blip[1].link, None);
        assert_eq!((blip[0].notes[0].pitch, blip[1].notes[0].pitch), (81, 69));
        let slot = device(&p, "Blip");
        assert_eq!(slot.type_id(), musiton_devices::SAMPLER);
        assert_eq!(slot.param(sampler::id::ROOT), Some(69.0));
        assert_eq!(p.tracks[1].strip.pan, -0.5);
        assert!((p.tracks[1].strip.gain_db + 6.02).abs() < 0.01);
        assert_eq!(p.assets.len(), 2);
    }

    #[test]
    fn synths_samples_and_the_report() {
        let p = song("synth", SONG.as_bytes()).unwrap();
        use polysynth::id;
        let lead = midi(&p, "Lead");
        assert_eq!(lead[0].start.0, 4 * PPQ);
        // Oscillator 1 is an octave down; the silent note is gone; velocity stays in range.
        assert_eq!(lead[0].notes.len(), 1);
        assert_eq!(
            (lead[0].notes[0].pitch, lead[0].notes[0].velocity),
            (57, 127)
        );
        let slot = device(&p, "Lead");
        assert_eq!(slot.param(id::OSC1_WAVE), Some(1.0));
        assert_eq!(slot.param(id::OSC1_LEVEL), Some(0.6));
        assert_eq!(slot.param(id::AMP_A), Some(1.25));
        assert_eq!(slot.param(id::AMP_S), Some(0.25));
        assert_eq!(slot.param(id::CUTOFF), Some(800.0));
        assert_eq!(slot.param(id::FILTER_MODE), Some(1.0));
        // Twice the volume through a channel at half.
        assert!(p.tracks[2].strip.gain_db.abs() < 0.01);
        // A channel without a send goes to the master; a synth that made a snare.
        assert!((p.tracks[3].strip.gain_db + 6.02).abs() < 0.01);
        assert_eq!(device(&p, "Hard Snare").type_id(), "drums");
        assert!(p.tracks[3].strip.mute);

        // The sample track: one clip as long as the sample (1 s at 120 BPM = 2 beats).
        let [Clip::Audio(a)] = p.tracks[4].clips.as_slice() else {
            panic!("{:?}", p.tracks[4].clips);
        };
        assert_eq!((a.start.0, a.length.0), (4 * PPQ, 2 * PPQ));

        for line in [
            "Imported from LMMS (Test.mmpz).",
            "- Other sound (drum synth instead of missing samples): Kick",
            "- Other sound (zynaddsubfx): Hard Snare",
            "- Missing file gone.wav: Loop",
            "- Left out: 1 effects",
            "- Left out: 1 automation clips",
            "Hello & bye\nTwo",
        ] {
            assert!(p.notepad.contains(line), "{line} not in\n{}", p.notepad);
        }
    }

    #[test]
    fn changed_numbers_never_stop_the_import() {
        for seed in 1..=crate::xml::tests::rounds() {
            let text = crate::xml::tests::with_odd_numbers(SONG, seed);
            let run = || song(&format!("seed{seed}"), text.as_bytes());
            let p = std::panic::catch_unwind(run);
            let p = p.unwrap_or_else(|_| panic!("panic with seed {seed}"));
            if let Ok(p) = p {
                assert_eq!(musiton_project::damage(&p), [""; 0], "seed {seed}");
            }
        }
    }

    #[test]
    fn packed_files_open_and_damaged_ones_do_not() {
        let mut packed = (SONG.len() as u32).to_be_bytes().to_vec();
        let mut z = flate2::write::ZlibEncoder::new(&mut packed, flate2::Compression::fast());
        std::io::Write::write_all(&mut z, SONG.as_bytes()).unwrap();
        z.finish().unwrap();
        assert_eq!(song("packed", &packed).unwrap().tracks.len(), 5);
        for (name, data) in [
            ("empty", &b""[..]),
            ("short", b"ab"),
            ("cut", &packed[..packed.len() / 2]),
            ("other", b"<museScore/>"),
            ("nosong", b"<lmms-project/>"),
        ] {
            assert!(song(name, data).is_err(), "{name}");
        }
        // Strange numbers neither panic nor hang.
        let odd = SONG
            .replace("len=\"768\"", "len=\"1e99\"")
            .replace("pos=\"96\"", "pos=\"-1e99\"")
            .replace("bpm id=\"7\" value=\"120\"", "bpm id=\"7\" value=\"NaN\"")
            .replace("basenote=\"57\"", "basenote=\"-9e99\"")
            .replace("steps=\"32\"", "steps=\"0\"");
        assert!(song("odd", odd.as_bytes()).is_ok());
        let odd = SONG.replace(
            "basenote=\"57\" fxch=\"3\"",
            "basenote=\"57\" pitch=\"1e300\"",
        );
        assert!(song("pitch", odd.as_bytes()).is_ok());

        // Mixer channels that feed each other many times over.
        let sends = |to: usize| format!("<send channel=\"{to}\" amount=\"1\"/>").repeat(40);
        let channel = |n: usize, to| format!("<fxchannel num=\"{n}\">{}</fxchannel>", sends(to));
        let circle = format!("<fxmixer>{}{}", channel(1, 2), channel(2, 1));
        let circle = SONG.replace("<fxmixer>", &circle);
        assert!(song("circle", circle.as_bytes()).is_ok());

        // Beats that would fill the memory.
        let notes = "<note pos=\"0\" len=\"9\" key=\"57\"/>".repeat(1000);
        let many = SONG
            .replace(
                "<note pos=\"0\" len=\"-192\" key=\"57\" vol=\"100\"/>",
                &notes,
            )
            .replace("len=\"768\"", "len=\"1920000\"");
        assert_eq!(
            song("many", many.as_bytes()).err().as_deref(),
            Some("the song has too many notes")
        );

        // A beat that is nowhere in the song is named.
        let unused = SONG.replace("<bbtco pos=\"960\" len=\"192\"/>", "");
        let unused = unused.replace("<bbtco pos", "<gone pos");
        let p = song("unused", unused.as_bytes()).unwrap();
        assert_eq!(p.tracks.len(), 3);
        assert!(p.notepad.contains("- Left out, never played: Kick, Blip"));
    }

    #[test]
    fn samples_are_known_by_their_names() {
        for (name, key) in [
            ("drums/bassdrum03.ogg", Some(36)),
            ("factorysample:drums/hihat_opened02.ogg", Some(46)),
            ("drumsynth/cr8000/Hat_c.ds", Some(42)),
            ("drumsynth/cr8000/Hat_o.ds", Some(46)),
            ("C:\\kits\\808 SD.wav", Some(38)),
            ("drumsynth/tr606/TR606_Tom_L.ds", Some(41)),
            ("instruments/e_piano_accord01.ogg", None),
            ("effects/hit01.ogg", None),
            ("Bass", None),
            ("overriden.wav", None),
        ] {
            assert_eq!(drum_key(name), key, "{name}");
        }
        for (name, key) in [
            ("Hardstyle Kick", Some(36)),
            ("Open Hihat 2", Some(46)),
            ("Grime Bass", None),
            ("Prime Lead", None),
            ("Stride Piano", None),
            ("Cymatics", None),
            ("Kick Bass", None),
        ] {
            assert_eq!(drum_named(name), key, "{name}");
        }
        assert!(is_tone("factorysample:basses/bass01.ogg"));
        assert!(!is_tone("factorysample:beats/jungle01.ogg"));
        assert!(!is_tone("drumsynth/misc_bass/low_end_hum.ds"));
    }
}
