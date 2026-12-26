//! The pitch of single notes in the piano roll: ready shapes in the menu, the "Pitch" tool
//! that draws a note's curve, and how curves look.

use musiton_core::bend::{BendPoint, NoteBend, Shape, Vibrato, FULL};

use super::*;

/// How close to a point of a curve the mouse takes hold of it (px).
const REACH: f32 = 8.0;
/// Below this many px per swing, vibrato is drawn as a band instead of a wave.
const WAVE_WIDTH: f32 = 6.0;

/// What is nearest to the mouse within its reach (each with its distance).
fn nearest<T>(found: impl Iterator<Item = (T, f32)>) -> Option<T> {
    let near = found.filter(|(_, d)| *d <= REACH);
    near.min_by(|a, b| a.1.total_cmp(&b.1)).map(|(x, _)| x)
}

impl PianoRoll {
    /// Length of `n` in seconds.
    fn secs(&self, n: &Note) -> f32 {
        n.length.0 as f32 * self.tick_secs
    }

    /// Ready shapes and vibrato for the notes `idx`.
    pub(super) fn bend_menu(
        &mut self,
        ui: &mut Ui,
        track: TrackId,
        clip: &MidiClip,
        idx: &[usize],
        actions: &mut Vec<UiAction>,
    ) {
        let with = |f: &dyn Fn(&Note) -> NoteBend| {
            let mut notes = clip.notes.clone();
            for &i in idx {
                if let Some(n) = notes.get_mut(i) {
                    n.bend = f(n);
                }
            }
            notes
        };
        for (shape, name) in Shape::ALL {
            if ui.button(name).clicked() {
                let notes = with(&|n| shape.on(n.bend, self.secs(n)));
                if notes != clip.notes {
                    actions.push(Self::commit(track, clip, notes));
                }
                ui.close();
            }
        }
        let first = |f: &dyn Fn(&Note) -> bool| {
            let mut notes = idx.iter().filter_map(|&i| clip.notes.get(i));
            notes.find(|n| f(n)).map(|n| n.bend)
        };
        let moves = first(&|n| !n.bend.is_plain()).is_some();
        let straight = ui.add_enabled(moves, egui::Button::new("Straight again"));
        if straight.clicked() {
            actions.push(Self::commit(track, clip, with(&|_| NoteBend::default())));
            ui.close();
        }
        let Some(Vibrato { cents, rate, .. }) =
            first(&|n| n.bend.vibrato.cents > 0).map(|b| b.vibrato)
        else {
            return;
        };
        let (mut new_cents, mut hz) = (cents, f32::from(rate) / 10.0);
        ui.add(egui::Slider::new(&mut new_cents, 1..=200).text("Vibrato depth (ct)"));
        ui.add(egui::Slider::new(&mut hz, 1.0..=12.0).text("Vibrato speed (Hz)"));
        let new_rate = (hz * 10.0).round() as u16;
        if (new_cents, new_rate) != (cents, rate) {
            let notes = with(&|n| {
                let mut bend = n.bend;
                if bend.vibrato.cents > 0 {
                    bend.vibrato.cents = new_cents;
                    bend.vibrato.rate = new_rate;
                }
                bend
            });
            // Moving a slider is one undo step.
            let same_step = self.sliding.as_ref() == Some(&clip.notes);
            self.sliding = Some(notes.clone());
            let mut action = Self::commit(track, clip, notes);
            if let UiAction::Edit { merge, .. } = &mut action {
                *merge = same_step;
            }
            actions.push(action);
        } else if !ui.input(|i| i.pointer.primary_down()) {
            self.sliding = None;
        }
    }

    /// Where `semis` above the key of `n` is, at share `at` (0 … 1) of the note.
    fn bend_pos(&self, grid: Rect, n: &Note, at: f32, semis: f32) -> Pos2 {
        let r = self.note_rect(grid, n);
        Pos2::new(r.left() + r.width() * at, r.center().y - semis * KEY_HEIGHT)
    }

    /// The note whose curve is nearest to `p` (else the note under it), and the point of
    /// the curve there.
    pub(super) fn bend_hit(
        &self,
        grid: Rect,
        notes: &[Note],
        p: Pos2,
    ) -> Option<(usize, Option<usize>)> {
        // Of notes on top of each other the last one is seen, so it comes first.
        let notes_down = || notes.iter().enumerate().rev();
        let points = notes_down().flat_map(|(i, n)| {
            n.bend.points().iter().enumerate().map(move |(k, b)| {
                let at = f32::from(b.at) / f32::from(FULL);
                let pos = self.bend_pos(grid, n, at, f32::from(b.cents) / 100.0);
                ((i, Some(k)), pos.distance(p))
            })
        });
        let curves = notes_down().filter_map(|(i, n)| {
            let r = self.note_rect(grid, n);
            let at = (p.x - r.left()) / r.width();
            let y = self.bend_pos(grid, n, at, n.bend.curve(at)).y;
            (0.0..=1.0)
                .contains(&at)
                .then_some(((i, None), (y - p.y).abs()))
        });
        nearest(points)
            .or_else(|| nearest(curves))
            .or_else(|| self.hit(grid, notes, p).map(|(i, _)| (i, None)))
    }

    /// `n` with its point `grabbed` (or a new one) moved to `p`; whole semitones unless `free`.
    pub(super) fn bend_to(
        &self,
        grid: Rect,
        n: &Note,
        grabbed: Option<usize>,
        p: Pos2,
        free: bool,
    ) -> NoteBend {
        let r = self.note_rect(grid, n);
        let full = f32::from(FULL);
        let semis = (r.center().y - p.y) / KEY_HEIGHT;
        let to = BendPoint {
            at: ((p.x - r.left()) / r.width() * full).clamp(0.0, full) as u16,
            cents: (if free { semis } else { semis.round() } * 100.0) as i16,
        };
        let mut bend = n.bend;
        match grabbed {
            Some(i) => bend.remove(i),
            // The rest of a plain note stays on its key.
            None if bend.points().is_empty() => {
                for at in [0, FULL] {
                    bend.set(BendPoint { at, cents: 0 });
                }
            }
            None => {}
        }
        bend.set(to);
        bend
    }

    /// Draws how the pitch of the notes moves, with the points to take hold of while the
    /// "Pitch" tool is used.
    pub(super) fn paint_bends(&self, painter: &egui::Painter, grid: Rect, notes: &[Note]) {
        let tool = self.tool == Tool::Pitch;
        for n in notes
            .iter()
            .filter(|n| !n.bend.is_plain() || (tool && !n.bend.points().is_empty()))
        {
            let r = self.note_rect(grid, n);
            if !r.x_range().intersects(grid.x_range()) {
                continue;
            }
            let secs = self.secs(n);
            let v = n.bend.vibrato;
            let swing = r.width() / (secs * f32::from(v.rate) / 10.0).max(1e-3);
            let wave = v.cents > 0 && swing >= WAVE_WIDTH;
            let step = if wave { 1.0 } else { 3.0 };
            // Lines above and below the curve where the wave is too narrow to draw.
            let depth = f32::from(v.cents) / 100.0;
            let sides: &[f32] = if v.cents > 0 && !wave {
                &[-1.0, 1.0]
            } else {
                &[0.0]
            };
            let (from, to) = (r.left().max(grid.left()), r.right().min(grid.right()));
            let steps = ((to - from) / step).ceil().max(1.0) as usize;
            for side in sides {
                let line: Vec<Pos2> = (0..=steps)
                    .map(|k| {
                        let at = ((from + k as f32 * step).min(to) - r.left()) / r.width();
                        let semis = if wave {
                            n.bend.semitones(at * secs, secs)
                        } else {
                            let on = at * f32::from(FULL) >= f32::from(v.from);
                            n.bend.curve(at) + if on { side * depth } else { 0.0 }
                        };
                        self.bend_pos(grid, n, at, semis)
                    })
                    .collect();
                let under = Stroke::new(3.5, Color32::from_black_alpha(190));
                painter.line(line.clone(), under);
                painter.line(line, Stroke::new(1.5, Color32::WHITE));
            }
            if tool {
                for b in n.bend.points() {
                    let at = f32::from(b.at) / f32::from(FULL);
                    let c = self.bend_pos(grid, n, at, f32::from(b.cents) / 100.0);
                    let dot = Rect::from_center_size(c, egui::vec2(7.0, 7.0));
                    painter.rect_filled(dot.expand(1.0), 0.0, Color32::BLACK);
                    painter.rect_filled(dot, 0.0, Color32::WHITE);
                }
            }
        }
    }
}
