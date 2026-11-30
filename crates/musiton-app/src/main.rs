//! Musiton — a digital audio workstation.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets;
mod audio_dialog;
mod auto_record;
mod browser;
mod command_search;
mod demo;
mod document;
mod engine_graph;
mod export;
mod export_dialog;
mod library;
mod midi_record;
mod notices;
mod plugin_check;
mod plugin_set;
mod plugins;
mod presets;
mod relink;
mod remote;
mod session;
mod settings;
mod settings_dialog;
mod sound_packs;
mod start;
mod templates;
mod transport;
mod update;
mod video_view;
mod warp;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui;
use musiton_engine::EngineHandle;
use musiton_io::audio::{self, AudioOutput, OutputRequest};
use musiton_project::EXTENSION;
use musiton_ui::arrange::{Arrange, ArrangeInput};
use musiton_ui::UiAction;
use tracing_subscriber::EnvFilter;

use assets::{AssetStore, ImportDone, ImportTarget, Importer};
use audio_dialog::AudioDialog;
use browser::{Browser, BrowserAction, BrowserInput};
use document::Document;
use settings::{AudioSettings, Settings};
use transport::{EngineSync, Transport};

/// In debug builds every allocation inside `musiton_engine::rt::no_alloc` aborts.
#[cfg(debug_assertions)]
#[global_allocator]
static ALLOC: musiton_engine::rt::AllocDisabler = musiton_engine::rt::AllocDisabler;

/// Application name shown in the window title.
const APP_NAME: &str = "Musiton";
/// How long status messages stay visible.
const STATUS_TIME: Duration = Duration::from_secs(5);
/// An output that has not asked for audio this long after starting counts as not playing.
const AUDIO_START_TIME: Duration = Duration::from_secs(3);

/// Set (to anything) when Musiton restarts itself with the OpenGL renderer.
const RENDERER_ENV: &str = "MUSITON_RENDERER";

fn main() -> anyhow::Result<()> {
    // Sandbox host mode (started by Musiton to run one plugin in its own process).
    let all: Vec<String> = std::env::args().skip(1).collect();
    if all
        .first()
        .is_some_and(|a| a == musiton_plugin_host::HOST_ARG)
    {
        std::process::exit(musiton_plugin_host::run_host(&all[1..]));
    }
    // Remote-control client: sends one command to a running Musiton.
    if all.first().is_some_and(|a| a == remote::CLIENT_ARG) {
        remote::client(all.get(1).map_or("{}", String::as_str));
    }
    // Plugin self-test modes (see `plugin_check`).
    match (all.first().map(String::as_str), all.get(1)) {
        (Some(plugin_check::CHECK_ONE_ARG), _) => plugin_check::check_one(&all[1..]),
        (Some(plugin_check::CHECK_ALL_ARG), Some(report)) => {
            return plugin_check::check_all(Path::new(report));
        }
        _ => {}
    }
    // Scanner mode (started by Musiton itself to load plugins safely in another process).
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|a| a == plugins::SCAN_ARG) {
        if let Some(file) = args.next() {
            plugins::scan_mode(Path::new(&file));
        }
    }
    let log_path = init_logging();
    // Panics also go into the log file (release builds have no console).
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!("panic: {info}");
        default_hook(info);
    }));
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "starting {APP_NAME}");

    let remote_on = all.iter().any(|a| a == remote::SERVER_ARG);
    let open_arg = std::env::args_os()
        .skip(1)
        .find(|a| a != remote::SERVER_ARG)
        .map(PathBuf::from);
    let opengl = std::env::var_os(RENDERER_ENV).is_some_and(|v| v == "opengl");
    let options = eframe::NativeOptions {
        renderer: if opengl {
            eframe::Renderer::Glow
        } else {
            eframe::Renderer::Wgpu
        },
        viewport: egui::ViewportBuilder::default()
            .with_title(APP_NAME)
            .with_inner_size([1280.0, 800.0])
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon-256.png"))
                    .unwrap_or_default(),
            ),
        ..Default::default()
    };
    let result = eframe::run_native(
        APP_NAME,
        options,
        Box::new(move |cc| {
            let mut app = App::new(open_arg);
            if remote_on {
                // Automated tests click by position; no window in the way.
                app.start.open = false;
                match remote::Server::start(cc.egui_ctx.clone()) {
                    Ok(server) => app.remote = Some(server),
                    Err(e) => tracing::error!("remote control could not start: {e}"),
                }
            }
            Ok(Box::new(app))
        }),
    );
    let Err(e) = result else {
        return Ok(());
    };
    tracing::error!("the window could not be opened: {e}");
    // The graphics driver may not support the default renderer (wgpu: DirectX 12 /
    // Vulkan). A window can only be created once per process, so restart with OpenGL.
    if !opengl {
        let restarted = std::env::current_exe().and_then(|exe| {
            std::process::Command::new(exe)
                .args(std::env::args_os().skip(1))
                .env(RENDERER_ENV, "opengl")
                .spawn()
        });
        match restarted {
            Ok(_) => {
                tracing::info!("restarted with the OpenGL renderer");
                return Ok(());
            }
            Err(err) => tracing::error!("restart with OpenGL failed: {err}"),
        }
    }
    let log = log_path.map_or_else(String::new, |p| format!("\n\nDetails: {}", p.display()));
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("Musiton could not start")
        .set_description(format!(
            "The window could not be opened with your graphics driver.\n\n{e}\n\n\
             Updating the graphics driver usually helps.{log}"
        ))
        .show();
    Err(anyhow::anyhow!("failed to start UI: {e}"))
}

/// Logs to stderr and to `musiton.log` in the data folder (rewritten at every start), so
/// problems can be traced on PCs without a console. Returns the log file's path.
fn init_logging() -> Option<PathBuf> {
    use tracing_subscriber::fmt::writer::MakeWriterExt;
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,wgpu=warn"));
    let file = Settings::data_dir().and_then(|dir| {
        std::fs::create_dir_all(&dir).ok()?;
        let path = dir.join("musiton.log");
        Some((std::fs::File::create(&path).ok()?, path))
    });
    match file {
        Some((file, path)) => {
            tracing_subscriber::fmt()
                .with_env_filter(filter)
                .with_ansi(false)
                .with_writer(std::sync::Mutex::new(file).and(std::io::stderr))
                .init();
            Some(path)
        }
        None => {
            tracing_subscriber::fmt().with_env_filter(filter).init();
            None
        }
    }
}

/// Something that has to wait until the user decided about unsaved changes.
#[derive(Debug, Clone, PartialEq)]
enum Pending {
    New,
    /// New project from the genre template with this index.
    Template(usize),
    Open(Option<PathBuf>),
    Quit,
    /// Close and install the downloaded update.
    Update,
}

/// Top-level application state (UI thread).
struct App {
    settings: Settings,
    settings_path: Option<PathBuf>,
    doc: Document,
    output: Option<(AudioOutput, EngineHandle)>,
    sync: EngineSync,
    transport: Transport,
    audio_error: Option<String>,
    audio_dialog: AudioDialog,
    status: Option<(String, Instant)>,
    pending: Option<Pending>,
    allow_close: bool,
    title: String,
    arrange: Arrange,
    mixer: musiton_ui::mixer::Mixer,
    piano_roll: musiton_ui::piano_roll::PianoRoll,
    steps: musiton_ui::step_seq::StepSequencer,
    device_panel: musiton_ui::device_panel::DevicePanel,
    /// User presets per device type: (name, values).
    user_presets: presets::PresetMap,
    bottom_tab: BottomTab,
    show_shortcuts: bool,
    /// Show the undo history window.
    show_history: bool,
    start: start::StartWindow,
    notices: notices::Notices,
    updater: update::Updater,
    library: library::Dialog,
    /// The Ctrl+K command search.
    command_search: command_search::CommandSearch,
    assets: AssetStore,
    importer: Importer,
    /// SFZ instruments being read in the background.
    sfz_loader: assets::SfzLoader,
    relink: relink::RelinkDialog,
    /// Background conversion of the project's audio to the device rate.
    converting: Option<std::sync::mpsc::Receiver<assets::Converted>>,
    /// Assets whose conversion failed (not retried; they play interpolated).
    conversion_failed: std::collections::HashSet<(musiton_core::ids::AssetId, u32)>,
    /// The video window.
    video: video_view::VideoView,
    /// Installed plugins and their scanner.
    plugins: plugins::Plugins,
    /// Plugin instances of the open song.
    plugin_set: plugin_set::PluginSet,
    /// Plugin instances used by a running export.
    export_plugins: Vec<musiton_plugin_host::Plugin>,
    /// A plugin's settings changed since the last autosave (they are not in the song).
    plugins_dirty: bool,
    /// When plugin settings were last autosaved on their own.
    plugins_autosaved: Instant,
    /// Background time-stretching of warped clips.
    warping: Option<std::sync::mpsc::Receiver<Vec<(u64, musiton_core::audio::AudioData)>>>,
    graph: GraphState,
    browser: Browser,
    /// Whether the sound packs are made and current (checked once, `None` = not yet).
    sound_packs_ok: Option<bool>,
    /// A file being read for the browser's preview.
    audition: Option<std::sync::mpsc::Receiver<Box<musiton_engine::Audition>>>,
    input: Option<musiton_io::audio::AudioInputStream>,
    input_error: Option<String>,
    /// When the output was last started (for noticing one that never plays).
    audio_started: Instant,
    /// The chosen output failed and the system default is used instead.
    audio_fallback: bool,
    writers: Vec<musiton_io::recording::DiskWriter>,
    measuring: bool,
    midi: Option<musiton_io::midi::MidiInputStream>,
    midi_error: Option<String>,
    /// Live MIDI recorded per track, waiting for recording to end.
    midi_rec:
        std::collections::HashMap<musiton_core::ids::TrackId, Vec<musiton_engine::nodes::RecMidi>>,
    /// Control moves being recorded into automation lanes.
    auto_rec: auto_record::AutoRecorder,
    /// Control moves made while playing without recording.
    capture: auto_record::Capture,
    export_dialog: export_dialog::ExportDialog,
    settings_dialog: settings_dialog::SettingsDialog,
    /// Offered after a crash (one at a time).
    recovery: Vec<session::Recovery>,
    /// An error to show in a dialog.
    error: Option<String>,
    /// Set after an internal error: the UI only shows the error dialog.
    broken: bool,
    /// Control port for automated tests (`--remote-control`).
    remote: Option<remote::Server>,
    /// Input from remote commands, fed into the window frame by frame.
    injector: remote::Injector,
    /// This session's crash-detection lock.
    session: Option<session::SessionLock>,
    export_task: Option<export::ExportTask>,
    /// Transport state of the previous frame.
    was_playing: bool,
}

/// Installed plugins as choices for the device panel menus.
fn plugin_choices(
    plugins: &[musiton_plugin_host::PluginInfo],
) -> Vec<musiton_ui::device_panel::PluginChoice> {
    plugins
        .iter()
        .map(|p| musiton_ui::device_panel::PluginChoice {
            label: format!("{} ({})", p.name, p.format.name()),
            vendor: p.vendor.clone(),
            instrument: p.instrument,
            kind: musiton_project::DeviceKind::Plugin {
                format: p.format.name().to_owned(),
                path: p.path.display().to_string(),
                plugin_id: p.id.clone(),
                name: p.name.clone(),
                instrument: p.instrument,
                sandbox: false,
            },
        })
        .collect()
}

/// Effect types for the device panel and the browser.
fn effect_types() -> Vec<musiton_ui::device_panel::DeviceType> {
    musiton_devices::EFFECTS
        .iter()
        .map(|t| musiton_ui::device_panel::DeviceType {
            type_id: t.type_id,
            name: t.name,
            params: t.params,
            uses_samples: false,
            listed: true,
            sfz: false,
            presets: Vec::new(),
            drum_param: None,
            root_param: None,
            sidechain_param: t.sidechain_param,
            quick: &[],
        })
        .collect()
}

/// Two soft bell tones (E6, then B6) for the export-finished chime.
fn chime(rate: f32) -> musiton_engine::Audition {
    let note = |hz: f32, at: f32, t: f32| {
        let t = t - at;
        if t < 0.0 {
            return 0.0;
        }
        let attack = (t / 0.005).min(1.0);
        let decay = (-t * 6.0).exp();
        let phase = std::f32::consts::TAU * hz * t;
        attack * decay * (phase.sin() + 0.3 * (2.0 * phase).sin()) * 0.3
    };
    let frames = (0..(rate * 0.9) as usize)
        .map(|i| {
            let t = i as f32 / rate;
            let s = note(1318.5, 0.0, t) + note(1975.5, 0.12, t);
            [s, s]
        })
        .collect();
    musiton_engine::Audition { frames }
}

/// Longest preview played (a whole song would take long to read).
const PREVIEW_SECONDS: usize = 30;

/// The first [`PREVIEW_SECONDS`] of `audio` as stereo frames (mono is doubled).
fn audition_frames(audio: &musiton_core::audio::AudioData, rate: u32) -> musiton_engine::Audition {
    let n = audio.frames().min(PREVIEW_SECONDS * rate as usize);
    let left = audio.channels.first();
    let right = audio.channels.get(1).or(left);
    let frames = (0..n)
        .map(|i| {
            let at = |c: Option<&Vec<f32>>| c.and_then(|c| c.get(i)).copied().unwrap_or(0.0);
            [at(left), at(right)]
        })
        .collect();
    musiton_engine::Audition { frames }
}

/// What the running engine graph was built from.
#[derive(Default)]
struct GraphState {
    revision: Option<u64>,
    asset_gen: u64,
    structure: Option<engine_graph::Structure>,
    info: engine_graph::GraphInfo,
    /// Parameter values already sent to the engine.
    sent: std::collections::HashMap<engine_graph::ParamKey, f32>,
    /// Recording chunks the disk could not keep up with.
    record_dropped: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// Automation last sent to the engine.
    sent_automation: Option<musiton_engine::automation::Automation>,
    /// Notes last sent to each instrument track's node.
    sent_notes:
        std::collections::HashMap<musiton_core::ids::TrackId, musiton_engine::nodes::MidiNotes>,
    /// Document revision the notes were last checked at.
    notes_rev: Option<u64>,
    /// Live MIDI captured by armed instrument tracks.
    midi_taps: Vec<(
        musiton_core::ids::TrackId,
        rtrb::Consumer<musiton_engine::nodes::RecMidi>,
    )>,
}

/// Tabs of the bottom panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum BottomTab {
    #[default]
    Editor,
    Steps,
    Device,
    Mixer,
}

impl App {
    fn new(open: Option<PathBuf>) -> Self {
        let settings_path = Settings::default_path();
        let settings = settings_path
            .as_deref()
            .map(Settings::load_from)
            .unwrap_or_default();
        let mut app = Self {
            settings,
            settings_path,
            doc: Document::default(),
            output: None,
            sync: EngineSync::default(),
            transport: Transport::default(),
            audio_error: None,
            audio_dialog: AudioDialog::default(),
            status: None,
            pending: None,
            allow_close: false,
            title: String::new(),
            arrange: Arrange::new(),
            mixer: musiton_ui::mixer::Mixer::default(),
            piano_roll: musiton_ui::piano_roll::PianoRoll::default(),
            steps: musiton_ui::step_seq::StepSequencer::default(),
            device_panel: musiton_ui::device_panel::DevicePanel::default(),
            user_presets: presets::load_all(),
            bottom_tab: BottomTab::default(),
            show_shortcuts: false,
            show_history: false,
            start: start::StartWindow::default(),
            notices: notices::Notices::default(),
            updater: update::Updater::default(),
            library: library::Dialog::default(),
            command_search: command_search::CommandSearch::default(),
            assets: AssetStore::default(),
            importer: Importer::default(),
            sfz_loader: assets::SfzLoader::default(),
            relink: relink::RelinkDialog::default(),
            converting: None,
            conversion_failed: std::collections::HashSet::new(),
            warping: None,
            video: video_view::VideoView::default(),
            plugins: plugins::Plugins::new(Settings::data_dir().map(|d| d.join("plugins.json"))),
            plugin_set: plugin_set::PluginSet::default(),
            export_plugins: Vec::new(),
            plugins_dirty: false,
            plugins_autosaved: Instant::now(),
            graph: GraphState::default(),
            browser: Browser::new(),
            audition: None,
            sound_packs_ok: None,
            input: None,
            input_error: None,
            audio_started: Instant::now(),
            audio_fallback: false,
            writers: Vec::new(),
            measuring: false,
            midi: None,
            midi_error: None,
            midi_rec: std::collections::HashMap::new(),
            auto_rec: auto_record::AutoRecorder::default(),
            capture: auto_record::Capture::default(),
            export_dialog: export_dialog::ExportDialog::default(),
            settings_dialog: settings_dialog::SettingsDialog::default(),
            recovery: Vec::new(),
            error: None,
            broken: false,
            remote: None,
            injector: remote::Injector::default(),
            session: None,
            export_task: None,
            was_playing: false,
        };
        if let Some(dir) = app.settings.browser_dir.take() {
            if !app.settings.browser_places.contains(&dir) {
                app.settings.browser_places.push(dir);
            }
            app.save_settings();
        }
        if let Some(dir) = Settings::data_dir() {
            let autosave_for = |p: Option<&Path>| {
                let doc = Document::with_path(p.map(Path::to_path_buf));
                doc.autosave_path(Some(&dir))
            };
            app.recovery = session::find_recoveries(&dir, &autosave_for);
            app.session = session::SessionLock::acquire(&dir);
        }
        app.restart_audio();
        // New or updated plugins are found in the background at every start.
        app.plugins.scan(false);
        app.updater.check(false);
        app.start.open = open.is_none() && !app.settings.ui.hide_start;
        if let Some(path) = open {
            app.open_path(&path);
        }
        app
    }

    fn set_status(&mut self, msg: impl Into<String>) {
        self.status = Some((msg.into(), Instant::now()));
    }

    fn save_settings(&mut self) {
        if let Some(path) = &self.settings_path {
            if let Err(e) = self.settings.save_to(path) {
                tracing::error!("saving settings failed: {e}");
            }
        }
    }

    // ---- audio -------------------------------------------------------------------------

    fn restart_audio(&mut self) {
        self.audio_fallback = false;
        let device = self.settings.audio.output_device.clone();
        self.start_audio(device);
    }

    /// Opens `device` (`None`: the system default) with the saved audio settings.
    fn start_audio(&mut self, device: Option<String>) {
        // Close the input first: it may hold the headset that the new output needs.
        self.input = None;
        self.input_error = None;
        self.output = None;
        self.audio_started = Instant::now();
        let a = &self.settings.audio;
        let request = OutputRequest {
            device_id: device,
            sample_rate: a.sample_rate,
            buffer_size: a.buffer_size,
        };
        match audio::start_output(&request) {
            Ok((out, mut engine)) => {
                self.sync.reset();
                self.graph = GraphState::default();
                // The default input of a PC with Bluetooth headphones is often their
                // microphone; opening it puts them into phone mode and silences the music.
                let hands_free = a.input_enabled
                    && a.input_device.is_none()
                    && audio::default_input_name()
                        .is_some_and(|n| audio::is_hands_free(&n, Some(&out.info().device_name)));
                if hands_free {
                    self.input_error = Some(
                        "not opened: the default input is a Bluetooth headset microphone, \
                         which would switch the headphones to phone sound. Choose an input in \
                         Options > Audio settings to record."
                            .to_owned(),
                    );
                } else if a.input_enabled {
                    let rate = out.info().sample_rate;
                    match audio::start_input(a.input_device.as_deref(), rate, a.buffer_size) {
                        Ok((stream, source)) => {
                            engine.send_or_log(musiton_engine::EngineCommand::SetInput(Some(
                                Box::new(source),
                            )));
                            self.input = Some(stream);
                        }
                        Err(e) => {
                            tracing::warn!("audio input failed: {e}");
                            self.input_error = Some(e.to_string());
                        }
                    }
                }
                self.midi = None;
                self.midi_error = None;
                if a.midi_enabled {
                    match musiton_io::midi::start_midi_input(a.midi_input.as_deref()) {
                        Ok((stream, rx)) => {
                            engine.send_or_log(musiton_engine::EngineCommand::SetMidiInput(Some(
                                Box::new(rx),
                            )));
                            self.midi = Some(stream);
                        }
                        Err(e) => self.midi_error = Some(e),
                    }
                }
                self.output = Some((out, engine));
                self.audio_error = None;
            }
            Err(e) => {
                tracing::error!("audio output failed: {e}");
                self.audio_error = Some(e.to_string());
            }
        }
    }

    /// Curves and live spectra of the selected track's EQs.
    fn eq_views(
        &self,
    ) -> std::collections::HashMap<musiton_core::ids::DeviceId, musiton_ui::device_panel::EqView>
    {
        use musiton_devices::effects::eq;
        let mut out = std::collections::HashMap::new();
        let Some(t) = self
            .arrange
            .selected
            .and_then(|id| self.doc.project.track(id))
        else {
            return out;
        };
        let sr = self
            .output
            .as_ref()
            .map_or(48_000.0, |(_, e)| e.sample_rate());
        let freqs = eq::display_freqs(200);
        for d in t.devices.iter().filter(|d| d.type_id() == "eq") {
            let spectrum = self
                .graph
                .info
                .analyzers
                .get(&d.id)
                .map(|a| eq::spectrum(a, &freqs, sr))
                .unwrap_or_default();
            let curve = eq::curve(d.params(), &freqs, sr);
            out.insert(
                d.id,
                musiton_ui::device_panel::EqView {
                    freqs: freqs.clone(),
                    curve,
                    spectrum,
                },
            );
        }
        out
    }

    /// Moves effect `device` from track `from` to the end of track `to`'s chain.
    /// Reads `file` on a worker thread and plays it once (browser preview).
    fn preview(&mut self, file: &Path) {
        let Some((_, engine)) = &self.output else {
            return;
        };
        let rate = engine.sample_rate() as u32;
        let file = file.to_path_buf();
        let (tx, rx) = std::sync::mpsc::channel();
        self.audition = Some(rx);
        std::thread::spawn(move || {
            let audio = musiton_io::file::decode_file(&file)
                .and_then(|a| musiton_io::file::resample(a, rate));
            match audio {
                Ok(a) => {
                    let _ = tx.send(Box::new(audition_frames(&a, rate)));
                }
                Err(e) => tracing::warn!("preview of {} failed: {e}", file.display()),
            }
        });
    }

    /// A short two-note chime (export finished), played like a browser preview.
    fn play_chime(&mut self) {
        let Some((_, engine)) = &mut self.output else {
            return;
        };
        let rate = engine.sample_rate();
        engine.send_or_log(musiton_engine::EngineCommand::Audition(Some(Box::new(
            chime(rate),
        ))));
    }

    /// Stops the browser preview.
    fn stop_preview(&mut self) {
        self.audition = None;
        if let Some((_, e)) = &mut self.output {
            e.send_or_log(musiton_engine::EngineCommand::Audition(None));
        }
    }

    /// Hands a preview that finished reading to the engine.
    fn poll_preview(&mut self) {
        let Some(rx) = &self.audition else {
            return;
        };
        match rx.try_recv() {
            Ok(a) => {
                self.audition = None;
                if let Some((_, e)) = &mut self.output {
                    e.send_or_log(musiton_engine::EngineCommand::Audition(Some(a)));
                }
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.audition = None,
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }

    /// Puts an instrument or effect from the browser on `track`: an instrument replaces
    /// an instrument track's instrument, an effect joins the end of the chain. Otherwise
    /// (no track, or a track that cannot take it) a new track is made for it.
    fn drop_device(
        &mut self,
        track: Option<musiton_core::ids::TrackId>,
        drop: musiton_ui::DeviceDrop,
    ) {
        use musiton_project::{Edit, Track, TrackKind};
        let p = &mut self.doc.project;
        let mut slot = drop.slot;
        slot.id = musiton_core::ids::DeviceId(p.alloc_id());
        let target = track.and_then(|t| p.track(t)).filter(|t| {
            if drop.instrument {
                t.kind == TrackKind::Instrument
            } else {
                t.kind != TrackKind::Folder
            }
        });
        let edit = match target {
            Some(t) => {
                let mut devices = t.devices.clone();
                if drop.instrument {
                    match devices.first_mut() {
                        Some(first) => *first = slot,
                        None => devices.push(slot),
                    }
                } else {
                    devices.push(slot);
                }
                Edit::SetDevices {
                    track: t.id,
                    devices,
                }
            }
            None => {
                let id = musiton_core::ids::TrackId(p.alloc_id());
                let kind = if drop.instrument {
                    TrackKind::Instrument
                } else {
                    TrackKind::Audio
                };
                let index = track
                    .and_then(|t| p.track_index(t))
                    .map_or(p.tracks.len(), |i| i + 1);
                let colors = &musiton_ui::arrange::TRACK_COLORS;
                Edit::AddTrack {
                    index,
                    track: Some(Track {
                        id,
                        name: drop.name.clone(),
                        kind,
                        color: colors[p.tracks.len() % colors.len()],
                        devices: vec![slot],
                        ..Track::default()
                    }),
                }
            }
        };
        let new_track = match &edit {
            Edit::AddTrack { track: Some(t), .. } => Some(t.id),
            _ => None,
        };
        match self.doc.perform(edit, false) {
            Ok(()) => {
                if let Some(id) = new_track.or(track) {
                    self.arrange.selected = Some(id);
                }
                self.set_status(format!("Added {}", drop.name));
            }
            Err(e) => self.set_status(format!("Adding {} failed: {e}", drop.name)),
        }
    }

    /// Adds a copy of `track` (with its plugins' current settings) right after it.
    fn duplicate_track(&mut self, track: musiton_core::ids::TrackId) {
        let p = &mut self.doc.project;
        let (Some(index), Some((copy, devices))) = (p.track_index(track), p.duplicate_track(track))
        else {
            return;
        };
        for (from, to) in devices {
            self.plugin_set.copy_state(from, to);
        }
        let id = copy.id;
        let edit = musiton_project::Edit::AddTrack {
            index: index + 1,
            track: Some(copy),
        };
        match self.doc.perform(edit, false) {
            Ok(()) => {
                self.arrange.selected = Some(id);
                self.set_status("Track duplicated");
            }
            Err(e) => self.set_status(format!("Duplicating the track failed: {e}")),
        }
    }

    fn move_device(
        &mut self,
        from: musiton_core::ids::TrackId,
        device: musiton_core::ids::DeviceId,
        to: musiton_core::ids::TrackId,
    ) {
        let p = &mut self.doc.project;
        let (Some(src), Some(dst)) = (p.track(from), p.track(to)) else {
            return;
        };
        let mut src_devices = src.devices.clone();
        let Some(i) = src_devices.iter().position(|d| d.id == device) else {
            return;
        };
        // The instrument of an instrument track stays where it is.
        if i == 0 && src.kind == musiton_project::TrackKind::Instrument {
            return;
        }
        let slot = src_devices.remove(i);
        let mut dst_devices = dst.devices.clone();
        if dst.kind == musiton_project::TrackKind::Instrument && dst_devices.is_empty() {
            let id = musiton_core::ids::DeviceId(p.alloc_id());
            dst_devices.push(musiton_project::DeviceSlot::builtin(
                id,
                musiton_devices::POLYSYNTH,
            ));
        }
        dst_devices.push(slot);
        let edit = musiton_project::Edit::Batch(vec![
            musiton_project::Edit::SetDevices {
                track: from,
                devices: src_devices,
            },
            musiton_project::Edit::SetDevices {
                track: to,
                devices: dst_devices,
            },
        ]);
        match self.doc.perform(edit, false) {
            Ok(()) => self.set_status("Effect moved"),
            Err(e) => self.set_status(format!("Moving the effect failed: {e}")),
        }
    }

    /// Export window, start of an export, and its progress.
    fn export_ui(&mut self, ctx: &egui::Context) {
        let p = &self.doc.project;
        let selection: Vec<(musiton_core::Tick, musiton_core::Tick)> = p
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .filter(|c| self.arrange.selected_clips.contains(&c.id()))
            .map(|c| (c.start(), c.end()))
            .collect();
        let has_loop = p.loop_range.is_some();
        if self
            .export_dialog
            .show(ctx, !selection.is_empty(), has_loop)
        {
            let range = match self.export_dialog.range {
                export::ExportRange::Song => (musiton_core::Tick(0), export::song_end(p)),
                export::ExportRange::Loop => p
                    .loop_range
                    .unwrap_or((musiton_core::Tick(0), export::song_end(p))),
                export::ExportRange::Selection => (
                    selection.iter().map(|s| s.0).min().unwrap_or_default(),
                    selection.iter().map(|s| s.1).max().unwrap_or_default(),
                ),
            };
            let options = self.export_dialog.options();
            let name = self.doc.name();
            let path = if self.export_dialog.stems {
                rfd::FileDialog::new()
                    .set_title("Folder for the stems")
                    .pick_folder()
            } else {
                rfd::FileDialog::new()
                    .set_title("Export audio")
                    .add_filter(options.format.extension(), &[options.format.extension()])
                    .set_file_name(format!("{name}.{}", options.format.extension()))
                    .save_file()
            };
            if let Some(path) = path {
                let job = export::ExportJob {
                    range,
                    tail_secs: self.export_dialog.tail,
                    options,
                    stems: self.export_dialog.stems,
                    realtime: self.export_dialog.realtime,
                    path,
                };
                let assets = self.assets.clone();
                // The export gets its own plugin instances at the song's rate.
                let (keep, plugins) = self.plugin_set.for_export(
                    &self.doc.project,
                    f64::from(self.doc.project.sample_rate),
                    export::BLOCK,
                );
                let old = std::mem::replace(&mut self.export_plugins, keep);
                self.plugin_set.retire(old);
                self.export_task = Some(export::start(
                    job,
                    self.doc.project.clone(),
                    assets,
                    plugins,
                    name,
                ));
            }
        }
        let Some(task) = &self.export_task else {
            return;
        };
        ctx.request_repaint_after(Duration::from_millis(50));
        if let Some(result) = task.result() {
            self.export_task = None;
            let done = std::mem::take(&mut self.export_plugins);
            self.plugin_set.retire(done);
            match result {
                Ok(export::ExportDone { files, loudness }) => {
                    let first = files.first().cloned();
                    let name = first
                        .as_deref()
                        .and_then(Path::file_name)
                        .map_or(String::new(), |n| n.to_string_lossy().into_owned());
                    let more = if files.len() > 1 { " and more" } else { "" };
                    let level = loudness.map_or(String::new(), |l| {
                        let lufs = l
                            .integrated
                            .map_or("silent".to_owned(), |v| format!("{v:.1} LUFS"));
                        let warn = if l.true_peak > -1.0 {
                            " (peaks above −1 dBTP can distort on streaming sites)"
                        } else {
                            ""
                        };
                        format!("\nLoudness {lufs}, true peak {:.1} dBTP{warn}", l.true_peak)
                    });
                    self.notices.info(
                        format!("Exported {name}{more}{level}"),
                        first.map(|f| ("Show in folder", notices::NoticeAction::ShowInFolder(f))),
                    );
                    if self.settings.ui.export_sound {
                        self.play_chime();
                    }
                }
                Err(e) => self.notices.error(e),
            }
            return;
        }
        let progress = task.progress.load(std::sync::atomic::Ordering::Relaxed) as f32 / 1000.0;
        let mut cancel = false;
        egui::Modal::new(egui::Id::unique("export_progress")).show(ctx, |ui| {
            ui.heading("Exporting…");
            ui.add(
                egui::ProgressBar::new(progress)
                    .show_percentage()
                    .desired_width(300.0),
            );
            cancel = ui.button("Cancel").clicked();
        });
        if cancel {
            task.cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Device types for the device panel (built-ins with factory + user presets).
    /// With a genre set (and "Show all" off) only the genre's instruments are listed and
    /// only its factory presets shown; user presets always are.
    fn device_types(&self) -> Vec<musiton_ui::device_panel::DeviceType> {
        let genre = (!self.transport.show_all)
            .then_some(self.doc.project.genre.as_deref())
            .flatten()
            .and_then(musiton_devices::genres::genre);
        musiton_devices::INSTRUMENTS
            .iter()
            .map(|t| {
                let mut presets: Vec<(String, Vec<(u64, f32)>)> = t
                    .presets
                    .iter()
                    .filter(|(n, _)| genre.is_none_or(|g| g.has_preset(n)))
                    .map(|(n, v)| ((*n).to_owned(), v.to_vec()))
                    .collect();
                presets.extend(
                    self.user_presets
                        .get(t.type_id)
                        .cloned()
                        .unwrap_or_default(),
                );
                let sampler = t.type_id == musiton_devices::SAMPLER;
                musiton_ui::device_panel::DeviceType {
                    type_id: t.type_id,
                    name: t.name,
                    params: t.params,
                    uses_samples: t.uses_samples,
                    listed: genre.is_none_or(|g| g.has_instrument(t.type_id)),
                    sfz: t.type_id == musiton_devices::SFZ,
                    presets,
                    drum_param: sampler.then_some(musiton_devices::sampler::id::DRUM),
                    root_param: sampler.then_some(musiton_devices::sampler::id::ROOT),
                    sidechain_param: None,
                    quick: if t.type_id == musiton_devices::POLYSYNTH {
                        musiton_devices::polysynth::QUICK
                    } else {
                        &[]
                    },
                }
            })
            .collect()
    }

    /// Asks for an audio file and puts it into the track's sampler (pad `key` in drum mode).
    fn load_sample(&mut self, track: musiton_core::ids::TrackId, key: Option<u8>) {
        if self.doc.dir().is_none() {
            self.set_status("Save the project first: samples are copied into its folder.");
            if !self.save_as() {
                return;
            }
        }
        let Some(dir) = self.doc.dir().map(Path::to_path_buf) else {
            return;
        };
        let Some(src) = rfd::FileDialog::new()
            .set_title("Load sample")
            .add_filter("Audio", &musiton_io::file::AUDIO_EXTENSIONS)
            .pick_file()
        else {
            return;
        };
        self.load_sample_file(track, key, &src, &dir);
    }

    /// Copies `src` into the project folder `dir` and makes it the sample of the track's
    /// sampler (pad `key` in drum mode); another instrument is replaced by a sampler.
    fn load_sample_file(
        &mut self,
        track: musiton_core::ids::TrackId,
        key: Option<u8>,
        src: &Path,
        dir: &Path,
    ) {
        let imported = match musiton_io::file::import_audio(src, dir, self.doc.project.sample_rate)
        {
            Ok(i) => i,
            Err(e) => {
                self.set_status(format!("Loading the sample failed: {e}"));
                return;
            }
        };
        let p = &mut self.doc.project;
        let Some(t) = p.track(track) else {
            return;
        };
        let mut devices = t.devices.clone();
        if devices
            .first()
            .is_none_or(|d| d.type_id() != musiton_devices::SAMPLER)
        {
            let d = musiton_project::DeviceSlot::builtin(
                musiton_core::ids::DeviceId(p.alloc_id()),
                musiton_devices::SAMPLER,
            );
            match devices.first_mut() {
                Some(x) => *x = d,
                None => devices.push(d),
            }
        }
        let asset = musiton_core::ids::AssetId(p.alloc_id());
        if let Some(musiton_project::DeviceSlot {
            kind: musiton_project::DeviceKind::Builtin { samples, .. },
            ..
        }) = devices.first_mut()
        {
            let zone_key = key.unwrap_or(60);
            match key {
                Some(k) => samples.retain(|z| z.key != k),
                None => samples.clear(),
            }
            samples.push(musiton_project::SampleZone {
                key: zone_key,
                asset,
            });
        }
        let edits = vec![
            musiton_project::Edit::AddAsset(Some(musiton_project::Asset {
                id: asset,
                file: imported.rel_path.clone(),
            })),
            musiton_project::Edit::SetDevices { track, devices },
        ];
        self.assets.insert(asset, imported.audio);
        match self.doc.perform(musiton_project::Edit::Batch(edits), false) {
            Ok(()) => self.set_status(format!("Loaded {}", src.display())),
            Err(e) => self.set_status(format!("Loading the sample failed: {e}")),
        }
    }

    /// Asks for an SFZ file, loads it and makes it the track's instrument.
    fn load_sfz(&mut self, track: musiton_core::ids::TrackId) {
        let mut dialog = rfd::FileDialog::new()
            .set_title("Load SFZ instrument")
            .add_filter("SFZ instrument", &["sfz"]);
        if let Some(lib) = Settings::data_dir()
            .map(|d| d.join("Library"))
            .filter(|d| d.is_dir())
        {
            dialog = dialog.set_directory(lib);
        }
        let Some(path) = dialog.pick_file() else {
            return;
        };
        self.load_sfz_file(track, &path);
    }

    /// Makes the track's instrument the sample instrument playing the SFZ file `path`.
    fn load_sfz_file(&mut self, track: musiton_core::ids::TrackId, path: &Path) {
        let path_str = path.to_string_lossy().into_owned();
        // The track gets the instrument now; it plays once the samples are read.
        if self.assets.sfz(&path_str).is_none() {
            self.sfz_loader.start(path_str.clone());
        }
        let p = &mut self.doc.project;
        let Some(t) = p.track(track) else {
            return;
        };
        let mut devices = t.devices.clone();
        let keep = devices
            .first()
            .filter(|d| d.type_id() == musiton_devices::SFZ)
            .cloned();
        let mut d = keep.unwrap_or_else(|| {
            musiton_project::DeviceSlot::builtin(
                musiton_core::ids::DeviceId(p.alloc_id()),
                musiton_devices::SFZ,
            )
        });
        if let musiton_project::DeviceKind::Builtin { sfz, .. } = &mut d.kind {
            *sfz = Some(path_str);
        }
        match devices.first_mut() {
            Some(x) => *x = d,
            None => devices.push(d),
        }
        match self
            .doc
            .perform(musiton_project::Edit::SetDevices { track, devices }, false)
        {
            Ok(()) if self.sfz_loader.busy() => {
                self.set_status(format!("Loading {}…", path.display()));
            }
            Ok(()) => self.set_status(format!("Loaded {}", path.display())),
            Err(e) => self.set_status(format!("Loading the instrument failed: {e}")),
        }
    }

    /// Imports a .mid file: one instrument track with one clip per file track.
    fn import_midi(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Import MIDI file")
            .add_filter("MIDI file", &["mid", "midi"])
            .pick_file()
        else {
            return;
        };
        let (tracks, bpm) = match musiton_io::midi::read_smf(&path) {
            Ok(r) => r,
            Err(e) => {
                self.set_status(format!("MIDI import failed: {e}"));
                return;
            }
        };
        let p = &mut self.doc.project;
        let mut edits = Vec::new();
        // An empty song takes over the file's tempo.
        if let (Some(bpm), true) = (bpm, p.tracks.is_empty()) {
            edits.push(musiton_project::Edit::SetTempo(
                musiton_core::TempoMap::constant(bpm),
            ));
        }
        let bar = p.time_sig.ticks_per_bar();
        let stem = path
            .file_stem()
            .map_or("MIDI".to_owned(), |s| s.to_string_lossy().into_owned());
        let colors = musiton_ui::arrange::TRACK_COLORS;
        for (i, t) in tracks.iter().enumerate() {
            let end = t
                .notes
                .iter()
                .map(|n| n.start + n.length)
                .max()
                .unwrap_or(bar);
            let id = musiton_core::ids::TrackId(p.alloc_id());
            let clip = musiton_project::MidiClip {
                id: musiton_core::ids::ClipId(p.alloc_id()),
                start: musiton_core::Tick(0),
                length: musiton_core::Tick((end + bar - 1) / bar * bar),
                notes: t
                    .notes
                    .iter()
                    .map(|n| musiton_project::Note {
                        pitch: n.key,
                        velocity: n.velocity,
                        start: musiton_core::Tick(n.start),
                        length: musiton_core::Tick(n.length),
                        channel: n.channel,
                    })
                    .collect(),
                cc: t
                    .cc
                    .iter()
                    .map(|c| musiton_project::CcEvent {
                        tick: musiton_core::Tick(c.tick),
                        controller: c.controller,
                        value: c.value,
                        channel: c.channel,
                    })
                    .collect(),
            };
            edits.push(musiton_project::Edit::AddTrack {
                index: p.tracks.len() + i,
                track: Some(musiton_project::Track {
                    id,
                    name: if t.name.is_empty() {
                        format!("{stem} {}", i + 1)
                    } else {
                        t.name.clone()
                    },
                    kind: musiton_project::TrackKind::Instrument,
                    color: colors[(p.tracks.len() + i) % colors.len()],
                    clips: vec![musiton_project::Clip::Midi(clip)],
                    ..musiton_project::Track::default()
                }),
            });
        }
        if tracks.is_empty() {
            self.set_status("The MIDI file contains no notes.");
            return;
        }
        match self.doc.perform(musiton_project::Edit::Batch(edits), false) {
            Ok(()) => self.set_status(format!(
                "Imported {} track(s) from {}",
                tracks.len(),
                path.display()
            )),
            Err(e) => self.set_status(format!("MIDI import failed: {e}")),
        }
    }

    /// Exports every instrument track's MIDI clips to a .mid file.
    fn export_midi(&mut self) {
        let p = &self.doc.project;
        let tracks: Vec<musiton_io::midi::SmfTrack> = p
            .tracks
            .iter()
            .filter(|t| t.kind == musiton_project::TrackKind::Instrument)
            .map(|t| {
                let midi_clips = || {
                    t.clips.iter().filter_map(|c| match c {
                        musiton_project::Clip::Midi(m) => Some(m),
                        musiton_project::Clip::Audio(_) => None,
                    })
                };
                musiton_io::midi::SmfTrack {
                    name: t.name.clone(),
                    cc: midi_clips()
                        .flat_map(|m| {
                            m.cc.iter()
                                .filter(|c| (0..m.length.0).contains(&c.tick.0))
                                .map(|c| musiton_io::midi::SmfCc {
                                    tick: m.start.0 + c.tick.0,
                                    controller: c.controller,
                                    value: c.value,
                                    channel: c.channel,
                                })
                        })
                        .collect(),
                    notes: midi_clips()
                        .flat_map(|m| {
                            m.notes.iter().filter(|n| n.start.0 < m.length.0).map(|n| {
                                musiton_io::midi::SmfNote {
                                    start: m.start.0 + n.start.0,
                                    length: n.length.0.min(m.length.0 - n.start.0),
                                    key: n.pitch,
                                    velocity: n.velocity,
                                    channel: n.channel,
                                }
                            })
                        })
                        .collect(),
                }
            })
            .filter(|t| !t.notes.is_empty())
            .collect();
        if tracks.is_empty() {
            self.set_status("There are no MIDI notes to export.");
            return;
        }
        let Some(path) = rfd::FileDialog::new()
            .set_title("Export MIDI file")
            .add_filter("MIDI file", &["mid"])
            .set_file_name(format!("{}.mid", self.doc.name()))
            .save_file()
        else {
            return;
        };
        match musiton_io::midi::write_smf(&path, p.tempo.bpm_at(0.0), &tracks) {
            Ok(()) => self.set_status(format!("Exported {}", path.display())),
            Err(e) => self.set_status(format!("MIDI export failed: {e}")),
        }
    }

    /// The track that plays live MIDI: the first armed instrument track, else the
    /// selected track if it is an instrument track.
    fn live_midi_track(&self) -> Option<musiton_core::ids::TrackId> {
        let p = &self.doc.project;
        let is_inst = |t: &musiton_project::Track| t.kind == musiton_project::TrackKind::Instrument;
        p.tracks
            .iter()
            .find(|t| is_inst(t) && t.record.armed)
            .or_else(|| {
                self.arrange
                    .selected
                    .and_then(|id| p.track(id))
                    .filter(|t| is_inst(t))
            })
            .map(|t| t.id)
    }

    /// Collects recorded live MIDI; when recording ends, turns it into MIDI clips.
    fn finish_midi_recordings(&mut self) {
        for (track, rx) in &mut self.graph.midi_taps {
            while let Ok(ev) = rx.pop() {
                self.midi_rec.entry(*track).or_default().push(ev);
            }
        }
        let Some((out, engine)) = &self.output else {
            return;
        };
        let shared = engine.shared();
        if (shared.recording() && shared.playing()) || self.midi_rec.is_empty() {
            return;
        }
        let latency = i64::from(out.info().buffer_size.unwrap_or(256));
        let sr = f64::from(engine.sample_rate());
        let stop = shared.playhead();
        let overdub = self.transport.overdub;
        for (track, events) in std::mem::take(&mut self.midi_rec) {
            let p = &mut self.doc.project;
            let Some(edit) = midi_record::to_edit(p, track, &events, latency, stop, sr, overdub)
            else {
                continue;
            };
            if let Err(e) = self.doc.perform(edit, false) {
                self.set_status(format!("Adding the MIDI recording failed: {e}"));
            }
        }
    }

    /// Picks up the result of a running latency measurement.
    fn update_measurement(&mut self) {
        if !self.measuring {
            return;
        }
        let Some((_, e)) = &self.output else {
            self.measuring = false;
            return;
        };
        match e.shared().probe_result() {
            musiton_engine::PROBE_NONE => {}
            musiton_engine::PROBE_TIMEOUT => {
                self.measuring = false;
                self.audio_dialog.measure_status =
                    "No click heard on input 1 — check the cable/microphone and input level."
                        .into();
            }
            frames => {
                self.measuring = false;
                let frames = frames as u32;
                self.settings.audio.measured_latency = Some(frames);
                self.audio_dialog.set_measured(Some(frames));
                self.save_settings();
                self.audio_dialog.measure_status = format!("Round trip: {frames} samples");
            }
        }
    }

    /// Frames recorded audio is moved earlier to line up with what was heard.
    fn record_latency(&self) -> i64 {
        let Some((out, _)) = &self.output else {
            return 0;
        };
        let info = out.info();
        let estimate = info.buffer_size.unwrap_or(256) * 2;
        self.settings
            .audio
            .record_latency(estimate, info.sample_rate)
    }

    /// Turns finished recording takes into clips. A new take mutes the clips it covers.
    fn finish_recordings(&mut self) {
        let mut takes = Vec::new();
        for w in &self.writers {
            takes.extend(w.poll());
        }
        self.writers.retain(|w| !w.finished());
        let latency = self.record_latency();
        for take in takes {
            let take = match take {
                Ok(t) => t,
                Err(e) => {
                    self.set_status(format!("Recording failed: {e}"));
                    continue;
                }
            };
            let track = musiton_core::ids::TrackId(take.key);
            let p = &mut self.doc.project;
            if p.track(track).is_none() {
                continue;
            }
            let sr = f64::from(take.audio.sample_rate.max(1));
            let Some((start, end, skip)) =
                assets::place_take(&p.tempo, take.start, take.audio.frames(), latency, sr)
            else {
                continue;
            };
            let asset = musiton_core::ids::AssetId(p.alloc_id());
            let clip_id = musiton_core::ids::ClipId(p.alloc_id());
            let mut edits = vec![musiton_project::Edit::AddAsset(Some(
                musiton_project::Asset {
                    id: asset,
                    file: format!("audio/{}", take.file_name),
                },
            ))];
            // Mute what the new take covers (older takes stay available).
            if let Some(t) = p.track(track) {
                for c in &t.clips {
                    if let musiton_project::Clip::Audio(a) = c {
                        let overlaps = a.start.0 < end.0 && a.start.0 + a.length.0 > start.0;
                        if overlaps && !a.muted {
                            let mut m = a.clone();
                            m.muted = true;
                            edits.push(musiton_project::Edit::ReplaceClip {
                                track,
                                clip: musiton_project::Clip::Audio(m),
                            });
                        }
                    }
                }
            }
            edits.push(musiton_project::Edit::AddClip {
                track,
                clip: Some(musiton_project::Clip::Audio(musiton_project::AudioClip {
                    id: clip_id,
                    asset,
                    start,
                    length: musiton_core::Tick(end.0 - start.0),
                    source_offset: musiton_core::SamplePos(skip),
                    ..musiton_project::AudioClip::default()
                })),
            });
            self.assets.insert(asset, take.audio);
            match self.doc.perform(musiton_project::Edit::Batch(edits), false) {
                Ok(()) => self.set_status(format!("Recorded {}", take.file_name)),
                Err(e) => self.set_status(format!("Adding the recording failed: {e}")),
            }
        }
    }

    /// Notices an output that stopped (or never started) playing and switches to the
    /// system default output once, so there is sound again without a restart.
    fn check_audio(&mut self) {
        let Some((out, _)) = &self.output else {
            return;
        };
        let silent = out.callbacks() == 0 && self.audio_started.elapsed() > AUDIO_START_TIME;
        if !(out.has_failed() || silent) {
            return;
        }
        let name = out.info().device_name.clone();
        if self.settings.audio.output_device.is_some() && !self.audio_fallback {
            tracing::warn!("{name} does not play; switching to the system default output");
            self.audio_fallback = true;
            self.start_audio(None);
            self.audio_error = None;
            self.set_status(format!(
                "{name} did not play, so Musiton switched to the system default output. \
                 Check Options > Audio settings."
            ));
        } else if silent && self.audio_error.is_none() {
            self.audio_error = Some(format!(
                "{name} does not play (in use by another program, or Bluetooth headphones \
                 in phone mode?)"
            ));
        }
    }

    fn apply_audio_settings(&mut self, audio: AudioSettings) {
        self.settings.audio = audio;
        self.save_settings();
        self.restart_audio();
    }

    fn stop_and_rewind(&mut self) {
        if let Some((_, e)) = &mut self.output {
            e.send_or_log(musiton_engine::EngineCommand::Stop);
            e.send_or_log(musiton_engine::EngineCommand::Locate(
                musiton_core::SamplePos(0),
            ));
        }
    }

    // ---- files -------------------------------------------------------------------------

    /// Runs `action` now, or asks about unsaved changes first.
    fn request(&mut self, action: Pending) {
        if self.doc.is_dirty() {
            self.pending = Some(action);
        } else {
            self.run(action);
        }
    }

    fn run(&mut self, action: Pending) {
        match action {
            Pending::New => {
                self.stop_and_rewind();
                self.doc = Document::default();
                self.load_assets();
            }
            Pending::Template(i) => {
                if let Some(t) = templates::TEMPLATES.get(i) {
                    self.stop_and_rewind();
                    self.doc = Document::untitled((t.build)());
                    self.load_assets();
                    self.set_status(format!("New song from the {} template", t.name));
                }
            }
            Pending::Open(Some(path)) => self.open_path(&path),
            Pending::Open(None) => {
                let mut dialog = rfd::FileDialog::new()
                    .set_title("Open project")
                    .add_filter("Musiton project", &[EXTENSION]);
                if let Some(dir) = self.default_dir() {
                    dialog = dialog.set_directory(dir);
                }
                if let Some(path) = dialog.pick_file() {
                    self.open_path(&path);
                }
            }
            Pending::Quit => {
                self.allow_close = true;
            }
            Pending::Update => {
                if let Some(ready) = self.updater.ready.take() {
                    match update::launch(&ready) {
                        Ok(()) => self.allow_close = true,
                        Err(e) => self.set_status(format!("Update failed: {e}")),
                    }
                }
            }
        }
    }

    fn default_dir(&self) -> Option<PathBuf> {
        let recent = self.settings.recent_projects.first()?;
        recent.parent()?.parent().map(Path::to_path_buf)
    }

    /// Shows the sound pack of the song's genre in the browser (making the packs first).
    fn show_sounds(&mut self) {
        let Some(data) = Settings::data_dir() else {
            self.error = Some("No data folder for the sound packs.".into());
            return;
        };
        match sound_packs::install(&data) {
            Ok(_) => {
                self.sound_packs_ok = Some(true);
                self.browser.show_sounds();
            }
            Err(e) => self.error = Some(format!("Could not make the sound packs: {e}")),
        }
    }

    /// Copies the demo song to the Documents folder (first time) and opens it.
    fn open_demo(&mut self) {
        let parent = directories::UserDirs::new()
            .and_then(|d| d.document_dir().map(Path::to_path_buf))
            .or_else(Settings::data_dir);
        let Some(parent) = parent else {
            self.error = Some("No folder found to put the demo song in.".into());
            return;
        };
        match demo::install(&parent) {
            Ok(path) => self.request(Pending::Open(Some(path))),
            Err(e) => self.error = Some(format!("Could not create the demo song: {e}")),
        }
    }

    fn open_path(&mut self, path: &Path) {
        match Document::open(path) {
            Ok(doc) => {
                self.stop_and_rewind();
                self.doc = doc;
                self.settings.add_recent(path);
                self.save_settings();
                self.set_status(format!("Opened {}", path.display()));
                self.load_assets();
            }
            Err(e) => {
                tracing::error!("opening {} failed: {e}", path.display());
                self.error = Some(format!("Could not open {}:\n{e}", path.display()));
            }
        }
    }

    /// Saves; asks for a location if the song was never saved. Returns `true` on success.
    fn save(&mut self) -> bool {
        match self.doc.path.clone() {
            Some(path) => self.save_to(&path),
            None => self.save_as(),
        }
    }

    fn save_as(&mut self) -> bool {
        let mut dialog = rfd::FileDialog::new()
            .set_title("Save project as")
            .add_filter("Musiton project", &[EXTENSION])
            .set_file_name(format!("{}.{EXTENSION}", self.doc.name()));
        if let Some(dir) = self.default_dir() {
            dialog = dialog.set_directory(dir);
        }
        match dialog.save_file() {
            Some(chosen) => self.save_to(&musiton_project::project_dir_for(&chosen)),
            None => false,
        }
    }

    fn save_to(&mut self, path: &Path) -> bool {
        match self.doc.save_to(path) {
            Ok(()) => {
                if let Some(dir) = plugin_set::states_dir(path) {
                    if let Err(e) = self.plugin_set.save_states(&self.doc.project, &dir) {
                        self.error = Some(format!("A plugin's settings could not be saved: {e}"));
                    }
                }
                self.settings.add_recent(path);
                self.save_settings();
                self.set_status(format!("Saved {}", path.display()));
                true
            }
            Err(e) => {
                tracing::error!("saving {} failed: {e}", path.display());
                self.set_status(format!("Could not save: {e}"));
                false
            }
        }
    }

    fn undo(&mut self) {
        match self.doc.undo() {
            Ok(Some(label)) => self.set_status(format!("Undo: {label}")),
            Ok(None) => {}
            Err(e) => self.set_status(format!("Undo failed: {e}")),
        }
    }

    /// The undo history: every step, the current one highlighted; a click goes there.
    fn history_window(&mut self, ctx: &egui::Context) {
        if !self.show_history {
            return;
        }
        let (done, undone) = self.doc.history();
        let mut jump = None;
        let mut open = true;
        egui::Window::new("Undo history")
            .open(&mut open)
            .default_size([260.0, 360.0])
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        let current = done.len();
                        let mut row =
                            |ui: &mut egui::Ui, steps: usize, label: &str, future: bool| {
                                let text = if future {
                                    egui::RichText::new(label).weak()
                                } else {
                                    egui::RichText::new(label)
                                };
                                if ui.selectable_label(steps == current, text).clicked() {
                                    jump = Some(steps);
                                }
                            };
                        row(ui, 0, "Start", false);
                        for (i, label) in done.iter().enumerate() {
                            row(ui, i + 1, label, false);
                        }
                        for (i, label) in undone.iter().enumerate() {
                            row(ui, current + i + 1, label, true);
                        }
                    });
            });
        self.show_history = open;
        if let Some(steps) = jump {
            if let Err(e) = self.doc.jump_to(steps) {
                self.notices.error(format!("Going back failed: {e}"));
            }
        }
    }

    fn redo(&mut self) {
        match self.doc.redo() {
            Ok(Some(label)) => self.set_status(format!("Redo: {label}")),
            Ok(None) => {}
            Err(e) => self.set_status(format!("Redo failed: {e}")),
        }
    }

    // ---- UI ----------------------------------------------------------------------------

    fn shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, KeyboardShortcut, Modifiers};
        let cmd = Modifiers::COMMAND;
        let cmd_shift = Modifiers::COMMAND | Modifiers::SHIFT;
        let pressed = |m, k| ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, k)));
        // Shift variants first: plain Ctrl+S would also match Ctrl+Shift+S.
        if pressed(cmd_shift, Key::S) {
            self.save_as();
        } else if pressed(cmd, Key::S) {
            self.save();
        }
        if pressed(cmd_shift, Key::Z) || pressed(cmd, Key::Y) {
            self.redo();
        } else if pressed(cmd, Key::Z) {
            self.undo();
        }
        if pressed(cmd, Key::N) {
            self.request(Pending::New);
        }
        if pressed(cmd, Key::O) {
            self.request(Pending::Open(None));
        }
    }

    /// Writes the control moves of the last playback into automation lanes.
    fn capture_automation(&mut self) {
        let Some((edit, count)) = self.capture.take_edit(&self.doc.project) else {
            self.set_status("Nothing to capture: move a knob or fader while playing first");
            return;
        };
        match self.doc.perform(edit, false) {
            Ok(()) => {
                self.sync_automation();
                self.set_status(format!("Captured automation for {count} control(s)"));
            }
            Err(e) => self.set_status(format!("Capturing automation failed: {e}")),
        }
    }

    /// Runs an entry picked in the command search.
    fn run_command(&mut self, ctx: &egui::Context, action: command_search::Action) {
        use command_search::{Action, AppCommand as C};
        let command = match action {
            Action::Key(key, modifiers) => {
                self.injector.press(key, modifiers);
                return;
            }
            Action::App(c) => c,
        };
        match command {
            C::New => self.request(Pending::New),
            C::Open => self.request(Pending::Open(None)),
            C::Save => {
                self.save();
            }
            C::SaveAs => {
                self.save_as();
            }
            C::ExportAudio => self.export_dialog.open = true,
            C::ImportMidi => self.import_midi(),
            C::ExportMidi => self.export_midi(),
            C::ImportVideo => self.import_video(),
            C::ShowVideo => self.video.open = true,
            C::Undo => self.undo(),
            C::CaptureAutomation => self.capture_automation(),
            C::Redo => self.redo(),
            C::Settings => self.settings_dialog.open = true,
            C::AudioSettings => self.audio_dialog.open(&self.settings.audio),
            C::Plugins => self.plugins.open = true,
            C::Theme(theme) => {
                self.settings.ui.theme = theme;
                self.save_settings();
            }
            C::Demo => self.open_demo(),
            C::Template(i) => self.request(Pending::Template(i)),
            C::Shortcuts => self.show_shortcuts = true,
            C::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        }
    }

    fn menu_bar(&mut self, ui: &mut egui::Ui) {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if ui.button("New            Ctrl+N").clicked() {
                    self.request(Pending::New);
                }
                ui.menu_button("New from template", |ui| {
                    for (i, t) in templates::TEMPLATES.iter().enumerate() {
                        if ui.button(t.name).on_hover_text(t.description).clicked() {
                            self.request(Pending::Template(i));
                            ui.close();
                        }
                    }
                });
                if ui.button("Open…          Ctrl+O").clicked() {
                    self.request(Pending::Open(None));
                }
                ui.menu_button("Open recent", |ui| {
                    if self.settings.recent_projects.is_empty() {
                        ui.weak("(none)");
                    }
                    for path in self.settings.recent_projects.clone() {
                        let name = path.file_stem().map_or_else(
                            || path.display().to_string(),
                            |s| s.to_string_lossy().into_owned(),
                        );
                        let r = ui
                            .add_enabled(path.exists(), egui::Button::new(name))
                            .on_hover_text(path.display().to_string())
                            .on_disabled_hover_text(format!("Not found: {}", path.display()));
                        if r.clicked() {
                            self.request(Pending::Open(Some(path)));
                        }
                    }
                    if !self.settings.recent_projects.is_empty() {
                        ui.separator();
                        if ui.button("Clear list").clicked() {
                            self.settings.recent_projects.clear();
                            self.save_settings();
                            ui.close();
                        }
                    }
                });
                let dir = self.doc.dir().map(Path::to_path_buf);
                if ui
                    .add_enabled(dir.is_some(), egui::Button::new("Open song folder"))
                    .on_disabled_hover_text("Save the song first")
                    .clicked()
                {
                    if let Some(dir) = dir {
                        if let Err(e) = notices::show_in_folder(&dir) {
                            self.notices
                                .error(format!("Could not open the folder: {e}"));
                        }
                    }
                    ui.close();
                }
                if ui.button("Start window…").clicked() {
                    self.start.open = true;
                    ui.close();
                }
                ui.separator();
                if ui.button("Save           Ctrl+S").clicked() {
                    self.save();
                }
                if ui.button("Save as…       Ctrl+Shift+S").clicked() {
                    self.save_as();
                }
                ui.separator();
                if ui.button("Export audio…").clicked() {
                    self.export_dialog.open = true;
                    ui.close();
                }
                ui.separator();
                if ui.button("Import video…").clicked() {
                    self.import_video();
                    ui.close();
                }
                if ui.button("Show video window").clicked() {
                    self.video.open = true;
                    ui.close();
                }
                if ui.button("Import MIDI file…").clicked() {
                    self.import_midi();
                    ui.close();
                }
                if ui.button("Export MIDI file…").clicked() {
                    self.export_midi();
                    ui.close();
                }
                ui.separator();
                if ui.button("Quit").clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            ui.menu_button("Edit", |ui| {
                let undo = self.doc.undo_label();
                if ui
                    .add_enabled(
                        undo.is_some(),
                        egui::Button::new(format!("Undo {}", undo.unwrap_or(""))),
                    )
                    .on_hover_text("Ctrl+Z")
                    .clicked()
                {
                    self.undo();
                }
                let redo = self.doc.redo_label();
                if ui
                    .add_enabled(
                        redo.is_some(),
                        egui::Button::new(format!("Redo {}", redo.unwrap_or(""))),
                    )
                    .on_hover_text("Ctrl+Y / Ctrl+Shift+Z")
                    .clicked()
                {
                    self.redo();
                }
                if ui
                    .button("Undo history…")
                    .on_hover_text("Every step of this session; click one to go back to it")
                    .clicked()
                {
                    self.show_history = true;
                    ui.close();
                }
                ui.separator();
                if ui
                    .add_enabled(
                        !self.capture.is_empty(),
                        egui::Button::new("Capture automation"),
                    )
                    .on_hover_text(
                        "Turns the knob and fader moves of the last playback into automation",
                    )
                    .clicked()
                {
                    self.capture_automation();
                    ui.close();
                }
            });
            ui.menu_button("Options", |ui| {
                if ui.button("Settings…").clicked() {
                    self.settings_dialog.open = true;
                    ui.close();
                }
                if ui.button("Plugins…").clicked() {
                    self.plugins.open = true;
                    ui.close();
                }
                if ui.button("Audio settings…").clicked() {
                    self.audio_dialog.open(&self.settings.audio);
                    ui.close();
                }
                if ui.button("Sound library…").clicked() {
                    self.library.open = true;
                    ui.close();
                }
            });
            ui.menu_button("Help", |ui| {
                if ui.button("Command search…   Ctrl+K").clicked() {
                    self.command_search.open();
                    ui.close();
                }
                if ui.button("Open demo song").clicked() {
                    self.open_demo();
                }
                if ui.button("Keyboard shortcuts").clicked() {
                    self.show_shortcuts = true;
                }
                if ui.button("Check for updates…").clicked() {
                    self.updater.check(true);
                    ui.close();
                }
            });
        });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        let mut restart = false;
        ui.horizontal(|ui| {
            if let Some(err) = &self.audio_error {
                ui.colored_label(ui.visuals().error_fg_color, format!("Audio: {err}"));
            } else if let Some((out, engine)) = &self.output {
                if out.has_failed() {
                    ui.colored_label(
                        ui.visuals().error_fg_color,
                        "Audio stopped working — check Options > Audio settings",
                    );
                    restart = ui.small_button("Restart audio").clicked();
                } else {
                    let info = out.info();
                    ui.label(&info.device_name);
                    ui.separator();
                    ui.label(format!("{} Hz", info.sample_rate));
                    ui.separator();
                    match info.buffer_size {
                        Some(b) => ui.label(format!("{b} samples")),
                        None => ui.label("default buffer"),
                    };
                    ui.separator();
                    let shared = engine.shared();
                    let load = shared.cpu_load();
                    ui.add(
                        egui::ProgressBar::new(load.clamp(0.0, 1.0))
                            .desired_width(80.0)
                            .text(format!("CPU {:.0} %", load * 100.0)),
                    );
                    ui.separator();
                    ui.label(format!("Dropouts: {}", shared.xruns()));
                    if ui.small_button("reset").clicked() {
                        shared.reset_xruns();
                    }
                }
            } else {
                ui.label("Audio: off");
            }
            if let Some(err) = &self.input_error {
                ui.separator();
                ui.colored_label(ui.visuals().warn_fg_color, format!("Input: {err}"));
            } else if let Some(input) = &self.input {
                ui.separator();
                ui.label(format!("In: {} ({} ch)", input.device_name, input.channels));
            }
            if let Some(err) = &self.midi_error {
                ui.separator();
                ui.weak(format!("MIDI: {err}"));
            } else if let Some(m) = &self.midi {
                ui.separator();
                let cc = self.output.as_ref().and_then(|(_, e)| e.shared().last_cc());
                match cc {
                    Some((ch, cc, v)) => {
                        ui.label(format!("MIDI: {} · CC{cc} ch{} = {v}", m.name, ch + 1))
                    }
                    None => ui.label(format!("MIDI: {}", m.name)),
                };
            }
            let lost = self
                .graph
                .record_dropped
                .load(std::sync::atomic::Ordering::Relaxed);
            if lost > 0 {
                ui.separator();
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    format!("Recording: {lost} chunk(s) lost (disk too slow)"),
                );
            }
            if let Some((msg, at)) = &self.status {
                if at.elapsed() < STATUS_TIME {
                    ui.separator();
                    ui.label(msg);
                }
            }
        });
        if restart {
            self.restart_audio();
        }
    }

    fn unsaved_dialog(&mut self, ctx: &egui::Context) {
        let Some(action) = self.pending.clone() else {
            return;
        };
        let mut choice = None;
        egui::Modal::new(egui::Id::unique("unsaved_changes")).show(ctx, |ui| {
            ui.heading("Unsaved changes");
            ui.label(format!("Save changes to \"{}\"?", self.doc.name()));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() {
                    choice = Some(0);
                }
                if ui.button("Don't save").clicked() {
                    choice = Some(1);
                }
                if ui.button("Cancel").clicked() {
                    choice = Some(2);
                }
            });
        });
        match choice {
            Some(0) => {
                self.pending = None;
                if self.save() {
                    self.run(action);
                }
            }
            Some(1) => {
                self.pending = None;
                self.run(action);
            }
            Some(_) => self.pending = None,
            None => {}
        }
        if self.allow_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// Loads the audio files of the current project and resets clip selection.
    fn load_assets(&mut self) {
        // A new song: its plugins load from the states saved next to it.
        self.plugin_set
            .reset(self.doc.path.as_deref().and_then(plugin_set::states_dir));
        self.arrange.selected_clips.clear();
        self.arrange.selected = None;
        self.relink.missing = self.assets.load_project(&self.doc.project, self.doc.dir());
        for path in self.assets.missing_sfz(&self.doc.project) {
            self.sfz_loader.start(path);
        }
    }

    /// Adds SFZ instruments that finished loading (their tracks start to play).
    fn finish_sfz_loads(&mut self) {
        for (path, result) in self.sfz_loader.finished() {
            let name = Path::new(&path)
                .file_stem()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone());
            match result {
                Ok(loaded) => {
                    self.set_status(format!("Loaded {name} ({} samples)", loaded.regions.len()));
                    self.assets.insert_sfz(path, loaded);
                }
                Err(e) => {
                    tracing::error!("cannot load {path}: {e}");
                    self.set_status(format!("Loading {name} failed: {e}"));
                }
            }
        }
    }

    /// The "missing audio files" dialog.
    fn relink_ui(&mut self, ctx: &egui::Context) {
        for action in self.relink.show(ctx) {
            let relink::RelinkAction::Use(id, src) = action else {
                continue;
            };
            let Some(dir) = self.doc.dir().map(Path::to_path_buf) else {
                continue;
            };
            match musiton_io::file::import_audio(&src, &dir, self.doc.project.sample_rate) {
                Ok(imported) => {
                    let edit = musiton_project::Edit::RelinkAsset {
                        id,
                        file: imported.rel_path,
                    };
                    match self.doc.perform(edit, false) {
                        Ok(()) => {
                            self.assets.insert(id, imported.audio);
                            self.relink.missing.retain(|(m, _)| *m != id);
                        }
                        Err(e) => self.error = Some(format!("Relinking failed: {e}")),
                    }
                }
                Err(e) => {
                    self.error = Some(format!("Could not use {}:\n{e}", src.display()));
                }
            }
        }
    }

    /// Converts audio files to the device rate in the background when it differs from
    /// the project rate (otherwise clips would play with simple interpolation).
    fn update_conversion(&mut self) {
        use std::sync::mpsc::TryRecvError;
        if let Some(rx) = &self.converting {
            match rx.try_recv() {
                Ok(done) => {
                    let rate = self
                        .output
                        .as_ref()
                        .map_or(0, |(_, e)| e.sample_rate() as u32);
                    for (id, audio) in done {
                        match audio {
                            Some(a) => self.assets.insert_playback(id, a),
                            None => {
                                self.conversion_failed.insert((id, rate));
                            }
                        }
                    }
                    self.converting = None;
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => self.converting = None,
            }
        }
        let Some((_, engine)) = &self.output else {
            return;
        };
        let rate = engine.sample_rate() as u32;
        let todo: Vec<_> = self
            .assets
            .needs_conversion(rate)
            .into_iter()
            .filter(|(id, _)| !self.conversion_failed.contains(&(*id, rate)))
            .collect();
        if todo.is_empty() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("rate-convert".into())
            .spawn(move || {
                let done = todo
                    .into_iter()
                    .map(|(id, a)| {
                        let converted = musiton_io::file::resample((*a).clone(), rate);
                        if let Err(e) = &converted {
                            tracing::error!("converting audio to {rate} Hz failed: {e}");
                        }
                        (id, converted.ok())
                    })
                    .collect();
                let _ = tx.send(done);
            });
        if spawned.is_ok() {
            self.converting = Some(rx);
            self.set_status(format!("Converting audio to the device rate ({rate} Hz)…"));
        }
    }

    /// Lets the user pick a video, sets it as the project's video and imports its sound.
    fn import_video(&mut self) {
        let Some(file) = rfd::FileDialog::new()
            .add_filter("Video", video_view::EXTENSIONS)
            .pick_file()
        else {
            return;
        };
        match self.video.load(&file, self.doc.project.sample_rate) {
            Ok(v) => match self
                .doc
                .perform(musiton_project::Edit::SetVideo(Some(v)), false)
            {
                Ok(()) => {
                    self.video.open = true;
                    self.set_status("Video imported");
                }
                Err(e) => self.set_status(format!("Importing the video failed: {e}")),
            },
            Err(e) => self.set_status(format!("Cannot import {}: {e}", file.display())),
        }
    }

    /// Keeps the video window in step with the playhead and applies what it asks for.
    fn update_video(&mut self, ctx: &egui::Context) {
        let (tick, playing) = self.playhead();
        let secs = tick.map(|t| self.doc.project.tempo.tick_to_seconds(t));
        for event in self.video.update(ctx, &self.doc.project, secs, playing) {
            match event {
                video_view::VideoEvent::Edit { edit, merge } => {
                    if let Err(e) = self.doc.perform(edit, merge) {
                        self.set_status(format!("Video change failed: {e}"));
                    }
                }
                video_view::VideoEvent::ImportAudio(path) => {
                    self.import(vec![path], None, musiton_core::Tick(0));
                }
                video_view::VideoEvent::Status(msg) => self.set_status(msg),
            }
        }
    }

    /// Collects finished warp renderings and starts rendering the missing ones (one batch
    /// at a time, so dragging the tempo does not pile up work).
    fn update_warps(&mut self) {
        use std::sync::mpsc::TryRecvError;
        if let Some(rx) = &self.warping {
            match rx.try_recv() {
                Ok(done) => {
                    for (k, audio) in done {
                        self.assets.insert_warped(k, audio);
                    }
                    self.warping = None;
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => self.warping = None,
            }
        }
        let Some((_, engine)) = &self.output else {
            return;
        };
        let rate = engine.sample_rate() as u32;
        let (keys, jobs) = warp::todo(&self.doc.project, &self.assets, rate);
        self.assets.keep_warped(&keys);
        if jobs.is_empty() {
            return;
        }
        let tempo = self.doc.project.tempo.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("warp".into())
            .spawn(move || {
                let done = jobs
                    .into_iter()
                    .map(|(k, clip, audio)| (k, warp::render(&clip, &audio, &tempo, rate)))
                    .collect();
                let _ = tx.send(done);
            });
        if spawned.is_ok() {
            self.warping = Some(rx);
        }
    }

    /// Starts importing `files`; the first goes to `track`, others onto new tracks.
    fn import(
        &mut self,
        files: Vec<PathBuf>,
        track: Option<musiton_core::ids::TrackId>,
        at: musiton_core::Tick,
    ) {
        if self.doc.dir().is_none() {
            self.set_status("Save the project first: imported audio is copied into its folder.");
            if !self.save_as() {
                return;
            }
        }
        let Some(dir) = self.doc.dir().map(Path::to_path_buf) else {
            return;
        };
        // Audio dropped on an instrument track becomes its sample; on a bus or folder it
        // goes to a new audio track (a clip there would cover the track's notes).
        let dropped_on = track;
        let kind = track
            .and_then(|t| self.doc.project.track(t))
            .map(|t| t.kind);
        let track = track.filter(|_| kind == Some(musiton_project::TrackKind::Audio));
        if let (Some(t), Some(sfz)) = (dropped_on, files.iter().find(|f| browser::is_sfz(f))) {
            if kind == Some(musiton_project::TrackKind::Instrument) {
                let sfz = sfz.clone();
                self.load_sfz_file(t, &sfz);
                return;
            }
        }
        for (i, file) in files.into_iter().enumerate() {
            if browser::is_sfz(&file) {
                self.set_status("Drop an SFZ instrument onto an instrument track.");
                continue;
            }
            if !musiton_io::file::is_audio_file(&file) {
                self.set_status(format!("Not an audio file: {}", file.display()));
                continue;
            }
            if i == 0 && kind == Some(musiton_project::TrackKind::Instrument) {
                if let Some(t) = dropped_on {
                    self.load_sample_file(t, None, &file, &dir);
                    continue;
                }
            }
            let target = ImportTarget {
                track: if i == 0 { track } else { None },
                at,
            };
            self.importer
                .start(file, dir.clone(), self.doc.project.sample_rate, target);
        }
    }

    /// Turns finished imports into clips (one undo step per file).
    fn finish_imports(&mut self) {
        for ImportDone {
            source,
            target,
            result,
        } in self.importer.finished()
        {
            if video_view::is_extracted(&source) {
                let _ = std::fs::remove_file(&source);
            }
            let imported = match result {
                Ok(i) => i,
                Err(e) => {
                    self.set_status(format!("Import of {} failed: {e}", source.display()));
                    continue;
                }
            };
            let p = &mut self.doc.project;
            let asset = musiton_core::ids::AssetId(p.alloc_id());
            let clip_id = musiton_core::ids::ClipId(p.alloc_id());
            let sr = f64::from(imported.audio.sample_rate);
            let end = musiton_ui::clip_edit::tick_after_frames(
                &p.tempo,
                target.at,
                imported.audio.frames() as f64,
                sr,
            );
            let mut edits = vec![musiton_project::Edit::AddAsset(Some(
                musiton_project::Asset {
                    id: asset,
                    file: imported.rel_path.clone(),
                },
            ))];
            let track = match target.track.filter(|t| p.track(*t).is_some()) {
                Some(t) => t,
                None => {
                    let id = musiton_core::ids::TrackId(p.alloc_id());
                    let name = source
                        .file_stem()
                        .map_or("Audio".to_owned(), |s| s.to_string_lossy().into_owned());
                    let colors = musiton_ui::arrange::TRACK_COLORS;
                    edits.push(musiton_project::Edit::AddTrack {
                        index: p.tracks.len(),
                        track: Some(musiton_project::Track {
                            id,
                            name,
                            color: colors[p.tracks.len() % colors.len()],
                            ..musiton_project::Track::default()
                        }),
                    });
                    id
                }
            };
            edits.push(musiton_project::Edit::AddClip {
                track,
                clip: Some(musiton_project::Clip::Audio(musiton_project::AudioClip {
                    id: clip_id,
                    asset,
                    start: target.at,
                    length: musiton_core::Tick((end.0 - target.at.0).max(1)),
                    ..musiton_project::AudioClip::default()
                })),
            });
            self.assets.insert(asset, imported.audio);
            match self.doc.perform(musiton_project::Edit::Batch(edits), false) {
                Ok(()) => self.set_status(format!("Imported {}", source.display())),
                Err(e) => self.set_status(format!("Import failed: {e}")),
            }
        }
    }

    /// Moves a plugin parameter from the device panel: the plugin's controller and the
    /// engine both get the value.
    fn set_plugin_param(&mut self, device: musiton_core::ids::DeviceId, param: u32, value: f64) {
        self.plugin_set.set_param(device, param, value);
        self.doc.settings_changed();
        self.plugins_dirty = true;
        self.record_plugin_move(device, param, value);
        let project = &self.doc.project;
        let Some(track) = project
            .tracks
            .iter()
            .find(|t| t.devices.iter().any(|d| d.id == device))
        else {
            return;
        };
        let target = musiton_project::ParamTarget::Device {
            device,
            param: u64::from(param),
        };
        if let (Some((node, id, _, _)), Some((_, e))) = (
            self.graph.info.resolve(project, track.id, target),
            &mut self.output,
        ) {
            e.send_or_log(musiton_engine::EngineCommand::SetParam {
                node,
                id,
                val: value as f32,
            });
        }
    }

    /// While playing, a plugin parameter move goes into its automation lane if that lane
    /// records (Write, Touch or Latch); otherwise it is kept for "Capture automation".
    fn record_plugin_move(&mut self, device: musiton_core::ids::DeviceId, param: u32, value: f64) {
        let Some((_, engine)) = &self.output else {
            return;
        };
        if !engine.shared().playing() {
            return;
        }
        let p = &self.doc.project;
        let Some(track) = p
            .tracks
            .iter()
            .find(|t| t.devices.iter().any(|d| d.id == device))
            .map(|t| t.id)
        else {
            return;
        };
        let target = musiton_project::ParamTarget::Device {
            device,
            param: u64::from(param),
        };
        let sr = f64::from(engine.sample_rate());
        let tick = musiton_core::Tick(
            p.tempo
                .sample_to_tick(engine.shared().playhead() as f64, sr)
                .round() as i64,
        );
        if auto_record::AutoRecorder::recording_mode(p, track, target).is_none() {
            self.capture.touch(track, target, value as f32, tick);
            return;
        }
        self.auto_rec
            .touch(&self.doc.project, track, target, value as f32, tick);
        self.sync_automation();
    }

    /// Switches the sandbox of a plugin device (one undo step; the plugin reloads with
    /// its current settings).
    fn set_plugin_sandbox(&mut self, device: musiton_core::ids::DeviceId, on: bool) {
        let Some(track) = self
            .doc
            .project
            .tracks
            .iter()
            .find(|t| t.devices.iter().any(|d| d.id == device))
        else {
            return;
        };
        let mut devices = track.devices.clone();
        for d in &mut devices {
            if let musiton_project::DeviceKind::Plugin { sandbox, .. } = &mut d.kind {
                if d.id == device {
                    *sandbox = on;
                }
            }
        }
        let edit = musiton_project::Edit::SetDevices {
            track: track.id,
            devices,
        };
        if let Err(e) = self.doc.perform(edit, false) {
            self.set_status(format!("Could not change the sandbox: {e}"));
        }
    }

    /// Opens the editor window of a plugin device.
    fn open_plugin_editor(&mut self, device: musiton_core::ids::DeviceId) {
        let p = &self.doc.project;
        let title = p
            .tracks
            .iter()
            .find_map(|t| {
                let d = t.devices.iter().find(|d| d.id == device)?;
                match &d.kind {
                    musiton_project::DeviceKind::Plugin { name, .. } => {
                        Some(format!("{name} – {}", t.name))
                    }
                    musiton_project::DeviceKind::Builtin { .. } => None,
                }
            })
            .unwrap_or_else(|| "Plugin".to_owned());
        if let Err(e) = self.plugin_set.open_editor(device, &title) {
            self.set_status(format!("The plugin editor could not be opened: {e}"));
        }
    }

    /// Rebuilds the engine graph when the project structure or the loaded audio changed,
    /// and sends changed mixer values as parameter commands.
    fn update_graph(&mut self) {
        let live = self.live_midi_track();
        let Some((_, engine)) = &mut self.output else {
            return;
        };
        // Plugin instances follow the engine's rate and the song's plugin devices.
        let reloaded = self.plugin_set.configure(
            &self.doc.project,
            f64::from(engine.sample_rate()),
            engine.max_block(),
        );
        let added = self.plugin_set.sync(&self.doc.project);
        if reloaded | added | self.plugin_set.latency_changed() {
            self.graph.structure = None;
            self.graph.revision = None;
        }
        if self.graph.revision != Some(self.doc.revision)
            || self.graph.asset_gen != self.assets.generation
        {
            self.graph.revision = Some(self.doc.revision);
            let input_channels = self.input.as_ref().map_or(0, |i| usize::from(i.channels));
            let structure = engine_graph::structure(&self.doc.project, input_channels);
            if self.graph.structure.as_ref() != Some(&structure)
                || self.graph.asset_gen != self.assets.generation
            {
                self.graph.asset_gen = self.assets.generation;
                self.graph.structure = Some(structure);
                match engine_graph::build(
                    &self.doc.project,
                    &self.assets,
                    &self.plugin_set.nodes(),
                    engine.sample_rate(),
                    engine.max_block(),
                    input_channels,
                ) {
                    Ok(built) => {
                        if !built.record_taps.is_empty() {
                            match self.doc.dir() {
                                Some(dir) => {
                                    let sr = engine.sample_rate() as u32;
                                    let jobs = built
                                        .record_taps
                                        .into_iter()
                                        .map(|tap| {
                                            let name = self
                                                .doc
                                                .project
                                                .track(tap.track)
                                                .map_or("Recording".to_owned(), |t| t.name.clone());
                                            musiton_io::recording::RecordJob {
                                                key: tap.track.0,
                                                rx: tap.rx,
                                                dir: dir.join("audio"),
                                                name,
                                                channels: tap.channels,
                                                sample_rate: sr,
                                            }
                                        })
                                        .collect();
                                    self.writers
                                        .push(musiton_io::recording::DiskWriter::spawn(jobs));
                                }
                                None => {
                                    self.status = Some((
                                        "Save the project before recording (audio goes into its folder)."
                                            .into(),
                                        std::time::Instant::now(),
                                    ));
                                }
                            }
                        }
                        self.graph.record_dropped = built.record_dropped;
                        engine.send_or_log(musiton_engine::EngineCommand::SwapGraph(Box::new(
                            built.graph,
                        )));
                        self.graph.sent = built.info.params(&self.doc.project, live);
                        self.graph.sent_notes = engine_graph::all_notes(&self.doc.project);
                        self.graph.sent_automation = None;
                        self.graph.midi_taps = built.midi_taps;
                        self.graph.info = built.info;
                    }
                    Err(e) => tracing::error!("building the engine graph failed: {e}"),
                }
            }
        }
        if self.graph.notes_rev != Some(self.doc.revision) {
            self.graph.notes_rev = Some(self.doc.revision);
            for (track, notes) in engine_graph::all_notes(&self.doc.project) {
                if self.graph.sent_notes.get(&track) == Some(&notes) {
                    continue;
                }
                if let Some(node) = self.graph.info.midi_node(track) {
                    self.graph.sent_notes.insert(track, notes.clone());
                    engine.send_or_log(musiton_engine::EngineCommand::NodeData {
                        node,
                        data: Box::new(notes),
                    });
                }
            }
        }
        for (key, value) in self.graph.info.params(&self.doc.project, live) {
            if self.graph.sent.get(&key) != Some(&value) {
                self.graph.sent.insert(key, value);
                engine.send_or_log(musiton_engine::EngineCommand::SetParam {
                    node: key.0,
                    id: key.1,
                    val: value,
                });
            }
        }
    }

    /// Sends the automation for the running graph when it changed.
    fn sync_automation(&mut self) {
        let Some((_, engine)) = &mut self.output else {
            return;
        };
        let auto = self
            .graph
            .info
            .automation(&self.doc.project, &self.auto_rec.active());
        if self.graph.sent_automation.as_ref() != Some(&auto) {
            self.graph.sent_automation = Some(auto.clone());
            let set = (!auto.0.is_empty()).then(|| Box::new(auto));
            engine.send_or_log(musiton_engine::EngineCommand::SetAutomation(set));
        }
    }

    /// Current normalized value of an automation target (its static setting).
    fn target_value(
        &self,
        track: musiton_core::ids::TrackId,
        target: musiton_project::ParamTarget,
    ) -> f32 {
        use musiton_project::ParamTarget;
        let p = &self.doc.project;
        let Some(t) = p.track(track) else {
            return 0.0;
        };
        match target {
            ParamTarget::Volume => engine_graph::VOLUME_PARAM.to_normalized(t.strip.gain_db),
            ParamTarget::Pan => engine_graph::PAN_PARAM.to_normalized(t.strip.pan),
            ParamTarget::Device { device, param } => {
                let info = engine_graph::automation_targets(t, &self.plugin_set.params())
                    .into_iter()
                    .find(|(x, _, _)| *x == target)
                    .map(|(_, _, i)| i);
                let value = t
                    .devices
                    .iter()
                    .find(|d| d.id == device)
                    .and_then(|d| d.param(param));
                info.map_or(0.0, |i| i.to_normalized(value.unwrap_or(i.default)))
            }
        }
    }

    /// While playing, a control move on a lane in Write/Touch/Latch mode is recorded
    /// (and played directly) instead of changing the static setting. Returns `true` if
    /// the edit was taken.
    fn record_automation(&mut self, edit: &musiton_project::Edit) -> bool {
        use musiton_project::{Edit, ParamTarget};
        let Some((_, engine)) = &self.output else {
            return false;
        };
        if !engine.shared().playing() {
            return false;
        }
        let p = &self.doc.project;
        let mut moves: Vec<(musiton_core::ids::TrackId, ParamTarget, f32)> = Vec::new();
        match edit {
            Edit::SetDeviceParam {
                track,
                device,
                param,
                value,
            } => {
                let target = ParamTarget::Device {
                    device: *device,
                    param: *param,
                };
                if let Some((_, _, info, _)) = self.graph.info.resolve(p, *track, target) {
                    moves.push((
                        *track,
                        target,
                        info.to_normalized(value.unwrap_or(info.default)),
                    ));
                }
            }
            Edit::SetStrip {
                track: Some(track),
                strip,
            } => {
                if let Some(t) = p.track(*track) {
                    if strip.gain_db != t.strip.gain_db {
                        moves.push((
                            *track,
                            ParamTarget::Volume,
                            engine_graph::VOLUME_PARAM.to_normalized(strip.gain_db),
                        ));
                    }
                    if strip.pan != t.strip.pan {
                        moves.push((
                            *track,
                            ParamTarget::Pan,
                            engine_graph::PAN_PARAM.to_normalized(strip.pan),
                        ));
                    }
                }
            }
            _ => {}
        }
        let sr = f64::from(engine.sample_rate());
        let tick = musiton_core::Tick(
            p.tempo
                .sample_to_tick(engine.shared().playhead() as f64, sr)
                .round() as i64,
        );
        let (moves, free): (Vec<_>, Vec<_>) = moves.into_iter().partition(|(t, target, _)| {
            auto_record::AutoRecorder::recording_mode(p, *t, *target).is_some()
        });
        // Moves on lanes that do not record are kept for "Capture automation".
        for (track, target, value) in free {
            self.capture.touch(track, target, value, tick);
        }
        if moves.is_empty() {
            return false;
        }
        for (track, target, value) in moves {
            self.auto_rec
                .touch(&self.doc.project, track, target, value, tick);
            if let Some((node, id, info, db_to_gain)) =
                self.graph.info.resolve(&self.doc.project, track, target)
            {
                let plain = info.from_normalized(value);
                let val = if db_to_gain {
                    musiton_core::units::db_to_gain(plain)
                } else {
                    plain
                };
                if let Some((_, e)) = &mut self.output {
                    e.send_or_log(musiton_engine::EngineCommand::SetParam { node, id, val });
                }
                self.graph.sent.remove(&(node, id));
            }
        }
        self.sync_automation();
        true
    }

    /// Starts Write lanes when playback starts, finishes takes on release/stop.
    fn update_automation_recording(&mut self, ctx: &egui::Context) {
        let (playing, tick) = match &self.output {
            Some((_, e)) => {
                let sr = f64::from(e.sample_rate());
                let t = self
                    .doc
                    .project
                    .tempo
                    .sample_to_tick(e.shared().playhead() as f64, sr);
                (e.shared().playing(), musiton_core::Tick(t.round() as i64))
            }
            None => (false, musiton_core::Tick(0)),
        };
        let edits = if playing && !self.was_playing {
            self.capture.start_pass();
            let mut rec = std::mem::take(&mut self.auto_rec);
            let current = |t, x| self.target_value(t, x);
            rec.start_write_lanes(&self.doc.project, &current, tick);
            self.auto_rec = rec;
            Vec::new()
        } else if playing {
            let down = ctx.input(|i| i.pointer.primary_down());
            self.auto_rec.frame(&self.doc.project, tick, down)
        } else if self.was_playing {
            self.auto_rec.stop(&self.doc.project)
        } else {
            Vec::new()
        };
        self.was_playing = playing;
        for e in edits {
            if let Err(e) = self.doc.perform(e, false) {
                self.set_status(format!("Recording automation failed: {e}"));
            }
        }
        self.sync_automation();
    }

    fn apply_actions(&mut self, actions: Vec<UiAction>) {
        for action in actions {
            match action {
                UiAction::Edit { edit, merge } => {
                    if self.record_automation(&edit) {
                        continue;
                    }
                    if let Err(e) = self.doc.perform(edit, merge) {
                        self.set_status(format!("Edit failed: {e}"));
                    }
                }
                UiAction::Import { files, track, at } => self.import(files, track, at),
                UiAction::PluginParam {
                    device,
                    param,
                    value,
                } => self.set_plugin_param(device, param, value),
                UiAction::OpenPluginEditor(device) => self.open_plugin_editor(device),
                UiAction::RestartPlugin(device) => self.plugin_set.restart(device),
                UiAction::SetPluginSandbox { device, on } => self.set_plugin_sandbox(device, on),
                UiAction::PreviewNote { on, key } => {
                    if let Some((_, e)) = &mut self.output {
                        e.send_or_log(musiton_engine::EngineCommand::PreviewNote {
                            on,
                            key,
                            vel: 0.8,
                        });
                    }
                }
                UiAction::NewDevice { track, mut devices } => {
                    let existing: Vec<_> = self
                        .doc
                        .project
                        .track(track)
                        .map(|t| t.devices.iter().map(|d| d.id).collect())
                        .unwrap_or_default();
                    for d in &mut devices {
                        if !existing.contains(&d.id) {
                            d.id = musiton_core::ids::DeviceId(self.doc.project.alloc_id());
                        }
                    }
                    if let Err(e) = self
                        .doc
                        .perform(musiton_project::Edit::SetDevices { track, devices }, false)
                    {
                        self.set_status(format!("Edit failed: {e}"));
                    }
                }
                UiAction::DuplicateTrack(track) => self.duplicate_track(track),
                UiAction::DropDevice { track, drop } => self.drop_device(track, drop),
                UiAction::LoadSample { track, key } => self.load_sample(track, key),
                UiAction::LoadSfz { track } => self.load_sfz(track),
                UiAction::MoveDevice { from, device, to } => self.move_device(from, device, to),
                UiAction::SavePreset {
                    type_id,
                    name,
                    params,
                } => match presets::save(&type_id, &name, &params) {
                    Ok(()) => {
                        self.user_presets = presets::load_all();
                        self.set_status(format!("Saved preset \"{name}\""));
                    }
                    Err(e) => self.set_status(format!("Saving the preset failed: {e}")),
                },
                UiAction::OpenEditor { track, clip } => {
                    self.piano_roll.open(track, clip);
                    self.arrange.selected = Some(track);
                    // Drum tracks open in the step sequencer; others in the piano roll,
                    // unless the step sequencer is already showing.
                    if self.drum_pads(track).is_some() {
                        self.bottom_tab = BottomTab::Steps;
                    } else if self.bottom_tab != BottomTab::Steps {
                        self.bottom_tab = BottomTab::Editor;
                    }
                }
                UiAction::Locate(tick) => {
                    if let Some((_, engine)) = &mut self.output {
                        let sr = f64::from(engine.sample_rate());
                        let pos = self.doc.project.tempo.tick_to_sample(tick.0 as f64, sr);
                        engine.send_or_log(musiton_engine::EngineCommand::Locate(
                            musiton_core::SamplePos(pos.round().max(0.0) as u64),
                        ));
                    }
                }
            }
        }
    }

    /// Drum pads (key, name) of `track` when its instrument is a sampler in drum mode.
    fn drum_pads(&self, track: musiton_core::ids::TrackId) -> Option<Vec<(u8, String)>> {
        let t = self.doc.project.track(track)?;
        let d = t.devices.first()?;
        let drum = d.type_id() == musiton_devices::SAMPLER
            && d.param(musiton_devices::sampler::id::DRUM).unwrap_or(0.0) > 0.5;
        if !drum {
            return None;
        }
        let first = musiton_ui::device_panel::FIRST_PAD;
        let pads = musiton_ui::device_panel::PADS;
        Some(
            (first..first + pads)
                .map(|key| {
                    let sample = d.samples().iter().find(|z| z.key == key).and_then(|z| {
                        let a = self.doc.project.assets.iter().find(|a| a.id == z.asset)?;
                        Some(
                            Path::new(&a.file)
                                .file_stem()?
                                .to_string_lossy()
                                .into_owned(),
                        )
                    });
                    let name = musiton_ui::device_panel::key_name(key);
                    (key, sample.map_or(name.clone(), |s| format!("{name} {s}")))
                })
                .collect(),
        )
    }

    /// Playhead in ticks and whether the transport runs.
    fn playhead(&self) -> (Option<f64>, bool) {
        match &self.output {
            Some((_, e)) => {
                let sr = f64::from(e.sample_rate());
                let tick = self
                    .doc
                    .project
                    .tempo
                    .sample_to_tick(e.shared().playhead() as f64, sr);
                (Some(tick), e.shared().playing())
            }
            None => (None, false),
        }
    }

    fn bottom_panel(&mut self, ui: &mut egui::Ui) -> Vec<UiAction> {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.bottom_tab, BottomTab::Editor, "Editor")
                .on_hover_text("Piano roll of the open MIDI clip");
            ui.selectable_value(&mut self.bottom_tab, BottomTab::Steps, "Steps")
                .on_hover_text("Step sequencer for the open MIDI clip");
            ui.selectable_value(&mut self.bottom_tab, BottomTab::Device, "Device");
            ui.selectable_value(&mut self.bottom_tab, BottomTab::Mixer, "Mixer");
        });
        ui.separator();
        match self.bottom_tab {
            BottomTab::Editor => self.piano_roll.ui(ui, &self.doc.project),
            BottomTab::Steps => {
                let clip = self.piano_roll.clip;
                let pads = clip.and_then(|(t, _)| self.drum_pads(t));
                let input = musiton_ui::step_seq::StepInput {
                    clip,
                    playhead: self.playhead().0,
                    pads: pads.as_deref(),
                };
                if self.playhead().1 {
                    ui.ctx().request_repaint_after(Duration::from_millis(30));
                }
                self.steps.ui(ui, &self.doc.project, &input)
            }
            BottomTab::Device => {
                let types = self.device_types();
                let project = &self.doc.project;
                let name = |id: musiton_core::ids::AssetId| {
                    project
                        .assets
                        .iter()
                        .find(|a| a.id == id)
                        .and_then(|a| Path::new(&a.file).file_stem())
                        .map_or("?".to_owned(), |s| s.to_string_lossy().into_owned())
                };
                ui.ctx().request_repaint_after(Duration::from_millis(50));
                let effects = effect_types();
                let eq_views = self.eq_views();
                let plugin_choices = plugin_choices(&self.plugins.cache.plugins);
                let plugin_set = &self.plugin_set;
                let plugin_view = |id| plugin_set.view(id);
                let input = musiton_ui::device_panel::PanelInput {
                    track: self.arrange.selected,
                    instruments: &types,
                    effects: &effects,
                    asset_name: &name,
                    eq_views: &eq_views,
                    playhead: self.playhead().0,
                    plugins: &plugin_choices,
                    plugin_view: &plugin_view,
                };
                let project = &self.doc.project;
                egui::ScrollArea::vertical()
                    .show(ui, |ui| self.device_panel.ui(ui, project, &input))
                    .inner
            }
            BottomTab::Mixer => {
                ui.ctx().request_repaint_after(Duration::from_millis(33));
                let levels = self
                    .graph
                    .info
                    .meters
                    .iter()
                    .map(|(k, m)| (*k, (m.take_peak(), m.rms())))
                    .collect();
                self.mixer.playhead = self.playhead().0;
                self.mixer.input_channels =
                    self.input.as_ref().map_or(0, |i| usize::from(i.channels));
                self.mixer.ui(ui, &self.doc.project, &levels)
            }
        }
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        let dirty = if self.doc.is_dirty() { "*" } else { "" };
        let title = format!("{}{dirty} — {APP_NAME}", self.doc.name());
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }
}

impl App {
    /// One frame of the normal interface.
    /// Answers the commands that came in over the control port.
    fn serve_remote(&mut self, ctx: &egui::Context) {
        let requests = match &self.remote {
            Some(server) => server.take(),
            None => return,
        };
        let ppp = ctx.pixels_per_point();
        for req in requests {
            if self.injector.queue(&req.command, ppp, &req.reply) {
                continue;
            }
            if let Some(answer) = self.remote_command(ctx, req.command, &req.reply) {
                let _ = req.reply.send(answer);
            }
        }
        if self.injector.busy() {
            ctx.request_repaint();
        }
    }

    /// Carries out one non-input remote command; `None` when the answer comes later.
    fn remote_command(
        &mut self,
        ctx: &egui::Context,
        command: remote::Command,
        reply: &std::sync::mpsc::Sender<serde_json::Value>,
    ) -> Option<serde_json::Value> {
        use remote::Command as C;
        use serde_json::json;
        let fail = |e: String| Some(json!({"ok": false, "error": e}));
        match command {
            C::State => Some(self.remote_state(ctx)),
            C::Open { path } => {
                self.error = None;
                self.open_path(&path);
                match &self.error {
                    Some(e) => fail(e.clone()),
                    None => Some(json!({"ok": true, "song": self.doc.name()})),
                }
            }
            C::Demo => {
                self.error = None;
                self.open_demo();
                match &self.error {
                    Some(e) => fail(e.clone()),
                    None => Some(json!({"ok": true})),
                }
            }
            C::Save { path } => {
                if path.is_some() {
                    self.doc.path = path;
                }
                if self.doc.path.is_none() {
                    return fail("the song has no file yet: give a path".into());
                }
                let saved = self.save();
                Some(json!({"ok": saved}))
            }
            C::Play | C::Stop => {
                let want = matches!(command, C::Play);
                if self.playhead().1 != want {
                    self.transport.toggle_play = true;
                }
                Some(json!({"ok": true}))
            }
            C::Locate { bar } => {
                let sig = self.doc.project.time_sig;
                let per_bar = musiton_core::PPQ * 4 * i64::from(sig.num) / i64::from(sig.den);
                let tick = ((bar - 1.0).max(0.0) * per_bar as f64).round() as i64;
                self.apply_actions(vec![UiAction::Locate(musiton_core::Tick(tick))]);
                Some(json!({"ok": true}))
            }
            C::Screenshot { path } => {
                let reply = reply.clone();
                ctx.request_screenshot(move |image| {
                    let answer = match remote::save_png(&image, &path) {
                        Ok(()) => {
                            json!({"ok": true, "width": image.size[0], "height": image.size[1]})
                        }
                        Err(e) => json!({"ok": false, "error": e.to_string()}),
                    };
                    let _ = reply.send(answer);
                });
                ctx.request_repaint();
                None
            }
            C::Log { lines } => {
                Some(json!({"ok": true, "log": remote::log_tail(lines.unwrap_or(50))}))
            }
            C::Quit => {
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                Some(json!({"ok": true}))
            }
            // Input commands are handled by the injector.
            _ => fail("not handled".into()),
        }
    }

    /// Everything a remote test wants to know about the app right now.
    fn remote_state(&self, ctx: &egui::Context) -> serde_json::Value {
        use serde_json::json;
        let level = |id: Option<musiton_core::ids::TrackId>| {
            self.graph.info.meters.get(&id).map(|m| {
                let [l, r] = m.rms();
                let db = |v: f32| (20.0 * v.max(1e-6).log10() * 10.0).round() / 10.0;
                [db(l), db(r)]
            })
        };
        let tracks: Vec<_> = self
            .doc
            .project
            .tracks
            .iter()
            .map(|t| {
                let devices: Vec<_> = t
                    .devices
                    .iter()
                    .map(|d| {
                        let name = match &d.kind {
                            musiton_project::DeviceKind::Builtin { type_id, .. } => type_id.clone(),
                            musiton_project::DeviceKind::Plugin { name, format, .. } => {
                                format!("{name} ({format})")
                            }
                        };
                        let problem = self.plugin_set.view(d.id).and_then(|v| v.error);
                        json!({"id": d.id.0, "name": name, "bypass": d.bypass, "problem": problem})
                    })
                    .collect();
                json!({
                    "id": t.id.0,
                    "name": t.name,
                    "kind": format!("{:?}", t.kind),
                    "clips": t.clips.len(),
                    "gain_db": t.strip.gain_db,
                    "mute": t.strip.mute,
                    "solo": t.strip.solo,
                    "devices": devices,
                    "level_db": level(Some(t.id)),
                })
            })
            .collect();
        let (playhead, playing) = self.playhead();
        let audio = self.output.as_ref().map(|(_, e)| {
            let shared = e.shared();
            json!({
                "sample_rate": e.sample_rate(),
                "cpu": (shared.cpu_load() * 100.0).round(),
                "dropouts": shared.xruns(),
            })
        });
        let screen = ctx.content_rect();
        let ppp = ctx.pixels_per_point();
        json!({
            "ok": true,
            "song": self.doc.name(),
            "file": self.doc.path,
            "unsaved": self.doc.is_dirty(),
            "playing": playing,
            "position_beats": playhead.map(|t| t / musiton_core::PPQ as f64),
            "tempo_bpm": self.doc.project.tempo.bpm_at(0.0),
            "tracks": tracks,
            "master_level_db": level(None),
            "audio": audio,
            "audio_error": self.audio_error,
            "status": self.status.as_ref().map(|(s, _)| s.clone()),
            "error": self.error,
            "dialog_open": self.pending.is_some(),
            "window_px": [screen.width() * ppp, screen.height() * ppp],
            "pixels_per_point": ppp,
        })
    }

    fn frame_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ctx.request_repaint_after(Duration::from_millis(100));

        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close {
            if self.doc.is_dirty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.pending = Some(Pending::Quit);
            } else {
                self.allow_close = true;
            }
        }
        self.serve_remote(&ctx);
        if self.pending.is_none() {
            if let Some(action) = self.command_search.show(&ctx) {
                self.run_command(&ctx, action);
            }
            self.shortcuts(&ctx);
        }

        egui::Panel::top("menu").show(ui, |ui| self.menu_bar(ui));
        let mut out = transport::TransportOutput::default();
        egui::Panel::top("transport").show(ui, |ui| {
            let engine = self.output.as_mut().map(|(_, e)| e);
            out = self.transport.ui(ui, &mut self.doc.project, engine);
        });
        for (edit, merge) in out.edits {
            if let Err(e) = self.doc.perform(edit, merge) {
                self.set_status(format!("Edit failed: {e}"));
            }
        }
        if out.settings_changed {
            self.doc.settings_changed();
        }
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        let mut bottom_actions = Vec::new();
        egui::Panel::bottom("bottom")
            .resizable(true)
            .default_size(340.0)
            .min_size(80.0)
            .show(ui, |ui| {
                // The content gets exactly the panel's area: a resizable panel takes the
                // size its content uses, so content asking for a little more each frame
                // (the mixer's scroll area) would otherwise make it grow over the window.
                let rect = ui.available_rect_before_wrap();
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                child.set_clip_rect(rect.intersect(ui.clip_rect()));
                bottom_actions = self.bottom_panel(&mut child);
                ui.allocate_rect(rect, egui::Sense::hover());
            });
        egui::Panel::left("browser")
            .resizable(true)
            .default_size(300.0)
            .min_size(120.0)
            .show(ui, |ui| {
                let instruments = self.device_types();
                let effects = effect_types();
                let plugins = plugin_choices(&self.plugins.cache.plugins);
                let data = Settings::data_dir();
                let sounds_ok = self.sound_packs_ok.get_or_insert_with(|| {
                    Settings::data_dir().is_some_and(|d| sound_packs::is_current(&d))
                });
                let input = BrowserInput {
                    instruments: &instruments,
                    effects: &effects,
                    plugins: &plugins,
                    sounds: data.as_ref().filter(|_| *sounds_ok).map(|d| {
                        sound_packs::genre_dir(
                            &sound_packs::root(d),
                            self.doc.project.genre.as_deref(),
                        )
                    }),
                    library: data.as_ref().map(|d| d.join("Library")),
                    project: self.doc.dir().map(Path::to_path_buf),
                    places: &self.settings.browser_places,
                };
                match self.browser.ui(ui, &input) {
                    Some(BrowserAction::PlacesChanged(places)) => {
                        self.settings.browser_places = places;
                        self.save_settings();
                    }
                    Some(BrowserAction::MakeSounds) => self.show_sounds(),
                    Some(BrowserAction::Import(file)) => {
                        let at = self.playhead().0.unwrap_or(0.0);
                        let at = self.arrange.snap.floor(at, self.doc.project.time_sig);
                        let track = self.arrange.selected.filter(|_| browser::is_sfz(&file));
                        self.import(vec![file], track, at);
                    }
                    Some(BrowserAction::Preview(file)) => self.preview(&file),
                    Some(BrowserAction::StopPreview) => self.stop_preview(),
                    Some(BrowserAction::AddDevice(drop)) => {
                        self.drop_device(self.arrange.selected, drop);
                    }
                    None => {}
                }
            });
        let (playhead, playing) = self.playhead();
        let mut actions = Vec::new();
        let plugin_params = self.plugin_set.params();
        egui::CentralPanel::default_margins().show(ui, |ui| {
            let auto_targets: std::collections::HashMap<_, _> = self
                .doc
                .project
                .tracks
                .iter()
                .map(|t| (t.id, engine_graph::automation_targets(t, &plugin_params)))
                .collect();
            let levels: std::collections::HashMap<_, _> = self
                .graph
                .info
                .meters
                .iter()
                .filter_map(|(k, m)| Some(((*k)?, m.rms())))
                .collect();
            let input = ArrangeInput {
                playhead,
                playing,
                peaks: self.assets.peaks(),
                auto_targets: &auto_targets,
                levels: &levels,
            };
            actions = self.arrange.ui(ui, &mut self.doc.project, &input);
        });
        self.apply_actions(actions);
        self.apply_actions(bottom_actions);
        self.finish_imports();
        self.poll_preview();
        self.update_conversion();
        self.update_warps();
        self.update_video(&ctx);
        let moves = self.plugin_set.poll();
        if !moves.is_empty() {
            self.doc.settings_changed();
            self.plugins_dirty = true;
        }
        for (device, param, value) in moves {
            self.record_plugin_move(device, param, value);
        }
        if self.plugins.update() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if self.plugins.take_changed() {
            self.plugin_set.set_installed(&self.plugins.cache.plugins);
        }
        self.plugins.window(&ctx);
        self.check_audio();
        self.finish_recordings();
        self.finish_midi_recordings();
        self.update_automation_recording(&ctx);
        self.finish_sfz_loads();
        self.update_graph();
        if let Some(notices::NoticeAction::ShowInFolder(path)) = self.notices.show(&ctx) {
            if let Err(e) = notices::show_in_folder(&path) {
                self.notices
                    .error(format!("Could not open the folder: {e}"));
            }
        }
        let (picked, hide_changed) = self.start.show(
            &ctx,
            &self.settings.recent_projects,
            &mut self.settings.ui.hide_start,
        );
        if hide_changed {
            self.save_settings();
        }
        match picked {
            Some(start::StartAction::Open(path)) => self.request(Pending::Open(Some(path))),
            Some(start::StartAction::Browse) => self.request(Pending::Open(None)),
            Some(start::StartAction::New) => self.request(Pending::New),
            Some(start::StartAction::Template(i)) => self.request(Pending::Template(i)),
            Some(start::StartAction::Demo) => self.open_demo(),
            None => {}
        }
        if self.updater.show(&ctx) {
            self.request(Pending::Update);
            if self.allow_close {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        if self.importer.running() > 0 || self.sfz_loader.busy() || self.updater.busy() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        self.library.show(&ctx, Settings::data_dir().as_deref());
        egui::Window::new("Keyboard shortcuts")
            .open(&mut self.show_shortcuts)
            .collapsible(false)
            .show(&ctx, musiton_ui::shortcuts::shortcuts_table);

        self.history_window(&ctx);
        self.update_measurement();
        match self.audio_dialog.show(&ctx) {
            Some(audio_dialog::DialogAction::Apply(new)) => self.apply_audio_settings(new),
            Some(audio_dialog::DialogAction::Measure) => {
                if let Some((_, e)) = &self.output {
                    if self.input.is_some() {
                        e.shared().request_latency_probe();
                        self.measuring = true;
                        self.audio_dialog.measure_status = "Measuring…".into();
                    } else {
                        self.audio_dialog.measure_status = "No input device is running.".into();
                    }
                }
            }
            Some(audio_dialog::DialogAction::Offset(ms)) => {
                self.settings.audio.record_offset_ms = ms;
                self.save_settings();
            }
            None => {}
        }
        self.export_ui(&ctx);
        settings_dialog::apply(&ctx, &self.settings.ui);
        match self.settings_dialog.show(&ctx, &self.settings.ui) {
            Some(settings_dialog::SettingsAction::Changed(ui_settings)) => {
                self.settings.ui = ui_settings;
                self.save_settings();
            }
            Some(settings_dialog::SettingsAction::OpenAudio) => {
                self.audio_dialog.open(&self.settings.audio)
            }
            None => {}
        }
        self.unsaved_dialog(&ctx);
        self.relink_ui(&ctx);

        if let Some((_, engine)) = &mut self.output {
            self.sync.sync(&self.doc.project, engine);
        }
        let interval = Duration::from_secs(u64::from(self.settings.ui.autosave_minutes) * 60);
        match self
            .doc
            .autosave_if_due(Settings::data_dir().as_deref(), interval)
        {
            Some(Ok(path)) => {
                tracing::info!("autosaved to {}", path.display());
                self.autosave_plugin_states(&path);
            }
            Some(Err(e)) => self.set_status(format!("Autosave failed: {e}")),
            // The song is unchanged, but a plugin's settings may have changed.
            None => {
                let due = !interval.is_zero() && self.plugins_autosaved.elapsed() >= interval;
                if self.plugins_dirty && due {
                    if let Some(path) = self.doc.autosave_path(Settings::data_dir().as_deref()) {
                        if path.is_file() {
                            self.autosave_plugin_states(&path);
                        }
                    }
                }
            }
        }
        self.update_title(&ctx);
    }

    /// Writes the plugin states next to the autosave copy `song`.
    fn autosave_plugin_states(&mut self, song: &Path) {
        if let Some(dir) = plugin_set::states_dir(song) {
            match self.plugin_set.save_states(&self.doc.project, &dir) {
                Ok(()) => self.plugins_dirty = false,
                Err(e) => tracing::warn!("autosaving plugin states failed: {e}"),
            }
        }
        self.plugins_autosaved = Instant::now();
    }

    /// Keeps the crash-detection lock file pointing at the open project.
    fn update_lock(&mut self) {
        if let Some(lock) = &mut self.session {
            lock.set_project(self.doc.path.as_deref());
        }
    }

    /// Offers to restore the autosave left by a crashed session.
    fn recovery_dialog(&mut self, ctx: &egui::Context) {
        let Some(r) = self.recovery.first() else {
            return;
        };
        let text = match r.project.as_deref().and_then(Path::file_stem) {
            Some(n) => format!(
                "An automatic backup of {} is newer than the saved version. Restore it?",
                n.to_string_lossy()
            ),
            None => "An automatic backup of an unsaved song was found. Restore it?".to_owned(),
        };
        let mut choice = None;
        egui::Modal::new(egui::Id::unique("recovery")).show(ctx, |ui| {
            ui.heading("Musiton did not close properly");
            ui.label(text.as_str());
            ui.horizontal(|ui| {
                if ui.button("Restore backup").clicked() {
                    choice = Some(true);
                }
                if ui.button("Discard").clicked() {
                    choice = Some(false);
                }
            });
        });
        let Some(restore) = choice else { return };
        let r = self.recovery.remove(0);
        if restore {
            // Restoring replaces the open song, so further backups are not offered.
            self.recovery.clear();
            match Document::recover(&r.autosave, r.project) {
                Ok(doc) => {
                    self.stop_and_rewind();
                    self.doc = doc;
                    self.load_assets();
                    self.plugin_set.reset(plugin_set::states_dir(&r.autosave));
                    self.set_status("Backup restored – save to keep it.");
                }
                Err(e) => self.error = Some(format!("The backup could not be restored: {e}")),
            }
        }
    }

    /// Shows the current error message (if any).
    fn error_dialog(&mut self, ctx: &egui::Context) {
        let Some(msg) = &self.error else { return };
        let broken = self.broken;
        let mut close = false;
        egui::Modal::new(egui::Id::unique("error")).show(ctx, |ui| {
            ui.heading(if broken {
                "Something went wrong"
            } else {
                "Error"
            });
            ui.label(msg.as_str());
            ui.horizontal(|ui| {
                if broken {
                    if ui.button("Quit Musiton").clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                } else if ui.button("OK").clicked() {
                    close = true;
                }
            });
        });
        if close {
            self.error = None;
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if !self.broken {
            let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                self.frame_ui(ui);
                self.update_lock();
                self.recovery_dialog(&ctx);
            }));
            if let Err(payload) = run {
                let what = payload
                    .downcast_ref::<&str>()
                    .map(|s| (*s).to_owned())
                    .or_else(|| payload.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "unknown error".into());
                tracing::error!("UI panic: {what}");
                self.broken = true;
                self.allow_close = true;
                let saved = self.doc.save_emergency(Settings::data_dir().as_deref());
                self.error = Some(match saved {
                    Some(p) => format!(
                        "Musiton hit an internal error ({what}).\n\nYour song was saved to\n{}\nPlease restart Musiton.",
                        p.display()
                    ),
                    None => format!(
                        "Musiton hit an internal error ({what}) and could not save a backup.\nPlease restart Musiton."
                    ),
                });
            }
        }
        self.error_dialog(&ctx);
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        self.injector.feed(raw_input);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // A broken session keeps its lock so the emergency save is offered next start.
        if !self.broken {
            if let Some(lock) = self.session.take() {
                lock.release();
            }
        }
    }
}
