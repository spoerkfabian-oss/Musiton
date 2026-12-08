//! The chord lane under the ruler: chord symbols on the timeline. Double-click to add a
//! chord, click one to change or delete it; "Detect" fills the lane from the notes of the
//! instrument tracks. The piano roll shows the chord tones of the chord sounding above it.

use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Ui};
use musiton_core::{Meter, Tick};
use musiton_project::{ChordMark, Clip, Edit, Project, TrackKind, NOTE_NAMES, SHAPES};

use crate::view::TimelineView;
use crate::UiAction;
use musiton_project::snap::Snap;

/// Height of the lane in px.
pub const HEIGHT: f32 = 24.0;

/// A chord being edited in the little popup.
#[derive(Debug, Clone, PartialEq)]
struct Editing {
    /// Index of the chord changed (`None` = a new one).
    index: Option<usize>,
    chord: ChordMark,
    at: Pos2,
}

/// State of the chord lane.
#[derive(Debug, Default)]
pub struct ChordLane {
    editing: Option<Editing>,
}

impl ChordLane {
    /// Draws the lane (header left of `lane_left`) and handles clicks.
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        project: &Project,
        view: &TimelineView,
        snap: Snap,
        lane_left: f32,
        playhead: Option<f64>,
        actions: &mut Vec<UiAction>,
    ) {
        let (row, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), HEIGHT), Sense::hover());
        let header = Rect::from_min_max(row.min, Pos2::new(lane_left, row.bottom()));
        let rect = Rect::from_min_max(Pos2::new(lane_left, row.top()), row.max);
        let visuals = ui.visuals().clone();
        let painter = ui.painter_at(row);
        painter.rect_filled(
            header.shrink2(egui::vec2(0.0, 1.0)),
            2.0,
            visuals.faint_bg_color,
        );
        painter.rect_filled(
            rect.shrink2(egui::vec2(0.0, 1.0)),
            0.0,
            visuals.extreme_bg_color,
        );
        painter.text(
            header.left_center() + egui::vec2(12.0, 0.0),
            Align2::LEFT_CENTER,
            "Chords",
            FontId::proportional(13.0),
            visuals.text_color(),
        );
        let detect = Rect::from_min_size(
            Pos2::new(header.right() - 64.0, header.top() + 2.0),
            egui::vec2(58.0, HEIGHT - 4.0),
        );
        if ui
            .put(detect, egui::Button::new("Detect").small())
            .on_hover_text(
                "Fill the lane from the notes of the instrument tracks (one chord per bar \
                 where they form one)",
            )
            .clicked()
        {
            actions.push(UiAction::Edit {
                edit: Edit::SetChords(detect_chords(project)),
                merge: false,
            });
        }

        let x_of = |tick: i64| rect.left() + view.x(tick as f64);
        let marks = &project.chords;
        let mut spans = Vec::new();
        for (i, m) in marks.iter().enumerate() {
            let x0 = x_of(m.tick.0).max(rect.left());
            let x1 = marks
                .get(i + 1)
                .map_or(rect.right(), |n| x_of(n.tick.0))
                .min(rect.right());
            if x1 <= rect.left() || x0 >= rect.right() {
                continue;
            }
            let r = Rect::from_x_y_ranges(x0..=x1 - 1.0, rect.top() + 2.0..=rect.bottom() - 2.0);
            painter.rect_filled(r, 3.0, Color32::from_rgb(52, 74, 62));
            painter.text(
                r.left_center() + egui::vec2(5.0, 0.0),
                Align2::LEFT_CENTER,
                m.name(),
                FontId::proportional(12.0),
                visuals.strong_text_color(),
            );
            spans.push((i, r));
        }
        if let Some(t) = playhead {
            let x = x_of(t as i64);
            if rect.x_range().contains(x) {
                painter.vline(
                    x,
                    rect.y_range(),
                    Stroke::new(1.0, crate::arrange::playhead_color()),
                );
            }
        }

        let resp = ui.interact(rect, ui.scope_id().with("chord_lane"), Sense::click());
        resp.clone()
            .on_hover_text("Double-click: add a chord · click a chord: change or delete");
        let pointer = resp.interact_pointer_pos();
        let hit = |p: Pos2| spans.iter().find(|(_, r)| r.contains(p)).map(|(i, _)| *i);
        if resp.double_clicked() {
            if let Some(p) = pointer.filter(|p| hit(*p).is_none()) {
                let meter = project.meter();
                let snap = if snap == Snap::Off { Snap::Bar } else { snap };
                let tick = snap.floor(view.tick(p.x - rect.left()).max(0.0), &meter);
                let previous = musiton_project::chord_at(marks, tick);
                self.editing = Some(Editing {
                    index: None,
                    chord: ChordMark {
                        tick,
                        root: previous.map_or(0, |c| c.root),
                        shape: previous.map_or(String::new(), |c| c.shape.clone()),
                        bass: None,
                    },
                    at: p,
                });
            }
        } else if resp.clicked() {
            if let Some((p, i)) = pointer.and_then(|p| hit(p).map(|i| (p, i))) {
                if let Some(m) = marks.get(i) {
                    self.editing = Some(Editing {
                        index: Some(i),
                        chord: m.clone(),
                        at: p,
                    });
                }
            }
        }
        self.popup(ui, marks, actions);
    }

    /// The little editor: root, shape, OK / Delete / Cancel.
    fn popup(&mut self, ui: &mut Ui, marks: &[ChordMark], actions: &mut Vec<UiAction>) {
        let Some(e) = &mut self.editing else {
            return;
        };
        let mut done: Option<Choice> = None;
        egui::Area::new(ui.scope_id().with("chord_popup"))
            .fixed_pos(e.at + egui::vec2(0.0, 12.0))
            .order(egui::Order::Foreground)
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.set_max_width(300.0);
                        for (pc, name) in NOTE_NAMES.iter().enumerate() {
                            ui.selectable_value(&mut e.chord.root, pc as u8, *name);
                        }
                    });
                    egui::ComboBox::from_id_salt("chord_shape")
                        .selected_text(shape_label(&e.chord.shape))
                        .show_ui(ui, |ui| {
                            for (_, s) in SHAPES {
                                ui.selectable_value(
                                    &mut e.chord.shape,
                                    s.to_owned(),
                                    shape_label(s),
                                );
                            }
                        });
                    ui.strong(e.chord.name());
                    ui.horizontal(|ui| {
                        if ui.button("OK").clicked() {
                            done = Some(Choice::Keep);
                        }
                        if e.index.is_some() && ui.button("Delete").clicked() {
                            done = Some(Choice::Delete);
                        }
                        if ui.button("Cancel").clicked() {
                            done = Some(Choice::Cancel);
                        }
                    });
                });
            });
        let Some(choice) = done else {
            return;
        };
        let Some(e) = self.editing.take() else {
            return;
        };
        let mut new: Vec<ChordMark> = marks.to_vec();
        match (e.index, choice) {
            (_, Choice::Cancel) | (None, Choice::Delete) => return,
            (Some(i), Choice::Keep) => {
                if let Some(m) = new.get_mut(i) {
                    *m = e.chord;
                }
            }
            (Some(i), Choice::Delete) => {
                if i < new.len() {
                    new.remove(i);
                }
            }
            (None, Choice::Keep) => {
                new.retain(|m| m.tick != e.chord.tick);
                new.push(e.chord);
                new.sort_by_key(|m| m.tick);
            }
        }
        actions.push(UiAction::Edit {
            edit: Edit::SetChords(new),
            merge: false,
        });
    }
}

/// The buttons of the popup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Choice {
    Keep,
    Delete,
    Cancel,
}

fn shape_label(s: &str) -> &str {
    if s.is_empty() {
        "major"
    } else {
        s
    }
}

/// Whether a track plays drums (left out of chord detection).
fn is_drum_track(name: &str, first_device: Option<&str>) -> bool {
    let n = name.to_lowercase();
    first_device == Some("drums")
        || [
            "drum", "kick", "snare", "hat", "clap", "perc", "cymbal", "tom",
        ]
        .iter()
        .any(|w| n.contains(w))
}

/// One chord per bar from the notes of the instrument tracks that sound in the first half
/// of the bar; a bar without a recognisable chord keeps the previous one, and repeats are
/// left out.
pub fn detect_chords(project: &Project) -> Vec<ChordMark> {
    let meter: Meter = project.meter();
    // Notes as absolute (start, end, key).
    let mut notes: Vec<(i64, i64, u8)> = Vec::new();
    for t in project
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Instrument)
    {
        let first = t.devices.first().map(|d| d.type_id());
        if is_drum_track(&t.name, first) {
            continue;
        }
        for c in &t.clips {
            if let Clip::Midi(m) = c {
                let len = m.length.0;
                for n in &m.notes {
                    if n.start.0 >= len {
                        continue;
                    }
                    let s = m.start.0 + n.start.0;
                    let e = m.start.0 + (n.start.0 + n.length.0).min(len);
                    notes.push((s, e, n.pitch));
                }
            }
        }
    }
    let Some(end) = notes.iter().map(|n| n.1).max() else {
        return Vec::new();
    };
    let mut out: Vec<ChordMark> = Vec::new();
    for (_, start, sig) in meter.bars(Tick(0), Tick(end)) {
        let half = start.0 + sig.ticks_per_bar() / 2;
        let keys: Vec<u8> = notes
            .iter()
            .filter(|n| n.0 < half && n.1 > start.0)
            .map(|n| n.2)
            .collect();
        if let Some(c) = ChordMark::detect(start, &keys) {
            if out.last().is_none_or(|l| l.name() != c.name()) {
                out.push(c);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_core::ids::{ClipId, DeviceId, TrackId};
    use musiton_project::{DeviceSlot, MidiClip, Note, Track};

    fn note(start: i64, len: i64, pitch: u8) -> Note {
        Note {
            pitch,
            velocity: 100,
            start: Tick(start),
            length: Tick(len),
            channel: 0,
        }
    }

    #[test]
    fn chords_are_detected_per_bar_without_drums() {
        let bar = 3840;
        let mut keys = Vec::new();
        // Bar 1 and 2: C major (repeat left out), bar 3: A minor, bar 4: two notes only.
        for (b, chord) in [(0, [60, 64, 67]), (1, [60, 64, 67]), (2, [57, 60, 64])] {
            for p in chord {
                keys.push(note(b * bar, bar, p));
            }
        }
        keys.push(note(3 * bar, bar, 62));
        keys.push(note(3 * bar, bar, 65));
        let mut p = Project::default();
        p.tracks.push(Track {
            id: TrackId(1),
            kind: TrackKind::Instrument,
            name: "Keys".into(),
            clips: vec![Clip::Midi(MidiClip {
                id: ClipId(2),
                start: Tick(0),
                length: Tick(4 * bar),
                notes: keys,
                cc: Vec::new(),
            })],
            ..Track::default()
        });
        // A drum track with three different "keys" is ignored.
        p.tracks.push(Track {
            id: TrackId(3),
            kind: TrackKind::Instrument,
            name: "Beat".into(),
            devices: vec![DeviceSlot::builtin(DeviceId(4), "drums")],
            clips: vec![Clip::Midi(MidiClip {
                id: ClipId(5),
                start: Tick(0),
                length: Tick(bar),
                notes: vec![note(0, 100, 36), note(0, 100, 38), note(0, 100, 42)],
                cc: Vec::new(),
            })],
            ..Track::default()
        });
        let names: Vec<(i64, String)> = detect_chords(&p)
            .iter()
            .map(|c| (c.tick.0 / bar + 1, c.name()))
            .collect();
        assert_eq!(names, [(1, "C".to_owned()), (3, "Am".to_owned())]);
    }
}
