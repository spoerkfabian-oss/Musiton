//! The step pattern of the time shaper: a row of actions to paint and a row of levels to
//! draw, in place of its 32 knobs.

use egui::{Align2, Color32, FontId, Id, Pos2, Rect, Response, Sense, Stroke, Ui};
use musiton_core::params::{ParamInfo, ParamKind};

use crate::device_picture::PicSize;

/// Height of the actions.
const ACTIONS: f32 = 28.0;
/// A level this near the top is the top.
const SNAP: f32 = 0.04;

/// Whether the pattern shows the parameter called `name`.
pub fn shows(name: &str) -> bool {
    name.starts_with("Action ") || name.starts_with("Level ")
}

/// Where a parameter stands.
#[derive(Debug, Clone, Copy)]
pub struct Value {
    /// What is heard (and shown).
    pub now: f32,
    /// What it is set to.
    pub set: f32,
    /// Automation moves it: it cannot be drawn.
    pub automated: bool,
}

/// What was drawn: new values of one row, and whether they belong to the stroke before.
pub struct Drawn {
    /// (parameter id, value) of every step of the row.
    pub values: Vec<(u64, f32)>,
    /// The stroke goes on.
    pub merge: bool,
}

/// A stroke in progress.
#[derive(Clone, Copy, Default)]
struct Drag {
    /// Step and level where the pointer was last.
    at: (usize, f32),
    /// What it paints (actions).
    paint: f32,
    changed: bool,
}

/// Text of an action that fits into a step.
fn short(action: &str) -> &str {
    match action {
        "Play" => "",
        "Tape stop" => "Stop",
        "Speed up" => "Up",
        "Reverse" => "Rev",
        "Half speed" => "Half",
        "Scratch" => "Scr",
        "Repeat 1/16 triplet" => "1/16T",
        other => other.strip_prefix("Repeat ").unwrap_or(other),
    }
}

fn hint(action: &str) -> &'static str {
    match action {
        "Play" => "Nothing happens: use it to erase",
        "Tape stop" => "Slows down to a stop, over all steps next to each other",
        "Speed up" => "Starts slowly and catches up at the end",
        "Reverse" => "Plays what came before it backwards",
        "Half speed" => "Half as fast, an octave lower",
        "Scratch" => "Back and forth like a record",
        _ => "The start of these steps again and again: paint over several",
    }
}

fn color(action: usize) -> Color32 {
    const COLORS: [[u8; 3]; 6] = [
        [90, 140, 210],
        [215, 85, 80],
        [222, 155, 65],
        [150, 105, 215],
        [85, 175, 125],
        [205, 95, 165],
    ];
    // All repeats share one colour.
    let [r, g, b] = COLORS[action.saturating_sub(4) % COLORS.len()];
    Color32::from_rgb(r, g, b)
}

/// Draws the pattern of `params`, which stand at `value`; `beat` is the song position while
/// playing. Returns what was drawn with the mouse.
pub fn show(
    ui: &mut Ui,
    id: Id,
    params: &[ParamInfo],
    at: &dyn Fn(&ParamInfo) -> Value,
    beat: Option<f64>,
    size: PicSize,
) -> Option<Drawn> {
    let value = |p: &ParamInfo| at(p).now;
    let row = |start: &str| -> Vec<&ParamInfo> {
        params
            .iter()
            .filter(|p| p.name.starts_with(start))
            .collect()
    };
    let (actions, levels) = (row("Action "), row("Level "));
    let ParamKind::Choice(names) = actions.first()?.kind else {
        return None;
    };
    let named = |name: &str| params.iter().find(|p| p.name == name);
    let used = named("Steps").map_or(actions.len(), |p| value(p).round().max(1.0) as usize);
    let playing = named("Step").zip(beat).and_then(|(p, beat)| {
        let ParamKind::Choice(steps) = p.kind else {
            return None;
        };
        let label = steps.get(value(p).round().max(0.0) as usize)?;
        let len: f64 = 4.0 / label.strip_prefix("1/")?.parse::<f64>().ok()?;
        Some((beat / len).rem_euclid(used as f64) as usize)
    });

    let brush_id = id.with("brush");
    let mut brush = ui.data(|d| d.get_temp::<usize>(brush_id)).unwrap_or(2);
    ui.horizontal_wrapped(|ui| {
        ui.label("Paint").on_hover_text(
            "Choose what to paint and draw it over the steps. The bars below are the level of \
             each step",
        );
        for (k, name) in names.iter().enumerate() {
            let text = egui::RichText::new(*name);
            let text = if k > 0 { text.color(color(k)) } else { text };
            let button = ui.selectable_label(brush == k, text);
            if button.on_hover_text(hint(name)).clicked() {
                brush = k;
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(brush_id, brush));

    let n = actions.len().max(1);
    // The widest a step gets, and the height of the levels.
    let (widest, height) = match size {
        PicSize::S => (32.0, 32.0),
        PicSize::L => (48.0, 56.0),
        PicSize::XL => (f32::INFINITY, 120.0),
    };
    let width = crate::device_picture::visible_width(ui).min(widest * n as f32);
    let all = egui::vec2(width, ACTIONS + 4.0 + height);
    let (rect, _) = ui.allocate_exact_size(all, Sense::hover());
    let (top, bottom) = rect.split_top_bottom_at_y(rect.top() + ACTIONS + 2.0);
    let top = top.with_max_y(rect.top() + ACTIONS);
    let bottom = bottom.with_min_y(rect.bottom() - height);
    let step = width / n as f32;
    let cell = |row: Rect, k: usize| {
        let x = rect.left() + k as f32 * step;
        Rect::from_min_max(
            Pos2::new(x + 1.0, row.top()),
            Pos2::new(x + step - 1.0, row.bottom()),
        )
    };
    let painter = ui.painter_at(rect);
    let v = ui.visuals();
    let (text, weak) = (v.strong_text_color(), v.weak_text_color());
    for (k, p) in actions.iter().enumerate() {
        let action = (value(p).round().max(0.0) as usize).min(names.len().saturating_sub(1));
        let dim = if k < used { 1.0 } else { 0.25 };
        // The steps of a beat belong together.
        let empty = crate::look::gray(v, if k / 4 % 2 == 0 { 44 } else { 34 });
        let fill = if action == 0 { empty } else { color(action) };
        let r = cell(top, k);
        painter.rect_filled(r, 2.0, fill.gamma_multiply(dim));
        let name = names.get(action).copied().unwrap_or_default();
        let ink = Color32::WHITE.gamma_multiply(dim);
        let font = FontId::proportional((step * 0.3).clamp(8.0, 12.0));
        painter.text(r.center(), Align2::CENTER_CENTER, short(name), font, ink);
        let r = cell(bottom, k);
        painter.rect_filled(r, 2.0, empty.gamma_multiply(dim));
        let level = levels.get(k).map_or(1.0, |p| value(p).clamp(0.0, 1.0));
        let bar = r.with_min_y(r.bottom() - level * r.height());
        let ink = if playing == Some(k) { text } else { weak };
        painter.rect_filled(bar, 2.0, ink.gamma_multiply(dim * 0.8));
        if playing == Some(k) {
            let frame = Stroke::new(1.5, text);
            painter.rect_stroke(cell(top, k), 2.0, frame, egui::StrokeKind::Inside);
        }
    }

    let step_at = |x: f32| (((x - rect.left()) / step).max(0.0) as usize).min(n - 1);
    let paint = ui.interact(top, id.with("actions"), Sense::click_and_drag());
    let draw = ui.interact(bottom, id.with("levels"), Sense::click_and_drag());
    if let Some(k) = paint.hover_pos().map(|p| step_at(p.x)) {
        let name = actions.get(k).and_then(|p| names.get(value(p) as usize));
        let name = name.copied().unwrap_or_default();
        paint
            .clone()
            .on_hover_text_at_pointer(format!("Step {}: {name}", k + 1));
    }
    let painted = stroke(ui, &paint, &actions, at, |pos, old| {
        let k = step_at(pos.x);
        // A click on what is there already takes it away.
        let there = actions.get(k).map(|p| value(p).round() as usize) == Some(brush);
        let paint = old.unwrap_or(if there { 0.0 } else { brush as f32 });
        (k, paint)
    });
    let drawn = stroke(ui, &draw, &levels, at, |pos, _| {
        let level = ((bottom.bottom() - pos.y) / bottom.height()).clamp(0.0, 1.0);
        let level = if level > 1.0 - SNAP { 1.0 } else { level };
        (step_at(pos.x), if level < SNAP { 0.0 } else { level })
    });
    painted.or(drawn)
}

/// Follows the pressed mouse over a row: `at` tells the step and its new value (it gets the
/// value the stroke started with).
fn stroke(
    ui: &Ui,
    response: &Response,
    row: &[&ParamInfo],
    value: &dyn Fn(&ParamInfo) -> Value,
    at: impl Fn(Pos2, Option<f32>) -> (usize, f32),
) -> Option<Drawn> {
    let id = response.id.with("stroke");
    let Some(pos) = response
        .interact_pointer_pos()
        .filter(|_| response.is_pointer_button_down_on())
    else {
        ui.data_mut(|d| d.remove_temp::<Drag>(id));
        return None;
    };
    let before: Option<Drag> = ui.data(|d| d.get_temp(id));
    let (k, new) = at(pos, before.map(|b| b.paint));
    let (from, start) = before.map_or((k, new), |b| b.at);
    let mut values: Vec<(u64, f32)> = row.iter().map(|p| (p.id.0, value(p).set)).collect();
    let mut changed = false;
    // A fast mouse skips steps: they lie on the line between.
    for j in from.min(k)..=from.max(k) {
        let share = if from == k {
            1.0
        } else {
            j.abs_diff(from) as f32 / k.abs_diff(from) as f32
        };
        let fixed = row.get(j).is_none_or(|p| value(p).automated);
        if let Some((_, old)) = values.get_mut(j).filter(|_| !fixed) {
            let v = start + (new - start) * share;
            changed |= *old != v;
            *old = v;
        }
    }
    let drag = Drag {
        at: (k, new),
        paint: before.map_or(new, |b| b.paint),
        changed: changed || before.is_some_and(|b| b.changed),
    };
    ui.data_mut(|d| d.insert_temp(id, drag));
    changed.then(|| Drawn {
        values,
        merge: before.is_some_and(|b| b.changed),
    })
}
