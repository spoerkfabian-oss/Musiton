# .github/workflows/

GitHub Actions workflows. `ci.yml` and `installer.yml` run on every push to `main`; `windows-test.yml` runs after each successful installer build. Results are under **Actions** on GitHub.

| File | What it does |
|---|---|
| `ci.yml` | On Windows and Linux: `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test --workspace` (with a fixed release of Soundify for the plugin smoke test) and a release-mode `cargo check`. A red run means a commit broke formatting, lints or tests. |
| `installer.yml` | Workflow **Installers**: builds every package in one run, in three jobs. `windows`: installs `cargo-packager` and builds the NSIS installer (`cargo packager --release` in `crates/musiton-app`), artifacts **Musiton-setup** and **Musiton-portable**. `linux` (Ubuntu 22.04): builds the `.deb`, `.rpm` and `.tar.gz` with `scripts/make-linux-packages.sh`, installs the `.deb` and starts Musiton once, artifact **Musiton-linux**. `release`: puts all files into one artifact, **Musiton-all**, and on `main` publishes them together as the GitHub release `build-<run number>` (`Musiton-setup.exe`, `Musiton-portable.zip`, `Musiton-linux-amd64.deb`, `Musiton-linux-x86_64.rpm`, `Musiton-linux-x86_64.tar.gz`; the highest build number is marked latest; only the five highest are kept). If only the Linux build fails, the release still comes out with the Windows files. It can also be started by hand ("Run workflow"). The run number is compiled into Musiton (`MUSITON_BUILD`), and Musiton's self-updater compares it with the newest release. A newer push cancels a running build; a re-run of an older one never cancels a newer build. Only the `release` job gets a token that may write releases. |
| `windows-test.yml` | On a fresh Windows machine: takes the **Musiton-portable** build of the last installer run, checks that the bundled plugins are there, runs `Musiton.exe --check-plugins` (plugin self-test) and drives the app through `--remote-control` (state, demo song, play, screenshots). Report, screenshots and log are the artifact **windows-test**; the plugin report is also on the run's summary page. The machine has no sound card and no GPU, so levels and sound cannot be checked there. |

A second artifact, **Musiton-portable**, holds `Musiton.exe`, `ffmpeg.exe` and FFmpeg's licence: it runs without installing (no file association, no Start-menu entry).

Before packaging, `installer.yml` downloads the newest stable LGPL Windows build of FFmpeg from [BtbN/FFmpeg-Builds](https://github.com/BtbN/FFmpeg-Builds) into `target/release/` (`ffmpeg.exe`, `FFMPEG-LICENSE.txt`). The installer and the portable folder ship both, unmodified; Musiton runs `ffmpeg.exe` as a separate program for the video track and for MP3/OGG export.

It also downloads the newest Windows releases of free plugins into `target/release/plugins/` (VST3 and CLAP): Surge XT, Dexed, Cardinal (Synth and FX, VST3) and Dragonfly Reverb (VST3). A plugin is only shipped if GitHub reports a free licence for its repository (GPL, LGPL, MIT, BSD, ISC, Apache); one that cannot be fetched only gives a warning. Licence files go to `plugins/licenses/<name>/`, and `README.txt` lists what was shipped with versions, licences and sources. Surge XT's factory data (`SurgeXTData`) comes from the source archive of the same release. '$' in file names is replaced (NSIS cannot take it). Installer and portable folder ship this `plugins/` folder; Musiton searches it first.

The installer settings (product name, icons, `.musiton` file association) are in `[package.metadata.packager]` of `crates/musiton-app/Cargo.toml`.

Note: `ci.yml` sets `RUSTFLAGS=-D warnings`. This replaces the `x86-64-v2` flag from `.cargo/config.toml` for CI builds; the results are the same.
