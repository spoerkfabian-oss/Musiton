//! Edit → Song notes: the text the user keeps with the song (ideas, to-do list, credits).

use eframe::egui;
use musiton_project::Edit;

/// The window and whether it is being typed in.
#[derive(Default)]
pub(crate) struct SongNotes {
    pub(crate) open: bool,
    /// Further changes join the undo step of the first one until the field is left.
    typing: bool,
    /// Shown in the last frame (the field takes the keyboard when the window opens).
    shown: bool,
}

impl crate::App {
    pub(crate) fn song_notes_window(&mut self, ctx: &egui::Context) {
        let opened = self.win.song_notes.open && !self.win.song_notes.shown;
        self.win.song_notes.shown = self.win.song_notes.open;
        if !self.win.song_notes.open {
            return;
        }
        let mut text = self.doc.project.notepad.clone();
        let window = egui::Window::new("Song notes")
            .open(&mut self.win.song_notes.open)
            .default_pos([420.0, 130.0])
            .default_size([360.0, 300.0])
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add_sized(
                            ui.available_size(),
                            egui::TextEdit::multiline(&mut text)
                                .hint_text("Ideas, to-do list, credits … (saved with the song)"),
                        )
                    })
                    .inner
            });
        let Some(field) = window.and_then(|w| w.inner) else {
            return;
        };
        if opened {
            field.request_focus();
        }
        if field.changed() {
            let merge = self.win.song_notes.typing;
            if let Err(e) = self.doc.perform(Edit::SetNotepad(text), merge) {
                self.set_status(format!("Edit failed: {e}"));
            }
        }
        self.win.song_notes.typing =
            field.has_focus() && (field.changed() || self.win.song_notes.typing);
    }
}
