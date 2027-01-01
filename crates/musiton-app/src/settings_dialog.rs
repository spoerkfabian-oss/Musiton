//! Options → Settings: everything that can be set about the program, on five pages.

use eframe::egui;
use egui::{DragValue, Slider, Ui};
use musiton_devices::genres::GENRES;
use musiton_ui::prefs::{Accent, Prefs};

use crate::settings::{
    AtStart, ClickKind, NewSong, OnStop, Settings, SoundSettings, Theme, TouchKind, UiSettings,
};

/// What the settings window asks for.
pub enum SettingsAction {
    /// The settings changed (apply and save).
    Changed(Box<Settings>),
    /// Open the audio settings.
    OpenAudio,
    /// Open the keyboard shortcuts.
    OpenShortcuts,
}

/// A page of the window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Page {
    #[default]
    Look,
    Editing,
    NewSongs,
    Sound,
    Program,
}

impl Page {
    const ALL: [(Self, &'static str); 5] = [
        (Self::Look, "Look"),
        (Self::Editing, "Editing"),
        (Self::NewSongs, "New songs"),
        (Self::Sound, "Sound"),
        (Self::Program, "Program"),
    ];

    /// Sets everything on this page back.
    fn restore(self, s: &mut Settings) {
        let ui = UiSettings::default();
        let prefs = Prefs::default();
        match self {
            Self::Look => {
                s.ui.theme = ui.theme;
                s.ui.scale = ui.scale;
                s.ui.system_frame = ui.system_frame;
                s.ui.message_time = ui.message_time;
                s.prefs.accent = prefs.accent;
                s.prefs.track_height = prefs.track_height;
            }
            Self::Editing => {
                s.ui.on_stop = ui.on_stop;
                s.prefs = Prefs {
                    accent: s.prefs.accent,
                    track_height: s.prefs.track_height,
                    ..prefs
                };
            }
            Self::NewSongs => s.new_song = NewSong::default(),
            Self::Sound => s.sound = SoundSettings::default(),
            Self::Program => {
                s.ui.at_start = ui.at_start;
                s.ui.autosave_minutes = ui.autosave_minutes;
                s.ui.export_sound = ui.export_sound;
                s.ui.full_power = ui.full_power;
                s.ui.ai_control = ui.ai_control;
            }
        }
    }
}

/// Settings window state.
#[derive(Default)]
pub struct SettingsDialog {
    /// Window visible.
    pub open: bool,
    page: Page,
}

/// Applies the look to the window.
pub fn apply(ctx: &egui::Context, settings: &Settings) {
    ctx.set_theme(match settings.ui.theme {
        Theme::Dark => egui::ThemePreference::Dark,
        Theme::Light => egui::ThemePreference::Light,
        Theme::System => egui::ThemePreference::System,
    });
    // Ctrl with plus and minus is handled below: egui's own zoom would be lost again here.
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
    ctx.set_zoom_factor(settings.ui.scale.clamp(0.5, 3.0));
    musiton_ui::prefs::install(ctx, &settings.prefs);
}

/// Sizes of the interface that the settings offer.
const SCALES: std::ops::RangeInclusive<f32> = 0.75..=2.0;

/// The size of the interface after Ctrl with plus, minus or 0, if one was pressed.
pub fn scale_by_keys(ctx: &egui::Context, now: f32) -> Option<f32> {
    use egui::gui_zoom::kb_shortcuts as keys;
    let (bigger, smaller, normal) = ctx.input_mut(|i| {
        (
            i.consume_shortcut(&keys::ZOOM_IN) || i.consume_shortcut(&keys::ZOOM_IN_SECONDARY),
            i.consume_shortcut(&keys::ZOOM_OUT),
            i.consume_shortcut(&keys::ZOOM_RESET),
        )
    });
    let step = match (bigger, smaller, normal) {
        (_, _, true) => return Some(1.0),
        (true, false, _) => 0.1,
        (false, true, _) => -0.1,
        _ => return None,
    };
    // Whole tenths, whatever the slider was at.
    let new = ((now + step) * 10.0).round() / 10.0;
    Some(new.clamp(*SCALES.start(), *SCALES.end()))
}

impl SettingsDialog {
    /// Draws the window with `current` settings.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        current: &Settings,
        full_power_works: bool,
    ) -> Option<SettingsAction> {
        if !self.open {
            return None;
        }
        let mut action = None;
        let mut s = current.clone();
        let mut open = true;
        egui::Window::new("Settings")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.set_width(560.0);
                ui.horizontal(|ui| {
                    for (page, name) in Page::ALL {
                        ui.selectable_value(&mut self.page, page, name);
                    }
                });
                ui.separator();
                // The window keeps its size from page to page.
                ui.vertical(|ui| {
                    ui.set_min_height(250.0);
                    egui::Grid::new(("settings_grid", self.page as u8))
                        .num_columns(2)
                        .min_col_width(130.0)
                        .spacing([12.0, 8.0])
                        .show(ui, |ui| match self.page {
                            Page::Look => look_page(ui, &mut s),
                            Page::Editing => editing_page(ui, &mut s),
                            Page::NewSongs => new_songs_page(ui, &mut s.new_song),
                            Page::Sound => sound_page(ui, &mut s.sound),
                            Page::Program => program_page(ui, &mut s.ui, full_power_works),
                        });
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("Audio and MIDI devices…").clicked() {
                        action = Some(SettingsAction::OpenAudio);
                    }
                    if ui
                        .button("Keyboard shortcuts…")
                        .on_hover_text(
                            "Keys like in FL Studio, Ableton Live or Reaper, or your own",
                        )
                        .clicked()
                    {
                        action = Some(SettingsAction::OpenShortcuts);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .button("Restore this page")
                            .on_hover_text("Sets everything on this page back to how it came")
                            .clicked()
                        {
                            self.page.restore(&mut s);
                        }
                    });
                });
            });
        self.open = open;
        if s != *current && action.is_none() {
            action = Some(SettingsAction::Changed(Box::new(s)));
        }
        action
    }
}

/// A row of the grid.
fn row<R>(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.label(name);
    let r = ui.horizontal(add).inner;
    ui.end_row();
    r
}

/// Several choices side by side.
fn choices<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, all: &[(T, &str)]) {
    for (v, name) in all {
        ui.selectable_value(value, *v, *name);
    }
}

/// A slider that shows percent.
fn percent(value: &mut f32, range: std::ops::RangeInclusive<f32>) -> Slider<'_> {
    Slider::new(value, range)
        .step_by(0.05)
        .custom_formatter(|v, _| format!("{:.0} %", v * 100.0))
        .custom_parser(|t| {
            t.trim_end_matches('%')
                .trim()
                .parse::<f64>()
                .ok()
                .map(|v| v / 100.0)
        })
}

fn look_page(ui: &mut Ui, s: &mut Settings) {
    row(ui, "Theme", |ui| {
        let all = [
            (Theme::Dark, "Dark"),
            (Theme::Light, "Light"),
            (Theme::System, "System"),
        ];
        choices(ui, &mut s.ui.theme, &all);
    });
    row(ui, "Colour", |ui| {
        for (accent, name) in Accent::ALL {
            let size = egui::vec2(24.0, 20.0);
            let (rect, r) = ui.allocate_exact_size(size, egui::Sense::click());
            ui.painter()
                .rect_filled(rect.shrink(3.0), 0.0, accent.color());
            if s.prefs.accent == accent {
                let line = egui::Stroke::new(1.5, ui.visuals().strong_text_color());
                ui.painter()
                    .rect_stroke(rect, 0.0, line, egui::StrokeKind::Inside);
            }
            r.widget_info(|| {
                let chosen = s.prefs.accent == accent;
                egui::WidgetInfo::selected(egui::Role::RadioButton, true, chosen, name)
            });
            if r.on_hover_text(name).clicked() {
                s.prefs.accent = accent;
            }
        }
    });
    row(ui, "Interface size", |ui| {
        ui.add(percent(&mut s.ui.scale, SCALES))
            .on_hover_text("Ctrl+Plus / Ctrl+Minus also zoom");
    });
    row(ui, "Track height", |ui| {
        ui.add(
            Slider::new(&mut s.prefs.track_height, Prefs::TRACK_HEIGHTS)
                .step_by(4.0)
                .fixed_decimals(0),
        )
        .on_hover_text("Of the tracks in the arrangement: higher ones show more of the sound");
    });
    row(ui, "Messages stay", |ui| {
        ui.add(percent(&mut s.ui.message_time, 0.5..=4.0))
            .on_hover_text(
                "How long the small cards in the lower right corner stay: 100 % is 7 seconds, \
                 20 with a button. Errors stay until you close them.",
            );
    });
    row(ui, "Window", |ui| {
        ui.checkbox(&mut s.ui.system_frame, "Title bar of the system")
            .on_hover_text(
                "Instead of Musiton's own buttons in the menu row. Switch it on if moving or \
                 resizing the window does not work.",
            );
    });
}

fn editing_page(ui: &mut Ui, s: &mut Settings) {
    row(ui, "Knobs turn", |ui| {
        ui.add(percent(&mut s.prefs.knob_speed, Prefs::KNOB_SPEEDS))
            .on_hover_text(
                "How far a knob turns when you drag it. Shift+drag is always five times \
                 finer; a right-click lets you type the value.",
            );
    });
    row(ui, "New notes", |ui| {
        ui.add(Slider::new(&mut s.prefs.note_velocity, 1..=126).text("velocity"))
            .on_hover_text("How hard notes are that you draw in the piano roll or the step grid");
    });
    row(ui, "Notes", |ui| {
        ui.checkbox(&mut s.prefs.hear_notes, "Play a note when it is dragged")
            .on_hover_text("In the piano roll. The keys on its left always sound.");
    });
    row(ui, "After Stop", |ui| {
        let all = [
            (OnStop::Back, "Back to where it began"),
            (OnStop::Stay, "Stay there"),
            (OnStop::SongStart, "Song start"),
        ];
        choices(ui, &mut s.ui.on_stop, &all);
    });
    ui.label("");
    ui.weak("What you choose under \"Snap\" and \"View\" is kept for the next start.");
    ui.end_row();
}

fn new_songs_page(ui: &mut Ui, n: &mut NewSong) {
    row(ui, "Tempo", |ui| {
        ui.add(
            DragValue::new(&mut n.bpm)
                .range(NewSong::TEMPOS)
                .speed(0.5)
                .max_decimals(2)
                .suffix(" BPM"),
        );
    });
    row(ui, "Time signature", |ui| {
        ui.add(DragValue::new(&mut n.beats).range(1..=16));
        ui.label("/");
        egui::ComboBox::from_id_salt("new_song_den")
            .width(48.0)
            .selected_text(n.beat_unit.to_string())
            .show_ui(ui, |ui| {
                for den in NewSong::BEAT_UNITS {
                    ui.selectable_value(&mut n.beat_unit, den, den.to_string());
                }
            });
    });
    row(ui, "Sounds for", |ui| {
        let name = GENRES
            .iter()
            .find(|g| Some(g.id) == n.genre.as_deref())
            .map_or("All sounds", |g| g.name);
        egui::ComboBox::from_id_salt("new_song_genre")
            .selected_text(name)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut n.genre, None, "All sounds");
                for g in GENRES {
                    ui.selectable_value(&mut n.genre, Some(g.id.to_owned()), g.name);
                }
            })
            .response
            .on_hover_text("Instrument and preset lists show what fits this genre");
    });
    row(ui, "Metronome", |ui| {
        ui.checkbox(&mut n.metronome, "On");
    });
    ui.label("");
    ui.weak("For empty songs. Templates bring their own.");
    ui.end_row();
}

fn sound_page(ui: &mut Ui, s: &mut SoundSettings) {
    let db = |value| {
        Slider::new(value, SoundSettings::LEVELS_DB)
            .step_by(1.0)
            .fixed_decimals(0)
            .suffix(" dB")
    };
    row(ui, "Metronome", |ui| {
        let all = [
            (ClickKind::Beep, "Beep"),
            (ClickKind::Tick, "Tick"),
            (ClickKind::Wood, "Wood"),
        ];
        choices(ui, &mut s.click, &all);
    });
    row(ui, "Its volume", |ui| {
        ui.add(db(&mut s.click_db));
    });
    row(ui, "", |ui| {
        ui.checkbox(&mut s.click_accent, "Stress the first beat");
        ui.checkbox(&mut s.click_offbeats, "Click between the beats")
            .on_hover_text("Quietly, on every half beat: helps with slow songs");
    });
    row(ui, "Browser preview", |ui| {
        ui.add(db(&mut s.preview_db))
            .on_hover_text("How loud sounds play that you click in the browser");
    });
    row(ui, "MIDI keyboard", |ui| {
        let all = [
            (TouchKind::Light, "Light"),
            (TouchKind::Normal, "Normal"),
            (TouchKind::Firm, "Firm"),
            (TouchKind::Fixed, "Always the same"),
        ];
        choices(ui, &mut s.touch, &all);
    });
    ui.label("");
    ui.weak("Light: loud without much force. Firm: more room for soft notes.");
    ui.end_row();
    if s.touch == TouchKind::Fixed {
        row(ui, "Its velocity", |ui| {
            ui.add(Slider::new(&mut s.fixed_velocity, 1..=127));
        });
    }
}

fn program_page(ui: &mut Ui, s: &mut UiSettings, full_power_works: bool) {
    row(ui, "At the start", |ui| {
        let all = [
            (AtStart::Window, "Start window"),
            (AtStart::LastSong, "Last song"),
            (AtStart::EmptySong, "Empty song"),
        ];
        choices(ui, &mut s.at_start, &all);
    });
    row(ui, "Autosave", |ui| {
        ui.add(
            DragValue::new(&mut s.autosave_minutes)
                .range(0..=60)
                .suffix(" min"),
        )
        .on_hover_text("0 = off. Autosaves are used to recover after a crash.");
    });
    row(ui, "Export finished", |ui| {
        ui.checkbox(&mut s.export_sound, "Play a short sound");
    });
    if cfg!(target_os = "linux") {
        row(ui, "Power", |ui| {
            let text = if full_power_works {
                "Full power while a song plays"
            } else {
                "Full power while a song plays (not available on this computer)"
            };
            ui.add_enabled(
                full_power_works,
                egui::Checkbox::new(&mut s.full_power, text),
            )
            .on_hover_text(
                "Keeps the computer on its \"Performance\" power mode from play until ten \
                 seconds after stop: fewer dropouts on battery, but the battery empties sooner.",
            );
        });
    }
    row(ui, "AI control", |ui| {
        ui.checkbox(&mut s.ai_control, "Allow an AI assistant to edit the song")
            .on_hover_text(
                "Opens a control port on this computer only (with a secret token). Connect \
                 Claude with the command `musiton --mcp`. Switching it off takes effect at the \
                 next start.",
            );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restoring_every_page_restores_all_of_them_and_nothing_else() {
        let mut s = Settings::default();
        s.ui.count_in_bars = 2;
        s.export.tail = 7.0;
        s.view.chords = true;
        let kept = s.clone();
        type Change = fn(&mut Settings);
        let changes: [(Page, Change); 5] = [
            (Page::Look, |s| {
                s.ui.theme = Theme::Light;
                s.ui.scale = 1.5;
                s.ui.message_time = 3.0;
                s.ui.system_frame = true;
                s.prefs.accent = Accent::Red;
                s.prefs.track_height = 100.0;
            }),
            (Page::Editing, |s| {
                s.ui.on_stop = OnStop::Stay;
                s.prefs.knob_speed = 2.0;
                s.prefs.note_velocity = 70;
                s.prefs.hear_notes = false;
            }),
            (Page::NewSongs, |s| s.new_song.bpm = 90.0),
            (Page::Sound, |s| s.sound.click = ClickKind::Tick),
            (Page::Program, |s| {
                s.ui.at_start = AtStart::LastSong;
                s.ui.autosave_minutes = 9;
                s.ui.export_sound = false;
                s.ui.full_power = false;
                s.ui.ai_control = true;
            }),
        ];
        assert_eq!(changes.len(), Page::ALL.len());
        for (page, change) in changes {
            let before = s.clone();
            change(&mut s);
            assert_ne!(s, before);
            page.restore(&mut s);
            assert_eq!(s, before, "{page:?}");
        }
        assert_eq!(s, kept);
    }

    #[test]
    fn ctrl_plus_minus_and_zero_change_the_size() {
        let press = |key: egui::Key, now: f32| {
            let ctx = egui::Context::default();
            let input = egui::RawInput {
                events: vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::COMMAND,
                }],
                ..Default::default()
            };
            let mut new = None;
            let mut out = ctx.run_ui(input, |ui| new = scale_by_keys(ui.ctx(), now));
            out.textures_delta.clear();
            new
        };
        assert_eq!(press(egui::Key::Minus, 1.0), Some(0.9));
        assert_eq!(press(egui::Key::Plus, 1.04), Some(1.1));
        assert_eq!(press(egui::Key::Minus, 0.75), Some(0.75));
        assert_eq!(press(egui::Key::Num0, 1.7), Some(1.0));
        assert_eq!(press(egui::Key::A, 1.0), None);
    }
}
