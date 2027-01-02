//! DAWproject (`.dawproject`): the open exchange format of Bitwig, Studio One, Cubase and
//! others (a ZIP with `project.xml`, `metadata.xml` and the audio files). Exported and
//! imported: tracks (instrument, audio, effect buses, folders), volume / pan / mute,
//! MIDI clips with notes, audio clips, tempo and time signature changes, markers.
//! Not carried over: devices and their settings (each DAW has its own), automation.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{Read, Write as _};
use std::path::{Path, PathBuf};

use crate::library::{self, MAX_UNPACKED};
use crate::xml::{parse, Node};
use musiton_core::ids::{AssetId, ClipId, DeviceId, MarkerId, TrackId};
use musiton_core::{MeterChange, SamplePos, TempoMap, TempoPoint, Tick, TimeSig, PPQ};
use musiton_project::{
    Asset, AudioClip, ChannelStrip, Clip, DeviceSlot, Marker, MidiClip, Note, OutputRoute, Project,
    Track, TrackKind, Warp,
};

/// File extension.
pub const EXTENSION: &str = "dawproject";

fn beats(t: Tick) -> f64 {
    t.0 as f64 / PPQ as f64
}

fn ticks(beats: f64) -> Tick {
    Tick((beats * PPQ as f64).round() as i64)
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Writes `project` as a DAWproject file at `out`. Audio files are read from
/// `project_dir` (the song folder).
pub fn export(
    project: &Project,
    project_dir: Option<&Path>,
    title: &str,
    out: &Path,
) -> Result<(), String> {
    let mut audio_info: HashMap<AssetId, (u32, u32, f64)> = HashMap::new();
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    for a in &project.assets {
        // Only files of the song: it gets passed on to somebody else.
        let inside = crate::assets::inside_song(&a.file);
        let Some(path) = project_dir.filter(|_| inside).map(|d| d.join(&a.file)) else {
            continue;
        };
        if let Ok(audio) = musiton_io::file::decode_file(&path) {
            let secs = audio.frames() as f64 / f64::from(audio.sample_rate.max(1));
            audio_info.insert(a.id, (audio.channels.len() as u32, audio.sample_rate, secs));
            files.push((a.file.replace('\\', "/"), path));
        }
    }
    let xml = project_xml(project, &audio_info);
    let file = std::fs::File::create(out).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default();
    let mut add = |name: &str, data: &[u8]| -> Result<(), String> {
        zip.start_file(name, opts).map_err(|e| e.to_string())?;
        zip.write_all(data).map_err(|e| e.to_string())
    };
    add("project.xml", xml.as_bytes())?;
    let meta = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<MetaData>\n  \
         <Title>{}</Title>\n</MetaData>\n",
        esc(title)
    );
    add("metadata.xml", meta.as_bytes())?;
    for (name, path) in files {
        let data = std::fs::read(&path).map_err(|e| e.to_string())?;
        add(&name, &data)?;
    }
    zip.finish().map_err(|e| e.to_string())?;
    Ok(())
}

/// Writes `project.xml`: element ids, and which XML ids the tracks and channels got.
struct Writer {
    x: String,
    n: u32,
    track_id_of: HashMap<TrackId, String>,
    channel_of: HashMap<TrackId, String>,
    master_id: String,
}

impl Writer {
    fn id(&mut self) -> String {
        self.n += 1;
        format!("id{}", self.n)
    }

    fn channel(
        &mut self,
        indent: &str,
        ch_id: &str,
        role: &str,
        dest: Option<&str>,
        s: &ChannelStrip,
    ) {
        let dest = dest.map_or(String::new(), |d| format!(" destination=\"{d}\""));
        let (mute, pan, vol) = (self.id(), self.id(), self.id());
        let x = &mut self.x;
        let _ = writeln!(
            x,
            "{indent}<Channel audioChannels=\"2\"{dest} role=\"{role}\" solo=\"{}\" id=\"{ch_id}\">",
            s.solo
        );
        let _ = writeln!(
            x,
            "{indent}  <Mute value=\"{}\" id=\"{mute}\" name=\"Mute\"/>",
            s.mute
        );
        let _ = writeln!(
            x,
            "{indent}  <Pan max=\"1.0\" min=\"0.0\" unit=\"normalized\" value=\"{}\" id=\"{pan}\" name=\"Pan\"/>",
            (s.pan.clamp(-1.0, 1.0) + 1.0) / 2.0
        );
        let _ = writeln!(
            x,
            "{indent}  <Volume max=\"2.0\" min=\"0.0\" unit=\"linear\" value=\"{}\" id=\"{vol}\" name=\"Volume\"/>",
            10f32.powf(s.gain_db / 20.0).clamp(0.0, 2.0)
        );
        let _ = writeln!(x, "{indent}</Channel>");
    }

    /// The tracks below `parent` (folders contain their tracks).
    fn tracks(&mut self, p: &Project, parent: Option<TrackId>, depth: usize) {
        let indent = "  ".repeat(depth + 2);
        for t in p.tracks.iter().filter(|t| t.parent == parent) {
            let content = match t.kind {
                TrackKind::Instrument => "notes",
                TrackKind::Folder => "tracks",
                TrackKind::Audio | TrackKind::Bus => "audio",
            };
            let c = t.color;
            let tid = self.track_id_of.get(&t.id).cloned().unwrap_or_default();
            let _ = writeln!(
                self.x,
                "{indent}<Track contentType=\"{content}\" loaded=\"true\" id=\"{tid}\" name=\"{}\" color=\"#{:02x}{:02x}{:02x}\">",
                esc(&t.name),
                c[0],
                c[1],
                c[2]
            );
            let dest = match t.output {
                OutputRoute::Bus(b) => self.channel_of.get(&b).cloned(),
                OutputRoute::Master => None,
            }
            .unwrap_or_else(|| self.master_id.clone());
            let role = if t.kind == TrackKind::Bus {
                "effect"
            } else {
                "regular"
            };
            let ch = self.channel_of.get(&t.id).cloned().unwrap_or_default();
            self.channel(&format!("{indent}  "), &ch, role, Some(&dest), &t.strip);
            if t.kind == TrackKind::Folder {
                self.tracks(p, Some(t.id), depth + 1);
            }
            let _ = writeln!(self.x, "{indent}</Track>");
        }
    }
}

/// The `project.xml` text. `audio` gives channels, sample rate and length (s) per asset.
fn project_xml(p: &Project, audio: &HashMap<AssetId, (u32, u32, f64)>) -> String {
    let mut w = Writer {
        x: String::new(),
        n: 0,
        track_id_of: HashMap::new(),
        channel_of: HashMap::new(),
        master_id: String::new(),
    };
    let _ = writeln!(
        w.x,
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>"
    );
    let _ = writeln!(w.x, "<Project version=\"1.0\">");
    let _ = writeln!(
        w.x,
        "  <Application name=\"Musiton\" version=\"{}\"/>",
        env!("CARGO_PKG_VERSION")
    );
    let (tempo_id, sig_id) = (w.id(), w.id());
    let first_bpm = p.tempo.bpm_at(0.0);
    let _ = writeln!(w.x, "  <Transport>");
    let _ = writeln!(
        w.x,
        "    <Tempo max=\"666.0\" min=\"20.0\" unit=\"bpm\" value=\"{first_bpm}\" id=\"{tempo_id}\" name=\"Tempo\"/>"
    );
    let _ = writeln!(
        w.x,
        "    <TimeSignature numerator=\"{}\" denominator=\"{}\" id=\"{sig_id}\"/>",
        p.time_sig.num, p.time_sig.den
    );
    let _ = writeln!(w.x, "  </Transport>");

    // Channel ids first: tracks name the bus they play into.
    w.master_id = w.id();
    for t in &p.tracks {
        let (tid, cid) = (w.id(), w.id());
        w.track_id_of.insert(t.id, tid);
        w.channel_of.insert(t.id, cid);
    }
    let _ = writeln!(w.x, "  <Structure>");
    w.tracks(p, None, 0);
    let master_track = w.id();
    let _ = writeln!(
        w.x,
        "    <Track contentType=\"audio notes\" loaded=\"true\" id=\"{master_track}\" name=\"Master\">"
    );
    let master_id = w.master_id.clone();
    w.channel("      ", &master_id, "master", None, &p.master);
    let _ = writeln!(w.x, "    </Track>");
    let _ = writeln!(w.x, "  </Structure>");
    let track_id_of = w.track_id_of.clone();
    let mut id = || w.id();
    let mut x = String::new();
    let _ = writeln!(x, "  <Arrangement id=\"{}\">", id());
    let _ = writeln!(x, "    <Lanes timeUnit=\"beats\" id=\"{}\">", id());
    for t in p.tracks.iter().filter(|t| !t.clips.is_empty()) {
        let Some(tid) = track_id_of.get(&t.id) else {
            continue;
        };
        let _ = writeln!(x, "      <Lanes track=\"{tid}\" id=\"{}\">", id());
        let _ = writeln!(x, "        <Clips id=\"{}\">", id());
        for c in &t.clips {
            match c {
                Clip::Midi(m) => {
                    let _ = writeln!(
                        x,
                        "          <Clip time=\"{}\" duration=\"{}\" playStart=\"0.0\">",
                        beats(m.start),
                        beats(m.length)
                    );
                    let _ = writeln!(x, "            <Notes id=\"{}\">", id());
                    for n in m.notes.iter().filter(|n| n.start < m.length) {
                        let vel = f64::from(n.velocity) / 127.0;
                        let _ = writeln!(
                            x,
                            "              <Note time=\"{}\" duration=\"{}\" channel=\"{}\" key=\"{}\" vel=\"{vel}\" rel=\"{vel}\"/>",
                            beats(n.start),
                            beats(n.length),
                            n.channel,
                            n.pitch
                        );
                    }
                    let _ = writeln!(x, "            </Notes>");
                    let _ = writeln!(x, "          </Clip>");
                }
                Clip::Audio(a) => {
                    let Some(&(channels, rate, secs)) = audio.get(&a.asset) else {
                        continue;
                    };
                    let Some(asset) = p.assets.iter().find(|x| x.id == a.asset) else {
                        continue;
                    };
                    // Musiton plays audio clips in real time (or at the warp tempo): the
                    // warp points map the clip's beats to seconds of the file.
                    let offset = a.source_offset.0 as f64 / f64::from(rate.max(1));
                    let end_tick = (a.start.0 + a.length.0) as f64;
                    let played = a.source_secs(&p.tempo, end_tick);
                    let _ = writeln!(
                        x,
                        "          <Clip time=\"{}\" duration=\"{}\" playStart=\"0.0\" fadeTimeUnit=\"beats\" fadeInTime=\"{}\" fadeOutTime=\"{}\">",
                        beats(a.start),
                        beats(a.length),
                        beats(a.fade_in),
                        beats(a.fade_out)
                    );
                    let _ = writeln!(
                        x,
                        "            <Warps contentTimeUnit=\"seconds\" timeUnit=\"beats\" id=\"{}\">",
                        id()
                    );
                    let _ = writeln!(
                        x,
                        "              <Audio algorithm=\"stretch\" channels=\"{channels}\" duration=\"{secs}\" sampleRate=\"{rate}\" id=\"{}\">",
                        id()
                    );
                    let _ = writeln!(
                        x,
                        "                <File path=\"{}\"/>",
                        esc(&asset.file.replace('\\', "/"))
                    );
                    let _ = writeln!(x, "              </Audio>");
                    let _ = writeln!(
                        x,
                        "              <Warp time=\"0.0\" contentTime=\"{offset}\"/>"
                    );
                    let markers = a.warp.iter().flat_map(|w| &w.markers);
                    for m in markers.filter(|m| m.tick.0 > 0 && m.tick < a.length) {
                        let _ = writeln!(
                            x,
                            "              <Warp time=\"{}\" contentTime=\"{}\"/>",
                            beats(m.tick),
                            offset + m.secs
                        );
                    }
                    let _ = writeln!(
                        x,
                        "              <Warp time=\"{}\" contentTime=\"{}\"/>",
                        beats(a.length),
                        offset + played
                    );
                    let _ = writeln!(x, "            </Warps>");
                    let _ = writeln!(x, "          </Clip>");
                }
            }
        }
        let _ = writeln!(x, "        </Clips>");
        let _ = writeln!(x, "      </Lanes>");
    }
    let _ = writeln!(x, "    </Lanes>");
    if !p.markers.is_empty() {
        let _ = writeln!(x, "    <Markers>");
        for m in &p.markers {
            let _ = writeln!(
                x,
                "      <Marker time=\"{}\" name=\"{}\"/>",
                beats(m.tick),
                esc(&m.name)
            );
        }
        let _ = writeln!(x, "    </Markers>");
    }
    if p.tempo.points().len() > 1 {
        let _ = writeln!(
            x,
            "    <TempoAutomation unit=\"bpm\" timeUnit=\"beats\" id=\"{}\">",
            id()
        );
        let _ = writeln!(x, "      <Target parameter=\"{tempo_id}\"/>");
        for pt in p.tempo.points() {
            let _ = writeln!(
                x,
                "      <RealPoint time=\"{}\" value=\"{}\" interpolation=\"{}\"/>",
                beats(pt.tick),
                pt.bpm,
                if pt.ramp { "linear" } else { "hold" }
            );
        }
        let _ = writeln!(x, "    </TempoAutomation>");
    }
    let meter = p.meter();
    if !meter.is_constant() {
        let _ = writeln!(
            x,
            "    <TimeSignatureAutomation timeUnit=\"beats\" id=\"{}\">",
            id()
        );
        let _ = writeln!(x, "      <Target parameter=\"{sig_id}\"/>");
        let _ = writeln!(
            x,
            "      <TimeSignaturePoint time=\"0.0\" numerator=\"{}\" denominator=\"{}\"/>",
            p.time_sig.num, p.time_sig.den
        );
        for c in meter.changes() {
            let _ = writeln!(
                x,
                "      <TimeSignaturePoint time=\"{}\" numerator=\"{}\" denominator=\"{}\"/>",
                beats(meter.bar_tick(c.bar - 1)),
                c.sig.num,
                c.sig.den
            );
        }
        let _ = writeln!(x, "    </TimeSignatureAutomation>");
    }
    let _ = writeln!(x, "  </Arrangement>");
    let _ = writeln!(x, "  <Scenes/>");
    let _ = writeln!(x, "</Project>");
    w.x + &x
}

// ---- Import ----------------------------------------------------------------------------

fn strip(channel: Option<&Node>) -> ChannelStrip {
    let mut s = ChannelStrip::default();
    let Some(ch) = channel else {
        return s;
    };
    if let Some(v) = ch.child("Volume").and_then(|v| v.num("value")) {
        s.gain_db = (20.0 * v.max(1e-6).log10()).max(-96.0) as f32;
    }
    if let Some(v) = ch.child("Pan").and_then(|v| v.num("value")) {
        s.pan = (v * 2.0 - 1.0).clamp(-1.0, 1.0) as f32;
    }
    s.mute = ch.child("Mute").and_then(|m| m.attr("value")) == Some("true");
    s.solo = ch.attr("solo") == Some("true");
    s
}

/// Largest `project.xml` that is read (256 MiB).
const MAX_XML: u64 = 256 << 20;

/// Reads the DAWproject file at `path` into a new song in `song_dir` (its audio files are
/// converted into `song_dir/audio/` at `rate`).
pub fn import(path: &Path, song_dir: &Path, rate: u32) -> Result<Project, String> {
    let file = musiton_core::files::open(path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let mut xml = String::new();
    zip.by_name("project.xml")
        .map_err(|_| "no project.xml in the file".to_owned())?
        .take(MAX_XML + 1)
        .read_to_string(&mut xml)
        .map_err(|e| e.to_string())?;
    if xml.len() as u64 > MAX_XML {
        return Err("its project.xml is too large".to_owned());
    }
    let root = parse(&xml, "Project")?;
    std::fs::create_dir_all(song_dir).map_err(|e| e.to_string())?;
    let unpack = song_dir.join(".dawproject-import");
    let mut p = Project {
        sample_rate: rate,
        loop_enabled: false,
        ..Project::default()
    };

    read_timeline(&root, &mut p);

    let by_xml_id = read_tracks(&root, &mut p);

    let done = read_clips(&root, &by_xml_id, &mut zip, &unpack, song_dir, rate, &mut p);
    // Also after an error: what was unpacked can be large.
    let _ = std::fs::remove_dir_all(&unpack);
    done?;
    musiton_project::repair(&mut p);
    Ok(p)
}

/// DAWproject import: transport, tempo and time signature changes, markers.
fn read_timeline(root: &Node, p: &mut Project) {
    // Transport, tempo and time signature changes.
    let transport = root.child("Transport");
    let bpm = transport
        .and_then(|t| t.child("Tempo"))
        .and_then(|t| t.num("value"))
        .unwrap_or(120.0);
    p.tempo = TempoMap::constant(bpm);
    if let Some(ts) = transport.and_then(|t| t.child("TimeSignature")) {
        p.time_sig = TimeSig::new(
            ts.num("numerator").unwrap_or(4.0) as u8,
            ts.num("denominator").unwrap_or(4.0) as u8,
        );
    }
    let arrangement = root.child("Arrangement");
    if let Some(points) = arrangement.and_then(|a| a.child("TempoAutomation")) {
        let pts: Vec<TempoPoint> = points
            .all("RealPoint")
            .filter_map(|pt| {
                let mut point = TempoPoint::step(ticks(pt.num("time")?), pt.num("value")?);
                point.ramp = pt.attr("interpolation") == Some("linear");
                Some(point)
            })
            .collect();
        if !pts.is_empty() {
            p.tempo = TempoMap::from_points(pts);
        }
    }
    if let Some(points) = arrangement.and_then(|a| a.child("TimeSignatureAutomation")) {
        // Points are in beats; changes go to bars, counted with the signatures before them.
        let mut changes: Vec<MeterChange> = Vec::new();
        for pt in points.all("TimeSignaturePoint") {
            let (Some(t), Some(num), Some(den)) =
                (pt.num("time"), pt.num("numerator"), pt.num("denominator"))
            else {
                continue;
            };
            let sig = TimeSig::new(num as u8, den as u8);
            let meter = musiton_core::Meter::new(p.time_sig, &changes);
            let bar = meter.bar_index(meter.bar_ceil(ticks(t))) + 1;
            if bar <= 1 {
                p.time_sig = sig;
            } else {
                changes.push(MeterChange { bar, sig });
            }
        }
        p.meter_changes = changes;
    }
    if let Some(markers) = arrangement.and_then(|a| a.child("Markers")) {
        for m in markers.all("Marker") {
            let id = MarkerId(p.alloc_id());
            p.markers.push(Marker {
                id,
                tick: ticks(m.num("time").unwrap_or(0.0)),
                name: m.attr("name").unwrap_or("Marker").to_owned(),
            });
        }
    }
}

/// DAWproject import: the tracks (folders hold their tracks) and the master channel; the
/// song's track for each DAWproject track id.
fn read_tracks(root: &Node, p: &mut Project) -> HashMap<String, TrackId> {
    // Tracks (folders hold their tracks), the master channel.
    let mut by_xml_id: HashMap<String, TrackId> = HashMap::new();
    let mut by_channel: HashMap<String, TrackId> = HashMap::new();
    let mut routes: Vec<(TrackId, String)> = Vec::new();
    fn tracks(
        p: &mut Project,
        node: &Node,
        parent: Option<TrackId>,
        by_xml_id: &mut HashMap<String, TrackId>,
        by_channel: &mut HashMap<String, TrackId>,
        routes: &mut Vec<(TrackId, String)>,
    ) {
        for t in node.all("Track") {
            let channel = t.child("Channel");
            if channel.and_then(|c| c.attr("role")) == Some("master") {
                p.master = strip(channel);
                continue;
            }
            let content = t.attr("contentType").unwrap_or("");
            let kind = if content == "tracks" {
                TrackKind::Folder
            } else if channel.and_then(|c| c.attr("role")) == Some("effect") {
                TrackKind::Bus
            } else if content.contains("notes") {
                TrackKind::Instrument
            } else {
                TrackKind::Audio
            };
            let id = TrackId(p.alloc_id());
            let color = t
                .attr("color")
                .and_then(|c| u32::from_str_radix(c.trim_start_matches('#'), 16).ok())
                .map_or([120, 120, 120], |c| {
                    [(c >> 16) as u8, (c >> 8) as u8, c as u8]
                });
            let devices = if kind == TrackKind::Instrument {
                vec![DeviceSlot::builtin(
                    DeviceId(p.alloc_id()),
                    musiton_devices::POLYSYNTH,
                )]
            } else {
                Vec::new()
            };
            p.tracks.push(Track {
                id,
                name: t.attr("name").unwrap_or("Track").to_owned(),
                color,
                kind,
                parent,
                devices,
                strip: strip(channel),
                ..Track::default()
            });
            if let Some(x) = t.attr("id") {
                by_xml_id.insert(x.to_owned(), id);
            }
            if let Some(c) = channel {
                if let Some(x) = c.attr("id") {
                    by_channel.insert(x.to_owned(), id);
                }
                if let Some(d) = c.attr("destination") {
                    routes.push((id, d.to_owned()));
                }
            }
            if kind == TrackKind::Folder {
                tracks(p, t, Some(id), by_xml_id, by_channel, routes);
            }
        }
    }
    if let Some(s) = root.child("Structure") {
        tracks(p, s, None, &mut by_xml_id, &mut by_channel, &mut routes);
    }
    for (track, dest) in routes {
        if let Some(&bus) = by_channel.get(&dest) {
            if let Some(t) = p.track_mut(track) {
                t.output = OutputRoute::Bus(bus);
            }
        }
    }
    by_xml_id
}

/// DAWproject import: the clips of every lane, with their audio unpacked next to the song.
fn read_clips(
    root: &Node,
    by_xml_id: &HashMap<String, TrackId>,
    zip: &mut zip::ZipArchive<std::fs::File>,
    unpack: &Path,
    song_dir: &Path,
    rate: u32,
    p: &mut Project,
) -> Result<(), String> {
    let arrangement = root.child("Arrangement");
    // Clips.
    let mut imported: HashMap<String, (AssetId, u32)> = HashMap::new();
    let mut unpacked = 0;
    let lanes: Vec<&Node> = arrangement
        .and_then(|a| a.child("Lanes"))
        .map(|l| l.all("Lanes").collect())
        .unwrap_or_default();
    for lane in lanes {
        let Some(track) = lane.attr("track").and_then(|t| by_xml_id.get(t)).copied() else {
            continue;
        };
        let Some(clips) = lane.child("Clips") else {
            continue;
        };
        for c in clips.all("Clip") {
            let start = ticks(c.num("time").unwrap_or(0.0));
            let length = ticks(c.num("duration").unwrap_or(0.0));
            let play_start = c.num("playStart").unwrap_or(0.0);
            if length.0 <= 0 {
                continue;
            }
            if let Some(notes) = c.find("Notes") {
                let id = ClipId(p.alloc_id());
                let notes: Vec<Note> = notes
                    .all("Note")
                    .filter_map(|n| {
                        let at = ticks(n.num("time")? - play_start);
                        (at.0 >= 0 && at < length).then(|| Note {
                            pitch: n.num("key").unwrap_or(60.0).clamp(0.0, 127.0) as u8,
                            velocity: (n.num("vel").unwrap_or(0.8) * 127.0)
                                .round()
                                .clamp(1.0, 127.0) as u8,
                            start: at,
                            length: ticks(n.num("duration").unwrap_or(0.25)).max(Tick(1)),
                            channel: n.num("channel").unwrap_or(0.0).clamp(0.0, 15.0) as u8,
                            lyric: Default::default(),
                            bend: Default::default(),
                            skip: 0,
                            shade: Default::default(),
                        })
                    })
                    .collect();
                if let Some(t) = p.track_mut(track) {
                    t.clips.push(Clip::Midi(MidiClip {
                        id,
                        start,
                        length,
                        notes,
                        cc: Vec::new(),
                        link: None,
                        accompany: None,
                    }));
                }
                continue;
            }
            let Some(file) = c
                .find("Audio")
                .and_then(|a| a.child("File"))
                .and_then(|f| f.attr("path"))
            else {
                continue;
            };
            let (asset, file_rate) = match imported.get(file) {
                Some(&a) => a,
                None => {
                    let mut entry = zip
                        .by_name(file)
                        .map_err(|_| format!("{file} is missing in the file"))?;
                    let name = Path::new(file)
                        .file_name()
                        .map_or("audio.wav".into(), |n| n.to_string_lossy().into_owned());
                    std::fs::create_dir_all(unpack).map_err(|e| e.to_string())?;
                    let tmp = unpack.join(&name);
                    // A new file, never one (or a link) that lies there already.
                    let _ = std::fs::remove_file(&tmp);
                    let mut out = std::fs::File::create_new(&tmp).map_err(|e| e.to_string())?;
                    let room = MAX_UNPACKED.saturating_sub(unpacked);
                    unpacked += library::unpack_entry(&mut entry, &mut out, room)
                        .map_err(|e| format!("{file}: {e}"))?;
                    drop(out);
                    let done = musiton_io::file::import_audio(&tmp, song_dir, rate)
                        .map_err(|e| format!("{file}: {e}"))?;
                    let id = AssetId(p.alloc_id());
                    p.assets.push(Asset {
                        id,
                        file: done.rel_path,
                    });
                    imported.insert(file.to_owned(), (id, done.audio.sample_rate));
                    (id, done.audio.sample_rate)
                }
            };
            // Seconds of the file at the clip start and per beat, from the warp points.
            let warps: Vec<(f64, f64)> = c
                .find("Warps")
                .map(|w| {
                    w.all("Warp")
                        .filter_map(|x| Some((x.num("time")?, x.num("contentTime")?)))
                        .collect()
                })
                .unwrap_or_default();
            // Song seconds at content beat `x` (the clip shows `play_start` at `start`).
            let song_secs = |x: f64| {
                p.tempo
                    .tick_to_seconds(start.0 as f64 + (x - play_start) * PPQ as f64)
            };
            let (offset_secs, warp) = match warps.as_slice() {
                [(t0, c0), between @ .., (t1, c1)] if t1 > t0 => {
                    let rate = (c1 - c0) / (t1 - t0);
                    // Compare with the song's own seconds over the same beats, so a plain
                    // clip across a tempo change is not taken for a warped one.
                    let song_rate = (song_secs(*t1) - song_secs(*t0)) / (t1 - t0);
                    // A point between that is not where the song's tempo would put it.
                    let moved = between
                        .iter()
                        .any(|(t, c)| (c - c0 - (song_secs(*t) - song_secs(*t0))).abs() > 0.002);
                    let warp = (rate > 0.0 && (moved || (rate / song_rate - 1.0).abs() > 0.005))
                        .then(|| {
                            let mut w = Warp::new(60.0 / rate);
                            let line = |t: f64| (t - t0) * rate;
                            if between
                                .iter()
                                .any(|(t, c)| (c - c0 - line(*t)).abs() > 0.002)
                            {
                                for (t, c) in between.iter().chain([&(*t1, *c1)]) {
                                    w.put(c - c0, ticks(t - t0));
                                }
                            }
                            w
                        });
                    // The clip may start behind the first point.
                    let skipped = ticks(play_start - t0);
                    let secs = warp
                        .as_ref()
                        .map_or((play_start - t0) * rate, |w| w.secs_at(skipped.0 as f64));
                    let warp = warp.map(|w| w.from_later_start(skipped.0, secs));
                    (c0 + secs, warp)
                }
                _ => (play_start, None),
            };
            let fade = |key: &str| {
                if c.attr("fadeTimeUnit") == Some("beats") {
                    ticks(c.num(key).unwrap_or(0.0))
                } else {
                    Tick(0)
                }
            };
            let id = ClipId(p.alloc_id());
            if let Some(t) = p.track_mut(track) {
                t.clips.push(Clip::Audio(AudioClip {
                    id,
                    asset,
                    start,
                    length,
                    source_offset: SamplePos((offset_secs.max(0.0) * f64::from(file_rate)) as u64),
                    gain_db: 0.0,
                    fade_in: fade("fadeInTime"),
                    fade_out: fade("fadeOutTime"),
                    decay: Tick(0),
                    sustain_db: 0.0,
                    muted: false,
                    warp,
                    link: None,
                }));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song() -> Project {
        let mut p = Project {
            tempo: TempoMap::from_points(vec![
                TempoPoint::step(Tick(0), 128.0),
                TempoPoint::step(Tick(16 * PPQ), 140.0),
            ]),
            meter_changes: vec![MeterChange {
                bar: 3,
                sig: TimeSig::new(3, 4),
            }],
            ..Project::default()
        };
        let folder = TrackId(p.alloc_id());
        p.tracks.push(Track {
            id: folder,
            name: "Group".into(),
            kind: TrackKind::Folder,
            ..Track::default()
        });
        let keys = TrackId(p.alloc_id());
        p.tracks.push(Track {
            id: keys,
            name: "Keys & <Pads>".into(),
            kind: TrackKind::Instrument,
            parent: Some(folder),
            color: [10, 200, 30],
            strip: ChannelStrip {
                gain_db: -6.0,
                pan: 0.5,
                ..ChannelStrip::default()
            },
            clips: vec![Clip::Midi(MidiClip {
                id: ClipId(90),
                start: Tick(4 * PPQ),
                length: Tick(8 * PPQ),
                notes: vec![
                    Note {
                        pitch: 60,
                        velocity: 100,
                        start: Tick(0),
                        length: Tick(PPQ),
                        channel: 0,
                        lyric: Default::default(),
                        bend: Default::default(),
                        skip: 0,
                        shade: Default::default(),
                    },
                    Note {
                        pitch: 67,
                        velocity: 64,
                        start: Tick(2 * PPQ + 240),
                        length: Tick(PPQ / 2),
                        channel: 0,
                        lyric: Default::default(),
                        bend: Default::default(),
                        skip: 0,
                        shade: Default::default(),
                    },
                ],
                cc: Vec::new(),
                link: None,
                accompany: None,
            })],
            ..Track::default()
        });
        p.markers.push(Marker {
            id: MarkerId(91),
            tick: Tick(8 * PPQ),
            name: "Drop".into(),
        });
        p
    }

    /// A file that holds only the song's XML.
    fn pack(file: &Path, xml: &str) {
        let mut zip = zip::ZipWriter::new(std::fs::File::create(file).unwrap());
        zip.start_file("project.xml", zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut zip, xml.as_bytes()).unwrap();
        zip.finish().unwrap();
    }

    #[test]
    fn changed_numbers_never_stop_the_import() {
        let dir = std::env::temp_dir().join(format!("musiton-dawodd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("song.dawproject");
        export(&song(), None, "Song", &file).unwrap();
        let mut xml = String::new();
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&file).unwrap()).unwrap();
        let mut entry = zip.by_name("project.xml").unwrap();
        entry.read_to_string(&mut xml).unwrap();
        for seed in 1..=crate::xml::tests::rounds() {
            pack(&file, &crate::xml::tests::with_odd_numbers(&xml, seed));
            let p = std::panic::catch_unwind(|| import(&file, &dir.join("Song"), 48_000));
            let p = p.unwrap_or_else(|_| panic!("panic with seed {seed}"));
            if let Ok(p) = p {
                assert_eq!(musiton_project::damage(&p), [""; 0], "seed {seed}");
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_song_survives_export_and_import() {
        let dir = std::env::temp_dir().join(format!("musiton-dawproject-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("song.dawproject");
        let p = song();
        export(&p, None, "Song", &file).unwrap();
        let back = import(&file, &dir.join("Song"), 48_000).unwrap();

        assert_eq!(back.tempo.points().len(), 2);
        assert_eq!(back.tempo.bpm_at(0.0), 128.0);
        assert_eq!(back.tempo.bpm_at((20 * PPQ) as f64), 140.0);
        assert_eq!(back.meter(), p.meter());
        assert_eq!(back.markers[0].tick, Tick(8 * PPQ));
        assert_eq!(back.markers[0].name, "Drop");
        let names: Vec<(&str, TrackKind, bool)> = back
            .tracks
            .iter()
            .map(|t| (t.name.as_str(), t.kind, t.parent.is_some()))
            .collect();
        assert_eq!(
            names,
            [
                ("Group", TrackKind::Folder, false),
                ("Keys & <Pads>", TrackKind::Instrument, true)
            ]
        );
        let keys = &back.tracks[1];
        assert_eq!(keys.color, [10, 200, 30]);
        assert!((keys.strip.gain_db + 6.0).abs() < 0.01);
        assert!((keys.strip.pan - 0.5).abs() < 1e-6);
        let (Clip::Midi(a), Clip::Midi(b)) = (&p.tracks[1].clips[0], &keys.clips[0]) else {
            panic!("no MIDI clip");
        };
        assert_eq!((b.start, b.length), (a.start, a.length));
        assert_eq!(b.notes, a.notes);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn audio_files_and_clips_go_along() {
        let dir = std::env::temp_dir().join(format!("musiton-dawaudio-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src/audio")).unwrap();
        // One second of a 48 kHz mono sawtooth.
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(dir.join("src/audio/loop.wav"), spec).unwrap();
        for i in 0..48_000 {
            w.write_sample((i % 1000) as i16).unwrap();
        }
        w.finalize().unwrap();
        let mut p = Project::default();
        p.assets.push(Asset {
            id: AssetId(50),
            file: "audio/loop.wav".into(),
        });
        p.tracks.push(Track {
            id: TrackId(51),
            name: "Loop".into(),
            kind: TrackKind::Audio,
            clips: vec![Clip::Audio(AudioClip {
                id: ClipId(52),
                asset: AssetId(50),
                start: Tick(4 * PPQ),
                length: Tick(PPQ),
                source_offset: SamplePos(12_000),
                gain_db: 0.0,
                fade_in: Tick(0),
                fade_out: Tick(0),
                decay: Tick(0),
                sustain_db: 0.0,
                muted: false,
                warp: None,
                link: None,
            })],
            ..Track::default()
        });
        p.next_id = 60;
        // The tempo jumps in the middle of the clip: a plain clip must stay plain.
        p.tempo = TempoMap::from_points(vec![
            TempoPoint::step(Tick(0), 120.0),
            TempoPoint::step(Tick(4 * PPQ + PPQ / 2), 140.0),
        ]);
        let file = dir.join("loop.dawproject");
        export(&p, Some(&dir.join("src")), "Loop", &file).unwrap();
        let back = import(&file, &dir.join("dst"), 48_000).unwrap();
        assert_eq!(back.assets.len(), 1);
        assert!(dir.join("dst").join(&back.assets[0].file).exists());
        let Some(Clip::Audio(a)) = back.tracks[0].clips.first() else {
            panic!("no audio clip");
        };
        assert_eq!((a.start, a.length), (Tick(4 * PPQ), Tick(PPQ)));
        assert_eq!(a.source_offset, SamplePos(12_000));
        assert!(
            a.warp.is_none(),
            "a plain clip across a tempo change is not warped"
        );
        assert!(!dir.join("dst/.dawproject-import").exists());

        // Moved hits come back, too.
        let mut warp = Warp::new(125.0);
        assert!(warp.put(0.1, Tick(300)).is_some());
        assert!(warp.put(0.3, Tick(620)).is_some());
        let Some(Clip::Audio(a)) = p.tracks[0].clips.first_mut() else {
            panic!("no audio clip");
        };
        a.warp = Some(warp.clone());
        export(&p, Some(&dir.join("src")), "Loop", &file).unwrap();
        let back = import(&file, &dir.join("dst2"), 48_000).unwrap();
        let Some(Clip::Audio(a)) = back.tracks[0].clips.first() else {
            panic!("no audio clip");
        };
        assert_eq!(a.source_offset, SamplePos(12_000));
        for tick in [0.0, 200.0, 300.0, 500.0, 620.0, 900.0] {
            let (got, want) = (a.warp.as_ref().unwrap().secs_at(tick), warp.secs_at(tick));
            assert!((got - want).abs() < 1e-3, "{tick}: {got} {want}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn audio_clips_keep_their_file_offset_and_tempo() {
        let xml = r#"<?xml version="1.0"?>
<Project version="1.0">
  <Transport><Tempo unit="bpm" value="120" id="t"/></Transport>
  <Structure>
    <Track contentType="audio" id="a" name="Loop"><Channel role="regular" id="c"/></Track>
  </Structure>
  <Arrangement id="ar">
    <Lanes timeUnit="beats" id="l">
      <Lanes track="a" id="l2"><Clips id="cs">
        <Clip time="4" duration="8" playStart="0">
          <Warps contentTimeUnit="seconds" timeUnit="beats" id="w">
            <Audio channels="2" duration="9" sampleRate="48000" id="au"><File path="audio/x.wav"/></Audio>
            <Warp time="0" contentTime="1.0"/>
            <Warp time="8" contentTime="4.0"/>
          </Warps>
        </Clip>
      </Clips></Lanes>
    </Lanes>
  </Arrangement>
</Project>"#;
        let root = parse(xml, "Project").unwrap();
        let c = root.find("Clip").unwrap();
        let warps: Vec<(f64, f64)> = c
            .find("Warps")
            .unwrap()
            .all("Warp")
            .filter_map(|x| Some((x.num("time")?, x.num("contentTime")?)))
            .collect();
        // 3 s over 8 beats = 0.375 s per beat: the file's own tempo is 160 BPM.
        assert_eq!(warps, [(0.0, 1.0), (8.0, 4.0)]);
        assert_eq!(
            c.find("File").and_then(|f| f.attr("path")),
            Some("audio/x.wav")
        );
        assert!(parse("<Other/>", "Project").is_err());
    }

    #[test]
    fn a_file_written_by_another_daw_imports() {
        // Shaped like the DAWproject README example (Bitwig): a master track, one note
        // track routed to it, ids on every element, a clip with notes in beats.
        let xml = r##"<?xml version="1.0" encoding="UTF-8"?>
<Project version="1.0">
  <Application name="Bitwig Studio" version="5.0"/>
  <Transport>
    <Tempo unit="bpm" value="149.0" id="id0" name="Tempo"/>
    <TimeSignature denominator="4" numerator="4" id="id1"/>
  </Transport>
  <Structure>
    <Track contentType="notes" loaded="true" id="id2" name="Bass" color="#a2eabf">
      <Channel audioChannels="2" destination="id15" role="regular" solo="false" id="id3">
        <Volume max="2.0" min="0.0" unit="linear" value="0.659" id="id4" name="Volume"/>
        <Pan max="1.0" min="0.0" unit="normalized" value="0.5" id="id5" name="Pan"/>
      </Channel>
    </Track>
    <Track contentType="audio notes" loaded="true" id="id14" name="Master">
      <Channel audioChannels="2" role="master" solo="false" id="id15"/>
    </Track>
  </Structure>
  <Arrangement id="id17">
    <Lanes timeUnit="beats" id="id18">
      <Lanes track="id2" id="id19">
        <Clips id="id20">
          <Clip time="0.0" duration="8.0" playStart="0.0">
            <Notes id="id21">
              <Note time="0.0" duration="0.25" channel="0" key="65" vel="0.95" rel="0.5"/>
              <Note time="1.0" duration="0.25" channel="0" key="65" vel="0.95" rel="0.5"/>
            </Notes>
          </Clip>
        </Clips>
      </Lanes>
    </Lanes>
  </Arrangement>
</Project>"##;
        let dir = std::env::temp_dir().join(format!("musiton-dawforeign-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("bitwig.dawproject");
        pack(&file, xml);
        let p = import(&file, &dir.join("song"), 48_000).unwrap();
        assert!((p.tempo.bpm_at(0.0) - 149.0).abs() < 1e-6);
        let bass = p
            .tracks
            .iter()
            .find(|t| t.name == "Bass")
            .expect("Bass track");
        let Some(Clip::Midi(m)) = bass.clips.first() else {
            panic!("no MIDI clip");
        };
        assert_eq!(m.length, Tick(8 * PPQ));
        let notes: Vec<(i64, u8)> = m.notes.iter().map(|n| (n.start.0, n.pitch)).collect();
        assert_eq!(notes, [(0, 65), (PPQ, 65)]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
