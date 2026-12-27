//! Clips that follow the chord lane (see [`musiton_project::accompany`]): the menu that
//! makes a clip one, and the bar with its settings above the notes in the piano roll.

use egui::Ui;
use musiton_core::ids::TrackId;
use musiton_project::accompany::{Accompany, Energy, Part, MAX_OCTAVE, STYLES};
use musiton_project::{Clip, Edit, MidiClip, Project};

use crate::chord_lane::detect_chords;
use crate::UiAction;

/// The clip's title: accompaniments say what they play.
pub fn title(track: &str, clip: &MidiClip) -> String {
    match &clip.accompany {
        Some(a) => format!("{track} · {} ({})", a.part.name(), a.style),
        None => track.to_owned(),
    }
}

fn set(track: TrackId, clip: &MidiClip, new: Option<Accompany>) -> Edit {
    let clip = MidiClip {
        accompany: new,
        ..clip.clone()
    };
    Edit::ReplaceClip {
        track,
        clip: Clip::Midi(clip),
    }
}

fn step(edit: Edit) -> UiAction {
    UiAction::Edit { edit, merge: false }
}

/// The menu entry that lets `clip` follow the chord lane. An empty lane is filled from the
/// notes of the song first.
pub fn menu(ui: &mut Ui, project: &Project, track: TrackId, clip: &MidiClip) -> Option<UiAction> {
    let mut action = None;
    let button = ui.menu_button("Follow the chords", |ui| {
        let found = if project.chords.is_empty() {
            detect_chords(project)
        } else {
            Vec::new()
        };
        let any = !project.chords.is_empty() || !found.is_empty();
        for (part, name) in Part::ALL {
            let on = clip.accompany.as_ref().is_some_and(|a| a.part == part);
            if ui
                .add_enabled(any, egui::Button::selectable(on, name))
                .clicked()
            {
                let new = match &clip.accompany {
                    Some(a) => Accompany { part, ..a.clone() },
                    None => Accompany::new(part, project.genre.as_deref()),
                };
                let mut edits = Vec::new();
                if !found.is_empty() {
                    edits.push(Edit::SetChords(found.clone()));
                }
                edits.push(set(track, clip, Some(new)));
                action = Some(step(Edit::Batch(edits)));
                ui.close();
            }
        }
        if !any {
            ui.weak("The song has no chords yet: turn on\nView → Chords and double-click there.");
        }
        if clip.accompany.is_some() && keep(ui).clicked() {
            action = Some(step(set(track, clip, None)));
            ui.close();
        }
    });
    button.response.on_hover_text(
        "Fills the clip with a bass, chords or an arpeggio from the chord lane. It plays along \
         when the chords change, until you change its notes yourself",
    );
    action
}

fn keep(ui: &mut Ui) -> egui::Response {
    ui.button("Keep as my notes").on_hover_text(
        "The notes stay as they are and no longer follow the chords (changing one by hand \
         does the same)",
    )
}

/// The settings of an accompaniment, in one row.
pub fn bar(ui: &mut Ui, project: &Project, track: TrackId, clip: &MidiClip) -> Option<UiAction> {
    let now = clip.accompany.as_ref()?;
    let mut new = now.clone();
    let mut own = false;
    ui.horizontal(|ui| {
        ui.label("Follows the chords:");
        for (part, name) in Part::ALL {
            ui.selectable_value(&mut new.part, part, name);
        }
        ui.separator();
        ui.label("Style");
        egui::ComboBox::from_id_salt("accompany_style")
            .width(80.0)
            .selected_text(&now.style)
            .show_ui(ui, |ui| {
                for s in STYLES {
                    ui.selectable_value(&mut new.style, s.name.to_owned(), s.name);
                }
            });
        ui.separator();
        for (energy, name) in Energy::ALL {
            ui.selectable_value(&mut new.energy, energy, name);
        }
        ui.separator();
        ui.label("Octave");
        ui.add(
            egui::DragValue::new(&mut new.octave)
                .range(-MAX_OCTAVE..=MAX_OCTAVE)
                .speed(0.05),
        );
        ui.separator();
        own = keep(ui).clicked();
        if project.chords.is_empty() {
            ui.colored_label(ui.visuals().warn_fg_color, "The chord lane is empty");
        }
    });
    if own {
        return Some(step(set(track, clip, None)));
    }
    (new != *now).then(|| step(set(track, clip, Some(new))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_names_part_and_style() {
        let mut clip = MidiClip::default();
        assert_eq!(title("Low", &clip), "Low");
        clip.accompany = Some(Accompany::new(Part::Bass, Some("house")));
        assert_eq!(title("Low", &clip), "Low · Bass (House)");
    }
}
