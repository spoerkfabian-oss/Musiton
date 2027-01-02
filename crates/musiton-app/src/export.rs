//! Offline export: renders the project faster than real time on a worker thread.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc};

use musiton_core::{profile, zone, SamplePos, Tick};
use musiton_engine::{create, render_offline, EngineCommand};
use musiton_io::export::{write_export, ExportOptions};
use musiton_project::{Clip, Project, TrackKind};

use crate::assets::AssetStore;
use crate::engine_graph;

/// Engine block size used for exports.
/// Block size of offline renders.
pub const BLOCK: usize = 512;
/// Frames rendered (stopped) before playback starts, so the graph has faded in.
const PRE_ROLL: usize = 1024;
/// With plugins, a longer silent run first lets their tails (reverbs, delays) from an
/// earlier render (e.g. the previous stem) die away: 10 s at 48 kHz.
const PLUGIN_FLUSH: usize = 480_000;
/// Frames rendered per progress update.
const CHUNK: usize = 8192;

/// Which part of the song is exported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportRange {
    /// From the start to the end of the last clip.
    #[default]
    Song,
    /// The loop range.
    Loop,
    /// From the first to the last selected clip.
    Selection,
}

/// Everything an export needs.
#[derive(Debug, Clone)]
pub struct ExportJob {
    /// Range start and end.
    pub range: (Tick, Tick),
    /// Extra seconds rendered after the end (reverb/delay tails).
    pub tail_secs: f32,
    /// File format etc.
    pub options: ExportOptions,
    /// One file per track instead of the mix.
    pub stems: bool,
    /// Render no faster than playback (for plugins that render in the cloud or stream).
    pub realtime: bool,
    /// Output file (mix) or folder (stems).
    pub path: PathBuf,
}

/// End of the last clip (at least one bar).
pub fn song_end(project: &Project) -> Tick {
    let end = project
        .tracks
        .iter()
        .flat_map(|t| t.clips.iter().map(Clip::end))
        .max()
        .unwrap_or(Tick(0));
    Tick(end.0.max(project.time_sig.ticks_per_bar()))
}

/// Renders `frames` frames of `project` starting at sample `start` (planar stereo).
/// `progress` receives 0..=1000 per mille of this render; `cancel` stops early (`None`).
pub fn render_project(
    project: &Project,
    assets: &AssetStore,
    plugins: &engine_graph::PluginNodes,
    start: u64,
    frames: usize,
    progress: &dyn Fn(f32),
    cancel: &AtomicBool,
) -> Option<Vec<Vec<f32>>> {
    render_paced(
        project, assets, plugins, start, frames, progress, cancel, false,
    )
}

/// Longest sound after the last clip that a rendered track keeps (seconds).
const MAX_TAIL: f64 = 20.0;
/// What is quieter than this at the end is cut off (−100 dB).
const TAIL_FLOOR: f32 = 1.0e-5;

/// Renders `track` alone, from the start of the song and before its fader, for freezing it.
/// `None` if it cannot be rendered or was cancelled.
pub fn render_track(
    project: &Project,
    assets: &AssetStore,
    plugins: &engine_graph::PluginNodes,
    track: musiton_core::ids::TrackId,
    progress: &dyn Fn(f32),
    cancel: &AtomicBool,
) -> Option<musiton_core::audio::AudioData> {
    let mut song = musiton_project::freeze::solo_song(project, track)?;
    // The strips of the track and of the master each turn a centred sound down by 3 dB.
    song.track_mut(track)?.strip.gain_db = 20.0 * 2.0_f32.log10();
    let clips = &song.track(track)?.clips;
    let end = clips.iter().map(|c| c.end().0).max()?.max(0);
    let sr = f64::from(song.sample_rate);
    let end = song.tempo.tick_to_sample(end as f64, sr) as usize;
    let built = playing_engine_late(&song, assets, plugins, 0)?;
    let late = built.2 as usize;
    let frames = late + end + (MAX_TAIL * sr) as usize;
    let mut channels = render_engine(built.1, sr, frames, progress, cancel, false)?;
    let heard = channels
        .iter()
        .filter_map(|c| c.iter().rposition(|v| v.abs() > TAIL_FLOOR))
        .max()
        .map_or(0, |i| i + 1);
    for c in &mut channels {
        c.truncate(heard.max(late + 1));
        c.drain(..late);
    }
    Some(musiton_core::audio::AudioData {
        channels,
        sample_rate: song.sample_rate,
    })
}

/// An engine of its own that plays `project` from sample `start`, past the settling of its
/// graph and plugins; the handle keeps it alive. `None` if the song cannot be built.
pub fn playing_engine(
    project: &Project,
    assets: &AssetStore,
    plugins: &engine_graph::PluginNodes,
    start: u64,
) -> Option<(musiton_engine::EngineHandle, musiton_engine::Engine)> {
    playing_engine_late(project, assets, plugins, start).map(|(h, e, _)| (h, e))
}

/// [`playing_engine`] and how many frames late its sound comes.
fn playing_engine_late(
    project: &Project,
    assets: &AssetStore,
    plugins: &engine_graph::PluginNodes,
    start: u64,
) -> Option<(musiton_engine::EngineHandle, musiton_engine::Engine, u32)> {
    let mut project = project.clone();
    project.metronome = false;
    let sr = project.sample_rate as f32;
    let mut assets = assets.clone();
    crate::warp::render_missing(&project, &mut assets, project.sample_rate);
    let built = engine_graph::build(&project, &assets, plugins, sr, BLOCK, 0).ok()?;
    let latency = built.latency;
    let params = built.info.params(&project, None);
    let automation = built.info.automation(&project, &[]);
    let (mut h, mut e) = create(sr, BLOCK);
    // A big song has more settings than the engine's queue holds: `deliver` hands all of
    // them to the stopped engine before anything is rendered.
    h.send(EngineCommand::SwapGraph(Box::new(built.graph)));
    for ((node, id), val) in params {
        h.send(EngineCommand::SetParam { node, id, val });
    }
    if !automation.is_empty() {
        h.send(EngineCommand::SetAutomation(Some(Box::new(automation))));
    }
    h.send(EngineCommand::SetTempoMap(Box::new(project.tempo.clone())));
    h.send(EngineCommand::SetMeter(Box::new(project.meter())));
    h.send(EngineCommand::SetKeys(Box::new(project.keys.clone())));
    h.send(EngineCommand::Locate(SamplePos(start)));
    musiton_engine::deliver(&mut h, &mut e);
    let pre_roll = if plugins.sources.is_empty() {
        PRE_ROLL
    } else {
        PLUGIN_FLUSH
    };
    render_offline(&mut e, pre_roll, 2, BLOCK);
    h.send(EngineCommand::Play);
    Some((h, e, latency))
}

/// [`render_project`], with `realtime`: the song part is rendered no faster than it plays.
#[allow(clippy::too_many_arguments)]
fn render_paced(
    project: &Project,
    assets: &AssetStore,
    plugins: &engine_graph::PluginNodes,
    start: u64,
    frames: usize,
    progress: &dyn Fn(f32),
    cancel: &AtomicBool,
    realtime: bool,
) -> Option<Vec<Vec<f32>>> {
    let sr = project.sample_rate as f32;
    let (_handle, e) = playing_engine(project, assets, plugins, start)?;
    render_engine(e, f64::from(sr), frames, progress, cancel, realtime)
}

/// Lets a playing engine render `frames` frames (planar stereo).
fn render_engine(
    mut e: musiton_engine::Engine,
    sr: f64,
    frames: usize,
    progress: &dyn Fn(f32),
    cancel: &AtomicBool,
    realtime: bool,
) -> Option<Vec<Vec<f32>>> {
    let began = std::time::Instant::now();
    let mut left = Vec::with_capacity(frames);
    let mut right = Vec::with_capacity(frames);
    let mut done = 0;
    while done < frames {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        zone!("Render chunk");
        let n = CHUNK.min(frames - done);
        let out = render_offline(&mut e, n, 2, BLOCK);
        for f in out.chunks_exact(2) {
            left.push(f[0]);
            right.push(f[1]);
        }
        done += n;
        progress(done as f32 / frames as f32);
        if realtime {
            let due = std::time::Duration::from_secs_f64(done as f64 / sr);
            if let Some(wait) = due.checked_sub(began.elapsed()) {
                std::thread::sleep(wait);
            }
        }
    }
    Some(vec![left, right])
}

/// A running export.
pub struct ExportTask {
    /// Progress 0..=1000.
    pub progress: Arc<AtomicU32>,
    /// Set to stop the export.
    pub cancel: Arc<AtomicBool>,
    rx: mpsc::Receiver<Result<ExportDone, String>>,
}

/// A finished export.
pub struct ExportDone {
    /// The files written.
    pub files: Vec<PathBuf>,
    /// Loudness of the mix as written (not measured for stems).
    pub loudness: Option<musiton_dsp::loudness::Loudness>,
    /// Sample peak of the mix as written, in dBFS (`-inf` = silent; not for stems).
    pub peak_db: Option<f64>,
    /// RMS level of the mix as written over both channels, in dBFS (not for stems).
    pub rms_db: Option<f64>,
    /// Length of the render in seconds.
    pub seconds: f64,
}

impl ExportTask {
    /// The result once finished: written files, or an error / "cancelled".
    pub fn result(&self) -> Option<Result<ExportDone, String>> {
        match self.rx.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            // The thread never started or ended early.
            Err(mpsc::TryRecvError::Disconnected) => Some(Err("The export stopped.".into())),
        }
    }
}

/// What to say after a cancelled export that had written these files.
fn cancelled(written: &[PathBuf]) -> String {
    let names: Vec<_> = written
        .iter()
        .filter_map(|f| f.file_name())
        .map(|n| n.to_string_lossy())
        .collect();
    if names.is_empty() {
        "Export cancelled.".into()
    } else {
        format!("Export cancelled. Finished before: {}", names.join(", "))
    }
}

/// File name for the stem of `track` next to `dir`.
fn stem_path(dir: &Path, song: &str, track: &str, ext: &str) -> PathBuf {
    let clean: String = track
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let name = musiton_core::files::name_for(&format!("{song} - {clean}"));
    dir.join(format!("{name}.{ext}"))
}

/// Starts an export on a worker thread.
pub fn start(
    job: ExportJob,
    project: Project,
    assets: AssetStore,
    plugins: engine_graph::PluginNodes,
    song_name: String,
) -> ExportTask {
    let progress = Arc::new(AtomicU32::new(0));
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    let (p, c) = (progress.clone(), cancel.clone());
    let spawned = std::thread::Builder::new()
        .name("musiton-export".into())
        .spawn(move || {
            profile::register_this_thread("Export");
            zone!("Export");
            let _ = tx.send(run(&job, &project, &assets, &plugins, &song_name, &p, &c));
        });
    if let Err(e) = spawned {
        tracing::error!("cannot start export thread: {e}");
    }
    ExportTask {
        progress,
        cancel,
        rx,
    }
}

fn run(
    job: &ExportJob,
    project: &Project,
    assets: &AssetStore,
    plugins: &engine_graph::PluginNodes,
    song: &str,
    progress: &AtomicU32,
    cancel: &AtomicBool,
) -> Result<ExportDone, String> {
    let sr = f64::from(project.sample_rate);
    let at = |t: Tick| {
        project
            .tempo
            .tick_to_sample(t.0 as f64, sr)
            .round()
            .max(0.0) as u64
    };
    let start = at(job.range.0);
    let end = at(job.range.1) + (f64::from(job.tail_secs.max(0.0)) * sr) as u64;
    let frames = end.saturating_sub(start) as usize;
    if frames == 0 {
        return Err("The export range is empty.".into());
    }
    // (file, project to render): the mix, or one soloed copy per track.
    let mut renders: Vec<(PathBuf, Project)> = Vec::new();
    if job.stems {
        std::fs::create_dir_all(&job.path).map_err(|e| e.to_string())?;
        for t in project
            .tracks
            .iter()
            .filter(|t| t.kind != TrackKind::Folder)
        {
            let mut solo = project.clone();
            for x in &mut solo.tracks {
                x.strip.solo = x.id == t.id;
                // Solo-safe buses (reverb returns) stay, so stems keep their effects; a
                // solo-safe source track would end up in every stem.
                x.strip.solo_safe &= x.kind == TrackKind::Bus;
            }
            let mut path = stem_path(&job.path, song, &t.name, job.options.format.extension());
            // Tracks with the same (cleaned) name get numbered files instead of one
            // overwriting the other.
            let mut n = 2;
            // Case-insensitive (Windows file names): "Kick" and "kick" are one file.
            let taken = |path: &PathBuf| {
                let name = path.to_string_lossy().to_lowercase();
                renders
                    .iter()
                    .any(|(p, _)| p.to_string_lossy().to_lowercase() == name)
            };
            while taken(&path) {
                path = stem_path(
                    &job.path,
                    song,
                    &format!("{} {n}", t.name),
                    job.options.format.extension(),
                );
                n += 1;
            }
            renders.push((path, solo));
        }
    } else {
        renders.push((job.path.clone(), project.clone()));
    }
    let total = renders.len().max(1) as f32;
    let mut written = Vec::new();
    let mut loudness = None;
    let (mut peak_db, mut rms_db) = (None, None);
    for (k, (path, p)) in renders.iter().enumerate() {
        let report =
            |x: f32| progress.store(((k as f32 + x) / total * 1000.0) as u32, Ordering::Relaxed);
        let audio = render_paced(
            p,
            assets,
            plugins,
            start,
            frames,
            &report,
            cancel,
            job.realtime,
        )
        .ok_or_else(|| cancelled(&written))?;
        write_export(path, &audio, project.sample_rate, job.options).map_err(|e| e.to_string())?;
        written.push(path.clone());
        if !job.stems {
            let gain = if job.options.normalize {
                musiton_io::export::normalize_gain(&audio)
            } else {
                1.0
            };
            let mut l = musiton_dsp::loudness::measure(&audio, sr);
            let db = 20.0 * f64::from(gain).log10();
            l.integrated = l.integrated.map(|x| x + db);
            l.true_peak += db;
            loudness = Some(l);
            let peak = audio.iter().flatten().fold(0.0_f32, |m, v| m.max(v.abs()));
            let n = audio.iter().map(Vec::len).sum::<usize>().max(1);
            let sum: f64 = audio.iter().flatten().map(|v| f64::from(*v).powi(2)).sum();
            let to_db = |x: f64| 20.0 * x.log10() + db;
            peak_db = Some(to_db(f64::from(peak)));
            rms_db = Some(to_db((sum / n as f64).sqrt()));
        }
    }
    progress.store(1000, Ordering::Relaxed);
    Ok(ExportDone {
        files: written,
        loudness,
        peak_db,
        rms_db,
        seconds: frames as f64 / sr,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_export_that_never_ran_ends_with_an_error() {
        let (tx, rx) = mpsc::channel();
        let task = ExportTask {
            progress: Arc::default(),
            cancel: Arc::default(),
            rx,
        };
        assert!(task.result().is_none());
        drop(tx);
        assert!(matches!(task.result(), Some(Err(_))));
        assert!(cancelled(&["a/Kick.wav".into()]).ends_with("Kick.wav"));
    }
    use musiton_io::export::ExportFormat;

    /// A frozen track sounds like the live one: instrument with look-ahead effect, device
    /// automation, volume and pan (which stay live).
    #[test]
    fn a_frozen_track_sounds_the_same() {
        use musiton_core::ids::{AssetId, DeviceId};
        use musiton_project::{DeviceSlot, Frozen};
        let mut p = sweep_project();
        let t = &mut p.tracks[0];
        t.devices.push(DeviceSlot::builtin(DeviceId(8), "limiter"));
        t.strip.gain_db = -7.0;
        t.strip.pan = 0.4;
        let id = t.id;
        let mut assets = AssetStore::default();
        let plugins = engine_graph::PluginNodes::default();
        let go = AtomicBool::new(false);
        let audio = render_track(&p, &assets, &plugins, id, &|_| (), &go).unwrap();
        // The release after the last note is kept, silence is not.
        let secs = audio.frames() as f64 / f64::from(audio.sample_rate);
        assert!(secs > 4.0 && secs < 8.0, "{secs}");
        assets.insert(AssetId(9), audio);

        let latency = {
            let sr = p.sample_rate as f32;
            let g = engine_graph::build(&p, &assets, &plugins, sr, BLOCK, 0).unwrap();
            g.latency as usize
        };
        assert!(latency > 0);
        let frames = 5 * p.sample_rate as usize;
        let render = |p: &Project, frames| {
            render_project(p, &assets, &plugins, 0, frames, &|_| (), &go).unwrap()
        };
        let live = render(&p, frames + latency);
        p.tracks[0].frozen = Some(Box::new(Frozen::new(&p, AssetId(9))));
        let frozen = render(&p, frames);
        let worst = live
            .iter()
            .zip(&frozen)
            .flat_map(|(l, f)| l[latency..].iter().zip(f).map(|(a, b)| (a - b).abs()))
            .fold(0.0, f32::max);
        let peak = frozen.iter().flatten().fold(0.0_f32, |m, v| m.max(v.abs()));
        assert!(peak > 0.02, "{peak}");
        assert!(worst < peak * 1.0e-3, "{worst} of {peak}");
        // Another tempo: the devices play again.
        p.tempo = musiton_core::TempoMap::constant(90.0);
        let sr = p.sample_rate as f32;
        let g = engine_graph::build(&p, &assets, &plugins, sr, BLOCK, 0).unwrap();
        assert!(g.latency > 0);
    }

    /// A compressor that listens to a bus, which only gets its sound from a send, ducks the
    /// frozen track like the live one.
    #[test]
    fn a_frozen_track_keeps_its_ducking() {
        use musiton_core::ids::{AssetId, ClipId, DeviceId, TrackId};
        use musiton_devices::effects::compressor::id;
        use musiton_project::{AudioClip, DeviceSlot, SendRoute, Track};
        let mut p = sweep_project();
        let sr = p.sample_rate as usize;
        let mut assets = AssetStore::default();
        let hits = (0..4 * sr).map(|i| if i % (sr / 2) < sr / 10 { 1.0 } else { 0.0 });
        assets.insert(
            AssetId(2),
            musiton_core::audio::AudioData {
                sample_rate: p.sample_rate,
                channels: vec![hits.collect()],
            },
        );
        let (kick, bus) = (TrackId(21), TrackId(22));
        let mut comp = DeviceSlot::builtin(DeviceId(9), "compressor");
        comp.set_param(id::THRESHOLD, Some(-50.0));
        comp.set_param(id::RATIO, Some(20.0));
        comp.sidechain = Some(bus);
        let synth = p.tracks[0].id;
        p.tracks[0].devices.push(comp);
        let mut source = Track {
            id: kick,
            clips: vec![Clip::Audio(AudioClip {
                id: ClipId(30),
                asset: AssetId(2),
                start: Tick(0),
                length: Tick(8 * musiton_core::PPQ),
                ..AudioClip::default()
            })],
            ..Track::default()
        };
        source.strip.gain_db = -200.0;
        source.strip.sends = vec![SendRoute {
            target: bus,
            level_db: 0.0,
            pre_fader: true,
        }];
        let mut middle = Track {
            id: bus,
            kind: TrackKind::Bus,
            ..Track::default()
        };
        middle.strip.gain_db = -200.0;
        p.tracks.extend([source, middle]);
        p.next_id = p.next_id.max(100);
        let plugins = engine_graph::PluginNodes::default();
        let go = AtomicBool::new(false);
        let frozen = |p: &Project| {
            let audio = render_track(p, &assets, &plugins, synth, &|_| (), &go).unwrap();
            audio.channels[0].clone()
        };
        let live = render_project(&p, &assets, &plugins, 0, 4 * sr, &|_| (), &go).unwrap();
        // Rendered without the two −3 dB pan laws of strip and master.
        let ducked = frozen(&p);
        let worst = live[0].iter().zip(&ducked);
        let worst = worst.map(|(l, f)| (l - f * 0.5).abs()).fold(0.0, f32::max);
        let peak = live[0].iter().fold(0.0_f32, |m, v| m.max(v.abs()));
        assert!(peak > 0.02 && worst < peak * 1.0e-3, "{worst} of {peak}");
        // Without the send there is no ducking, so the test hears the difference.
        p.tracks[1].strip.sends.clear();
        let plain = frozen(&p);
        let differs = ducked.iter().zip(&plain).any(|(a, b)| (a - b).abs() > 0.02);
        assert!(differs);
    }

    /// The filter-sweep project of the automation acceptance test.
    fn sweep_project() -> Project {
        use musiton_core::ids::{ClipId, DeviceId, TrackId};
        use musiton_core::{TempoMap, PPQ};
        use musiton_devices::polysynth::id;
        use musiton_project::{
            AutoMode, AutoPoint, AutomationLane, DeviceSlot, MidiClip, Note, ParamTarget, Track,
        };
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
        project
    }

    /// Phase 13 acceptance: a 32-bit float export (no dither, no normalize) is
    /// bit-identical to the offline golden render of the same project.
    #[test]
    fn float_export_is_bit_identical_to_the_render() {
        let project = sweep_project();
        let dir = std::env::temp_dir().join(format!("musiton-export-app-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let job = ExportJob {
            range: (Tick(0), Tick(4 * musiton_core::PPQ)),
            tail_secs: 0.0,
            options: ExportOptions {
                format: ExportFormat::Wav32Float,
                normalize: false,
                dither: false,
            },
            stems: false,
            realtime: false,
            path: dir.join("mix.wav"),
        };
        let progress = AtomicU32::new(0);
        let files = run(
            &job,
            &project,
            &AssetStore::default(),
            &engine_graph::PluginNodes::default(),
            "Song",
            &progress,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(files.loudness.is_some_and(|l| l.integrated.is_some()));
        let files = files.files;
        assert_eq!(progress.load(Ordering::Relaxed), 1000);
        let exported = musiton_io::file::decode_file(&files[0]).unwrap();
        let golden_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/golden/filter_sweep.wav");
        let golden = musiton_io::file::decode_file(&golden_path).unwrap();
        assert_eq!(exported.frames(), golden.frames());
        // Bit-identical to a direct render on this machine…
        let direct = render_project(
            &project,
            &AssetStore::default(),
            &engine_graph::PluginNodes::default(),
            0,
            exported.frames(),
            &|_| {},
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(
            exported.channels == direct,
            "export differs from the render"
        );
        // …and equal to the stored golden render within the cross-platform tolerance
        // (libm functions differ in the last bit between Windows and Linux).
        let worst = golden
            .channel(0)
            .iter()
            .zip(exported.channel(0))
            .fold(0.0_f32, |m, (g, x)| m.max((g - x).abs()));
        assert!(
            worst <= 1e-4,
            "export differs from the golden render by {worst}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_real_time_render_takes_as_long_as_the_song() {
        let project = (crate::templates::TEMPLATES[0].build)();
        let began = std::time::Instant::now();
        let out = render_paced(
            &project,
            &AssetStore::default(),
            &engine_graph::PluginNodes::default(),
            0,
            24_000,
            &|_| {},
            &AtomicBool::new(false),
            true,
        )
        .unwrap();
        assert_eq!(out[0].len(), 24_000);
        assert!(
            began.elapsed().as_secs_f32() >= 0.49,
            "{:?}",
            began.elapsed()
        );
    }

    #[test]
    fn stems_solo_each_track_and_cancel_stops() {
        let mut project = sweep_project();
        let mut second = project.tracks[0].clone();
        second.id = musiton_core::ids::TrackId(2);
        second.name = "Lead/2".into();
        // Silent: its stem must be silent although the first track plays (solo works).
        second.clips.clear();
        let mut third = second.clone();
        third.id = musiton_core::ids::TrackId(3);
        third.name = "Lead:2".into();
        project.tracks.push(second);
        project.tracks.push(third);
        let dir = std::env::temp_dir().join(format!("musiton-stems-{}", std::process::id()));
        let job = ExportJob {
            range: (Tick(0), Tick(musiton_core::PPQ)),
            tail_secs: 0.1,
            options: ExportOptions {
                format: ExportFormat::Flac24,
                normalize: true,
                dither: false,
            },
            stems: true,
            realtime: false,
            path: dir.clone(),
        };
        let files = run(
            &job,
            &project,
            &AssetStore::default(),
            &engine_graph::PluginNodes::default(),
            "Song",
            &AtomicU32::new(0),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(files.loudness.is_none());
        let files = files.files;
        assert_eq!(files.len(), 3);
        assert!(files[1].ends_with("Song - Lead_2.flac"));
        // Same cleaned name: a second file instead of overwriting the first.
        assert!(files[2].ends_with("Song - Lead_2 2.flac"));
        let a = musiton_io::file::decode_file(&files[0]).unwrap();
        assert_eq!(a.frames(), 24_000 + 4_800);
        let peak = |f: &std::path::Path| {
            let d = musiton_io::file::decode_file(f).unwrap();
            d.channels[0].iter().fold(0.0_f32, |m, s| m.max(s.abs()))
        };
        assert!(peak(&files[0]) > 0.1);
        assert!(
            peak(&files[1]) < 1e-4,
            "the silent track's stem holds only that track"
        );
        assert!(run(
            &job,
            &project,
            &AssetStore::default(),
            &engine_graph::PluginNodes::default(),
            "Song",
            &AtomicU32::new(0),
            &AtomicBool::new(true)
        )
        .is_err());
        assert_eq!(song_end(&project), Tick(8 * musiton_core::PPQ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The MCP `render`: the reported peak and RMS are those of the written WAV, a bar
    /// range has the right length, and soloed tracks are the only ones heard.
    #[test]
    fn a_render_reports_the_levels_of_the_written_file_and_solos_tracks() {
        let mut project = sweep_project();
        let mut quiet = project.tracks[0].clone();
        quiet.id = musiton_core::ids::TrackId(2);
        quiet.name = "Other".into();
        project.tracks.push(quiet);
        let dir = std::env::temp_dir().join(format!("musiton-render-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let render = |name: &str, solo: Option<u64>| {
            let mut p = project.clone();
            if let Some(id) = solo {
                for t in &mut p.tracks {
                    t.strip.solo = t.id.0 == id;
                }
            }
            let job = ExportJob {
                range: (Tick(0), Tick(2 * musiton_core::PPQ)),
                tail_secs: 0.0,
                options: ExportOptions {
                    format: ExportFormat::Wav32Float,
                    normalize: false,
                    dither: false,
                },
                stems: false,
                realtime: false,
                path: dir.join(name),
            };
            let done = run(
                &job,
                &p,
                &AssetStore::default(),
                &engine_graph::PluginNodes::default(),
                "Song",
                &AtomicU32::new(0),
                &AtomicBool::new(false),
            )
            .unwrap();
            (done, job.path)
        };
        let (both, file) = render("both.wav", None);
        let (one, _) = render("one.wav", Some(1));
        assert!((both.seconds - 1.0).abs() < 1e-9, "2 beats at 120 BPM");
        let d = musiton_io::file::decode_file(&file).unwrap();
        let peak = d
            .channels
            .iter()
            .flatten()
            .fold(0.0_f32, |m, s| m.max(s.abs()));
        let peak_db = both.peak_db.unwrap();
        assert!(
            (peak_db - 20.0 * f64::from(peak).log10()).abs() < 1e-3,
            "{peak_db}"
        );
        assert!(both.rms_db.unwrap() < peak_db);
        // Two identical tracks are 6 dB louder than one soloed.
        let diff = peak_db - one.peak_db.unwrap();
        assert!((diff - 6.02).abs() < 0.2, "{diff}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An offline render of a song with 14 polysynth tracks (with automation) runs far
    /// faster than real time. Timing is only meaningful in release builds.
    #[test]
    #[cfg_attr(debug_assertions, ignore = "timing: run with --release")]
    fn a_render_is_much_faster_than_real_time() {
        let mut project = sweep_project();
        for i in 2..=14_u64 {
            let mut t = project.tracks[0].clone();
            t.id = musiton_core::ids::TrackId(i);
            t.name = format!("Synth {i}");
            for d in &mut t.devices {
                d.id = musiton_core::ids::DeviceId(100 + i);
            }
            for l in &mut t.automation {
                if let musiton_project::ParamTarget::Device { device, .. } = &mut l.target {
                    *device = musiton_core::ids::DeviceId(100 + i);
                }
            }
            for c in &mut t.clips {
                if let Clip::Midi(m) = c {
                    m.id = musiton_core::ids::ClipId(1000 + i);
                }
            }
            project.tracks.push(t);
        }
        // Start in the middle, like a bar range: the render seeks, it does not play up to it.
        let sr = f64::from(project.sample_rate);
        let start = project
            .tempo
            .tick_to_sample((4 * musiton_core::PPQ) as f64, sr) as u64;
        let frames = (4.0 * sr) as usize; // 4 s of audio = 8 beats at 120 BPM
        let began = std::time::Instant::now();
        let out = render_project(
            &project,
            &AssetStore::default(),
            &engine_graph::PluginNodes::default(),
            start,
            frames,
            &|_| {},
            &AtomicBool::new(false),
        )
        .unwrap();
        let took = began.elapsed().as_secs_f64();
        assert_eq!(out[0].len(), frames);
        assert!(
            out[0].iter().any(|v| v.abs() > 0.001),
            "the render is silent"
        );
        let speed = 4.0 / took;
        println!("14 tracks: {speed:.1}x real time");
        assert!(
            speed >= 5.0,
            "render ran at only {speed:.1}x real time ({took:.2} s)"
        );
    }

    /// How much of each block's time real-time playback needs, block by block with the
    /// waits between them (a render without waits never lets the workers fall asleep):
    /// `cargo test --release -p musiton-app --lib paced -- --ignored --nocapture`, with
    /// `MUSITON_THREADS`, `MUSITON_PERF_SONG` (a template's name or a song file) and
    /// `MUSITON_PERF_BAR` (the first bar) and `MUSITON_PERF_BARS` (how many; over 4 lists
    /// them one by one); `MUSITON_PERF_BURST` = blocks that come at once, like from a big
    /// device buffer; `MUSITON_PERF_TRACKS` = copies of the tracks up to this number, of
    /// which `MUSITON_PERF_PLAYING` play; `MUSITON_PERF_PROFILE` = a `.trace` file to record
    /// (feature `profiling`), to see what the measuring itself costs.
    #[test]
    #[ignore = "timing measurement, run in release mode"]
    fn paced_playback() {
        use std::time::{Duration, Instant};
        let want = std::env::var("MUSITON_PERF_SONG").unwrap_or_else(|_| "House".into());
        let mut templates = crate::templates::TEMPLATES.iter();
        let mut project = match templates.find(|t| t.name.eq_ignore_ascii_case(&want)) {
            Some(t) => (t.build)(),
            None => musiton_project::load(Path::new(&want)).expect("no such template or song"),
        };
        // A big song: copies of the tracks, the first of them playing, the others silent.
        let number = |name: &str| {
            std::env::var(name)
                .ok()
                .and_then(|n| n.parse::<usize>().ok())
        };
        if let Some(tracks) = number("MUSITON_PERF_TRACKS") {
            let playing = number("MUSITON_PERF_PLAYING").unwrap_or(tracks);
            let own = project.tracks.clone();
            let own = own.iter().filter(|t| t.kind != TrackKind::Bus);
            for t in own
                .cycle()
                .take(tracks.saturating_sub(project.tracks.len()))
            {
                let (mut copy, _) = project.duplicate_track(t.id).unwrap();
                if project.tracks.len() >= playing {
                    copy.clips.clear();
                }
                project.tracks.push(copy);
            }
        }
        let bar: i64 = std::env::var("MUSITON_PERF_BAR").map_or(1, |b| b.parse().unwrap());
        let start = project.meter().bar_tick(bar - 1).0 as f64;
        let start = project
            .tempo
            .tick_to_sample(start, f64::from(project.sample_rate)) as u64;
        const FRAMES: usize = 256;
        let trace = std::env::var_os("MUSITON_PERF_PROFILE").map(PathBuf::from);
        if let Some(path) = trace {
            profile::start(profile::ProfileTarget::File(path)).unwrap();
            profile::register_this_thread("Audio");
        }
        let (assets, plugins) = Default::default();
        let (_h, mut e) = playing_engine(&project, &assets, &plugins, start).unwrap();
        if std::env::var_os("MUSITON_THREADS").is_none() {
            e.help_on_demand();
        }
        let block = Duration::from_secs_f64(FRAMES as f64 / 48_000.0);
        let mut out = vec![0.0; 2 * FRAMES];
        let mut loads: Vec<f64> = Vec::new();
        // Per bar: (mean, most), to find the expensive ones.
        let bars: u32 = std::env::var("MUSITON_PERF_BARS").map_or(4, |b| b.parse().unwrap());
        let burst: u32 = std::env::var("MUSITON_PERF_BURST").map_or(1, |b| b.parse().unwrap());
        let mut by_bar: Vec<Vec<f64>> = Vec::new();
        let meter = project.meter();
        let began = Instant::now();
        for k in 0_u32.. {
            if let Some(wait) = (block * (k - k % burst)).checked_sub(began.elapsed()) {
                std::thread::sleep(wait);
            }
            let t = Instant::now();
            e.process(&mut out, 2);
            let load = 100.0 * t.elapsed().as_secs_f64() / block.as_secs_f64();
            let pos = (start + u64::from(k) * FRAMES as u64) as f64;
            let tick = project
                .tempo
                .sample_to_tick(pos, f64::from(project.sample_rate));
            let n = (meter.bar_index(Tick(tick.round() as i64)) + 1 - bar) as usize;
            if n >= bars as usize {
                break;
            }
            by_bar.resize(by_bar.len().max(n + 1), Vec::new());
            by_bar[n].push(load);
            loads.push(load);
        }
        if bars > 4 {
            for (n, b) in by_bar.iter().enumerate() {
                let mean = b.iter().sum::<f64>() / b.len().max(1) as f64;
                let most = b.iter().fold(0.0_f64, |m, v| m.max(*v));
                println!("bar {}: mean {mean:.0} %, most {most:.0} %", bar + n as i64);
            }
        }
        if let Some(done) = profile::finish() {
            println!("profile: {:?}", done.unwrap());
        }
        loads.sort_by(f64::total_cmp);
        let at = |share: f64| loads[((loads.len() - 1) as f64 * share) as usize];
        let mean = loads.iter().sum::<f64>() / loads.len() as f64;
        println!(
            "{want}: mean {mean:.1} %, half {:.1} %, 95 of 100 {:.1} %, 99 of 100 {:.1} %, most {:.1} %",
            at(0.5), at(0.95), at(0.99), at(1.0)
        );
    }

    /// Profiling aid: `MUSITON_BENCH_SONG=<file.musiton> cargo test --release -p musiton-app
    /// bench_song -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bench_song() {
        let path = std::env::var("MUSITON_BENCH_SONG").expect("MUSITON_BENCH_SONG");
        let (from, to) = (25.0, 33.0);
        let path = std::path::PathBuf::from(path);
        let project = musiton_project::load(&path).unwrap();
        let mut assets = AssetStore::default();
        let dir = path.parent().map(Path::to_path_buf);
        let failed = assets.load_project(&project, dir.as_deref());
        println!("failed assets: {}", failed.len());
        for p in assets.missing_sfz(&project) {
            let t = std::time::Instant::now();
            match crate::assets::load_sfz_file(Path::new(&p), true) {
                Ok(l) => assets.insert_sfz(p.clone(), l),
                Err(e) => println!("sfz {p}: {e}"),
            }
            println!("sfz load {p}: {:?}", t.elapsed());
        }
        let meter = project.meter();
        let sr = f64::from(project.sample_rate);
        let at = |b: f64| {
            project
                .tempo
                .tick_to_sample(meter.at_bars(b - 1.0).0 as f64, sr)
                .round() as u64
        };
        let (a, b) = (at(from), at(to));
        let frames = (b - a) as usize;
        let t = std::time::Instant::now();
        let out = render_project(
            &project,
            &assets,
            &engine_graph::PluginNodes::default(),
            a,
            frames,
            &|_| {},
            &AtomicBool::new(false),
        )
        .unwrap();
        let took = t.elapsed().as_secs_f64();
        let secs = frames as f64 / sr;
        println!(
            "rendered {secs:.1} s in {took:.2} s = {:.1}x real time ({} frames)",
            secs / took,
            out[0].len()
        );
    }

    #[test]
    fn an_export_plays_in_the_key_of_the_song() {
        use musiton_core::ids::DeviceId;
        let mut song = sweep_project();
        let mut fx = musiton_project::DeviceSlot::builtin(DeviceId(8), "scale");
        fx.set_param(musiton_devices::midi_fx::scale::id::FOLLOW, Some(1.0));
        song.tracks[0].midi_effects.push(fx);
        let render = |p: &Project| {
            let (assets, plugins) = Default::default();
            let cancel = AtomicBool::new(false);
            render_project(p, &assets, &plugins, 0, 9_600, &|_| {}, &cancel).unwrap()
        };
        // The note is an A: right in the effect's own C major, wrong in C sharp major.
        let without = render(&song);
        song.keys = vec![musiton_core::scale::KeyMark {
            tick: Tick(0),
            root: 0,
            scale: 0,
        }]
        .into();
        assert_eq!(render(&song), without);
        song.keys = vec![musiton_core::scale::KeyMark {
            tick: Tick(0),
            root: 1,
            scale: 0,
        }]
        .into();
        assert_ne!(render(&song), without);
    }
}
