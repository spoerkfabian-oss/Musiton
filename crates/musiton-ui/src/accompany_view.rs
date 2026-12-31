//! Accompaniments: clips that follow the chord lane, or play drums (see [`musiton_project::accompany`]): the menu that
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

/// Whether `track` can play `part`: a beat needs drums.
fn suits(project: &Project, track: TrackId, part: Part) -> bool {
    let mut tracks = project.tracks.iter();
    part != Part::Drums || tracks.any(|t| t.id == track && t.has_drum_kit())
}

const NO_DRUMS: &str =
    "For tracks with a drum synth, a drum rack or a drum kit. If a plugin plays \
                        your drums, put \"Drums\" into the track's name";

/// The menu entry that makes `clip` an accompaniment. An empty chord lane is filled from the
/// notes of the song first.
pub fn menu(ui: &mut Ui, project: &Project, track: TrackId, clip: &MidiClip) -> Option<UiAction> {
    let mut action = None;
    let button = ui.menu_button("Accompaniment", |ui| {
        let found = if project.chords.is_empty() {
            detect_chords(project)
        } else {
            Vec::new()
        };
        let any = !project.chords.is_empty() || !found.is_empty();
        for (part, name) in Part::ALL {
            let on = clip.accompany.as_ref().is_some_and(|a| a.part == part);
            let drums = part == Part::Drums;
            let can = suits(project, track, part) && (any || drums);
            let button = ui.add_enabled(can, egui::Button::selectable(on, name));
            let why = if drums { NO_DRUMS } else { NO_CHORDS };
            if button.on_disabled_hover_text(why).clicked() {
                let new = match &clip.accompany {
                    Some(a) => Accompany { part, ..a.clone() },
                    None => Accompany::new(part, project.genre.as_deref()),
                };
                let mut edits = Vec::new();
                if !found.is_empty() && !drums {
                    edits.push(Edit::SetChords(found.clone()));
                }
                edits.push(set(track, clip, Some(new)));
                action = Some(step(Edit::Batch(edits)));
                ui.close();
            }
        }
        if !any {
            ui.weak(NO_CHORDS);
        }
        if clip.accompany.is_some() && keep(ui).clicked() {
            action = Some(step(set(track, clip, None)));
            ui.close();
        }
    });
    button.response.on_hover_text(
        "Fills the clip with a bass, chords or an arpeggio from the chord lane, or with a beat. \
         It plays along when the song changes, until you change its notes yourself",
    );
    action
}

const NO_CHORDS: &str =
    "The song has no chords yet: turn on\nView → Chords and double-click there.";

fn keep(ui: &mut Ui) -> egui::Response {
    ui.button("Keep as my notes").on_hover_text(
        "The notes stay as they are and no longer follow the song (changing one by hand \
         does the same)",
    )
}

/// The settings of an accompaniment, in one row.
pub fn bar(ui: &mut Ui, project: &Project, track: TrackId, clip: &MidiClip) -> Option<UiAction> {
    let now = clip.accompany.as_ref()?;
    let mut new = now.clone();
    let mut own = false;
    ui.horizontal(|ui| {
        ui.label("Accompaniment");
        for (part, name) in Part::ALL {
            let on = new.part == part;
            let button = egui::Button::selectable(on, name);
            let drums = part == Part::Drums;
            let can = suits(project, track, part) && (drums || !project.chords.is_empty());
            let button = ui.add_enabled(on || can, button);
            let why = if drums { NO_DRUMS } else { NO_CHORDS };
            if button.on_disabled_hover_text(why).clicked() {
                new.part = part;
            }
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
        if now.part != Part::Drums {
            ui.label("Octave");
            ui.add(
                egui::DragValue::new(&mut new.octave)
                    .range(-MAX_OCTAVE..=MAX_OCTAVE)
                    .speed(0.05),
            );
            ui.separator();
        }
        own = keep(ui).clicked();
        if project.chords.is_empty() && now.part != Part::Drums {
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
