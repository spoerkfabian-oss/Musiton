//! The piano roll's "Generate" panel: fills the clip (or the loop or the selected notes'
//! span) with notes from a note generator ([`musiton_project::generate`]). "Generate"
//! makes the first version; every later change of a setting regenerates at once (heard
//! while the loop plays), all in one undo step. "Apply" keeps the notes, "Cancel" puts the
//! old ones back.

use egui::Ui;
use musiton_core::ids::{ClipId, TrackId};
use musiton_core::scale::{Scale, SCALES};
use musiton_core::{Tick, TimeSig};
use musiton_project::generate::{
    self, Context, Contour, GenParams, Generator, Mode, StackRhythm, Voicing, PROGRESSIONS,
    SEED_LENGTHS,
};
use musiton_project::note_edit::MIN_NOTE;
use musiton_project::{ChordMark, Clip, Edit, MidiClip, Note};

use crate::UiAction;

/// Which part of the clip is filled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// The whole clip.
    Clip,
    /// The part of the clip inside the song's loop.
    Loop,
    /// From the first to the end of the last selected note.
    Selection,
}

impl Target {
    fn label(self) -> &'static str {
        match self {
            Self::Clip => "Whole clip",
            Self::Loop => "Loop",
            Self::Selection => "Selection",
        }
    }
}

/// A button of the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    /// No button (settings may have changed).
    Nothing,
    /// "Generate" or "New seed".
    Generate,
    /// "Apply".
    Apply,
    /// "Cancel".
    Cancel,
}

/// What a generated version was made from; a change regenerates.
#[derive(Debug, Clone, PartialEq)]
struct Made {
    params: GenParams,
    target: Target,
    mode: Mode,
    scale: Scale,
    range: (i64, i64),
}

/// A generate session: the clip's notes before it, and what was last written.
#[derive(Debug)]
struct Session {
    clip: ClipId,
    original: Vec<Note>,
    last: Vec<Note>,
    made: Made,
}

/// What the panel needs from the piano roll and the song.
pub struct Inputs<'a> {
    /// The clip's track.
    pub track: TrackId,
    /// The clip.
    pub clip: &'a MidiClip,
    /// The piano roll's scale at the clip's start (C major when off).
    pub scale: Option<Scale>,
    /// The song's chord lane.
    pub chords: &'a [ChordMark],
    /// The song's loop (absolute ticks).
    pub loop_range: Option<(Tick, Tick)>,
    /// Span of the selected notes (relative to the clip).
    pub selection: Option<(i64, i64)>,
    /// The grid step.
    pub step: i64,
    /// Time signature at the clip.
    pub sig: TimeSig,
    /// A bar line at or before the clip start (absolute ticks).
    pub bar_origin: i64,
}

/// The Generate panel's state (settings live only while Musiton runs).
#[derive(Debug)]
pub struct GeneratePanel {
    /// Shown under the piano roll's tool rows.
    pub open: bool,
    params: GenParams,
    target: Target,
    mode: Mode,
    session: Option<Session>,
    /// Notes the last version generated.
    count: usize,
}

impl Default for GeneratePanel {
    fn default() -> Self {
        Self {
            open: false,
            params: GenParams {
                generator: Generator::Seed(generate::SeedParams::default()),
                seed: 1,
                step: 240,
                follow_chords: true,
            },
            target: Target::Clip,
            mode: Mode::Replace,
            session: None,
            count: 0,
        }
    }
}

/// A key as a note name ("C4" = 60).
fn key_name(k: f64) -> String {
    let k = k.round() as i32;
    format!(
        "{}{}",
        musiton_core::scale::KEY_NAMES[k.rem_euclid(12) as usize],
        k.div_euclid(12) - 1
    )
}

/// One row of the settings grid: a label and its widget.
fn row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.label(label);
    ui.horizontal(add);
    ui.end_row();
}

fn key(ui: &mut Ui, label: &str, v: &mut u8) {
    row(ui, label, |ui| {
        ui.add(
            egui::DragValue::new(v)
                .range(0..=127)
                .speed(0.2)
                .custom_formatter(|k, _| key_name(k)),
        );
    });
}

fn amount(ui: &mut Ui, label: &str, v: &mut f32, hint: &str) {
    row(ui, label, |ui| {
        ui.add(egui::Slider::new(v, 0.0..=1.0).show_value(false))
            .on_hover_text(hint);
    });
}

fn pick<T: Copy + PartialEq>(ui: &mut Ui, id: &str, v: &mut T, all: &[T], names: &[&str]) {
    let current = all
        .iter()
        .position(|x| x == v)
        .and_then(|i| names.get(i))
        .copied()
        .unwrap_or("");
    egui::ComboBox::from_id_salt(id)
        .selected_text(current)
        .show_ui(ui, |ui| {
            for (x, name) in all.iter().zip(names) {
                ui.selectable_value(v, *x, *name);
            }
        });
}

impl GeneratePanel {
    /// Ends the session and keeps its notes (another clip opened, panel closed).
    pub fn end(&mut self) {
        self.session = None;
    }

    /// The range `target` covers in `inp.clip` (`None` when it is empty).
    fn range(&self, inp: &Inputs) -> Option<(i64, i64)> {
        let len = inp.clip.length.0;
        let frozen = self
            .session
            .as_ref()
            .filter(|s| self.target == Target::Selection && s.made.target == Target::Selection);
        if let Some(s) = frozen {
            // The selection is cleared when notes are regenerated: keep the first span.
            let r = (s.made.range.0, s.made.range.1.min(len));
            return (r.1 - r.0 >= MIN_NOTE).then_some(r);
        }
        let r = match self.target {
            Target::Clip => (0, len),
            Target::Loop => {
                let (a, b) = inp.loop_range?;
                let start = inp.clip.start.0;
                ((a.0 - start).max(0), (b.0 - start).min(len))
            }
            Target::Selection => inp.selection?,
        };
        // Shorter than a note: Replace would only delete.
        (r.1 - r.0 >= MIN_NOTE).then_some(r)
    }

    /// Draws the panel as a narrow column; returns the edit for a new version, if one was
    /// made.
    pub fn ui(&mut self, ui: &mut Ui, inp: &Inputs) -> Option<UiAction> {
        let (mut make, mut apply, mut cancel) = (false, false, false);
        ui.horizontal(|ui| {
            ui.strong("Generate");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .small_button("×")
                    .on_hover_text("Close (the notes stay)")
                    .clicked()
                {
                    self.open = false;
                }
            });
        });
        ui.horizontal(|ui| {
            make |= ui
                .button("Generate")
                .on_hover_text(
                    "Write generated notes into the clip (then change settings to hear variations)",
                )
                .clicked();
            if self.session.is_some() {
                apply = ui
                    .button("Apply")
                    .on_hover_text("Keep these notes")
                    .clicked();
                cancel = ui
                    .button("Cancel")
                    .on_hover_text("Put the old notes back")
                    .clicked();
            }
        });
        if self.session.is_some() {
            ui.weak(format!("{} notes", self.count));
        }
        ui.separator();
        egui::Grid::new("gen_main")
            .num_columns(2)
            .spacing([8.0, 6.0])
            .show(ui, |ui| {
                row(ui, "Kind", |ui| {
                    let mut index = self.params.generator.index();
                    egui::ComboBox::from_id_salt("gen_kind")
                        .width(120.0)
                        .selected_text(self.params.generator.name())
                        .show_ui(ui, |ui| {
                            for (i, name) in Generator::NAMES.iter().enumerate() {
                                ui.selectable_value(&mut index, i, *name);
                            }
                        });
                    if index != self.params.generator.index() {
                        if let Some(g) = Generator::by_index(index) {
                            self.params.generator = g;
                        }
                    }
                });
                row(ui, "Where", |ui| {
                    egui::ComboBox::from_id_salt("gen_target")
                        .width(120.0)
                        .selected_text(self.target.label())
                        .show_ui(ui, |ui| {
                            for t in [Target::Clip, Target::Loop, Target::Selection] {
                                ui.selectable_value(&mut self.target, t, t.label());
                            }
                        })
                        .response
                        .on_hover_text("Which part of the clip gets the new notes");
                });
                row(ui, "Notes there", |ui| {
                    pick(
                        ui,
                        "gen_mode",
                        &mut self.mode,
                        &[Mode::Replace, Mode::Add],
                        &["Replace", "Add"],
                    );
                });
                row(ui, "Seed", |ui| {
                    ui.add(egui::DragValue::new(&mut self.params.seed).range(0..=99_999))
                        .on_hover_text("The same seed always gives the same notes");
                    if ui
                        .button("New seed")
                        .on_hover_text("Another variation")
                        .clicked()
                    {
                        self.params.seed = (self.params.seed + 1) % 100_000;
                        make = true;
                    }
                });
                row(ui, "", |ui| {
                    ui.checkbox(&mut self.params.follow_chords, "Follow the chord lane")
                        .on_hover_text(
                            "Melodies land on chord tones, Stacks plays the lane's chords",
                        );
                });
            });
        if self.range(inp).is_none() {
            ui.colored_label(
                egui::Color32::from_rgb(230, 170, 60),
                match self.target {
                    Target::Loop => "The loop is not over this clip.",
                    _ => "Select notes first.",
                },
            );
        }
        ui.separator();
        egui::Grid::new("gen_settings")
            .num_columns(2)
            .spacing([8.0, 6.0])
            .show(ui, |ui| self.settings(ui));

        let press = if cancel {
            Press::Cancel
        } else if apply {
            Press::Apply
        } else if make {
            Press::Generate
        } else {
            Press::Nothing
        };
        self.handle(press, inp)
    }

    /// The generator settings.
    #[cfg(test)]
    fn params_mut(&mut self) -> &mut GenParams {
        &mut self.params
    }

    /// Chooses the part of the clip to fill.
    #[cfg(test)]
    fn set_target(&mut self, target: Target) {
        self.target = target;
    }

    /// Acts on a button press (or a changed setting with [`Press::Nothing`]); returns the
    /// edit for a new version, if one was made.
    pub fn handle(&mut self, press: Press, inp: &Inputs) -> Option<UiAction> {
        if self
            .session
            .as_ref()
            .is_some_and(|s| s.clip != inp.clip.id || s.last != inp.clip.notes)
        {
            // The clip was edited by hand (or undone): that version stays.
            self.session = None;
        }
        let (make, apply, cancel) = (
            press == Press::Generate,
            press == Press::Apply,
            press == Press::Cancel,
        );
        let scale = inp.scale.unwrap_or(Scale {
            root: 0,
            kind: SCALES[0],
        });
        if cancel || apply {
            let session = self.session.take()?;
            self.open = false;
            return cancel.then(|| commit(inp.track, inp.clip, session.original, true));
        }
        self.params.step = inp.step;
        let range = self.range(inp)?;
        let made = Made {
            params: self.params.clone(),
            target: self.target,
            mode: self.mode,
            scale,
            range,
        };
        let changed = self.session.as_ref().is_some_and(|s| s.made != made);
        if !make && !changed {
            return None;
        }
        let cx = Context {
            scale,
            chords: inp.chords,
            clip_start: inp.clip.start.0,
            bar_origin: inp.bar_origin,
            range,
            sig: inp.sig,
        };
        let notes = generate::generate(&self.params, &cx);
        self.count = notes.len();
        let merge = self.session.is_some();
        let original = self
            .session
            .take()
            .map_or_else(|| inp.clip.notes.clone(), |s| s.original);
        let new = generate::merge_into(&original, &notes, self.mode, range);
        self.session = Some(Session {
            clip: inp.clip.id,
            original,
            last: new.clone(),
            made,
        });
        Some(commit(inp.track, inp.clip, new, merge))
    }

    /// The current generator's own settings, as rows of a two-column grid.
    fn settings(&mut self, ui: &mut Ui) {
        match &mut self.params.generator {
            Generator::Rhythm(r) => {
                key(ui, "Key", &mut r.pitch);
                amount(ui, "Density", &mut r.density, "How many steps get a hit");
                amount(
                    ui,
                    "Accent",
                    &mut r.accent,
                    "How much louder strong beats are",
                );
                amount(
                    ui,
                    "Variation",
                    &mut r.variation,
                    "0 = on the beat, 1 = random",
                );
                amount(ui, "Length", &mut r.gate, "Note length within a step");
            }
            Generator::Euclid(e) => {
                // No `push_id` here: a child Ui would leave the grid. The widgets' ids come
                // from their places.
                for (i, v) in e.voices.iter_mut().enumerate() {
                    ui.checkbox(&mut v.on, format!("Voice {}", i + 1));
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::DragValue::new(&mut v.pitch)
                                .range(0..=127)
                                .speed(0.2)
                                .custom_formatter(|k, _| key_name(k)),
                        );
                        ui.add(
                            egui::DragValue::new(&mut v.rotation)
                                .range(0..=31)
                                .prefix("rot "),
                        )
                        .on_hover_text("Shift the pattern later");
                    });
                    ui.end_row();
                    ui.label("");
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::DragValue::new(&mut v.hits)
                                .range(0..=32)
                                .suffix(" hits"),
                        );
                        ui.add(
                            egui::DragValue::new(&mut v.steps)
                                .range(1..=32)
                                .suffix(" steps"),
                        );
                    });
                    ui.end_row();
                }
            }
            Generator::Seed(s) => {
                key(ui, "Low", &mut s.low);
                key(ui, "High", &mut s.high);
                s.high = s.high.max(s.low);
                amount(ui, "Density", &mut s.density, "Notes versus rests");
                amount(
                    ui,
                    "Leaps",
                    &mut s.leap,
                    "0 = steps to neighbouring notes, 1 = jumps",
                );
                row(ui, "Lengths", |ui| {
                    for (on, (_, name)) in s.lengths.iter_mut().zip(SEED_LENGTHS) {
                        ui.toggle_value(on, name);
                    }
                });
                row(ui, "Motif", |ui| {
                    ui.add(
                        egui::DragValue::new(&mut s.motif_bars)
                            .range(0..=8)
                            .suffix(" bars"),
                    )
                    .on_hover_text("Repeat a motif of this many bars with small changes (0 = off)");
                });
            }
            Generator::Stacks(s) => {
                row(ui, "Chords", |ui| {
                    egui::ComboBox::from_id_salt("gen_prog")
                        .width(120.0)
                        .selected_text(PROGRESSIONS.get(s.progression).map_or("", |p| p.0))
                        .show_ui(ui, |ui| {
                            for (i, (name, _)) in PROGRESSIONS.iter().enumerate() {
                                ui.selectable_value(&mut s.progression, i, *name);
                            }
                        })
                        .response
                        .on_hover_text(
                            "Used where the chord lane has no chord yet, or everywhere when \
                             the chord lane is not followed",
                        );
                });
                row(ui, "Each chord", |ui| {
                    ui.add(
                        egui::DragValue::new(&mut s.bars_per_chord)
                            .range(1..=4)
                            .suffix(" bar"),
                    );
                });
                row(ui, "Size", |ui| {
                    ui.add(
                        egui::DragValue::new(&mut s.size)
                            .range(3..=5)
                            .suffix(" notes"),
                    );
                });
                row(ui, "Voicing", |ui| {
                    pick(
                        ui,
                        "gen_voicing",
                        &mut s.voicing,
                        &Voicing::ALL,
                        &Voicing::NAMES,
                    );
                });
                row(ui, "", |ui| {
                    ui.checkbox(&mut s.voice_leading, "Smooth")
                        .on_hover_text("Each chord takes the inversion nearest the one before");
                });
                key(ui, "Around", &mut s.center);
                row(ui, "Rhythm", |ui| {
                    pick(
                        ui,
                        "gen_rhythm",
                        &mut s.rhythm,
                        &StackRhythm::ALL,
                        &StackRhythm::NAMES,
                    );
                });
            }
            Generator::Shape(s) => {
                row(ui, "Shape", |ui| {
                    pick(
                        ui,
                        "gen_contour",
                        &mut s.contour,
                        &Contour::ALL,
                        &Contour::NAMES,
                    );
                });
                key(ui, "Low", &mut s.low);
                key(ui, "High", &mut s.high);
                s.high = s.high.max(s.low);
                row(ui, "Cycles", |ui| {
                    ui.add(
                        egui::DragValue::new(&mut s.cycles)
                            .range(0.25..=16.0)
                            .speed(0.05),
                    );
                });
                amount(
                    ui,
                    "Jitter",
                    &mut s.jitter,
                    "Random deviation from the shape",
                );
                row(ui, "", |ui| {
                    ui.checkbox(&mut s.tie_repeats, "Tie")
                        .on_hover_text("Repeated keys become one longer note");
                });
            }
        }
    }
}

fn commit(track: TrackId, clip: &MidiClip, notes: Vec<Note>, merge: bool) -> UiAction {
    let mut c = clip.clone();
    c.notes = notes;
    UiAction::Edit {
        edit: Edit::ReplaceClip {
            track,
            clip: Clip::Midi(c),
        },
        merge,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_core::PPQ;

    fn clip() -> MidiClip {
        MidiClip {
            id: ClipId(2),
            start: Tick(0),
            length: Tick(8 * PPQ),
            notes: vec![Note {
                pitch: 90,
                velocity: 100,
                start: Tick(0),
                length: Tick(PPQ),
                channel: 0,
                lyric: Default::default(),
                bend: Default::default(),
                skip: 0,
                shade: Default::default(),
            }],
            cc: Vec::new(),
            link: None,
            accompany: None,
        }
    }

    fn inputs(clip: &MidiClip) -> Inputs<'_> {
        Inputs {
            track: TrackId(1),
            clip,
            scale: None,
            chords: &[],
            loop_range: Some((Tick(0), Tick(4 * PPQ))),
            selection: None,
            step: PPQ / 4,
            sig: TimeSig::default(),
            bar_origin: 0,
        }
    }

    /// Applies `a` like the app would and returns (notes, merged).
    fn take(a: Option<UiAction>, c: &mut MidiClip) -> bool {
        let Some(UiAction::Edit {
            edit:
                Edit::ReplaceClip {
                    clip: Clip::Midi(m),
                    ..
                },
            merge,
        }) = a
        else {
            panic!("expected a clip edit");
        };
        *c = m;
        merge
    }

    #[test]
    fn a_session_is_one_undo_step_and_cancel_restores_the_notes() {
        let mut c = clip();
        let original = c.notes.clone();
        let mut panel = GeneratePanel::default();
        assert!(
            panel.handle(Press::Nothing, &inputs(&c)).is_none(),
            "nothing before Generate"
        );
        assert!(
            !take(panel.handle(Press::Generate, &inputs(&c)), &mut c),
            "first step is new"
        );
        assert!(
            c.notes.iter().all(|n| n.pitch != 90),
            "Replace removed the old note"
        );
        // A changed setting regenerates into the same step.
        panel.params_mut().seed += 5;
        assert!(take(panel.handle(Press::Nothing, &inputs(&c)), &mut c));
        assert!(
            panel.handle(Press::Nothing, &inputs(&c)).is_none(),
            "unchanged: no edit"
        );
        assert!(take(panel.handle(Press::Cancel, &inputs(&c)), &mut c));
        assert_eq!(c.notes, original);
        assert!(!panel.open && panel.session.is_none());
    }

    #[test]
    fn apply_keeps_and_a_hand_edit_ends_the_session() {
        let mut c = clip();
        let mut panel = GeneratePanel::default();
        panel.set_target(Target::Loop);
        take(panel.handle(Press::Generate, &inputs(&c)), &mut c);
        assert!(c.notes.iter().all(|n| n.start.0 < 4 * PPQ || n.pitch == 90));
        assert!(panel.handle(Press::Apply, &inputs(&c)).is_none());
        let kept = c.notes.clone();
        assert!(panel.session.is_none());
        // Next session: a hand edit in between starts a new undo step.
        take(panel.handle(Press::Generate, &inputs(&c)), &mut c);
        c.notes.pop();
        panel.params_mut().seed += 1;
        assert!(
            panel.handle(Press::Nothing, &inputs(&c)).is_none(),
            "session ended"
        );
        assert!(!take(panel.handle(Press::Generate, &inputs(&c)), &mut c));
        assert_ne!(kept, c.notes);
    }

    #[test]
    fn an_empty_target_does_nothing() {
        let c = clip();
        let mut panel = GeneratePanel::default();
        panel.set_target(Target::Selection);
        assert!(panel.handle(Press::Generate, &inputs(&c)).is_none());
    }
}
