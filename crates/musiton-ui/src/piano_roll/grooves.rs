//! The piano roll's "Groove" menu.

use egui::Ui;
use musiton_core::ids::TrackId;
use musiton_core::TimeSig;
use musiton_project::groove::{Groove, READY};
use musiton_project::{MidiClip, Note};

use super::PianoRoll;
use crate::UiAction;

/// The groove used last. While its notes are unchanged, another groove or amount starts
/// from the notes before it, so grooves can be tried one after the other.
#[derive(Debug, Clone)]
pub(super) struct Worn {
    groove: Groove,
    before: Vec<Note>,
    /// The clip after it.
    after: MidiClip,
    idx: Vec<usize>,
    /// It changed something: the next one joins its undo step.
    changed: bool,
}

impl PianoRoll {
    pub(super) fn groove_menu(
        &mut self,
        ui: &mut Ui,
        track: TrackId,
        clip: &MidiClip,
        sig: TimeSig,
        actions: &mut Vec<UiAction>,
    ) {
        self.keep_worn(clip);
        let percent = |v: f64, _| format!("{:.0} %", v * 100.0);
        let mut amount = self.groove_amount;
        for (value, text) in [
            (&mut amount.timing, "Timing"),
            (&mut amount.velocity, "Velocity"),
        ] {
            let slider = egui::Slider::new(value, 0.0..=1.0).text(text);
            ui.add(slider.custom_formatter(percent));
        }
        let turned = amount != self.groove_amount;
        self.groove_amount = amount;
        let worn = self.worn.as_ref().map(|w| w.groove.clone());
        let is_worn = |g: &Groove| worn.as_ref() == Some(g);
        let mut wanted = worn.clone().filter(|_| turned);
        ui.separator();
        for r in &READY {
            let g = Groove::from(r);
            if ui
                .selectable_label(is_worn(&g), r.0)
                .on_hover_text(r.1)
                .clicked()
            {
                wanted = Some(g);
            }
        }
        ui.separator();
        let mut delete = None;
        let own = egui::ScrollArea::vertical().max_height(120.0);
        own.show(ui, |ui| {
            for (i, g) in self.grooves.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui.selectable_label(is_worn(g), &g.name).clicked() {
                        wanted = Some(g.clone());
                    }
                    if ui
                        .small_button("×")
                        .on_hover_text("Forget this groove")
                        .clicked()
                    {
                        delete = Some(i);
                    }
                });
            }
        });
        if let Some(i) = delete {
            self.grooves.remove(i);
        }
        let keep = ui
            .add_enabled(
                !clip.notes.is_empty(),
                egui::Button::new("Keep this clip's groove"),
            )
            .on_hover_text(
                "Remembers when and how loud the notes of this clip are played, so that other \
                 clips can play the same way (in every song)",
            );
        if keep.clicked() {
            let free = |n: &String| self.grooves.iter().all(|g| g.name != *n);
            let mut names = (1..).map(|i| format!("{} {i}", self.track_name));
            let name = names.find(free).unwrap_or_default();
            self.grooves.extend(Groove::of(
                &clip.notes,
                clip.length.0,
                sig.ticks_per_bar(),
                name,
            ));
        }
        if let Some(groove) = wanted {
            self.wear(track, clip, sig, groove, actions);
        }
    }

    /// Forgets the last groove if the clip or the selection is another one by now.
    fn keep_worn(&mut self, clip: &MidiClip) {
        let idx = self.sel_or_all(clip);
        self.worn = self
            .worn
            .take()
            .filter(|w| w.after == *clip && w.idx == idx);
    }

    /// Gives the selected notes (or all) `groove`, in place of the one they just got.
    fn wear(
        &mut self,
        track: TrackId,
        clip: &MidiClip,
        sig: TimeSig,
        groove: Groove,
        actions: &mut Vec<UiAction>,
    ) {
        self.keep_worn(clip);
        let (before, idx, merge) = self.worn.take().map_or_else(
            || (clip.notes.clone(), self.sel_or_all(clip), false),
            |w| (w.before, w.idx, w.changed),
        );
        let bar = sig.ticks_per_bar();
        let notes = groove.apply(&before, &idx, bar, self.groove_amount);
        let changes = notes != clip.notes;
        let mut after = clip.clone();
        if changes {
            after.notes.clone_from(&notes);
            let mut action = Self::commit(track, clip, notes);
            if let UiAction::Edit { merge: m, .. } = &mut action {
                *m = merge;
            }
            actions.push(action);
        }
        self.worn = Some(Worn {
            groove,
            before,
            after,
            idx,
            changed: merge || changes,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_core::Tick;
    use musiton_project::{Clip, Edit};

    #[test]
    fn grooves_are_tried_from_the_same_notes_in_one_undo_step() {
        let mut clip = MidiClip {
            id: musiton_core::ids::ClipId(1),
            start: Tick(0),
            length: Tick(3840),
            notes: vec![Note {
                pitch: 42,
                velocity: 100,
                start: Tick(240),
                length: Tick(60),
                channel: 0,
                lyric: Default::default(),
                bend: Default::default(),
                skip: 0,
                shade: Default::default(),
            }],
            cc: Vec::new(),
            link: None,
            accompany: None,
        };
        let mut roll = PianoRoll::default();
        let mut wear = |name: &str, clip: &mut MidiClip| {
            let ready = READY.iter().find(|r| r.0 == name).unwrap();
            let mut actions = Vec::new();
            let sig = TimeSig::default();
            roll.wear(TrackId(1), clip, sig, ready.into(), &mut actions);
            match actions.pop() {
                Some(UiAction::Edit {
                    edit:
                        Edit::ReplaceClip {
                            clip: Clip::Midi(c),
                            ..
                        },
                    merge,
                }) => {
                    *clip = c;
                    Some((clip.notes[0].start.0, merge))
                }
                _ => None,
            }
        };
        assert_eq!(wear("Shuffle 1/16", &mut clip), Some((320, false)));
        assert_eq!(wear("Swing 1/16", &mut clip), Some((278, true)));
        assert_eq!(wear("Swing 1/16", &mut clip), None);
        assert_eq!(wear("Accents", &mut clip), Some((240, true)));
        // Another edit in between, or a groove that changed nothing, is its own step.
        clip.length = Tick(7680);
        assert_eq!(wear("Accents", &mut clip), None);
        assert_eq!(wear("Shuffle 1/16", &mut clip), Some((320, false)));
        // Other notes selected: they start from what they are now.
        clip.notes.push(Note {
            pitch: 46,
            ..clip.notes[0]
        });
        assert_eq!(wear("Accents", &mut clip), Some((240, false)));
        roll.selected.insert(1);
        let mut wear_one = Vec::new();
        let ready = READY.iter().find(|r| r.0 == "Shuffle 1/16").unwrap();
        roll.wear(
            TrackId(1),
            &clip,
            TimeSig::default(),
            ready.into(),
            &mut wear_one,
        );
        let Some(UiAction::Edit {
            edit:
                Edit::ReplaceClip {
                    clip: Clip::Midi(c),
                    ..
                },
            merge: false,
        }) = wear_one.pop()
        else {
            panic!("no step of its own");
        };
        assert_eq!((c.notes[0].start.0, c.notes[1].start.0), (240, 320));
    }
}
