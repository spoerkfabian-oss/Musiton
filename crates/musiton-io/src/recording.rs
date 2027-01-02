//! Disk thread for recording: turns chunks from the audio thread into WAV takes.

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use musiton_core::audio::AudioData;
use musiton_engine::nodes::RecChunk;

use crate::file::{decode_file, reserve_name};

/// How often the disk thread checks for new audio.
const POLL: Duration = Duration::from_millis(5);
/// Rounds without audio after which an open take counts as ended (2 s; the device
/// would have to stall that long).
const TAKE_TIMEOUT_ROUNDS: u32 = 400;

/// One track being recorded.
pub struct RecordJob {
    /// Caller's key (e.g. the track id).
    pub key: u64,
    /// Chunks from the track's `Recorder` node.
    pub rx: rtrb::Consumer<RecChunk>,
    /// Folder for the WAV files (the project's `audio/`).
    pub dir: PathBuf,
    /// File name stem; takes are numbered automatically.
    pub name: String,
    /// 1 = mono (left input only), 2 = stereo.
    pub channels: u16,
    /// Sample rate of the files.
    pub sample_rate: u32,
}

/// A finished take.
#[derive(Debug)]
pub struct RecordedTake {
    /// The job's key.
    pub key: u64,
    /// File name inside the job's folder.
    pub file_name: String,
    /// Song position (samples) of the first recorded frame.
    pub start: u64,
    /// The recorded audio.
    pub audio: AudioData,
    /// Why the end of the file could not be written (`audio` is what could be read back).
    pub problem: Option<String>,
}

struct OpenTake {
    writer: hound::WavWriter<BufWriter<File>>,
    path: PathBuf,
    start: u64,
    next: u64,
    /// Frames written since the WAV header was last updated.
    unflushed: u64,
    /// Polling rounds without new audio (the recorder sends every block while recording).
    idle: u32,
}

/// A running disk thread. It ends by itself when all recorders are gone (graph replaced).
pub struct DiskWriter {
    rx: mpsc::Receiver<Result<RecordedTake, String>>,
    done: Arc<AtomicBool>,
    /// Polling rounds in a row with no open take and no new audio.
    quiet: Arc<AtomicU64>,
}

impl DiskWriter {
    /// Starts writing for `jobs`.
    pub fn spawn(jobs: Vec<RecordJob>) -> Self {
        let (tx, rx) = mpsc::channel();
        let done = Arc::new(AtomicBool::new(false));
        let quiet = Arc::new(AtomicU64::new(0));
        let thread_done = done.clone();
        let thread_quiet = quiet.clone();
        let failed = tx.clone();
        let spawned = std::thread::Builder::new()
            .name("musiton-disk".into())
            .spawn(move || {
                run(jobs, &tx, &thread_quiet);
                thread_done.store(true, Ordering::Relaxed);
            });
        if let Err(e) = spawned {
            tracing::error!("cannot start the disk thread: {e}");
            let _ = failed.send(Err(format!("nothing was recorded: {e}")));
            done.store(true, Ordering::Relaxed);
        }
        Self { rx, done, quiet }
    }

    /// Takes finished since the last call.
    pub fn poll(&self) -> Vec<Result<RecordedTake, String>> {
        self.rx.try_iter().collect()
    }

    /// `true` when every take that was recording has been finished and handed over
    /// (several polling rounds without an open take or new audio), or the thread ended.
    /// Call it after the engine stopped recording.
    pub fn settled(&self) -> bool {
        self.finished() || self.quiet.load(Ordering::Acquire) >= 3
    }

    /// `true` once the thread has written everything and stopped.
    pub fn finished(&self) -> bool {
        self.done.load(Ordering::Relaxed)
    }
}

fn run(
    mut jobs: Vec<RecordJob>,
    tx: &mpsc::Sender<Result<RecordedTake, String>>,
    quiet: &AtomicU64,
) {
    let mut open: Vec<Option<OpenTake>> = jobs.iter().map(|_| None).collect();
    // Jobs that cannot write: where their next chunk would start. The rest of that take is
    // skipped (one error, not one per chunk); the next take tries again.
    let mut failed: Vec<Option<u64>> = vec![None; jobs.len()];
    loop {
        let mut all_done = true;
        let mut active = false;
        for ((job, take), failed) in jobs.iter_mut().zip(&mut open).zip(&mut failed) {
            let mut got = false;
            while let Ok(chunk) = job.rx.pop() {
                active = true;
                got = true;
                let next = chunk.pos + u64::from(chunk.len);
                if chunk.len > 0 && *failed == Some(chunk.pos) {
                    *failed = Some(next);
                    continue;
                }
                *failed = None;
                if let Err(e) = handle(job, take, &chunk, tx) {
                    let _ = tx.send(Err(e));
                    *failed = Some(next);
                    // What is on disk so far is still a take.
                    finish(job, take, tx);
                }
            }
            if let Some(t) = take.as_mut() {
                t.idle = if got { 0 } else { t.idle + 1 };
            }
            // No audio for two seconds although the take is open: its end marker was
            // lost (full ring), so the take ends here.
            if take.as_ref().is_some_and(|t| t.idle >= TAKE_TIMEOUT_ROUNDS) {
                finish(job, take, tx);
            }
            if !job.rx.is_abandoned() {
                all_done = false;
            }
        }
        if active || open.iter().any(Option::is_some) {
            quiet.store(0, Ordering::Release);
        } else {
            quiet.fetch_add(1, Ordering::Release);
        }
        if all_done {
            for (job, take) in jobs.iter().zip(open.iter_mut()) {
                finish(job, take, tx);
            }
            return;
        }
        std::thread::sleep(POLL);
    }
}

fn handle(
    job: &RecordJob,
    take: &mut Option<OpenTake>,
    chunk: &RecChunk,
    tx: &mpsc::Sender<Result<RecordedTake, String>>,
) -> Result<(), String> {
    if chunk.len == 0 {
        finish(job, take, tx);
        return Ok(());
    }
    if take.as_ref().is_some_and(|t| t.next != chunk.pos) {
        finish(job, take, tx);
    }
    if take.is_none() {
        std::fs::create_dir_all(&job.dir).map_err(|e| e.to_string())?;
        let path = reserve_name(&job.dir, &job.name).map_err(|e| e.to_string())?;
        let spec = hound::WavSpec {
            channels: job.channels.clamp(1, 2),
            sample_rate: job.sample_rate,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let writer = hound::WavWriter::create(&path, spec).map_err(|e| e.to_string())?;
        *take = Some(OpenTake {
            writer,
            path,
            start: chunk.pos,
            next: chunk.pos,
            unflushed: 0,
            idle: 0,
        });
    }
    let Some(t) = take.as_mut() else {
        return Ok(());
    };
    let frames = usize::from(chunk.len);
    for frame in chunk.data.chunks_exact(2).take(frames) {
        for s in frame.iter().take(usize::from(job.channels.clamp(1, 2))) {
            t.writer.write_sample(*s).map_err(|e| e.to_string())?;
        }
    }
    t.next += frames as u64;
    t.unflushed += frames as u64;
    if t.unflushed >= u64::from(job.sample_rate) {
        // Once a second the header gets the current length, so a take survives a crash
        // or power cut up to the last second.
        t.writer.flush().map_err(|e| e.to_string())?;
        t.unflushed = 0;
    }
    Ok(())
}

fn finish(
    job: &RecordJob,
    take: &mut Option<OpenTake>,
    tx: &mpsc::Sender<Result<RecordedTake, String>>,
) {
    let Some(t) = take.take() else {
        return;
    };
    // If the end cannot be written (disk full), the file is good up to the last flush.
    let ended = t.writer.finalize().map_err(|e| e.to_string());
    if let Err(e) = &ended {
        tracing::warn!("cannot finish {}: {e}", t.path.display());
    }
    let _ = tx.send(read_back(job.key, &t.path, t.start, ended));
}

/// The take in the file at `path`; `ended` says whether its end could be written.
fn read_back(
    key: u64,
    path: &Path,
    start: u64,
    ended: Result<(), String>,
) -> Result<RecordedTake, String> {
    let problem = ended.err();
    match decode_file(path) {
        Ok(audio) => Ok(RecordedTake {
            key,
            file_name: path
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
            start,
            audio,
            problem,
        }),
        Err(e) => Err(problem.unwrap_or_else(|| e.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_take_whose_end_failed_keeps_the_readable_part_and_says_so() {
        let dir = std::env::temp_dir().join(format!("musiton-take-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("take.wav");
        let audio = AudioData {
            sample_rate: 48_000,
            channels: vec![vec![0.5; 480]],
        };
        crate::file::write_wav(&audio, &path).unwrap();
        let full = || Err("disk full".to_owned());
        let take = read_back(1, &path, 7, full()).unwrap();
        assert_eq!((take.audio.frames(), take.start), (480, 7));
        assert_eq!(take.problem.as_deref(), Some("disk full"));
        assert_eq!(read_back(1, &path, 7, Ok(())).unwrap().problem, None);
        // Nothing readable: the reason is the full disk, not the broken file.
        std::fs::write(&path, "").unwrap();
        assert_eq!(read_back(1, &path, 7, full()).unwrap_err(), "disk full");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
