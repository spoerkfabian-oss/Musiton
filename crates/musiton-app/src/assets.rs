//! Decoded audio of the open project, waveform peaks and background importing.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::Arc;

use musiton_core::audio::{AudioData, Peaks};
use musiton_core::ids::{AssetId, DeviceId, TrackId};
use musiton_core::{TempoMap, Tick};
use musiton_devices::sfz_player::{CcMod, Crossfade, Looping, ModTarget, SfzRegion, SfzSetup};
use musiton_io::file::{import_audio, Imported};
use musiton_io::sfz::{CcTarget, LoopMode, Trigger};
use musiton_project::Project;

/// Result of a background rate conversion: per asset the converted audio (`None` = failed).
pub type Converted = Vec<(AssetId, Option<AudioData>)>;

/// Audio files of the project in memory (cloning shares the audio).
#[derive(Default, Clone)]
pub struct AssetStore {
    audio: HashMap<AssetId, Arc<AudioData>>,
    /// Copies converted to the audio device's rate (when it differs from the project's).
    playback: HashMap<AssetId, Arc<AudioData>>,
    peaks: HashMap<AssetId, Arc<Peaks>>,
    /// Time-stretched renderings of warped clips, by [`crate::warp::key`].
    warped: HashMap<u64, Arc<AudioData>>,
    /// Sample instruments by SFZ path (regions with their decoded samples).
    sfz: HashMap<String, Arc<LoadedSfz>>,
    /// Bumped whenever the set of loaded files changes (triggers a graph rebuild).
    pub generation: u64,
}

impl AssetStore {
    /// Loads every asset that `project` plays from `dir`. Returns the assets that failed.
    pub fn load_project(
        &mut self,
        project: &Project,
        dir: Option<&Path>,
    ) -> Vec<(AssetId, String)> {
        *self = Self {
            generation: self.generation + 1,
            ..Self::default()
        };
        let mut failed = Vec::new();
        let used = project.used_assets();
        for asset in project.assets.iter().filter(|a| used.contains(&a.id)) {
            // Song files only point into their own folder (relative, no `..`).
            let Some(dir) = dir.filter(|_| inside_song(&asset.file)) else {
                failed.push((asset.id, asset.file.clone()));
                continue;
            };
            match musiton_io::file::decode_file(&dir.join(&asset.file)) {
                Ok(audio) => self.insert(asset.id, audio),
                Err(e) => {
                    tracing::error!("cannot load {}: {e}", asset.file);
                    failed.push((asset.id, asset.file.clone()));
                }
            }
        }
        failed
    }

    /// Decodes the project's audio files that are not loaded yet (after restoring a song
    /// version or undoing that). Returns the ones that could not be loaded.
    pub fn load_missing(
        &mut self,
        project: &Project,
        dir: Option<&Path>,
    ) -> Vec<(AssetId, String)> {
        let mut failed = Vec::new();
        let used = project.used_assets();
        let missing: Vec<_> = project
            .assets
            .iter()
            .filter(|a| used.contains(&a.id) && !self.audio.contains_key(&a.id))
            .collect();
        for asset in missing {
            let dir = dir.filter(|_| inside_song(&asset.file));
            match dir.map(|d| musiton_io::file::decode_file(&d.join(&asset.file))) {
                Some(Ok(audio)) => self.insert(asset.id, audio),
                _ => failed.push((asset.id, asset.file.clone())),
            }
        }
        failed
    }

    /// SFZ instruments the project uses that are not loaded yet (each path once).
    pub fn missing_sfz(&self, project: &Project) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for path in project
            .tracks
            .iter()
            .filter_map(|t| t.devices.first()?.sfz())
        {
            if !self.sfz.contains_key(path) && !out.iter().any(|p| p == path) {
                out.push(path.to_owned());
            }
        }
        out
    }

    /// Adds a loaded SFZ instrument (the graph is rebuilt with it).
    pub fn insert_sfz(&mut self, path: String, loaded: LoadedSfz) {
        self.sfz.insert(path, Arc::new(loaded));
        self.generation += 1;
    }

    /// A loaded SFZ instrument.
    pub fn sfz(&self, path: &str) -> Option<&Arc<LoadedSfz>> {
        self.sfz.get(path)
    }

    /// Adds decoded audio (computes its peaks).
    pub fn insert(&mut self, id: AssetId, audio: AudioData) {
        self.peaks.insert(id, Arc::new(Peaks::compute(&audio)));
        self.audio.insert(id, Arc::new(audio));
        self.generation += 1;
    }

    /// The audio of an asset as it was loaded (at the file's own rate).
    pub fn original(&self, id: AssetId) -> Option<&Arc<AudioData>> {
        self.audio.get(&id)
    }

    /// Audio of an asset for playback at `rate`: the converted copy if there is one,
    /// otherwise the original (the clip player then interpolates).
    pub fn audio_at(&self, id: AssetId, rate: u32) -> Option<&Arc<AudioData>> {
        self.playback
            .get(&id)
            .filter(|a| a.sample_rate == rate)
            .or_else(|| self.audio.get(&id))
    }

    /// Assets that are not at `rate` and have no converted copy yet.
    pub fn needs_conversion(&self, rate: u32) -> Vec<(AssetId, Arc<AudioData>)> {
        self.audio
            .iter()
            .filter(|(id, a)| {
                a.sample_rate != rate && self.playback.get(id).is_none_or(|p| p.sample_rate != rate)
            })
            .map(|(id, a)| (*id, a.clone()))
            .collect()
    }

    /// Stores a copy converted for playback (triggers a graph rebuild).
    pub fn insert_playback(&mut self, id: AssetId, audio: AudioData) {
        if self.audio.contains_key(&id) {
            self.playback.insert(id, Arc::new(audio));
            self.generation += 1;
        }
    }

    /// The rendering of a warped clip, if it is ready.
    pub fn warped(&self, key: u64) -> Option<&Arc<AudioData>> {
        self.warped.get(&key)
    }

    /// Stores the rendering of a warped clip (triggers a graph rebuild).
    pub fn insert_warped(&mut self, key: u64, audio: AudioData) {
        self.warped.insert(key, Arc::new(audio));
        self.generation += 1;
    }

    /// Drops renderings that are no longer in `keys`.
    pub fn keep_warped(&mut self, keys: &std::collections::HashSet<u64>) {
        self.warped.retain(|k, _| keys.contains(k));
    }

    /// Waveform peaks of all loaded assets.
    pub fn peaks(&self) -> &HashMap<AssetId, Arc<Peaks>> {
        &self.peaks
    }
}

/// Where imported audio should go.
#[derive(Debug, Clone, Copy)]
pub enum ImportTarget {
    /// A clip.
    Clip {
        /// Track to put it on; `None` creates a new audio track.
        track: Option<TrackId>,
        /// Its start.
        at: Tick,
    },
    /// The sampler of a track, or a pad of its drum rack.
    Sampler {
        /// The track.
        track: TrackId,
        /// The key of the pad, when the user chose one.
        key: Option<u8>,
    },
    /// The room of a convolution reverb.
    Room {
        /// Its track.
        track: TrackId,
        /// The reverb.
        device: DeviceId,
    },
}

/// A finished background import.
pub struct ImportDone {
    /// The source file.
    pub source: PathBuf,
    /// Where it goes.
    pub target: ImportTarget,
    /// The result.
    pub result: Result<Imported, String>,
    /// What the audio of a clip is (tempo, key).
    pub heard: Option<musiton_dsp::analysis::Analysis>,
    /// The note of a sample for a sampler.
    pub note: Option<musiton_dsp::analysis::Note>,
}

/// Runs imports on worker threads so the UI never blocks.
pub struct Importer {
    tx: mpsc::Sender<ImportDone>,
    rx: mpsc::Receiver<ImportDone>,
    running: usize,
}

impl Default for Importer {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self { tx, rx, running: 0 }
    }
}

impl Importer {
    /// Starts importing `source` into `project_dir` for `target`.
    pub fn start(
        &mut self,
        source: PathBuf,
        project_dir: PathBuf,
        rate: u32,
        target: ImportTarget,
    ) {
        let tx = self.tx.clone();
        self.running += 1;
        let spawned = std::thread::Builder::new()
            .name("musiton-import".into())
            .spawn(move || {
                let result = import_audio(&source, &project_dir, rate).map_err(|e| e.to_string());
                let name = crate::sample_index::file_name(&source);
                let audio = result.as_ref().ok().map(|i| &i.audio);
                let heard = audio
                    .filter(|_| matches!(target, ImportTarget::Clip { .. }))
                    .map(|a| crate::sample_index::listen(a, true, &name));
                let note = audio
                    .filter(|_| matches!(target, ImportTarget::Sampler { .. }))
                    .and_then(|a| crate::sample_index::note_of(a, &name));
                let _ = tx.send(ImportDone {
                    source,
                    target,
                    result,
                    heard,
                    note,
                });
            });
        if let Err(e) = spawned {
            self.running -= 1;
            tracing::error!("cannot start import thread: {e}");
        }
    }

    /// Imports that finished since the last call.
    pub fn finished(&mut self) -> Vec<ImportDone> {
        let done: Vec<ImportDone> = self.rx.try_iter().collect();
        self.running -= done.len().min(self.running);
        done
    }

    /// Number of imports still running.
    pub fn running(&self) -> usize {
        self.running
    }
}

/// Why a sample instrument was not loaded.
#[derive(Debug, Clone, PartialEq)]
pub enum SfzFail {
    /// It takes this much memory and so much is free (bytes): the user decides.
    Large {
        /// Memory its samples take.
        need: u64,
        /// Memory that is free.
        free: u64,
    },
    /// It cannot be read.
    Broken(String),
}

impl std::fmt::Display for SfzFail {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let gb = |bytes: u64| bytes as f64 / (1u64 << 30) as f64;
        match self {
            Self::Large { need, free } => write!(
                f,
                "it needs about {:.1} GB of memory; {:.1} GB are free",
                gb(*need),
                gb(*free)
            ),
            Self::Broken(e) => f.write_str(e),
        }
    }
}

impl From<String> for SfzFail {
    fn from(e: String) -> Self {
        Self::Broken(e)
    }
}

/// A finished background SFZ load: the path and the instrument or why there is none.
pub type SfzDone = (String, Result<LoadedSfz, SfzFail>);

/// Samples up to this size (bytes) load without a question if half of the free memory holds
/// them.
const LARGE_INSTRUMENT: u64 = 2 << 30;

/// Asks the user before samples of `need` bytes fill the memory.
fn check_memory(need: u64) -> Result<(), SfzFail> {
    // Small ones never ask; finding out what is free takes a moment.
    if need < LARGE_INSTRUMENT / 8 {
        return Ok(());
    }
    let Ok(mut system) = sysinfo::System::new() else {
        return Ok(());
    };
    system.refresh_memory();
    let free = system.available_memory();
    if need > LARGE_INSTRUMENT || need > free / 2 {
        return Err(SfzFail::Large { need, free });
    }
    Ok(())
}

/// Memory the decoded sample files take.
fn memory_of(files: &[PathBuf]) -> u64 {
    // Compressed files grow to about ten times their size: where even that is little, the
    // files need not be opened.
    let size = |f: &PathBuf| std::fs::metadata(f).map_or(0, |m| m.len());
    let most = files.iter().map(size).sum::<u64>().saturating_mul(16);
    if most < LARGE_INSTRUMENT / 8 {
        return most;
    }
    let decoded = |f: &PathBuf| musiton_io::file::decoded_size(f).unwrap_or(size(f) * 4);
    files.iter().map(decoded).sum()
}

/// Reads SFZ instruments on worker threads (large libraries take seconds to decode).
pub struct SfzLoader {
    tx: mpsc::Sender<SfzDone>,
    rx: mpsc::Receiver<SfzDone>,
    pending: Vec<String>,
}

impl Default for SfzLoader {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            tx,
            rx,
            pending: Vec::new(),
        }
    }
}

impl SfzLoader {
    /// Starts loading `path` unless it is already loading. Very large ones are not loaded
    /// ([`SfzFail::Large`]) unless the user wants them `anyway`.
    pub fn start(&mut self, path: String, anyway: bool) {
        if self.pending.contains(&path) {
            return;
        }
        let tx = self.tx.clone();
        let p = path.clone();
        let spawned = std::thread::Builder::new()
            .name("musiton-sfz".into())
            .spawn(move || {
                let result = load_sfz_file(Path::new(&p), anyway);
                let _ = tx.send((p, result));
            });
        match spawned {
            Ok(_) => self.pending.push(path),
            Err(e) => tracing::error!("cannot start SFZ loading thread: {e}"),
        }
    }

    /// Loads that finished since the last call.
    pub fn finished(&mut self) -> Vec<SfzDone> {
        let done: Vec<SfzDone> = self.rx.try_iter().collect();
        self.pending.retain(|p| done.iter().all(|(d, _)| d != p));
        done
    }

    /// Whether any instrument is still loading.
    pub fn busy(&self) -> bool {
        !self.pending.is_empty()
    }
}

/// Where a recorded take goes on the timeline: (start, end, frames to skip at the file
/// start). The take was captured at song sample `start`; it is moved `latency` frames
/// earlier. `None` if nothing remains after compensation.
pub fn place_take(
    tempo: &TempoMap,
    start: u64,
    frames: usize,
    latency: i64,
    sample_rate: f64,
) -> Option<(Tick, Tick, u64)> {
    let first = start as i64 - latency;
    let skip = (-first).max(0) as u64;
    let last = first + frames as i64;
    if last <= 0 {
        return None;
    }
    let at = |s: i64| Tick(tempo.sample_to_tick(s.max(0) as f64, sample_rate).round() as i64);
    let (a, b) = (at(first), at(last));
    (b.0 > a.0).then_some((a, b, skip))
}

/// A path from a song file that stays inside the song folder (relative, no `..`).
pub fn inside_song(rel: &str) -> bool {
    let p = std::path::Path::new(rel);
    !rel.is_empty()
        && p.is_relative()
        && p.components().all(|c| {
            matches!(
                c,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_core::PPQ;

    #[test]
    fn playback_copies_are_used_only_at_their_rate() {
        let mut store = AssetStore::default();
        let id = AssetId(1);
        let tone = |rate: u32| AudioData {
            sample_rate: rate,
            channels: vec![vec![0.25; rate as usize / 10]],
        };
        store.insert(id, tone(48_000));
        assert!(store.needs_conversion(48_000).is_empty());
        assert_eq!(store.needs_conversion(44_100).len(), 1);
        let gen = store.generation;
        let converted = musiton_io::file::resample(tone(48_000), 44_100).unwrap();
        store.insert_playback(id, converted);
        assert!(store.generation > gen);
        assert!(store.needs_conversion(44_100).is_empty());
        assert_eq!(store.audio_at(id, 44_100).unwrap().sample_rate, 44_100);
        // Export at the project rate still gets the original.
        assert_eq!(store.audio_at(id, 48_000).unwrap().sample_rate, 48_000);
        // Another device rate needs a new conversion.
        assert_eq!(store.needs_conversion(96_000).len(), 1);
    }

    #[test]
    fn takes_move_earlier_by_the_latency() {
        let tempo = TempoMap::constant(120.0);
        // Captured at beat 2 (24 000) plus 480 frames latency → placed exactly on beat 2.
        let (a, b, skip) = place_take(&tempo, 24_480, 24_000, 480, 48_000.0).unwrap();
        assert_eq!((a, b, skip), (Tick(PPQ), Tick(2 * PPQ), 0));
        // A take that starts at 0 loses its first `latency` frames instead.
        let (a, _, skip) = place_take(&tempo, 0, 1000, 300, 48_000.0).unwrap();
        assert_eq!((a, skip), (Tick(0), 300));
        assert!(place_take(&tempo, 0, 100, 300, 48_000.0).is_none());
    }
}

/// An SFZ instrument ready to play: regions with decoded samples and its settings.
#[derive(Debug, Clone, Default)]
pub struct LoadedSfz {
    /// The playable regions.
    pub regions: Vec<SfzRegion>,
    /// Key switches and controller start values.
    pub setup: SfzSetup,
    /// Regions left out because their sample file could not be read or is none of the library.
    pub skipped: usize,
}

/// The instrument path of preset `bank`:`program` of the SoundFont `file`
/// (`<file>#<bank>:<program>`), as the sample instrument stores it.
pub fn sf2_path(file: &Path, bank: u16, program: u16) -> String {
    format!("{}#{bank}:{program}", file.display())
}

/// The SoundFont file, bank and program of an instrument path made by [`sf2_path`].
pub fn parse_sf2_path(path: &str) -> Option<(PathBuf, u16, u16)> {
    let (file, preset) = path.rsplit_once('#')?;
    let (bank, program) = preset.split_once(':')?;
    if !file.to_ascii_lowercase().ends_with(".sf2") {
        return None;
    }
    Some((
        PathBuf::from(file),
        bank.parse().ok()?,
        program.parse().ok()?,
    ))
}

/// Builds playable regions for a SoundFont preset. A missing preset falls back to the
/// first program of its kind (drum kit 0 or the same program in bank 0).
fn load_sf2(file: &Path, bank: u16, program: u16, anyway: bool) -> Result<LoadedSfz, SfzFail> {
    use musiton_io::sf2::SoundFont;
    let sf = SoundFont::open(file).map_err(|e| e.to_string())?;
    let zones = sf
        .zones(bank, program)
        .or_else(|_| {
            if bank == 128 {
                sf.zones(128, 0)
            } else {
                sf.zones(0, program)
            }
        })
        .map_err(|e| e.to_string())?;
    if !anyway {
        let used: std::collections::HashSet<usize> = zones.iter().map(|z| z.sample).collect();
        let frames: u64 = used.into_iter().map(|i| sf.sample_frames(i)).sum();
        check_memory(frames.saturating_mul(4))?;
    }
    let mut samples: HashMap<usize, Arc<AudioData>> = HashMap::new();
    let mut out = Vec::with_capacity(zones.len());
    for z in zones {
        let audio = match samples.get(&z.sample) {
            Some(a) => a.clone(),
            None => {
                let a = Arc::new(sf.sample(file, z.sample).map_err(|e| e.to_string())?);
                samples.insert(z.sample, a.clone());
                a
            }
        };
        let looped = z.loop_points.1 > z.loop_points.0 + 1;
        out.push(SfzRegion {
            keys: z.keys,
            vels: (z.vels.0.max(1), z.vels.1.max(1)),
            keycenter: f32::from(z.root_key),
            keytrack: z.scale_tuning,
            tune: z.tune,
            // Players scale SoundFont attenuation by 0.4, as banks are voiced for that.
            volume_db: -0.4 * z.attenuation_db,
            pan: z.pan * 100.0,
            attack: z.attack,
            hold: z.hold,
            decay: z.decay,
            sustain: z.sustain,
            release: z.release,
            offset: u64::from(z.start),
            end: Some(u64::from(z.end.saturating_sub(1))),
            looping: match z.loop_mode {
                1 if looped => Looping::Continuous,
                3 if looped => Looping::Sustain,
                _ => Looping::None,
            },
            loop_points: looped
                .then(|| (u64::from(z.loop_points.0), u64::from(z.loop_points.1) - 1)),
            group: i64::from(z.exclusive_class),
            off_by: i64::from(z.exclusive_class),
            ..SfzRegion::new(audio)
        });
    }
    if out.is_empty() {
        return Err("the preset has no playable sounds".to_owned().into());
    }
    Ok(LoadedSfz {
        regions: out,
        setup: SfzSetup::default(),
        skipped: 0,
    })
}

/// Reads `path` and builds playable regions; every sample file is decoded once. Regions
/// whose sample cannot be read are left out (logged). A SoundFont preset path (see
/// [`sf2_path`]) loads that preset. Very large instruments are refused unless `anyway`.
pub fn load_sfz_file(path: &Path, anyway: bool) -> Result<LoadedSfz, SfzFail> {
    if let Some((file, bank, program)) = parse_sf2_path(&path.to_string_lossy()) {
        return load_sf2(&file, bank, program, anyway);
    }
    let inst = musiton_io::sfz::read_sfz(path).map_err(|e| e.to_string())?;
    if !anyway {
        check_memory(memory_of(&inst.samples()))?;
    }
    let setup = SfzSetup {
        keyswitch_range: inst.sw_range,
        keyswitch_default: inst.sw_default,
        cc_defaults: inst.cc_defaults.clone(),
    };
    let mut audio: HashMap<PathBuf, Option<Arc<AudioData>>> = HashMap::new();
    let mut out = Vec::with_capacity(inst.regions.len());
    let total = inst.regions.len() + inst.outside;
    for r in inst.regions {
        let sample = audio
            .entry(r.sample.clone())
            .or_insert_with(|| match musiton_io::file::decode_file(&r.sample) {
                Ok(a) => Some(Arc::new(a)),
                Err(e) => {
                    tracing::warn!("SFZ sample {} unreadable: {e}", r.sample.display());
                    None
                }
            })
            .clone();
        let Some(sample) = sample else { continue };
        out.push(SfzRegion {
            keys: (r.lokey, r.hikey),
            vels: (r.lovel.max(1), r.hivel),
            keycenter: r.pitch_keycenter,
            keytrack: r.pitch_keytrack,
            tune: r.tune,
            volume_db: r.volume,
            pan: r.pan,
            veltrack: r.amp_veltrack,
            attack: r.ampeg_attack,
            decay: r.ampeg_decay,
            sustain: r.ampeg_sustain / 100.0,
            release: r.ampeg_release,
            offset: r.offset,
            on_release: r.trigger == Trigger::Release,
            looping: match r.loop_mode {
                LoopMode::NoLoop => Looping::None,
                LoopMode::OneShot => Looping::OneShot,
                LoopMode::Continuous => Looping::Continuous,
                LoopMode::Sustain => Looping::Sustain,
            },
            loop_points: r.loop_start.zip(r.loop_end),
            seq_length: r.seq_length,
            seq_position: r.seq_position,
            rand: (r.lorand, r.hirand),
            group: r.group,
            off_by: r.off_by,
            keyswitch: r.sw_last,
            cc_ranges: r.cc_ranges,
            end: r.end,
            hold: r.ampeg_hold,
            vel_curve: r.amp_velcurve,
            cc_mods: r
                .cc_mods
                .iter()
                .map(|m| CcMod {
                    target: match m.target {
                        CcTarget::Amplitude => ModTarget::Amplitude,
                        CcTarget::Volume => ModTarget::Volume,
                        CcTarget::Offset => ModTarget::Offset,
                        CcTarget::Attack => ModTarget::Attack,
                        CcTarget::Hold => ModTarget::Hold,
                        CcTarget::Decay => ModTarget::Decay,
                        CcTarget::Sustain => ModTarget::Sustain,
                        CcTarget::Release => ModTarget::Release,
                    },
                    cc: m.cc,
                    depth: m.depth,
                })
                .collect(),
            crossfades: r
                .crossfades
                .iter()
                .map(|&(cc, lo, hi, fade_in)| Crossfade {
                    cc,
                    lo,
                    hi,
                    fade_in,
                })
                .collect(),
            rt_decay: r.rt_decay,
            ..SfzRegion::new(sample)
        });
    }
    if out.is_empty() {
        let text = "no playable regions (are the sample files next to it?)";
        return Err(text.to_owned().into());
    }
    Ok(LoadedSfz {
        skipped: total - out.len(),
        regions: out,
        setup,
    })
}

#[cfg(test)]
mod sfz_tests {
    use super::*;

    #[test]
    fn very_large_instruments_ask_first() {
        assert_eq!(check_memory(1 << 20), Ok(()));
        let huge = check_memory(1 << 50).unwrap_err();
        assert!(matches!(huge, SfzFail::Large { need, free } if need == 1 << 50 && free > 0));
        assert!(huge.to_string().starts_with("it needs about 1048576.0 GB"));
        // The header says how long a file is.
        let path = std::env::temp_dir().join(format!("musiton-size-{}.wav", std::process::id()));
        let audio = AudioData {
            sample_rate: 48_000,
            channels: vec![vec![0.1; 1000]; 2],
        };
        musiton_io::file::write_wav(&audio, &path).unwrap();
        assert_eq!(musiton_io::file::decoded_size(&path), Some(8000));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn soundfont_preset_paths_round_trip() {
        let p = sf2_path(Path::new("/lib/GM #1.sf2"), 128, 25);
        assert_eq!(p, "/lib/GM #1.sf2#128:25");
        assert_eq!(
            parse_sf2_path(&p),
            Some((PathBuf::from("/lib/GM #1.sf2"), 128, 25))
        );
        assert_eq!(parse_sf2_path("/lib/piano.sfz"), None);
        assert_eq!(parse_sf2_path("/lib/a#b.sfz"), None);
    }
    use musiton_io::export::{write_export, ExportFormat, ExportOptions};

    #[test]
    fn an_sfz_instrument_loads_and_plays_in_a_song() {
        let dir = std::env::temp_dir().join(format!("musiton-sfz-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("samples")).unwrap();
        let tone: Vec<f32> = (0..24_000)
            .map(|i| (std::f32::consts::TAU * 440.0 * i as f32 / 48_000.0).sin() * 0.5)
            .collect();
        let opts = ExportOptions {
            format: ExportFormat::Wav24,
            normalize: false,
            dither: false,
        };
        write_export(&dir.join("samples/a4.wav"), &[tone], 48_000, opts).unwrap();
        let sfz = dir.join("test.sfz");
        std::fs::write(
            &sfz,
            "<control> default_path=samples/\n<region> sample=a4.wav pitch_keycenter=69 ampeg_release=0.1\n<region> sample=missing.wav lokey=0 hikey=10\n",
        )
        .unwrap();
        let path = sfz.to_string_lossy().into_owned();
        let mut assets = AssetStore::default();
        let loaded = load_sfz_file(Path::new(&path), false).unwrap();
        assert_eq!(loaded.regions.len(), 1, "the missing sample is skipped");
        assets.insert_sfz(path.clone(), loaded);

        let mut project = crate::templates::assemble(None, 120.0, 1, 1, || {
            vec![crate::templates::Part {
                name: "Piano",
                color: [0, 0, 0],
                trim_db: 0.0,
                instrument: musiton_devices::SFZ,
                params: Vec::new(),
                effects: Vec::new(),
                notes: vec![crate::templates::note(69, 100, 0, 480)],
            }]
        });
        if let Some(musiton_project::DeviceSlot {
            kind: musiton_project::DeviceKind::Builtin { sfz, .. },
            ..
        }) = project.tracks[0].devices.first_mut()
        {
            *sfz = Some(path.clone());
        }
        assert!(assets.missing_sfz(&project).is_empty());
        assert_eq!(
            AssetStore::default().missing_sfz(&project),
            vec![path.clone()]
        );
        let out = crate::export::render_project(
            &project,
            &assets,
            &crate::engine_graph::PluginNodes::default(),
            0,
            24_000,
            &|_| {},
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap();
        let peak = out[0].iter().fold(0.0_f32, |m, s| m.max(s.abs()));
        assert!(peak > 0.05, "peak {peak}");

        // In the background: the loader reports the same instrument, once per path.
        let mut loader = SfzLoader::default();
        loader.start(path.clone(), false);
        loader.start(path.clone(), false);
        assert!(loader.busy());
        let mut done = Vec::new();
        for _ in 0..500 {
            done.extend(loader.finished());
            if !loader.busy() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(!loader.busy());
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].0, path);
        assert_eq!(done[0].1.as_ref().map(|l| l.regions.len()), Ok(1));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
