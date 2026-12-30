//! What belongs to every single note: the lane with a bar per note, and the sliders in the
//! notes' right-click menu.

use egui::Ui;
use musiton_core::ids::TrackId;
use musiton_project::{MidiClip, Note};

use super::PianoRoll;
use crate::UiAction;

/// What the lane under the notes shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Lane {
    /// How hard each note is struck.
    #[default]
    Velocity,
    /// How often each note is played.
    Chance,
    /// Each note's own pan.
    Pan,
    /// Each note's own filter.
    Filter,
    /// A controller.
    Cc(u8),
}

impl Lane {
    /// The lanes with a bar per note, and what they are for.
    pub(super) const OF_NOTES: [(Lane, &'static str); 4] = [
        (Lane::Velocity, "How hard each note is struck"),
        (
            Lane::Chance,
            "How often each note is played: a note at half height is left out in half of the \
             rounds",
        ),
        (
            Lane::Pan,
            "Where each note is heard: up is right, down is left",
        ),
        (
            Lane::Filter,
            "Down makes a note darker (only the lows are left), up makes it thinner",
        ),
    ];

    pub(super) fn name(self) -> &'static str {
        match self {
            Lane::Velocity => "Velocity",
            Lane::Chance => "Chance",
            Lane::Pan => "Pan",
            Lane::Filter => "Filter",
            Lane::Cc(_) => "Controller",
        }
    }

    /// Where bars start, from 0 to 1.
    pub(super) fn rest(self) -> f32 {
        match self {
            Lane::Pan | Lane::Filter => 0.5,
            _ => 0.0,
        }
    }

    /// Value of `n` in this lane, from 0 to 1.
    pub(super) fn level(self, n: &Note) -> f32 {
        let around = |x: i8| 0.5 + f32::from(x) / 200.0;
        match self {
            Lane::Chance => 1.0 - f32::from(n.skip.min(100)) / 100.0,
            Lane::Pan => around(n.shade.pan),
            Lane::Filter => around(n.shade.tone),
            Lane::Velocity | Lane::Cc(_) => f32::from(n.velocity) / 127.0,
        }
    }

    pub(super) fn set_level(self, n: &mut Note, level: f32) {
        let around = || {
            let x = ((level - 0.5) * 200.0).round().clamp(-100.0, 100.0) as i8;
            // The middle is easy to hit.
            if x.abs() < 6 {
                0
            } else {
                x
            }
        };
        match self {
            // A note that is never played would only be confusing.
            Lane::Chance => n.skip = 100 - (level * 100.0).round().clamp(1.0, 100.0) as u8,
            Lane::Pan => n.shade.pan = around(),
            Lane::Filter => n.shade.tone = around(),
            Lane::Velocity | Lane::Cc(_) => {
                n.velocity = (level * 127.0).round().clamp(1.0, 127.0) as u8;
            }
        }
    }
}

impl PianoRoll {
    /// Chance, pan and filter of the selected notes.
    pub(super) fn own_sliders(
        &mut self,
        ui: &mut Ui,
        track: TrackId,
        clip: &MidiClip,
        actions: &mut Vec<UiAction>,
    ) {
        let sel = self.sel();
        let Some(first) = sel.first().and_then(|&i| clip.notes.get(i)) else {
            return;
        };
        let old = (100 - first.skip.min(99), first.shade);
        let (mut chance, mut shade) = old;
        ui.add(
            egui::Slider::new(&mut chance, 1..=100)
                .suffix(" %")
                .text("Chance"),
        )
        .on_hover_text("How often the note is played: at 50 % it is left out half of the time");
        ui.add(egui::Slider::new(&mut shade.pan, -100..=100).text("Pan"))
            .on_hover_text("-100 is left, 100 is right");
        ui.add(egui::Slider::new(&mut shade.tone, -100..=100).text("Filter"))
            .on_hover_text("Below 0 the note gets darker, above 0 thinner");
        if (chance, shade) == old {
            return;
        }
        let mut notes = clip.notes.clone();
        for &i in &sel {
            let Some(n) = notes.get_mut(i) else { continue };
            // Only what was moved: the others may differ from note to note.
            if chance != old.0 {
                n.skip = 100 - chance;
            }
            if shade.pan != old.1.pan {
                n.shade.pan = shade.pan;
            }
            if shade.tone != old.1.tone {
                n.shade.tone = shade.tone;
            }
        }
        let merge = self.sliding.as_ref() == Some(&clip.notes);
        self.sliding = Some(notes.clone());
        let mut action = Self::commit(track, clip, notes);
        if let UiAction::Edit { merge: m, .. } = &mut action {
            *m = merge;
        }
        actions.push(action);
    }
}
