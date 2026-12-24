//! Mixer: one channel strip per track plus the master.

use std::collections::HashMap;

use egui::{Color32, Pos2, Rect, Sense, Stroke, Ui};
use musiton_core::ids::TrackId;
use musiton_core::units::gain_to_db;
use musiton_project::{
    AutoMode, ChannelStrip, Edit, InputRoute, MonitorMode, OutputRoute, ParamTarget, Project,
    SendRoute, Track, TrackKind, PAN_PARAM, VOLUME_PARAM,
};

use crate::UiAction;

/// Lowest fader position in dB (treated as silence).
pub const FADER_MIN_DB: f32 = -60.0;
/// Highest fader position in dB.
pub const FADER_MAX_DB: f32 = 6.0;
/// Most height for output routing and sends (more sends scroll).
const ROUTING_MAX: f32 = 136.0;
/// Height of one row of routing controls.
const ROUTING_ROW: f32 = 24.0;
/// Width of one strip.
const STRIP_WIDTH: f32 = 96.0;
/// Smallest height of fader and meter (a lower panel scrolls).
const FADER_MIN_HEIGHT: f32 = 100.0;
/// Height of everything in a strip but the routing area and the fader.
const STRIP_REST: f32 = 156.0;
/// Width of a fader's cap.
const FADER_WIDTH: f32 = 30.0;
/// Peak display falls this many dB per second.
const PEAK_FALL_DB_PER_S: f32 = 20.0;

/// Levels measured since the last frame: (peak, RMS) per channel, linear.
pub type Levels = HashMap<Option<TrackId>, ([f32; 2], [f32; 2])>;

/// Displayed meter state of one strip.
#[derive(Debug, Clone, Copy)]
struct MeterState {
    peak_db: [f32; 2],
    rms_db: [f32; 2],
    clipped: bool,
}

impl Default for MeterState {
    /// Silence.
    fn default() -> Self {
        Self {
            peak_db: [FADER_MIN_DB; 2],
            rms_db: [FADER_MIN_DB; 2],
            clipped: false,
        }
    }
}

/// Mixer view state (meter ballistics).
#[derive(Debug, Default)]
pub struct Mixer {
    /// The track selected in the arrangement (its strip is highlighted).
    pub selected: Option<TrackId>,
    meters: HashMap<Option<TrackId>, MeterState>,
    /// The running drag of a fader has already changed the volume (one undo step).
    fader_moved: bool,
    /// Size of each strip when it was last drawn.
    sizes: HashMap<Option<TrackId>, egui::Vec2>,
    /// Channels of the audio input device (0 = no input).
    pub input_channels: usize,
    /// Song position in ticks; volume/pan controls then show automated values.
    pub playhead: Option<f64>,
}

impl Mixer {
    /// Draws the mixer. `levels` are this frame's meter readings.
    pub fn ui(&mut self, ui: &mut Ui, project: &Project, levels: &Levels) -> Vec<UiAction> {
        let dt = ui.input(|i| i.stable_dt).min(0.1);
        for (key, (peak, rms)) in levels {
            let m = self.meters.entry(*key).or_default();
            for ch in 0..2 {
                let p = gain_to_db(peak[ch]).max(FADER_MIN_DB);
                m.peak_db[ch] = p.max(m.peak_db[ch] - PEAK_FALL_DB_PER_S * dt);
                m.rms_db[ch] = gain_to_db(rms[ch]).max(FADER_MIN_DB);
                m.clipped |= peak[ch] > 1.0;
            }
        }
        let mut actions = Vec::new();
        // All strips line up: the routing area fits the strip that needs the most rows, and
        // the faders take the rest of the panel's height.
        let routing = project
            .tracks
            .iter()
            .filter(|t| t.kind != TrackKind::Folder)
            .map(|t| routing_rows(project, t))
            .fold(1.0, f32::max);
        let routing = (routing * ROUTING_ROW).min(ROUTING_MAX);
        // The "Auto" switch under a fader takes a row of its own.
        let auto_row = if project.tracks.iter().any(|t| {
            t.automation.iter().any(|l| {
                matches!(l.target, ParamTarget::Volume | ParamTarget::Pan)
                    && l.mode == AutoMode::Read
                    && !l.points.is_empty()
            })
        }) {
            ROUTING_ROW
        } else {
            0.0
        };
        let fader = (ui.available_height() - routing - STRIP_REST - auto_row).max(FADER_MIN_HEIGHT);
        let size = Sizes { routing, fader };
        egui::ScrollArea::both()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    for t in project
                        .tracks
                        .iter()
                        .filter(|t| t.kind != TrackKind::Folder)
                    {
                        self.strip_if_visible(ui, project, Some(t), size, &mut actions);
                    }
                    self.strip_if_visible(ui, project, None, size, &mut actions);
                });
            });
        actions
    }

    /// Draws a strip, or only keeps its place while it is scrolled out of view (big
    /// songs have hundreds).
    fn strip_if_visible(
        &mut self,
        ui: &mut Ui,
        project: &Project,
        track: Option<&Track>,
        sizes: Sizes,
        actions: &mut Vec<UiAction>,
    ) {
        let id = track.map(|t| t.id);
        let from = ui.cursor().min;
        if let Some(size) = self.sizes.get(&id) {
            if !ui.is_rect_visible(egui::Rect::from_min_size(from, *size)) {
                // Only the width: the strips on screen set the height, which changes with the
                // panel, while this one was last measured.
                ui.allocate_space(egui::vec2(size.x, 0.0));
                return;
            }
        }
        let size = ui
            .scope(|ui| self.strip(ui, project, track, sizes, actions))
            .response
            .rect
            .size();
        self.sizes.insert(id, size);
    }

    fn strip(
        &mut self,
        ui: &mut Ui,
        project: &Project,
        track: Option<&Track>,
        size: Sizes,
        actions: &mut Vec<UiAction>,
    ) {
        let id = track.map(|t| t.id);
        let strip = track.map_or(&project.master, |t| &t.strip);
        let mut edited = strip.clone();
        // Automated volume/pan: the controls show the values the lanes set.
        let lane_value = |target: ParamTarget| {
            let t = track?;
            let tick = self.playhead?;
            t.automation
                .iter()
                .find(|l| l.target == target && l.mode != AutoMode::Off)
                .and_then(|l| l.value_at(tick))
        };
        // A lane in Read mode owns the control: moving it would be undone at once.
        let read_only = |target: ParamTarget| {
            track.is_some_and(|t| {
                t.automation
                    .iter()
                    .any(|l| l.target == target && l.mode == AutoMode::Read && !l.points.is_empty())
            })
        };
        let gain_locked = read_only(ParamTarget::Volume);
        let pan_locked = read_only(ParamTarget::Pan);
        let auto_gain = lane_value(ParamTarget::Volume).map(|x| VOLUME_PARAM.from_normalized(x));
        let auto_pan = lane_value(ParamTarget::Pan).map(|x| PAN_PARAM.from_normalized(x));
        if let Some(g) = auto_gain {
            edited.gain_db = g;
        }
        if let Some(p) = auto_pan {
            edited.pan = p;
        }
        edited.gain_db = edited.gain_db.max(FADER_MIN_DB);
        let mut merge = false;
        let mut changed = false;
        let (mut gain_moved, mut pan_moved) = (false, false);

        let selected = track.is_some_and(|t| Some(t.id) == self.selected);
        let fill = if selected {
            ui.visuals().selection.bg_fill.gamma_multiply(0.5)
        } else {
            crate::look::shades(ui.visuals()).raised
        };
        let card = egui::Frame::new()
            .fill(fill)
            .inner_margin(egui::Margin::symmetric(7, 6));
        // The frame alone would go on in the row's direction.
        let content = |ui: &mut Ui| {
            ui.set_width(STRIP_WIDTH);
            let (name, color) = track.map_or(("Master".to_owned(), [200, 200, 200]), |t| {
                (t.name.clone(), t.color)
            });
            let (r, _) = ui.allocate_exact_size(egui::vec2(STRIP_WIDTH, 4.0), Sense::hover());
            ui.painter()
                .rect_filled(r, 0.0, Color32::from_rgb(color[0], color[1], color[2]));
            ui.add(egui::Label::new(crate::look::title(name)).truncate());

            // Fixed-height routing area so all faders line up.
            let (area, _) =
                ui.allocate_exact_size(egui::vec2(STRIP_WIDTH, size.routing), Sense::hover());
            // A child that does not allocate in the strip again (the area is already taken).
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
            child.set_clip_rect(area.intersect(ui.clip_rect()));
            {
                let ui = &mut child;
                if let Some(t) = track {
                    self.output_combo(ui, project, t, actions);
                    if t.kind == TrackKind::Audio {
                        self.record_setup(ui, t, actions);
                    }
                    egui::ScrollArea::vertical()
                        .id_salt(("sends", t.id))
                        .max_height(ui.available_height())
                        .show(ui, |ui| {
                            self.sends(ui, project, t, &mut edited, &mut changed, &mut merge);
                        });
                }
            }

            // Pan knob, with mute and solo beside it.
            ui.horizontal(|ui| {
                let r = ui
                    .add_enabled_ui(!pan_locked, |ui| {
                        let id = ui.scope_id().with(("pan", id));
                        crate::device_panel::knob_with_text(
                            ui,
                            id,
                            &PAN_PARAM,
                            &mut edited.pan,
                            auto_pan.is_some(),
                            &pan_text,
                        )
                    })
                    .inner;
                let (r, moved) = r;
                let r = r.on_disabled_hover_text(
                    "Pan follows its automation lane (Read). Click \"Auto\" below to switch it \
                     off.",
                );
                if moved {
                    pan_moved = true;
                    changed = true;
                    merge = r.dragged() && !r.drag_started();
                }
                ui.vertical(|ui| {
                    if crate::toggle_chip(ui, edited.mute, "M", crate::MUTE_COLOR)
                        .on_hover_text("Mute")
                        .clicked()
                    {
                        edited.mute = !edited.mute;
                        changed = true;
                    }
                    if track.is_some()
                        && crate::toggle_chip(ui, edited.solo, "S", crate::SOLO_COLOR)
                            .on_hover_text("Solo")
                            .clicked()
                    {
                        edited.solo = !edited.solo;
                        changed = true;
                    }
                    if track.is_some_and(|t| t.kind == TrackKind::Bus)
                        && crate::toggle_chip(ui, edited.solo_safe, "SS", crate::SOLO_COLOR)
                            .on_hover_text("Solo safe: keeps playing when other tracks are soloed")
                            .clicked()
                    {
                        edited.solo_safe = !edited.solo_safe;
                        changed = true;
                    }
                });
            });

            // Fader + meter.
            ui.horizontal(|ui| {
                let r = ui
                    .add_enabled_ui(!gain_locked, |ui| {
                        let range = FADER_MIN_DB..=FADER_MAX_DB;
                        let size = egui::vec2(FADER_WIDTH, size.fader);
                        crate::look::fader(ui, &mut edited.gain_db, range, size)
                    })
                    .inner;
                let r = if gain_locked {
                    r.on_disabled_hover_text(
                        "Volume follows its automation lane (Read). Click \"Auto\" below to \
                         switch it off.",
                    )
                } else if auto_gain.is_some() {
                    r.on_hover_text("Automated – moving it records into the lane")
                } else {
                    r
                };
                if r.double_clicked() {
                    edited.gain_db = 0.0;
                }
                if r.drag_started() {
                    self.fader_moved = false;
                }
                if r.changed() || r.double_clicked() {
                    gain_moved = true;
                    changed = true;
                    merge = r.dragged() && std::mem::replace(&mut self.fader_moved, true);
                }
                let m = self.meters.entry(id).or_default();
                if meter(ui, m, size.fader) {
                    m.clipped = false;
                }
            });
            let db = if edited.gain_db <= FADER_MIN_DB {
                "−∞ dB".to_owned()
            } else {
                // Rounded first: a hair below 0 would read "-0.0".
                let db = (edited.gain_db * 10.0).round() / 10.0 + 0.0;
                format!("{db:+.1} dB")
            };
            ui.monospace(db);
            if let Some(t) = track.filter(|_| gain_locked || pan_locked) {
                let auto = egui::RichText::new("Auto").color(Color32::from_rgb(90, 200, 120));
                if ui
                    .small_button(auto)
                    .on_hover_text(
                        "Volume/pan are controlled by automation (Read). Click to switch \
                         those lanes off and use the controls again (the points stay).",
                    )
                    .clicked()
                {
                    let mut lanes = t.automation.clone();
                    for l in &mut lanes {
                        if matches!(l.target, ParamTarget::Volume | ParamTarget::Pan)
                            && l.mode == AutoMode::Read
                        {
                            l.mode = AutoMode::Off;
                        }
                    }
                    actions.push(UiAction::Edit {
                        edit: musiton_project::Edit::SetAutomation { track: t.id, lanes },
                        merge: false,
                    });
                }
            }
        };
        card.show(ui, |ui| ui.vertical(content));
        if changed {
            // Automated values that were only displayed keep their static setting.
            if auto_gain.is_some() && !gain_moved {
                edited.gain_db = strip.gain_db;
            }
            if auto_pan.is_some() && !pan_moved {
                edited.pan = strip.pan;
            }
            if edited.gain_db <= FADER_MIN_DB {
                // Bottom of the fader = silence (db_to_gain gives 0 below −144 dB).
                edited.gain_db = -200.0;
            }
            actions.push(UiAction::Edit {
                edit: Edit::SetStrip {
                    track: id,
                    strip: edited,
                },
                merge,
            });
        }
    }

    fn record_setup(&self, ui: &mut Ui, t: &Track, actions: &mut Vec<UiAction>) {
        let mut rec = t.record;
        let label = |i: InputRoute| match i {
            InputRoute::Mono(c) => format!("In {}", c + 1),
            InputRoute::Stereo(c) => format!("In {}+{}", c + 1, c + 2),
        };
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt(("input", t.id))
                .width(52.0)
                .selected_text(label(rec.input))
                .show_ui(ui, |ui| {
                    if self.input_channels == 0 {
                        ui.weak("No input device");
                    }
                    for c in 0..self.input_channels as u16 {
                        ui.selectable_value(
                            &mut rec.input,
                            InputRoute::Mono(c),
                            label(InputRoute::Mono(c)),
                        );
                    }
                    for c in (0..self.input_channels.saturating_sub(1) as u16).step_by(2) {
                        let r = InputRoute::Stereo(c);
                        ui.selectable_value(&mut rec.input, r, label(r));
                    }
                });
            let mon = match rec.monitor {
                MonitorMode::Off => "Mon off",
                MonitorMode::Auto => "Mon auto",
                MonitorMode::On => "Mon on",
            };
            if ui
                .small_button(mon)
                .on_hover_text("Input monitoring: off / auto (while armed) / on")
                .clicked()
            {
                rec.monitor = match rec.monitor {
                    MonitorMode::Off => MonitorMode::Auto,
                    MonitorMode::Auto => MonitorMode::On,
                    MonitorMode::On => MonitorMode::Off,
                };
            }
        });
        if rec != t.record {
            actions.push(UiAction::Edit {
                edit: Edit::SetRecord {
                    id: t.id,
                    record: rec,
                },
                merge: false,
            });
        }
    }

    fn output_combo(&self, ui: &mut Ui, project: &Project, t: &Track, actions: &mut Vec<UiAction>) {
        let name_of = |o: OutputRoute| match o {
            OutputRoute::Master => "Master".to_owned(),
            OutputRoute::Bus(b) => project.track(b).map_or("?".to_owned(), |t| t.name.clone()),
        };
        let mut out = t.output;
        egui::ComboBox::from_id_salt(("output", t.id))
            .width(STRIP_WIDTH - 8.0)
            .truncate()
            .selected_text(name_of(out))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut out, OutputRoute::Master, name_of(OutputRoute::Master));
                for b in project.valid_bus_targets(t.id) {
                    ui.selectable_value(
                        &mut out,
                        OutputRoute::Bus(b),
                        name_of(OutputRoute::Bus(b)),
                    );
                }
            });
        if out != t.output {
            actions.push(UiAction::Edit {
                edit: Edit::SetOutput {
                    id: t.id,
                    output: out,
                },
                merge: false,
            });
        }
    }

    fn sends(
        &self,
        ui: &mut Ui,
        project: &Project,
        t: &Track,
        edited: &mut ChannelStrip,
        changed: &mut bool,
        merge: &mut bool,
    ) {
        let mut remove = None;
        for (i, s) in edited.sends.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                let name = project.track(s.target).map_or("?", |t| t.name.as_str());
                ui.add(egui::Label::new(egui::RichText::new(name).small()).truncate());
                if ui.small_button("×").on_hover_text("Remove send").clicked() {
                    remove = Some(i);
                }
            });
            ui.horizontal(|ui| {
                let r = ui.add(
                    egui::DragValue::new(&mut s.level_db)
                        .range(-60.0..=6.0)
                        .speed(0.2)
                        .suffix(" dB"),
                );
                if r.changed() {
                    *changed = true;
                    *merge = r.dragged() && !r.drag_started();
                }
                if ui
                    .selectable_label(s.pre_fader, "pre")
                    .on_hover_text("Pre-fader send")
                    .clicked()
                {
                    s.pre_fader = !s.pre_fader;
                    *changed = true;
                }
            });
        }
        if let Some(i) = remove {
            edited.sends.remove(i);
            *changed = true;
        }
        let targets: Vec<TrackId> = project
            .valid_bus_targets(t.id)
            .into_iter()
            .filter(|b| !edited.sends.iter().any(|s| s.target == *b))
            .collect();
        if !targets.is_empty() {
            ui.menu_button("+ Send", |ui| {
                for b in targets {
                    let name = project.track(b).map_or("?", |t| t.name.as_str());
                    if ui.button(name).clicked() {
                        edited.sends.push(SendRoute {
                            target: b,
                            ..SendRoute::default()
                        });
                        *changed = true;
                        ui.close();
                    }
                }
            });
        }
    }
}

/// Heights shared by all strips in one frame.
#[derive(Debug, Clone, Copy)]
struct Sizes {
    routing: f32,
    fader: f32,
}

/// Rows of routing controls `t` shows: output, input (audio tracks), two per send and
/// "+ Send" while a bus is left to send to.
fn routing_rows(project: &Project, t: &Track) -> f32 {
    let input = usize::from(t.kind == TrackKind::Audio);
    let free = project
        .valid_bus_targets(t.id)
        .into_iter()
        .any(|b| !t.strip.sends.iter().any(|s| s.target == b));
    (1 + input + 2 * t.strip.sends.len() + usize::from(free)) as f32
}

/// Draws a stereo meter; returns `true` when the clip indicator was clicked.
fn meter(ui: &mut Ui, m: &MeterState, height: f32) -> bool {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(16.0, height), Sense::click());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, crate::look::shades(ui.visuals()).sunken);
    let y = |db: f32| {
        let t = (db - FADER_MIN_DB) / (FADER_MAX_DB - FADER_MIN_DB);
        rect.bottom() - t.clamp(0.0, 1.0) * (rect.height() - 6.0)
    };
    for ch in 0..2 {
        let x0 = rect.left() + 1.0 + ch as f32 * 7.5;
        let col = Rect::from_x_y_ranges(x0..=x0 + 6.5, y(m.rms_db[ch])..=rect.bottom());
        let color = if m.rms_db[ch] > -6.0 {
            Color32::from_rgb(230, 200, 60)
        } else {
            Color32::from_rgb(70, 200, 110)
        };
        painter.rect_filled(col, 0.0, color);
        let py = y(m.peak_db[ch]);
        painter.hline(x0..=x0 + 6.5, py, Stroke::new(1.5, Color32::WHITE));
    }
    // 0 dB mark and clip LED.
    painter.hline(
        rect.x_range(),
        y(0.0),
        Stroke::new(1.0, Color32::from_gray(120)),
    );
    let led = Rect::from_min_max(rect.min, Pos2::new(rect.right(), rect.top() + 5.0));
    painter.rect_filled(
        led,
        0.0,
        if m.clipped {
            Color32::RED
        } else {
            Color32::from_gray(50)
        },
    );
    let clicked = resp.clicked();
    resp.on_hover_text("Peak/RMS level. Red top = clipped (click to reset)");
    clicked
}

fn pan_text(pan: f32) -> String {
    let p = (pan * 100.0).round() as i32;
    match p {
        0 => "C".into(),
        p if p < 0 => format!("L{}", -p),
        p => format!("R{p}"),
    }
}
