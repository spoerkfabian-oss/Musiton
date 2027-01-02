//! Musiton — a digital audio workstation.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ai;
mod ai_arrange;
mod ai_chords;
mod ai_generate;
mod ai_notes;
mod ai_paths;
#[cfg(test)]
mod ai_random;
mod app_analyzer;
mod app_audio;
mod app_engine;
mod app_export;
mod app_freeze;
mod app_key;
mod app_load;
mod app_media;
mod app_menu;
mod app_midi;
mod app_pads;
mod app_plugin_remote;
mod app_plugins;
mod app_profile;
mod app_received;
mod app_remote;
mod app_score;
mod audio_dialog;
mod auto_record;
mod browser;
mod clip_tools;
mod command_search;
mod controller;
mod demo;
mod device_edits;
mod document;
mod export_dialog;
mod hits;
mod learning_book;
#[cfg(feature = "link")]
mod link;
mod melody;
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
mod slicing;
mod song_notes;
mod sound_packs;
mod start;
mod system_load;
mod transport;
mod update;
mod versions;
mod video_view;
mod warp_edit;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui;
use musiton_app::sample_index::SampleIndex;
use musiton_app::{
    assets, engine_graph, export, library, mcp, midi_record, received, settings, templates, warp,
};
use musiton_core::{frame_mark, profile, zone};
use musiton_engine::EngineHandle;
use musiton_io::audio::{self, AudioOutput, OutputRequest};
use musiton_project::EXTENSION;
use musiton_ui::arrange::{Arrange, ArrangeInput};
use musiton_ui::keymap::{self, Command};
use musiton_ui::UiAction;
use tracing_subscriber::EnvFilter;

use assets::{AssetStore, ImportDone, ImportTarget, Importer};
use audio_dialog::AudioDialog;
use browser::{Browser, BrowserAction, BrowserInput};
use document::Document;
use settings::{AtStart, AudioSettings, Settings};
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
        .find(|a| {
            ![
                remote::SERVER_ARG,
                app_profile::LIVE_ARG,
                app_profile::FILE_ARG,
            ]
            .iter()
            .any(|known| a == known)
        })
        .map(PathBuf::from);
    let opengl = std::env::var_os(RENDERER_ENV).is_some_and(|v| v == "opengl");
    let system_frame =
        Settings::default_path().is_some_and(|p| Settings::load_from(&p).ui.system_frame);
    let options = eframe::NativeOptions {
        renderer: if opengl {
            eframe::Renderer::Glow
        } else {
            eframe::Renderer::Wgpu
        },
        viewport: egui::ViewportBuilder::default()
            .with_title(APP_NAME)
            .with_inner_size([1280.0, 800.0])
            .with_decorations(system_frame)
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
            musiton_ui::look::apply(&cc.egui_ctx);
            let mut app = App::new(open_arg);
            app.inbox = app_received::inbox(&cc.egui_ctx);
            #[cfg(target_os = "linux")]
            {
                app.pinch = musiton_plugin_host::pinch::Pinch::new(cc);
                tracing::info!("touchpad pinch available: {}", app.pinch.is_some());
            }
            app_profile::start_from_args(&all, app.settings.ui.timesaver);
            keymap::install(&cc.egui_ctx, &app.settings.ui.keys);
            if remote_on {
                // Automated tests click by position; no window in the way.
                app.win.start.open = false;
            }
            if remote_on || app.settings.ui.ai_control {
                match remote::Server::start(cc.egui_ctx.clone()) {
                    Ok(server) => app.remote.server = Some(server),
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
    /// Audio input and output device state.
    audio_io: app_audio::AudioIo,
    /// Dialogs and tool windows.
    win: app_menu::Windows,
    status: Option<(String, Instant)>,
    pending: Option<Pending>,
    allow_close: bool,
    title: String,
    arrange: Arrange,
    mixer: musiton_ui::mixer::Mixer,
    piano_roll: musiton_ui::piano_roll::PianoRoll,
    /// The editor of audio clips, in the same place as the piano roll.
    audio_view: musiton_ui::audio_view::AudioView,
    /// The hits of audio files.
    hits: hits::Hits,
    steps: musiton_ui::step_seq::StepSequencer,
    device_panel: musiton_ui::device_panel::DevicePanel,
    /// User presets per device type: (name, values).
    user_presets: presets::PresetMap,
    bottom_tab: BottomTab,
    score: musiton_ui::score_view::ScoreView,
    /// The lower area (editor, device, mixer …) takes the whole height.
    editor_max: bool,
    /// A text field had the keyboard in the last frame.
    was_typing: bool,
    /// The piano roll is in a window of its own.
    roll_window: bool,
    /// Bring that window to the front in the next frame.
    focus_roll_window: bool,
    /// Looper pads while the song plays.
    pads: pads::Launcher,
    assets: AssetStore,
    /// Media work running in the background.
    jobs: app_media::MediaJobs,
    /// Tempo, key, note and sound of sample files.
    samples: SampleIndex,
    /// Watches for sounds other apps send.
    inbox: Option<received::Inbox>,
    /// Two-finger zoom on the touchpad, where the window library does not report it.
    #[cfg(target_os = "linux")]
    pinch: Option<musiton_plugin_host::pinch::Pinch>,
    /// Tempo of the song's audio files, where it is clear.
    file_tempos: app_media::FileTempos,
    /// MIDI input and controller learning.
    midi: app_midi::MidiState,
    /// Takes being recorded or finished.
    rec: app_engine::Recording,
    /// Automation targets per track, built for (document revision, plugin count).
    auto_targets: Option<AutoTargetCache>,
    /// Ableton Link session (builds with `--features link`).
    #[cfg(feature = "link")]
    link: Option<link::LinkSync>,
    /// The video window.
    video: video_view::VideoView,
    /// Installed plugins and the open song's plugin instances.
    plugins: app_plugins::PluginState,
    /// The running export and MCP renders waiting for it.
    export: app_export::Exports,
    /// A track being frozen or bounced.
    freeze: Option<app_freeze::FreezeJob>,
    graph: GraphState,
    browser: Browser,
    /// Whether the sound packs are made and current (checked once, `None` = not yet).
    sound_packs_ok: Option<bool>,
    /// Control moves being recorded into automation lanes.
    auto_rec: auto_record::AutoRecorder,
    /// Control moves made while playing without recording.
    capture: auto_record::Capture,
    /// Offered after a crash (one at a time).
    recovery: Vec<session::Recovery>,
    /// An error to show in a dialog.
    error: Option<String>,
    /// Set after an internal error: the UI only shows the error dialog.
    broken: bool,
    /// The control port for automated tests and AI control.
    remote: app_remote::RemoteState,
    /// This session's crash-detection lock.
    session: Option<session::SessionLock>,
    /// Where the autosave of an unsaved song of this window goes.
    unsaved_dir: Option<PathBuf>,
    /// The profile recording the UI thread is registered for (see `profile::sync_thread`).
    profiled: u64,
    /// Transport state of the previous frame.
    was_playing: bool,
}

/// Installed plugins as choices for the browser and the device panel menus, with Musiton's
/// presets for them that fit `genre`.
fn plugin_choices(
    plugins: &[musiton_plugin_host::PluginInfo],
    genre: Option<&str>,
) -> Vec<musiton_ui::device_panel::PluginChoice> {
    plugins
        .iter()
        .map(|p| musiton_ui::device_panel::PluginChoice {
            label: format!("{} ({})", p.name, p.format.name()),
            vendor: p.vendor.clone(),
            instrument: p.instrument,
            kind: app_plugin_remote::plugin_kind(p),
            presets: musiton_devices::plugin_presets::plugin_presets(&p.id)
                .iter()
                .filter(|x| genre.is_none_or(|g| x.has_genre(g)))
                .map(|x| (x.name, x.about))
                .collect(),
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
            group: t.group.name(),
            params: t.params,
            uses_samples: t.type_id == musiton_devices::CONVOLUTION,
            own_sound: t.type_id == musiton_devices::CONVOLUTION,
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
            pads: None,
            layers: None,
            quick: &[],
        })
        .collect()
}

/// The synthesized sound of drum rack pad `key` (`None` for a sample pad).
fn rack_sound(d: &musiton_project::DeviceSlot, key: u8) -> Option<&'static str> {
    use musiton_devices::drum_rack::{id, pad_of, sound, PARAMS, SOUNDS};
    let sound_id = id::pad(pad_of(key)?, id::SOUND);
    let default = PARAMS.get(sound_id as usize)?.default;
    let v = d.param(sound_id).unwrap_or(default).round().max(0.0) as usize;
    (v != usize::from(sound::SAMPLE))
        .then(|| SOUNDS.get(v).copied())
        .flatten()
}

/// Where the drum rack keeps its pads, for the device panel and the MCP `set_instrument`.
fn drum_rack_layout() -> musiton_ui::drum_rack::PadLayout {
    use musiton_devices::drum_rack::{id, sound, FIRST_KEY, PADS};
    musiton_ui::drum_rack::PadLayout {
        first_key: FIRST_KEY,
        count: PADS as u8,
        fields: id::FIELDS,
        sound_sample: f32::from(sound::SAMPLE),
    }
}

/// MIDI effect types for the device panel and the browser: factory presets, then the
/// user's.
fn midi_effect_types(user: &presets::PresetMap) -> Vec<musiton_ui::device_panel::DeviceType> {
    musiton_devices::MIDI_EFFECTS
        .iter()
        .map(|t| musiton_ui::device_panel::DeviceType {
            type_id: t.type_id,
            name: t.name,
            group: "",
            params: t.params,
            uses_samples: false,
            own_sound: false,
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
            sidechain_param: None,
            pads: None,
            layers: None,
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
    /// When building it failed last, and why; tried again a little later.
    failed: Option<(Instant, String)>,
    info: engine_graph::GraphInfo,
    /// Parameter values already sent to the engine.
    sent: std::collections::HashMap<engine_graph::ParamKey, f32>,
    /// What the values were last compared from (revision, live track);
    /// `None` forces the next comparison.
    params_from: Option<(u64, Option<musiton_core::ids::TrackId>)>,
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
    Score,
}

impl App {
    fn new(open: Option<PathBuf>) -> Self {
        let settings_path = Settings::default_path();
        let settings = settings_path
            .as_deref()
            .map(Settings::load_from)
            .unwrap_or_default();
        let count_in_bars = settings.ui.count_in_bars;
        let first_song = Document::untitled(settings.new_song.project());
        let export_dialog = export_dialog::ExportDialog::with_choices(&settings.export);
        let mut app = Self {
            settings,
            settings_path,
            doc: first_song,
            output: None,
            sync: EngineSync::default(),
            transport: Transport::with_count_in(count_in_bars),
            audio_io: app_audio::AudioIo::default(),
            win: app_menu::Windows {
                export_dialog,
                ..Default::default()
            },
            status: None,
            pending: None,
            allow_close: false,
            title: String::new(),
            arrange: Arrange::new(),
            mixer: musiton_ui::mixer::Mixer::default(),
            piano_roll: musiton_ui::piano_roll::PianoRoll::default(),
            audio_view: Default::default(),
            hits: Default::default(),
            steps: musiton_ui::step_seq::StepSequencer::default(),
            device_panel: musiton_ui::device_panel::DevicePanel::default(),
            user_presets: presets::load_all(),
            bottom_tab: BottomTab::default(),
            score: Default::default(),
            editor_max: false,
            was_typing: false,
            roll_window: false,
            focus_roll_window: false,
            pads: pads::Launcher::new(),
            assets: AssetStore::default(),
            jobs: app_media::MediaJobs::default(),
            inbox: None,
            #[cfg(target_os = "linux")]
            pinch: None,
            samples: SampleIndex::new(
                Settings::data_dir().map(|d| d.join("analysis").join("samples.json")),
            ),
            file_tempos: app_media::FileTempos::default(),
            midi: app_midi::MidiState::default(),
            rec: app_engine::Recording::default(),
            auto_targets: None,
            #[cfg(feature = "link")]
            link: None,
            video: video_view::VideoView::default(),
            plugins: app_plugins::PluginState::new(
                Settings::data_dir().map(|d| d.join("plugins.json")),
            ),
            export: app_export::Exports::default(),
            freeze: None,
            graph: GraphState::default(),
            browser: Browser::new(),
            sound_packs_ok: None,
            auto_rec: auto_record::AutoRecorder::default(),
            capture: auto_record::Capture::default(),
            recovery: Vec::new(),
            error: None,
            broken: false,
            remote: app_remote::RemoteState::default(),
            session: None,
            unsaved_dir: None,
            profiled: 0,
            was_playing: false,
        };
        app.show_view(&app.settings.view.clone());
        app.arrange.instrument_names = musiton_devices::INSTRUMENTS
            .iter()
            .map(|t| (t.type_id, t.name))
            .collect();
        app.piano_roll.grooves.clone_from(&app.settings.grooves);
        if let Some(dir) = app.settings.browser_dir.take() {
            if !app.settings.browser_places.contains(&dir) {
                app.settings.browser_places.push(dir);
            }
            app.save_settings();
        }
        let mut crashed = false;
        if let Some(dir) = Settings::data_dir() {
            let autosave_for = |p: Option<&Path>, unsaved: &Path| {
                let doc = Document::with_path(p.map(Path::to_path_buf));
                doc.autosave_path(Some(unsaved))
            };
            (app.recovery, crashed) = session::find_recoveries(&dir, &autosave_for);
            let id = session::new_id();
            app.session = session::SessionLock::acquire(&dir, &id);
            app.unsaved_dir = Some(session::unsaved_dir(&dir, &id));
        }
        app.restart_audio();
        // New or updated plugins are found in the background at every start.
        // Plugins installed through Options → Plugin downloads.
        app.plugins.installed.extra_dirs = Settings::data_dir()
            .map(|d| vec![plugin_downloads::root(&d)])
            .unwrap_or_default();
        app.plugins.set.add_dirs(&app.plugins.installed.extra_dirs);
        app.plugins.installed.scan(false);
        app.win.updater.check(false);
        let at_start = app.settings.ui.at_start;
        // After a crash the start window comes instead of the last song, which may be what
        // failed: it must not be opened again and again.
        let last = (at_start == AtStart::LastSong && !crashed)
            .then(|| app.settings.recent_projects.iter().find(|p| p.is_file()))
            .flatten()
            .cloned();
        app.win.start.open = open.is_none()
            && (at_start == AtStart::Window || (at_start == AtStart::LastSong && last.is_none()));
        if let Some(path) = open.or(last) {
            app.open_path(&path);
        }
        app
    }

    fn set_status(&mut self, msg: impl Into<String>) {
        self.status = Some((msg.into(), Instant::now()));
    }

    /// Shows the arrangement as `v` says.
    fn show_view(&mut self, v: &settings::ViewSettings) {
        let a = &mut self.arrange;
        (a.snap, a.follow, a.smooth_follow) = (v.snap, v.follow, v.smooth_follow);
        (a.show_tempo, a.show_chords, a.show_takes) = (v.tempo, v.chords, v.takes);
    }

    /// Keeps how the arrangement is shown for the next start.
    fn keep_view(&mut self) {
        let a = &self.arrange;
        let view = settings::ViewSettings {
            snap: a.snap,
            follow: a.follow,
            smooth_follow: a.smooth_follow,
            tempo: a.show_tempo,
            chords: a.show_chords,
            takes: a.show_takes,
        };
        if view != self.settings.view {
            self.settings.view = view;
            self.save_settings();
        }
    }

    fn save_settings(&mut self) {
        if let Some(path) = &self.settings_path {
            if let Err(e) = self.settings.save_to(path) {
                tracing::error!("saving settings failed: {e}");
            }
        }
    }

    // ---- audio -------------------------------------------------------------------------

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
            .filter(|d| !matches!(d.type_id(), "eq" | app_analyzer::ANALYZER))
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
        self.jobs.audition = Some(rx);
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
        self.jobs.audition = None;
        if let Some((_, e)) = &mut self.output {
            e.send(musiton_engine::EngineCommand::Audition(None));
        }
    }

    /// Hands a preview that finished reading to the engine.
    fn poll_preview(&mut self) {
        let Some(rx) = &self.jobs.audition else {
            return;
        };
        match rx.try_recv() {
            Ok(a) => {
                self.jobs.audition = None;
                if let Some((_, e)) = &mut self.output {
                    e.send(musiton_engine::EngineCommand::Audition(Some(a)));
                }
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.jobs.audition = None,
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }

    /// Puts an instrument, MIDI effect or effect from the browser on `track` (see
    /// [`drop_device_edit`]).
    fn drop_device(
        &mut self,
        track: Option<musiton_core::ids::TrackId>,
        drop: musiton_ui::DeviceDrop,
    ) {
        use musiton_project::Edit;
        let (edit, device) = device_edits::drop_device_edit(&mut self.doc.project, track, &drop);
        let new_track = match &edit {
            Edit::AddTrack { track: Some(t), .. } => Some(t.id),
            _ => None,
        };
        match self.doc.perform(edit, false) {
            Ok(()) => {
                let presets = musiton_devices::plugin_presets::plugin_presets(drop.slot.type_id());
                let preset = presets.iter().find(|p| Some(p.name) == drop.plugin_preset);
                if let Some(p) = preset {
                    self.plugins.set.start_with(device, p);
                }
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
            self.plugins.set.copy_state(from, to);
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
        if src.is_midi_effect(device) {
            let Some(edit) = device_edits::move_midi_effect_edit(p, from, device, to) else {
                self.set_status("MIDI effects only go to instrument tracks");
                return;
            };
            match self.doc.perform(edit, false) {
                Ok(()) => self.set_status("MIDI effect moved"),
                Err(e) => self.set_status(format!("Moving the MIDI effect failed: {e}")),
            }
            return;
        }
        let mut src_devices = src.devices.clone();
        let Some(i) = src_devices.iter().position(|d| d.id == device) else {
            return;
        };
        // The instrument of an instrument track stays where it is.
        if i == 0 && src.kind == musiton_project::TrackKind::Instrument {
            return;
        }
        let moved = musiton_project::parallel::take_device(&mut src_devices, device);
        let mut dst_devices = dst.devices.clone();
        if dst.kind == musiton_project::TrackKind::Instrument && dst_devices.is_empty() {
            let id = musiton_core::ids::DeviceId(p.alloc_id());
            dst_devices.push(musiton_project::DeviceSlot::builtin(
                id,
                musiton_devices::POLYSYNTH,
            ));
        }
        let ids: Vec<_> = moved.iter().map(|d| d.id).collect();
        dst_devices.extend(moved);
        let mut edits = musiton_project::references::carry_controls_edits(p, from, to, &ids);
        edits.extend([
            musiton_project::Edit::SetDevices {
                track: from,
                devices: src_devices,
            },
            musiton_project::Edit::SetDevices {
                track: to,
                devices: dst_devices,
            },
        ]);
        match self.doc.perform(musiton_project::Edit::Batch(edits), false) {
            Ok(()) => self.set_status("Effect moved"),
            Err(e) => self.set_status(format!("Moving the effect failed: {e}")),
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

    /// The genre whose sounds the menus show (`None`: all sounds).
    fn shown_genre(&self) -> Option<&str> {
        (!self.transport.show_all)
            .then_some(self.doc.project.genre.as_deref())
            .flatten()
    }

    /// Device types for the device panel (built-ins with factory + user presets).
    /// With a genre set (and "Show all" off) only the genre's instruments are listed and
    /// only its factory presets shown; user presets always are.
    fn device_types(&self) -> Vec<musiton_ui::device_panel::DeviceType> {
        let genre = self.shown_genre().and_then(musiton_devices::genres::genre);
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
                let granular = t.type_id == musiton_devices::GRANULAR;
                musiton_ui::device_panel::DeviceType {
                    type_id: t.type_id,
                    name: t.name,
                    group: "",
                    params: t.params,
                    uses_samples: t.uses_samples || granular,
                    own_sound: granular,
                    listed: genre.is_none_or(|g| g.has_instrument(t.type_id)),
                    sfz: t.type_id == musiton_devices::SFZ,
                    presets,
                    drum_param: sampler.then_some(musiton_devices::sampler::id::DRUM),
                    root_param: musiton_devices::root_param(t.type_id),
                    sidechain_param: None,
                    pads: (t.type_id == musiton_devices::DRUM_RACK).then(drum_rack_layout),
                    layers: (t.type_id == musiton_devices::MORPH)
                        .then_some(musiton_devices::morph::LAYER as u64),
                    quick: if t.type_id == musiton_devices::POLYSYNTH {
                        musiton_devices::polysynth::QUICK
                    } else {
                        &[]
                    },
                }
            })
            .collect()
    }

    /// Turns finished recording takes into clips. A new take mutes the clips it covers.
    fn finish_recordings(&mut self) {
        let mut takes = Vec::new();
        for w in &self.rec.writers {
            takes.extend(w.poll());
        }
        self.rec.writers.retain(|w| !w.finished());
        if self.rec.retry.is_some() {
            self.discard_takes(takes);
            return;
        }
        let latency = self.record_latency();
        for take in takes {
            let take = match take {
                Ok(t) => t,
                Err(e) => {
                    self.error = Some(format!("Recording failed: {e}"));
                    continue;
                }
            };
            let track = musiton_core::ids::TrackId(take.key);
            let p = &mut self.doc.project;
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
            // Its track was deleted or frozen meanwhile: the take gets a new one.
            let track = match p.track(track).filter(|t| t.frozen.is_none()) {
                Some(t) => t.id,
                None => {
                    let index = p.tracks.len();
                    let kind = musiton_project::TrackKind::Audio;
                    let new = musiton_ui::arrange::new_track(p, "Recording".into(), kind, index);
                    let id = new.id;
                    edits.push(musiton_project::Edit::AddTrack {
                        index,
                        track: Some(new),
                    });
                    id
                }
            };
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
                Ok(()) => match take.problem {
                    None => self.set_status(format!("Recorded {}", take.file_name)),
                    Some(e) => {
                        self.error = Some(format!(
                            "The end of the recording {} could not be written: {e}\n\nWhat was saved is in the song, but the last part may be missing. Is the disk full?",
                            take.file_name
                        ));
                    }
                },
                Err(e) => {
                    self.error = Some(format!(
                        "The recording could not be put into the song: {e}\n\nIt is kept as audio/{} in the song's folder.",
                        take.file_name
                    ));
                }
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
        let Some(start) = self.rec.retry else {
            return;
        };
        let Some((_, engine)) = &mut self.output else {
            self.rec.retry = None;
            return;
        };
        let shared = engine.shared();
        // Wait until the stopped take has been written and handed over (the disk threads
        // keep running while tracks stay armed, so do not wait for them to end).
        if shared.recording() || shared.playing() || !self.rec.writers.iter().all(|w| w.settled()) {
            return;
        }
        let late: Vec<_> = self.rec.writers.iter().flat_map(|w| w.poll()).collect();
        self.discard_takes(late);
        let Some((_, engine)) = &mut self.output else {
            return;
        };
        self.rec.retry = None;
        self.rec.midi.clear();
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
        let leaves = matches!(
            action,
            Pending::New | Pending::Template(_) | Pending::Open(_)
        );
        if leaves && self.takes_busy() {
            self.set_status("Stop recording first: the takes belong to this song");
            return;
        }
        match action {
            Pending::New => {
                self.stop_and_rewind();
                self.doc = Document::untitled(self.settings.new_song.project());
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
                if let Some(ready) = self.win.updater.ready.take() {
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
                self.browser.show_sounds(&mut self.samples);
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
                if !self.doc.repaired.is_empty() {
                    self.error = Some(format!(
                        "The song file was damaged and has been repaired:\n{}\n\nListen whether everything is right, then save. The old file is kept beside it with \"(before repair)\" in its name.",
                        self.doc.repaired.join("\n")
                    ));
                }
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
        if let Some(wait) = self.files_on_the_way() {
            self.set_status(wait);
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
        let old_dir = self.doc.dir().map(Path::to_path_buf);
        match self.doc.save_to(path) {
            Ok(()) => {
                if old_dir.as_deref() != self.doc.dir() {
                    // Armed tracks record into the new folder from now on.
                    self.graph.structure = None;
                    self.graph.revision = None;
                }
                if let Some(dir) = plugin_set::states_dir(path) {
                    if let Err(e) = self.plugins.set.save_states(&self.doc.project, &dir) {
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
        if !self.win.history {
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
        self.win.history = open;
        if let Some(steps) = jump {
            if let Err(e) = self.doc.jump_to(steps) {
                self.win.notices.error(format!("Going back failed: {e}"));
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
        let pressed = |command| keymap::pressed(ctx, command);
        if pressed(Command::SaveAs) {
            self.save_as();
        } else if pressed(Command::Save) {
            self.save();
        }
        if pressed(Command::Redo) {
            self.redo();
        } else if pressed(Command::Undo) {
            self.undo();
        }
        if pressed(Command::New) {
            self.request(Pending::New);
        }
        if pressed(Command::Open) {
            self.request(Pending::Open(None));
        }
    }

    /// Help → Keyboard shortcuts: the set of keys and the user's own ones.
    fn shortcuts_window(&mut self, ctx: &egui::Context) {
        if !self.win.shortcuts {
            self.win.shortcut_editor.stop();
            return;
        }
        let mut keys = self.settings.ui.keys.clone();
        let editor = &mut self.win.shortcut_editor;
        egui::Window::new("Keyboard shortcuts")
            .open(&mut self.win.shortcuts)
            .collapsible(false)
            .default_size([620.0, 560.0])
            .show(ctx, |ui| editor.ui(ui, &mut keys));
        if keys != self.settings.ui.keys {
            keymap::install(ctx, &keys);
            self.settings.ui.keys = keys;
            self.save_settings();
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
            Action::Press(command) => {
                keymap::run(ctx, command);
                return;
            }
            Action::App(c) => c,
        };
        match command {
            C::ExportAudio => self.win.export_dialog.open = true,
            C::ImportMidi => self.import_midi(),
            C::ExportMidi => self.export_midi(),
            C::ImportVideo => self.import_video(),
            C::ShowVideo => self.video.open = true,
            C::CaptureAutomation => self.capture_automation(),
            C::Settings => self.win.settings_dialog.open = true,
            C::AudioSettings => self.win.audio_dialog.open(&self.settings.audio),
            C::Plugins => self.plugins.installed.open = true,
            C::Theme(theme) => {
                self.settings.ui.theme = theme;
                self.save_settings();
            }
            C::Demo => self.open_demo(),
            C::Template(i) => self.request(Pending::Template(i)),
            C::Shortcuts => self.win.shortcuts = true,
            C::SongNotes => self.win.song_notes.open = true,
            C::Load => self.win.load.show(),
            C::LearningBook => self.win.learning_book.open = true,
            C::Freeze | C::Bounce => match self.arrange.selected {
                Some(track) => {
                    let selected = self.doc.project.track(track);
                    let frozen = selected.is_some_and(|t| t.frozen.is_some());
                    if command == C::Freeze && frozen {
                        if let Err(e) = self.unfreeze_track(track) {
                            self.set_status(e);
                        }
                    } else {
                        self.freeze_track(track, command == C::Bounce);
                    }
                }
                None => self.set_status("Select a track first."),
            },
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
                UiAction::RestartPlugin(device) => self.plugins.set.restart(device),
                UiAction::SetPluginSandbox { device, on } => self.set_plugin_sandbox(device, on),
                UiAction::PreviewNote { on, key } => {
                    if let Some((_, e)) = &mut self.output {
                        e.send(musiton_engine::EngineCommand::PreviewNote {
                            on,
                            key,
                            vel: musiton_app::capture::CLICKED,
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
                UiAction::NewMidiEffects { track, mut devices } => {
                    let existing: Vec<_> = self
                        .doc
                        .project
                        .track(track)
                        .map(|t| t.midi_effects.iter().map(|d| d.id).collect())
                        .unwrap_or_default();
                    for d in &mut devices {
                        if !existing.contains(&d.id) {
                            d.id = musiton_core::ids::DeviceId(self.doc.project.alloc_id());
                            device_edits::follow_song_key(&self.doc.project, d);
                        }
                    }
                    let edit = musiton_project::Edit::SetMidiEffects { track, devices };
                    if let Err(e) = self.doc.perform(edit, false) {
                        self.set_status(format!("Edit failed: {e}"));
                    }
                }
                UiAction::DuplicateTrack(track) => self.duplicate_track(track),
                UiAction::Freeze(track) => self.freeze_track(track, false),
                UiAction::Bounce(track) => self.freeze_track(track, true),
                UiAction::Unfreeze(track) => {
                    if let Err(e) = self.unfreeze_track(track) {
                        self.set_status(e);
                    }
                }
                UiAction::ReverseClip { track, clip } => self.reverse_clip(track, clip),
                UiAction::MelodyToNotes { track, clip, bends } => {
                    match self.melody_to_notes(track, clip, bends) {
                        Ok((track, _)) => self.open_first_clip(track),
                        Err(e) => self.set_status(e),
                    }
                }
                UiAction::SliceClip { track, clip, to } => match self.slice_clip(track, clip, to) {
                    Ok((track, _)) => self.open_first_clip(track),
                    Err(e) => self.set_status(e),
                },
                UiAction::ConsolidateAudio { track, clips } => {
                    self.consolidate_audio(track, &clips);
                }
                UiAction::DropDevice { track, drop } => self.drop_device(track, drop),
                UiAction::LoadSample { track, key } => self.load_sample(track, key),
                UiAction::LoadRoom { track, device } => self.load_room(track, device),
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
                    self.midi.learn = Some((track, device, param));
                    self.set_status(if self.midi.port.is_some() {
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
                UiAction::OpenEditor { track, clip, full } => {
                    self.piano_roll.open(track, clip);
                    self.arrange.selected = Some(track);
                    // Audio clips open in the editor, but a single click does not leave
                    // the mixer or the devices for it. Drum tracks open in the step
                    // sequencer; others in the piano roll, unless the step sequencer is
                    // already showing.
                    if self.edited_audio().is_some() {
                        let notes = [BottomTab::Editor, BottomTab::Steps];
                        if full || notes.contains(&self.bottom_tab) {
                            self.bottom_tab = BottomTab::Editor;
                        }
                        self.focus_roll_window |= self.roll_window && full;
                    } else if self.drum_pads(track).is_some() {
                        self.bottom_tab = BottomTab::Steps;
                    } else if self.roll_window {
                        self.focus_roll_window = true;
                    } else if self.bottom_tab != BottomTab::Steps {
                        self.bottom_tab = BottomTab::Editor;
                        self.editor_max |= full;
                    }
                }
                UiAction::ChangeKeys(keys) => self.change_keys(keys),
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

    /// Drum pads (key, name) of `track` when its instrument is a sampler in drum mode or a
    /// drum rack.
    fn drum_pads(&self, track: musiton_core::ids::TrackId) -> Option<Vec<(u8, String)>> {
        let t = self.doc.project.track(track)?;
        let d = t.devices.first()?;
        let rack = d.type_id() == musiton_devices::DRUM_RACK;
        let drum = d.type_id() == musiton_devices::SAMPLER
            && d.param(musiton_devices::sampler::id::DRUM).unwrap_or(0.0) > 0.5;
        if !drum && !rack {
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
                    // A rack pad plays its file only while its sound is "Sample".
                    let label = if rack {
                        rack_sound(d, key).map(str::to_owned).or(sample)
                    } else {
                        sample
                    };
                    (key, label.map_or(name.clone(), |s| format!("{name} {s}")))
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
            ui.selectable_value(&mut self.bottom_tab, BottomTab::Score, "Score")
                .on_hover_text("The selected instrument track as sheet music, to print or save");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let max = self.editor_max;
                if ui
                    .button(if max { "Show song" } else { "Full height" })
                    .on_hover_text(if max {
                        "Show the song's tracks above again (Esc)"
                    } else {
                        "Give this area the whole height (the tracks are hidden)"
                    })
                    .clicked()
                {
                    self.editor_max = !max;
                }
                if self.bottom_tab == BottomTab::Editor {
                    let label = if self.roll_window {
                        "Back into this window"
                    } else {
                        "Own window"
                    };
                    if ui
                        .button(label)
                        .on_hover_text(
                            "The piano roll in a window of its own, e.g. on a second screen",
                        )
                        .clicked()
                    {
                        self.roll_window = !self.roll_window;
                        self.editor_max = false;
                    }
                }
                let hidden = self.settings.ui.hide_browser;
                if ui
                    .button(if hidden {
                        "Show browser"
                    } else {
                        "Hide browser"
                    })
                    .on_hover_text("The browser on the left (sounds, instruments, effects, files)")
                    .clicked()
                {
                    self.settings.ui.hide_browser = !hidden;
                    self.save_settings();
                }
            });
        });
        ui.separator();
        match self.bottom_tab {
            BottomTab::Editor if self.roll_window => {
                ui.weak("The piano roll is in its own window.");
                Vec::new()
            }
            BottomTab::Editor => self.piano_roll_ui(ui),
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
                let mut actions = Vec::new();
                self.frozen_bar(ui, clip.map(|(t, _)| t), &mut actions);
                actions.extend(self.steps.ui(ui, &self.doc.project, &input));
                actions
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
                let midi_effects = midi_effect_types(&self.user_presets);
                let eq_views = self.eq_views();
                let spectra = self.spectra();
                let analyzers = self.analyzer_frames();
                let plugin_choices =
                    plugin_choices(&self.plugins.installed.cache.plugins, self.shown_genre());
                let plugin_set = &self.plugins.set;
                let plugin_view = |id| plugin_set.view(id);
                let plugin_problem = |id| plugin_set.problem(id);
                let chains = self.chain_choices();
                let input = musiton_ui::device_panel::PanelInput {
                    song: self.doc.serial,
                    history_moves: self.doc.history_moves,
                    track: self.arrange.selected,
                    instruments: &types,
                    effects: &effects,
                    midi_effects: &midi_effects,
                    chains: &chains,
                    asset_name: &name,
                    eq_views: &eq_views,
                    spectra: &spectra,
                    analyzers: &analyzers,
                    playhead: self.playhead().0,
                    plugins: &plugin_choices,
                    plugin_view: &plugin_view,
                    plugin_problem: &plugin_problem,
                };
                let project = &self.doc.project;
                let mut actions = Vec::new();
                let frozen = self.frozen_bar(ui, self.arrange.selected, &mut actions);
                let panel = egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.add_enabled_ui(!frozen, |ui| self.device_panel.ui(ui, project, &input))
                        .inner
                });
                actions.extend(panel.inner);
                actions
            }
            BottomTab::Score => self.score_panel(ui),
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
                self.mixer.selected = self.arrange.selected;
                self.mixer.input_channels = self
                    .audio_io
                    .input
                    .as_ref()
                    .map_or(0, |i| usize::from(i.channels));
                self.mixer.ui(ui, &self.doc.project, &levels)
            }
        }
    }

    /// Shows the first clip of a new `track` in the editor.
    fn open_first_clip(&mut self, track: musiton_core::ids::TrackId) {
        let clips = self.doc.project.track(track).map(|t| &t.clips);
        if let Some(clip) = clips.and_then(|c| c.first()).map(|c| c.id()) {
            let full = false;
            self.apply_actions(vec![UiAction::OpenEditor { track, clip, full }]);
        }
    }

    /// The audio clip open in the editor, if it is one.
    fn edited_audio(&self) -> Option<(musiton_core::ids::TrackId, musiton_project::AudioClip)> {
        let (track, id) = self.piano_roll.clip?;
        let clips = &self.doc.project.track(track)?.clips;
        match clips.iter().find(|c| c.id() == id)? {
            musiton_project::Clip::Audio(a) => Some((track, a.clone())),
            musiton_project::Clip::Midi(_) => None,
        }
    }

    /// The piano roll (or the editor of an audio clip) with the song position.
    fn piano_roll_ui(&mut self, ui: &mut egui::Ui) -> Vec<UiAction> {
        let (playhead, playing) = self.playhead();
        self.piano_roll.playhead = playhead;
        if playing {
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }
        let mut actions = Vec::new();
        let track = self.piano_roll.clip.map(|(t, _)| t);
        self.frozen_bar(ui, track, &mut actions);
        if let Some((track, a)) = self.edited_audio() {
            let input = musiton_ui::audio_view::AudioInput {
                clip: (track, a.id),
                hits: self
                    .hits
                    .of(a.asset, self.doc.serial, &self.assets, ui.ctx()),
                peaks: self.assets.peaks().get(&a.asset).map(|p| &**p),
                playhead,
            };
            actions.extend(self.audio_view.ui(ui, &self.doc.project, &input));
            return actions;
        }
        actions.extend(self.piano_roll.ui(ui, &self.doc.project));
        if self.piano_roll.grooves != self.settings.grooves {
            self.settings.grooves.clone_from(&self.piano_roll.grooves);
            self.save_settings();
        }
        actions
    }

    /// The piano roll's own window, while it has one.
    fn roll_window(&mut self, ctx: &egui::Context) {
        if !self.roll_window {
            return;
        }
        let id = egui::ViewportId::from_hash_of("piano_roll");
        let track = self
            .piano_roll
            .clip
            .and_then(|(t, _)| self.doc.project.track(t));
        let title = track.map_or("Piano roll".to_owned(), |t| {
            format!("{} — Piano roll", t.name)
        });
        let window = egui::ViewportBuilder::default()
            .with_title(format!("{title} — {APP_NAME}"))
            .with_inner_size([1100.0, 640.0]);
        if std::mem::take(&mut self.focus_roll_window) {
            ctx.send_viewport_cmd_to(id, egui::ViewportCommand::Focus);
        }
        let system_frame = self.settings.ui.system_frame;
        let actions =
            musiton_ui::window_bar::own_window(ctx, id, window, &title, system_frame, |ui| {
                let ctx = ui.ctx().clone();
                if ctx.input(|i| i.viewport().close_requested()) {
                    self.roll_window = false;
                }
                // Saving, undo and Space work here as in the main window.
                if self.pending.is_none() && !musiton_ui::text_input_focused(&ctx) {
                    self.shortcuts(&ctx);
                    if keymap::pressed(&ctx, Command::Play) {
                        self.transport.toggle_play = true;
                    }
                }
                self.piano_roll_ui(ui)
            });
        self.apply_actions(actions);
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
        #[cfg(target_os = "linux")]
        if let Some(pinch) = &mut self.pinch {
            musiton_ui::view::set_pinch(&ctx, pinch.take());
            if pinch.active() {
                ctx.request_repaint();
            }
        }

        self.close_and_shortcuts(&ctx);

        let card = musiton_ui::look::card(ui.style());
        let bare = musiton_ui::look::bare(ui.style());
        // The gaps between the areas show the background.
        ui.painter().rect_filled(ui.max_rect(), 0.0, bare.fill);
        egui::Panel::top("menu")
            .frame(bare)
            .show_separator_line(false)
            .show(ui, |ui| self.menu_bar(ui));
        self.transport_panel(ui);
        egui::Panel::bottom("status")
            .frame(bare)
            .show_separator_line(false)
            .show(ui, |ui| self.status_bar(ui));
        self.roll_window(&ctx);
        let mut bottom_actions = Vec::new();
        if self.editor_max
            && !egui::Popup::is_any_open(&ctx)
            && !keymap::choosing(&ctx)
            // Esc has already taken the keyboard from a field by now.
            && !std::mem::take(&mut self.was_typing)
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.editor_max = false;
        }
        if self.editor_max {
            if !self.settings.ui.hide_browser {
                egui::Panel::left("browser")
                    .frame(card)
                    .show_separator_line(false)
                    .resizable(true)
                    .default_size(300.0)
                    .min_size(120.0)
                    .show(ui, |ui| self.browser_panel(ui));
            }
            egui::CentralPanel::default().frame(card).show(ui, |ui| {
                bottom_actions = self.bottom_panel(ui);
            });
            self.apply_actions(bottom_actions);
            self.after_frame(&ctx);
            return;
        }
        egui::Panel::bottom("bottom")
            .frame(card)
            .show_separator_line(false)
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
        if !self.settings.ui.hide_browser {
            egui::Panel::left("browser")
                .frame(card)
                .show_separator_line(false)
                .resizable(true)
                .default_size(300.0)
                .min_size(120.0)
                .show(ui, |ui| self.browser_panel(ui));
        }
        let (playhead, playing) = self.playhead();
        let mut actions = Vec::new();
        self.refresh_auto_targets();
        let auto_targets = self.auto_targets.take().unwrap_or_default();
        egui::CentralPanel::default().frame(card).show(ui, |ui| {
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
                file_tempo: &self.file_tempos.known,
            };
            actions = self.arrange.ui(ui, &mut self.doc.project, &input);
        });
        self.auto_targets = Some(auto_targets);
        self.apply_actions(actions);
        self.apply_actions(bottom_actions);
        self.after_frame(&ctx);
    }

    /// The work after drawing a frame: background jobs, engine sync, autosave, title.
    fn after_frame(&mut self, ctx: &egui::Context) {
        self.was_typing = musiton_ui::text_input_focused(ctx);
        self.poll_background(ctx);
        if let Some((_, engine)) = &self.output {
            if engine.backlog().0 > 0 {
                // Waiting commands go out with the next frame: keep frames coming.
                ctx.request_repaint_after(Duration::from_millis(10));
            }
        }
        self.windows_ui(ctx);

        if let Some((_, engine)) = &mut self.output {
            self.sync.sync(&self.doc.project, engine);
            self.sync.sync_prefs(self.settings.sound.engine(), engine);
        }
        self.autosave();
        self.update_title(ctx);
    }

    /// Handles a close request and, unless a question is open, the command search and shortcuts.
    fn close_and_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close {
            if self.doc.is_dirty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.pending = Some(Pending::Quit);
            } else {
                self.allow_close = true;
            }
        }
        if self.pending.is_none() {
            if let Some(action) = self.win.command_search.show(ctx) {
                self.run_command(ctx, action);
            }
            self.shortcuts(ctx);
        }
    }

    /// The transport bar and what it changed.
    fn transport_panel(&mut self, ui: &mut egui::Ui) {
        let mut out = transport::TransportOutput::default();
        let card = musiton_ui::look::card(ui.style());
        let row = egui::Panel::top("transport")
            .frame(card)
            .show_separator_line(false);
        row.show(ui, |ui| {
            let engine = self.output.as_mut().map(|(_, e)| e);
            self.transport.on_stop = self.settings.ui.on_stop;
            self.transport.can_capture = self.midi.capture.has_notes();
            out = self.transport.ui(ui, &mut self.doc.project, engine);
        });
        if let Some(keys) = out.keys.take() {
            self.change_keys(keys);
        }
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
            self.rec.retry = Some(start);
        }
        if out.capture {
            self.capture_played();
        }
    }

    /// The file and device browser on the left.
    fn browser_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Sounds for");
            let project = &mut self.doc.project;
            if transport::genre_ui(ui, project, &mut self.transport.show_all) {
                self.doc.settings_changed();
            }
        });
        let instruments = self.device_types();
        let effects = effect_types(&self.user_presets);
        let midi_effects = midi_effect_types(&self.user_presets);
        let plugins = plugin_choices(&self.plugins.installed.cache.plugins, self.shown_genre());
        let data = Settings::data_dir();
        let sounds_ok = self.sound_packs_ok.get_or_insert_with(|| {
            Settings::data_dir().is_some_and(|d| sound_packs::is_current(&d))
        });
        let input = BrowserInput {
            instruments: &instruments,
            effects: &effects,
            midi_effects: &midi_effects,
            plugins: &plugins,
            sounds: data.as_ref().filter(|_| *sounds_ok).map(|d| {
                sound_packs::genre_dir(&sound_packs::root(d), self.doc.project.genre.as_deref())
            }),
            library: data.as_ref().map(|d| d.join("Library")),
            project: self.doc.dir().map(Path::to_path_buf),
            received: data.as_deref().map(received::own_dir),
            places: &self.settings.browser_places,
            all_sounds: data
                .as_ref()
                .filter(|_| *sounds_ok)
                .map(|d| sound_packs::root(d)),
        };
        match self.browser.ui(ui, &input, &mut self.samples) {
            Some(BrowserAction::PlacesChanged(places)) => {
                self.settings.browser_places = places;
                self.save_settings();
            }
            Some(BrowserAction::MakeSounds) => self.show_sounds(),
            Some(BrowserAction::Import(file)) => {
                let at = self.import_place();
                let track = self.arrange.selected.filter(|_| browser::is_sfz(&file));
                self.import(vec![file], track, at);
            }
            Some(BrowserAction::Preview(file)) => self.preview(&file),
            Some(BrowserAction::StopPreview) => self.stop_preview(),
            Some(BrowserAction::AddDevice(drop)) => {
                self.drop_device(self.arrange.selected, *drop);
            }
            None => {}
        }
    }

    /// Rebuilds the automation targets of every track when the song or the loaded plugins
    /// changed: built once per change, not every frame. The asset generation changes with
    /// every opened song (revisions restart at 0).
    fn refresh_auto_targets(&mut self) {
        let key = (
            self.doc.revision,
            self.plugins.set.count() as u64 ^ (self.assets.generation << 16),
        );
        if self.auto_targets.as_ref().map(|c| c.0) != Some(key) {
            let plugin_params = self.plugins.set.params();
            let map = self
                .doc
                .project
                .tracks
                .iter()
                .map(|t| (t.id, engine_graph::automation_targets(t, &plugin_params)))
                .collect();
            self.auto_targets = Some((key, map));
        }
    }

    /// Serves the plugins' own windows and takes over what was turned in them.
    fn poll_plugin_editors(&mut self) {
        let moves = self.plugins.set.poll();
        for (name, why) in self.plugins.set.take_stopped() {
            self.set_status(format!(
                "{name} stopped working ({why}); \"Restart plugin\" in its device brings it back"
            ));
        }
        if !moves.is_empty() {
            self.doc.settings_changed();
            self.plugins.dirty = true;
        }
        for (device, param, value) in moves {
            self.record_plugin_move(device, param, value);
        }
    }

    /// Collects finished background work and rebuilds the sound graph and automation when needed.
    fn poll_background(&mut self, ctx: &egui::Context) {
        self.finish_imports();
        self.poll_samples(ctx);
        self.poll_preview();
        self.update_conversion();
        self.midi_controls();
        self.update_song_import();
        #[cfg(feature = "link")]
        self.update_link(ctx);
        if self.jobs.song_import.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        self.update_warps();
        self.update_video(ctx);
        if self.plugins.installed.update() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if self.plugins.installed.take_changed() {
            self.plugins
                .set
                .set_installed(&self.plugins.installed.cache.plugins);
        }
        self.plugins.installed.window(ctx);
        self.check_audio();
        self.finish_recordings();
        self.finish_midi_recordings();
        self.restart_retry();
        self.update_pads();
        self.update_automation_recording(ctx);
        self.finish_sfz_loads();
        self.update_graph();
        // A new graph needs automation with its own node numbers in the same frame.
        self.sync_automation();
    }

    /// Notices, dialogs and tool windows.
    fn windows_ui(&mut self, ctx: &egui::Context) {
        self.key_question(ctx);
        match self.win.notices.show(ctx, self.settings.ui.message_time) {
            Some(notices::NoticeAction::ShowInFolder(path)) => {
                if let Err(e) = notices::show_in_folder(&path) {
                    self.win
                        .notices
                        .error(format!("Could not open the folder: {e}"));
                }
            }
            Some(notices::NoticeAction::PlaceSounds(files)) => self.place_received(files),
            // A card can outlive its song.
            Some(notices::NoticeAction::WarpClips { song, clips }) if song == self.doc.serial => {
                self.warp_to_tempo(&clips);
            }
            Some(notices::NoticeAction::SetRootKey {
                song,
                device,
                asset,
                key,
            }) if song == self.doc.serial => self.set_root_key(device, asset, key),
            Some(_) | None => {}
        }
        let mut hide = self.settings.ui.at_start != AtStart::Window;
        let (picked, hide_changed) =
            self.win
                .start
                .show(ctx, &self.settings.recent_projects, &mut hide);
        if hide_changed {
            self.settings.ui.at_start = if hide {
                AtStart::EmptySong
            } else {
                AtStart::Window
            };
            self.save_settings();
        }
        match picked {
            Some(start::StartAction::Open(path)) => self.request(Pending::Open(Some(path))),
            Some(start::StartAction::Browse) => self.request(Pending::Open(None)),
            Some(start::StartAction::New) => self.request(Pending::New),
            Some(start::StartAction::Template(i)) => self.request(Pending::Template(i)),
            Some(start::StartAction::Demo) => self.open_demo(),
            Some(start::StartAction::Book) => self.win.learning_book.open = true,
            None => {}
        }
        if self.win.updater.show(ctx) {
            self.request(Pending::Update);
            if self.allow_close {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        if self.jobs.importer.running() > 0
            || self.jobs.sfz_loader.busy()
            || self.win.updater.busy()
        {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        self.win.library.show(ctx, Settings::data_dir().as_deref());
        self.win
            .plugin_downloads
            .show(ctx, Settings::data_dir().as_deref());
        if self.win.plugin_downloads.take_rescan() {
            self.plugins.installed.scan(false);
        }
        self.shortcuts_window(ctx);

        self.history_window(ctx);
        self.song_notes_window(ctx);
        if std::mem::take(&mut self.arrange.open_load) {
            self.win.load.show();
        }
        self.load_window(ctx);
        if let Some(action) = self.win.learning_book.show(ctx) {
            self.run_command(ctx, action);
        }
        self.update_measurement();
        match self.win.audio_dialog.show(ctx) {
            Some(audio_dialog::DialogAction::Apply(new)) => self.apply_audio_settings(new),
            Some(audio_dialog::DialogAction::Measure) => {
                if let Some((_, e)) = &self.output {
                    if self.audio_io.input.is_some() {
                        e.shared().request_latency_probe();
                        self.audio_io.measuring = true;
                        self.win.audio_dialog.measure_status = "Measuring…".into();
                    } else {
                        self.win.audio_dialog.measure_status = "No input device is running.".into();
                    }
                }
            }
            Some(audio_dialog::DialogAction::Offset(ms)) => {
                self.settings.audio.record_offset_ms = ms;
                self.save_settings();
            }
            None => {}
        }
        self.export_ui(ctx);
        self.keep_view();
        self.freeze_ui(ctx);
        if let Some(scale) = settings_dialog::scale_by_keys(ctx, self.settings.ui.scale) {
            self.settings.ui.scale = scale;
            self.save_settings();
        }
        settings_dialog::apply(ctx, &self.settings);
        let full_power_works = self.audio_io.power.available();
        let dialog = &mut self.win.settings_dialog;
        match dialog.show(ctx, &self.settings, full_power_works) {
            Some(settings_dialog::SettingsAction::Changed(new)) => {
                if new.ui.system_frame != self.settings.ui.system_frame {
                    let decorated = egui::ViewportCommand::Decorations(new.ui.system_frame);
                    ctx.send_viewport_cmd(decorated);
                }
                self.settings = *new;
                self.save_settings();
            }
            Some(settings_dialog::SettingsAction::OpenAudio) => {
                self.win.audio_dialog.open(&self.settings.audio)
            }
            Some(settings_dialog::SettingsAction::OpenShortcuts) => self.win.shortcuts = true,
            None => {}
        }
        self.unsaved_dialog(ctx);
        self.relink_ui(ctx);
        self.large_sfz_ui(ctx);
        self.versions_ui(ctx);
        self.controller_window(ctx);
    }

    /// Autosaves the song (and plugin settings on their own) when due.
    fn autosave(&mut self) {
        let interval = Duration::from_secs(u64::from(self.settings.ui.autosave_minutes) * 60);
        match self
            .doc
            .autosave_if_due(self.unsaved_dir.as_deref(), interval)
        {
            Some(Ok(path)) => {
                tracing::info!("autosaved to {}", path.display());
                self.autosave_plugin_states(&path);
            }
            Some(Err(e)) => self.set_status(format!("Autosave failed: {e}")),
            // The song is unchanged, but a plugin's settings may have changed.
            None => {
                let due = !interval.is_zero() && self.plugins.autosaved.elapsed() >= interval;
                if self.plugins.dirty && due {
                    if let Some(path) = self.doc.autosave_path(self.unsaved_dir.as_deref()) {
                        if path.is_file() {
                            self.autosave_plugin_states(&path);
                        }
                    }
                }
            }
        }
    }

    /// Writes the plugin states next to the autosave copy `song`.
    fn autosave_plugin_states(&mut self, song: &Path) {
        if let Some(dir) = plugin_set::states_dir(song) {
            match self.plugins.set.save_states(&self.doc.project, &dir) {
                Ok(()) => self.plugins.dirty = false,
                Err(e) => tracing::warn!("autosaving plugin states failed: {e}"),
            }
        }
        self.plugins.autosaved = Instant::now();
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
        if !restore {
            r.settle();
            return;
        }
        match Document::recover(&r.autosave, r.project.clone()) {
            Ok(doc) => {
                self.stop_and_rewind();
                self.doc = doc;
                self.load_assets();
                // It becomes this window's backup, so another crash right away does not lose
                // it. Where that fails, the old one is offered again at the next start.
                let own = self.doc.save_emergency(self.unsaved_dir.as_deref());
                let own = own.filter(|o| plugin_set::copy_states(&r.autosave, o).is_ok());
                let states = plugin_set::states_dir(own.as_ref().unwrap_or(&r.autosave));
                self.plugins.set.reset(states);
                if own.is_some() {
                    r.settle();
                }
                // Restoring replaced the open song, so further backups come at the next start.
                let more = std::mem::take(&mut self.recovery).len();
                self.set_status(match more {
                    0 => "Backup restored – save to keep it.".to_owned(),
                    n => format!(
                        "Backup restored – save to keep it. {n} more will be offered at the next start."
                    ),
                });
            }
            Err(e) => self.error = Some(format!("The backup could not be restored: {e}")),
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
            let saved = self.doc.save_emergency(self.unsaved_dir.as_deref());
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
        profile::sync_thread(&mut self.profiled, "UI");
        zone!("UI logic");
        self.guarded(|app| {
            app.finish_export(ctx);
            app.finish_freeze(ctx);
            app.serve_remote(ctx);
            app.take_received();
            app.update_power(ctx);
            app.sample_load(ctx);
            musiton_plugin_host::pump();
            // Here and not in `ui`: plugin windows stay open while Musiton is minimized.
            app.poll_plugin_editors();
            if let Some(soon) = app.plugins.set.next_poll() {
                ctx.request_repaint_after(soon);
            }
        });
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        zone!("UI frame");
        self.win.load.frame(frame.info().cpu_usage);
        let ctx = ui.ctx().clone();
        self.guarded(|app| {
            app.frame_ui(ui);
            app.update_lock();
            app.recovery_dialog(&ctx);
        });
        if !self.settings.ui.system_frame {
            musiton_ui::window_bar::frame(ui);
        }
        self.error_dialog(&ctx);
        frame_mark!();
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        self.remote.injector.feed(raw_input);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // A broken session keeps its lock so the emergency save is offered next start.
        if !self.broken {
            if let Some(lock) = self.session.take() {
                lock.release();
            }
        }
        // It uses the window's connection, which closes after this.
        #[cfg(target_os = "linux")]
        drop(self.pinch.take());
        self.keep_load_place();
        app_profile::finish();
    }
}
