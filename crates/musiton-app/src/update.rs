//! Self-update: every build CI publishes is a GitHub release `build-<n>` with
//! `Musiton-portable.zip` and `Musiton-setup.exe` for Windows and, when the Linux build
//! succeeded, `Musiton-linux-amd64.deb` and `Musiton-linux-x86_64.rpm`. Musiton compares
//! its own build number with the newest release, downloads the package for this copy and,
//! once Musiton has closed, a small script installs it: on Windows a PowerShell script
//! swaps the files (portable) or runs the setup; on Linux a shell script installs the
//! package with the system's package manager (`pkexec` asks for the password) and starts
//! Musiton again.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Receiver};

use eframe::egui;

use crate::library::{self, Job, Status};

/// This program's CI build number (`MUSITON_BUILD` at compile time; none for local builds).
pub const BUILD: Option<&str> = option_env!("MUSITON_BUILD");

const LATEST: &str = "https://api.github.com/repos/spoerkfabian-oss/Musiton/releases/latest";
const PORTABLE_ASSET: &str = "Musiton-portable.zip";
const SETUP_ASSET: &str = "Musiton-setup.exe";
const DEB_ASSET: &str = "Musiton-linux-amd64.deb";
const RPM_ASSET: &str = "Musiton-linux-x86_64.rpm";
/// Where the Linux packages install the program.
const LINUX_DIR: &str = "/opt/musiton";

/// The newest published build.
#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    /// Build number (from the tag `build-<n>`).
    pub build: u64,
    /// What changed (the commit message).
    pub notes: String,
    /// The release's files.
    pub assets: Vec<Asset>,
}

/// One file of a release.
#[derive(Debug, Clone, PartialEq)]
pub struct Asset {
    /// File name, e.g. `Musiton-setup.exe`.
    pub name: String,
    /// Download address.
    pub url: String,
    /// SHA-256 (hex) GitHub publishes for the file, if any.
    pub sha256: Option<String>,
}

impl Release {
    /// The file called `name`, if the release has it.
    pub fn asset(&self, name: &str) -> Option<&Asset> {
        self.assets.iter().find(|a| a.name == name)
    }
}

/// This program's build number, if it was built by CI.
pub fn current_build() -> Option<u64> {
    BUILD.and_then(|b| b.parse().ok())
}

/// Reads the GitHub API answer for a release.
pub fn parse_release(json: &str) -> Option<Release> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let build = v["tag_name"]
        .as_str()?
        .strip_prefix("build-")?
        .parse()
        .ok()?;
    Some(Release {
        build,
        notes: v["body"].as_str().unwrap_or_default().trim().to_owned(),
        assets: parse_assets(&v)?,
    })
}

/// The files in the GitHub API answer for a release.
pub(crate) fn parse_assets(release: &serde_json::Value) -> Option<Vec<Asset>> {
    let assets = release["assets"].as_array()?.iter().filter_map(|a| {
        Some(Asset {
            name: a["name"].as_str()?.to_owned(),
            url: a["browser_download_url"].as_str()?.to_owned(),
            sha256: a["digest"]
                .as_str()
                .and_then(|d| d.strip_prefix("sha256:"))
                .map(str::to_ascii_lowercase),
        })
    });
    Some(assets.collect())
}

/// How this copy of Musiton was installed.
#[derive(Debug, Clone, PartialEq)]
pub enum Install {
    /// Unpacked folder: the update replaces its files.
    Portable(PathBuf),
    /// Installed by the setup (its uninstaller sits next to the program).
    Setup,
    /// Linux: installed from the `.deb` (Ubuntu, Zorin, Mint, Debian).
    Deb,
    /// Linux: installed from the `.rpm` on a system with dnf (Fedora).
    Rpm,
    /// Linux: unpacked from the `.tar.gz` or built by hand; does not update itself.
    Unmanaged,
}

impl Install {
    /// The release file this copy updates from (none for an unmanaged Linux copy).
    pub fn asset(&self) -> Option<&'static str> {
        match self {
            Install::Portable(_) => Some(PORTABLE_ASSET),
            Install::Setup => Some(SETUP_ASSET),
            Install::Deb => Some(DEB_ASSET),
            Install::Rpm => Some(RPM_ASSET),
            Install::Unmanaged => None,
        }
    }
}

/// Windows: portable or installed, judged from the folder `exe_dir` of the running program.
pub fn windows_kind(exe_dir: &Path) -> Install {
    if exe_dir.join("uninstall.exe").exists() {
        Install::Setup
    } else {
        Install::Portable(exe_dir.to_owned())
    }
}

/// Linux: a copy in `/opt/musiton` came from a package; `deb` says dpkg knows the
/// package, `rpm` that the system installs rpm packages with dnf.
pub fn linux_kind(exe_dir: &Path, deb: bool, rpm: bool) -> Install {
    match (exe_dir == Path::new(LINUX_DIR), deb, rpm) {
        (false, _, _) => Install::Unmanaged,
        (true, true, _) => Install::Deb,
        (true, false, true) => Install::Rpm,
        (true, false, false) => Install::Unmanaged,
    }
}

/// How the running copy was installed (`None` if its folder is unknown).
fn this_install() -> Option<Install> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    Some(if cfg!(windows) {
        windows_kind(dir)
    } else {
        linux_kind(
            dir,
            Path::new("/var/lib/dpkg/info/musiton.list").exists(),
            Path::new("/usr/bin/dnf").exists(),
        )
    })
}

/// Marker the Linux update script leaves when installing the package failed.
fn failed_marker() -> PathBuf {
    work_dir().join("failed")
}

/// Work folder for downloads: `%TEMP%/musiton-update` on Windows (per user); on Linux
/// `~/.cache/musiton-update`, never the shared `/tmp`, where another user could swap the
/// package that gets installed with administrator rights.
fn work_dir() -> PathBuf {
    if cfg!(windows) {
        return std::env::temp_dir().join("musiton-update");
    }
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    cache.join("musiton-update")
}

/// Creates the work folder `dir`, readable by this user only on Linux.
fn make_private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(work_dir(), std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Asks GitHub for the newest release (blocking).
fn fetch_latest() -> anyhow::Result<Release> {
    let mut resp = library::agent()
        .get(LATEST)
        .header("Accept", "application/vnd.github+json")
        .call()?;
    let status = resp.status().as_u16();
    anyhow::ensure!(status == 200, "GitHub answered {status}");
    let body = resp.body_mut().read_to_string()?;
    parse_release(&body).ok_or_else(|| anyhow::anyhow!("no update package in the newest release"))
}

/// A downloaded update, ready to apply once Musiton has closed.
#[derive(Debug, Clone, PartialEq)]
pub enum Ready {
    /// Unpacked new portable folder.
    Portable(PathBuf),
    /// Downloaded setup program.
    Setup(PathBuf),
    /// Downloaded Linux `.deb` package.
    Deb(PathBuf),
    /// Downloaded Linux `.rpm` package.
    Rpm(PathBuf),
}

/// Downloads (and for portable copies unpacks) `release` on the calling thread.
fn prepare(release: &Release, install: &Install, job: &Job) -> anyhow::Result<Ready> {
    let dir = work_dir().join(format!("build-{}", release.build));
    make_private_dir(&dir)?;
    let agent = library::agent();
    let name = install
        .asset()
        .ok_or_else(|| anyhow::anyhow!("this copy does not update itself"))?;
    let asset = release
        .asset(name)
        .ok_or_else(|| anyhow::anyhow!("the newest release has no {name}"))?;
    let part = dir.join(format!("{name}.part"));
    // GitHub names a checksum for every file. Without one there is nothing to hold an
    // update against, and it is installed with administrator rights on Linux.
    let sum = checksum(asset)?;
    library::download(&agent, &asset.url, &part, job)?;
    verify(&part, Some(sum))?;
    match install {
        Install::Portable(_) => {
            job.set(Status::Unpacking(0, 0));
            let target = dir.join("files");
            if target.exists() {
                std::fs::remove_dir_all(&target)?;
            }
            library::unpack(&part, &target, job)?;
            anyhow::ensure!(
                target.join("Musiton.exe").exists(),
                "the update package has no Musiton.exe"
            );
            Ok(Ready::Portable(target))
        }
        Install::Setup | Install::Deb | Install::Rpm | Install::Unmanaged => {
            let file = dir.join(name);
            std::fs::rename(&part, &file)?;
            Ok(match install {
                Install::Deb => Ready::Deb(file),
                Install::Rpm => Ready::Rpm(file),
                _ => Ready::Setup(file),
            })
        }
    }
}

/// The published checksum of `asset`, which an update must have.
fn checksum(asset: &Asset) -> anyhow::Result<&str> {
    asset.sha256.as_deref().ok_or_else(|| {
        anyhow::anyhow!(
            "the release has no checksum for {}, so it is not installed",
            asset.name
        )
    })
}

/// Checks a downloaded file against the SHA-256 GitHub published for it; a damaged or
/// replaced download is deleted (the next try starts from scratch).
pub(crate) fn verify(file: &Path, sha256: Option<&str>) -> anyhow::Result<()> {
    use sha2::{Digest, Sha256};
    let Some(expected) = sha256 else {
        return Ok(());
    };
    let mut hasher = Sha256::new();
    std::io::copy(&mut std::fs::File::open(file)?, &mut hasher)?;
    let got: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if got != expected {
        let _ = std::fs::remove_file(file);
        anyhow::bail!("the download is damaged (checksum does not match); please try again");
    }
    Ok(())
}

/// Quotes `s` for a single-quoted PowerShell string.
fn ps_quote(s: &Path) -> String {
    format!("'{}'", s.display().to_string().replace('\'', "''"))
}

/// Quotes `s` for a single-quoted POSIX shell string.
fn sh_quote(s: &Path) -> String {
    format!("'{}'", s.display().to_string().replace('\'', "'\\''"))
}

/// The script that waits for Musiton (`pid`, program `exe`) to close, then installs
/// `ready`: PowerShell for Windows packages, POSIX shell for Linux packages.
pub fn script(ready: &Ready, exe: &Path, pid: u32) -> String {
    let install = match ready {
        // Wait for an automatic system update holding the package lock; do not reinstall
        // recommended packages the user removed.
        Ready::Deb(file) => format!(
            "apt-get -o DPkg::Lock::Timeout=300 install -y --no-install-recommends {}",
            sh_quote(file)
        ),
        Ready::Rpm(file) => format!("dnf install -y {}", sh_quote(file)),
        Ready::Portable(_) | Ready::Setup(_) => return windows_script(ready, exe, pid),
    };
    // pkexec shows the desktop's password dialog; a cancelled dialog or a failed install
    // leaves a marker that the next start reports. Musiton starts again either way.
    format!(
        "#!/bin/sh\n\
         while kill -0 {pid} 2>/dev/null; do sleep 0.2; done\n\
         if ! pkexec {install}; then touch {}; fi\n\
         {} >/dev/null 2>&1 &\n",
        sh_quote(&failed_marker()),
        sh_quote(exe)
    )
}

/// The PowerShell part of [`script`].
fn windows_script(ready: &Ready, exe: &Path, pid: u32) -> String {
    let mut s = format!(
        "$ErrorActionPreference = 'Continue'\r\n\
         Wait-Process -Id {pid} -ErrorAction SilentlyContinue\r\n\
         Start-Sleep -Milliseconds 500\r\n"
    );
    match ready {
        Ready::Portable(src) => {
            let dest = exe.parent().unwrap_or(exe);
            // robocopy merges folders and retries files that are still locked.
            // Exit codes 8 and above mean files could not be copied: say so instead of
            // starting a half-updated Musiton silently.
            s += &format!(
                "robocopy {} {} /E /R:10 /W:1 /NFL /NDL /NJH /NJS | Out-Null\r\n\
                 if ($LASTEXITCODE -ge 8) {{\r\n\
                 Add-Type -AssemblyName PresentationFramework\r\n\
                 [System.Windows.MessageBox]::Show('The Musiton update could not replace all files (are they in use?). Please run the update again or install it with the setup.', 'Musiton update') | Out-Null\r\n\
                 }}\r\n\
                 Start-Process -FilePath {}\r\n",
                ps_quote(src),
                ps_quote(dest),
                ps_quote(exe)
            );
        }
        Ready::Setup(setup) => {
            s += &format!("Start-Process -FilePath {}\r\n", ps_quote(setup));
        }
        Ready::Deb(_) | Ready::Rpm(_) => {}
    }
    s
}

/// Starts the script for `ready`; Musiton must close right after this.
pub fn launch(ready: &Ready) -> anyhow::Result<()> {
    let exe = std::env::current_exe()?;
    let text = script(ready, &exe, std::process::id());
    if matches!(ready, Ready::Deb(_) | Ready::Rpm(_)) {
        let path = work_dir().join("apply-update.sh");
        std::fs::write(&path, text)?;
        let mut cmd = std::process::Command::new("sh");
        cmd.arg(&path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // Own process group: closing a terminal Musiton was started from does not
            // stop the update.
            cmd.process_group(0);
        }
        cmd.spawn()?;
        return Ok(());
    }
    let path = work_dir().join("apply-update.ps1");
    std::fs::write(&path, text)?;
    let mut cmd = std::process::Command::new("powershell");
    cmd.args([
        "-NoProfile",
        "-ExecutionPolicy",
        "Bypass",
        "-WindowStyle",
        "Hidden",
        "-File",
    ])
    .arg(&path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.spawn()?;
    Ok(())
}

/// Update state shown in the UI.
#[derive(Default)]
pub struct Updater {
    check: Option<(Receiver<Result<Release, String>>, bool)>,
    /// A newer build that the user has not dismissed.
    offer: Option<Release>,
    /// Result of a check the user started from the menu.
    message: Option<String>,
    download: Option<(Job, Receiver<Result<Ready, String>>)>,
    /// Downloaded and waiting for Musiton to close.
    pub ready: Option<Ready>,
}

impl Updater {
    /// Looks for a newer build in the background; `manual` reports "up to date" too.
    pub fn check(&mut self, manual: bool) {
        if !manual && std::fs::remove_file(failed_marker()).is_ok() {
            self.message = Some(
                "The last update was not installed (the password dialog was closed, or the \
                 package manager reported an error). Try again with Help → Check for updates…"
                    .into(),
            );
        }
        if current_build().is_none() {
            if manual {
                self.message =
                    Some("This copy was built by hand, so it cannot update itself.".into());
            }
            return;
        }
        if this_install().is_some_and(|i| i.asset().is_none()) {
            if manual {
                self.message = Some(
                    "This copy does not update itself: install the .deb or .rpm from the \
                     Releases page of Musiton on GitHub, then it updates by itself."
                        .into(),
                );
            }
            return;
        }
        if self.check.is_some() || self.download.is_some() {
            return;
        }
        if !manual {
            remove_leftovers(&work_dir(), current_build(), std::time::SystemTime::now());
        }
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(fetch_latest().map_err(|e| e.to_string()));
        });
        self.check = Some((rx, manual));
    }

    /// True while something runs in the background (keep repainting).
    pub fn busy(&self) -> bool {
        self.check.is_some() || self.download.is_some()
    }

    fn poll(&mut self) {
        if let Some((rx, manual)) = &self.check {
            if let Ok(result) = rx.try_recv() {
                let manual = *manual;
                self.check = None;
                let fits = |r: &Release| {
                    this_install()
                        .and_then(|i| i.asset())
                        .is_some_and(|name| r.asset(name).is_some())
                };
                match result {
                    Ok(r) if Some(r.build) > current_build() && fits(&r) => self.offer = Some(r),
                    Ok(r) if Some(r.build) > current_build() && manual => {
                        self.message = Some(format!(
                            "Build {} is out, but it has no package for this system yet.",
                            r.build
                        ));
                    }
                    Ok(_) if manual => self.message = Some("Musiton is up to date.".into()),
                    Err(e) if manual => {
                        self.message = Some(format!("Could not check for updates: {e}"));
                    }
                    _ => {}
                }
            }
        }
        if let Some((_, rx)) = &self.download {
            if let Ok(result) = rx.try_recv() {
                self.download = None;
                match result {
                    Ok(ready) => self.ready = Some(ready),
                    Err(e) => self.message = Some(format!("The update failed: {e}")),
                }
            }
        }
    }

    fn start_download(&mut self, release: Release) {
        let Some(install) = this_install() else {
            self.message = Some("The program folder is unknown.".into());
            return;
        };
        let job = Job::new();
        let (tx, rx) = channel();
        let j = job.clone();
        std::thread::spawn(move || {
            let _ = tx.send(prepare(&release, &install, &j).map_err(|e| e.to_string()));
        });
        self.download = Some((job, rx));
    }

    /// Draws the update window; returns true when the user wants to install now.
    pub fn show(&mut self, ctx: &egui::Context) -> bool {
        self.poll();
        if let Some(msg) = self.message.clone() {
            let mut open = true;
            egui::Window::new("Updates")
                .collapsible(false)
                .resizable(false)
                .open(&mut open)
                .show(ctx, |ui| ui.label(msg));
            if !open {
                self.message = None;
            }
        }
        if let Some((job, _)) = &self.download {
            egui::Window::new("Updating Musiton")
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    let (done, total) = (
                        job.done.load(Ordering::Relaxed),
                        job.total.load(Ordering::Relaxed),
                    );
                    let (frac, text) = match job.status() {
                        Status::Unpacking(i, n) => {
                            (i as f32 / n.max(1) as f32, "Unpacking…".to_owned())
                        }
                        _ => (
                            done as f32 / total.max(1) as f32,
                            format!("Downloading… {} MB", done / 1_000_000),
                        ),
                    };
                    ui.add(
                        egui::ProgressBar::new(frac)
                            .corner_radius(0.0)
                            .text(text)
                            .desired_width(300.0),
                    );
                    if ui.button("Cancel").clicked() {
                        job.cancel.store(true, Ordering::Relaxed);
                    }
                });
        }
        let (mut install, mut later) = (false, false);
        if let Some(ready) = &self.ready {
            egui::Window::new("Update ready")
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label(match ready {
                        Ready::Portable(_) => "Musiton closes, swaps its files and starts again.",
                        Ready::Setup(_) => "Musiton closes and starts the setup.",
                        Ready::Deb(_) | Ready::Rpm(_) => {
                            "Musiton closes and asks for your password to install the \
                             update. Installing can take a minute; then Musiton starts again."
                        }
                    });
                    ui.horizontal(|ui| {
                        install = ui.button("Restart and update").clicked();
                        later = ui.button("Later").clicked();
                    });
                });
        }
        if later {
            self.ready = None;
        }
        let (mut start, mut later_offer) = (None, false);
        if let Some(r) = &self.offer {
            egui::Window::new("Update available")
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label(format!(
                        "Musiton build {} is out (you have build {}).",
                        r.build,
                        BUILD.unwrap_or("?")
                    ));
                    if !r.notes.is_empty() {
                        ui.add_space(4.0);
                        ui.label(egui::RichText::new(&r.notes).weak());
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button("Download update").clicked() {
                            start = Some(r.clone());
                        }
                        later_offer = ui.button("Later").clicked();
                    });
                });
        }
        if later_offer {
            self.offer = None;
        }
        if let Some(r) = start {
            self.offer = None;
            self.start_download(r);
        }
        install
    }
}

/// How long an update script may still be waiting (for the password) before its files
/// count as leftovers.
const APPLY_GRACE: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// Removes leftovers of applied updates from `dir`: downloads of builds up to `current`
/// (all of them when this copy has no build number). An update that is still being
/// applied (its script is newer than [`APPLY_GRACE`]) keeps everything, so starting
/// Musiton while the password dialog waits cannot delete the package it installs.
fn remove_leftovers(dir: &Path, current: Option<u64>, now: std::time::SystemTime) {
    let script = dir.join("apply-update.sh");
    let applying = std::fs::metadata(&script)
        .and_then(|m| m.modified())
        .is_ok_and(|t| now.duration_since(t).unwrap_or_default() < APPLY_GRACE);
    if applying {
        return;
    }
    let _ = std::fs::remove_file(&script);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name();
        let build = name
            .to_str()
            .and_then(|n| n.strip_prefix("build-"))
            .and_then(|b| b.parse::<u64>().ok());
        let old = match (build, current) {
            (Some(b), Some(c)) => b <= c,
            (Some(_), None) => true,
            (None, _) => false,
        };
        if old {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &str = r#"{
        "tag_name": "build-42",
        "body": "fix: something\n",
        "assets": [
            {"name": "Musiton-setup.exe", "browser_download_url": "https://x/setup.exe",
             "digest": "sha256:ABCDEF"},
            {"name": "Musiton-portable.zip", "browser_download_url": "https://x/portable.zip"}
        ]
    }"#;

    #[test]
    fn a_download_must_match_its_published_checksum() {
        let f = std::env::temp_dir().join(format!("musiton-verify-{}", std::process::id()));
        std::fs::write(&f, b"abc").unwrap();
        // SHA-256 of "abc".
        let good = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(verify(&f, Some(good)).is_ok());
        assert!(verify(&f, None).is_ok());
        assert!(verify(&f, Some(&good.replace('b', "c"))).is_err());
        assert!(!f.exists(), "a damaged download is deleted");
    }

    #[test]
    fn an_update_without_a_checksum_is_not_installed() {
        let r = parse_release(ANSWER).unwrap();
        assert_eq!(checksum(r.asset(SETUP_ASSET).unwrap()).unwrap(), "abcdef");
        assert!(checksum(r.asset(PORTABLE_ASSET).unwrap()).is_err());
    }

    #[test]
    fn reads_the_newest_release() {
        let r = parse_release(ANSWER).unwrap();
        assert_eq!(r.build, 42);
        assert_eq!(r.notes, "fix: something");
        let portable = r.asset(PORTABLE_ASSET).unwrap();
        let setup = r.asset(SETUP_ASSET).unwrap();
        assert_eq!(portable.url, "https://x/portable.zip");
        assert_eq!(setup.url, "https://x/setup.exe");
        assert_eq!(setup.sha256.as_deref(), Some("abcdef"));
        assert_eq!(portable.sha256, None);
        assert!(
            r.asset(DEB_ASSET).is_none(),
            "a release without Linux packages"
        );
        assert!(parse_release(&ANSWER.replace("build-42", "v1.0")).is_none());
    }

    #[test]
    fn tells_portable_from_installed_copies() {
        let dir = std::env::temp_dir().join(format!("musiton-kind-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(windows_kind(&dir), Install::Portable(dir.clone()));
        std::fs::write(dir.join("uninstall.exe"), b"").unwrap();
        assert_eq!(windows_kind(&dir), Install::Setup);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn tells_linux_packages_from_unpacked_copies() {
        let opt = Path::new(LINUX_DIR);
        assert_eq!(linux_kind(opt, true, true), Install::Deb);
        assert_eq!(linux_kind(opt, false, true), Install::Rpm);
        assert_eq!(linux_kind(opt, false, false), Install::Unmanaged);
        let home = Path::new("/home/me/Musiton");
        assert_eq!(linux_kind(home, true, true), Install::Unmanaged);
        assert_eq!(Install::Unmanaged.asset(), None);
        assert_eq!(Install::Rpm.asset(), Some(RPM_ASSET));
    }

    #[test]
    fn the_linux_script_waits_installs_with_pkexec_and_restarts() {
        let exe = Path::new("/opt/musiton/musiton");
        let deb = Path::new("/tmp/it's/Musiton-linux-amd64.deb");
        let s = script(&Ready::Deb(deb.to_owned()), exe, 7);
        assert!(s.starts_with("#!/bin/sh\n"));
        assert!(s.contains("while kill -0 7 "));
        assert!(s.contains("pkexec apt-get -o DPkg::Lock::Timeout=300 install -y --no-install-recommends '/tmp/it'\\''s/Musiton-linux-amd64.deb'"));
        assert!(s.contains("'/opt/musiton/musiton' >/dev/null 2>&1 &"));
        assert!(!s.contains("robocopy"));
        let s = script(&Ready::Rpm("/tmp/a.rpm".into()), exe, 7);
        assert!(s.contains("pkexec dnf install -y '/tmp/a.rpm'"));
    }

    #[test]
    fn the_script_waits_then_swaps_files_or_runs_the_setup() {
        let dest = Path::new("Musiton (1)");
        let exe = dest.join("Musiton.exe");
        let src = Path::new("update").join("files");
        let s = script(&Ready::Portable(src.clone()), &exe, 7);
        assert!(s.starts_with("$ErrorActionPreference"));
        assert!(s.contains("Wait-Process -Id 7"));
        assert!(s.contains(&format!("robocopy '{}' 'Musiton (1)'", src.display())));
        assert!(s.contains(&format!("Start-Process -FilePath '{}'", exe.display())));
        let setup = Path::new("it's").join("Musiton-setup.exe");
        let s = script(&Ready::Setup(setup.clone()), &exe, 7);
        let quoted = setup.display().to_string().replace('\'', "''");
        assert!(s.contains(&format!("Start-Process -FilePath '{quoted}'")));
        assert!(quoted.contains("it''s"));
        assert!(!s.contains("robocopy"));
    }

    #[test]
    fn leftovers_go_but_a_waiting_update_keeps_its_package() {
        let dir = std::env::temp_dir().join(format!("musiton-leftovers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for b in ["build-5", "build-7", "build-9"] {
            std::fs::create_dir_all(dir.join(b)).unwrap();
        }
        std::fs::write(dir.join("apply-update.sh"), "#!/bin/sh").unwrap();
        let now = std::time::SystemTime::now();
        // The script was just written: an update is waiting for the password.
        remove_leftovers(&dir, Some(7), now);
        assert!(dir.join("build-5").is_dir() && dir.join("apply-update.sh").is_file());
        // An hour later it is a leftover: builds up to 7 go, a newer download stays.
        remove_leftovers(&dir, Some(7), now + APPLY_GRACE * 2);
        assert!(!dir.join("build-5").exists() && !dir.join("build-7").exists());
        assert!(dir.join("build-9").is_dir());
        assert!(!dir.join("apply-update.sh").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
