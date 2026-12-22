//! What Musiton heard in sample files: tempo, key, note and how they sound. One worker
//! thread listens to the files the browser shows and those a search for similar sounds
//! needs, and remembers the results in a file, so each sample is only read once.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use musiton_core::audio::AudioData;
use musiton_dsp::analysis::{self, Analysis, Key, Note, Source};
use musiton_io::file::AudioFileError;
use musiton_project::{key_name, NOTE_NAMES};
use serde::{Deserialize, Serialize};

/// Number of the analysis; results of another one are thrown away.
const VERSION: u32 = 1;
/// Most results remembered in the file.
const MAX_REMEMBERED: usize = 50_000;
/// Only the start of a file is read (seconds).
const LISTEN_SECS: f64 = 60.0;
/// Of a one-shot only this much is needed for its note (seconds).
const NOTE_SECS: f64 = 4.0;
/// Time between two writes of the file.
const SAVE_EVERY: Duration = Duration::from_secs(30);

/// Listens to audio, at most its first minute. `whole` = it is a complete file; `name` =
/// the file's name.
pub fn listen(audio: &AudioData, whole: bool, name: &str) -> Analysis {
    let mono = mono(audio, LISTEN_SECS);
    let whole = whole && mono.len() == audio.frames();
    analysis::analyze(&mono, audio.sample_rate as f32, whole, name)
}

/// Only the note of a one-shot, from its first seconds (quick enough for the window's
/// thread).
pub fn note_of(audio: &AudioData, name: &str) -> Option<Note> {
    analysis::note(&mono(audio, NOTE_SECS), audio.sample_rate as f32, name)
}

/// The first `seconds`, all channels mixed; broken samples are silent.
fn mono(audio: &AudioData, seconds: f64) -> Vec<f32> {
    let most = (seconds * f64::from(audio.sample_rate)) as usize;
    let mut mono = vec![0.0_f32; audio.frames().min(most)];
    for c in &audio.channels {
        for (m, s) in mono.iter_mut().zip(c).filter(|(_, s)| s.is_finite()) {
            *m += s / audio.channels.len() as f32;
        }
    }
    mono
}

/// File name of `path` as text.
pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// A key as text ("F#m").
pub fn key_text(key: Key) -> String {
    let root = NOTE_NAMES[usize::from(key.root % 12)];
    format!("{root}{}", if key.minor { "m" } else { "" })
}

/// A tempo as text ("140", "87.5").
pub fn tempo_text(bpm: f64) -> String {
    let text = format!("{bpm:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Short label of a sample: "140 Fm" for a loop, "F1" for a one-shot.
pub fn label(a: &Analysis) -> String {
    let tempo = a.tempo.map(|(bpm, _)| tempo_text(bpm));
    let key = a.key.map(|(k, _)| key_text(k));
    let note = a.note.filter(|_| key.is_none()).map(|n| key_name(n.key));
    let parts: Vec<String> = [tempo, key, note].into_iter().flatten().collect();
    parts.join(" ")
}

/// The label in words, with where it comes from.
pub fn describe(a: &Analysis) -> String {
    let from = |s: Source| match s {
        Source::Heard => "heard",
        Source::Name => "from the file name",
    };
    let mut lines = Vec::new();
    if let Some((bpm, s)) = a.tempo {
        lines.push(format!("Tempo {} BPM ({})", tempo_text(bpm), from(s)));
    }
    if let Some((key, s)) = a.key {
        lines.push(format!("Key {} ({})", key_text(key), from(s)));
    }
    if let Some(n) = a.note {
        lines.push(format!("Note {} ({})", note_text(n), from(Source::Heard)));
    }
    lines.join("\n")
}

/// A note with its cents when they matter ("F1 +12 cents").
pub fn note_text(n: Note) -> String {
    if n.cents.abs() < 5.0 {
        key_name(n.key)
    } else {
        format!("{} {:+.0} cents", key_name(n.key), n.cents)
    }
}

/// How a file looked when it was read; another size or time = another sound.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Stamp {
    size: u64,
    /// Milliseconds since 1970.
    changed: u64,
}

impl Stamp {
    fn of(path: &Path) -> Option<Self> {
        let m = std::fs::metadata(path).ok()?;
        let changed = m.modified().ok()?.duration_since(SystemTime::UNIX_EPOCH);
        Some(Self {
            size: m.len(),
            changed: changed.map_or(0, |d| d.as_millis() as u64),
        })
    }
}

/// An [`Analysis`] as it is written to the file.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Stored {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    is_loop: bool,
    /// (BPM, from the name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tempo: Option<(f64, bool)>,
    /// (Root, minor, from the name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key: Option<(u8, bool, bool)>,
    /// (Key, cents).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note: Option<(u8, f32)>,
    /// In hundredths, to keep the file small.
    sound: Vec<i16>,
}

impl Stored {
    fn of(a: &Analysis) -> Self {
        let named = |s: Source| s == Source::Name;
        Self {
            is_loop: a.is_loop,
            tempo: a.tempo.map(|(bpm, s)| (bpm, named(s))),
            key: a.key.map(|(k, s)| (k.root, k.minor, named(s))),
            note: a.note.map(|n| (n.key, n.cents)),
            sound: a
                .features
                .iter()
                .map(|f| (f * 100.0).round() as i16)
                .collect(),
        }
    }

    fn analysis(&self) -> Option<Analysis> {
        let source = |named| if named { Source::Name } else { Source::Heard };
        let sound: Vec<f32> = self.sound.iter().map(|v| f32::from(*v) / 100.0).collect();
        Some(Analysis {
            is_loop: self.is_loop,
            tempo: self.tempo.map(|(bpm, n)| (bpm, source(n))),
            key: self
                .key
                .map(|(root, minor, n)| (Key { root, minor }, source(n))),
            note: self.note.map(|(key, cents)| Note { key, cents }),
            features: sound.try_into().ok()?,
        })
    }
}

/// The file with all results.
#[derive(Default, Serialize, Deserialize)]
struct Memory {
    version: u32,
    /// `None` = the file cannot be read as audio.
    files: HashMap<PathBuf, (Stamp, Option<Stored>)>,
}

/// A result: `None` when the file cannot be read.
type Heard = Option<Arc<Analysis>>;

/// Files waiting for the worker.
#[derive(Default)]
struct Queue {
    /// Shown in the browser: the newest first.
    shown: Vec<PathBuf>,
    /// For a search of similar sounds: in order.
    searched: VecDeque<PathBuf>,
    /// Musiton is closing.
    stop: bool,
}

/// Shared between the window, the worker and the assistant's searches.
#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    work: Condvar,
    memory: Mutex<Memory>,
    /// Results remembered since the last save.
    unsaved: AtomicBool,
    recording: AtomicBool,
    playing: AtomicBool,
    file: Option<PathBuf>,
}

/// The data stays usable when a thread panicked while it held the lock.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    /// The result for `path`, remembered or by listening to it now.
    fn hear(&self, path: &Path) -> Heard {
        let stamp = Stamp::of(path)?;
        let known = lock(&self.memory)
            .files
            .get(path)
            .filter(|(s, _)| *s == stamp)
            .map(|(_, stored)| stored.clone());
        if let Some(stored) = known {
            return stored.as_ref().and_then(Stored::analysis).map(Arc::new);
        }
        let started = Instant::now();
        // A damaged file must not end the worker.
        let heard = std::panic::catch_unwind(|| {
            let (audio, whole) = musiton_io::file::decode_start(path, LISTEN_SECS)?;
            Ok(listen(&audio, whole, &file_name(path)))
        });
        let heard = match heard {
            Ok(Ok(a)) => Some(a),
            // Locked or out of reach right now: may work the next time.
            Ok(Err(AudioFileError::Io(_))) => return None,
            Ok(Err(_)) | Err(_) => None,
        };
        // Other names cannot be written to the file.
        if path.to_str().is_some() {
            let stored = heard.as_ref().map(Stored::of);
            lock(&self.memory)
                .files
                .insert(path.to_path_buf(), (stamp, stored));
            self.unsaved.store(true, Ordering::Relaxed);
        }
        if self.playing.load(Ordering::Relaxed) {
            // Leaves the processor to the song half of the time.
            std::thread::sleep(started.elapsed().min(Duration::from_secs(2)));
        }
        heard.map(Arc::new)
    }

    /// Reads the results of earlier sessions; a broken or old file counts as empty.
    fn load(&self) {
        let read = self.file.as_ref().and_then(|f| std::fs::read(f).ok());
        let old: Option<Memory> = read.and_then(|b| serde_json::from_slice(&b).ok());
        if let Some(old) = old.filter(|m| m.version == VERSION) {
            let mut memory = lock(&self.memory);
            for (path, entry) in old.files {
                memory.files.entry(path).or_insert(entry);
            }
        }
    }

    /// Writes the results when there are new ones.
    fn save(&self) {
        let Some(file) = &self.file else { return };
        if !self.unsaved.swap(false, Ordering::Relaxed) {
            return;
        }
        let bytes = {
            let mut memory = lock(&self.memory);
            memory.version = VERSION;
            let too_many = memory.files.len().saturating_sub(MAX_REMEMBERED);
            if too_many > 0 {
                // The files that were changed longest ago make room.
                let mut by_age: Vec<(u64, PathBuf)> = memory
                    .files
                    .iter()
                    .map(|(p, (s, _))| (s.changed, p.clone()))
                    .collect();
                by_age.sort();
                for (_, p) in by_age.into_iter().take(too_many) {
                    memory.files.remove(&p);
                }
            }
            serde_json::to_vec(&*memory)
        };
        let written = bytes.map_err(std::io::Error::other).and_then(|bytes| {
            if let Some(dir) = file.parent() {
                std::fs::create_dir_all(dir)?;
            }
            musiton_project::write_atomic(file, &bytes)
        });
        if let Err(e) = written {
            self.unsaved.store(true, Ordering::Relaxed);
            tracing::warn!("cannot remember the sample analysis: {e}");
        }
    }

    /// The worker: one file after the other until Musiton closes.
    fn run(&self, results: &mpsc::Sender<(PathBuf, Heard)>) {
        self.load();
        let mut saved = Instant::now();
        loop {
            let mut queue = lock(&self.queue);
            let next = loop {
                if queue.stop {
                    return;
                }
                if !self.recording.load(Ordering::Relaxed) {
                    if let Some(p) = queue.shown.pop().or_else(|| queue.searched.pop_front()) {
                        break Some(p);
                    }
                    if self.unsaved.load(Ordering::Relaxed) && saved.elapsed() >= SAVE_EVERY {
                        break None;
                    }
                }
                let wait = Duration::from_secs(1);
                queue = match self.work.wait_timeout(queue, wait) {
                    Ok((q, _)) => q,
                    Err(e) => e.into_inner().0,
                };
            };
            drop(queue);
            if let Some(path) = next {
                let heard = self.hear(&path);
                if results.send((path, heard)).is_err() {
                    return;
                }
            }
            if saved.elapsed() >= SAVE_EVERY {
                self.save();
                saved = Instant::now();
            }
        }
    }
}

/// The results as the window sees them.
pub struct SampleIndex {
    shared: Arc<Shared>,
    results: mpsc::Receiver<(PathBuf, Heard)>,
    known: HashMap<PathBuf, Heard>,
    asked: HashSet<PathBuf>,
    /// Counts new results (to refresh lists built from them).
    revision: u64,
}

impl SampleIndex {
    /// An index that remembers its results in `file`.
    pub fn new(file: Option<PathBuf>) -> Self {
        let shared = Arc::new(Shared {
            file,
            ..Shared::default()
        });
        let (tx, results) = mpsc::channel();
        let worker = shared.clone();
        let spawned = std::thread::Builder::new()
            .name("musiton-samples".into())
            .spawn(move || worker.run(&tx));
        if let Err(e) = spawned {
            tracing::error!("cannot start the sample analysis: {e}");
        }
        Self {
            shared,
            results,
            known: HashMap::new(),
            asked: HashSet::new(),
            revision: 0,
        }
    }

    /// Collects results and tells the worker what the song does. Returns whether files are
    /// still waiting.
    pub fn poll(&mut self, recording: bool, playing: bool) -> bool {
        self.shared.recording.store(recording, Ordering::Relaxed);
        self.shared.playing.store(playing, Ordering::Relaxed);
        for (path, heard) in self.results.try_iter() {
            self.asked.remove(&path);
            self.known.insert(path, heard);
            self.revision += 1;
        }
        !self.asked.is_empty()
    }

    /// Counts new results.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// What is known about `path`; asks the worker when nothing is yet.
    pub fn look(&mut self, path: &Path) -> Option<Arc<Analysis>> {
        if let Some(known) = self.known.get(path) {
            return known.clone();
        }
        if self.asked.insert(path.to_path_buf()) {
            lock(&self.shared.queue).shown.push(path.to_path_buf());
            self.shared.work.notify_one();
        }
        None
    }

    /// What is known about `path`, without asking: `None` = not listened to yet.
    pub fn known(&self, path: &Path) -> Option<&Heard> {
        self.known.get(path)
    }

    /// Asks for all `files` (for a search), after those the browser shows.
    pub fn listen_to(&mut self, files: &[PathBuf]) {
        let mut queue = lock(&self.shared.queue);
        for f in files {
            if !self.known.contains_key(f) && self.asked.insert(f.clone()) {
                queue.searched.push_back(f.clone());
            }
        }
        self.shared.work.notify_one();
    }

    /// Ends a search: its files are no longer needed.
    pub fn stop_search(&mut self) {
        for f in lock(&self.shared.queue).searched.drain(..) {
            self.asked.remove(&f);
        }
    }

    /// Files may have changed on disk: looks at them again (unchanged ones are remembered).
    pub fn refresh(&mut self) {
        self.known.clear();
        self.revision += 1;
    }

    /// Access for a thread of its own (the assistant's commands).
    pub fn listener(&self) -> Listener {
        Listener(self.shared.clone())
    }
}

impl Drop for SampleIndex {
    fn drop(&mut self) {
        lock(&self.shared.queue).stop = true;
        self.shared.work.notify_all();
        self.shared.save();
    }
}

/// Listens to files on the caller's thread and shares what is remembered.
pub struct Listener(Arc<Shared>);

impl Listener {
    /// The analysis of `path`; `None` when it cannot be read as audio.
    pub fn hear(&self, path: &Path) -> Heard {
        self.0.hear(path)
    }

    /// Whether a recording runs (no time for listening).
    pub fn recording(&self) -> bool {
        self.0.recording.load(Ordering::Relaxed)
    }
}

/// The `limit` files most like `to`, nearest first: loops for a loop, one-shots for a
/// one-shot.
pub fn rank<'a>(
    to: &Analysis,
    files: impl Iterator<Item = (&'a PathBuf, &'a Analysis)>,
    limit: usize,
) -> Vec<(PathBuf, f32)> {
    let mut near: Vec<(&PathBuf, f32)> = files
        .filter(|(_, a)| a.is_loop == to.is_loop)
        .map(|(p, a)| (p, analysis::distance(&to.features, &a.features)))
        .collect();
    near.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(b.0)));
    near.truncate(limit);
    near.into_iter().map(|(p, d)| (p.clone(), d)).collect()
}

/// Up to `most` audio files in `folders` and below; hidden ones left out. The second value
/// says whether that is all of them.
pub fn audio_files(folders: &[PathBuf], most: usize) -> (Vec<PathBuf>, bool) {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let mut stack: Vec<PathBuf> = folders.iter().rev().cloned().collect();
    while let Some(dir) = stack.pop() {
        // Folders can contain each other (or, with links, themselves).
        if !seen.insert(std::fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone())) {
            continue;
        }
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let p = e.path();
            if file_name(&p).starts_with('.') {
                continue;
            }
            if p.is_dir() {
                stack.push(p);
            } else if musiton_io::file::is_audio_file(&p) {
                if found.len() >= most {
                    return (found, false);
                }
                found.push(p);
            }
        }
    }
    (found, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder with short tones named by their frequency.
    fn folder(name: &str, tones: &[f32]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("musiton-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for hz in tones {
            write_tone(&dir.join(format!("{hz}.wav")), *hz);
        }
        dir
    }

    fn write_tone(path: &Path, hz: f32) {
        let wave = (0..24_000)
            .map(|i| (std::f32::consts::TAU * hz * i as f32 / 48_000.0).sin() * 0.5)
            .collect();
        let audio = AudioData {
            sample_rate: 48_000,
            channels: vec![wave],
        };
        musiton_io::file::write_wav(&audio, path).unwrap();
    }

    /// Waits for everything asked.
    fn wait(index: &mut SampleIndex) {
        let start = Instant::now();
        while index.poll(false, false) {
            assert!(start.elapsed() < Duration::from_secs(60));
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn files_are_heard_once_and_remembered_until_they_change() {
        let dir = folder("index", &[220.0, 440.0]);
        let memory = dir.join("memory").join("samples.json");
        let file = dir.join("440.wav");
        std::fs::write(dir.join("broken.wav"), b"no audio").unwrap();
        let mut index = SampleIndex::new(Some(memory.clone()));
        assert!(index.look(&file).is_none());
        index.look(&dir.join("broken.wav"));
        wait(&mut index);
        assert_eq!(label(&index.look(&file).unwrap()), "A4");
        // A file that cannot be read is not asked for again.
        assert!(index.look(&dir.join("broken.wav")).is_none());
        assert!(!index.poll(false, false));
        let first = index.look(&file).unwrap();
        drop(index);

        // The next session knows it from the file.
        let shared = Shared {
            file: Some(memory.clone()),
            ..Shared::default()
        };
        shared.load();
        let again = shared.hear(&file).unwrap();
        assert!(!shared.unsaved.load(Ordering::Relaxed), "listened again");
        assert_eq!(again.note.map(|n| n.key), first.note.map(|n| n.key));
        assert!(analysis::distance(&again.features, &first.features) < 0.05);
        // Another sound under the same name is another result.
        write_tone(&file, 880.0);
        let f = std::fs::File::options().write(true).open(&file).unwrap();
        f.set_modified(SystemTime::now() + Duration::from_secs(5))
            .unwrap();
        assert_eq!(label(&shared.hear(&file).unwrap()), "A5");
        // A broken memory is an empty one.
        // A file that is out of reach is not remembered as broken, and neither are results
        // lost when they cannot be written.
        assert!(shared.hear(&dir.join("gone.wav")).is_none());
        assert_eq!(lock(&shared.memory).files.len(), 2);
        let shared = Shared {
            file: Some(file.join("no folder").join("samples.json")),
            ..Shared::default()
        };
        shared.hear(&file);
        shared.save();
        assert!(shared.unsaved.load(Ordering::Relaxed));
        std::fs::write(&memory, b"{").unwrap();
        let shared = Shared {
            file: Some(memory),
            ..Shared::default()
        };
        shared.load();
        assert!(lock(&shared.memory).files.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_worker_waits_while_recording_and_a_search_can_be_stopped() {
        let dir = folder("index-wait", &[110.0, 220.0, 330.0]);
        let mut index = SampleIndex::new(None);
        index.poll(true, false);
        std::thread::sleep(Duration::from_millis(20));
        let (files, all) = audio_files(&[dir.clone(), dir.clone()], 100);
        assert_eq!((files.len(), all), (3, true));
        index.listen_to(&files);
        std::thread::sleep(Duration::from_millis(1_200));
        assert!(index.poll(true, false));
        assert_eq!(index.revision(), 0);
        index.stop_search();
        assert!(!index.poll(false, false));
        assert!(!audio_files(std::slice::from_ref(&dir), 2).1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn similar_sounds_are_ranked_among_their_own_kind() {
        let sound = |is_loop, first: f32| {
            let mut features = [0.0; analysis::features::COUNT];
            features[0] = first;
            Analysis {
                is_loop,
                tempo: None,
                key: None,
                note: None,
                features,
            }
        };
        let files = [
            (PathBuf::from("far"), sound(false, 5.0)),
            (PathBuf::from("near"), sound(false, 1.5)),
            (PathBuf::from("loop"), sound(true, 1.0)),
        ];
        let near = rank(&sound(false, 1.0), files.iter().map(|(p, a)| (p, a)), 50);
        let names: Vec<_> = near.iter().map(|(p, _)| file_name(p)).collect();
        assert_eq!(names, ["near", "far"]);
    }

    #[test]
    fn labels_are_short_and_say_where_they_come_from() {
        let a = Analysis {
            is_loop: true,
            tempo: Some((87.5, Source::Heard)),
            key: Some((
                Key {
                    root: 6,
                    minor: true,
                },
                Source::Name,
            )),
            note: None,
            features: [0.0; analysis::features::COUNT],
        };
        assert_eq!(label(&a), "87.5 F#m");
        assert_eq!(
            describe(&a),
            "Tempo 87.5 BPM (heard)\nKey F#m (from the file name)"
        );
        assert_eq!(tempo_text(140.0), "140");
        let note = Note {
            key: 29,
            cents: 12.0,
        };
        assert_eq!(note_text(note), "F1 +12 cents");
    }
}
