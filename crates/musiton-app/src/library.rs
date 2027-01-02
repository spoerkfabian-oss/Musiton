//! Sound library: free sample libraries (SFZ) downloaded from their original sources into
//! `<data dir>/Library/<id>/`, in the background, with progress, resume (HTTP range
//! requests, where the server allows them) and integrity checks (every file in the archive
//! carries a CRC-32 that is checked while unpacking). Too big for the installer.

use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use eframe::egui;

/// A downloadable library.
pub struct Library {
    /// Folder name under `Library/`.
    pub id: &'static str,
    /// Display name.
    pub name: &'static str,
    /// What is in it.
    pub description: &'static str,
    /// Licence, as stated by the source.
    pub licence: &'static str,
    /// Where it comes from (shown to the user).
    pub source: &'static str,
    /// Zip archive to download.
    pub url: &'static str,
    /// Rough download size for the list (the server's size is shown once known).
    pub approx_size: &'static str,
    /// `Some(name)`: the download is a single file (not a zip), saved under this name.
    pub file: Option<&'static str>,
}

/// The libraries on offer (licences checked at the source, 2026-11-26).
pub const LIBRARIES: &[Library] = &[
    Library {
        id: "vcsl",
        name: "VCSL (Versilian Community Sample Library)",
        description: "Timpani, orchestral and world percussion, gongs, cymbals, bells, harp, pianos, harpsichords, pipe organ, recorders, saxophones, harmonicas … (180+ instruments)",
        licence: "CC0 (public domain)",
        source: "github.com/sgossner/VCSL",
        url: "https://github.com/sgossner/VCSL/archive/refs/heads/sfz.zip",
        approx_size: "several GB",
        file: None,
    },
    Library {
        id: "vsco2",
        name: "VSCO-2 Community Edition",
        description: "Orchestra: strings, brass, woodwinds, percussion",
        licence: "CC0 (public domain)",
        source: "github.com/sgossner/VSCO-2-CE",
        url: "https://github.com/sgossner/VSCO-2-CE/archive/refs/tags/1.1.0.zip",
        approx_size: "about 3 GB",
        file: None,
    },
    Library {
        id: "salamander",
        name: "Salamander Grand Piano V3",
        description: "Yamaha C5 grand piano, 16 velocity layers, release and string resonance samples",
        licence: "CC BY 3.0 (credit: Alexander Holm)",
        source: "github.com/sfzinstruments/SalamanderGrandPiano",
        url: "https://github.com/sfzinstruments/SalamanderGrandPiano/archive/refs/heads/master.zip",
        approx_size: "about 1.2 GB",
        file: None,
    },
    Library {
        id: "virtuosity",
        name: "Virtuosity Drums",
        description: "Acoustic drum kit played with sticks, several microphone positions (Programs: basic and full kit)",
        licence: "CC0 (public domain)",
        source: "github.com/sfzinstruments/virtuosity_drums",
        url: "https://github.com/sfzinstruments/virtuosity_drums/archive/refs/heads/master.zip",
        approx_size: "size not stated",
        file: None,
    },
    Library {
        id: "big-rusty-drums",
        name: "Big Rusty Drums (Karoryfer)",
        description: "Big, raw acoustic drum kit with close and room microphones",
        licence: "CC0 (public domain)",
        source: "github.com/sfzinstruments/karoryfer.big-rusty-drums",
        url: "https://github.com/sfzinstruments/karoryfer.big-rusty-drums/archive/refs/heads/main.zip",
        approx_size: "size not stated",
        file: None,
    },
    Library {
        id: "black-and-blue-basses",
        name: "Black and Blue Basses (Karoryfer)",
        description: "Two electric bass guitars, fingered and picked, with articulation key switches",
        licence: "CC0 (public domain)",
        source: "github.com/sfzinstruments/karoryfer.black-and-blue-basses",
        url: "https://github.com/sfzinstruments/karoryfer.black-and-blue-basses/archive/refs/heads/main.zip",
        approx_size: "size not stated",
        file: None,
    },
    Library {
        id: "black-and-green-guitars",
        name: "Black and Green Guitars (Karoryfer)",
        description: "Two electric guitars (Gretsch and Hofner): sustain, staccato, twang, with key switches",
        licence: "CC0 (public domain)",
        source: "github.com/sfzinstruments/karoryfer.black-and-green-guitars",
        url: "https://github.com/sfzinstruments/karoryfer.black-and-green-guitars/archive/refs/heads/main.zip",
        approx_size: "size not stated",
        file: None,
    },
    Library {
        id: "meatbass",
        name: "Meatbass (Karoryfer)",
        description: "Double bass, arco and pizzicato",
        licence: "CC0 (public domain)",
        source: "github.com/sfzinstruments/karoryfer.meatbass",
        url: "https://github.com/sfzinstruments/karoryfer.meatbass/archive/refs/heads/master.zip",
        approx_size: "size not stated",
        file: None,
    },
    Library {
        id: GM_LIBRARY,
        name: "GeneralUser GS (General MIDI sound set)",
        description: "All 128 General MIDI instruments and the GM drum kits in one SoundFont: pianos, organs, guitars, basses, strings, brass, winds, synths, effects (used by \"GM sound\" in the sample instrument)",
        licence: "GeneralUser GS License v2.0: free for music and in software projects",
        source: "github.com/mrbumpy409/GeneralUser-GS (S. Christian Collins)",
        url: "https://github.com/mrbumpy409/GeneralUser-GS/archive/refs/heads/main.zip",
        approx_size: "about 60 MB",
        file: None,
    },
    Library {
        id: "musescore-general",
        name: "MuseScore General (General MIDI sound set)",
        description: "The General MIDI SoundFont of MuseScore: all 128 instruments and drum kits; larger than GeneralUser GS (used by \"GM sound\" when GeneralUser GS is not installed)",
        licence: "MIT (as stated by MuseScore)",
        source: "musescore.org (ftp.osuosl.org mirror)",
        url: "https://ftp.osuosl.org/pub/musescore/soundfont/MuseScore_General/MuseScore_General.sf2",
        approx_size: "about 210 MB",
        file: Some("MuseScore_General.sf2"),
    },
];

/// Ids of the libraries that hold a General MIDI sound set, preferred first.
pub const GM_LIBRARIES: [&str; 2] = [GM_LIBRARY, "musescore-general"];

/// Id of the preferred General MIDI library.
pub const GM_LIBRARY: &str = "generaluser-gs";

/// The installed General MIDI SoundFont (of the first installed GM library).
pub fn gm_soundfont(data_dir: &Path) -> Option<PathBuf> {
    GM_LIBRARIES
        .iter()
        .find_map(|id| first_sf2(&installed_dir(data_dir, id)?))
}

/// The first `.sf2` file in `dir` or its subfolders.
fn first_sf2(dir: &Path) -> Option<PathBuf> {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).ok()?.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("sf2")) {
                return Some(p);
            }
        }
    }
    None
}

/// Where a download stands.
#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    /// Fetching the archive.
    Downloading,
    /// Unpacking (files done, files in total).
    Unpacking(usize, usize),
    /// Ready to use.
    Done,
    /// Stopped by the user (the partial file is kept for resuming).
    Cancelled,
    /// Failed with this message.
    Failed(String),
}

/// A download running in the background (shared with the UI).
#[derive(Clone)]
pub struct Job {
    /// Bytes downloaded and expected (0 = unknown).
    pub done: Arc<AtomicU64>,
    /// See `done`.
    pub total: Arc<AtomicU64>,
    /// Set to stop.
    pub cancel: Arc<AtomicBool>,
    /// Current state.
    pub status: Arc<Mutex<Status>>,
}

impl Default for Job {
    fn default() -> Self {
        Self::new()
    }
}

impl Job {
    /// A new job, downloading.
    pub fn new() -> Self {
        Self {
            done: Arc::default(),
            total: Arc::default(),
            cancel: Arc::default(),
            status: Arc::new(Mutex::new(Status::Downloading)),
        }
    }

    /// The current state.
    pub fn status(&self) -> Status {
        self.status
            .lock()
            .map_or(Status::Failed("lost".into()), |s| s.clone())
    }

    /// Sets the state.
    pub fn set(&self, s: Status) {
        if let Ok(mut st) = self.status.lock() {
            *st = s;
        }
    }
}

/// `<data dir>/Library`.
pub fn root(data_dir: &Path) -> PathBuf {
    data_dir.join("Library")
}

/// Folder of an installed library (it exists only once unpacked completely).
pub fn installed_dir(data_dir: &Path, id: &str) -> Option<PathBuf> {
    let dir = root(data_dir).join(id);
    dir.join(".complete").exists().then_some(dir)
}

/// Starts downloading `lib` into `data_dir` on a background thread.
pub fn start(lib: &Library, data_dir: &Path, agent: ureq::Agent) -> Job {
    let job = Job::new();
    let (url, dir, j) = (lib.url.to_owned(), root(data_dir), job.clone());
    let (id, file) = (lib.id.to_owned(), lib.file);
    std::thread::spawn(move || {
        let result = match file {
            Some(name) => install_file(&agent, &url, &dir, &id, name, &j),
            None => install(&agent, &url, &dir, &id, &j),
        };
        j.set(match result {
            Ok(()) => Status::Done,
            Err(_) if j.cancel.load(Ordering::Relaxed) => Status::Cancelled,
            Err(e) => Status::Failed(e.to_string()),
        });
    });
    job
}

/// Why a download or unpack failed.
#[derive(Debug, thiserror::Error)]
pub enum DownloadError {
    /// Reading or writing a local file failed.
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// The network request failed.
    #[error(transparent)]
    Http(#[from] ureq::Error),
    /// The archive is not a valid zip (or a file in it is damaged).
    #[error(transparent)]
    Zip(#[from] zip::result::ZipError),
    /// The server answered with an unexpected HTTP status.
    #[error("the server answered {0}")]
    Status(u16),
    /// The user cancelled.
    #[error("cancelled")]
    Cancelled,
    /// The connection closed before all bytes arrived (this many arrived).
    #[error("the download ended early ({0} bytes); try again to continue")]
    EndedEarly(u64),
    /// More data than any download offered here has.
    #[error("there is far more data in it than expected")]
    TooLarge,
}

/// Most bytes of one download, and of one archive once unpacked (the largest library
/// offered has a few GB). A broken server or archive must not fill the disk.
pub const MAX_UNPACKED: u64 = 20 << 30;

/// Writes the archive member `entry` to `out`: never more than `room` bytes, nor more than
/// the archive says it has. Returns its size. (Reading to the end checks its CRC-32.)
pub fn unpack_entry<R: Read>(
    entry: &mut zip::read::ZipFile<'_, R>,
    out: &mut impl Write,
    room: u64,
) -> Result<u64, DownloadError> {
    let size = entry.size();
    if size > room {
        return Err(DownloadError::TooLarge);
    }
    let n = std::io::copy(&mut entry.take(size.saturating_add(1)), out)?;
    if n > size {
        return Err(DownloadError::TooLarge);
    }
    Ok(n)
}

/// An HTTP client for downloads (system proxy settings from the environment).
pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .user_agent("Musiton")
        .build()
        .into()
}

fn install(
    agent: &ureq::Agent,
    url: &str,
    dir: &Path,
    id: &str,
    job: &Job,
) -> Result<(), DownloadError> {
    std::fs::create_dir_all(dir)?;
    let part = dir.join(format!("{id}.zip.part"));
    download(agent, url, &part, job)?;
    job.set(Status::Unpacking(0, 0));
    // The installed library stays usable until the new one is complete.
    let work = dir.join(".unpacking");
    let (new, old) = (
        work.join(format!("{id}-new")),
        work.join(format!("{id}-old")),
    );
    for left in [&new, &old] {
        if left.exists() {
            std::fs::remove_dir_all(left)?;
        }
    }
    std::fs::create_dir_all(&work)?;
    if let Err(e) = unpack(&part, &new, job) {
        let _ = std::fs::remove_dir_all(&new);
        // A damaged file must not be continued by the next try.
        if matches!(e, DownloadError::Zip(_)) || damaged(&e) {
            let _ = std::fs::remove_file(&part);
        }
        return Err(e);
    }
    std::fs::write(new.join(".complete"), url)?;
    exchange(&new, &dir.join(id), &old)?;
    std::fs::remove_file(&part)?;
    Ok(())
}

/// Whether unpacking failed because of the archive's contents (not the disk).
fn damaged(e: &DownloadError) -> bool {
    use std::io::ErrorKind::{InvalidData, InvalidInput, UnexpectedEof};
    matches!(e, DownloadError::Io(e)
        if matches!(e.kind(), InvalidData | InvalidInput | UnexpectedEof))
}

/// Puts the folder `new` in the place of `target`, whose contents go to `old` (and are then
/// deleted). If that fails (Windows keeps the files of a loaded plugin), `target` stays.
pub fn exchange(new: &Path, target: &Path, old: &Path) -> std::io::Result<()> {
    let had_one = target.exists();
    if had_one {
        std::fs::rename(target, old)?;
    }
    if let Err(e) = std::fs::rename(new, target) {
        if had_one {
            let _ = std::fs::rename(old, target);
        }
        return Err(e);
    }
    let _ = std::fs::remove_dir_all(old);
    Ok(())
}

/// Downloads the single file `url` into `<dir>/<id>/<name>`.
fn install_file(
    agent: &ureq::Agent,
    url: &str,
    dir: &Path,
    id: &str,
    name: &str,
    job: &Job,
) -> Result<(), DownloadError> {
    let target = dir.join(id);
    std::fs::create_dir_all(&target)?;
    let part = target.join(format!("{name}.part"));
    download(agent, url, &part, job)?;
    std::fs::rename(&part, target.join(name))?;
    std::fs::write(target.join(".complete"), url)?;
    Ok(())
}

/// Downloads `url` to `part`, continuing a partial file when the server allows it.
pub fn download(
    agent: &ureq::Agent,
    url: &str,
    part: &Path,
    job: &Job,
) -> Result<(), DownloadError> {
    let have = std::fs::metadata(part).map_or(0, |m| m.len());
    let mut req = agent.get(url);
    if have > 0 {
        req = req.header("Range", &format!("bytes={have}-"));
    }
    let mut resp = req.call()?;
    let status = resp.status().as_u16();
    let length = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    let (mut file, start) = match status {
        206 => {
            let mut f = std::fs::OpenOptions::new().append(true).open(part)?;
            f.seek(std::io::SeekFrom::End(0))?;
            (f, have)
        }
        200 => (std::fs::File::create(part)?, 0),
        // The partial file is already complete.
        416 if have > 0 => {
            job.done.store(have, Ordering::Relaxed);
            job.total.store(have, Ordering::Relaxed);
            return Ok(());
        }
        s => return Err(DownloadError::Status(s)),
    };
    job.done.store(start, Ordering::Relaxed);
    job.total
        .store(length.map_or(0, |l| l + start), Ordering::Relaxed);
    let mut body = resp.body_mut().with_config().limit(u64::MAX).reader();
    let mut buf = vec![0_u8; 1 << 16];
    loop {
        if job.cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::Cancelled);
        }
        let n = body.read(&mut buf)?;
        if n == 0 {
            break;
        }
        file.write_all(buf.get(..n).unwrap_or_default())?;
        let before = job.done.fetch_add(n as u64, Ordering::Relaxed);
        if before + n as u64 > MAX_UNPACKED {
            return Err(DownloadError::TooLarge);
        }
    }
    file.flush()?;
    let got = job.done.load(Ordering::Relaxed);
    if length.is_some_and(|l| got != l + start) {
        return Err(DownloadError::EndedEarly(got));
    }
    Ok(())
}

/// Unpacks the zip `archive` into `target` (CRC-checked per file).
pub fn unpack(archive: &Path, target: &Path, job: &Job) -> Result<(), DownloadError> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(archive)?)?;
    let n = zip.len();
    let mut room = MAX_UNPACKED;
    for i in 0..n {
        if job.cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::Cancelled);
        }
        job.set(Status::Unpacking(i, n));
        let mut entry = zip.by_index(i)?;
        let Some(rel) = entry.enclosed_name() else {
            continue;
        };
        let path = target.join(rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&path)?;
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut out = std::fs::File::create(&path)?;
        room -= unpack_entry(&mut entry, &mut out, room)?;
    }
    Ok(())
}

/// The `.sfz` files of an installed library: (name relative to the library, path).
pub fn instruments(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    // File names that another .sfz includes: parts of an instrument, not instruments.
    let mut included: Vec<String> = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("sfz")) {
                if let Ok(text) = std::fs::read_to_string(&p) {
                    included.extend(text.lines().filter_map(|l| {
                        let rest = l.trim_start().strip_prefix("#include")?;
                        let name = rest.trim().trim_matches('"');
                        Some(name.rsplit(['/', '\\']).next()?.to_owned())
                    }));
                }
                let rel = p.strip_prefix(dir).unwrap_or(&p);
                out.push((rel.with_extension("").to_string_lossy().into_owned(), p));
            }
        }
    }
    out.retain(|(_, p)| {
        p.file_name()
            .is_none_or(|n| !included.iter().any(|i| *i == n.to_string_lossy()))
    });
    out.sort();
    out
}

/// Options → Sound library: download, cancel, continue and delete libraries.
#[derive(Default)]
pub struct Dialog {
    /// Window shown.
    pub open: bool,
    jobs: std::collections::HashMap<&'static str, Job>,
    agent: Option<ureq::Agent>,
    /// Library whose deletion waits for a second click.
    confirm_delete: Option<&'static str>,
}

impl Dialog {
    /// Draws the window (and keeps repainting while downloads run).
    pub fn show(&mut self, ctx: &egui::Context, data_dir: Option<&Path>) {
        let running = self
            .jobs
            .values()
            .any(|j| matches!(j.status(), Status::Downloading | Status::Unpacking(..)));
        if running {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        if !self.open {
            return;
        }
        let mut open = self.open;
        egui::Window::new("Sound library")
            .open(&mut open)
            .collapsible(false)
            .default_width(520.0)
            .show(ctx, |ui| {
                let Some(data) = data_dir else {
                    ui.label("No data folder to put the libraries in.");
                    return;
                };
                ui.label(
                    "Free sample libraries, downloaded from their original sources. \
                     Use them with the \"Sample instrument\" (Load SFZ…).",
                );
                ui.separator();
                for lib in LIBRARIES {
                    self.library_row(ui, lib, data);
                    ui.separator();
                }
            });
        self.open = open;
    }

    fn library_row(&mut self, ui: &mut egui::Ui, lib: &'static Library, data: &Path) {
        ui.strong(lib.name);
        ui.label(lib.description);
        ui.weak(format!("Licence: {} · Source: {}", lib.licence, lib.source));
        let job = self.jobs.get(lib.id).cloned();
        let status = job.as_ref().map(Job::status);
        ui.horizontal(|ui| match (&job, &status) {
            (Some(j), Some(Status::Downloading)) => {
                let (done, total) = (
                    j.done.load(Ordering::Relaxed),
                    j.total.load(Ordering::Relaxed),
                );
                let mb = |b: u64| b as f64 / 1e6;
                let text = if total > 0 {
                    format!("{:.0} / {:.0} MB", mb(done), mb(total))
                } else {
                    format!("{:.0} MB", mb(done))
                };
                let frac = if total > 0 {
                    done as f32 / total as f32
                } else {
                    0.0
                };
                ui.add(
                    egui::ProgressBar::new(frac)
                        .corner_radius(0.0)
                        .text(text)
                        .desired_width(300.0),
                );
                if ui.button("Cancel").clicked() {
                    j.cancel.store(true, Ordering::Relaxed);
                }
            }
            (Some(j), Some(Status::Unpacking(i, n))) => {
                let frac = if *n > 0 { *i as f32 / *n as f32 } else { 0.0 };
                ui.add(
                    egui::ProgressBar::new(frac)
                        .corner_radius(0.0)
                        .text(format!("Unpacking {i} / {n}"))
                        .desired_width(300.0),
                );
                if ui.button("Cancel").clicked() {
                    j.cancel.store(true, Ordering::Relaxed);
                }
            }
            _ => match installed_dir(data, lib.id) {
                Some(dir) => {
                    ui.label(format!(
                        "Installed: {} instruments",
                        instruments(&dir).len()
                    ));
                    let sure = self.confirm_delete == Some(lib.id);
                    let label = if sure { "Really delete?" } else { "Delete" };
                    if ui
                        .button(label)
                        .on_hover_text("Frees the disk space; it can be downloaded again")
                        .clicked()
                    {
                        if sure {
                            if let Err(e) = std::fs::remove_dir_all(&dir) {
                                tracing::error!("deleting {}: {e}", dir.display());
                            }
                            self.jobs.remove(lib.id);
                            self.confirm_delete = None;
                        } else {
                            self.confirm_delete = Some(lib.id);
                        }
                    }
                }
                None => {
                    match &status {
                        Some(Status::Failed(e)) => {
                            ui.colored_label(ui.visuals().error_fg_color, format!("Failed: {e}"));
                        }
                        Some(Status::Cancelled) => {
                            ui.label("Stopped.");
                        }
                        _ => {}
                    }
                    let partial = root(data).join(format!("{}.zip.part", lib.id)).exists();
                    let label = if partial {
                        "Continue download".to_owned()
                    } else {
                        format!("Download ({})", lib.approx_size)
                    };
                    if ui.button(label).clicked() {
                        let agent = self.agent.get_or_insert_with(agent).clone();
                        self.jobs.insert(lib.id, start(lib, data, agent));
                    }
                }
            },
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    /// A zip with one instrument.
    fn test_zip() -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        let mut w = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        w.start_file("Lib-main/Piano/piano.sfz", opts).unwrap();
        w.write_all(b"#include \"parts/map.sfz\"\n").unwrap();
        // A part of the instrument (included), not listed as an instrument itself.
        w.start_file("Lib-main/Piano/parts/map.sfz", opts).unwrap();
        w.write_all(b"<region> sample=../a.wav\n").unwrap();
        w.start_file("Lib-main/Piano/a.wav", opts).unwrap();
        w.write_all(&vec![7_u8; 200_000]).unwrap();
        w.finish().unwrap();
        buf.into_inner()
    }

    #[test]
    fn an_archive_gives_no_more_than_there_is_room_for() {
        // 50 MB of zeros, a few KB in the archive.
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        w.start_file("bomb", opts).unwrap();
        w.write_all(&vec![0; 50_000_000]).unwrap();
        let data = w.finish().unwrap().into_inner();
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).unwrap();
        let mut out = Vec::new();
        let got = unpack_entry(&mut zip.by_index(0).unwrap(), &mut out, 1_000_000);
        assert!(matches!(got, Err(DownloadError::TooLarge)) && out.is_empty());
        let got = unpack_entry(&mut zip.by_index(0).unwrap(), &mut out, 50_000_000);
        assert_eq!((got.unwrap(), out.len()), (50_000_000, 50_000_000));
    }

    /// Serves `data` on a local port, honouring `Range: bytes=N-`; returns the URL.
    fn serve(data: Vec<u8>, requests: usize) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/lib.zip", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming().take(requests) {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut from = 0;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line.trim().is_empty() {
                        break;
                    }
                    if let Some(r) = line.to_lowercase().strip_prefix("range: bytes=") {
                        from = r.trim().trim_end_matches('-').parse().unwrap();
                    }
                }
                let body = &data[from..];
                let status = if from > 0 {
                    "206 Partial Content"
                } else {
                    "200 OK"
                };
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                stream.write_all(body).unwrap();
            }
        });
        url
    }

    fn local_agent() -> ureq::Agent {
        ureq::Agent::config_builder()
            .http_status_as_error(false)
            .proxy(None)
            .build()
            .into()
    }

    #[test]
    fn downloads_resumes_and_unpacks() {
        let data_dir = std::env::temp_dir().join(format!("musiton-lib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data_dir);
        let dir = root(&data_dir);
        std::fs::create_dir_all(&dir).unwrap();
        let zip = test_zip();
        // Half of it is already there from an earlier, interrupted download.
        std::fs::write(dir.join("test.zip.part"), &zip[..zip.len() / 2]).unwrap();
        let url = serve(zip.clone(), 1);
        let job = Job::new();
        install(&local_agent(), &url, &dir, "test", &job).unwrap();
        assert_eq!(job.done.load(Ordering::Relaxed), zip.len() as u64);
        let lib = installed_dir(&data_dir, "test").unwrap();
        let list = instruments(&lib);
        assert_eq!(list.len(), 1);
        assert!(list[0].0.ends_with("piano"), "{:?}", list[0].0);
        assert_eq!(
            std::fs::read(lib.join("Lib-main/Piano/a.wav"))
                .unwrap()
                .len(),
            200_000
        );
        assert!(!dir.join("test.zip.part").exists());
        let _ = std::fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn a_damaged_archive_is_reported() {
        let data_dir = std::env::temp_dir().join(format!("musiton-lib-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data_dir);
        let mut zip = test_zip();
        // Flip bytes inside the compressed data of the sample.
        let mid = zip.len() / 2;
        for b in zip.iter_mut().skip(mid).take(64) {
            *b ^= 0x5A;
        }
        let url = serve(zip, 1);
        let job = Job::new();
        let r = install(&local_agent(), &url, &root(&data_dir), "bad", &job);
        assert!(r.is_err());
        assert!(installed_dir(&data_dir, "bad").is_none());
        let dir = root(&data_dir);
        assert!(!dir.join("bad.zip.part").exists(), "would be continued");

        // An installed library survives a damaged update and is replaced by a good one.
        let old = dir.join("bad");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join(".complete"), "u").unwrap();
        let mut broken = test_zip();
        let mid = broken.len() / 2;
        for b in broken.iter_mut().skip(mid).take(64) {
            *b ^= 0x5A;
        }
        let url = serve(broken, 1);
        assert!(install(&local_agent(), &url, &dir, "bad", &Job::new()).is_err());
        assert_eq!(installed_dir(&data_dir, "bad"), Some(old.clone()));
        let url = serve(test_zip(), 1);
        install(&local_agent(), &url, &dir, "bad", &Job::new()).unwrap();
        assert!(old.join("Lib-main/Piano/a.wav").exists());
        assert_eq!(
            std::fs::read_dir(dir.join(".unpacking")).unwrap().count(),
            0
        );
        let _ = std::fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn a_single_file_library_and_the_gm_sound_set() {
        let data_dir = std::env::temp_dir().join(format!("musiton-gm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data_dir);
        assert_eq!(gm_soundfont(&data_dir), None);
        let url = serve(b"RIFF....sfbk".to_vec(), 1);
        let job = Job::new();
        install_file(
            &local_agent(),
            &url,
            &root(&data_dir),
            "musescore-general",
            "MuseScore_General.sf2",
            &job,
        )
        .unwrap();
        let ms = root(&data_dir).join("musescore-general/MuseScore_General.sf2");
        assert_eq!(std::fs::read(&ms).unwrap(), b"RIFF....sfbk");
        assert_eq!(gm_soundfont(&data_dir), Some(ms));
        // GeneralUser GS is preferred once it is installed too.
        let gu = root(&data_dir).join(GM_LIBRARY).join("GeneralUser-GS-main");
        std::fs::create_dir_all(&gu).unwrap();
        std::fs::write(gu.join("GeneralUser-GS.sf2"), b"x").unwrap();
        std::fs::write(root(&data_dir).join(GM_LIBRARY).join(".complete"), "u").unwrap();
        assert_eq!(gm_soundfont(&data_dir), Some(gu.join("GeneralUser-GS.sf2")));
        let _ = std::fs::remove_dir_all(&data_dir);
    }
}
