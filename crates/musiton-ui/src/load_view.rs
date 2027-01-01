//! The load window: what each track and device costs, how the load went over the last minutes,
//! the processor's cores and the graphics card.

use std::collections::{HashSet, VecDeque};

use egui::{pos2, vec2, Align2, Color32, FontId, Rect, RichText, Sense, Stroke, Ui};
use musiton_core::ids::TrackId;

/// Time between two entries of the history (seconds).
pub const STEP_SECS: f32 = 0.5;
/// Entries kept: five minutes.
pub const KEPT: usize = 600;
/// Tracks listed before "Show all".
const SHOWN: usize = 8;
/// From here on a dropout is near.
const HIGH: f32 = 0.8;

/// The audio load over one [`STEP_SECS`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Moment {
    /// Mean load (1 = all the time there is).
    pub mean: f32,
    /// The heaviest block.
    pub peak: f32,
    /// Dropouts.
    pub dropouts: u64,
    /// Bar that played (1 = song start).
    pub bar: Option<f64>,
}

/// The last minutes.
#[derive(Debug, Clone, Default)]
pub struct History(VecDeque<Moment>);

impl History {
    /// Adds the newest entry.
    pub fn push(&mut self, m: Moment) {
        if self.0.len() == KEPT {
            self.0.pop_front();
        }
        self.0.push_back(m);
    }

    /// Forgets everything.
    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// The heaviest moments, the worst first: at most `n`, none within five seconds of a worse
    /// one.
    fn worst(&self, n: usize) -> Vec<(usize, Moment)> {
        let mut all: Vec<(usize, Moment)> = self.0.iter().copied().enumerate().collect();
        all.sort_by(|a, b| {
            let key = |m: &Moment| (m.dropouts, m.peak);
            key(&b.1)
                .partial_cmp(&key(&a.1))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let apart = (5.0 / STEP_SECS) as usize;
        let mut out: Vec<(usize, Moment)> = Vec::new();
        for (i, m) in all {
            let heavy = m.dropouts > 0 || m.peak >= 0.5;
            if heavy && out.iter().all(|(o, _)| o.abs_diff(i) > apart) {
                out.push((i, m));
            }
            if out.len() == n {
                break;
            }
        }
        out
    }
}

/// What a device or another part of a track costs (share of the time there is).
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    /// Name.
    pub name: String,
    /// Its load.
    pub load: f32,
}

/// What a track costs.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackLoad {
    /// The track (`None` = master).
    pub track: Option<TrackId>,
    /// Name.
    pub name: String,
    /// Its colour.
    pub color: Color32,
    /// Everything together.
    pub load: f32,
    /// Its parts, in the order of the chain.
    pub parts: Vec<Part>,
}

/// What the computer does.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Computer {
    /// How busy each core is (0..1), by all programs.
    pub cores: Vec<f32>,
    /// Musiton's share of all cores together.
    pub own_cpu: Option<f32>,
    /// Memory Musiton uses (bytes).
    pub own_memory: Option<u64>,
    /// Memory all programs use.
    pub used_memory: u64,
    /// Memory there is.
    pub total_memory: u64,
    /// Musiton's share of the graphics card.
    pub own_gpu: Option<f32>,
    /// How busy the whole graphics card is.
    pub whole_gpu: Option<f32>,
}

/// How the window is drawn.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Frames {
    /// Time the processor needs for one picture (ms).
    pub millis: f32,
    /// The slowest picture of the last second (ms).
    pub worst: f32,
    /// Pictures in the last second.
    pub per_second: u32,
}

/// Everything the window shows.
pub struct LoadInput<'a> {
    /// The audio load over time.
    pub history: &'a History,
    /// The tracks (any order).
    pub tracks: &'a [TrackLoad],
    /// Work of the audio helper threads (share of the time there is).
    pub helpers: &'a [f32],
    /// Cores, memory and graphics card.
    pub computer: &'a Computer,
    /// Drawing.
    pub frames: Frames,
}

/// What was clicked.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LoadAction {
    /// Show this track.
    Select(TrackId),
    /// Go to this bar.
    Locate(f64),
}

/// The window's state.
#[derive(Debug, Default)]
pub struct LoadView {
    /// Tracks whose parts are shown.
    open: HashSet<Option<TrackId>>,
    /// All tracks are listed, not only the first [`SHOWN`].
    all: bool,
    /// The tracks, the most expensive first.
    order: Vec<Option<TrackId>>,
    /// Where the list was drawn last.
    list: Option<Rect>,
}

fn color(load: f32, ui: &Ui) -> Color32 {
    if load >= 1.0 {
        ui.visuals().error_fg_color
    } else if load >= HIGH {
        ui.visuals().warn_fg_color
    } else {
        ui.visuals().selection.bg_fill
    }
}

/// "12 %", with a decimal for small values.
fn percent(load: f32) -> String {
    let p = load * 100.0;
    if p < 9.95 {
        format!("{p:.1} %")
    } else {
        format!("{p:.0} %")
    }
}

fn size(bytes: u64) -> String {
    let mb = bytes as f64 / 1e6;
    if mb < 1_000.0 {
        format!("{mb:.0} MB")
    } else {
        format!("{:.1} GB", mb / 1_000.0)
    }
}

/// A bar over the rest of the row with its value behind it.
fn bar(ui: &mut Ui, load: f32, of: f32, fill: Color32) {
    const VALUE: f32 = 52.0;
    let width = (ui.available_width() - VALUE).max(20.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, 10.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 0.0, ui.visuals().extreme_bg_color);
    let share = (load / of.max(1e-6)).clamp(0.0, 1.0);
    let filled = Rect::from_min_size(rect.min, vec2(rect.width() * share, rect.height()));
    p.rect_filled(filled, 0.0, fill);
    ui.label(RichText::new(percent(load)).monospace().small());
}

fn row<R>(ui: &mut Ui, name_width: f32, name: impl FnOnce(&mut Ui) -> R) -> R {
    let height = ui.spacing().interact_size.y;
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(vec2(name_width, height), layout, |ui| {
        ui.set_width(name_width);
        name(ui)
    })
    .inner
}

const NAME: f32 = 190.0;

impl LoadView {
    /// Draws the window's contents.
    pub fn ui(&mut self, ui: &mut Ui, input: &LoadInput) -> Vec<LoadAction> {
        let mut actions = Vec::new();
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                ui.strong("Sound over the last five minutes");
                history(ui, input.history, &mut actions);
                ui.add_space(8.0);
                ui.strong("Tracks and effects");
                let list = ui.scope(|ui| self.tracks(ui, input.tracks, &mut actions));
                self.list = Some(list.response.rect);
                ui.add_space(8.0);
                ui.strong("Processor and memory");
                processor(ui, input.computer, input.helpers);
                ui.add_space(8.0);
                ui.strong("Graphics");
                graphics(ui, input.computer, &input.frames);
            });
        actions
    }

    fn tracks(&mut self, ui: &mut Ui, tracks: &[TrackLoad], actions: &mut Vec<LoadAction>) {
        if tracks.iter().all(|t| t.load <= 0.0) {
            ui.weak("Nothing is played right now.");
            return;
        }
        ui.weak("Share of the time there is for the sound; the most expensive is on top.");
        let most = tracks.iter().map(|t| t.load).fold(0.0, f32::max);
        // Rows do not change places under the pointer.
        if !self.list.is_some_and(|r| ui.rect_contains_pointer(r)) {
            let mut sorted: Vec<&TrackLoad> = tracks.iter().collect();
            sorted.sort_by(|a, b| b.load.total_cmp(&a.load));
            self.order = sorted.iter().map(|t| t.track).collect();
        }
        let place = |t: &TrackLoad| self.order.iter().position(|o| *o == t.track);
        let mut sorted: Vec<&TrackLoad> = tracks.iter().collect();
        sorted.sort_by_key(|t| place(t).unwrap_or(usize::MAX));
        let count = sorted.len();
        let shown = if self.all { count } else { SHOWN };
        for t in sorted.into_iter().take(shown) {
            ui.horizontal(|ui| {
                let open = self.open.contains(&t.track);
                row(ui, NAME, |ui| {
                    let arrow = if open { "▼" } else { "▶" };
                    let arrow = egui::Button::new(RichText::new(arrow).small()).frame(false);
                    let arrow = ui.add_enabled(!t.parts.is_empty(), arrow);
                    if arrow
                        .on_hover_text("Show its instrument and effects")
                        .clicked()
                    {
                        if open {
                            self.open.remove(&t.track);
                        } else {
                            self.open.insert(t.track);
                        }
                    }
                    let (mark, _) = ui.allocate_exact_size(vec2(4.0, 12.0), Sense::hover());
                    ui.painter().rect_filled(mark, 0.0, t.color);
                    match t.track {
                        Some(id) => {
                            let name = egui::Button::new(&t.name).frame(false).truncate();
                            if ui.add(name).on_hover_text("Select this track").clicked() {
                                actions.push(LoadAction::Select(id));
                            }
                        }
                        None => {
                            ui.label(&t.name);
                        }
                    }
                });
                bar(ui, t.load, most, color(t.load, ui));
            });
            if self.open.contains(&t.track) {
                for part in &t.parts {
                    ui.horizontal(|ui| {
                        row(ui, NAME, |ui| {
                            ui.add_space(34.0);
                            ui.add(egui::Label::new(RichText::new(&part.name).weak()).truncate());
                        });
                        bar(ui, part.load, most, ui.visuals().weak_text_color());
                    });
                }
            }
        }
        if count > SHOWN {
            let text = if self.all {
                "Show fewer".to_owned()
            } else {
                format!("Show all {count}")
            };
            if ui.button(text).clicked() {
                self.all = !self.all;
            }
        }
    }
}

fn history(ui: &mut Ui, history: &History, actions: &mut Vec<LoadAction>) {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 110.0), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 0.0, ui.visuals().extreme_bg_color);
    // 100 % is a little below the top, so that overloads show.
    let top = 1.2;
    let y = |load: f32| rect.bottom() - rect.height() * (load / top).clamp(0.0, 1.0);
    let step = rect.width() / KEPT as f32;
    let first = KEPT - history.0.len().min(KEPT);
    let x = |i: usize| rect.left() + (first + i) as f32 * step;
    let weak = ui.visuals().weak_text_color();
    for (load, label) in [(0.5, "50 %"), (1.0, "100 %")] {
        let line = Stroke::new(1.0, weak.gamma_multiply(0.35));
        p.hline(rect.x_range(), y(load), line);
        let at = pos2(rect.left() + 3.0, y(load) - 1.0);
        p.text(
            at,
            Align2::LEFT_BOTTOM,
            label,
            FontId::proportional(9.0),
            weak,
        );
    }
    for (i, m) in history.0.iter().enumerate() {
        let column = |from: f32, to: f32| {
            Rect::from_min_max(pos2(x(i), y(to)), pos2(x(i) + step.max(1.0), y(from)))
        };
        let c = color(m.peak, ui);
        p.rect_filled(column(0.0, m.peak), 0.0, c.gamma_multiply(0.45));
        p.rect_filled(column(0.0, m.mean), 0.0, c);
        if m.dropouts > 0 {
            let mark = Rect::from_min_size(pos2(x(i), rect.top()), vec2(step.max(2.0), 6.0));
            p.rect_filled(mark, 0.0, ui.visuals().error_fg_color);
        }
    }
    let about = |m: &Moment| {
        let bar = m
            .bar
            .map_or(String::new(), |b| format!(" at bar {}", b.floor()));
        let lost = match m.dropouts {
            0 => String::new(),
            1 => ", 1 dropout".into(),
            n => format!(", {n} dropouts"),
        };
        format!("{}{bar}{lost}", percent(m.peak))
    };
    if let Some(at) = response.hover_pos() {
        let i = ((at.x - rect.left()) / step) as usize;
        if let Some(m) = i.checked_sub(first).and_then(|i| history.0.get(i)) {
            let ago = (KEPT - i) as f32 * STEP_SECS;
            let text = format!("{ago:.0} s ago: {}, mean {}", about(m), percent(m.mean));
            response.on_hover_text_at_pointer(text);
        }
    }
    ui.weak("Solid: mean, pale: heaviest moment, red on top: dropout.");
    let worst = history.worst(5);
    if !worst.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.label("Heaviest:");
            for (_, m) in worst {
                let r = ui.add_enabled(m.bar.is_some(), egui::Button::new(about(&m)).small());
                if let (true, Some(bar)) = (r.on_hover_text("Go there").clicked(), m.bar) {
                    actions.push(LoadAction::Locate(bar.floor()));
                }
            }
        });
    }
}

fn line(ui: &mut Ui, name: &str, load: f32) {
    ui.horizontal(|ui| {
        row(ui, NAME, |ui| ui.label(name));
        bar(ui, load, 1.0, color(load, ui));
    });
}

fn processor(ui: &mut Ui, c: &Computer, helpers: &[f32]) {
    if c.cores.is_empty() {
        ui.weak("Reading …");
        return;
    }
    if let Some(own) = c.own_cpu {
        line(ui, "Musiton (of all cores)", own);
    }
    // All cores side by side, with what everything on the computer does.
    ui.horizontal_wrapped(|ui| {
        row(ui, NAME, |ui| {
            ui.label("Cores (all programs)");
        });
        for (i, load) in c.cores.iter().enumerate() {
            let (rect, r) = ui.allocate_exact_size(vec2(14.0, 34.0), Sense::hover());
            let p = ui.painter();
            p.rect_filled(rect, 0.0, ui.visuals().extreme_bg_color);
            let height = rect.height() * load.clamp(0.0, 1.0);
            let filled = Rect::from_min_max(pos2(rect.left(), rect.bottom() - height), rect.max);
            p.rect_filled(filled, 0.0, color(*load, ui));
            r.on_hover_text(format!("Core {}: {}", i + 1, percent(*load)));
        }
    });
    for (i, load) in helpers.iter().enumerate() {
        line(ui, &format!("Sound helper {}", i + 1), *load);
    }
    if helpers.iter().all(|h| *h <= 0.0) && !helpers.is_empty() {
        ui.weak("The helpers rest: one core is enough for this song.");
    }
    let own = c.own_memory.map_or("?".into(), size);
    let (used, total) = (size(c.used_memory), size(c.total_memory));
    ui.label(format!(
        "Memory: Musiton {own}, all programs {used} of {total}"
    ));
}

fn graphics(ui: &mut Ui, c: &Computer, f: &Frames) {
    ui.label(format!(
        "One picture takes {:.1} ms (slowest {:.1} ms), {} in the last second",
        f.millis, f.worst, f.per_second
    ))
    .on_hover_text(
        "Musiton only draws when something changes. Up to 16 ms a picture is smooth (60 in a \
         second).",
    );
    if let Some(own) = c.own_gpu {
        line(ui, "Graphics card (Musiton)", own);
    }
    if let Some(whole) = c.whole_gpu {
        line(ui, "Graphics card (all)", whole);
    }
    if c.own_gpu.is_none() && c.whole_gpu.is_none() {
        ui.weak("The graphics card does not tell how busy it is.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_history_keeps_five_minutes_and_names_the_worst_places() {
        let mut h = History::default();
        for i in 0..KEPT + 50 {
            h.push(Moment {
                mean: 0.1,
                peak: match i {
                    200 => 0.9,
                    202 => 0.8,
                    400 => 0.6,
                    _ => 0.2,
                },
                dropouts: u64::from(i == 500),
                bar: Some(i as f64),
            });
        }
        assert_eq!(h.0.len(), KEPT);
        let bars: Vec<f64> = h.worst(5).iter().filter_map(|(_, m)| m.bar).collect();
        // The dropout first; 202 is too near to 200.
        assert_eq!(bars, [500.0, 200.0, 400.0]);
    }

    #[test]
    fn everything_is_drawn_and_a_click_selects_the_track() {
        let mut history = History::default();
        history.push(Moment {
            mean: 0.4,
            peak: 1.3,
            dropouts: 2,
            bar: Some(9.5),
        });
        let tracks = [0.1, 0.5].map(|load| TrackLoad {
            track: Some(TrackId((load * 10.0) as u64)),
            name: format!("Track {load}"),
            color: Color32::RED,
            load,
            parts: vec![Part {
                name: "Reverb".into(),
                load: load / 2.0,
            }],
        });
        let computer = Computer {
            cores: vec![0.2, 1.0],
            own_gpu: Some(0.1),
            ..Computer::default()
        };
        let input = LoadInput {
            history: &history,
            tracks: &tracks,
            helpers: &[0.0, 0.3],
            computer: &computer,
            frames: Frames::default(),
        };
        let ctx = egui::Context::default();
        let mut view = LoadView::default();
        let mut labels = Vec::new();
        let mut actions = Vec::new();
        let mut frame = |key: Option<egui::Key>| {
            let events = key.map(|key| egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
            let raw = egui::RawInput {
                events: events.into_iter().collect(),
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                actions.extend(view.ui(ui, &input));
            });
            out.textures_delta.clear();
            for e in out.platform_output.events {
                if let egui::output::OutputEvent::FocusGained(w) = e {
                    labels.push(w.label.unwrap_or_default());
                }
            }
            labels.last().cloned().unwrap_or_default()
        };
        frame(None);
        for _ in 0..30 {
            if frame(Some(egui::Key::Tab)) == "Track 0.5" {
                break;
            }
        }
        frame(Some(egui::Key::Space));
        frame(None);
        assert_eq!(actions, [LoadAction::Select(TrackId(5))]);
    }
}
