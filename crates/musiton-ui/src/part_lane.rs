//! The song parts under the ruler ("Intro", "Chorus" …): the song's markers, each drawn up to
//! the next one. A click jumps to a part, a double-click renames it, a right-click offers the
//! rest. The lane only shows while the song has parts.

use egui::{Align2, Color32, FontId, Key, Pos2, Rect, Sense, Stroke, Ui};
use musiton_core::ids::MarkerId;
use musiton_core::Tick;
use musiton_project::snap::Snap;
use musiton_project::{Edit, Marker, Project};

use crate::view::TimelineView;
use crate::UiAction;

/// Height of the lane in px.
const HEIGHT: f32 = 20.0;
/// Names the popup offers.
const NAMES: [&str; 9] = [
    "Intro", "Verse", "Build", "Chorus", "Drop", "Break", "Bridge", "Solo", "Outro",
];
/// Fill colours; equal names have equal ones.
const COLORS: [[u8; 3]; 6] = [
    [62, 82, 120],
    [98, 70, 118],
    [122, 74, 74],
    [116, 92, 52],
    [58, 100, 84],
    [60, 96, 112],
];

/// The name of a part being typed.
#[derive(Debug)]
struct Editing {
    /// The part renamed (`None` = a new one).
    id: Option<MarkerId>,
    tick: Tick,
    name: String,
    at: Pos2,
    /// Opened in this frame: the text field takes the keyboard.
    fresh: bool,
}

/// State of the lane.
#[derive(Debug, Default)]
pub struct PartLane {
    editing: Option<Editing>,
    /// Where the lane was right-clicked last.
    clicked: Option<(Tick, Pos2)>,
}

impl PartLane {
    /// Opens the popup for the part that starts at `tick`, or a new one there.
    pub fn open(&mut self, project: &Project, tick: Tick, at: Pos2) {
        let here = project.markers.iter().find(|m| m.tick == tick);
        self.editing = Some(Editing {
            id: here.map(|m| m.id),
            tick,
            name: here.map_or(String::new(), |m| m.name.clone()),
            at,
            fresh: true,
        });
    }

    /// Draws the lane (its title left of `lane_left`) and the popup, and handles clicks.
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        project: &mut Project,
        view: &TimelineView,
        snap: Snap,
        lane_left: f32,
        playhead: Option<f64>,
        actions: &mut Vec<UiAction>,
    ) {
        if !project.markers.is_empty() {
            self.lane(ui, project, view, snap, lane_left, playhead, actions);
        }
        self.popup(ui, project, actions);
    }

    #[allow(clippy::too_many_arguments)]
    fn lane(
        &mut self,
        ui: &mut Ui,
        song: &mut Project,
        view: &TimelineView,
        snap: Snap,
        lane_left: f32,
        playhead: Option<f64>,
        actions: &mut Vec<UiAction>,
    ) {
        let project: &Project = song;
        let mut looped = false;
        let size = egui::vec2(ui.available_width(), HEIGHT);
        let (row, _) = ui.allocate_exact_size(size, Sense::hover());
        let rect = Rect::from_min_max(Pos2::new(lane_left, row.top()), row.max);
        let header = Rect::from_min_max(row.min, Pos2::new(lane_left, row.bottom()));
        let visuals = ui.visuals().clone();
        let painter = ui.painter_at(row);
        painter.rect_filled(header, 0.0, visuals.faint_bg_color);
        painter.rect_filled(rect, 0.0, visuals.extreme_bg_color);
        painter.text(
            header.left_center() + egui::vec2(12.0, 0.0),
            Align2::LEFT_CENTER,
            "Song parts",
            FontId::proportional(12.0),
            visuals.text_color(),
        );

        let x_of = |tick: f64| rect.left() + view.x(tick);
        let parts = spans(project);
        for (m, end) in &parts {
            let x0 = x_of(m.tick.0 as f64).max(rect.left());
            let x1 = x_of(end.0 as f64).min(rect.right());
            if x1 <= x0 {
                continue;
            }
            let part = Rect::from_x_y_ranges(x0..=x1 - 1.0, rect.top() + 1.0..=rect.bottom() - 1.0);
            painter.rect_filled(part, 0.0, color(&m.name));
            painter.with_clip_rect(part).text(
                part.left_center() + egui::vec2(5.0, 0.0),
                Align2::LEFT_CENTER,
                &m.name,
                FontId::proportional(12.0),
                Color32::WHITE,
            );
        }
        if let Some(x) = playhead.map(x_of).filter(|x| rect.x_range().contains(*x)) {
            let line = Stroke::new(1.0, crate::arrange::playhead_color());
            painter.vline(x, rect.y_range(), line);
        }

        let resp = ui.interact(rect, ui.scope_id().with("part_lane"), Sense::click());
        let tick_at = |p: Pos2| view.tick(p.x - rect.left()).max(0.0);
        let part_at = |tick: f64| {
            let mut hits = parts.iter();
            hits.find(|(m, end)| (m.tick.0 as f64..end.0 as f64).contains(&tick))
        };
        let pointer = resp.interact_pointer_pos();
        if resp.double_clicked() {
            if let Some(p) = pointer {
                if let Some((m, _)) = part_at(tick_at(p)) {
                    self.open(project, m.tick, p);
                }
            }
        } else if resp.clicked() {
            if let Some((m, _)) = pointer.and_then(|p| part_at(tick_at(p))) {
                actions.push(UiAction::Locate(m.tick));
            }
        }
        if resp.secondary_clicked() {
            self.clicked = pointer.map(|p| (Tick(tick_at(p) as i64), p));
        }
        let clicked = self.clicked;
        resp.context_menu(|ui| {
            let Some((tick, at)) = clicked else {
                return;
            };
            if let Some((m, end)) = part_at(tick.0 as f64) {
                ui.weak(&m.name);
                if ui.button("Rename…").clicked() {
                    self.open(project, m.tick, at);
                }
                if ui.button("Loop this part").clicked() {
                    actions.push(edit(vec![Edit::SetLoop(Some((m.tick, *end)))]));
                    looped = true;
                }
                if ui.button("Delete").clicked() {
                    actions.push(edit(vec![remove(m.id)]));
                }
                ui.separator();
            }
            if ui.button("New part here…").clicked() {
                self.open(project, start_of_part(project, snap, tick.0 as f64), at);
            }
        });
        resp.on_hover_text(
            "Click: jump there · double-click: rename · right-click: loop, delete, new part",
        );
        song.loop_enabled |= looped;
    }

    /// The little window with the name.
    fn popup(&mut self, ui: &Ui, project: &mut Project, actions: &mut Vec<UiAction>) {
        let Some(e) = &mut self.editing else {
            return;
        };
        // `Some(true)` = take the name, `Some(false)` = close.
        let mut done = None;
        let area = egui::Area::new(ui.scope_id().with("part_popup"))
            .fixed_pos(e.at + egui::vec2(0.0, 12.0))
            .order(egui::Order::Foreground)
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_max_width(300.0);
                    let hint =
                        egui::TextEdit::singleline(&mut e.name).hint_text("Name of the part");
                    let field = ui.add(hint);
                    if e.fresh {
                        field.request_focus();
                    }
                    if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        done = Some(true);
                    }
                    ui.horizontal_wrapped(|ui| {
                        for name in NAMES {
                            if ui.small_button(name).clicked() {
                                name.clone_into(&mut e.name);
                                done = Some(true);
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        if ui.button("OK").clicked() {
                            done = Some(true);
                        }
                        if ui.button("Cancel").clicked() {
                            done = Some(false);
                        }
                    });
                });
            });
        let fresh = std::mem::take(&mut e.fresh);
        let outside = !fresh && area.response.clicked_elsewhere();
        if outside || ui.input(|i| i.key_pressed(Key::Escape)) {
            done = done.or(Some(false));
        }
        let Some(keep) = done else {
            return;
        };
        let Some(e) = self
            .editing
            .take()
            .filter(|e| keep && !e.name.trim().is_empty())
        else {
            return;
        };
        let name = e.name.trim().to_owned();
        let old = project.markers.iter().find(|m| Some(m.id) == e.id);
        if old.is_some_and(|m| m.name == name) {
            return;
        }
        let mut edits: Vec<Edit> = old.map(|m| remove(m.id)).into_iter().collect();
        edits.push(Edit::AddMarker(Some(Marker {
            id: e.id.unwrap_or_else(|| MarkerId(project.alloc_id())),
            tick: e.tick,
            name,
        })));
        actions.push(edit(edits));
    }
}

/// Where a new part starts when the user points at `tick`: on the grid, without one on the bar.
pub(crate) fn start_of_part(project: &Project, snap: Snap, tick: f64) -> Tick {
    let snap = if snap == Snap::Off { Snap::Bar } else { snap };
    snap.floor(tick, &project.meter())
}

/// The parts in the order of the song with their ends: the next part, for the last one the end
/// of the last clip (or one bar, when nothing follows).
fn spans(project: &Project) -> Vec<(&Marker, Tick)> {
    let mut marks: Vec<&Marker> = project.markers.iter().collect();
    marks.sort_by_key(|m| m.tick);
    let clips = project.tracks.iter().flat_map(|t| &t.clips);
    let song_end = clips.map(|c| c.end()).max().unwrap_or(Tick(0));
    let next = marks.iter().skip(1).map(|m| m.tick).map(Some);
    let ends: Vec<Option<Tick>> = next.chain([None]).collect();
    let end_of = |m: &Marker, next: Option<Tick>| {
        next.unwrap_or_else(|| {
            let meter = project.meter();
            song_end.max(meter.bar_tick(meter.bar_index(m.tick) + 1))
        })
    };
    let parts = marks.into_iter().zip(ends);
    parts.map(|(m, next)| (m, end_of(m, next))).collect()
}

fn remove(id: MarkerId) -> Edit {
    Edit::RemoveMarker { id, removed: None }
}

fn edit(edits: Vec<Edit>) -> UiAction {
    UiAction::Edit {
        edit: Edit::Batch(edits),
        merge: false,
    }
}

/// The colour of a part; "Chorus 2" has the one of "Chorus".
fn color(name: &str) -> Color32 {
    let word = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == ' ');
    let sum: usize = word.to_lowercase().bytes().map(usize::from).sum();
    let [r, g, b] = COLORS.get(sum % COLORS.len()).copied().unwrap_or_default();
    Color32::from_rgb(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_reach_to_the_next_one() {
        let mut p = Project::default();
        for (id, tick) in [(1, 7_680), (2, 0)] {
            p.markers.push(Marker {
                id: MarkerId(id),
                tick: Tick(tick),
                name: "x".into(),
            });
        }
        let got: Vec<_> = spans(&p).iter().map(|(m, end)| (m.id.0, end.0)).collect();
        assert_eq!(
            got,
            [(2, 7_680), (1, 11_520)],
            "no clips: the last is a bar"
        );
    }

    #[test]
    fn numbered_parts_share_a_colour() {
        assert_eq!(color("Chorus"), color("chorus 2"));
        color("");
    }
}
