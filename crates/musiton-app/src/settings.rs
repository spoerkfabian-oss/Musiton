//! User settings persisted as `settings.json` in the OS config folder.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// All persisted user settings.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Audio device settings.
    pub audio: AudioSettings,
    /// Recently opened projects, newest first.
    pub recent_projects: Vec<PathBuf>,
    /// The browser's folder in older versions (moved into `browser_places` at start).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub browser_dir: Option<PathBuf>,
    /// The user's folders in the browser's "Places".
    pub browser_places: Vec<PathBuf>,
    /// Look and behaviour of the program.
    pub ui: UiSettings,
    /// What the widgets need to know (colour, knobs, new notes).
    pub prefs: musiton_ui::prefs::Prefs,
    /// Metronome, previews and MIDI keyboard.
    pub sound: SoundSettings,
    /// What an empty song starts with.
    pub new_song: NewSong,
    /// The choices of the last export.
    pub export: ExportSettings,
    /// How the arrangement was shown last.
    pub view: ViewSettings,
    /// Grooves kept from clips.
    pub grooves: Vec<musiton_project::groove::Groove>,
}

/// Where the "Stop" button puts the song.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum OnStop {
    /// Where playing began.
    #[default]
    Back,
    /// It stays where it is.
    Stay,
    /// The start of the song.
    SongStart,
}

/// What Musiton shows when it starts without a song.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AtStart {
    /// The start window.
    #[default]
    Window,
    /// The song that was open last.
    LastSong,
    /// An empty song.
    EmptySong,
}

/// Sound of the metronome.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[allow(missing_docs)]
pub enum ClickKind {
    #[default]
    Beep,
    Tick,
    Wood,
}

/// How the MIDI keyboard reacts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TouchKind {
    /// Loud without much force.
    Light,
    /// As it is played.
    #[default]
    Normal,
    /// More room for soft notes.
    Firm,
    /// Every note has the same velocity.
    Fixed,
}

/// Sounds that belong to the program and not to the song.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SoundSettings {
    /// Sound of the metronome.
    pub click: ClickKind,
    /// Its volume (dB, 0 = the usual one).
    pub click_db: f32,
    /// The first beat of a bar is stressed.
    pub click_accent: bool,
    /// It clicks between the beats, too.
    pub click_offbeats: bool,
    /// Volume of sounds clicked in the browser (dB, 0 = the usual one).
    pub preview_db: f32,
    /// How the MIDI keyboard reacts.
    pub touch: TouchKind,
    /// Velocity of every note with [`TouchKind::Fixed`].
    pub fixed_velocity: u8,
}

impl Default for SoundSettings {
    fn default() -> Self {
        Self {
            click: ClickKind::Beep,
            click_db: 0.0,
            click_accent: true,
            click_offbeats: false,
            preview_db: 0.0,
            touch: TouchKind::Normal,
            fixed_velocity: 100,
        }
    }
}

impl SoundSettings {
    /// Range of the volumes.
    pub const LEVELS_DB: std::ops::RangeInclusive<f32> = -30.0..=6.0;

    /// The same for the engine.
    pub fn engine(&self) -> musiton_engine::EnginePrefs {
        use musiton_engine::{Click, ClickSound, EnginePrefs, Touch, AUDITION_GAIN};
        let gain = |db: f32| {
            let (low, high) = (*Self::LEVELS_DB.start(), *Self::LEVELS_DB.end());
            // `max` turns what is no number into the lowest volume.
            10.0_f32.powf(db.max(low).min(high) / 20.0)
        };
        EnginePrefs {
            click: Click {
                level: gain(self.click_db),
                sound: match self.click {
                    ClickKind::Beep => ClickSound::Beep,
                    ClickKind::Tick => ClickSound::Tick,
                    ClickKind::Wood => ClickSound::Wood,
                },
                accent: self.click_accent,
                offbeats: self.click_offbeats,
            },
            audition: gain(self.preview_db) * AUDITION_GAIN,
            touch: match self.touch {
                TouchKind::Light => Touch::Curve(0.6),
                TouchKind::Normal => Touch::Curve(1.0),
                TouchKind::Firm => Touch::Curve(1.6),
                TouchKind::Fixed => Touch::Fixed(f32::from(self.fixed_velocity.min(127)) / 127.0),
            },
        }
    }
}

/// What an empty song starts with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewSong {
    /// Tempo.
    pub bpm: f64,
    /// Beats in a bar.
    pub beats: u8,
    /// Note value of a beat (4 = quarter).
    pub beat_unit: u8,
    /// Id of the genre whose sounds are listed (`None` = all).
    pub genre: Option<String>,
    /// The metronome is on.
    pub metronome: bool,
}

impl Default for NewSong {
    fn default() -> Self {
        Self {
            bpm: 120.0,
            beats: 4,
            beat_unit: 4,
            genre: None,
            metronome: true,
        }
    }
}

impl NewSong {
    /// Tempos that can be chosen, here and in the transport bar.
    pub const TEMPOS: std::ops::RangeInclusive<f64> = 20.0..=300.0;
    /// Note values a beat can have.
    pub const BEAT_UNITS: [u8; 4] = [2, 4, 8, 16];

    /// The song.
    pub fn project(&self) -> musiton_project::Project {
        use musiton_core::{TempoMap, Tick, TimeSig};
        let bpm = if self.bpm.is_finite() {
            self.bpm.clamp(*Self::TEMPOS.start(), *Self::TEMPOS.end())
        } else {
            Self::default().bpm
        };
        let time_sig = TimeSig {
            num: self.beats.clamp(1, 16),
            den: if Self::BEAT_UNITS.contains(&self.beat_unit) {
                self.beat_unit
            } else {
                4
            },
        };
        let genre = self.genre.clone();
        musiton_project::Project {
            tempo: TempoMap::constant(bpm),
            time_sig,
            loop_range: Some((Tick(0), Tick(4 * time_sig.ticks_per_bar()))),
            genre: genre.filter(|g| musiton_devices::genres::GENRES.iter().any(|x| x.id == *g)),
            metronome: self.metronome,
            ..musiton_project::Project::default()
        }
    }
}

/// The choices of the last export (its range and stems are chosen anew each time).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportSettings {
    /// Place in `ExportFormat::ALL`'s names (a name of an older version gives the default).
    pub format: String,
    /// Normalize to −0.1 dBFS.
    pub normalize: bool,
    /// Dither when exporting 16-bit.
    pub dither: bool,
    /// Tail in seconds.
    pub tail: f32,
}

impl Default for ExportSettings {
    fn default() -> Self {
        Self {
            format: String::new(),
            normalize: false,
            dither: true,
            tail: 2.0,
        }
    }
}

/// How the arrangement was shown last.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewSettings {
    /// Grid.
    pub snap: musiton_project::snap::Snap,
    /// Scroll with the playhead.
    pub follow: bool,
    /// Smoothly instead of page by page.
    pub smooth_follow: bool,
    /// The tempo lane.
    pub tempo: bool,
    /// The chord lane.
    pub chords: bool,
    /// Recorded takes.
    pub takes: bool,
}

impl Default for ViewSettings {
    fn default() -> Self {
        Self {
            snap: Default::default(),
            follow: true,
            smooth_follow: true,
            tempo: false,
            chords: false,
            takes: false,
        }
    }
}

/// Colour theme.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Theme {
    /// Dark.
    #[default]
    Dark,
    /// Light.
    Light,
    /// Follow the operating system.
    System,
}

/// Where a window was when it was closed.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowPlace {
    /// Top left corner, where the system tells it (not on Wayland).
    pub at: Option<[f32; 2]>,
    /// Width and height of its contents.
    pub size: [f32; 2],
}

/// User interface settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiSettings {
    /// Colour theme.
    pub theme: Theme,
    /// Zoom of the whole interface (1.0 = 100 %).
    pub scale: f32,
    /// Minutes between autosaves (0 = off).
    pub autosave_minutes: u32,
    /// What is shown at the start.
    pub at_start: AtStart,
    /// Where "Stop" goes.
    pub on_stop: OnStop,
    /// How long messages stay (1 = the usual time).
    pub message_time: f32,
    /// "Don't show the start window" of older versions (moved into `at_start` at start).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hide_start: bool,
    /// Play a short sound when an export has finished.
    pub export_sound: bool,
    /// Open the control port so an AI assistant can edit the song (`musiton --mcp`).
    pub ai_control: bool,
    /// Control change numbers of the MIDI controller's knobs 1 … 8, when learned
    /// (`None` = the profile of the connected controller, if Musiton knows it).
    pub controller_knobs: Option<[u8; 8]>,
    /// Bars counted in before recording from a standing song (0 = none).
    pub count_in_bars: u8,
    /// Keep the computer on full power while a song plays (Linux).
    pub full_power: bool,
    /// Timesaver may watch Musiton whenever it is open.
    pub timesaver: bool,
    /// The browser on the left is hidden (more room for the song).
    pub hide_browser: bool,
    /// The system draws the window's title bar and buttons instead of Musiton.
    pub system_frame: bool,
    /// Where the load window was.
    pub load_window: Option<WindowPlace>,
    /// The set of keyboard shortcuts and the user's own keys.
    pub keys: musiton_ui::keymap::KeySettings,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            theme: Theme::Dark,
            scale: 1.0,
            autosave_minutes: 2,
            at_start: AtStart::Window,
            on_stop: OnStop::Back,
            message_time: 1.0,
            hide_start: false,
            export_sound: true,
            ai_control: false,
            controller_knobs: None,
            count_in_bars: 0,
            full_power: true,
            timesaver: true,
            hide_browser: false,
            system_frame: false,
            load_window: None,
            keys: Default::default(),
        }
    }
}

/// Most entries kept in [`Settings::recent_projects`].
const MAX_RECENT: usize = 10;

/// Audio device settings; `None` means "device default".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSettings {
    /// Output device id.
    pub output_device: Option<String>,
    /// Sample rate in Hz.
    pub sample_rate: Option<u32>,
    /// Buffer size in frames.
    pub buffer_size: Option<u32>,
    /// Use an audio input (for recording and monitoring).
    pub input_enabled: bool,
    /// Input device id (`None` = system default).
    pub input_device: Option<String>,
    /// Measured round-trip latency in frames (from "Measure").
    pub measured_latency: Option<u32>,
    /// Extra correction for recordings in milliseconds (positive = move earlier).
    pub record_offset_ms: f32,
    /// Use a MIDI input.
    pub midi_enabled: bool,
    /// MIDI input port id (`None` = first available).
    pub midi_input: Option<String>,
}

impl AudioSettings {
    /// How many frames recorded audio is moved earlier: the measured round trip if there
    /// is one, else the buffer sizes (`estimate`), plus the manual correction.
    pub fn record_latency(&self, estimate: u32, sample_rate: u32) -> i64 {
        let base = i64::from(self.measured_latency.unwrap_or(estimate));
        base + (f64::from(self.record_offset_ms) * f64::from(sample_rate) / 1000.0).round() as i64
    }
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            output_device: None,
            sample_rate: None,
            buffer_size: Some(256),
            input_enabled: true,
            input_device: None,
            measured_latency: None,
            record_offset_ms: 0.0,
            midi_enabled: true,
            midi_input: None,
        }
    }
}

impl Settings {
    /// Puts `path` at the top of the recent-projects list.
    pub fn add_recent(&mut self, path: &Path) {
        self.recent_projects.retain(|p| p != path);
        self.recent_projects.insert(0, path.to_path_buf());
        self.recent_projects.truncate(MAX_RECENT);
    }

    /// Folder for files that belong to no project (e.g. autosave of an unsaved song).
    pub fn data_dir() -> Option<PathBuf> {
        directories::ProjectDirs::from("", "", "Musiton").map(|d| d.data_dir().to_path_buf())
    }

    /// Default location: `%APPDATA%\Musiton\config\settings.json` on Windows.
    pub fn default_path() -> Option<PathBuf> {
        directories::ProjectDirs::from("", "", "Musiton")
            .map(|d| d.config_dir().join("settings.json"))
    }

    /// Loads settings; a missing or broken file gives defaults (logged, never fatal).
    pub fn load_from(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                let mut s: Self = serde_json::from_str(&text).unwrap_or_else(|e| {
                    tracing::warn!("ignoring broken settings file {}: {e}", path.display());
                    // The next save replaces the file; what was in it can still be looked up.
                    let _ = std::fs::copy(path, path.with_extension("broken.json"));
                    Self::default()
                });
                if std::mem::take(&mut s.ui.hide_start) {
                    s.ui.at_start = AtStart::EmptySong;
                }
                s
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(e) => {
                tracing::warn!("cannot read settings {}: {e}", path.display());
                Self::default()
            }
        }
    }

    /// Saves settings atomically (write temp file, then rename).
    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        musiton_project::write_atomic(path, serde_json::to_string_pretty(self)?.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_broken_settings_file_is_kept_beside_the_new_one() {
        let dir = std::env::temp_dir().join(format!("musiton-broken-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        std::fs::write(&file, "{\"ui\": {\"scale\": 1.5,").unwrap();
        assert_eq!(Settings::load_from(&file), Settings::default());
        let kept = std::fs::read_to_string(dir.join("settings.broken.json")).unwrap();
        assert!(kept.contains("1.5"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    impl Settings {
        /// Settings in which nothing is as it came.
        fn changed_for_tests() -> Self {
            Settings {
                grooves: vec![(&musiton_project::groove::READY[2]).into()],
                audio: AudioSettings {
                    output_device: Some("wasapi:{abc}".into()),
                    sample_rate: Some(48_000),
                    buffer_size: Some(128),
                    measured_latency: Some(512),
                    record_offset_ms: -1.5,
                    ..AudioSettings::default()
                },
                recent_projects: vec![PathBuf::from("a/b.musiton")],
                browser_dir: None,
                browser_places: vec![PathBuf::from("samples")],
                ui: UiSettings {
                    theme: Theme::Light,
                    scale: 1.25,
                    autosave_minutes: 5,
                    at_start: AtStart::LastSong,
                    on_stop: OnStop::Stay,
                    message_time: 2.0,
                    hide_start: false,
                    export_sound: false,
                    ai_control: true,
                    controller_knobs: Some([1, 2, 3, 4, 5, 6, 7, 8]),
                    count_in_bars: 1,
                    full_power: false,
                    timesaver: false,
                    hide_browser: true,
                    system_frame: true,
                    load_window: Some(WindowPlace {
                        at: Some([40.0, -5.5]),
                        size: [500.0, 400.0],
                    }),
                    keys: {
                        use musiton_ui::keymap::{Chord, Command, KeySet, KeySettings};
                        let mut keys = KeySettings {
                            set: KeySet::Reaper,
                            ..Default::default()
                        };
                        keys.assign(Command::Loop, Chord::parse("Ctrl+F5"));
                        keys
                    },
                },
                prefs: musiton_ui::prefs::Prefs {
                    accent: musiton_ui::prefs::Accent::Violet,
                    track_height: 80.0,
                    knob_speed: 0.5,
                    note_velocity: 90,
                    hear_notes: false,
                },
                sound: SoundSettings {
                    click: ClickKind::Wood,
                    click_db: -6.0,
                    click_accent: false,
                    click_offbeats: true,
                    preview_db: -12.0,
                    touch: TouchKind::Fixed,
                    fixed_velocity: 80,
                },
                new_song: NewSong {
                    bpm: 140.0,
                    beats: 3,
                    beat_unit: 8,
                    genre: Some("house".into()),
                    metronome: false,
                },
                export: ExportSettings {
                    format: "FLAC 24-bit".into(),
                    normalize: true,
                    dither: false,
                    tail: 5.0,
                },
                view: ViewSettings {
                    snap: musiton_project::snap::Snap::Note {
                        n: 8,
                        triplet: true,
                    },
                    follow: false,
                    smooth_follow: false,
                    tempo: true,
                    chords: true,
                    takes: true,
                },
            }
        }
    }

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir()
            .join(format!("musiton-test-{}-{name}", std::process::id()))
            .join("settings.json")
    }

    #[test]
    fn save_and_load_round_trip() {
        let path = temp_path("roundtrip");
        let s = Settings::changed_for_tests();
        s.save_to(&path).unwrap();
        assert_eq!(Settings::load_from(&path), s);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn an_old_hidden_start_window_stays_hidden() {
        let path = temp_path("start");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"{"ui":{"hide_start":true}}"#).unwrap();
        let s = Settings::load_from(&path);
        assert_eq!(
            (s.ui.at_start, s.ui.hide_start),
            (AtStart::EmptySong, false)
        );
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn an_empty_song_is_the_same_as_ever_until_the_settings_change() {
        assert_eq!(
            NewSong::default().project(),
            musiton_project::Project::default()
        );
        let p = Settings::changed_for_tests().new_song.project();
        assert_eq!(p.tempo.bpm_at(0.0), 140.0);
        assert_eq!((p.time_sig.num, p.time_sig.den, p.metronome), (3, 8, false));
        assert_eq!(p.genre.as_deref(), Some("house"));
        let broken = NewSong {
            bpm: f64::NAN,
            beats: 0,
            beat_unit: 7,
            genre: Some("polka".into()),
            metronome: true,
        };
        let p = broken.project();
        assert_eq!(p.tempo.bpm_at(0.0), 120.0);
        assert_eq!((p.time_sig.num, p.time_sig.den, p.genre), (1, 4, None));
    }

    #[test]
    fn default_sounds_are_those_of_the_engine() {
        let d = musiton_engine::EnginePrefs::default();
        assert_eq!(SoundSettings::default().engine(), d);
        let s = SoundSettings {
            click_db: f32::NAN,
            preview_db: 500.0,
            ..SoundSettings::default()
        };
        assert!(s.engine().click.level < 0.05);
        assert!(s.engine().audition <= 1.0);
    }

    #[test]
    fn missing_or_broken_file_gives_defaults() {
        let path = temp_path("broken");
        assert_eq!(Settings::load_from(&path), Settings::default());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(Settings::load_from(&path), Settings::default());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn recent_list_is_unique_newest_first_and_capped() {
        let mut s = Settings::default();
        for i in 0..12 {
            s.add_recent(Path::new(&format!("{i}.musiton")));
        }
        s.add_recent(Path::new("5.musiton"));
        assert_eq!(s.recent_projects.len(), MAX_RECENT);
        assert_eq!(s.recent_projects[0], PathBuf::from("5.musiton"));
        assert_eq!(
            s.recent_projects
                .iter()
                .filter(|p| p.ends_with("5.musiton"))
                .count(),
            1
        );
    }

    #[test]
    fn record_latency_prefers_measurement_and_adds_offset() {
        let mut a = AudioSettings::default();
        assert_eq!(a.record_latency(512, 48_000), 512);
        a.measured_latency = Some(700);
        a.record_offset_ms = 1.0;
        assert_eq!(a.record_latency(512, 48_000), 748);
    }

    #[test]
    fn unknown_and_missing_fields_are_tolerated() {
        let s: Settings = serde_json::from_str(r#"{"audio":{"sample_rate":44100},"x":1}"#).unwrap();
        assert_eq!(s.audio.sample_rate, Some(44_100));
        assert_eq!(s.audio.buffer_size, Some(256));
    }
}
