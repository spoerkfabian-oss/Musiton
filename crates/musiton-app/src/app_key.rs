//! Changing the song's key, and asking whether the notes move along.

use super::*;
use musiton_core::scale::SongKeys;
use musiton_project::keys::transpose_edits;
use musiton_project::{Edit, Project};

/// The edit that gives the song the keys `new`, with its notes and chords moved along when
/// `move_notes`: one undo step.
pub(crate) fn key_edit(p: &Project, new: SongKeys, move_notes: bool) -> Edit {
    if !move_notes {
        return Edit::SetKeys(new);
    }
    let mut edits = transpose_edits(p, &new);
    edits.push(Edit::SetKeys(new));
    Edit::Batch(edits)
}

impl App {
    /// The user chose the keys `new`: asks about the notes first when some would move.
    pub(crate) fn change_keys(&mut self, new: SongKeys) {
        if transpose_edits(&self.doc.project, &new).is_empty() {
            self.set_keys(new, false);
        } else {
            self.win.new_keys = Some((self.doc.serial, new));
        }
    }

    fn set_keys(&mut self, new: SongKeys, move_notes: bool) {
        let edit = key_edit(&self.doc.project, new, move_notes);
        if let Err(e) = self.doc.perform(edit, false) {
            self.set_status(format!("Changing the key failed: {e}"));
        }
    }

    /// "Move the notes to the new key too?"
    pub(crate) fn key_question(&mut self, ctx: &egui::Context) {
        let Some((song, _)) = &self.win.new_keys else {
            return;
        };
        if *song != self.doc.serial {
            self.win.new_keys = None;
            return;
        }
        let mut answer = None;
        let modal = egui::Modal::new(egui::Id::unique("move_notes")).show(ctx, |ui| {
            ui.set_max_width(360.0);
            ui.heading("Move the notes to the new key too?");
            ui.label(
                "Moved notes keep their place in the scale: the melody stays the same, only \
                 in the other key. Drums and audio stay as they are.",
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("Move notes").clicked() {
                    answer = Some(Some(true));
                }
                if ui.button("Keep notes").clicked() {
                    answer = Some(Some(false));
                }
                if ui.button("Cancel").clicked() {
                    answer = Some(None);
                }
            });
        });
        if answer.is_none() && modal.should_close() {
            answer = Some(None);
        }
        if let Some(answer) = answer {
            let new = self.win.new_keys.take();
            if let (Some((_, new)), Some(move_notes)) = (new, answer) {
                self.set_keys(new, move_notes);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_core::scale::KeyMark;
    use musiton_project::{Clip, UndoStack};

    #[test]
    fn a_key_change_with_its_notes_is_one_undo_step() {
        let mut p = crate::templates::TEMPLATES
            .iter()
            .find(|t| t.name == "House")
            .map(|t| (t.build)())
            .unwrap();
        let key = |root, scale| {
            SongKeys::from(vec![KeyMark {
                tick: musiton_core::Tick(0),
                root,
                scale,
            }])
        };
        p.keys = key(9, 1);
        let before = p.clone();
        let pitches = |p: &Project| -> Vec<Vec<u8>> {
            let clips = p.tracks.iter().flat_map(|t| &t.clips);
            clips
                .map(|c| match c {
                    Clip::Midi(m) => m.notes.iter().map(|n| n.pitch).collect(),
                    Clip::Audio(_) => Vec::new(),
                })
                .collect()
        };
        let mut undo = UndoStack::default();
        let keep = key_edit(&p, key(11, 1), false);
        undo.perform(&mut p, keep, false).unwrap();
        assert_eq!(pitches(&p), pitches(&before));
        undo.undo(&mut p).unwrap();
        let moved = key_edit(&p, key(11, 1), true);
        undo.perform(&mut p, moved, false).unwrap();
        // The keys are up two semitones; the drums stay.
        let (old, new) = (pitches(&before), pitches(&p));
        let steps: Vec<i32> = old
            .iter()
            .zip(&new)
            .map(|(a, b)| i32::from(b[0]) - i32::from(a[0]))
            .collect();
        assert_eq!(steps, [2, 2, 0]);
        undo.undo(&mut p).unwrap();
        assert_eq!(p, before);
    }
}
