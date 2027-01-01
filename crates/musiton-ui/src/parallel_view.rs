//! The list of paths in a parallel device: one line per path with what it hears, its level,
//! pan, mute and solo. The selected path's effects are shown below it (`device_panel`).

use std::sync::LazyLock;

use egui::Ui;
use musiton_core::ids::{DeviceId, TrackId};
use musiton_core::parallel::{id, HEARS, PARAMS, SLOTS};
use musiton_core::params::ParamInfo;
use musiton_project::parallel::remove_path_edit;
use musiton_project::{DeviceSlot, Edit, Project, Track};

use crate::UiAction;

/// Width of a path's name.
const NAME_WIDTH: f32 = 130.0;

/// The knobs of a parallel device. Level and pan are called just that: they are shown for one
/// path at a time.
pub(crate) static KNOBS: LazyLock<Vec<ParamInfo>> = LazyLock::new(|| {
    let mut knobs = PARAMS.to_vec();
    for p in &mut knobs {
        match id::slot_of(p.id.0) {
            Some(slot) if p.id.0 == id::level(slot) => p.name = "Level",
            Some(slot) if p.id.0 == id::pan(slot) => p.name = "Pan",
            _ => {}
        }
    }
    knobs
});

fn info(param: u64) -> Option<&'static ParamInfo> {
    PARAMS.iter().find(|p| p.id.0 == param)
}

/// Whether some path of `d` hears only the lows, mids or highs.
pub(crate) fn uses_bands(d: &DeviceSlot) -> bool {
    let hears = |slot| d.param(id::hears(slot)).unwrap_or(0.0);
    d.paths.iter().any(|p| hears(p.slot) > 0.5)
}

/// The path shown: the one clicked last, or the last one.
pub(crate) fn shown_path(d: &DeviceSlot, selected: Option<u8>) -> Option<u8> {
    let there = |slot: &u8| d.paths.iter().any(|p| p.slot == *slot);
    selected
        .filter(there)
        .or_else(|| d.paths.last().map(|p| p.slot))
}

/// What the user did in the list, apart from plain edits.
pub(crate) enum PathClick {
    /// Show this path.
    Select(u8),
    /// The device changed: its paths or their names.
    Change(DeviceSlot),
}

/// Draws the paths of `d`. `at` is the song position while playing (automated values show).
pub(crate) fn path_list(
    ui: &mut Ui,
    project: &Project,
    t: &Track,
    d: &DeviceSlot,
    (at, shown): (Option<f64>, Option<u8>),
    actions: &mut Vec<UiAction>,
) -> Option<PathClick> {
    let mut click = None;
    for p in &d.paths {
        let slot = p.slot;
        ui.horizontal(|ui| {
            let selected = shown == Some(slot);
            let used = d_count(t, d.id, slot);
            let label = match used {
                0 => p.name.clone(),
                n => format!("{} ({n})", p.name),
            };
            let name = egui::Button::selectable(selected, label).truncate();
            let size = egui::vec2(NAME_WIDTH, ui.spacing().interact_size.y);
            let r = ui
                .add_sized(size, name)
                .on_hover_text("Show this path's effects");
            if r.clicked() {
                click = Some(PathClick::Select(slot));
            }
            hears_menu(ui, t.id, d, slot, actions);
            number(ui, t, d, (id::level(slot), "Level"), at, actions);
            number(ui, t, d, (id::pan(slot), "Pan"), at, actions);
            for (param, text, color, hint) in [
                (id::mute(slot), "M", crate::MUTE_COLOR, "Mute this path"),
                (
                    id::solo(slot),
                    "S",
                    crate::SOLO_COLOR,
                    "Hear only this path",
                ),
            ] {
                let on = value(t, d, param, at).0 > 0.5;
                if crate::toggle_chip(ui, on, text, color)
                    .on_hover_text(hint)
                    .clicked()
                {
                    let v = if on { 0.0 } else { 1.0 };
                    actions.push(set(t.id, d.id, param, v, false));
                }
            }
            let last = d.paths.len() == 1;
            let remove = egui::Button::new("x").small();
            if ui
                .add_enabled(!last, remove)
                .on_hover_text("Remove this path and its effects")
                .clicked()
            {
                if let Some(edit) = remove_path_edit(project, t.id, d.id, slot) {
                    actions.push(UiAction::Edit { edit, merge: false });
                }
            }
        });
    }
    let free = d.paths.len() < SLOTS;
    if ui
        .add_enabled(free, egui::Button::new("+ Path"))
        .on_hover_text("Another way through: a quiet copy of the sound for effects of its own")
        .clicked()
    {
        let mut more = d.clone();
        let name = format!("Path {}", d.paths.len() + 1);
        if more.add_path(&name).is_some() {
            click = Some(PathClick::Change(more));
        }
    }
    click
}

/// How many effects are in path `slot` of `device`.
fn d_count(t: &Track, device: DeviceId, slot: u8) -> usize {
    let place = musiton_project::PathRef { device, slot };
    t.devices.iter().filter(|d| d.path == Some(place)).count()
}

/// A field for the name of path `slot`; returns the renamed device.
pub(crate) fn name_field(ui: &mut Ui, d: &DeviceSlot, slot: u8) -> Option<DeviceSlot> {
    let path = d.paths.iter().position(|p| p.slot == slot)?;
    let id = egui::Id::unique(("path-name", d.id, slot));
    let mut text = ui
        .data(|m| m.get_temp::<String>(id))
        .unwrap_or_else(|| d.paths[path].name.clone());
    let field = egui::TextEdit::singleline(&mut text).desired_width(NAME_WIDTH);
    let r = ui.add(field).on_hover_text("Name of this path");
    if !r.lost_focus() {
        if r.has_focus() {
            ui.data_mut(|m| m.insert_temp(id, text));
        }
        return None;
    }
    ui.data_mut(|m| m.remove::<String>(id));
    let text = text.trim();
    if text.is_empty() || text == d.paths[path].name {
        return None;
    }
    let mut renamed = d.clone();
    renamed.paths[path].name = text.to_owned();
    Some(renamed)
}

/// The value of `param` now and whether automation sets it.
fn value(t: &Track, d: &DeviceSlot, param: u64, at: Option<f64>) -> (f32, bool) {
    let Some(p) = info(param) else {
        return (0.0, false);
    };
    let auto = at.and_then(|tick| crate::device_panel::automated_value(t, d.id, p, tick));
    let plain = d.param(param).unwrap_or(p.default);
    (auto.unwrap_or(plain), auto.is_some())
}

fn set(track: TrackId, device: DeviceId, param: u64, v: f32, merge: bool) -> UiAction {
    let default = info(param).map(|p| p.default);
    let edit = Edit::SetDeviceParam {
        track,
        device,
        param,
        value: (default != Some(v)).then_some(v),
    };
    UiAction::Edit { edit, merge }
}

/// Level or pan of a path as a number to drag.
fn number(
    ui: &mut Ui,
    t: &Track,
    d: &DeviceSlot,
    (param, name): (u64, &str),
    at: Option<f64>,
    actions: &mut Vec<UiAction>,
) {
    let Some(p) = info(param) else {
        return;
    };
    let (mut v, automated) = value(t, d, param, at);
    let pan = p.unit.is_empty();
    let field = egui::DragValue::new(&mut v)
        .range(p.min..=p.max)
        .speed((p.max - p.min) / 300.0)
        .max_decimals(if pan { 2 } else { 1 })
        .custom_formatter(move |v, _| match (pan, v) {
            (false, v) if v <= f64::from(musiton_core::parallel::SILENT_DB) => "-inf dB".into(),
            (false, v) => format!("{v:.1} dB"),
            (true, v) if v.abs() < 0.005 => "C".into(),
            (true, v) => format!("{}{:.0}", if v < 0.0 { "L" } else { "R" }, v.abs() * 100.0),
        })
        .custom_parser(move |text| parse(text, pan))
        .update_while_editing(false);
    let size = egui::vec2(if pan { 44.0 } else { 68.0 }, ui.spacing().interact_size.y);
    let hint = if automated {
        format!("{name} (automated)")
    } else {
        format!("{name}: drag, click to type, double-click for the standard value")
    };
    let r = ui.add_sized(size, field).on_hover_text(hint);
    if r.double_clicked() {
        actions.push(set(t.id, d.id, param, p.default, false));
    } else if r.changed() {
        let merge = r.dragged() && !r.drag_started();
        actions.push(set(t.id, d.id, param, v, merge));
    }
}

/// Reads what [`number`] writes: "-6 dB", "-inf", "C", "L30", "R 5", or a plain number.
fn parse(text: &str, pan: bool) -> Option<f64> {
    let text = text.trim().to_lowercase();
    if !pan {
        let text = text.trim_end_matches("db").trim();
        return if text == "-inf" {
            Some(f64::from(musiton_core::parallel::SILENT_DB))
        } else {
            text.parse().ok()
        };
    }
    let side = |rest: &str| rest.trim().parse::<f64>().ok().map(|v| v / 100.0);
    match text.chars().next()? {
        'c' => Some(0.0),
        'l' => side(&text[1..]).map(|v| -v),
        'r' => side(&text[1..]),
        _ => text.parse().ok(),
    }
}

/// The menu of what a path hears.
fn hears_menu(ui: &mut Ui, track: TrackId, d: &DeviceSlot, slot: u8, actions: &mut Vec<UiAction>) {
    let param = id::hears(slot);
    let now = d.param(param).unwrap_or(0.0).round().max(0.0) as usize;
    let mut pick = now;
    egui::ComboBox::from_id_salt(("path-hears", d.id, slot))
        .width(100.0)
        .selected_text(HEARS.get(now).copied().unwrap_or("?"))
        .show_ui(ui, |ui| {
            for (i, name) in HEARS.iter().enumerate() {
                ui.selectable_value(&mut pick, i, *name);
            }
        })
        .response
        .on_hover_text("What goes into this path");
    if pick != now {
        actions.push(set(track, d.id, param, pick as f32, false));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_values_are_read_like_they_are_shown() {
        for (text, pan, v) in [
            ("-6.0 dB", false, -6.0),
            ("-inf dB", false, -60.0),
            (" 3 ", false, 3.0),
            ("C", true, 0.0),
            ("L30", true, -0.3),
            ("r 5", true, 0.05),
            ("-0.5", true, -0.5),
        ] {
            let got = parse(text, pan).unwrap();
            assert!((got - v).abs() < 1e-9, "{text}: {got}");
        }
        for (text, pan) in [("", true), ("", false), ("lots", true), ("dB", false)] {
            assert_eq!(parse(text, pan), None, "{text}");
        }
    }

    #[test]
    fn the_shown_path_is_the_chosen_one_or_the_last() {
        let mut d = DeviceSlot::parallel(DeviceId(1));
        assert_eq!(shown_path(&d, None), Some(0));
        d.add_path("B");
        assert_eq!(shown_path(&d, None), Some(1));
        assert_eq!(shown_path(&d, Some(0)), Some(0));
        assert_eq!(shown_path(&d, Some(7)), Some(1));
        assert!(!uses_bands(&d));
        assert!(uses_bands(&DeviceSlot::parallel_bands(DeviceId(1))));
    }
}
