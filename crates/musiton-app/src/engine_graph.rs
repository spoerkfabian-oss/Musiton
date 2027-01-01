//! Builds the engine graph from the project and keeps mixer parameters in sync.
//!
//! Structure (clips, routing, sends) → graph rebuild. Fader, pan, mute/solo and send
//! levels → `SetParam` commands, so playing sounds are never interrupted by mixer moves.

use std::collections::HashMap;
use std::sync::Arc;

use musiton_core::ids::{ParamId, TrackId};
use musiton_core::units::db_to_gain;
use musiton_core::Tick;
use musiton_engine::graph::{CompiledGraph, GraphBuilder, GraphError, NodeIdx};
use musiton_engine::midi_fx::{midi_fx_param, MIDI_FX_BYPASS};
use musiton_engine::nodes::{
    band_output, Analyzer, AudioInput, BandSplit, ClipPlayer, FxSlot, LatencyDelay, Meter,
    Metronome, MidiCc, MidiNote, MidiNotes, MidiTrack, Mix, PathMix, PlayerClip, RecChunk, RecMidi,
    Recorder, SendGain, Strip, FX_BYPASS, MIDI_TRACK_LIVE, STRIP_AUDIBLE, STRIP_GAIN, STRIP_PAN,
};
use musiton_project::{Clip, InputRoute, OutputRoute, Project, RecordSetup, SampleZone, TrackKind};

use crate::assets::AssetStore;

/// The parts of a project that need a graph rebuild when they change.
#[derive(Debug, Clone, PartialEq)]
pub struct Structure {
    tracks: Vec<TrackStructure>,
    input_channels: usize,
}

/// Rebuild-relevant parts of one track: id, kind, output, sends (target, pre-fader),
/// audio clips, record setup, instrument (type, samples), effects, MIDI effects (id, type),
/// the rendering a frozen track plays. MIDI notes, parameter values and bypass switches are
/// sent to the running graph instead.
type TrackStructure = (
    TrackId,
    TrackKind,
    OutputRoute,
    Vec<(TrackId, bool)>,
    Vec<Clip>,
    RecordSetup,
    Option<(String, Vec<SampleZone>)>,
    Vec<EffectStructure>,
    Vec<(musiton_core::ids::DeviceId, String)>,
    Option<musiton_core::ids::AssetId>,
);

/// Rebuild-relevant parts of one effect: id, type, sidechain, the values of the parameters
/// that only count when it is made, its recording, the slots of its parallel paths, the
/// path it is in.
type EffectStructure = (
    musiton_core::ids::DeviceId,
    String,
    Option<TrackId>,
    Vec<Option<f32>>,
    Vec<SampleZone>,
    Vec<u8>,
    Option<musiton_project::PathRef>,
);

fn effect_structure(d: &musiton_project::DeviceSlot) -> EffectStructure {
    let fixed = musiton_devices::fixed_params(d.type_id());
    (
        d.id,
        d.type_id().to_owned(),
        d.sidechain,
        fixed.iter().map(|&id| d.param(id)).collect(),
        d.samples().to_vec(),
        d.paths.iter().map(|p| p.slot).collect(),
        d.path,
    )
}

/// The effect devices of a track (everything after the instrument).
fn effects_of(t: &musiton_project::Track) -> &[musiton_project::DeviceSlot] {
    let skip = usize::from(t.kind == TrackKind::Instrument && !t.devices.is_empty());
    t.devices.get(skip..).unwrap_or(&[])
}

/// Parameter values of an effect device (settings over defaults) plus its bypass state.
fn effect_params(d: &musiton_project::DeviceSlot) -> Vec<(u64, f32)> {
    let mut out: Vec<(u64, f32)> = musiton_devices::effect_type(d.type_id())
        .map(|info| {
            info.params
                .iter()
                .map(|p| (p.id.0, d.param(p.id.0).unwrap_or(p.default)))
                .collect()
        })
        .unwrap_or_default();
    // The sidechain switch follows whether a source track is chosen.
    if let Some(sw) = musiton_devices::effect_type(d.type_id()).and_then(|t| t.sidechain_param) {
        let on = if d.sidechain.is_some() { 1.0 } else { 0.0 };
        match out.iter_mut().find(|(id, _)| *id == sw) {
            Some(p) => p.1 = on,
            None => out.push((sw, on)),
        }
    }
    out.push((FX_BYPASS.0, if d.bypass { 1.0 } else { 0.0 }));
    out
}

/// The MIDI effects a track plays through (instrument tracks only).
fn midi_effects_of(t: &musiton_project::Track) -> &[musiton_project::DeviceSlot] {
    if t.kind == TrackKind::Instrument {
        &t.midi_effects
    } else {
        &[]
    }
}

/// Parameter values of a MIDI effect (settings over defaults) plus its bypass switch, as
/// the effect's own ids (see [`midi_fx_param`] for the ids the `MidiTrack` node uses).
fn midi_effect_params(d: &musiton_project::DeviceSlot) -> Vec<(u64, f32)> {
    let mut out: Vec<(u64, f32)> = musiton_devices::midi_effect_type(d.type_id())
        .map(|info| {
            info.params
                .iter()
                .map(|p| (p.id.0, d.param(p.id.0).unwrap_or(p.default)))
                .collect()
        })
        .unwrap_or_default();
    out.push((MIDI_FX_BYPASS, if d.bypass { 1.0 } else { 0.0 }));
    out
}

/// Type id and samples of a track's instrument (instrument tracks only).
fn instrument_of(t: &musiton_project::Track) -> Option<(String, Vec<SampleZone>)> {
    (t.kind == TrackKind::Instrument).then(|| match t.devices.first() {
        Some(d) => (d.type_id().to_owned(), d.samples().to_vec()),
        None => (musiton_devices::POLYSYNTH.to_owned(), Vec::new()),
    })
}

/// The instrument's parameter values: device settings over type defaults.
fn instrument_params(t: &musiton_project::Track) -> Vec<(u64, f32)> {
    let Some((type_id, _)) = instrument_of(t) else {
        return Vec::new();
    };
    let Some(info) = musiton_devices::instrument_type(&type_id) else {
        return Vec::new();
    };
    let device = t.devices.first();
    info.params
        .iter()
        .map(|p| {
            (
                p.id.0,
                device.and_then(|d| d.param(p.id.0)).unwrap_or(p.default),
            )
        })
        .collect()
}

/// Notes and controller changes of every instrument track (what its `MidiTrack` node
/// should play).
pub fn all_notes(project: &Project) -> HashMap<TrackId, MidiNotes> {
    project
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Instrument)
        .map(|t| (t.id, midi_data(t)))
        .collect()
}

/// Extracts the rebuild-relevant parts of `project` (and the number of input channels).
pub fn structure(project: &Project, input_channels: usize) -> Structure {
    Structure {
        tracks: project
            .tracks
            .iter()
            .map(|t| {
                let sends = t
                    .strip
                    .sends
                    .iter()
                    .map(|s| (s.target, s.pre_fader))
                    .collect();
                let audio_clips = t
                    .clips
                    .iter()
                    .filter(|c| matches!(c, Clip::Audio(_)))
                    .cloned()
                    .map(|mut c| {
                        // Cannot be heard.
                        c.set_link(None);
                        c
                    })
                    .collect();
                (
                    t.id,
                    t.kind,
                    t.output,
                    sends,
                    audio_clips,
                    t.record,
                    instrument_of(t),
                    effects_of(t).iter().map(effect_structure).collect(),
                    midi_effects_of(t)
                        .iter()
                        .map(|d| (d.id, d.type_id().to_owned()))
                        .collect(),
                    t.plays_frozen(project).map(|f| f.asset),
                )
            })
            .collect(),
        input_channels,
    }
}

/// A parameter in the running graph: (node, parameter) → value.
pub type ParamKey = (NodeIdx, ParamId);

/// Capacity of each recording ring (chunks of 256 frames ≈ 5 s at 48 kHz).
const RECORD_RING_CHUNKS: usize = 1024;

/// The disk side of an armed track's recorder.
pub struct RecordTap {
    /// Which track.
    pub track: TrackId,
    /// Chunks from the recorder node.
    pub rx: rtrb::Consumer<RecChunk>,
    /// 1 = mono, 2 = stereo.
    pub channels: u16,
}

/// A built graph plus where its mixer parameters and meters are.
pub struct BuiltGraph {
    /// The graph, ready to send to the engine.
    pub graph: CompiledGraph,
    /// Where the mixer parameters and meters of this graph are.
    pub info: GraphInfo,
    /// One tap per armed track (empty when nothing is armed or there is no input).
    pub record_taps: Vec<RecordTap>,
    /// Recorded live MIDI of each armed instrument track.
    pub midi_taps: Vec<(TrackId, rtrb::Consumer<RecMidi>)>,
    /// Chunks the disk thread could not take in time.
    pub record_dropped: Arc<std::sync::atomic::AtomicU64>,
    /// How many frames late the sound leaves the graph (look-ahead of devices).
    pub latency: u32,
}

/// Parameter names of loaded plugin devices: (plugin parameter id, name).
pub type PluginParams = HashMap<musiton_core::ids::DeviceId, Vec<(u32, String)>>;

/// The loaded plugin instances a graph can use.
#[derive(Clone, Default)]
pub struct PluginNodes {
    /// Node makers per plugin device.
    pub sources: HashMap<musiton_core::ids::DeviceId, musiton_plugin_host::NodeSource>,
    /// Their parameters (for automation).
    pub params: PluginParams,
}

impl PluginNodes {
    /// A node for plugin device `id`, if it is loaded.
    fn node(
        &self,
        id: musiton_core::ids::DeviceId,
    ) -> Option<Box<dyn musiton_engine::node::AudioNode>> {
        Some(self.sources.get(&id)?.node())
    }
}

/// Mixer nodes and meters of a built graph.
#[derive(Default)]
pub struct GraphInfo {
    /// Strip node per track (`None` = master).
    strips: HashMap<Option<TrackId>, NodeIdx>,
    /// Send node per (track, send index).
    sends: HashMap<(TrackId, usize), NodeIdx>,
    /// Level meters per track (`None` = master).
    pub meters: HashMap<Option<TrackId>, Arc<Meter>>,
    /// MIDI track node per instrument track.
    midi: HashMap<TrackId, NodeIdx>,
    /// Effect slot node per effect device.
    fx: HashMap<musiton_core::ids::DeviceId, NodeIdx>,
    /// Band split node per parallel device that has one (its mixer is in `fx`).
    splits: HashMap<musiton_core::ids::DeviceId, NodeIdx>,
    /// `MidiTrack` node and chain slot per MIDI effect.
    midi_fx: MidiFxMap,
    /// Spectrum taps of EQ devices.
    pub analyzers: HashMap<musiton_core::ids::DeviceId, Arc<Analyzer>>,
    /// Parameters of the plugin devices.
    plugin_params: PluginParams,
    /// Whose work each node does, by [`NodeIdx`].
    pub owners: Vec<Owner>,
    /// What each node costs.
    pub loads: Arc<musiton_engine::load::NodeLoads>,
}

/// The track (`None` = master) and the device (`None` = the track itself) a node works for.
pub type Owner = (Option<TrackId>, Option<musiton_core::ids::DeviceId>);

/// Where each MIDI effect runs: its track's `MidiTrack` node and its slot in the chain.
type MidiFxMap = HashMap<musiton_core::ids::DeviceId, (NodeIdx, usize)>;

/// Mixer parameter values of `project` for the nodes of `info`.
fn params(project: &Project, info: &GraphInfo, live: Option<TrackId>) -> HashMap<ParamKey, f32> {
    let GraphInfo {
        strips,
        sends,
        midi,
        fx,
        splits,
        midi_fx,
        ..
    } = info;
    let mut out = HashMap::new();
    for t in &project.tracks {
        for d in effects_of(t) {
            // A parallel device is two nodes; each takes the parameters it knows.
            for &node in fx.get(&d.id).into_iter().chain(splits.get(&d.id)) {
                for (id, v) in effect_params(d) {
                    out.insert((node, ParamId(id)), v);
                }
            }
        }
        for d in midi_effects_of(t) {
            if let Some(&(node, slot)) = midi_fx.get(&d.id) {
                for (id, v) in midi_effect_params(d) {
                    out.insert((node, midi_fx_param(slot, id)), v);
                }
            }
        }
    }
    for (track, node) in midi {
        out.insert(
            (*node, MIDI_TRACK_LIVE),
            if live == Some(*track) { 1.0 } else { 0.0 },
        );
        // The instrument's knobs, so changes are heard right away (not only after the
        // graph is rebuilt).
        if let Some(t) = project.track(*track) {
            for (id, v) in instrument_params(t) {
                out.insert((*node, ParamId(id)), v);
            }
        }
    }
    let mut strip = |node: NodeIdx, s: &musiton_project::ChannelStrip, audible: bool| {
        out.insert((node, STRIP_GAIN), db_to_gain(s.gain_db));
        out.insert((node, STRIP_PAN), s.pan);
        out.insert((node, STRIP_AUDIBLE), if audible { 1.0 } else { 0.0 });
    };
    if let Some(&n) = strips.get(&None) {
        strip(n, &project.master, !project.master.mute);
    }
    for t in &project.tracks {
        if let Some(&n) = strips.get(&Some(t.id)) {
            strip(n, &t.strip, project.audible(t.id));
        }
    }
    for t in &project.tracks {
        for (i, s) in t.strip.sends.iter().enumerate() {
            if let Some(&n) = sends.get(&(t.id, i)) {
                out.insert((n, ParamId(0)), db_to_gain(s.level_db));
            }
        }
    }
    out
}

use musiton_project::ModKind;
pub use musiton_project::{PAN_PARAM, VOLUME_PARAM};

/// The static (unautomated) setting of `target` on track `t`, normalized 0..1.
pub fn static_value(
    t: &musiton_project::Track,
    target: musiton_project::ParamTarget,
    plugin_params: &PluginParams,
) -> f32 {
    use musiton_project::ParamTarget;
    match target {
        ParamTarget::Volume => VOLUME_PARAM.to_normalized(t.strip.gain_db),
        ParamTarget::Pan => PAN_PARAM.to_normalized(t.strip.pan),
        ParamTarget::Device { device, param } => {
            let info = automation_targets(t, plugin_params)
                .into_iter()
                .find(|(x, _, _)| *x == target)
                .map(|(_, _, i)| i);
            let value = t.device(device).and_then(|d| d.param(param));
            info.map_or(0.0, |i| i.to_normalized(value.unwrap_or(i.default)))
        }
    }
}

/// Everything a track's lanes can automate: (target, display name, parameter scale).
pub fn automation_targets(
    t: &musiton_project::Track,
    plugin_params: &PluginParams,
) -> Vec<(
    musiton_project::ParamTarget,
    String,
    musiton_core::params::ParamInfo,
)> {
    use musiton_project::ParamTarget;
    let mut out = vec![
        (ParamTarget::Volume, "Volume".to_owned(), VOLUME_PARAM),
        (ParamTarget::Pan, "Pan".to_owned(), PAN_PARAM),
    ];
    // MIDI effects first: they come before the instrument in the signal flow.
    for d in midi_effects_of(t) {
        let Some(info) = musiton_devices::midi_effect_type(d.type_id()) else {
            continue;
        };
        for p in info.params {
            out.push((
                ParamTarget::Device {
                    device: d.id,
                    param: p.id.0,
                },
                format!("{}: {}", info.name, p.name),
                *p,
            ));
        }
    }
    for (i, d) in t.devices.iter().enumerate() {
        if let musiton_project::DeviceKind::Plugin { name, .. } = &d.kind {
            // Plugin parameters are 0..1.
            for (id, pname) in plugin_params.get(&d.id).into_iter().flatten() {
                out.push((
                    ParamTarget::Device {
                        device: d.id,
                        param: u64::from(*id),
                    },
                    format!("{name}: {pname}"),
                    musiton_core::params::ParamInfo::new(u64::from(*id), "", 0.0, 1.0, 0.0),
                ));
            }
            continue;
        }
        let instrument = i == 0 && t.kind == TrackKind::Instrument;
        let (name, params): (&str, &[musiton_core::params::ParamInfo]) = if instrument {
            musiton_devices::instrument_type(d.type_id()).map_or(("?", &[]), |x| (x.name, x.params))
        } else {
            musiton_devices::effect_type(d.type_id()).map_or(("?", &[]), |x| (x.name, x.params))
        };
        let fixed = musiton_devices::fixed_params(d.type_id());
        for p in params.iter().filter(|p| !fixed.contains(&p.id.0)) {
            let Some(label) = d.param_label(p) else {
                continue;
            };
            out.push((
                ParamTarget::Device {
                    device: d.id,
                    param: p.id.0,
                },
                format!("{name}: {label}"),
                *p,
            ));
        }
    }
    out
}

impl GraphInfo {
    /// Node and parameter that `target` of `track` controls, with its scale and whether
    /// the node expects a linear gain for a dB value.
    pub fn resolve(
        &self,
        project: &Project,
        track: TrackId,
        target: musiton_project::ParamTarget,
    ) -> Option<(NodeIdx, ParamId, musiton_core::params::ParamInfo, bool)> {
        use musiton_project::ParamTarget;
        let t = project.track(track)?;
        match target {
            ParamTarget::Volume => Some((
                *self.strips.get(&Some(track))?,
                STRIP_GAIN,
                VOLUME_PARAM,
                true,
            )),
            ParamTarget::Pan => {
                Some((*self.strips.get(&Some(track))?, STRIP_PAN, PAN_PARAM, false))
            }
            ParamTarget::Device { device, param } => {
                let info = automation_targets(t, &self.plugin_params)
                    .into_iter()
                    .find(|(x, _, _)| *x == target)
                    .map(|(_, _, i)| i)?;
                if let Some(&(node, slot)) = self.midi_fx.get(&device) {
                    return Some((node, midi_fx_param(slot, param), info, false));
                }
                let is_instrument = t.kind == TrackKind::Instrument
                    && t.devices.first().is_some_and(|d| d.id == device);
                use musiton_core::parallel::id::slot_of;
                let split = self
                    .splits
                    .get(&device)
                    .filter(|_| slot_of(param).is_none());
                let node = if is_instrument {
                    self.midi.get(&track)?
                } else {
                    split.or_else(|| self.fx.get(&device))?
                };
                Some((*node, ParamId(param), info, false))
            }
        }
    }

    /// Engine automation for all lanes that play back, except those in `skip`
    /// (lanes being recorded right now), and the modulation of every modulator.
    pub fn automation(
        &self,
        project: &Project,
        skip: &[(TrackId, musiton_project::ParamTarget)],
    ) -> musiton_engine::automation::Automation {
        use musiton_engine::automation::{ModRoute, ModSource};
        let mut auto = musiton_engine::automation::Automation::default();
        for t in &project.tracks {
            let first_lane = auto.lanes.len();
            let mut lane_of: Vec<musiton_project::ParamTarget> = Vec::new();
            for lane in &t.automation {
                if lane.mode == musiton_project::AutoMode::Off
                    || lane.points.is_empty()
                    || skip.contains(&(t.id, lane.target))
                {
                    continue;
                }
                if let Some((node, param, info, db_to_gain)) =
                    self.resolve(project, t.id, lane.target)
                {
                    lane_of.push(lane.target);
                    auto.lanes.push(musiton_engine::automation::AutoLane {
                        node,
                        param,
                        info,
                        db_to_gain,
                        points: lane
                            .points
                            .iter()
                            .map(|p| (p.tick.0 as f64, p.value, p.curve))
                            .collect(),
                    });
                }
            }
            if t.modulators.iter().all(|m| m.targets.is_empty()) {
                continue;
            }
            let notes = t.note_spans();
            let mut routes: Vec<(musiton_project::ParamTarget, ModRoute)> = Vec::new();
            for m in &t.modulators {
                if m.targets.is_empty() {
                    continue;
                }
                let source = auto.sources.len();
                auto.sources.push(match m.kind {
                    ModKind::Lfo { shape, rate, phase } => ModSource::Lfo { shape, rate, phase },
                    ModKind::Envelope(adsr) => ModSource::Envelope {
                        adsr,
                        notes: notes.clone(),
                    },
                    ModKind::Macro { value } => ModSource::Macro(value),
                });
                for x in &m.targets {
                    if let Some((_, r)) = routes.iter_mut().find(|(tg, _)| *tg == x.target) {
                        r.sources.push((source, x.amount));
                        continue;
                    }
                    let Some((node, param, info, db_to_gain)) =
                        self.resolve(project, t.id, x.target)
                    else {
                        continue;
                    };
                    routes.push((
                        x.target,
                        ModRoute {
                            node,
                            param,
                            info,
                            db_to_gain,
                            base: static_value(t, x.target, &self.plugin_params),
                            lane: lane_of
                                .iter()
                                .position(|l| *l == x.target)
                                .map(|i| first_lane + i),
                            sources: vec![(source, x.amount)],
                        },
                    ));
                }
            }
            auto.routes.extend(routes.into_iter().map(|(_, r)| r));
        }
        auto
    }

    /// The `MidiTrack` node of an instrument track.
    pub fn midi_node(&self, track: TrackId) -> Option<NodeIdx> {
        self.midi.get(&track).copied()
    }

    /// Current parameter values for this graph's nodes; `live` receives the live MIDI.
    pub fn params(&self, project: &Project, live: Option<TrackId>) -> HashMap<ParamKey, f32> {
        params(project, self, live)
    }
}

/// How the clip player plays `a` at `rate`: a warped clip plays its time-stretched
/// rendering 1:1 from its start and is silent (`None`) until that rendering is ready.
pub fn player_clip(
    a: &musiton_project::AudioClip,
    tempo: &musiton_core::TempoMap,
    assets: &AssetStore,
    rate: u32,
) -> Option<PlayerClip> {
    let (audio, source_offset) = if a.warp.is_some() {
        (assets.warped(crate::warp::key(a, tempo, rate))?, 0)
    } else {
        // `source_offset` counts frames of the original file; the copy converted to the
        // device rate has other frame numbers.
        let audio = assets.audio_at(a.asset, rate)?;
        let original = assets
            .original(a.asset)
            .map_or(audio.sample_rate, |o| o.sample_rate)
            .max(1);
        let offset = if audio.sample_rate == original {
            a.source_offset.0
        } else {
            (a.source_offset.0 as f64 * f64::from(audio.sample_rate) / f64::from(original)).round()
                as u64
        };
        (audio, offset)
    };
    Some(PlayerClip {
        start: a.start,
        end: Tick(a.start.0 + a.length.0),
        source_offset,
        gain: db_to_gain(a.gain_db),
        fade_in: a.fade_in,
        fade_out: a.fade_out,
        decay: a.decay,
        sustain: db_to_gain(a.sustain_db.min(0.0)),
        audio: audio.clone(),
    })
}

/// Builds: track sources → strips → buses/master → master strip → output (+ metronome).
/// `input_channels` is the number of channels of the input device (0 = no input).
pub fn build(
    project: &Project,
    assets: &AssetStore,
    plugins: &PluginNodes,
    sample_rate: f32,
    max_block: usize,
    input_channels: usize,
) -> Result<BuiltGraph, GraphError> {
    let mut b = GraphBuilder::new();
    let mut record_taps = Vec::new();
    let mut midi_taps = Vec::new();
    let mut midi = HashMap::new();
    let mut midi_fx = HashMap::new();
    let mut effects = EffectNodes::default();
    let record_dropped = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let mut strips = HashMap::new();
    let mut sends = HashMap::new();
    let mut meters = HashMap::new();

    let out = b.add(Box::new(Mix::new(2)));
    // The metronome is connected at the end, delayed like the music (see below).
    let metro = b.add(Box::new(Metronome::new()));

    let master_in = b.add(Box::new(Mix::new(2)));
    let master_meter = Arc::new(Meter::default());
    let m = &project.master;
    let master = b.add(Box::new(Strip::new(
        db_to_gain(m.gain_db),
        m.pan,
        !m.mute,
        master_meter.clone(),
    )));
    stereo(&mut b, master_in, 0, master)?;
    stereo(&mut b, master, 0, out)?;
    strips.insert(None, master);
    let mut owners: Vec<Owner> = vec![(None, None); b.len() as usize];
    meters.insert(None, master_meter);

    // Pass 1: an input node and a strip per track.
    let mut inputs = HashMap::new();
    let mut track_strips = HashMap::new();
    // Processing latency of each track's instrument and effects, in frames.
    let mut chain_latency: HashMap<TrackId, u32> = HashMap::new();
    for t in project
        .tracks
        .iter()
        .filter(|t| t.kind != TrackKind::Folder)
    {
        let mut chain = 0u32;
        // Until the rendering is loaded, a frozen track plays its devices.
        let frozen = t
            .plays_frozen(project)
            .and_then(|f| assets.audio_at(f.asset, sample_rate as u32));
        let input = match t.kind {
            _ if frozen.is_some() => {
                let clips = frozen.map(|audio| PlayerClip {
                    start: Tick(0),
                    end: Tick(i64::MAX / 4),
                    source_offset: 0,
                    gain: 1.0,
                    fade_in: Tick(0),
                    fade_out: Tick(0),
                    decay: Tick(0),
                    sustain: 1.0,
                    audio: audio.clone(),
                });
                b.add(Box::new(ClipPlayer::new(clips.into_iter().collect())))
            }
            TrackKind::Audio => {
                let clips: Vec<PlayerClip> = t
                    .clips
                    .iter()
                    .filter_map(|c| match c {
                        Clip::Audio(a) if !a.muted => {
                            player_clip(a, &project.tempo, assets, sample_rate as u32)
                        }
                        _ => None,
                    })
                    .collect();
                b.add(Box::new(ClipPlayer::new(clips)))
            }
            TrackKind::Instrument => {
                let MidiNotes { notes, ccs, .. } = midi_data(t);
                // Every instrument track gets a tap: armed tracks record into it, and a
                // looper pad can capture from any track.
                let (tx, rx) = rtrb::RingBuffer::new(4096);
                midi_taps.push((t.id, rx));
                let rec = Some(tx);
                let (type_id, zones) = instrument_of(t).unwrap_or_default();
                let samples: Vec<(u8, Arc<musiton_core::audio::AudioData>)> = zones
                    .iter()
                    .filter_map(|z| {
                        Some((z.key, assets.audio_at(z.asset, sample_rate as u32)?.clone()))
                    })
                    .collect();
                let instrument = match t.devices.first().filter(|d| d.is_plugin()) {
                    // A plugin that is not loaded stays silent.
                    Some(d) => plugins.node(d.id).unwrap_or_else(|| Box::new(Mix::new(2))),
                    None => match t.devices.first().and_then(|d| d.sfz()) {
                        Some(path) if type_id == musiton_devices::SFZ => {
                            let loaded = assets
                                .sfz(path)
                                .map(|l| l.as_ref().clone())
                                .unwrap_or_default();
                            musiton_devices::create_sfz(
                                &instrument_params(t),
                                loaded.regions,
                                loaded.setup,
                            )
                        }
                        _ if type_id == musiton_devices::SAMPLER => {
                            let mapped: Vec<_> = zones
                                .iter()
                                .filter_map(|z| {
                                    let audio = assets.audio_at(z.asset, sample_rate as u32)?;
                                    let map = musiton_devices::sampler::ZoneMap {
                                        root: z.root_key,
                                        lo_key: z.lo_key,
                                        hi_key: z.hi_key,
                                        lo_vel: z.lo_vel,
                                        hi_vel: z.hi_vel,
                                        tune_cents: z.tune,
                                    };
                                    Some((z.key, map, audio.clone()))
                                })
                                .collect();
                            musiton_devices::create_sampler(&instrument_params(t), &mapped)
                        }
                        _ => musiton_devices::create_instrument(
                            &type_id,
                            &instrument_params(t),
                            &samples,
                        ),
                    },
                };
                let mut instrument = instrument;
                instrument.prepare(sample_rate, max_block);
                chain += instrument.latency();
                // MIDI effects of an unknown type (a newer Musiton's) are left out.
                let mut chain_fx = Vec::new();
                let mut slots = Vec::new();
                for d in midi_effects_of(t) {
                    // The bypass switch belongs to the chain slot, not to the effect.
                    let mut settings = midi_effect_params(d);
                    settings.retain(|(id, _)| *id != MIDI_FX_BYPASS);
                    let Some(mut effect) =
                        musiton_devices::create_midi_effect(d.type_id(), &settings)
                    else {
                        continue;
                    };
                    effect.prepare(sample_rate);
                    slots.push((d.id, chain_fx.len()));
                    chain_fx.push((effect, d.bypass));
                }
                let node = b.add(Box::new(
                    MidiTrack::new(notes, instrument, rec)
                        .armed(t.record.armed)
                        .count_lost(record_dropped.clone())
                        .with_ccs(ccs)
                        .with_midi_fx(chain_fx),
                ));
                midi.insert(t.id, node);
                midi_fx.extend(slots.into_iter().map(|(id, slot)| (id, (node, slot))));
                node
            }
            _ => b.add(Box::new(Mix::new(2))),
        };
        // MIDI effects run inside the instrument's node.
        let played = t.devices.first().filter(|_| frozen.is_none());
        let played = played.filter(|_| t.kind == TrackKind::Instrument);
        owners.push((Some(t.id), played.map(|d| d.id)));
        let meter = Arc::new(Meter::default());
        let s = &t.strip;
        let strip = b.add(Box::new(Strip::new(
            db_to_gain(s.gain_db),
            s.pan,
            project.audible(t.id),
            meter.clone(),
        )));
        // Source (and live input) → head → effects → strip.
        let head = if t.kind == TrackKind::Bus {
            input
        } else {
            let head = b.add(Box::new(Mix::new(2)));
            stereo(&mut b, input, 0, head)?;
            head
        };
        let devices = if frozen.is_some() { &[] } else { effects_of(t) };
        let builder = ChainBuilder {
            devices,
            track: t.id,
            assets,
            plugins,
            sample_rate,
            max_block,
        };
        let (last, chain) = builder.add(&mut b, &mut effects, None, (head, chain))?;
        stereo(&mut b, last, 0, strip)?;
        chain_latency.insert(t.id, chain);
        if t.kind == TrackKind::Audio && input_channels > 0 {
            let rec = t.record;
            let (left, right, channels) = match rec.input {
                InputRoute::Mono(c) => (usize::from(c), None, 1),
                InputRoute::Stereo(c) => (usize::from(c), Some(usize::from(c) + 1), 2),
            };
            let valid = left < input_channels && right.is_none_or(|r| r < input_channels);
            if valid && (rec.armed || rec.monitor.active(rec.armed)) {
                let live = b.add(Box::new(AudioInput::new(left, right)));
                if rec.monitor.active(rec.armed) {
                    stereo(&mut b, live, 0, head)?;
                }
                if rec.armed {
                    let (tx, rx) = rtrb::RingBuffer::new(RECORD_RING_CHUNKS);
                    let recorder = b.add(Box::new(Recorder::new(tx, record_dropped.clone())));
                    stereo(&mut b, live, 0, recorder)?;
                    record_taps.push(RecordTap {
                        track: t.id,
                        rx,
                        channels,
                    });
                }
            }
        }
        owners.resize(b.len() as usize, (Some(t.id), None));
        // The devices inside a parallel one come before it: theirs are set last.
        for (device, nodes) in effects.nodes.drain(..).rev() {
            for owner in owners.get_mut(nodes).into_iter().flatten() {
                owner.1 = Some(device);
            }
        }
        inputs.insert(t.id, input);
        track_strips.insert(t.id, strip);
        strips.insert(Some(t.id), strip);
        meters.insert(Some(t.id), meter);
    }

    // Pass 2: outputs and sends (only to existing buses, never into a loop).
    let bus_input = |id: TrackId, from: TrackId| {
        let is_bus = project.track(id).is_some_and(|t| t.kind == TrackKind::Bus);
        (is_bus && id != from && !project.feeds(id, from))
            .then(|| inputs.get(&id).copied())
            .flatten()
    };
    let tracks: Vec<&musiton_project::Track> = project
        .tracks
        .iter()
        .filter(|t| t.kind != TrackKind::Folder && track_strips.contains_key(&t.id))
        .collect();
    // Where each track's signal goes: its output, then its sends (`None` = master).
    let dests = |t: &musiton_project::Track| -> Vec<Option<TrackId>> {
        let out = match t.output {
            OutputRoute::Bus(id) => bus_input(id, t.id).map(|_| id),
            OutputRoute::Master => None,
        };
        std::iter::once(out)
            .chain(
                t.strip
                    .sends
                    .iter()
                    .filter_map(|s| bus_input(s.target, t.id).map(|_| Some(s.target))),
            )
            .collect()
    };
    let (arrive, dest_latency) = track_latencies(&tracks, &chain_latency, &dests);
    // Connects a stereo pair, through a compensation delay of `delay` frames if needed.
    let link = |b: &mut GraphBuilder, from: NodeIdx, port: usize, to: NodeIdx, delay: u32| {
        if delay == 0 {
            return stereo(b, from, port, to);
        }
        let d = b.add(Box::new(LatencyDelay::new(delay)));
        stereo(b, from, port, d)?;
        stereo(b, d, 0, to)
    };
    for t in &tracks {
        let Some(&strip) = track_strips.get(&t.id) else {
            continue;
        };
        let late = arrive.get(&t.id).copied().unwrap_or(0);
        let wait = |d: Option<TrackId>| {
            dest_latency
                .get(&d)
                .copied()
                .unwrap_or(0)
                .saturating_sub(late)
        };
        let (dest, key) = match t.output {
            OutputRoute::Bus(id) => match bus_input(id, t.id) {
                Some(node) => (node, Some(id)),
                None => (master_in, None),
            },
            OutputRoute::Master => (master_in, None),
        };
        link(&mut b, strip, 0, dest, wait(key))?;
        for (i, s) in t.strip.sends.iter().enumerate() {
            let Some(dest) = bus_input(s.target, t.id) else {
                continue;
            };
            let send = b.add(Box::new(SendGain::new(db_to_gain(s.level_db))));
            stereo(&mut b, strip, if s.pre_fader { 2 } else { 0 }, send)?;
            link(&mut b, send, 0, dest, wait(Some(s.target)))?;
            sends.insert((t.id, i), send);
        }
        owners.resize(b.len() as usize, (Some(t.id), None));
    }
    // The click is delayed like everything that reaches the master.
    let total_latency = dest_latency.get(&None).copied().unwrap_or(0);
    if total_latency == 0 {
        b.connect(metro, 0, out, 0)?;
        b.connect(metro, 0, out, 1)?;
    } else {
        let d = b.add(Box::new(LatencyDelay::new(total_latency)));
        b.connect(metro, 0, d, 0)?;
        b.connect(metro, 0, d, 1)?;
        stereo(&mut b, d, 0, out)?;
    }

    connect_sidechains(&mut b, project, effects.sidechains, &track_strips, &arrive)?;

    b.set_output(out);
    owners.resize(b.len() as usize, (None, None));
    let graph = b.build(sample_rate, max_block)?;
    Ok(BuiltGraph {
        info: GraphInfo {
            strips,
            sends,
            meters,
            midi,
            fx: effects.fx,
            splits: effects.splits,
            midi_fx,
            analyzers: effects.analyzers,
            plugin_params: plugins.params.clone(),
            owners,
            loads: graph.loads(),
        },
        graph,
        record_taps,
        midi_taps,
        record_dropped,
        latency: total_latency,
    })
}

/// The effect nodes made so far.
#[derive(Default)]
struct EffectNodes {
    /// Slot node per effect; the mixer of a parallel device.
    fx: HashMap<musiton_core::ids::DeviceId, NodeIdx>,
    /// Band split per parallel device that needs one.
    splits: HashMap<musiton_core::ids::DeviceId, NodeIdx>,
    /// Spectrum taps.
    analyzers: HashMap<musiton_core::ids::DeviceId, Arc<Analyzer>>,
    /// Effects listening to another track: (effect node, its track, source track, how late
    /// its main input is).
    sidechains: Vec<(NodeIdx, TrackId, TrackId, u32)>,
    /// The nodes of each device of the track being built.
    nodes: Vec<(musiton_core::ids::DeviceId, std::ops::Range<usize>)>,
}

/// Turns the effects of one track into nodes.
struct ChainBuilder<'a> {
    devices: &'a [musiton_project::DeviceSlot],
    track: TrackId,
    assets: &'a AssetStore,
    plugins: &'a PluginNodes,
    sample_rate: f32,
    max_block: usize,
}

impl ChainBuilder<'_> {
    /// Adds the effects of `place` (`None` = the main chain) behind node `last`, whose sound
    /// is `late` frames late. Returns the end of the chain and how late it is there.
    fn add(
        &self,
        b: &mut GraphBuilder,
        out: &mut EffectNodes,
        place: Option<musiton_project::PathRef>,
        (mut last, mut late): (NodeIdx, u32),
    ) -> Result<(NodeIdx, u32), GraphError> {
        for i in musiton_project::parallel::chain_at(self.devices, place) {
            let Some(d) = self.devices.get(i) else {
                continue;
            };
            let first = b.len() as usize;
            (last, late) = if !d.is_parallel() {
                self.effect(b, out, d, (last, late))?
            } else if place.is_none() {
                self.paths(b, out, d, (last, late))?
            } else {
                (last, late)
            };
            out.nodes.push((d.id, first..b.len() as usize));
        }
        Ok((last, late))
    }

    /// Adds one effect.
    fn effect(
        &self,
        b: &mut GraphBuilder,
        out: &mut EffectNodes,
        d: &musiton_project::DeviceSlot,
        (last, late): (NodeIdx, u32),
    ) -> Result<(NodeIdx, u32), GraphError> {
        let (mut effect, analyzer) = if d.is_plugin() {
            // A plugin that is not loaded is left out (the signal passes by).
            match self.plugins.node(d.id) {
                Some(node) => (node, None),
                None => return Ok((last, late)),
            }
        } else {
            // Without its file a reverb adds nothing: another room would be a surprise.
            let recording = d.samples().first().map(|z| {
                let audio = self.assets.audio_at(z.asset, self.sample_rate as u32);
                audio.cloned().unwrap_or_else(|| {
                    Arc::new(musiton_core::audio::AudioData {
                        sample_rate: self.sample_rate as u32,
                        channels: Vec::new(),
                    })
                })
            });
            musiton_devices::create_effect_with(d.type_id(), &effect_params(d), recording)
        };
        let takes_sidechain = effect.num_inputs() >= 4;
        // Latency can depend on the rate (look-ahead): ask after preparing.
        effect.prepare(self.sample_rate, self.max_block);
        let latency = effect.latency();
        // Built-in effects that do not feed an analyzer themselves show their output's
        // spectrum.
        let mut slot = FxSlot::new(effect, d.bypass);
        let analyzer = match analyzer {
            None if !d.is_plugin() => {
                let tap = Analyzer::new();
                slot = slot.with_tap(tap.clone());
                Some(tap)
            }
            a => a,
        };
        let node = b.add(Box::new(slot));
        stereo(b, last, 0, node)?;
        if let (Some(src), true) = (d.sidechain, takes_sidechain) {
            // How late the main input is, for lining up the sidechain with it.
            out.sidechains.push((node, self.track, src, late));
        }
        out.fx.insert(d.id, node);
        if let Some(a) = analyzer {
            out.analyzers.insert(d.id, a);
        }
        Ok((node, late + latency))
    }

    /// Adds a parallel device: every path with its effects, delayed to the slowest one, and
    /// the mixer that adds them up.
    fn paths(
        &self,
        b: &mut GraphBuilder,
        out: &mut EffectNodes,
        d: &musiton_project::DeviceSlot,
        (last, late): (NodeIdx, u32),
    ) -> Result<(NodeIdx, u32), GraphError> {
        use musiton_core::parallel::id;
        use musiton_engine::node::AudioNode as _;
        let hears = |slot: u8| d.param(id::hears(slot)).unwrap_or(0.0).round().max(0.0) as usize;
        let params = effect_params(d);
        let mut source = |port: usize, b: &mut GraphBuilder| -> Result<_, GraphError> {
            // Without bands the sound goes in untouched.
            if d.paths.iter().all(|p| hears(p.slot) == 0) {
                return Ok((last, 0));
            }
            if let Some(&split) = out.splits.get(&d.id) {
                return Ok((split, port));
            }
            let mut split = BandSplit::default();
            for &(id, value) in &params {
                split.set_param(ParamId(id), value);
            }
            let split = b.add(Box::new(split));
            stereo(b, last, 0, split)?;
            out.splits.insert(d.id, split);
            Ok((split, port))
        };
        let mut heads = Vec::with_capacity(d.paths.len());
        for p in &d.paths {
            let (from, port) = source(band_output(hears(p.slot)), b)?;
            let head = b.add(Box::new(Mix::new(2)));
            stereo(b, from, port, head)?;
            heads.push((p.slot, head));
        }
        let mut ends = Vec::with_capacity(heads.len());
        for (slot, head) in heads {
            let place = Some(musiton_project::PathRef { device: d.id, slot });
            ends.push(self.add(b, out, place, (head, late))?);
        }
        let latest = ends.iter().map(|e| e.1).max().unwrap_or(late);
        let slots: Vec<u8> = d.paths.iter().map(|p| p.slot).collect();
        let mix = b.add(Box::new(PathMix::new(&slots, &params)));
        // The mixer's first pair is the sound from before, for the bypass.
        for (n, (end, at)) in std::iter::once((last, late)).chain(ends).enumerate() {
            let mut from = end;
            if at < latest {
                from = b.add(Box::new(LatencyDelay::new(latest - at)));
                stereo(b, end, 0, from)?;
            }
            b.connect(from, 0, mix, 2 * n)?;
            b.connect(from, 1, mix, 2 * n + 1)?;
        }
        out.fx.insert(d.id, mix);
        Ok((mix, latest))
    }
}

/// Sidechains: the source track's signal before its fader (strip outputs 2, 3) into the
/// effect's inputs 2, 3. Sources that would close a loop are left out. The source is
/// delayed to meet the effect's main input (`before` frames late) when that is later.
/// `sidechains` holds (effect node, its track, source track, before).
fn connect_sidechains(
    b: &mut GraphBuilder,
    project: &Project,
    sidechains: Vec<(NodeIdx, TrackId, TrackId, u32)>,
    track_strips: &HashMap<TrackId, NodeIdx>,
    arrive: &HashMap<TrackId, u32>,
) -> Result<(), GraphError> {
    for (node, target, src, before) in sidechains {
        let Some(&strip) = track_strips.get(&src) else {
            continue;
        };
        if !project.sidechain_ok(target, src) {
            continue;
        }
        let wait = before.saturating_sub(arrive.get(&src).copied().unwrap_or(0));
        if wait == 0 {
            b.connect(strip, 2, node, 2)?;
            b.connect(strip, 3, node, 3)?;
        } else {
            let d = b.add(Box::new(LatencyDelay::new(wait)));
            b.connect(strip, 2, d, 0)?;
            b.connect(strip, 3, d, 1)?;
            b.connect(d, 0, node, 2)?;
            b.connect(d, 1, node, 3)?;
        }
    }
    Ok(())
}

/// Delay compensation: how late each track's signal leaves its strip, and how late signals
/// arrive at each destination (`None` = master), given each track's own chain latency and
/// where its signal goes.
fn track_latencies(
    tracks: &[&musiton_project::Track],
    chain_latency: &HashMap<TrackId, u32>,
    dests: &dyn Fn(&musiton_project::Track) -> Vec<Option<TrackId>>,
) -> (HashMap<TrackId, u32>, HashMap<Option<TrackId>, u32>) {
    // A bus is as late as its latest source plus its own chain. Routing has no loops, so
    // as many passes as there are tracks settle every value.
    let mut arrive: HashMap<TrackId, u32> = tracks
        .iter()
        .map(|t| (t.id, chain_latency.get(&t.id).copied().unwrap_or(0)))
        .collect();
    for _ in 0..tracks.len() {
        let mut changed = false;
        for bus in tracks.iter().filter(|t| t.kind == TrackKind::Bus) {
            let input = tracks
                .iter()
                .filter(|src| dests(src).contains(&Some(bus.id)))
                .filter_map(|src| arrive.get(&src.id).copied())
                .max()
                .unwrap_or(0);
            let total = input + chain_latency.get(&bus.id).copied().unwrap_or(0);
            if arrive.insert(bus.id, total) != Some(total) {
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    // How late signals arrive at each destination: the latest of its sources.
    let mut dest_latency: HashMap<Option<TrackId>, u32> = HashMap::new();
    for t in tracks {
        let late = arrive.get(&t.id).copied().unwrap_or(0);
        for d in dests(t) {
            let e = dest_latency.entry(d).or_insert(0);
            *e = (*e).max(late);
        }
    }
    (arrive, dest_latency)
}

/// Controller number and value (0..1) of a clip's controller event. Pitch bend keeps its
/// number, and its stored centre 64 becomes exactly 0.5 (no bend).
fn clip_controller(controller: u8, value: u8) -> (u8, f32) {
    let value = value.min(127);
    if controller == musiton_engine::node::PITCH_BEND {
        let val = if value <= 64 {
            f32::from(value) / 128.0
        } else {
            0.5 + f32::from(value - 64) / 126.0
        };
        (controller, val)
    } else {
        (controller.min(127), f32::from(value) / 127.0)
    }
}

/// All notes and controller changes of a track's MIDI clips on the timeline, cut to
/// their clips.
fn midi_data(t: &musiton_project::Track) -> MidiNotes {
    let mut out = Vec::new();
    let mut ccs = Vec::new();
    for c in &t.clips {
        let Clip::Midi(m) = c else {
            continue;
        };
        let clip_end = m.start.0 + m.length.0;
        ccs.extend(
            m.cc.iter()
                .filter(|e| e.tick.0 >= 0 && e.tick.0 < m.length.0)
                .map(|e| {
                    let (cc, val) = clip_controller(e.controller, e.value);
                    MidiCc {
                        tick: Tick(m.start.0 + e.tick.0),
                        cc,
                        val,
                        ch: e.channel.min(15),
                    }
                }),
        );
        for n in &m.notes {
            let start = m.start.0 + n.start.0;
            let end = (start + n.length.0).min(clip_end);
            if n.start.0 < 0 || start >= clip_end || end <= start {
                continue;
            }
            let mut played = *n;
            played.cut(Tick(end - start));
            out.push(MidiNote {
                start: Tick(start),
                end: Tick(end),
                key: n.pitch.min(127),
                vel: f32::from(n.velocity.min(127)) / 127.0,
                ch: n.channel.min(15),
                bend: played.bend,
                skip: n.skip.min(100),
                shade: n.shade.clamped(),
            });
        }
    }
    ccs.sort_by_key(|c| c.tick);
    MidiNotes::new(out, ccs)
}

/// Connects output channels `first`, `first + 1` of `src` to inputs 0, 1 of `dst`.
fn stereo(
    b: &mut GraphBuilder,
    src: NodeIdx,
    first: usize,
    dst: NodeIdx,
) -> Result<(), GraphError> {
    b.connect(src, first, dst, 0)?;
    b.connect(src, first + 1, dst, 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_core::audio::AudioData;
    use musiton_core::ids::{AssetId, ClipId, TrackId};
    use musiton_core::{SamplePos, TempoMap, Tick, PPQ};
    use musiton_engine::{create, render_offline, EngineCommand};
    use musiton_project::{AudioClip, Track};

    fn clip(id: u64, asset: u64, start: i64, len: i64) -> Clip {
        Clip::Audio(AudioClip {
            id: ClipId(id),
            asset: AssetId(asset),
            start: Tick(start),
            length: Tick(len),
            source_offset: SamplePos(0),
            gain_db: 0.0,
            fade_in: Tick(0),
            fade_out: Tick(0),
            decay: Tick(0),
            sustain_db: 0.0,
            muted: false,
            warp: None,
            link: None,
        })
    }

    /// The load window adds up nodes by their owners: every device counts for itself, also
    /// inside a parallel device, and everything else for its track.
    #[test]
    fn every_node_has_an_owner_and_is_measured() {
        use musiton_core::ids::DeviceId;
        use musiton_project::{DeviceSlot, PathRef};
        let parallel = DeviceSlot::parallel(DeviceId(2));
        let slot = parallel.paths[0].slot;
        let track = TrackId(10);
        let project = Project {
            tracks: vec![Track {
                id: track,
                kind: TrackKind::Instrument,
                devices: vec![
                    DeviceSlot::builtin(DeviceId(1), musiton_devices::POLYSYNTH),
                    parallel,
                    DeviceSlot {
                        path: Some(PathRef {
                            device: DeviceId(2),
                            slot,
                        }),
                        ..DeviceSlot::builtin(DeviceId(3), "reverb")
                    },
                    DeviceSlot::builtin(DeviceId(4), "eq"),
                ],
                ..Track::default()
            }],
            ..Project::default()
        };
        let assets = AssetStore::default();
        let built = build(&project, &assets, &PluginNodes::default(), 48_000.0, 256, 0).unwrap();
        let (owners, loads) = (built.info.owners, built.info.loads);
        assert_eq!(owners.len(), loads.all().len());
        let nodes = |id: u64| {
            let of = (Some(track), Some(DeviceId(id)));
            owners.iter().filter(|o| **o == of).count()
        };
        // The parallel device: the start of its path and its mixer.
        assert_eq!([nodes(1), nodes(2), nodes(3), nodes(4)], [1, 2, 1, 1]);
        assert!(owners.contains(&(Some(track), None)) && owners.contains(&(None, None)));

        let (mut h, mut e) = create(48_000.0, 256);
        h.send(EngineCommand::SwapGraph(Box::new(built.graph)));
        render_offline(&mut e, 2_048, 2, 256);
        assert!(loads.all().iter().all(|n| *n == 0), "nobody looks");
        loads.measure(true);
        render_offline(&mut e, 2_048, 2, 256);
        assert!(loads.all().iter().all(|n| *n > 0), "{:?}", loads.all());
    }

    /// A loop-based arrangement: a "kick" on every beat of track 1, a "hat" on the
    /// off-beats of track 2, at 120 BPM. Every sample must land exactly where expected.
    #[test]
    fn arrangement_plays_back_sample_accurately() {
        let kick: Vec<f32> = (0..2_000).map(|i| 1.0 - i as f32 / 2_000.0).collect();
        let hat: Vec<f32> = (0..500)
            .map(|i| if i % 2 == 0 { 0.25 } else { -0.25 })
            .collect();
        let mut assets = AssetStore::default();
        assets.insert(
            AssetId(1),
            AudioData {
                sample_rate: 48_000,
                channels: vec![kick.clone()],
            },
        );
        assets.insert(
            AssetId(2),
            AudioData {
                sample_rate: 48_000,
                channels: vec![hat.clone(), hat.clone()],
            },
        );

        let mut project = Project {
            metronome: false,
            tempo: TempoMap::constant(120.0),
            ..Project::default()
        };
        let beat = PPQ;
        project.tracks.push(Track {
            id: TrackId(10),
            clips: (0..8)
                .map(|k| clip(100 + k, 1, k as i64 * beat, beat))
                .collect(),
            ..Track::default()
        });
        project.tracks.push(Track {
            id: TrackId(11),
            clips: (0..8)
                .map(|k| clip(200 + k, 2, k as i64 * beat + beat / 2, beat / 2))
                .collect(),
            ..Track::default()
        });

        let (mut h, mut e) = create(48_000.0, 512);
        let g = build(&project, &assets, &PluginNodes::default(), 48_000.0, 512, 0)
            .unwrap()
            .graph;
        h.send(EngineCommand::SwapGraph(Box::new(g)));
        render_offline(&mut e, 2_048, 2, 512); // graph fade-in while stopped
        h.send(EngineCommand::SetTempoMap(Box::new(project.tempo.clone())));
        h.send(EngineCommand::Play);
        let out = render_offline(&mut e, 8 * 24_000, 2, 333);

        let mut expected = vec![0.0_f32; 8 * 24_000];
        for k in 0..8 {
            for (i, s) in kick.iter().enumerate() {
                expected[k * 24_000 + i] += s;
            }
            for (i, s) in hat.iter().enumerate() {
                expected[k * 24_000 + 12_000 + i] += s;
            }
        }
        // Track and master strips are centred: −3 dB each.
        let g = 0.5_f32;
        for (i, f) in out.chunks(2).enumerate() {
            let e = expected[i] * g;
            assert!(
                (f[0] - e).abs() < 1e-6 && (f[1] - e).abs() < 1e-6,
                "sample {i}: {f:?} vs {e}"
            );
        }
        // Samples outside the clips are exactly silent.
        assert_eq!(out[2 * 23_999], 0.0);
    }

    #[test]
    fn muted_and_unsoloed_tracks_are_silent() {
        let mut assets = AssetStore::default();
        assets.insert(
            AssetId(1),
            AudioData {
                sample_rate: 48_000,
                channels: vec![vec![1.0; 1000]],
            },
        );
        let mut project = Project {
            metronome: false,
            ..Project::default()
        };
        for (id, mute, solo) in [(1, true, false), (2, false, false), (3, false, true)] {
            let mut t = Track {
                id: TrackId(id),
                clips: vec![clip(id, 1, 0, PPQ)],
                ..Track::default()
            };
            t.strip.mute = mute;
            t.strip.solo = solo;
            project.tracks.push(t);
        }
        let (mut h, mut e) = create(48_000.0, 256);
        h.send(EngineCommand::SwapGraph(Box::new(
            build(&project, &assets, &PluginNodes::default(), 48_000.0, 256, 0)
                .unwrap()
                .graph,
        )));
        render_offline(&mut e, 1024, 2, 256);
        h.send(EngineCommand::Play);
        let out = render_offline(&mut e, 100, 2, 100);
        // Only the soloed track plays: 1.0 through two centred strips (−3 dB each).
        assert!(
            out.iter().all(|&s| (s - 0.5).abs() < 1e-6),
            "{:?}",
            &out[..4]
        );
    }

    /// Two tracks play the same click; one has a limiter (look-ahead latency). With delay
    /// compensation both clicks reach the output at the same moment, and so does the
    /// metronome.
    #[test]
    fn latency_is_compensated_across_tracks() {
        let mut assets = AssetStore::default();
        let mut click = vec![0.0; 4800];
        click[0] = 0.1;
        assets.insert(
            AssetId(1),
            AudioData {
                sample_rate: 48_000,
                channels: vec![click],
            },
        );
        let mut project = Project {
            metronome: false,
            ..Project::default()
        };
        for id in [1, 2] {
            let mut t = Track {
                id: TrackId(id),
                clips: vec![clip(id, 1, 0, PPQ)],
                ..Track::default()
            };
            if id == 2 {
                t.devices.push(musiton_project::DeviceSlot::builtin(
                    musiton_core::ids::DeviceId(10),
                    "limiter",
                ));
            }
            project.tracks.push(t);
        }
        let mut limiter = musiton_devices::create_effect("limiter", &[]).0;
        limiter.prepare(48_000.0, 256);
        let latency = limiter.latency();
        assert!(latency > 0);
        let (mut h, mut e) = create(48_000.0, 256);
        h.send(EngineCommand::SwapGraph(Box::new(
            build(&project, &assets, &PluginNodes::default(), 48_000.0, 256, 0)
                .unwrap()
                .graph,
        )));
        render_offline(&mut e, 1024, 2, 256);
        h.send(EngineCommand::Play);
        let out = render_offline(&mut e, 4096, 2, 256);
        let left: Vec<f32> = out.chunks_exact(2).map(|f| f[0]).collect();
        let hits: Vec<usize> = left
            .iter()
            .enumerate()
            .filter(|(_, s)| s.abs() > 1e-4)
            .map(|(i, _)| i)
            .collect();
        // One moment, both tracks summed, `latency` frames after the start.
        assert_eq!(
            hits,
            vec![latency as usize],
            "{:?}",
            &hits[..hits.len().min(8)]
        );
    }

    /// Drums → drum bus, plus a post-fader send at −6 dB to an "FX" bus. Checks the summed
    /// output and that the meters show the offline-computed levels.
    #[test]
    fn drum_bus_with_send() {
        use musiton_project::{OutputRoute, SendRoute};
        let mut assets = AssetStore::default();
        assets.insert(
            AssetId(1),
            AudioData {
                sample_rate: 48_000,
                channels: vec![vec![1.0; 96_000]],
            },
        );
        let mut project = Project {
            metronome: false,
            ..Project::default()
        };
        let mut drums = Track {
            id: TrackId(1),
            clips: vec![clip(5, 1, 0, 8 * PPQ)],
            output: OutputRoute::Bus(TrackId(2)),
            ..Track::default()
        };
        drums.strip.sends.push(SendRoute {
            target: TrackId(3),
            level_db: -6.0,
            pre_fader: false,
        });
        let bus = |id| Track {
            id: TrackId(id),
            kind: TrackKind::Bus,
            ..Track::default()
        };
        project.tracks = vec![drums, bus(2), bus(3)];

        let run = |project: &Project| {
            let built = build(project, &assets, &PluginNodes::default(), 48_000.0, 256, 0).unwrap();
            let (mut h, mut e) = create(48_000.0, 256);
            h.send(EngineCommand::SwapGraph(Box::new(built.graph)));
            render_offline(&mut e, 1024, 2, 256);
            h.send(EngineCommand::Play);
            (render_offline(&mut e, 96_000, 2, 256), built.info)
        };
        let c = std::f32::consts::FRAC_1_SQRT_2;
        let send = db_to_gain(-6.0);
        let (out, info) = run(&project);
        let expected = c * c * c + c * send * c * c;
        assert!(
            (out[2 * 40_000] - expected).abs() < 1e-5,
            "{} vs {expected}",
            out[2 * 40_000]
        );
        let peak = info.meters[&Some(TrackId(2))].take_peak();
        assert!((peak[0] - c * c).abs() < 1e-5, "drum bus peak {peak:?}");
        let fx = info.meters[&Some(TrackId(3))].take_peak();
        assert!((fx[0] - c * send * c).abs() < 1e-5, "fx bus peak {fx:?}");
        let rms = info.meters[&None].rms();
        assert!((rms[0] - expected).abs() < 1e-3, "master rms {rms:?}");

        // Pre-fader send keeps sending when the drum fader is all the way down.
        let d = project.track_mut(TrackId(1)).unwrap();
        d.strip.gain_db = -200.0;
        d.strip.sends[0].pre_fader = true;
        let (out, _) = run(&project);
        let expected = send * c * c;
        assert!(
            (out[2 * 40_000] - expected).abs() < 1e-5,
            "{} vs {expected}",
            out[2 * 40_000]
        );
    }

    /// A compressor on the bass, sidechained from the kick, ducks the bass on every kick
    /// hit — also when the kick's fader is down (the sidechain is taken before the fader).
    #[test]
    fn sidechain_compressor_ducks_the_bass_with_the_kick() {
        use musiton_devices::effects::compressor::id;
        use musiton_project::DeviceSlot;
        let mut assets = AssetStore::default();
        // Bass: a steady 0.5. Kick: full level for the first 0.1 s of every half second.
        assets.insert(
            AssetId(1),
            AudioData {
                sample_rate: 48_000,
                channels: vec![vec![0.5; 96_000]],
            },
        );
        let kick: Vec<f32> = (0..96_000)
            .map(|i| if i % 24_000 < 4_800 { 1.0 } else { 0.0 })
            .collect();
        assets.insert(
            AssetId(2),
            AudioData {
                sample_rate: 48_000,
                channels: vec![kick],
            },
        );
        let mut comp = DeviceSlot::builtin(musiton_core::ids::DeviceId(9), "compressor");
        comp.set_param(id::THRESHOLD, Some(-30.0));
        comp.set_param(id::RATIO, Some(20.0));
        comp.set_param(id::ATTACK, Some(0.001));
        comp.set_param(id::RELEASE, Some(0.05));
        comp.sidechain = Some(TrackId(1));
        let mut project = Project {
            metronome: false,
            ..Project::default()
        };
        let mut kick_track = Track {
            id: TrackId(1),
            clips: vec![clip(5, 2, 0, 8 * PPQ)],
            ..Track::default()
        };
        kick_track.strip.gain_db = -200.0;
        project.tracks = vec![
            kick_track,
            Track {
                id: TrackId(2),
                clips: vec![clip(6, 1, 0, 8 * PPQ)],
                devices: vec![comp],
                ..Track::default()
            },
        ];
        let level = |project: &Project, from: usize, to: usize| {
            let built = build(project, &assets, &PluginNodes::default(), 48_000.0, 256, 0).unwrap();
            let (mut h, mut e) = create(48_000.0, 256);
            h.send(EngineCommand::SwapGraph(Box::new(built.graph)));
            for ((node, pid), val) in built.info.params(project, None) {
                h.send(EngineCommand::SetParam { node, id: pid, val });
            }
            render_offline(&mut e, 1024, 2, 256);
            h.send(EngineCommand::Play);
            let out = render_offline(&mut e, 96_000, 2, 256);
            let left: Vec<f32> = out.chunks(2).map(|f| f[0]).collect();
            left[from..to].iter().fold(0.0_f32, |m, x| m.max(x.abs()))
        };
        // During the second kick hit vs. between hits.
        let during = level(&project, 26_000, 28_000);
        let between = level(&project, 40_000, 46_000);
        let ducking = 20.0 * (during / between).log10();
        assert!(ducking < -10.0, "only {ducking:.1} dB of ducking");

        // Without a source the bass stays steady.
        project.tracks[1].devices[0].sidechain = None;
        let during = level(&project, 26_000, 28_000);
        let between = level(&project, 40_000, 46_000);
        assert!(
            (during / between - 1.0).abs() < 0.01,
            "{during} vs {between}"
        );

        // A track cannot be its own source; a loop is left out instead of failing the build.
        assert!(!project.sidechain_ok(TrackId(2), TrackId(2)));
        project.tracks[1].devices[0].sidechain = Some(TrackId(2));
        assert!(build(&project, &assets, &PluginNodes::default(), 48_000.0, 256, 0).is_ok());
    }

    /// Plays notes live into an armed instrument track while recording, turns the recording
    /// into a clip, plays the clip back and compares the audio sample by sample.
    #[test]
    fn recorded_midi_plays_back_identically() {
        use musiton_project::{RecordSetup, TrackKind, UndoStack};
        let assets = AssetStore::default();
        let mut project = Project {
            metronome: false,
            tempo: TempoMap::constant(120.0),
            ..Project::default()
        };
        project.tracks.push(Track {
            id: TrackId(1),
            kind: TrackKind::Instrument,
            record: RecordSetup {
                armed: true,
                ..RecordSetup::default()
            },
            ..Track::default()
        });
        // 250 frames = exactly 10 ticks at 120 BPM / 48 kHz, so the live notes fall on
        // ticks and the stored clip can reproduce them sample-exactly. (Notes are stored
        // with tick resolution: 1 tick = 25 samples here.)
        let block = 250;
        let start = |project: &Project, live: bool| {
            let mut built = build(
                project,
                &assets,
                &PluginNodes::default(),
                48_000.0,
                block,
                0,
            )
            .unwrap();
            let (mut h, mut e) = create(48_000.0, block);
            let params = built.info.params(project, live.then_some(TrackId(1)));
            h.send(EngineCommand::SwapGraph(Box::new(built.graph)));
            for ((node, id), val) in params {
                h.send(EngineCommand::SetParam { node, id, val });
            }
            render_offline(&mut e, 2048, 2, block);
            let taps = std::mem::take(&mut built.midi_taps);
            (h, e, taps)
        };

        // Take 1: live playing while recording. Notes change on block boundaries.
        let (mut h, mut e, mut taps) = start(&project, true);
        h.send(EngineCommand::SetRecording(true));
        h.send(EngineCommand::Play);
        let script = [
            (10, true, 60),
            (100, true, 64),
            (180, false, 60),
            (300, false, 64),
            (320, true, 67),
            (500, false, 67),
        ];
        let mut live = Vec::new();
        for b in 0..600 {
            for &(at, on, key) in &script {
                if at == b {
                    h.send(EngineCommand::PreviewNote { on, key, vel: 1.0 });
                }
            }
            live.extend(render_offline(&mut e, block, 2, block));
        }
        let (_, rx) = &mut taps[0];
        let events: Vec<_> = std::iter::from_fn(|| rx.pop().ok()).collect();
        assert_eq!(events.len(), script.len());

        // Turn it into a clip and play it back.
        let edit = crate::midi_record::to_edit(
            &mut project,
            TrackId(1),
            &events,
            0,
            600 * block as u64,
            48_000.0,
            true,
        )
        .unwrap();
        UndoStack::new().perform(&mut project, edit, false).unwrap();
        project.tracks[0].record.armed = false;
        let (mut h, mut e, _) = start(&project, false);
        h.send(EngineCommand::Play);
        let played = render_offline(&mut e, 600 * block, 2, block);

        assert!(live.iter().any(|&s| s != 0.0));
        let worst = live
            .iter()
            .zip(&played)
            .fold(0.0_f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(worst < 1e-6, "playback differs by {worst}");
    }

    /// Phase 6/10 acceptance: a drum bus with a send to an FX bus that holds a reverb.
    /// After the drum hit ends, the reverb tail keeps sounding; bypassing the reverb
    /// (as a parameter, no rebuild) removes the tail.
    #[test]
    fn drum_bus_with_reverb_send() {
        use musiton_core::ids::DeviceId;
        use musiton_project::{DeviceSlot, OutputRoute, SendRoute};
        let mut assets = AssetStore::default();
        let hit: Vec<f32> = (0..2_000)
            .map(|i| (i as f32 * 0.3).sin() * (1.0 - i as f32 / 2_000.0))
            .collect();
        assets.insert(
            AssetId(1),
            AudioData {
                sample_rate: 48_000,
                channels: vec![hit],
            },
        );
        let mut project = Project {
            metronome: false,
            ..Project::default()
        };
        let mut drums = Track {
            id: TrackId(1),
            clips: vec![clip(5, 1, 0, PPQ)],
            output: OutputRoute::Bus(TrackId(2)),
            ..Track::default()
        };
        drums.strip.sends.push(SendRoute {
            target: TrackId(3),
            level_db: 0.0,
            pre_fader: false,
        });
        let mut fx = Track {
            id: TrackId(3),
            kind: TrackKind::Bus,
            ..Track::default()
        };
        let mut reverb = DeviceSlot::builtin(DeviceId(9), "reverb");
        reverb.set_param(musiton_devices::effects::reverb::id::MIX, Some(1.0));
        fx.devices.push(reverb);
        project.tracks = vec![
            drums,
            Track {
                id: TrackId(2),
                kind: TrackKind::Bus,
                ..Track::default()
            },
            fx,
        ];

        let built = build(&project, &assets, &PluginNodes::default(), 48_000.0, 256, 0).unwrap();
        let params = built.info.params(&project, None);
        let (mut h, mut e) = create(48_000.0, 256);
        h.send(EngineCommand::SwapGraph(Box::new(built.graph)));
        render_offline(&mut e, 1024, 2, 256);
        h.send(EngineCommand::Play);
        let out = render_offline(&mut e, 24_000, 2, 256);
        let tail = |x: &[f32]| x.chunks(2).map(|f| f[0].abs()).fold(0.0_f32, f32::max);
        // The hit lasts 2 000 samples; the reverb is still audible well after it.
        assert!(tail(&out[2 * 6_000..2 * 12_000]) > 1e-3, "no reverb tail");

        // Bypass the reverb through its parameter and play again from the start.
        let reverb_node = built.info.fx[&DeviceId(9)];
        h.send(EngineCommand::SetParam {
            node: reverb_node,
            id: FX_BYPASS,
            val: 1.0,
        });
        h.send(EngineCommand::Locate(SamplePos(0)));
        render_offline(&mut e, 48_000, 2, 256);
        h.send(EngineCommand::Locate(SamplePos(0)));
        let out = render_offline(&mut e, 24_000, 2, 256);
        assert!(
            tail(&out[2 * 6_000..2 * 12_000]) < 1e-6,
            "bypassed reverb still sounds"
        );
        assert!(params.contains_key(&(reverb_node, FX_BYPASS)));
    }

    /// An EQ in an audio track's chain feeds its analyzer with what plays through it.
    #[test]
    fn eq_analyzer_sees_the_track_audio() {
        use musiton_core::ids::DeviceId;
        use musiton_project::DeviceSlot;
        let mut assets = AssetStore::default();
        let tone: Vec<f32> = (0..48_000).map(|i| (i as f32 * 0.1).sin() * 0.5).collect();
        assets.insert(
            AssetId(1),
            AudioData {
                sample_rate: 48_000,
                channels: vec![tone],
            },
        );
        let mut project = Project {
            metronome: false,
            ..Project::default()
        };
        let mut t = Track {
            id: TrackId(1),
            clips: vec![clip(5, 1, 0, 4 * PPQ)],
            ..Track::default()
        };
        t.devices.push(DeviceSlot::builtin(DeviceId(9), "eq"));
        project.tracks.push(t);
        let built = build(&project, &assets, &PluginNodes::default(), 48_000.0, 256, 0).unwrap();
        let analyzer = built.info.analyzers[&DeviceId(9)].clone();
        let (mut h, mut e) = create(48_000.0, 256);
        h.send(EngineCommand::SwapGraph(Box::new(built.graph)));
        render_offline(&mut e, 1024, 2, 256);
        h.send(EngineCommand::Play);
        render_offline(&mut e, 8192, 2, 256);
        let latest = analyzer.latest(4096);
        assert!(latest.iter().any(|s| s.abs() > 0.1), "analyzer is silent");
    }

    /// Phase 11 acceptance: a filter sweep drawn as automation renders identically every
    /// time — with different callback sizes, and against the stored golden render.
    /// Regression (owner's test): turning an instrument knob must reach the running
    /// instrument, not only take effect after the graph is rebuilt.
    #[test]
    fn instrument_knobs_are_sent_without_a_rebuild() {
        use musiton_core::ids::DeviceId;
        use musiton_devices::polysynth::id;
        use musiton_project::{DeviceSlot, TrackKind};
        let mut project = Project::default();
        let mut synth = DeviceSlot::builtin(DeviceId(7), musiton_devices::POLYSYNTH);
        synth.set_param(id::CUTOFF, Some(500.0));
        project.tracks.push(Track {
            id: TrackId(1),
            kind: TrackKind::Instrument,
            devices: vec![synth],
            ..Track::default()
        });
        let built = build(
            &project,
            &AssetStore::default(),
            &PluginNodes::default(),
            48_000.0,
            256,
            0,
        )
        .unwrap();
        let value = |p: &Project| {
            built
                .info
                .params(p, None)
                .into_iter()
                .find(|((_, pid), _)| *pid == ParamId(id::CUTOFF))
                .map(|(_, v)| v)
        };
        assert_eq!(value(&project), Some(500.0));
        project.tracks[0].devices[0].set_param(id::CUTOFF, Some(2_000.0));
        assert_eq!(value(&project), Some(2_000.0));
    }

    #[test]
    fn another_room_needs_a_new_graph_but_a_knob_does_not() {
        use musiton_devices::effects::convolution::id;
        use musiton_project::{DeviceKind, DeviceSlot, ParamTarget};
        let mut p = Project::default();
        let mut track = Track {
            id: TrackId(1),
            ..Track::default()
        };
        let device = musiton_core::ids::DeviceId(7);
        track.devices = vec![DeviceSlot::builtin(device, musiton_devices::CONVOLUTION)];
        p.tracks.push(track);
        let before = structure(&p, 0);
        let changed = |change: &dyn Fn(&mut DeviceSlot)| {
            let mut p = p.clone();
            change(&mut p.tracks[0].devices[0]);
            structure(&p, 0) != before
        };
        assert!(changed(&|d| {
            d.set_param(id::ROOM, Some(5.0));
        }));
        assert!(changed(&|d| {
            d.set_param(id::LENGTH, Some(2.0));
        }));
        assert!(!changed(&|d| {
            d.set_param(id::MIX, Some(0.9));
        }));
        assert!(changed(&|d| {
            if let DeviceKind::Builtin { samples, .. } = &mut d.kind {
                samples.push(SampleZone::new(60, musiton_core::ids::AssetId(3)));
            }
        }));
        let targets = automation_targets(&p.tracks[0], &PluginNodes::default().params);
        let has = |param| {
            let target = ParamTarget::Device { device, param };
            targets.iter().any(|(t, _, _)| *t == target)
        };
        assert!(has(id::MIX) && !has(id::ROOM) && !has(id::LENGTH));
    }

    #[test]
    fn modulators_move_knobs_the_same_at_any_buffer_size() {
        use musiton_core::ids::DeviceId;
        use musiton_core::modulation::{LfoRate, LfoShape};
        use musiton_devices::polysynth::id;
        use musiton_project::{
            DeviceSlot, MidiClip, ModKind, ModTarget, Modulator, Note, ParamTarget, TrackKind,
        };
        let assets = AssetStore::default();
        let mut project = Project {
            metronome: false,
            tempo: TempoMap::constant(120.0),
            ..Project::default()
        };
        let synth = DeviceSlot::builtin(DeviceId(7), musiton_devices::POLYSYNTH);
        let cutoff = ParamTarget::Device {
            device: DeviceId(7),
            param: id::CUTOFF,
        };
        let mut lfo = Modulator::new(ModKind::Lfo {
            shape: LfoShape::Triangle,
            rate: LfoRate::Beats(1.0),
            phase: 0.0,
        });
        lfo.targets.push(ModTarget {
            target: cutoff,
            amount: 0.4,
        });
        let mut macro_ = Modulator::new(ModKind::Macro { value: 0.5 });
        macro_.targets.push(ModTarget {
            target: cutoff,
            amount: -0.2,
        });
        project.tracks.push(Track {
            id: TrackId(1),
            kind: TrackKind::Instrument,
            devices: vec![synth],
            clips: vec![Clip::Midi(MidiClip {
                id: ClipId(3),
                start: Tick(0),
                length: Tick(8 * PPQ),
                notes: vec![Note {
                    pitch: 45,
                    velocity: 110,
                    start: Tick(0),
                    length: Tick(8 * PPQ),
                    channel: 0,
                    lyric: Default::default(),
                    bend: Default::default(),
                    skip: 0,
                    shade: Default::default(),
                }],
                cc: Vec::new(),
                link: None,
                accompany: None,
            })],
            modulators: vec![lfo, macro_],
            ..Track::default()
        });
        let render = |project: &Project, block: usize| {
            let built = build(project, &assets, &PluginNodes::default(), 48_000.0, 512, 0).unwrap();
            let auto = built.info.automation(project, &[]);
            let params = built.info.params(project, None);
            let (mut h, mut e) = create(48_000.0, 512);
            h.send(EngineCommand::SwapGraph(Box::new(built.graph)));
            for ((node, pid), val) in params {
                h.send(EngineCommand::SetParam { node, id: pid, val });
            }
            let set = (!auto.is_empty()).then(|| Box::new(auto));
            h.send(EngineCommand::SetAutomation(set));
            render_offline(&mut e, 1024, 2, 512);
            h.send(EngineCommand::Play);
            render_offline(&mut e, 2 * 24_000, 2, block)
        };
        let auto = build(&project, &assets, &PluginNodes::default(), 48_000.0, 512, 0)
            .unwrap()
            .info
            .automation(&project, &[]);
        assert_eq!(auto.sources.len(), 2);
        assert_eq!(auto.routes.len(), 1, "both move one knob");
        assert_eq!(auto.routes[0].sources.len(), 2);
        let a = render(&project, 256);
        assert_eq!(a, render(&project, 100));
        assert_eq!(a, render(&project, 333));
        let mut still = project.clone();
        still.tracks[0].modulators.clear();
        assert_ne!(a, render(&still, 256), "modulation had no effect");
    }

    #[test]
    fn automated_filter_sweep_renders_identically() {
        use musiton_core::ids::DeviceId;
        use musiton_devices::polysynth::id;
        use musiton_project::{
            AutoMode, AutoPoint, AutomationLane, DeviceSlot, MidiClip, Note, ParamTarget, TrackKind,
        };
        let assets = AssetStore::default();
        let mut project = Project {
            metronome: false,
            tempo: TempoMap::constant(120.0),
            ..Project::default()
        };
        let mut synth = DeviceSlot::builtin(DeviceId(7), musiton_devices::POLYSYNTH);
        synth.set_param(id::RESONANCE, Some(0.6));
        let notes = vec![Note {
            pitch: 45,
            velocity: 110,
            start: Tick(0),
            length: Tick(8 * PPQ),
            channel: 0,
            lyric: Default::default(),
            bend: Default::default(),
            skip: 0,
            shade: Default::default(),
        }];
        project.tracks.push(Track {
            id: TrackId(1),
            kind: TrackKind::Instrument,
            devices: vec![synth],
            clips: vec![Clip::Midi(MidiClip {
                id: ClipId(3),
                start: Tick(0),
                length: Tick(8 * PPQ),
                notes,
                cc: Vec::new(),
                link: None,
                accompany: None,
            })],
            automation: vec![AutomationLane {
                target: ParamTarget::Device {
                    device: DeviceId(7),
                    param: id::CUTOFF,
                },
                points: vec![
                    AutoPoint {
                        tick: Tick(0),
                        value: 0.2,
                        curve: 0.0,
                    },
                    AutoPoint {
                        tick: Tick(4 * PPQ),
                        value: 0.9,
                        curve: 0.5,
                    },
                    AutoPoint {
                        tick: Tick(8 * PPQ),
                        value: 0.3,
                        curve: -0.5,
                    },
                ],
                mode: AutoMode::Read,
            }],
            ..Track::default()
        });
        let render = |project: &Project, block: usize, automate: bool| {
            let built = build(project, &assets, &PluginNodes::default(), 48_000.0, 512, 0).unwrap();
            let auto = built.info.automation(project, &[]);
            assert_eq!(auto.lanes.len(), 1);
            let params = built.info.params(project, None);
            let (mut h, mut e) = create(48_000.0, 512);
            h.send(EngineCommand::SwapGraph(Box::new(built.graph)));
            for ((node, pid), val) in params {
                h.send(EngineCommand::SetParam { node, id: pid, val });
            }
            if automate {
                h.send(EngineCommand::SetAutomation(Some(Box::new(auto))));
            }
            render_offline(&mut e, 1024, 2, 512);
            h.send(EngineCommand::Play);
            render_offline(&mut e, 4 * 24_000, 2, block)
        };
        let a = render(&project, 256, true);
        let b = render(&project, 100, true);
        let c = render(&project, 333, true);
        assert_eq!(a, b, "different callback size changed the render");
        assert_eq!(a, c);
        assert_ne!(a, render(&project, 256, false), "automation had no effect");

        let left: Vec<f32> = a.chunks(2).map(|f| f[0]).collect();
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/golden/filter_sweep.wav");
        if std::env::var_os("MUSITON_BLESS").is_some() {
            let spec = hound::WavSpec {
                channels: 1,
                sample_rate: 48_000,
                bits_per_sample: 32,
                sample_format: hound::SampleFormat::Float,
            };
            let mut w = hound::WavWriter::create(&path, spec).unwrap();
            for s in &left {
                w.write_sample(*s).unwrap();
            }
            w.finalize().unwrap();
        } else {
            let mut r = hound::WavReader::open(&path)
                .expect("golden file missing (run with MUSITON_BLESS=1)");
            let golden: Vec<f32> = r.samples::<f32>().map(Result::unwrap).collect();
            assert_eq!(golden.len(), left.len());
            let worst = golden
                .iter()
                .zip(&left)
                .fold(0.0_f32, |m, (g, x)| m.max((g - x).abs()));
            assert!(worst <= 1e-4, "differs from golden by {worst}");
        }
    }

    #[test]
    fn clip_pitch_bend_keeps_its_number_and_centre() {
        let bend = musiton_engine::node::PITCH_BEND;
        assert_eq!(clip_controller(bend, 64), (bend, 0.5));
        assert_eq!(clip_controller(bend, 0), (bend, 0.0));
        assert_eq!(clip_controller(bend, 127), (bend, 1.0));
        assert_eq!(clip_controller(1, 127), (1, 1.0));
        assert_eq!(clip_controller(200, 0).0, 127);
    }
}

#[cfg(test)]
mod rate_tests {
    use super::*;
    use musiton_core::audio::AudioData;
    use musiton_core::ids::{AssetId, ClipId};
    use musiton_core::{SamplePos, TempoMap};
    use musiton_project::AudioClip;

    #[test]
    fn a_clip_offset_is_scaled_to_the_converted_copy() {
        let mut assets = AssetStore::default();
        let id = AssetId(1);
        assets.insert(
            id,
            AudioData {
                sample_rate: 44_100,
                channels: vec![vec![0.0; 44_100]],
            },
        );
        assets.insert_playback(
            id,
            AudioData {
                sample_rate: 48_000,
                channels: vec![vec![0.0; 48_000]],
            },
        );
        let clip = AudioClip {
            id: ClipId(2),
            asset: id,
            length: Tick(960),
            source_offset: SamplePos(44_100 / 2),
            ..AudioClip::default()
        };
        let tempo = TempoMap::constant(120.0);
        // Half a second into the file is frame 24 000 of the 48 kHz copy.
        let at_48k = player_clip(&clip, &tempo, &assets, 48_000).unwrap();
        assert_eq!(at_48k.source_offset, 24_000);
        // Without a converted copy at the device rate the original plays: no scaling.
        let at_96k = player_clip(&clip, &tempo, &assets, 96_000).unwrap();
        assert_eq!(at_96k.source_offset, 22_050);
    }
}

#[cfg(test)]
mod midi_fx_tests {
    use super::*;
    use musiton_core::ids::{ClipId, DeviceId};
    use musiton_core::modulation::{LfoRate, LfoShape};
    use musiton_core::{TempoMap, PPQ};
    use musiton_engine::{create, render_offline, EngineCommand};
    use musiton_project::{
        AutoMode, AutoPoint, AutomationLane, DeviceSlot, MidiClip, ModKind, ModTarget, Modulator,
        Note, ParamTarget, Track,
    };

    /// An instrument track playing a C major chord for two bars through `midi_effects`.
    fn song(midi_effects: Vec<DeviceSlot>) -> Project {
        let mut p = Project {
            metronome: false,
            tempo: TempoMap::constant(120.0),
            ..Project::default()
        };
        let notes = [60u8, 64, 67]
            .iter()
            .map(|&pitch| Note {
                pitch,
                velocity: 100,
                start: Tick(0),
                length: Tick(8 * PPQ),
                channel: 0,
                lyric: Default::default(),
                bend: Default::default(),
                skip: 0,
                shade: Default::default(),
            })
            .collect();
        p.tracks.push(Track {
            id: TrackId(1),
            kind: TrackKind::Instrument,
            devices: vec![DeviceSlot::builtin(DeviceId(2), musiton_devices::POLYSYNTH)],
            midi_effects,
            clips: vec![Clip::Midi(MidiClip {
                id: ClipId(3),
                start: Tick(0),
                length: Tick(8 * PPQ),
                notes,
                cc: Vec::new(),
                link: None,
                accompany: None,
            })],
            ..Track::default()
        });
        p
    }

    fn built(p: &Project) -> BuiltGraph {
        build(
            p,
            &AssetStore::default(),
            &PluginNodes::default(),
            48_000.0,
            512,
            0,
        )
        .unwrap()
    }

    /// Id of the parameter of MIDI effect `type_id` whose name starts with `name`.
    fn param_id(type_id: &str, name: &str) -> Option<u64> {
        musiton_devices::midi_effect_type(type_id)?
            .params
            .iter()
            .find(|p| p.name.to_lowercase().starts_with(&name.to_lowercase()))
            .map(|p| p.id.0)
    }

    #[test]
    fn bypass_and_knobs_need_no_rebuild_but_adding_and_reordering_do() {
        let fx = vec![
            DeviceSlot::builtin(DeviceId(10), "arp"),
            DeviceSlot::builtin(DeviceId(11), "chord"),
        ];
        let p = song(fx);
        let s = structure(&p, 0);
        let mut q = p.clone();
        q.tracks[0].midi_effects[0].bypass = true;
        q.tracks[0].midi_effects[1].set_param(0, Some(1.0));
        assert_eq!(structure(&q, 0), s, "bypass and knobs go as parameters");
        q.tracks[0].midi_effects.swap(0, 1);
        assert_ne!(structure(&q, 0), s, "a new order rebuilds");
        q.tracks[0].midi_effects.pop();
        assert_ne!(structure(&q, 0), s);
        // An audio track's MIDI effects (never shown) change nothing.
        let mut r = p.clone();
        r.tracks[0].kind = TrackKind::Audio;
        let before = structure(&r, 0);
        r.tracks[0].midi_effects.clear();
        assert_eq!(structure(&r, 0), before);
    }

    #[test]
    fn every_midi_effect_is_built_and_its_knobs_are_addressed_by_slot() {
        // An unknown type (from a newer Musiton) is left out and takes no slot.
        let mut fx = vec![DeviceSlot::builtin(DeviceId(10), "from-the-future")];
        for (i, t) in musiton_devices::MIDI_EFFECTS.iter().enumerate() {
            let mut d = DeviceSlot::builtin(DeviceId(20 + i as u64), t.type_id);
            d.bypass = i % 2 == 1;
            fx.push(d);
        }
        let p = song(fx);
        let g = built(&p);
        let node = g.info.midi_node(TrackId(1)).unwrap();
        let params = g.info.params(&p, None);
        let targets = automation_targets(&p.tracks[0], &PluginNodes::default().params);
        assert!(!g.info.midi_fx.contains_key(&DeviceId(10)));
        for (slot, t) in musiton_devices::MIDI_EFFECTS.iter().enumerate() {
            let device = DeviceId(20 + slot as u64);
            assert_eq!(g.info.midi_fx.get(&device), Some(&(node, slot)));
            let bypass = params.get(&(node, midi_fx_param(slot, MIDI_FX_BYPASS)));
            assert_eq!(bypass, Some(&if slot % 2 == 1 { 1.0 } else { 0.0 }));
            for info in t.params {
                let key = (node, midi_fx_param(slot, info.id.0));
                assert_eq!(params.get(&key), Some(&info.default), "{}", t.type_id);
                let target = ParamTarget::Device {
                    device,
                    param: info.id.0,
                };
                let (n, id, _, gain) = g.info.resolve(&p, TrackId(1), target).unwrap();
                assert_eq!((n, id, gain), (node, key.1, false));
                assert!(targets.iter().any(|(x, _, _)| *x == target));
            }
        }
        // The instrument's knobs keep their plain ids on the same node.
        let cutoff = musiton_devices::polysynth::id::CUTOFF;
        let target = ParamTarget::Device {
            device: DeviceId(2),
            param: cutoff,
        };
        let (n, id, _, _) = g.info.resolve(&p, TrackId(1), target).unwrap();
        assert_eq!((n, id), (node, ParamId(cutoff)));
    }

    /// Needs coder A's arpeggiator ("arp" with "Rate" and "Gate" knobs); skipped until the
    /// registry has it.
    #[test]
    fn arpeggiated_chord_renders_the_same_at_any_buffer_size_with_automation_and_lfo() {
        let (Some(rate), Some(gate)) = (param_id("arp", "rate"), param_id("arp", "gate")) else {
            return;
        };
        let arp = DeviceSlot::builtin(DeviceId(10), "arp");
        let mut p = song(vec![arp]);
        let rate_target = ParamTarget::Device {
            device: DeviceId(10),
            param: rate,
        };
        let gate_target = ParamTarget::Device {
            device: DeviceId(10),
            param: gate,
        };
        p.tracks[0].automation.push(AutomationLane {
            target: rate_target,
            points: vec![
                AutoPoint {
                    tick: Tick(0),
                    value: 0.2,
                    curve: 0.0,
                },
                AutoPoint {
                    tick: Tick(4 * PPQ),
                    value: 0.8,
                    curve: 0.0,
                },
            ],
            mode: AutoMode::Read,
        });
        let mut lfo = Modulator::new(ModKind::Lfo {
            shape: LfoShape::Triangle,
            rate: LfoRate::Beats(2.0),
            phase: 0.0,
        });
        lfo.targets.push(ModTarget {
            target: gate_target,
            amount: 0.3,
        });
        p.tracks[0].modulators.push(lfo);

        let g = built(&p);
        let auto = g.info.automation(&p, &[]);
        assert_eq!(auto.lanes.len(), 1, "the Rate lane resolves");
        assert_eq!(auto.routes.len(), 1, "the LFO on Gate resolves");
        let render = |p: &Project, block: usize| {
            let g = built(p);
            let auto = g.info.automation(p, &[]);
            let params = g.info.params(p, None);
            let (mut h, mut e) = create(48_000.0, 512);
            h.send(EngineCommand::SwapGraph(Box::new(g.graph)));
            for ((node, id), val) in params {
                h.send(EngineCommand::SetParam { node, id, val });
            }
            h.send(EngineCommand::SetAutomation(
                (!auto.is_empty()).then(|| Box::new(auto)),
            ));
            render_offline(&mut e, 1024, 2, 512);
            h.send(EngineCommand::Play);
            render_offline(&mut e, 2 * 48_000, 2, block)
        };
        let a = render(&p, 256);
        assert!(a.iter().any(|s| s.abs() > 1e-3), "the arpeggio is silent");
        assert_eq!(a, render(&p, 100));
        assert_eq!(a, render(&p, 333));
        let mut plain = p.clone();
        plain.tracks[0].midi_effects.clear();
        assert_ne!(a, render(&plain, 256), "the arpeggiator changed nothing");
    }
}
