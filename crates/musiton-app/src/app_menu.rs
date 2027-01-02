//! The menu bar and the status bar.

use super::*;

impl App {
    pub(crate) fn menu_bar(&mut self, ui: &mut egui::Ui) {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| self.file_menu(ui));
            ui.menu_button("Edit", |ui| self.edit_menu(ui));
            ui.menu_button("Options", |ui| self.options_menu(ui));
            ui.menu_button("Help", |ui| self.help_menu(ui));
            if !self.settings.ui.system_frame {
                musiton_ui::window_bar::rest_of_row(ui, &self.title);
            }
        });
    }

    pub(crate) fn status_bar(&mut self, ui: &mut egui::Ui) {
        let mut restart = false;
        let mut show_load = false;
        ui.horizontal(|ui| {
            if let Some(err) = &self.audio_io.error {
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
                    let bar = egui::ProgressBar::new(load.clamp(0.0, 1.0))
                        .corner_radius(0.0)
                        .desired_width(80.0)
                        .text(format!("CPU {:.0} %", load * 100.0));
                    show_load = ui
                        .add(bar)
                        .interact(egui::Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Click: what each track and effect costs")
                        .clicked();
                    ui.separator();
                    ui.label(format!("Dropouts: {}", shared.xruns()));
                    if ui.small_button("reset").clicked() {
                        shared.reset_xruns();
                    }
                    // Shown only when the engine falls behind with the window's commands.
                    let (waiting, queued) = engine.backlog();
                    if waiting > 0 || queued > 1000 {
                        ui.separator();
                        ui.colored_label(
                            ui.visuals().warn_fg_color,
                            format!("Engine busy: {} commands waiting", waiting + queued),
                        )
                        .on_hover_text(
                            "The audio engine takes the window's changes a few hundred per \
                             block; nothing is lost, it catches up by itself",
                        );
                    }
                }
            } else {
                ui.label("Audio: off");
            }
            if let Some(err) = &self.audio_io.input_error {
                ui.separator();
                ui.colored_label(ui.visuals().warn_fg_color, format!("Input: {err}"));
            } else if let Some(input) = &self.audio_io.input {
                ui.separator();
                ui.label(format!("In: {} ({} ch)", input.device_name, input.channels));
            }
            if let Some(err) = &self.midi.error {
                ui.separator();
                ui.weak(format!("MIDI: {err}"));
            } else if let Some(m) = &self.midi.port {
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
                    format!("Recording: {lost} part(s) lost (computer or disk too slow)"),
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
        if show_load {
            self.win.load.show();
        }
    }

    /// The "File" menu.
    fn file_menu(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let item = |name: &str, command| {
            egui::Button::new(name).shortcut_text(keymap::text(&ctx, command))
        };
        if ui.add(item("New", Command::New)).clicked() {
            self.request(Pending::New);
        }
        if ui
            .button("Open MusiRaw")
            .on_hover_text("The simple program for Raw-style songs")
            .clicked()
        {
            self.open_musiraw();
            ui.close();
        }
        ui.menu_button("New from template", |ui| self.template_menu(ui));
        if ui.add(item("Open…", Command::Open)).clicked() {
            self.request(Pending::Open(None));
        }
        ui.menu_button("Open recent", |ui| self.recent_menu(ui));
        let dir = self.doc.dir().map(Path::to_path_buf);
        if ui
            .add_enabled(dir.is_some(), egui::Button::new("Open song folder"))
            .on_disabled_hover_text("Save the song first")
            .clicked()
        {
            if let Some(dir) = dir {
                if let Err(e) = notices::show_in_folder(&dir) {
                    self.win
                        .notices
                        .error(format!("Could not open the folder: {e}"));
                }
            }
            ui.close();
        }
        if ui.button("Start window…").clicked() {
            self.win.start.open = true;
            ui.close();
        }
        ui.separator();
        if ui.add(item("Save", Command::Save)).clicked() {
            self.save();
        }
        if ui.add(item("Save as…", Command::SaveAs)).clicked() {
            self.save_as();
        }
        if ui
            .button("Versions…")
            .on_hover_text("Save named versions of the song and go back to them")
            .clicked()
        {
            self.win.versions.open = true;
            ui.close();
        }
        ui.separator();
        if ui.button("Export audio…").clicked() {
            self.win.export_dialog.open = true;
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
        if ui
            .button("Import DAWproject…")
            .on_hover_text("Open a song from Bitwig, Studio One, Cubase and others (.dawproject)")
            .clicked()
        {
            self.import_dawproject();
            ui.close();
        }
        if ui
            .button("Import LMMS song…")
            .on_hover_text("Tracks, notes, beats and samples of an LMMS song (.mmp, .mmpz)")
            .clicked()
        {
            self.import_lmms();
            ui.close();
        }
        if ui
            .button("Export DAWproject…")
            .on_hover_text("Tracks, clips, notes, audio, tempo and markers for other DAWs")
            .clicked()
        {
            self.export_dawproject();
            ui.close();
        }
        ui.separator();
        if ui.button("Quit").clicked() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// The "Edit" menu.
    fn edit_menu(&mut self, ui: &mut egui::Ui) {
        let undo = self.doc.undo_label();
        if ui
            .add_enabled(
                undo.is_some(),
                egui::Button::new(format!("Undo {}", undo.unwrap_or("")))
                    .shortcut_text(keymap::text(ui.ctx(), Command::Undo)),
            )
            .clicked()
        {
            self.undo();
        }
        let redo = self.doc.redo_label();
        if ui
            .add_enabled(
                redo.is_some(),
                egui::Button::new(format!("Redo {}", redo.unwrap_or("")))
                    .shortcut_text(keymap::text(ui.ctx(), Command::Redo)),
            )
            .clicked()
        {
            self.redo();
        }
        if ui
            .button("Undo history…")
            .on_hover_text("Every step of this session; click one to go back to it")
            .clicked()
        {
            self.win.history = true;
            ui.close();
        }
        if ui
            .button("Song notes…")
            .on_hover_text("Ideas, to-do list, credits: saved with the song")
            .clicked()
        {
            self.win.song_notes.open = true;
            ui.close();
        }
        ui.separator();
        let range = self.doc.project.loop_range.filter(|(a, b)| b > a);
        if ui
            .add_enabled(range.is_some(), egui::Button::new("Insert time"))
            .on_hover_text(
                "Insert empty time as long as the loop range at its start: everything \
                 after it moves right (clips across the start are split)",
            )
            .clicked()
        {
            if let Some((a, b)) = range {
                let p = musiton_project::time_edit::insert_time(
                    &self.doc.project,
                    a,
                    b.0 - a.0,
                    &|id| self.file_rate(id),
                );
                self.replace_project(p, "Inserted time");
            }
            ui.close();
        }
        if ui
            .add_enabled(range.is_some(), egui::Button::new("Duplicate time"))
            .on_hover_text(
                "Play the loop range twice: its clips, automation, chords and tempo \
                 changes are copied right after it, the rest moves right",
            )
            .clicked()
        {
            if let Some((a, b)) = range {
                let p =
                    musiton_project::time_edit::duplicate_time(&self.doc.project, a, b, &|id| {
                        self.file_rate(id)
                    });
                self.replace_project(p, "Duplicated time");
            }
            ui.close();
        }
        ui.separator();
        if ui
            .add_enabled(
                !self.capture.is_empty(),
                egui::Button::new("Capture automation"),
            )
            .on_hover_text("Turns the knob and fader moves of the last playback into automation")
            .clicked()
        {
            self.capture_automation();
            ui.close();
        }
    }

    /// The "Options" menu.
    fn options_menu(&mut self, ui: &mut egui::Ui) {
        if ui.button("Settings…").clicked() {
            self.win.settings_dialog.open = true;
            ui.close();
        }
        if ui.button("Plugins…").clicked() {
            self.plugins.installed.open = true;
            ui.close();
        }
        if ui.button("Audio settings…").clicked() {
            self.win.audio_dialog.open(&self.settings.audio);
            ui.close();
        }
        if ui.button("MIDI controller…").clicked() {
            self.win.controller = true;
            ui.close();
        }
        ui.checkbox(&mut self.transport.test_tone, "Test tone")
            .on_hover_text("Play a quiet 440 Hz sine to check the audio output");
        #[cfg(feature = "link")]
        {
            let mut on = self.link.as_ref().is_some_and(|l| l.enabled());
            let peers = self.link.as_ref().map_or(0, |l| l.peers());
            if ui
                .checkbox(&mut on, format!("Ableton Link ({peers} connected)"))
                .on_hover_text("Share tempo and play / stop with other apps on the network")
                .changed()
            {
                let bpm = self.doc.project.tempo.bpm_at(0.0);
                self.link
                    .get_or_insert_with(|| link::LinkSync::new(bpm))
                    .set_enabled(on);
            }
        }
        if ui.button("Sound library…").clicked() {
            self.win.library.open = true;
            ui.close();
        }
        if ui
            .button("Plugin downloads…")
            .on_hover_text("Free open-source plugins, one click to install")
            .clicked()
        {
            self.win.plugin_downloads.open = true;
            ui.close();
        }
        self.profile_menu(ui);
    }

    /// The "Help" menu.
    fn help_menu(&mut self, ui: &mut egui::Ui) {
        let keys = keymap::text(ui.ctx(), Command::Search);
        let search = egui::Button::new("Command search…").shortcut_text(keys);
        if ui.add(search).clicked() {
            self.win.command_search.open();
            ui.close();
        }
        if ui
            .button("Learning book…")
            .on_hover_text("How to make music with Musiton, page by page")
            .clicked()
        {
            self.win.learning_book.open = true;
            ui.close();
        }
        if ui.button("Open demo song").clicked() {
            self.open_demo();
        }
        if ui.button("Keyboard shortcuts…").clicked() {
            self.win.shortcuts = true;
            ui.close();
        }
        if ui.button("Check for updates…").clicked() {
            self.win.updater.check(true);
            ui.close();
        }
    }

    /// The "New from template" menu.
    fn template_menu(&mut self, ui: &mut egui::Ui) {
        for group in templates::GROUPS {
            ui.menu_button(group, |ui| {
                for (i, t) in templates::TEMPLATES.iter().enumerate() {
                    if t.group == group && ui.button(t.name).on_hover_text(t.description).clicked()
                    {
                        self.request(Pending::Template(i));
                        ui.close();
                    }
                }
            });
        }
    }

    /// The "Open recent" menu.
    fn recent_menu(&mut self, ui: &mut egui::Ui) {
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
    }
}

/// Dialogs and tool windows and whether they are open.
#[derive(Default)]
pub(crate) struct Windows {
    /// Help → Keyboard shortcuts.
    pub(crate) shortcuts: bool,
    pub(crate) shortcut_editor: musiton_ui::shortcuts::ShortcutEditor,
    /// Show the undo history window.
    pub(crate) history: bool,
    /// Edit → Song notes.
    pub(crate) song_notes: crate::song_notes::SongNotes,
    /// Click on "CPU" or View → Load.
    pub(crate) load: crate::app_load::LoadWindow,
    pub(crate) learning_book: crate::learning_book::LearningBook,
    /// The MIDI controller window is open.
    pub(crate) controller: bool,
    pub(crate) start: crate::start::StartWindow,
    pub(crate) notices: crate::notices::Notices,
    /// Keys chosen for the song (`Document::serial`), waiting for the answer whether its
    /// notes move along.
    pub(crate) new_keys: Option<(u64, musiton_core::scale::SongKeys)>,
    pub(crate) updater: crate::update::Updater,
    pub(crate) library: crate::library::Dialog,
    /// Options → Plugin downloads.
    pub(crate) plugin_downloads: crate::plugin_downloads::Dialog,
    /// The Ctrl+K command search.
    pub(crate) command_search: crate::command_search::CommandSearch,
    pub(crate) relink: crate::relink::RelinkDialog,
    pub(crate) versions: crate::versions::VersionsDialog,
    pub(crate) audio_dialog: crate::AudioDialog,
    pub(crate) export_dialog: crate::export_dialog::ExportDialog,
    pub(crate) settings_dialog: crate::settings_dialog::SettingsDialog,
}
