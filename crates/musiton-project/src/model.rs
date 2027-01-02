//! Serializable project data. Every field has a default so newer fields load from older files.

use musiton_core::bend::NoteBend;
use musiton_core::ids::{AssetId, ClipId, DeviceId, LinkId, MarkerId, TrackId};
use musiton_core::scale::SongKeys;
use musiton_core::shade::NoteShade;
use musiton_core::{Meter, MeterChange, SamplePos, TempoMap, Tick, TimeSig};
use serde::{Deserialize, Serialize};

use crate::file::CURRENT_VERSION;
use crate::lyrics::Syllable;
use crate::warp::Warp;

/// A whole song.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    /// File format version (see [`crate::migrate`]).
    pub version: u32,
    /// Project sample rate in Hz (imported audio is converted to it).
    pub sample_rate: u32,
    /// Tempo changes.
    pub tempo: TempoMap,
    /// Time signature at the song start.
    pub time_sig: TimeSig,
    /// Later time signature changes (each at the start of a bar).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub meter_changes: Vec<MeterChange>,
    /// Tracks in display order.
    pub tracks: Vec<Track>,
    /// Master channel.
    pub master: ChannelStrip,
    /// Audio files used by clips (stored in the project's `audio/` folder).
    pub assets: Vec<Asset>,
    /// Song markers.
    pub markers: Vec<Marker>,
    /// Loop range.
    pub loop_range: Option<(Tick, Tick)>,
    /// Whether the loop is switched on.
    pub loop_enabled: bool,
    /// Whether the metronome is switched on.
    pub metronome: bool,
    /// Punch-in/out range for recording.
    pub punch_range: Option<(Tick, Tick)>,
    /// Whether recording is limited to the punch range.
    pub punch_enabled: bool,
    /// Next free id (shared by all id types).
    pub next_id: u64,
    /// Video shown in sync with the song.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video: Option<Video>,
    /// Genre environment id (see `musiton_devices::genres`): the app then lists only the
    /// instruments and presets that fit. `None` = everything.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub genre: Option<String>,
    /// Knobs linked to MIDI controllers ("Link to MIDI controller").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub midi_maps: Vec<MidiMap>,
    /// Chord lane, sorted by position.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chords: Vec<crate::ChordMark>,
    /// The key and its changes (empty = none).
    #[serde(default, skip_serializing_if = "SongKeys::is_empty")]
    pub keys: SongKeys,
    /// Looper pads (`None` = empty pad).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pads: Vec<Option<crate::Pad>>,
    /// The user's notes about the song (ideas, to-do list, credits).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notepad: String,
}

/// A knob moved by a MIDI controller: control change `cc` (any channel) sets parameter
/// `param` of `device` on `track` (0 … 127 over the knob's range).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MidiMap {
    /// Control change number.
    pub cc: u8,
    /// The track.
    pub track: TrackId,
    /// The device.
    pub device: DeviceId,
    /// The parameter.
    pub param: u64,
}

/// A video played in sync with the song (one per project).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Video {
    /// Absolute path of the video file (videos are not copied into the project folder).
    pub file: String,
    /// Song time (seconds) at which the video's first frame shows.
    pub offset_secs: f64,
    /// Length of the video in seconds.
    pub duration_secs: f64,
}

impl Default for Project {
    fn default() -> Self {
        Self {
            version: CURRENT_VERSION,
            sample_rate: 48_000,
            tempo: TempoMap::default(),
            time_sig: TimeSig::default(),
            meter_changes: Vec::new(),
            tracks: Vec::new(),
            master: ChannelStrip::default(),
            assets: Vec::new(),
            markers: Vec::new(),
            loop_range: Some((Tick(0), Tick(4 * TimeSig::default().ticks_per_bar()))),
            loop_enabled: false,
            metronome: true,
            punch_range: None,
            punch_enabled: false,
            next_id: 1,
            video: None,
            genre: None,
            midi_maps: Vec::new(),
            chords: Vec::new(),
            keys: SongKeys::default(),
            pads: Vec::new(),
            notepad: Default::default(),
        }
    }
}

impl Project {
    /// Where the bars and beats are (start signature plus changes).
    pub fn meter(&self) -> Meter {
        Meter::new(self.time_sig, &self.meter_changes)
    }

    /// Moves the counter for new ids above every id in use.
    pub fn count_ids(&mut self) {
        let tracks = || self.tracks.iter();
        let devices = || tracks().flat_map(|t| t.devices.iter().chain(&t.midi_effects));
        let clips = || tracks().flat_map(|t| &t.clips);
        let highest = tracks()
            .map(|t| t.id.0)
            .chain(devices().map(|d| d.id.0))
            .chain(clips().map(|c| c.id().0))
            .chain(clips().filter_map(Clip::link).map(|l| l.0))
            .chain(self.assets.iter().map(|a| a.id.0))
            .chain(self.markers.iter().map(|m| m.id.0))
            .max()
            .unwrap_or(0);
        self.next_id = self.next_id.max(highest.saturating_add(1));
    }

    /// Returns a fresh id number (never reused within this project).
    pub fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// Index of the track with `id`.
    pub fn track_index(&self, id: TrackId) -> Option<usize> {
        self.tracks.iter().position(|t| t.id == id)
    }

    /// The track with `id`.
    pub fn track(&self, id: TrackId) -> Option<&Track> {
        self.tracks.iter().find(|t| t.id == id)
    }

    /// A copy of track `id` with new ids for the track, its clips and its devices (its
    /// automation follows the new devices; linked clips stay linked among each other), named "<name> copy" and not armed, plus the
    /// (old, new) id of every device so that plugin settings can be copied too. A folder is
    /// copied without its contents.
    pub fn duplicate_track(&mut self, id: TrackId) -> Option<(Track, Vec<(DeviceId, DeviceId)>)> {
        let mut t = self.track(id)?.clone();
        t.id = TrackId(self.alloc_id());
        t.name = format!("{} copy", t.name);
        t.record.armed = false;
        let mut links = crate::links::FreshLinks::default();
        for c in &mut t.clips {
            let link = links.of(self, c.link());
            c.set_id(ClipId(self.alloc_id()));
            c.set_link(link);
        }
        let mut devices = Vec::new();
        for d in t.devices.iter_mut().chain(t.midi_effects.iter_mut()) {
            let new = DeviceId(self.alloc_id());
            devices.push((d.id, new));
            d.id = new;
        }
        t.retarget(&devices);
        Some((t, devices))
    }

    /// Bus tracks that `from` sends or outputs to directly.
    fn targets(&self, from: TrackId) -> Vec<TrackId> {
        let Some(t) = self.track(from) else {
            return Vec::new();
        };
        let mut out: Vec<TrackId> = t.strip.sends.iter().map(|s| s.target).collect();
        if let OutputRoute::Bus(b) = t.output {
            out.push(b);
        }
        out
    }

    /// The audio files that something in the song plays. A file stays listed when its last
    /// user goes (e.g. the rendering of a track that is not frozen any more).
    pub fn used_assets(&self) -> std::collections::HashSet<AssetId> {
        let clips = self.tracks.iter().flat_map(|t| &t.clips);
        let clips = clips.filter_map(|c| match c {
            Clip::Audio(a) => Some(a.asset),
            Clip::Midi(_) => None,
        });
        let devices = self.tracks.iter().flat_map(|t| &t.devices);
        let zones = devices.flat_map(|d| d.samples()).map(|z| z.asset);
        let frozen = self.tracks.iter().filter_map(|t| t.frozen.as_ref());
        clips.chain(zones).chain(frozen.map(|f| f.asset)).collect()
    }

    /// `true` if `to` can be reached from `from` through outputs and sends
    /// (so a new connection `to → from` would create a feedback loop).
    pub fn feeds(&self, from: TrackId, to: TrackId) -> bool {
        let mut stack = vec![from];
        let mut seen = Vec::new();
        while let Some(t) = stack.pop() {
            if t == to {
                return true;
            }
            if seen.contains(&t) {
                continue;
            }
            seen.push(t);
            stack.extend(self.targets(t));
        }
        false
    }

    /// Whether `src` may feed a sidechain input on `target`: not the track itself, and no
    /// signal path (routing, sends or other sidechains) leads from `target` back to `src`.
    pub fn sidechain_ok(&self, target: TrackId, src: TrackId) -> bool {
        if target == src || self.track(src).is_none_or(|t| t.kind == TrackKind::Folder) {
            return false;
        }
        let mut stack = vec![target];
        let mut seen = Vec::new();
        while let Some(t) = stack.pop() {
            if t == src {
                return false;
            }
            if seen.contains(&t) {
                continue;
            }
            seen.push(t);
            stack.extend(self.targets(t));
            // Tracks whose devices listen to `t`.
            stack.extend(
                self.tracks
                    .iter()
                    .filter(|x| x.devices.iter().any(|d| d.sidechain == Some(t)))
                    .map(|x| x.id),
            );
        }
        true
    }

    /// Bus tracks `from` may route to (output or send) without creating a loop.
    pub fn valid_bus_targets(&self, from: TrackId) -> Vec<TrackId> {
        self.tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Bus && t.id != from && !self.feeds(t.id, from))
            .map(|t| t.id)
            .collect()
    }

    /// Whether each track is heard, given mute, solo and solo-safe. A soloed track keeps
    /// the buses it feeds audible, and a soloed bus keeps the tracks feeding it audible.
    pub fn audible(&self, id: TrackId) -> bool {
        let Some(t) = self.track(id) else {
            return false;
        };
        // Muting or soloing a folder mutes or solos everything inside it.
        let in_line = |id: TrackId| std::iter::once(id).chain(self.ancestors(id));
        let flag =
            |id: TrackId, f: fn(&Track) -> bool| in_line(id).any(|a| self.track(a).is_some_and(f));
        if flag(id, |t| t.strip.mute) {
            return false;
        }
        let soloed: Vec<TrackId> = self
            .tracks
            .iter()
            .filter(|t| t.kind != TrackKind::Folder && flag(t.id, |t| t.strip.solo))
            .map(|t| t.id)
            .collect();
        if soloed.is_empty() || soloed.contains(&id) || t.strip.solo_safe {
            return true;
        }
        soloed
            .iter()
            .any(|&s| self.feeds(s, id) || self.feeds(id, s))
    }

    /// The folders `id` sits in, innermost first (stops at missing ids and cycles).
    pub fn ancestors(&self, id: TrackId) -> impl Iterator<Item = TrackId> + '_ {
        let mut current = self.track(id).and_then(|t| t.parent);
        let mut seen = 0;
        std::iter::from_fn(move || {
            let p = current?;
            seen += 1;
            if seen > self.tracks.len() {
                return None;
            }
            let t = self.track(p)?;
            current = t.parent;
            Some(p)
        })
    }

    /// Folder depth of `id` (0 = top level).
    pub fn depth(&self, id: TrackId) -> usize {
        self.ancestors(id).count()
    }

    /// The track with `id`, mutable.
    pub fn track_mut(&mut self, id: TrackId) -> Option<&mut Track> {
        self.tracks.iter_mut().find(|t| t.id == id)
    }
}

/// What a track does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackKind {
    /// Plays/records audio clips.
    #[default]
    Audio,
    /// Plays MIDI clips through an instrument.
    Instrument,
    /// Sums other tracks (group/effect return).
    Bus,
    /// Groups tracks visually.
    Folder,
}

/// Which device inputs a track records from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InputRoute {
    /// One input channel (0-based).
    Mono(u16),
    /// Two input channels starting at this one (0-based).
    Stereo(u16),
}

impl Default for InputRoute {
    fn default() -> Self {
        InputRoute::Mono(0)
    }
}

/// When a track plays its live input.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MonitorMode {
    /// Never.
    Off,
    /// While the track is armed for recording.
    #[default]
    Auto,
    /// Always.
    On,
}

impl MonitorMode {
    /// Whether the live input is heard for a track that is (not) armed.
    pub fn active(self, armed: bool) -> bool {
        match self {
            MonitorMode::Off => false,
            MonitorMode::Auto => armed,
            MonitorMode::On => true,
        }
    }
}

/// Recording settings of a track.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecordSetup {
    /// Armed for recording.
    pub armed: bool,
    /// Input monitoring.
    pub monitor: MonitorMode,
    /// Device input(s).
    pub input: InputRoute,
}

/// Where a track's output goes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum OutputRoute {
    /// The master channel.
    #[default]
    Master,
    /// A bus track.
    Bus(TrackId),
}

/// One track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Track {
    /// Unique id.
    pub id: TrackId,
    /// Display name.
    pub name: String,
    /// Display colour (RGB).
    pub color: [u8; 3],
    /// Track type.
    pub kind: TrackKind,
    /// Clips (not necessarily sorted).
    pub clips: Vec<Clip>,
    /// Volume, pan, mute, solo.
    pub strip: ChannelStrip,
    /// Output routing.
    pub output: OutputRoute,
    /// Input, arm and monitoring.
    pub record: RecordSetup,
    /// Device chain: the instrument first (instrument tracks), then effects.
    pub devices: Vec<DeviceSlot>,
    /// MIDI effects (instrument tracks): they change the notes, in this order, before the
    /// instrument plays them (arpeggiator, chord, scale, …).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub midi_effects: Vec<DeviceSlot>,
    /// Automation lanes.
    pub automation: Vec<AutomationLane>,
    /// The folder track this track sits in (`None` = top level).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<TrackId>,
    /// LFOs, envelopes and macros that move this track's knobs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modulators: Vec<Modulator>,
    /// Plays a rendering instead of its instrument and effects (see [`crate::freeze`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frozen: Option<Box<crate::Frozen>>,
}

/// What a modulator produces.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ModKind {
    /// A repeating wave (−1..1, centred on the knob's setting).
    Lfo {
        /// Wave shape.
        shape: musiton_core::modulation::LfoShape,
        /// Speed.
        rate: musiton_core::modulation::LfoRate,
        /// Start offset in cycles (0..1).
        phase: f32,
    },
    /// An envelope (0..1) started by every note in the track's clips.
    Envelope(musiton_core::modulation::Adsr),
    /// A hand-set value (0..1) that moves several knobs at once.
    Macro {
        /// Current value.
        value: f32,
    },
}

impl ModKind {
    /// Short name ("LFO", "Envelope", "Macro").
    pub fn label(&self) -> &'static str {
        match self {
            ModKind::Lfo { .. } => "LFO",
            ModKind::Envelope(_) => "Envelope",
            ModKind::Macro { .. } => "Macro",
        }
    }
}

/// A knob a modulator moves, and how far.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ModTarget {
    /// The parameter.
    pub target: ParamTarget,
    /// Depth −1..1 of the parameter's range (full modulator output = this far from the setting).
    pub amount: f32,
}

/// A modulator on a track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Modulator {
    /// Source.
    pub kind: ModKind,
    /// Knobs it moves.
    pub targets: Vec<ModTarget>,
}

impl Modulator {
    /// A new modulator that moves nothing yet.
    pub fn new(kind: ModKind) -> Self {
        Modulator {
            kind,
            targets: Vec::new(),
        }
    }

    /// Output at song position `tick`: an LFO −1..1, an envelope or macro 0..1.
    /// `notes` are the track's notes (see [`Track::note_spans`]); envelopes rest at 0
    /// while the transport stands (`playing` false).
    pub fn value_at(
        &self,
        tick: f64,
        tempo: &TempoMap,
        notes: &[(f64, f64)],
        playing: bool,
    ) -> f32 {
        let secs = |t: f64| tempo.tick_to_seconds(t);
        match self.kind {
            ModKind::Lfo { shape, rate, phase } => {
                musiton_core::modulation::lfo(shape, rate, phase, tick, secs(tick))
            }
            ModKind::Macro { value } => value,
            ModKind::Envelope(adsr) => {
                if !playing {
                    return 0.0;
                }
                let i = notes.partition_point(|n| n.0 <= tick);
                let Some(&(on, off)) = i.checked_sub(1).and_then(|i| notes.get(i)) else {
                    return 0.0;
                };
                adsr.level(secs(tick) - secs(on), secs(off) - secs(on))
            }
        }
    }

    /// Depth on `target`, if it moves it.
    pub fn amount(&self, target: ParamTarget) -> Option<f32> {
        self.targets
            .iter()
            .find(|t| t.target == target)
            .map(|t| t.amount)
    }
}

impl Track {
    /// Points its automation, modulators and effect paths from old device ids to new ones:
    /// `devices` holds (old, new).
    pub(crate) fn retarget(&mut self, devices: &[(DeviceId, DeviceId)]) {
        for path in self.devices.iter_mut().filter_map(|d| d.path.as_mut()) {
            if let Some((_, new)) = devices.iter().find(|(old, _)| *old == path.device) {
                path.device = *new;
            }
        }
        let targets = self.automation.iter_mut().map(|l| &mut l.target).chain(
            self.modulators
                .iter_mut()
                .flat_map(|m| m.targets.iter_mut().map(|x| &mut x.target)),
        );
        for target in targets {
            if let ParamTarget::Device { device, .. } = target {
                if let Some((_, new)) = devices.iter().find(|(old, _)| old == device) {
                    *device = *new;
                }
            }
        }
    }

    /// The device with `id`: in the device chain or among the MIDI effects.
    pub fn device(&self, id: DeviceId) -> Option<&DeviceSlot> {
        self.devices
            .iter()
            .chain(&self.midi_effects)
            .find(|d| d.id == id)
    }

    /// Mutable [`Self::device`].
    pub fn device_mut(&mut self, id: DeviceId) -> Option<&mut DeviceSlot> {
        self.devices
            .iter_mut()
            .chain(&mut self.midi_effects)
            .find(|d| d.id == id)
    }

    /// Whether `id` is one of the track's MIDI effects.
    pub fn is_midi_effect(&self, id: DeviceId) -> bool {
        self.midi_effects.iter().any(|d| d.id == id)
    }

    /// Every note in the track's MIDI clips as (on, off) song ticks, sorted by `on`;
    /// notes are cut at their clip's end.
    pub fn note_spans(&self) -> Vec<(f64, f64)> {
        let mut out: Vec<(f64, f64)> = self
            .clips
            .iter()
            .filter_map(|c| match c {
                Clip::Midi(m) => Some(m),
                Clip::Audio(_) => None,
            })
            .flat_map(|m| {
                let end = m.start.0 + m.length.0;
                m.notes.iter().filter_map(move |n| {
                    let on = m.start.0 + n.start.0;
                    (on < end).then(|| (on as f64, (on + n.length.0).min(end) as f64))
                })
            })
            .collect();
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out
    }
}

/// Parameter scale of track-volume automation (−60…+6 dB).
pub const VOLUME_PARAM: musiton_core::params::ParamInfo =
    musiton_core::params::ParamInfo::new(0, "Volume", -60.0, 6.0, 0.0).unit("dB");
/// Parameter scale of track-pan automation.
pub const PAN_PARAM: musiton_core::params::ParamInfo =
    musiton_core::params::ParamInfo::new(1, "Pan", -1.0, 1.0, 0.0);

/// What an automation lane controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ParamTarget {
    /// Track volume (fader, dB).
    Volume,
    /// Track pan.
    Pan,
    /// A parameter of a device on the track.
    Device {
        /// The device.
        device: DeviceId,
        /// Parameter id.
        param: u64,
    },
}

/// How a lane behaves during playback.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutoMode {
    /// Ignored.
    Off,
    /// Plays back.
    #[default]
    Read,
    /// While playing, records the control continuously (overwrites).
    Write,
    /// Records only while the control is being moved.
    Touch,
    /// Starts recording when the control is moved and keeps the last value until stop.
    Latch,
}

/// A point on an automation lane.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AutoPoint {
    /// Position.
    pub tick: Tick,
    /// Value, normalized 0..1 (knob position).
    pub value: f32,
    /// Shape of the segment to the next point: 0 = straight, >0 bends late, <0 bends early.
    #[serde(default)]
    pub curve: f32,
}

/// Automation of one parameter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutomationLane {
    /// What it controls.
    pub target: ParamTarget,
    /// Points sorted by tick.
    pub points: Vec<AutoPoint>,
    /// Playback/recording mode.
    #[serde(default)]
    pub mode: AutoMode,
}

impl AutomationLane {
    /// Normalized value at `tick` (`None` without points).
    pub fn value_at(&self, tick: f64) -> Option<f32> {
        let first = self.points.first()?;
        let i = self.points.partition_point(|p| (p.tick.0 as f64) <= tick);
        if i == 0 {
            return Some(first.value);
        }
        let a = self.points.get(i - 1)?;
        let Some(b) = self.points.get(i) else {
            return Some(a.value);
        };
        let span = (b.tick.0 - a.tick.0).max(1) as f64;
        let x = ((tick - a.tick.0 as f64) / span) as f32;
        Some(a.value + (b.value - a.value) * musiton_core::params::curve_shape(x, a.curve))
    }
}

/// One device in a track's chain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceSlot {
    /// Unique id.
    pub id: DeviceId,
    /// Bypassed devices pass audio through unchanged.
    #[serde(default)]
    pub bypass: bool,
    /// What it is.
    pub kind: DeviceKind,
    /// Track whose signal (before its fader) feeds the device's sidechain input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidechain: Option<TrackId>,
    /// The paths of a parallel device (see [`crate::parallel`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<crate::ParallelPath>,
    /// The path of a parallel device it is in (`None` = the track's main chain).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<crate::PathRef>,
}

/// Device types.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DeviceKind {
    /// A built-in instrument or effect.
    Builtin {
        /// Type id, e.g. "polysynth".
        type_id: String,
        /// Changed parameters: (parameter id, value). Missing ones use the default.
        #[serde(default)]
        params: Vec<(u64, f32)>,
        /// Samples (sampler): one root sample, or one per pad key in drum mode.
        #[serde(default)]
        samples: Vec<SampleZone>,
        /// SFZ file the sample instrument plays (absolute path; libraries are not copied
        /// into the project).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sfz: Option<String>,
    },
    /// A VST3 or CLAP plugin. Its settings are the plugin's own state, saved next to the
    /// song file as `plugins/<device id>.state`.
    Plugin {
        /// "VST3" or "CLAP".
        format: String,
        /// The plugin file or bundle.
        path: String,
        /// The plugin's id inside the file.
        plugin_id: String,
        /// Display name.
        name: String,
        /// Whether it is an instrument.
        #[serde(default)]
        instrument: bool,
        /// Run it in a separate process (crash-safe, one block more latency).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        sandbox: bool,
    },
}

impl DeviceSlot {
    /// A device that is on, in the main chain.
    pub fn new(id: DeviceId, kind: DeviceKind) -> Self {
        Self {
            id,
            bypass: false,
            kind,
            sidechain: None,
            paths: Vec::new(),
            path: None,
        }
    }

    /// A built-in device with default settings.
    pub fn builtin(id: DeviceId, type_id: &str) -> Self {
        let kind = DeviceKind::Builtin {
            type_id: type_id.to_owned(),
            params: Vec::new(),
            samples: Vec::new(),
            sfz: None,
        };
        Self::new(id, kind)
    }

    /// The device's type id.
    pub fn type_id(&self) -> &str {
        match &self.kind {
            DeviceKind::Builtin { type_id, .. } => type_id,
            DeviceKind::Plugin { plugin_id, .. } => plugin_id,
        }
    }

    /// Whether it is a VST3/CLAP plugin.
    pub fn is_plugin(&self) -> bool {
        matches!(self.kind, DeviceKind::Plugin { .. })
    }

    /// Changed parameter values (built-in devices; plugins keep their own state).
    pub fn params(&self) -> &[(u64, f32)] {
        match &self.kind {
            DeviceKind::Builtin { params, .. } => params,
            DeviceKind::Plugin { .. } => &[],
        }
    }

    /// Value of parameter `id`, if it was changed from the default.
    pub fn param(&self, id: u64) -> Option<f32> {
        self.params()
            .iter()
            .find(|(p, _)| *p == id)
            .map(|(_, v)| *v)
    }

    /// Sets (`Some`) or resets to default (`None`) a parameter; returns the old value.
    pub fn set_param(&mut self, id: u64, value: Option<f32>) -> Option<f32> {
        let DeviceKind::Builtin { params, .. } = &mut self.kind else {
            return None;
        };
        let old = params
            .iter()
            .position(|(p, _)| *p == id)
            .map(|i| params.remove(i).1);
        if let Some(v) = value {
            params.push((id, v));
            params.sort_by_key(|(p, _)| *p);
        }
        old
    }

    /// Sample zones.
    /// The SFZ file of a sample instrument.
    pub fn sfz(&self) -> Option<&str> {
        match &self.kind {
            DeviceKind::Builtin { sfz, .. } => sfz.as_deref(),
            DeviceKind::Plugin { .. } => None,
        }
    }

    /// Samples of a sampler.
    pub fn samples(&self) -> &[SampleZone] {
        match &self.kind {
            DeviceKind::Builtin { samples, .. } => samples,
            DeviceKind::Plugin { .. } => &[],
        }
    }
}

/// A sample assigned to a key. Every field after `asset` is optional and missing in old
/// song files: a zone without them behaves exactly as before (one root sample whose root
/// key is the sampler's "Root key" parameter, or one pad per `key` in drum mode).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SampleZone {
    /// Root key (melodic) or pad key (drum mode).
    pub key: u8,
    /// The audio file.
    pub asset: AssetId,
    /// Key at which the sample plays at its original pitch (default: the sampler's
    /// "Root key" parameter).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_key: Option<u8>,
    /// Lowest key the zone answers (default: 0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lo_key: Option<u8>,
    /// Highest key the zone answers (default: 127).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hi_key: Option<u8>,
    /// Lowest velocity (1-127) the zone answers (default: 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lo_vel: Option<u8>,
    /// Highest velocity (1-127) the zone answers (default: 127).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hi_vel: Option<u8>,
    /// Fine tuning of the zone in cents (default: 0).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tune: f32,
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

impl SampleZone {
    /// A plain zone: only key and asset (all mapping fields at their defaults).
    pub fn new(key: u8, asset: AssetId) -> Self {
        Self {
            key,
            asset,
            root_key: None,
            lo_key: None,
            hi_key: None,
            lo_vel: None,
            hi_vel: None,
            tune: 0.0,
        }
    }

    /// Whether the zone has a key / velocity mapping of its own.
    pub fn is_mapped(&self) -> bool {
        self.root_key.is_some()
            || self.lo_key.is_some()
            || self.hi_key.is_some()
            || self.lo_vel.is_some()
            || self.hi_vel.is_some()
    }
}

impl Default for Track {
    fn default() -> Self {
        Self {
            id: TrackId(0),
            name: String::new(),
            color: [120, 160, 220],
            kind: TrackKind::Audio,
            clips: Vec::new(),
            strip: ChannelStrip::default(),
            output: OutputRoute::Master,
            record: RecordSetup::default(),
            devices: Vec::new(),
            midi_effects: Vec::new(),
            automation: Vec::new(),
            parent: None,
            modulators: Vec::new(),
            frozen: None,
        }
    }
}

/// Fader section of a track or the master.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChannelStrip {
    /// Volume in dB.
    pub gain_db: f32,
    /// Pan −1 (left) … +1 (right).
    pub pan: f32,
    /// Muted.
    pub mute: bool,
    /// Soloed.
    pub solo: bool,
    /// Keeps playing while other tracks are soloed (typical for effect buses).
    pub solo_safe: bool,
    /// Sends to bus tracks.
    pub sends: Vec<SendRoute>,
}

/// A send from a track to a bus (named so it doesn't clash with `std::marker::Send`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SendRoute {
    /// Receiving bus track.
    pub target: TrackId,
    /// Send level in dB.
    pub level_db: f32,
    /// Taken before the fader (true) or after fader and pan (false).
    pub pre_fader: bool,
}

impl Default for SendRoute {
    fn default() -> Self {
        Self {
            target: TrackId(0),
            level_db: -6.0,
            pre_fader: false,
        }
    }
}

impl Default for ChannelStrip {
    fn default() -> Self {
        Self {
            gain_db: 0.0,
            pan: 0.0,
            mute: false,
            solo: false,
            solo_safe: false,
            sends: Vec::new(),
        }
    }
}

/// A clip on a track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Clip {
    /// Plays part of an audio file.
    Audio(AudioClip),
    /// Contains notes.
    Midi(MidiClip),
}

impl Clip {
    /// The clip's id.
    pub fn id(&self) -> ClipId {
        match self {
            Clip::Audio(c) => c.id,
            Clip::Midi(c) => c.id,
        }
    }

    /// Start position on the timeline.
    pub fn start(&self) -> Tick {
        match self {
            Clip::Audio(c) => c.start,
            Clip::Midi(c) => c.start,
        }
    }

    /// Length on the timeline.
    pub fn length(&self) -> Tick {
        match self {
            Clip::Audio(c) => c.length,
            Clip::Midi(c) => c.length,
        }
    }

    /// End position on the timeline (exclusive).
    pub fn end(&self) -> Tick {
        Tick(self.start().0 + self.length().0)
    }

    /// The group of linked clips it belongs to (see [`crate::links`]).
    pub fn link(&self) -> Option<LinkId> {
        match self {
            Clip::Audio(c) => c.link,
            Clip::Midi(c) => c.link,
        }
    }

    /// Puts the clip into a group of linked clips, or makes it independent.
    pub fn set_link(&mut self, link: Option<LinkId>) {
        match self {
            Clip::Audio(c) => c.link = link,
            Clip::Midi(c) => c.link = link,
        }
    }

    /// Gives the clip a new id (for duplicates) and makes it independent.
    pub fn set_id(&mut self, id: ClipId) {
        self.set_link(None);
        match self {
            Clip::Audio(c) => c.id = id,
            Clip::Midi(c) => c.id = id,
        }
    }

    /// Moves the clip to `start`.
    pub fn set_start(&mut self, start: Tick) {
        match self {
            Clip::Audio(c) => c.start = start,
            Clip::Midi(c) => c.start = start,
        }
    }
}

/// Audio clip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioClip {
    /// Unique id.
    pub id: ClipId,
    /// Which audio file.
    pub asset: AssetId,
    /// Timeline start.
    pub start: Tick,
    /// Length on the timeline.
    pub length: Tick,
    /// Where in the file playback starts.
    pub source_offset: SamplePos,
    /// Clip volume in dB.
    pub gain_db: f32,
    /// Fade-in length.
    pub fade_in: Tick,
    /// Fade-out length.
    pub fade_out: Tick,
    /// Envelope: time after the fade-in in which the level falls to `sustain_db`.
    #[serde(skip_serializing_if = "is_zero_tick")]
    pub decay: Tick,
    /// Envelope: level (dB, ≤ 0) held after the decay. 0 = no envelope.
    #[serde(skip_serializing_if = "is_zero_f32")]
    pub sustain_db: f32,
    /// Muted clips are shown but not played (older recording takes).
    pub muted: bool,
    /// Follow the song tempo (time-stretched, pitch kept). `None` plays the file as is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warp: Option<Warp>,
    /// Clips with the same link share their content (see [`crate::links`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<LinkId>,
}

fn is_zero_tick(t: &Tick) -> bool {
    t.0 == 0
}

fn is_zero_f32(v: &f32) -> bool {
    *v == 0.0
}

impl AudioClip {
    /// Seconds of the file that play between the clip start and timeline `tick`: real
    /// time on the tempo map, or beats at the file's own tempo for a warped clip.
    pub fn source_secs(&self, tempo: &TempoMap, tick: f64) -> f64 {
        let start = self.start.0 as f64;
        match &self.warp {
            Some(w) => w.secs_at(tick - start),
            None => tempo.tick_to_seconds(tick) - tempo.tick_to_seconds(start),
        }
    }

    /// Timeline tick at which `secs` seconds of the file (after the clip start) play;
    /// the inverse of [`AudioClip::source_secs`].
    pub fn tick_at_source_secs(&self, tempo: &TempoMap, secs: f64) -> f64 {
        let start = self.start.0 as f64;
        match &self.warp {
            Some(w) => start + w.tick_at(secs),
            None => tempo.seconds_to_tick(tempo.tick_to_seconds(start) + secs),
        }
    }
}

impl Default for AudioClip {
    fn default() -> Self {
        Self {
            id: ClipId(0),
            asset: AssetId(0),
            start: Tick(0),
            length: Tick(0),
            source_offset: SamplePos(0),
            gain_db: 0.0,
            fade_in: Tick(0),
            fade_out: Tick(0),
            decay: Tick(0),
            sustain_db: 0.0,
            muted: false,
            warp: None,
            link: None,
        }
    }
}

/// MIDI clip.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MidiClip {
    /// Unique id.
    pub id: ClipId,
    /// Timeline start.
    pub start: Tick,
    /// Length on the timeline.
    pub length: Tick,
    /// Notes (start relative to the clip).
    pub notes: Vec<Note>,
    /// Controller changes (position relative to the clip).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cc: Vec<CcEvent>,
    /// The notes follow the chord lane by these settings (see [`crate::accompany`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accompany: Option<crate::accompany::Accompany>,
    /// Clips with the same link share their content (see [`crate::links`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<LinkId>,
}

/// A MIDI controller change inside a clip (mod wheel, sustain pedal, …).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CcEvent {
    /// Position relative to the clip start.
    pub tick: Tick,
    /// Controller number 0..127.
    pub controller: u8,
    /// Value 0..127.
    pub value: u8,
    /// MIDI channel 0..15.
    pub channel: u8,
}

/// A MIDI note.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    /// Key 0..127.
    pub pitch: u8,
    /// Velocity 1..127.
    pub velocity: u8,
    /// Start relative to the clip.
    pub start: Tick,
    /// Length.
    pub length: Tick,
    /// MIDI channel 0..15.
    pub channel: u8,
    /// What is sung on it.
    #[serde(default, skip_serializing_if = "Syllable::is_empty")]
    pub lyric: Syllable,
    /// How its pitch moves (slides, bends, vibrato).
    #[serde(default, skip_serializing_if = "NoteBend::is_empty")]
    pub bend: NoteBend,
    /// How often it is left out when the song plays (percent; 0 = always played).
    #[serde(default, skip_serializing_if = "never_skipped")]
    pub skip: u8,
    /// Its own pan and filter.
    #[serde(default, skip_serializing_if = "NoteShade::is_plain")]
    pub shade: NoteShade,
}

fn never_skipped(skip: &u8) -> bool {
    *skip == 0
}

impl Note {
    /// Ends the note after `len` ticks at the latest; its pitch moves as before until then.
    pub fn cut(&mut self, len: Tick) {
        if len.0 < self.length.0 {
            let part = len.0.max(0) as f32 / self.length.0.max(1) as f32;
            self.bend = self.bend.part(0.0, part);
            self.length = len;
        }
    }
}

/// An audio file in the project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asset {
    /// Unique id.
    pub id: AssetId,
    /// Path relative to the project folder (e.g. `audio/kick.wav`).
    pub file: String,
}

/// A named position.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marker {
    /// Unique id.
    pub id: MarkerId,
    /// Position.
    pub tick: Tick,
    /// Label.
    pub name: String,
}
