//! The window with every shortcut: choose a set, change single keys, look up what the mouse
//! does.

use egui::{Align, Button, Event, Key, Layout, RichText, ScrollArea, Ui};

use crate::keymap::{self, Chord, Command, KeySet, KeySettings, Scope, COMMANDS};

/// What the mouse does, and the keys that cannot be changed: (action of the hand, result).
const MOUSE: &[(&str, &str)] = &[
    ("Click (automation view)", "Add automation point"),
    ("Right-click point", "Delete automation point"),
    (
        "Alt+drag (automation view)",
        "Bend the curve between two points",
    ),
    (
        "Ctrl+C / Ctrl+X / Ctrl+V",
        "Copy / cut / paste clips (pasted at the playhead, onto the selected track)",
    ),
    ("Alt+drag clip", "Make a linked copy"),
    ("Alt+drag clip's right edge", "Repeat the clip"),
    ("Shift/Ctrl+click", "Add a clip to the selection"),
    (
        "Drag on empty lane space",
        "Select clips in a rectangle (Shift/Ctrl: add)",
    ),
    ("Drag clip", "Move (also to another track of the same kind)"),
    ("Drag clip edge", "Trim"),
    ("Drag white handle", "Fade in / fade out"),
    ("Right-click clip", "Clip gain"),
    (
        "Ctrl+mouse wheel / two fingers apart or together",
        "Zoom timeline",
    ),
    (
        "Ctrl++ / Ctrl+- / Ctrl+0",
        "Everything bigger / smaller / normal size",
    ),
    ("Shift+mouse wheel", "Scroll timeline sideways"),
    ("Mouse wheel", "Scroll tracks"),
    ("Click on ruler", "Move playhead"),
    ("Tempo lane: click", "Add a tempo change"),
    (
        "Tempo lane: drag point",
        "Move a tempo change (time and BPM)",
    ),
    (
        "Tempo lane: double-click point",
        "Ramp to the next tempo on/off",
    ),
    ("Tempo lane: right-click point", "Delete a tempo change"),
    (
        "Piano roll: Ctrl+C / Ctrl+X / Ctrl+V",
        "Copy / cut / paste notes (pasted at the mouse)",
    ),
    ("Piano roll: Alt+drag note", "Copy the selected notes"),
    (
        "Piano roll: Shift/Ctrl+drag on empty space",
        "Select notes in a rectangle (also in the drawing tools)",
    ),
    ("Piano roll: click (Draw tool)", "Add a note"),
    (
        "Piano roll: Alt+drag note end",
        "Stretch the selected notes as one phrase",
    ),
    (
        "Piano roll: right-click note",
        "Menu of the note (slides, vibrato)",
    ),
    ("Piano roll: Shift+right-click note", "Delete note"),
    ("Takes row: drag", "Use this take for the range (comping)"),
    ("Takes row: click a piece", "Use this take for that piece"),
    ("Steps: click / drag", "Turn steps on or off"),
    ("Steps: Shift+click", "Accent a step (velocity 127)"),
    (
        "Piano roll lane: drag",
        "Draw controller values (Lane = a controller)",
    ),
    ("Piano roll lane: right-drag", "Erase controller values"),
];

/// A key press that was refused or needs an answer.
enum Notice {
    /// The key has a fixed meaning.
    Reserved(&'static str),
    /// Other commands use the key.
    Taken(Chord, Vec<Command>),
}

/// The content of the shortcuts window.
#[derive(Default)]
pub struct ShortcutEditor {
    /// The command whose key is being chosen.
    choosing: Option<Command>,
    notice: Option<Notice>,
}

impl ShortcutEditor {
    /// Draws the lists; changes go into `settings`.
    pub fn ui(&mut self, ui: &mut Ui, settings: &mut KeySettings) {
        if self.choosing.is_some() {
            keymap::rest(ui.ctx());
            self.read_key(ui, settings);
        }
        ui.horizontal(|ui| {
            ui.label("Keys like in");
            for set in KeySet::ALL {
                let chosen = settings.set == set;
                if ui.selectable_label(chosen, set.name()).clicked() && !chosen {
                    settings.set = set;
                    self.stop();
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let all = Button::new("Restore the set");
                if ui
                    .add_enabled(settings.any_changed(), all)
                    .on_hover_text("Forget your own keys in this set")
                    .clicked()
                {
                    settings.restore_set();
                    self.stop();
                }
            });
        });
        ui.weak("Click a key to change it. Copy, cut and paste are always Ctrl+C, Ctrl+X, Ctrl+V.");
        ui.separator();
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for (scope, title) in [
                (Scope::Everywhere, "Everywhere"),
                (Scope::Song, "Tracks and clips"),
                (Scope::PianoRoll, "Piano roll (mouse over it)"),
            ] {
                ui.add_space(6.0);
                ui.label(crate::look::title(title));
                for info in COMMANDS.iter().filter(|i| i.scope == scope) {
                    self.row(ui, settings, info.command);
                }
            }
            ui.add_space(10.0);
            ui.label(crate::look::title("Mouse"));
            egui::Grid::new("mouse")
                .num_columns(2)
                .spacing([24.0, 4.0])
                .show(ui, |ui| {
                    for (hand, action) in MOUSE {
                        ui.label(*hand);
                        ui.weak(*action);
                        ui.end_row();
                    }
                });
        });
    }

    /// One command: its name, its keys and what can be done with them.
    fn row(&mut self, ui: &mut Ui, settings: &mut KeySettings, command: Command) {
        let choosing = self.choosing == Some(command);
        ui.horizontal(|ui| {
            ui.label(command.info().name);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                // Room for the scroll bar.
                ui.add_space(12.0);
                if choosing {
                    if ui.button("Cancel").clicked() {
                        self.stop();
                    }
                    if ui.button("No key").clicked() {
                        settings.assign(command, None);
                        self.stop();
                    }
                    if self.notice.is_none() {
                        ui.colored_label(crate::look::BRIGHT, "Press the new key…");
                    }
                    return;
                }
                if settings.is_changed(command)
                    && ui
                        .small_button("Undo")
                        .on_hover_text("Back to the key of the set")
                        .clicked()
                {
                    settings.restore(command);
                }
                let names: Vec<_> = settings.chords(command);
                let names: Vec<_> = names.iter().map(Chord::to_string).collect();
                let text = match names.join(" / ") {
                    none if none.is_empty() => RichText::new("none").weak(),
                    keys if settings.is_changed(command) => RichText::new(keys).strong(),
                    keys => RichText::new(keys),
                };
                let button = ui.push_id(command.info().id, |ui| {
                    ui.add(Button::new(text).min_size(egui::vec2(90.0, 0.0)))
                });
                if button.inner.clicked() {
                    // Without the keyboard: Space would press the button again.
                    button.inner.surrender_focus();
                    self.choosing = Some(command);
                    self.notice = None;
                }
            });
        });
        if choosing {
            self.answer(ui, settings, command);
        }
    }

    /// Says why a key was not taken, and asks when it is in use.
    fn answer(&mut self, ui: &mut Ui, settings: &mut KeySettings, command: Command) {
        let mut take = None;
        match &self.notice {
            Some(Notice::Reserved(why)) => {
                ui.colored_label(ui.visuals().warn_fg_color, *why);
            }
            Some(Notice::Taken(chord, others)) => {
                let names: Vec<_> = others.iter().map(|c| c.info().name).collect();
                ui.horizontal_wrapped(|ui| {
                    let text = format!("{chord} is already used: {}.", names.join(", "));
                    ui.colored_label(ui.visuals().warn_fg_color, text);
                    if ui.button(format!("Use {chord} here instead")).clicked() {
                        take = Some(*chord);
                    }
                });
            }
            None => {}
        }
        if let Some(chord) = take {
            settings.assign(command, Some(chord));
            self.stop();
        }
    }

    /// Takes the next key press as the new key.
    fn read_key(&mut self, ui: &Ui, settings: &mut KeySettings) {
        let Some(command) = self.choosing else {
            return;
        };
        let mut chord = None;
        ui.input_mut(|i| {
            i.events.retain(|e| {
                match e {
                    Event::Key {
                        key,
                        modifiers,
                        pressed: true,
                        repeat: false,
                        ..
                    } => chord = Some(Chord::new(*key, *modifiers)),
                    // Ctrl+C, Ctrl+X and Ctrl+V arrive like this.
                    Event::Copy => chord = Chord::parse("Ctrl+C"),
                    Event::Cut => chord = Chord::parse("Ctrl+X"),
                    Event::Paste(_) => chord = Chord::parse("Ctrl+V"),
                    _ => return true,
                }
                false
            });
        });
        let Some(chord) = chord else {
            return;
        };
        if chord.key == Key::Escape {
            self.stop();
            return;
        }
        let others = settings.clashes(command, chord);
        if let Some(why) = chord.reserved() {
            self.notice = Some(Notice::Reserved(why));
        } else if !others.is_empty() {
            self.notice = Some(Notice::Taken(chord, others));
        } else {
            settings.assign(command, Some(chord));
            self.stop();
        }
    }

    /// Ends choosing a key.
    pub fn stop(&mut self) {
        *self = Self::default();
    }
}
