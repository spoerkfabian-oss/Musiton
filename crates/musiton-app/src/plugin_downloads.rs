//! Plugin downloads (Options → Plugin downloads…): free open-source VST3 / CLAP plugins
//! installed with one click. Each entry names its GitHub repository; Musiton asks GitHub for
//! the newest release, downloads the build for this system (a zip on Windows; a zip, tar
//! archive or Debian package on Linux), keeps only the 64-bit VST3 and CLAP plugins (and the
//! licence files) in `<data dir>/Plugins/<id>/` and scans them. Plugins that are only offered
//! as an installer program open their download page instead.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use eframe::egui;
use serde_json::Value;

use crate::library::{self, Job, Status};
use crate::update::{self, Asset};

/// The systems plugins are downloaded for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    /// Windows, 64-bit.
    Windows,
    /// Linux, 64-bit (x86).
    Linux,
}

/// The system Musiton runs on.
pub const HERE: System = if cfg!(windows) {
    System::Windows
} else {
    System::Linux
};

impl System {
    fn name(self) -> &'static str {
        match self {
            System::Windows => "Windows",
            System::Linux => "Linux",
        }
    }
}

/// One downloadable plugin.
pub struct Download {
    /// Folder name under `Plugins/`.
    pub id: &'static str,
    /// Display name.
    pub name: &'static str,
    /// Who makes it.
    pub maker: &'static str,
    /// Instrument (true) or effect.
    pub instrument: bool,
    /// What it is.
    pub description: &'static str,
    /// Licence (SPDX), as the repository states it.
    pub licence: &'static str,
    /// GitHub repository with the releases ("owner/name").
    pub repo: &'static str,
    /// A fixed release tag instead of the newest release (for rolling pre-releases).
    pub tag: Option<&'static str>,
    /// Words the Windows release file's name contains (lower case, all of them).
    pub asset: &'static [&'static str],
    /// Only plugins whose file name contains one of these are kept (empty: all).
    pub only: &'static [&'static str],
    /// The Windows release has no zip, only an installer program: open the download page.
    pub installer_only: bool,
    /// Offered on Linux only: Musiton for Windows already comes with it.
    pub linux_only: bool,
    /// A folder of the release the plugin needs next to it: (end of its path, new name).
    pub data: Option<(&'static str, &'static str)>,
}

/// The plugins on offer (release files and licences checked on GitHub, 2026-11-30; how the
/// Linux files are named and packed, 2026-12-23).
pub const DOWNLOADS: &[Download] = &[
    // The owner's own synth. Its release file names never change (agreed 2026-12-23).
    Download {
        id: "soundify",
        name: "Soundify",
        maker: "Soundify",
        instrument: true,
        description: "Wavetable synthesizer: two oscillators with warp modes and wide unison, a sub and noise",
        licence: "GPL-3.0",
        repo: "spoerkfabian-oss/Soundify",
        tag: None,
        asset: &["plugins", "windows-x64"],
        only: &[],
        installer_only: false,
        linux_only: false,
        data: None,
    },
    Download {
        id: "surge-xt",
        name: "Surge XT",
        maker: "Surge Synth Team",
        instrument: true,
        description: "A large hybrid synthesizer with thousands of sounds, and its effects as a plugin of their own",
        licence: "GPL-3.0",
        repo: "surge-synthesizer/releases-xt",
        tag: None,
        asset: &["win64"],
        only: &[],
        installer_only: false,
        linux_only: true,
        data: Some(("share/surge-xt", "SurgeXTData")),
    },
    Download {
        id: "dexed",
        name: "Dexed",
        maker: "Digital Suburban",
        instrument: true,
        description: "FM synthesizer modelled on the Yamaha DX7; loads its sound banks",
        licence: "GPL-3.0",
        repo: "asb2m10/dexed",
        tag: None,
        asset: &["win64"],
        only: &[],
        installer_only: false,
        linux_only: true,
        data: None,
    },
    Download {
        id: "cardinal",
        name: "Cardinal",
        maker: "DISTRHO",
        instrument: true,
        description: "A modular synthesizer: patch hundreds of modules with cables, as an instrument or an effect",
        licence: "GPL-3.0",
        repo: "DISTRHO/Cardinal",
        tag: None,
        asset: &["win64"],
        only: &["CardinalSynth", "CardinalFX"],
        installer_only: false,
        linux_only: true,
        data: None,
    },
    Download {
        id: "dragonfly-reverb",
        name: "Dragonfly Reverb",
        maker: "Michael Willis",
        instrument: false,
        description: "Four reverbs: hall, room, plate and early reflections",
        licence: "GPL-3.0",
        repo: "michaelwillis/dragonfly-reverb",
        tag: None,
        asset: &["win64"],
        only: &[".vst3"],
        installer_only: false,
        linux_only: true,
        data: None,
    },
    Download {
        id: "ripplerx",
        name: "RipplerX",
        maker: "tiagolr",
        instrument: true,
        description: "Physically modelled percussion: mallets, membranes, plates, strings and bells struck in real time",
        licence: "GPL-3.0",
        repo: "tiagolr/ripplerx",
        tag: None,
        asset: &["win"],
        only: &[],
        installer_only: false,
        linux_only: false,
        data: None,
    },
    Download {
        id: "sfizz",
        name: "sfizz",
        maker: "SFZ Tools",
        instrument: true,
        description: "Plays SFZ sample libraries as a plugin (Musiton's own sample instrument also reads SFZ)",
        licence: "BSD-2-Clause",
        repo: "sfztools/sfizz",
        tag: None,
        asset: &["win64"],
        only: &[],
        installer_only: false,
        linux_only: false,
        data: None,
    },
    Download {
        id: "gate12",
        name: "Gate-12",
        maker: "tiagolr",
        instrument: false,
        description: "Trance gate and volume shaper: draw the rhythm of the volume, synced to the tempo",
        licence: "GPL-3.0",
        repo: "tiagolr/gate12",
        tag: None,
        asset: &["win"],
        only: &[],
        installer_only: false,
        linux_only: false,
        data: None,
    },
    Download {
        id: "filtr",
        name: "Filtr",
        maker: "tiagolr",
        instrument: false,
        description: "Filter with a drawable envelope synced to the tempo: rhythmic sweeps and wobbles",
        licence: "AGPL-3.0",
        repo: "tiagolr/filtr",
        tag: None,
        asset: &["win"],
        only: &[],
        installer_only: false,
        linux_only: false,
        data: None,
    },
    Download {
        id: "time12",
        name: "Time-12",
        maker: "tiagolr",
        instrument: false,
        description: "Time shaper: draw how the playback speeds up and slows down (tape stops, stutters)",
        licence: "GPL-3.0",
        repo: "tiagolr/time12",
        tag: None,
        asset: &["win"],
        only: &[],
        installer_only: false,
        linux_only: false,
        data: None,
    },
    Download {
        id: "reevr",
        name: "Reevr",
        maker: "tiagolr",
        instrument: false,
        description: "Convolution reverb with a drawable envelope (pumping and gated reverbs)",
        licence: "GPL-3.0",
        repo: "tiagolr/reevr",
        tag: None,
        asset: &["win"],
        only: &[],
        installer_only: false,
        linux_only: false,
        data: None,
    },
    Download {
        id: "fire",
        name: "Fire",
        maker: "jerryuhoo",
        instrument: false,
        description: "Multiband distortion and saturation with many drive types",
        licence: "AGPL-3.0",
        repo: "jerryuhoo/Fire",
        tag: None,
        asset: &["windows"],
        only: &[],
        installer_only: false,
        linux_only: false,
        data: None,
    },
    Download {
        id: "wolf-shaper",
        name: "Wolf Shaper",
        maker: "Wolf Plugins",
        instrument: false,
        description: "Waveshaper with a drawable curve: from warm saturation to hard folding",
        licence: "GPL-3.0",
        repo: "wolf-plugins/wolf-shaper",
        tag: None,
        asset: &["windows", "x64"],
        only: &[],
        installer_only: false,
        linux_only: false,
        data: None,
    },
    Download {
        id: "spectral-compressor",
        name: "Spectral Compressor",
        maker: "Robbert van der Helm",
        instrument: false,
        description: "Compresses and expands every frequency band separately: smooth sidechain ducking, de-essing, mastering",
        licence: "ISC",
        repo: "robbert-vdh/nih-plug",
        tag: Some("latest-builds"),
        asset: &["windows"],
        only: &["Spectral Compressor"],
        installer_only: false,
        linux_only: false,
        data: None,
    },
    Download {
        id: "diopser",
        name: "Diopser",
        maker: "Robbert van der Helm",
        instrument: false,
        description: "A phaser made of many all-pass filters: from subtle phase colour to big resonant swirls",
        licence: "ISC",
        repo: "robbert-vdh/nih-plug",
        tag: Some("latest-builds"),
        asset: &["windows"],
        only: &["Diopser"],
        installer_only: false,
        linux_only: false,
        data: None,
    },
    Download {
        id: "crisp",
        name: "Crisp",
        maker: "Robbert van der Helm",
        instrument: false,
        description: "Adds bright, crisp high end by ring-modulating the top of the sound with filtered noise",
        licence: "ISC",
        repo: "robbert-vdh/nih-plug",
        tag: Some("latest-builds"),
        asset: &["windows"],
        only: &["Crisp"],
        installer_only: false,
        linux_only: false,
        data: None,
    },
    Download {
        id: "buffr-glitch",
        name: "Buffr Glitch",
        maker: "Robbert van der Helm",
        instrument: false,
        description: "Repeats a short slice of the audio while a MIDI note is held: beat-repeat and glitch effects",
        licence: "ISC",
        repo: "robbert-vdh/nih-plug",
        tag: Some("latest-builds"),
        asset: &["windows"],
        only: &["Buffr Glitch"],
        installer_only: false,
        linux_only: false,
        data: None,
    },
    Download {
        id: "soft-vacuum",
        name: "Soft Vacuum",
        maker: "Robbert van der Helm",
        instrument: false,
        description: "Tube-style saturation with oversampling",
        licence: "ISC",
        repo: "robbert-vdh/nih-plug",
        tag: Some("latest-builds"),
        asset: &["windows"],
        only: &["Soft Vacuum"],
        installer_only: false,
        linux_only: false,
        data: None,
    },
    Download {
        id: "safety-limiter",
        name: "Safety Limiter",
        maker: "Robbert van der Helm",
        instrument: false,
        description: "Protects your ears: mutes and beeps when the level gets dangerous",
        licence: "ISC",
        repo: "robbert-vdh/nih-plug",
        tag: Some("latest-builds"),
        asset: &["windows"],
        only: &["Safety Limiter"],
        installer_only: false,
        linux_only: false,
        data: None,
    },
    Download {
        id: "loudness-war-winner",
        name: "Loudness War Winner",
        maker: "Robbert van der Helm",
        instrument: false,
        description: "Makes everything as loud as possible (on purpose, for fun and effects)",
        licence: "ISC",
        repo: "robbert-vdh/nih-plug",
        tag: Some("latest-builds"),
        asset: &["windows"],
        only: &["Loudness War Winner"],
        installer_only: false,
        linux_only: false,
        data: None,
    },
    Download {
        id: "puberty-simulator",
        name: "Puberty Simulator",
        maker: "Robbert van der Helm",
        instrument: false,
        description: "Pitches a voice an octave down with a cracking, glitchy character",
        licence: "ISC",
        repo: "robbert-vdh/nih-plug",
        tag: Some("latest-builds"),
        asset: &["windows"],
        only: &["Puberty Simulator"],
        installer_only: false,
        linux_only: false,
        data: None,
    },
    Download {
        id: "chow-tape",
        name: "CHOW Tape Model",
        maker: "Chowdhury DSP",
        instrument: false,
        description: "Analog tape machine: saturation, wow and flutter, tape loss (comes with its own installer)",
        licence: "GPL-3.0",
        repo: "jatinchowdhury18/AnalogTapeModel",
        tag: None,
        asset: &["win"],
        only: &[],
        installer_only: true,
        linux_only: false,
        data: None,
    },
];

/// `<data dir>/Plugins`.
pub fn root(data_dir: &Path) -> PathBuf {
    data_dir.join("Plugins")
}

/// Whether `d` is installed.
pub fn installed(data_dir: &Path, d: &Download) -> bool {
    root(data_dir).join(d.id).join(".complete").exists()
}

/// The plugins offered on `system`.
pub fn offered(system: System) -> impl Iterator<Item = &'static Download> {
    DOWNLOADS
        .iter()
        .filter(move |d| system == System::Linux || !d.linux_only)
}

/// Archive endings Musiton unpacks on Linux, the preferred ones first.
const LINUX_ARCHIVES: [&str; 5] = [".zip", ".tar.gz", ".tgz", ".tar.xz", ".deb"];

/// The release file for `d` on `system` among `assets`, never one for
/// another processor. Windows: a zip whose name holds every word of `d.asset`. Linux: an
/// archive whose name says Linux in one of the usual ways (makers rarely change these).
pub fn pick_asset<'a>(assets: &'a [Asset], d: &Download, system: System) -> Option<&'a Asset> {
    let find = |ending: &str| {
        assets.iter().find(|a| {
            let n = a.name.to_lowercase();
            let has = |words: &[&str]| words.iter().any(|w| n.contains(w));
            n.ends_with(ending)
                && !is_32_bit(&n)
                && match system {
                    System::Windows => d.asset.iter().all(|w| n.contains(w)),
                    System::Linux => {
                        (has(&["linux", "lnx", "ubuntu"]) || ending == ".deb")
                            && !has(&["arm", "aarch", "riscv", "i386", "i686", "debug", "source"])
                    }
                }
        })
    };
    match system {
        System::Windows => find(".zip"),
        System::Linux => LINUX_ARCHIVES.iter().find_map(|e| find(e)),
    }
}

fn is_32_bit(name: &str) -> bool {
    let n = name.to_lowercase();
    (n.contains("win32") || n.contains("32bit") || n.contains("32-bit") || n.contains("x86"))
        && !n.contains("x86_64")
        && !n.contains("x86-64")
        && !n.contains("64")
}

/// Unpacks the release file `archive`, called `name`, into `target`.
fn unpack(archive: &Path, name: &str, target: &Path, job: &Job) -> anyhow::Result<()> {
    let n = name.to_lowercase();
    if n.ends_with(".zip") {
        library::unpack(archive, target, job)?;
        return Ok(());
    }
    job.set(Status::Unpacking(0, 0));
    std::fs::create_dir_all(target)?;
    if !n.ends_with(".deb") {
        return untar(archive, target);
    }
    // Debian and Ubuntu have the program for their packages; elsewhere a package is an
    // archive of archives, and the files are in the one called "data.tar.…".
    let unpacked = std::process::Command::new("dpkg-deb")
        .arg("-x")
        .args([archive, target])
        .output();
    if unpacked.is_ok_and(|o| o.status.success()) {
        return Ok(());
    }
    let data = target.join(".data.tar");
    extract_deb_data(archive, &data)?;
    let result = untar(&data, target);
    let _ = std::fs::remove_file(&data);
    result
}

/// Unpacks a tar archive with the system's `tar`, which finds out the compression itself,
/// and keeps everything inside `target`.
fn untar(archive: &Path, target: &Path) -> anyhow::Result<()> {
    let out = std::process::Command::new("tar")
        .args(["--no-same-owner", "--no-same-permissions", "-C"])
        .arg(target)
        .arg("-xf")
        .arg(archive)
        .output()
        .map_err(|e| anyhow::anyhow!("the program tar could not be started: {e}"))?;
    anyhow::ensure!(
        out.status.success(),
        "the archive could not be unpacked: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(())
}

/// Copies the `data.tar.…` member of the Debian package `deb` to `to`. The package is an
/// `ar` archive: 60-byte headers (name in bytes 0–15, size in 48–57), members at even places.
fn extract_deb_data(deb: &Path, to: &Path) -> anyhow::Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(deb)?;
    let mut magic = [0_u8; 8];
    f.read_exact(&mut magic)?;
    anyhow::ensure!(&magic == b"!<arch>\n", "not a Debian package");
    let mut header = [0_u8; 60];
    while f.read_exact(&mut header).is_ok() {
        let text = |a: usize, b: usize| {
            String::from_utf8_lossy(header.get(a..b).unwrap_or_default())
                .trim()
                .to_owned()
        };
        let size: u64 = text(48, 58).parse()?;
        if text(0, 16).starts_with("data.tar") {
            std::io::copy(&mut f.take(size), &mut std::fs::File::create(to)?)?;
            return Ok(());
        }
        f.seek(SeekFrom::Current(i64::try_from(size + size % 2)?))?;
    }
    anyhow::bail!("the Debian package holds no files")
}

/// Copies the 64-bit VST3 bundles / files and CLAP files for `system` under `src` (never
/// looking inside a bundle), the licence files and the data folder of `d` into `dst`.
/// Returns how many plugins were copied.
pub fn collect_plugins(
    src: &Path,
    dst: &Path,
    d: &Download,
    system: System,
) -> std::io::Result<usize> {
    std::fs::create_dir_all(dst)?;
    let mut found = 0;
    let mut stack = vec![src.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir)?.flatten() {
            // Links in packages point to places of an installed system.
            if e.file_type().is_ok_and(|t| t.is_symlink()) {
                continue;
            }
            let p = e.path();
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let relative = p.strip_prefix(src).unwrap_or(&p);
            let rel = relative.to_string_lossy().to_lowercase();
            let plugin = if name.ends_with(".vst3") {
                // On Linux a VST3 is always a folder with the program for each processor.
                system == System::Windows || p.join("Contents/x86_64-linux").is_dir()
            } else {
                name.ends_with(".clap") && p.is_file()
            };
            if plugin {
                let wanted =
                    d.only.is_empty() || d.only.iter().any(|o| name.contains(&o.to_lowercase()));
                if wanted && !is_32_bit(&rel) {
                    copy_all(&p, &dst.join(p.file_name().unwrap_or_default()))?;
                    found += 1;
                }
            } else if let Some((_, to)) = d
                .data
                .filter(|(from, _)| p.is_dir() && relative.ends_with(from))
            {
                copy_all(&p, &dst.join(to))?;
            } else if p.is_dir() {
                stack.push(p);
            } else if name.starts_with("licen")
                || name.starts_with("copying")
                || name.starts_with("copyright")
                || name == "gpl.txt"
            {
                let lic = dst.join("licenses");
                std::fs::create_dir_all(&lic)?;
                std::fs::copy(&p, lic.join(p.file_name().unwrap_or_default()))?;
            }
        }
    }
    Ok(found)
}

fn copy_all(from: &Path, to: &Path) -> std::io::Result<()> {
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)?.flatten() {
            if !e.file_type().is_ok_and(|t| t.is_symlink()) {
                copy_all(&e.path(), &to.join(e.file_name()))?;
            }
        }
        Ok(())
    } else {
        std::fs::copy(from, to).map(|_| ())
    }
}

/// The newest release of `repo`: its tag and its files.
fn latest_release(
    agent: &ureq::Agent,
    repo: &str,
    tag: Option<&str>,
) -> anyhow::Result<(String, Vec<Asset>)> {
    let url = match tag {
        Some(t) => format!("https://api.github.com/repos/{repo}/releases/tags/{t}"),
        None => format!("https://api.github.com/repos/{repo}/releases/latest"),
    };
    let mut resp = agent.get(&url).call()?;
    let status = resp.status().as_u16();
    anyhow::ensure!(status == 200, "GitHub answered {status} for {repo}");
    let v: Value = serde_json::from_reader(resp.body_mut().as_reader())?;
    let tag = v["tag_name"].as_str().unwrap_or("").to_owned();
    let assets = update::parse_assets(&v).unwrap_or_default();
    Ok((tag, assets))
}

/// Downloads and installs `d` (worker thread).
fn install(agent: &ureq::Agent, d: &Download, data_dir: &Path, job: &Job) -> anyhow::Result<()> {
    let (tag, assets) = latest_release(agent, d.repo, d.tag)?;
    let Asset { name, url, sha256 } = pick_asset(&assets, d, HERE).ok_or_else(|| {
        anyhow::anyhow!(
            "no {} download in release {tag} ({})",
            HERE.name(),
            assets
                .iter()
                .map(|a| a.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )
    })?;
    let base = root(data_dir);
    let work = base.join(".download");
    std::fs::create_dir_all(&work)?;
    let part = work.join(format!("{}.part", d.id));
    library::download(agent, url, &part, job)?;
    update::verify(&part, sha256.as_deref())?;
    let unpacked = work.join(d.id);
    let _ = std::fs::remove_dir_all(&unpacked);
    let result = unpack(&part, name, &unpacked, job);
    // A damaged file must not be continued by the next try.
    let _ = std::fs::remove_file(&part);
    result?;
    let new = work.join(format!("{}-new", d.id));
    let _ = std::fs::remove_dir_all(&new);
    let found = collect_plugins(&unpacked, &new, d, HERE)?;
    let _ = std::fs::remove_dir_all(&unpacked);
    anyhow::ensure!(found > 0, "{name} holds no 64-bit VST3 or CLAP plugin");
    std::fs::write(new.join(".complete"), format!("{tag}\n{url}\n"))?;
    let old = work.join(format!("{}-old", d.id));
    let _ = std::fs::remove_dir_all(&old);
    exchange(&new, &base.join(d.id), &old).map_err(|e| {
        let _ = std::fs::remove_dir_all(&new);
        anyhow::anyhow!("the plugin is in use; restart Musiton and try again ({e})")
    })
}

/// Puts the folder `new` in the place of `target`, whose contents go to `old` (and are then
/// deleted). If that fails (Windows keeps the files of a loaded plugin), `target` stays.
fn exchange(new: &Path, target: &Path, old: &Path) -> std::io::Result<()> {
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

/// The "Plugin downloads" window.
#[derive(Default)]
pub struct Dialog {
    /// Whether it is shown.
    pub open: bool,
    filter: Filter,
    search: String,
    jobs: Vec<(&'static str, Job)>,
    /// Set when an install finished: the plugin list should be scanned.
    rescan: Arc<Mutex<bool>>,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    Instruments,
    Effects,
    Installed,
}

impl Dialog {
    /// Whether newly installed plugins should be scanned now (clears the flag).
    pub fn take_rescan(&mut self) -> bool {
        self.rescan
            .lock()
            .map(|mut r| std::mem::take(&mut *r))
            .unwrap_or(false)
    }

    fn start(&mut self, d: &'static Download, data_dir: &Path) {
        let job = Job::new();
        let (j, dir, rescan) = (job.clone(), data_dir.to_path_buf(), self.rescan.clone());
        std::thread::spawn(move || {
            let result = install(&library::agent(), d, &dir, &j);
            j.set(match result {
                Ok(()) => {
                    if let Ok(mut r) = rescan.lock() {
                        *r = true;
                    }
                    Status::Done
                }
                Err(e) => Status::Failed(e.to_string()),
            });
        });
        self.jobs.retain(|(id, _)| *id != d.id);
        self.jobs.push((d.id, job));
    }

    /// Draws the window.
    pub fn show(&mut self, ctx: &egui::Context, data_dir: Option<&Path>) {
        if !self.open {
            return;
        }
        let mut open = self.open;
        egui::Window::new("Plugin downloads")
            .open(&mut open)
            .default_size([640.0, 520.0])
            .show(ctx, |ui| {
                let Some(data_dir) = data_dir else {
                    ui.label("No data folder.");
                    return;
                };
                ui.label(format!(
                    "Free open-source plugins (VST3 / CLAP). One click downloads the newest {} \
                     release from the maker's GitHub page and adds it to Musiton.",
                    HERE.name()
                ));
                ui.horizontal(|ui| {
                    for (f, label) in [
                        (Filter::All, "All"),
                        (Filter::Instruments, "Instruments"),
                        (Filter::Effects, "Effects"),
                        (Filter::Installed, "Installed"),
                    ] {
                        ui.selectable_value(&mut self.filter, f, label);
                    }
                    ui.separator();
                    ui.add(
                        egui::TextEdit::singleline(&mut self.search)
                            .hint_text("Search")
                            .desired_width(160.0),
                    );
                });
                ui.separator();
                let search = self.search.to_lowercase();
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for d in offered(HERE) {
                        let done = installed(data_dir, d);
                        let shown = match self.filter {
                            Filter::All => true,
                            Filter::Instruments => d.instrument,
                            Filter::Effects => !d.instrument,
                            Filter::Installed => done,
                        } && (search.is_empty()
                            || format!("{} {} {}", d.name, d.maker, d.description)
                                .to_lowercase()
                                .contains(&search));
                        if !shown {
                            continue;
                        }
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                // Room for the buttons on the right.
                                ui.set_max_width(ui.available_width() - 190.0);
                                ui.horizontal(|ui| {
                                    ui.strong(d.name);
                                    ui.weak(if d.instrument { "Instrument" } else { "Effect" });
                                });
                                ui.label(d.description);
                                ui.weak(format!(
                                    "{} · {} · github.com/{}",
                                    d.maker, d.licence, d.repo
                                ));
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    self.row_action(ui, d, done, data_dir);
                                },
                            );
                        });
                        ui.separator();
                    }
                });
            });
        self.open = open;
    }

    fn row_action(&mut self, ui: &mut egui::Ui, d: &'static Download, done: bool, dir: &Path) {
        let job = self
            .jobs
            .iter()
            .find(|(id, _)| *id == d.id)
            .map(|(_, j)| j.clone());
        let status = job.as_ref().map(Job::status);
        match status {
            Some(Status::Downloading) | Some(Status::Unpacking(..)) => {
                let j = job.as_ref();
                let (got, total) = j.map_or((0, 0), |j| {
                    (
                        j.done.load(std::sync::atomic::Ordering::Relaxed),
                        j.total.load(std::sync::atomic::Ordering::Relaxed),
                    )
                });
                let p = if total > 0 {
                    got as f32 / total as f32
                } else {
                    0.0
                };
                ui.add(
                    egui::ProgressBar::new(p)
                        .corner_radius(0.0)
                        .desired_width(120.0)
                        .show_percentage(),
                );
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(200));
            }
            Some(Status::Failed(e)) => {
                if ui.button("Retry").clicked() {
                    self.start(d, dir);
                }
                ui.colored_label(egui::Color32::from_rgb(230, 90, 80), "failed")
                    .on_hover_text(e);
                download_page(ui, d);
            }
            _ if done => {
                ui.weak("Installed");
                if ui
                    .small_button("Update")
                    .on_hover_text("Gets the newest version. Restart Musiton afterwards if a song uses the plugin.")
                    .clicked()
                {
                    self.start(d, dir);
                    return;
                }
                if ui.small_button("Remove").clicked() {
                    let _ = std::fs::remove_dir_all(root(dir).join(d.id));
                    if let Ok(mut r) = self.rescan.lock() {
                        *r = true;
                    }
                }
            }
            _ if d.installer_only && HERE == System::Windows => {
                download_page(ui, d)
                    .on_hover_text("This plugin comes with its own installer program");
            }
            _ => {
                if ui.button("Install").clicked() {
                    self.start(d, dir);
                }
            }
        }
    }
}

fn download_page(ui: &mut egui::Ui, d: &Download) -> egui::Response {
    ui.hyperlink_to(
        "Download page",
        format!("https://github.com/{}/releases/latest", d.repo),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST: Download = Download {
        id: "t",
        name: "T",
        maker: "m",
        instrument: true,
        description: "",
        licence: "MIT",
        repo: "a/b",
        tag: None,
        asset: &["win", "64"],
        only: &["synth"],
        installer_only: false,
        linux_only: false,
        data: Some(("share/t", "TData")),
    };

    fn asset(name: &str) -> Asset {
        Asset {
            name: name.to_owned(),
            url: format!("https://x/{name}"),
            sha256: None,
        }
    }

    /// The files of Soundify's release build-10.
    #[test]
    fn soundify_gives_its_plugins_not_its_app() {
        let d = DOWNLOADS.iter().find(|d| d.id == "soundify").unwrap();
        let assets = [
            "SHA256SUMS",
            "Soundify-amd64.deb",
            "Soundify-linux-x86_64.tar.gz",
            "Soundify-plugins-linux-x86_64.zip",
            "Soundify-plugins-windows-x64.zip",
            "Soundify-setup.exe",
        ]
        .map(asset);
        let pick = |system| pick_asset(&assets, d, system).map(|a| a.name.as_str());
        assert_eq!(
            pick(System::Windows),
            Some("Soundify-plugins-windows-x64.zip")
        );
        assert_eq!(
            pick(System::Linux),
            Some("Soundify-plugins-linux-x86_64.zip")
        );
    }

    #[test]
    fn an_update_takes_the_place_of_the_old_version() {
        let dir = Folder::new("pd-exchange");
        let [new, target, old] = ["new", "target", "old"].map(|n| dir.0.join(n));
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(new.join("a"), b"1").unwrap();
        exchange(&new, &target, &old).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(new.join("b"), b"2").unwrap();
        exchange(&new, &target, &old).unwrap();
        assert!(target.join("b").exists() && !target.join("a").exists() && !old.exists());
        // Nothing to put there: the old version stays.
        assert!(exchange(&new, &target, &old).is_err());
        assert!(target.join("b").exists());
    }

    #[test]
    fn the_windows_64_bit_zip_is_picked() {
        let a = asset;
        let assets = vec![
            a("T-1.0-mac.zip"),
            a("T-1.0-win32.zip"),
            a("T-1.0-win64.exe"),
            a("T-1.0-win64.zip"),
        ];
        assert_eq!(
            pick_asset(&assets, &TEST, System::Windows).map(|x| x.name.as_str()),
            Some("T-1.0-win64.zip")
        );
        assert!(is_32_bit("plugins/x86/a.vst3") && !is_32_bit("x86_64/a.vst3"));
    }

    #[test]
    fn only_wanted_64_bit_plugins_and_licences_are_kept() {
        let src = std::env::temp_dir().join(format!("musiton-pd-src-{}", std::process::id()));
        let dst = std::env::temp_dir().join(format!("musiton-pd-dst-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&src);
        let _ = std::fs::remove_dir_all(&dst);
        let bundle = src.join("win64/MySynth.vst3/Contents/x86_64-win");
        std::fs::create_dir_all(&bundle).unwrap();
        std::fs::write(bundle.join("MySynth.vst3"), b"dll").unwrap();
        std::fs::create_dir_all(src.join("win32")).unwrap();
        std::fs::write(src.join("win32/MySynth.clap"), b"x").unwrap();
        std::fs::write(src.join("win64/MyFx.clap"), b"x").unwrap();
        std::fs::write(src.join("win64/MySynth.clap"), b"x").unwrap();
        std::fs::write(src.join("LICENSE"), b"GPL").unwrap();
        let n = collect_plugins(&src, &dst, &TEST, System::Windows).unwrap();
        assert_eq!(n, 2, "the VST3 bundle and the 64-bit CLAP of the synth");
        assert!(dst
            .join("MySynth.vst3/Contents/x86_64-win/MySynth.vst3")
            .exists());
        assert!(dst.join("MySynth.clap").exists() && !dst.join("MyFx.clap").exists());
        assert!(dst.join("licenses/LICENSE").exists());
        let _ = std::fs::remove_dir_all(&src);
        let _ = std::fs::remove_dir_all(&dst);
    }

    /// File names as the makers' build scripts produce them (read on 2026-12-23).
    #[test]
    fn the_linux_build_is_picked_from_every_makers_names() {
        let pick = |names: &[&str]| {
            let assets: Vec<_> = names.iter().map(|n| asset(n)).collect();
            pick_asset(&assets, &TEST, System::Linux).map(|x| x.name.clone())
        };
        for (names, want) in [
            (
                &[
                    "ripplerx-win-v1.zip",
                    "ripplerx-macos-v1.zip",
                    "ripplerx-linux-v1.zip",
                ][..],
                "ripplerx-linux-v1.zip",
            ),
            (
                &["Fire-2.1.1-Windows.zip", "Fire-2.1.1-Linux.zip"],
                "Fire-2.1.1-Linux.zip",
            ),
            (
                &["dexed-1.1.1-win.exe", "dexed-1.1.1-lnx.zip"],
                "dexed-1.1.1-lnx.zip",
            ),
            (
                &[
                    "DragonflyReverb-3.2.10-linux-arm64.tar.xz",
                    "DragonflyReverb-3.2.10-linux-i686.tar.xz",
                    "DragonflyReverb-3.2.10-linux-riscv64.tar.xz",
                    "DragonflyReverb-3.2.10-linux-x86_64.tar.xz",
                    "DragonflyReverb-3.2.10-win64.zip",
                ],
                "DragonflyReverb-3.2.10-linux-x86_64.tar.xz",
            ),
            (
                &[
                    "surge-xt-linux-arm64-1.3.4.tar.gz",
                    "surge-xt-linux-x64-1.3.4.deb",
                    "surge-xt-linux-x64-1.3.4.tar.gz",
                    "surge-xt-win64-1.3.4-pluginsonly.zip",
                ],
                "surge-xt-linux-x64-1.3.4.tar.gz",
            ),
            (
                &[
                    "Cardinal-linux-x86_64-debug-26.02.tar.xz",
                    "Cardinal-linux-aarch64-26.02.tar.gz",
                    "Cardinal-linux-x86_64-26.02.tar.gz",
                ],
                "Cardinal-linux-x86_64-26.02.tar.gz",
            ),
        ] {
            assert_eq!(pick(names).as_deref(), Some(want));
        }
        assert_eq!(pick(&["T-win64.zip", "T-mac.dmg", "T-source.tar.gz"]), None);
    }

    #[test]
    fn plugins_that_come_with_the_windows_version_are_offered_on_linux_only() {
        assert!(offered(System::Linux).any(|d| d.id == "surge-xt"));
        assert!(!offered(System::Windows).any(|d| d.id == "surge-xt"));
        assert!(offered(System::Windows).any(|d| d.id == "ripplerx"));
    }

    /// A folder for one test, removed at its end.
    struct Folder(PathBuf);
    impl Folder {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("musiton-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Unpacks a tar archive and a Debian package made here, as on a Linux computer.
    #[cfg(target_os = "linux")]
    #[test]
    fn linux_archives_give_the_linux_plugin_and_its_data() {
        let dir = Folder::new("pd-linux");
        let files = dir.0.join("files");
        for f in [
            "usr/lib/vst3/MySynth.vst3/Contents/x86_64-linux/MySynth.so",
            "usr/lib/vst3/WindowsSynth.vst3/Contents/x86_64-win/WindowsSynth.vst3",
            "usr/lib/clap/MySynth.clap",
            "usr/share/t/patches/one.fxp",
            "usr/share/doc/t/copyright",
        ] {
            let p = files.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, f).unwrap();
        }
        std::os::unix::fs::symlink("/", files.join("usr/lib/root")).unwrap();
        let tar = dir.0.join("t.tar.gz");
        let made = std::process::Command::new("tar")
            .arg("-C")
            .arg(&files)
            .arg("-czf")
            .arg(&tar)
            .arg(".")
            .status()
            .unwrap();
        assert!(made.success());
        // A Debian package: an `ar` archive with an odd-sized member before the files.
        let data = std::fs::read(&tar).unwrap();
        let mut deb = b"!<arch>\n".to_vec();
        for (name, bytes) in [("debian-binary", &b"2.0"[..]), ("data.tar.gz", &data)] {
            deb.extend(format!("{name:<16}{:<32}{:<10}`\n", "0", bytes.len()).bytes());
            deb.extend(bytes);
            deb.extend((bytes.len() % 2 == 1).then_some(b'\n'));
        }
        let package = dir.0.join("t.deb");
        std::fs::write(&package, deb).unwrap();
        let inner = dir.0.join("data.tar");
        extract_deb_data(&package, &inner).unwrap();
        assert_eq!(std::fs::read(&inner).unwrap(), data);

        for (archive, name) in [(&tar, "T-linux.tar.gz"), (&package, "T-linux.deb")] {
            let (out, dst) = (dir.0.join(name), dir.0.join(format!("{name}-dst")));
            unpack(archive, name, &out, &Job::new()).unwrap();
            assert_eq!(
                collect_plugins(&out, &dst, &TEST, System::Linux).unwrap(),
                2
            );
            let has = |f: &str| dst.join(f).is_file();
            assert!(has("MySynth.vst3/Contents/x86_64-linux/MySynth.so"));
            assert!(has("MySynth.clap") && has("TData/patches/one.fxp"));
            assert!(has("licenses/copyright") && !dst.join("WindowsSynth.vst3").exists());
        }
        let broken = dir.0.join("broken.tar.gz");
        std::fs::write(&broken, b"not an archive").unwrap();
        let out = dir.0.join("broken");
        assert!(unpack(&broken, "T-linux.tar.gz", &out, &Job::new()).is_err());
    }
}
