//! Musiton — a digital audio workstation.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ai;
mod app_engine;
mod app_media;
mod app_menu;
mod app_midi;
mod app_pads;
mod app_plugins;
mod app_remote;
mod audio_dialog;
mod auto_record;
mod browser;
mod clip_tools;
mod command_search;
mod controller;
mod demo;
mod document;
mod export_dialog;
#[cfg(feature = "link")]
mod link;
mod notices;
mod pads;
mod plugin_check;
mod plugin_downloads;
mod plugin_set;
mod plugins;
mod presets;
mod print_song;
mod relink;
mod remote;
mod session;
mod settings_dialog;
mod sound_packs;
mod start;
mod transport;
mod update;
mod versions;
mod video_view;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui;
use musiton_app::{
    assets, engine_graph, export, library, mcp, midi_record, settings, templates, warp,
};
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
    // MCP server for AI assistants (talks to the running app).
    if all.first().is_some_and(|a| a == mcp::ARG) {
        mcp::run();
    }
    // Song as text (for reviewing songs without the window).
    if all.first().is_some_and(|a| a == print_song::ARG) {
        print_song::run(all.get(1).map_or("", String::as_str));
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
            }
            if remote_on || app.settings.ui.ai_control {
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

/// Automation targets of every track and what they were built for.
type AutoTargetCache = (
    (u64, u64),
    std::collections::HashMap<
        musiton_core::ids::TrackId,
        Vec<(
            musiton_project::ParamTarget,
            String,
            musiton_core::params::ParamInfo,
        )>,
    >,
);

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
    /// Looper pads while the song plays.
    pads: pads::Launcher,
    show_shortcuts: bool,
    /// Show the undo history window.
    show_history: bool,
    start: start::StartWindow,
    notices: notices::Notices,
    updater: update::Updater,
    library: library::Dialog,
    /// Options → Plugin downloads.
    plugin_downloads: plugin_downloads::Dialog,
    /// The Ctrl+K command search.
    command_search: command_search::CommandSearch,
    assets: AssetStore,
    importer: Importer,
    /// SFZ instruments being read in the background.
    sfz_loader: assets::SfzLoader,
    relink: relink::RelinkDialog,
    versions: versions::VersionsDialog,
    /// The knob waiting for a MIDI controller ("Link to MIDI controller").
    midi_learn: Option<(musiton_core::ids::TrackId, musiton_core::ids::DeviceId, u64)>,
    /// Learning the controller's knobs 1 … 8 (Options → MIDI controller): next index.
    knob_learn: Option<usize>,
    /// The MIDI controller window is open.
    show_controller: bool,
    /// A DAWproject import running in the background: the new song file, or why it failed.
    dawproject_import: Option<std::sync::mpsc::Receiver<Result<PathBuf, String>>>,
    /// "Retry": the takes being finished are thrown away, then recording starts again
    /// at this song position (samples).
    retry: Option<u64>,
    /// Automation targets per track, built for (document revision, plugin count).
    auto_targets: Option<AutoTargetCache>,
    /// Ableton Link session (builds with `--features link`).
    #[cfg(feature = "link")]
    link: Option<link::LinkSync>,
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
    /// The control port for AI control could not open (not retried).
    remote_failed: bool,
    /// Input from remote commands, fed into the window frame by frame.
    injector: remote::Injector,
    /// This session's crash-detection lock.
    session: Option<session::SessionLock>,
    export_task: Option<export::ExportTask>,
    /// The MCP `render` that `export_task` is running for: who gets the answer.
    remote_render: Option<app_remote::RemoteRender>,
    /// MCP `render`s waiting for the running export to end.
    render_queue: std::collections::VecDeque<(
        app_remote::RenderRequest,
        std::sync::mpsc::Sender<serde_json::Value>,
    )>,
    /// Why a sample instrument (SFZ / SoundFont path) could not be loaded.
    sfz_problems: std::collections::HashMap<String, String>,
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

/// Effect types for the device panel and the browser: factory presets, then the user's.
fn effect_types(user: &presets::PresetMap) -> Vec<musiton_ui::device_panel::DeviceType> {
    musiton_devices::EFFECTS
        .iter()
        .map(|t| musiton_ui::device_panel::DeviceType {
            type_id: t.type_id,
            name: t.name,
            params: t.params,
            uses_samples: false,
            listed: true,
            sfz: false,
            presets: t
                .presets
                .iter()
                .map(|(n, v)| ((*n).to_owned(), v.to_vec()))
                .chain(user.get(t.type_id).cloned().unwrap_or_default())
                .collect(),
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
    /// What the values were last compared from (revision, live track, capture track);
    /// `None` forces the next comparison.
    params_from: Option<(
        u64,
        Option<musiton_core::ids::TrackId>,
        Option<musiton_core::ids::TrackId>,
    )>,
    /// Recording chunks the disk could not keep up with.
    record_dropped: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// Automation last sent to the engine.
    sent_automation: Option<musiton_engine::automation::Automation>,
    /// What the last sent automation was built from (document revision, lanes being
    /// recorded): unchanged inputs skip rebuilding it every frame.
    automation_from: Option<(
        u64,
        Vec<(musiton_core::ids::TrackId, musiton_project::ParamTarget)>,
    )>,
    /// Notes last sent to each instrument track's node.
    sent_notes:
        std::collections::HashMap<musiton_core::ids::TrackId, musiton_engine::nodes::MidiNotes>,
    /// Document revision the notes were last checked at.
    notes_rev: Option<u64>,
    /// Looper pad notes included in the last notes sent.
    sent_pad_notes: pads::PadNotes,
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
    Pads,
}

impl App {
    fn new(open: Option<PathBuf>) -> Self {
        let settings_path = Settings::default_path();
        let settings = settings_path
            .as_deref()
            .map(Settings::load_from)
            .unwrap_or_default();
        let count_in_bars = settings.ui.count_in_bars;
        let mut app = Self {
            settings,
            settings_path,
            doc: Document::default(),
            output: None,
            sync: EngineSync::default(),
            transport: Transport::with_count_in(count_in_bars),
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
            pads: pads::Launcher::new(),
            show_shortcuts: false,
            show_history: false,
            start: start::StartWindow::default(),
            notices: notices::Notices::default(),
            updater: update::Updater::default(),
            library: library::Dialog::default(),
            plugin_downloads: plugin_downloads::Dialog::default(),
            command_search: command_search::CommandSearch::default(),
            assets: AssetStore::default(),
            importer: Importer::default(),
            sfz_loader: assets::SfzLoader::default(),
            relink: relink::RelinkDialog::default(),
            versions: versions::VersionsDialog::default(),
            midi_learn: None,
            knob_learn: None,
            show_controller: false,
            dawproject_import: None,
            retry: None,
            auto_targets: None,
            #[cfg(feature = "link")]
            link: None,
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
            remote_failed: false,
            injector: remote::Injector::default(),
            session: None,
            export_task: None,
            remote_render: None,
            render_queue: std::collections::VecDeque::new(),
            sfz_problems: std::collections::HashMap::new(),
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
        // Plugins installed through Options → Plugin downloads.
        app.plugins.extra_dirs = Settings::data_dir()
            .map(|d| vec![plugin_downloads::root(&d)])
            .unwrap_or_default();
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
                            engine.send(musiton_engine::EngineCommand::SetInput(Some(Box::new(
                                source,
                            ))));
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
                            engine.send(musiton_engine::EngineCommand::SetMidiInput(Some(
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

    /// Live output spectra of the selected track's built-in effects (for their pictures).
    fn spectra(&self) -> std::collections::HashMap<musiton_core::ids::DeviceId, Vec<f32>> {
        use musiton_devices::effects::eq;
        let Some(t) = self
            .arrange
            .selected
            .and_then(|id| self.doc.project.track(id))
        else {
            return Default::default();
        };
        let sr = self
            .output
            .as_ref()
            .map_or(48_000.0, |(_, e)| e.sample_rate());
        let freqs = eq::display_freqs(200);
        t.devices
            .iter()
            .filter(|d| d.type_id() != "eq")
            .filter_map(|d| {
                let a = self.graph.info.analyzers.get(&d.id)?;
                Some((d.id, eq::spectrum(a, &freqs, sr)))
            })
            .collect()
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
        engine.send(musiton_engine::EngineCommand::Audition(Some(Box::new(
            chime(rate),
        ))));
    }

    /// Stops the browser preview.
    fn stop_preview(&mut self) {
        self.audition = None;
        if let Some((_, e)) = &mut self.output {
            e.send(musiton_engine::EngineCommand::Audition(None));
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
                    e.send(musiton_engine::EngineCommand::Audition(Some(a)));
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

    /// Collects the result of a finished export (also while the window is minimized, so an
    /// MCP `render` is answered at once) and starts the next queued MCP `render`.
    pub(crate) fn finish_export(&mut self, ctx: &egui::Context) {
        if let Some(task) = &self.export_task {
            ctx.request_repaint_after(Duration::from_millis(50));
            if self.remote_render.is_some() {
                // `ui` is skipped while hidden; keep the passes coming until it is done.
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
            }
            if let Some(result) = task.result() {
                self.export_task = None;
                if let Some(render) = self.remote_render.take() {
                    let _ = render.reply.send(render.answer(&result));
                }
                let done = std::mem::take(&mut self.export_plugins);
                self.plugin_set.retire(done);
                match result {
                    Ok(export::ExportDone {
                        files, loudness, ..
                    }) => {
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
                            first.map(|f| {
                                ("Show in folder", notices::NoticeAction::ShowInFolder(f))
                            }),
                        );
                        if self.settings.ui.export_sound {
                            self.play_chime();
                        }
                    }
                    Err(e) => self.notices.error(e),
                }
            }
        }
        self.start_queued_render();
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

    /// Effect-chain presets for the "+ Add effect" menu: those that fit the song's genre
    /// (all with "Show all" on or no genre set).
    fn chain_choices(&self) -> Vec<musiton_ui::device_panel::ChainChoice> {
        let genre = (!self.transport.show_all)
            .then_some(self.doc.project.genre.as_deref())
            .flatten();
        musiton_devices::chains::CHAINS
            .iter()
            .filter(|c| genre.is_none_or(|g| c.has_genre(g)))
            .filter_map(|c| {
                Some(musiton_ui::device_panel::ChainChoice {
                    name: c.name.to_owned(),
                    about: c.about.to_owned(),
                    devices: c.devices().ok()?,
                })
            })
            .collect()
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
        if self.retry.is_some() {
            self.discard_takes(takes);
            return;
        }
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

    /// After "Retry": once the thrown-away takes are finished, goes back and records again.
    /// Deletes the files of takes thrown away by "Retry".
    fn discard_takes(&self, takes: Vec<Result<musiton_io::recording::RecordedTake, String>>) {
        let dir = self.doc.dir().map(|d| d.join("audio"));
        for take in takes.into_iter().flatten() {
            if let Some(dir) = &dir {
                let _ = std::fs::remove_file(dir.join(&take.file_name));
            }
        }
    }

    fn restart_retry(&mut self) {
        let Some(start) = self.retry else {
            return;
        };
        let Some((_, engine)) = &mut self.output else {
            self.retry = None;
            return;
        };
        let shared = engine.shared();
        // Wait until the stopped take has been written and handed over (the disk threads
        // keep running while tracks stay armed, so do not wait for them to end).
        if shared.recording() || shared.playing() || !self.writers.iter().all(|w| w.settled()) {
            return;
        }
        let late: Vec<_> = self.writers.iter().flat_map(|w| w.poll()).collect();
        self.discard_takes(late);
        let Some((_, engine)) = &mut self.output else {
            return;
        };
        self.retry = None;
        self.midi_rec.clear();
        let sr = f64::from(engine.sample_rate());
        engine.send(musiton_engine::EngineCommand::Locate(
            musiton_core::SamplePos(start),
        ));
        for cmd in transport::record_commands(
            &self.doc.project,
            start,
            sr,
            false,
            self.settings.ui.count_in_bars,
        ) {
            engine.send(cmd);
        }
        self.set_status("Recording again".to_owned());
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
            e.send(musiton_engine::EngineCommand::Stop);
            e.send(musiton_engine::EngineCommand::Locate(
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
        // Takes being written go into the current song folder: finish them first.
        let recording = self
            .output
            .as_ref()
            .is_some_and(|(_, e)| e.shared().recording());
        if recording || self.retry.is_some() || !self.writers.iter().all(|w| w.settled()) {
            self.set_status("Stop recording first: the takes are still being written");
            return false;
        }
        let mut dialog = rfd::FileDialog::new()
            .set_title("Save project as")
            .add_filter("Musiton project", &[EXTENSION])
            .set_file_name(format!("{}.{EXTENSION}", self.doc.name()));
        if let Some(dir) = self.default_dir() {
            dialog = dialog.set_directory(dir);
        }
        let Some(chosen) = dialog.save_file() else {
            return false;
        };
        let old_dir = self.doc.dir().map(Path::to_path_buf);
        let path = musiton_project::project_dir_for(&chosen);
        if !self.save_to(&path) {
            return false;
        }
        // The song's audio lives next to it: take it along to the new folder.
        if let (Some(old), Some(new)) = (old_dir, path.parent()) {
            if let Err(e) = document::copy_song_files(&self.doc.project, &old, new) {
                self.error = Some(format!("Some audio files could not be copied: {e}"));
            }
        }
        true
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
            Ok(Some(label)) => {
                self.load_missing_assets();
                self.set_status(format!("Undo: {label}"));
            }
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
            self.load_missing_assets();
        }
    }

    fn redo(&mut self) {
        match self.doc.redo() {
            Ok(Some(label)) => {
                self.load_missing_assets();
                self.set_status(format!("Redo: {label}"));
            }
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
                        e.send(musiton_engine::EngineCommand::PreviewNote { on, key, vel: 0.8 });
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
                UiAction::ReverseClip { track, clip } => self.reverse_clip(track, clip),
                UiAction::ConsolidateAudio { track, clips } => {
                    self.consolidate_audio(track, &clips);
                }
                UiAction::DropDevice { track, drop } => self.drop_device(track, drop),
                UiAction::LoadSample { track, key } => self.load_sample(track, key),
                UiAction::LoadSfz { track } => self.load_sfz(track),
                UiAction::LoadGm {
                    track,
                    bank,
                    program,
                } => self.load_gm(track, bank, program),
                UiAction::MidiLearn {
                    track,
                    device,
                    param,
                } => {
                    self.midi_learn = Some((track, device, param));
                    self.set_status(if self.midi.is_some() {
                        "Turn a knob on your MIDI controller to link it".to_owned()
                    } else {
                        "No MIDI input: choose one in Options → Audio settings".to_owned()
                    });
                }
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
                        engine.send(musiton_engine::EngineCommand::Locate(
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
    /// Shares tempo and play / stop with Ableton Link and follows changes from other apps.
    #[cfg(feature = "link")]
    fn update_link(&mut self, ctx: &egui::Context) {
        let (tick, playing) = self.playhead();
        let tick = tick.unwrap_or(0.0);
        let bpm = self.doc.project.tempo.bpm_at(tick);
        let Some(link) = &mut self.link else {
            return;
        };
        let events = link.sync(bpm, playing);
        if link.enabled() {
            // Link messages arrive between frames: keep looking for them.
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        if let Some(bpm) = events.tempo {
            let tempo = self.doc.project.tempo.with_bpm_at(tick, bpm);
            self.apply_actions(vec![UiAction::Edit {
                edit: musiton_project::Edit::SetTempo(tempo),
                merge: true,
            }]);
        }
        if events.playing.is_some_and(|p| p != playing) {
            self.transport.toggle_play = true;
        }
    }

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
            ui.selectable_value(&mut self.bottom_tab, BottomTab::Pads, "Pads")
                .on_hover_text("Looper pads: start and stop loops live, record into them");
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
                let effects = effect_types(&self.user_presets);
                let eq_views = self.eq_views();
                let spectra = self.spectra();
                let plugin_choices = plugin_choices(&self.plugins.cache.plugins);
                let plugin_set = &self.plugin_set;
                let plugin_view = |id| plugin_set.view(id);
                let chains = self.chain_choices();
                let input = musiton_ui::device_panel::PanelInput {
                    track: self.arrange.selected,
                    instruments: &types,
                    effects: &effects,
                    chains: &chains,
                    asset_name: &name,
                    eq_views: &eq_views,
                    spectra: &spectra,
                    playhead: self.playhead().0,
                    plugins: &plugin_choices,
                    plugin_view: &plugin_view,
                };
                let project = &self.doc.project;
                egui::ScrollArea::vertical()
                    .show(ui, |ui| self.device_panel.ui(ui, project, &input))
                    .inner
            }
            BottomTab::Pads => {
                ui.ctx().request_repaint_after(Duration::from_millis(50));
                self.pads_panel(ui);
                Vec::new()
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
        if let Some(bars) = out.count_in_changed {
            self.settings.ui.count_in_bars = bars;
            self.save_settings();
        }
        if let Some(start) = out.retry {
            self.retry = Some(start);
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
                let effects = effect_types(&self.user_presets);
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
                        let at = self.arrange.snap.floor(at, &self.doc.project.meter());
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
        // The automation targets of every track change only with the song or the loaded
        // plugins: built once per change, not every frame.
        // The asset generation changes with every opened song (revisions restart at 0).
        let key = (
            self.doc.revision,
            self.plugin_set.count() as u64 ^ (self.assets.generation << 16),
        );
        if self.auto_targets.as_ref().map(|c| c.0) != Some(key) {
            let plugin_params = self.plugin_set.params();
            let map = self
                .doc
                .project
                .tracks
                .iter()
                .map(|t| (t.id, engine_graph::automation_targets(t, &plugin_params)))
                .collect();
            self.auto_targets = Some((key, map));
        }
        let auto_targets = self.auto_targets.take().unwrap_or_default();
        egui::CentralPanel::default_margins().show(ui, |ui| {
            let auto_targets = &auto_targets.1;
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
                auto_targets,
                levels: &levels,
            };
            actions = self.arrange.ui(ui, &mut self.doc.project, &input);
        });
        self.auto_targets = Some(auto_targets);
        self.apply_actions(actions);
        self.apply_actions(bottom_actions);
        self.finish_imports();
        self.poll_preview();
        self.update_conversion();
        self.midi_controls();
        self.update_dawproject_import();
        #[cfg(feature = "link")]
        self.update_link(&ctx);
        if self.dawproject_import.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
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
        self.restart_retry();
        self.update_pads();
        self.update_automation_recording(&ctx);
        self.finish_sfz_loads();
        self.update_graph();
        // A new graph needs automation with its own node numbers in the same frame.
        self.sync_automation();
        if let Some((_, engine)) = &self.output {
            if engine.backlog().0 > 0 {
                // Waiting commands go out with the next frame: keep frames coming.
                ctx.request_repaint_after(Duration::from_millis(10));
            }
        }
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
        self.plugin_downloads
            .show(&ctx, Settings::data_dir().as_deref());
        if self.plugin_downloads.take_rescan() {
            self.plugins.scan(false);
        }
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
        self.versions_ui(&ctx);
        self.controller_window(&ctx);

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

impl App {
    /// Runs `f`; a panic turns the session "broken": the song is saved to the data folder
    /// and an error asks the person to restart.
    fn guarded(&mut self, f: impl FnOnce(&mut Self)) {
        if self.broken {
            return;
        }
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(self)));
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
}

impl eframe::App for App {
    /// Runs every pass, also while the window is minimized or hidden (then `ui` is not
    /// called), so the AI / remote control port keeps answering.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.guarded(|app| {
            app.finish_export(ctx);
            app.serve_remote(ctx);
        });
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.guarded(|app| {
            app.frame_ui(ui);
            app.update_lock();
            app.recovery_dialog(&ctx);
        });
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
