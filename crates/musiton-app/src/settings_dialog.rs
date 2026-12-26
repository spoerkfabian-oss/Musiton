//! Options → Settings: theme, interface size, autosave.

use eframe::egui;

use crate::settings::{Theme, UiSettings};

/// What the settings window asks for.
pub enum SettingsAction {
    /// The settings changed (apply and save).
    Changed(UiSettings),
    /// Open the audio settings.
    OpenAudio,
    /// Open the keyboard shortcuts.
    OpenShortcuts,
}

/// Settings window state.
#[derive(Default)]
pub struct SettingsDialog {
    /// Window visible.
    pub open: bool,
}

/// Applies theme and zoom to the UI.
pub fn apply(ctx: &egui::Context, ui: &UiSettings) {
    ctx.set_theme(match ui.theme {
        Theme::Dark => egui::ThemePreference::Dark,
        Theme::Light => egui::ThemePreference::Light,
        Theme::System => egui::ThemePreference::System,
    });
    ctx.set_zoom_factor(ui.scale.clamp(0.5, 3.0));
}

impl SettingsDialog {
    /// Draws the window with `current` settings.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        current: &UiSettings,
        full_power_works: bool,
    ) -> Option<SettingsAction> {
        let mut action = None;
        let mut s = current.clone();
        let mut open = self.open;
        egui::Window::new("Settings")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                egui::Grid::new("settings_grid")
                    .num_columns(2)
                    .spacing([12.0, 8.0])
                    .show(ui, |ui| {
                        ui.label("Theme");
                        ui.horizontal(|ui| {
                            ui.selectable_value(&mut s.theme, Theme::Dark, "Dark");
                            ui.selectable_value(&mut s.theme, Theme::Light, "Light");
                            ui.selectable_value(&mut s.theme, Theme::System, "System");
                        });
                        ui.end_row();
                        ui.label("Interface size");
                        ui.add(
                            egui::Slider::new(&mut s.scale, 0.75..=2.0)
                                .step_by(0.05)
                                .custom_formatter(|v, _| format!("{:.0} %", v * 100.0)),
                        )
                        .on_hover_text("Ctrl+Plus / Ctrl+Minus also zoom");
                        ui.end_row();
                        ui.label("Window");
                        ui.checkbox(&mut s.system_frame, "Title bar of the system")
                            .on_hover_text(
                                "Instead of Musiton's own buttons in the menu row. Switch it \
                                 on if moving or resizing the window does not work.",
                            );
                        ui.end_row();
                        ui.label("Autosave");
                        ui.add(
                            egui::DragValue::new(&mut s.autosave_minutes)
                                .range(0..=60)
                                .suffix(" min"),
                        )
                        .on_hover_text("0 = off. Autosaves are used to recover after a crash.");
                        ui.end_row();
                        ui.label("Export finished");
                        ui.checkbox(&mut s.export_sound, "Play a short sound");
                        ui.end_row();
                        if cfg!(target_os = "linux") {
                            ui.label("Power");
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
                                "Keeps the computer on its \"Performance\" power mode from \
                                     play until ten seconds after stop: fewer dropouts on \
                                     battery, but the battery empties sooner.",
                            );
                            ui.end_row();
                        }
                        ui.label("AI control");
                        ui.checkbox(&mut s.ai_control, "Allow an AI assistant to edit the song")
                            .on_hover_text(
                                "Opens a control port on this computer only (with a secret \
                                 token). Connect Claude with the command `musiton --mcp`. \
                                 Switching it off takes effect at the next start.",
                            );
                        ui.end_row();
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
                });
            });
        self.open = open;
        if s != *current && action.is_none() {
            action = Some(SettingsAction::Changed(s));
        }
        action
    }
}
