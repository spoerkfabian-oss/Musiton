//! Plugin downloads (Options → Plugin downloads…): free open-source VST3 / CLAP plugins
//! installed with one click. Each entry names its GitHub repository and which release file
//! holds the Windows build; Musiton asks GitHub for the newest release, downloads that zip,
//! keeps only the 64-bit VST3 and CLAP plugins (and the licence files) in
//! `<data dir>/Plugins/<id>/` and scans them. Plugins that are only offered as an installer
//! program open their download page instead.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use eframe::egui;
use serde_json::Value;

use crate::library::{self, Job, Status};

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
    /// Only plugins whose file name contains this are kept (e.g. one of several).
    pub only: Option<&'static str>,
    /// The release has no zip, only an installer program: open the download page.
    pub installer_only: bool,
}

/// The plugins on offer (release files and licences checked on GitHub, 2026-11-30). Plugins
/// shipped with Musiton (Surge XT, Dexed, Cardinal, Dragonfly Reverb) are not listed.
pub const DOWNLOADS: &[Download] = &[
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
        only: None,
        installer_only: false,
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
        only: None,
        installer_only: false,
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
        only: None,
        installer_only: false,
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
        only: None,
        installer_only: false,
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
        only: None,
        installer_only: false,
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
        only: None,
        installer_only: false,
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
        only: None,
        installer_only: false,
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
        only: None,
        installer_only: false,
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
        only: Some("Spectral Compressor"),
        installer_only: false,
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
        only: Some("Diopser"),
        installer_only: false,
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
        only: Some("Crisp"),
        installer_only: false,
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
        only: Some("Buffr Glitch"),
        installer_only: false,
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
        only: Some("Soft Vacuum"),
        installer_only: false,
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
        only: Some("Safety Limiter"),
        installer_only: false,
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
        only: Some("Loudness War Winner"),
        installer_only: false,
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
        only: Some("Puberty Simulator"),
        installer_only: false,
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
        only: None,
        installer_only: true,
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

/// The release file for `d` among `assets` (name, download URL): a zip whose name holds
/// every word of `d.asset`, not a 32-bit build.
pub fn pick_asset<'a>(
    assets: &'a [(String, String)],
    d: &Download,
) -> Option<&'a (String, String)> {
    assets.iter().find(|(name, _)| {
        let n = name.to_lowercase();
        n.ends_with(".zip") && d.asset.iter().all(|w| n.contains(w)) && !is_32_bit(&n)
    })
}

fn is_32_bit(name: &str) -> bool {
    let n = name.to_lowercase();
    (n.contains("win32") || n.contains("32bit") || n.contains("32-bit") || n.contains("x86"))
        && !n.contains("x86_64")
        && !n.contains("x86-64")
        && !n.contains("64")
}

/// Copies the 64-bit VST3 bundles / files and CLAP files under `src` (never looking inside
/// a bundle) and its licence files into `dst`. Returns how many plugins were copied.
pub fn collect_plugins(src: &Path, dst: &Path, only: Option<&str>) -> std::io::Result<usize> {
    std::fs::create_dir_all(dst)?;
    let mut found = 0;
    let mut stack = vec![src.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir)?.flatten() {
            let p = e.path();
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let rel = p
                .strip_prefix(src)
                .unwrap_or(&p)
                .to_string_lossy()
                .to_lowercase();
            let plugin = name.ends_with(".vst3") || (name.ends_with(".clap") && p.is_file());
            if plugin {
                let wanted = only.is_none_or(|o| name.contains(&o.to_lowercase()));
                if wanted && !is_32_bit(&rel) {
                    copy_all(&p, &dst.join(p.file_name().unwrap_or_default()))?;
                    found += 1;
                }
            } else if p.is_dir() {
                stack.push(p);
            } else if name.starts_with("licen") || name.starts_with("copying") || name == "gpl.txt"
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
            copy_all(&e.path(), &to.join(e.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(from, to).map(|_| ())
    }
}

/// The newest release of `repo`: (tag, [(file name, download URL)]).
fn latest_release(
    agent: &ureq::Agent,
    repo: &str,
    tag: Option<&str>,
) -> anyhow::Result<(String, Vec<(String, String)>)> {
    let url = match tag {
        Some(t) => format!("https://api.github.com/repos/{repo}/releases/tags/{t}"),
        None => format!("https://api.github.com/repos/{repo}/releases/latest"),
    };
    let mut resp = agent.get(&url).call()?;
    let status = resp.status().as_u16();
    anyhow::ensure!(status == 200, "GitHub answered {status} for {repo}");
    let v: Value = serde_json::from_reader(resp.body_mut().as_reader())?;
    let tag = v["tag_name"].as_str().unwrap_or("").to_owned();
    let assets = v["assets"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    Some((
                        x["name"].as_str()?.to_owned(),
                        x["browser_download_url"].as_str()?.to_owned(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    Ok((tag, assets))
}

/// Downloads and installs `d` (worker thread).
fn install(agent: &ureq::Agent, d: &Download, data_dir: &Path, job: &Job) -> anyhow::Result<()> {
    let (tag, assets) = latest_release(agent, d.repo, d.tag)?;
    let (name, url) = pick_asset(&assets, d).ok_or_else(|| {
        anyhow::anyhow!(
            "no Windows zip in release {tag} ({})",
            assets
                .iter()
                .map(|a| a.0.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )
    })?;
    let base = root(data_dir);
    let work = base.join(".download");
    std::fs::create_dir_all(&work)?;
    let part = work.join(format!("{}.zip.part", d.id));
    library::download(agent, url, &part, job)?;
    let unpacked = work.join(d.id);
    let _ = std::fs::remove_dir_all(&unpacked);
    library::unpack(&part, &unpacked, job)?;
    let target = base.join(d.id);
    let _ = std::fs::remove_dir_all(&target);
    let found = collect_plugins(&unpacked, &target, d.only)?;
    let _ = std::fs::remove_dir_all(&unpacked);
    let _ = std::fs::remove_file(&part);
    anyhow::ensure!(found > 0, "{name} holds no 64-bit VST3 or CLAP plugin");
    std::fs::write(target.join(".complete"), format!("{tag}\n{url}\n"))?;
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
                ui.label(
                    "Free open-source plugins (VST3 / CLAP). One click downloads the newest \
                     Windows release from the maker's GitHub page and adds it to Musiton.",
                );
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
                    for d in DOWNLOADS {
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
                    if DOWNLOADS.is_empty() {
                        ui.weak("No plugins listed yet.");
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
            }
            _ if done => {
                ui.weak("Installed");
                if ui.small_button("Remove").clicked() {
                    let _ = std::fs::remove_dir_all(root(dir).join(d.id));
                    if let Ok(mut r) = self.rescan.lock() {
                        *r = true;
                    }
                }
            }
            _ if d.installer_only => {
                ui.hyperlink_to(
                    "Download page",
                    format!("https://github.com/{}/releases/latest", d.repo),
                )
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
        only: Some("synth"),
        installer_only: false,
    };

    #[test]
    fn the_windows_64_bit_zip_is_picked() {
        let a = |n: &str| (n.to_owned(), format!("https://x/{n}"));
        let assets = vec![
            a("T-1.0-mac.zip"),
            a("T-1.0-win32.zip"),
            a("T-1.0-win64.exe"),
            a("T-1.0-win64.zip"),
        ];
        assert_eq!(
            pick_asset(&assets, &TEST).map(|x| x.0.as_str()),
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
        let n = collect_plugins(&src, &dst, TEST.only).unwrap();
        assert_eq!(n, 2, "the VST3 bundle and the 64-bit CLAP of the synth");
        assert!(dst
            .join("MySynth.vst3/Contents/x86_64-win/MySynth.vst3")
            .exists());
        assert!(dst.join("MySynth.clap").exists() && !dst.join("MyFx.clap").exists());
        assert!(dst.join("licenses/LICENSE").exists());
        let _ = std::fs::remove_dir_all(&src);
        let _ = std::fs::remove_dir_all(&dst);
    }
}
