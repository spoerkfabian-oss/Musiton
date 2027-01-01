//! Device panel: the selected track's MIDI effects, instrument (type, presets, samples,
//! knobs) and effect rack (add, remove, reorder, bypass, drag to another track, EQ display).

use std::collections::{HashMap, HashSet};

use egui::{Color32, Pos2, Sense, Stroke, Ui};
use musiton_core::ids::{AssetId, DeviceId, TrackId};
use musiton_core::parallel;
use musiton_core::params::{ParamInfo, ParamKind};
use musiton_project::{
    AutoMode, DeviceKind, DeviceSlot, Edit, MidiMap, ParamTarget, PathRef, Project, Track,
    TrackKind,
};

use crate::analyzer_view::{AnalyzerFrame, AnalyzerState};
use crate::device_picture::{Extras, PicSize};
use crate::UiAction;

/// Something the panel remembers for each device.
type PerDevice<T> = HashMap<DeviceId, T>;

/// Lowest pad key in drum mode (C2).
pub const FIRST_PAD: u8 = 36;
/// Number of drum pads shown.
pub const PADS: u8 = 16;

/// A quick-setting button: (label, tooltip, parameter values it sets).
pub type QuickSetting = (&'static str, &'static str, &'static [(u64, f32)]);

/// A device type the panel can offer.
#[derive(Debug, Clone)]
pub struct DeviceType {
    /// Stable id.
    pub type_id: &'static str,
    /// Display name.
    pub name: &'static str,
    /// Parameters.
    pub params: &'static [ParamInfo],
    /// Plays samples (shows the sample section).
    pub uses_samples: bool,
    /// It has a sound of its own while no sample is loaded.
    pub own_sound: bool,
    /// Offered in the instrument menu (false: outside the song's genre environment).
    pub listed: bool,
    /// Plays an SFZ file (shows the instrument file instead of the sample section).
    pub sfz: bool,
    /// Presets: (name, values) — factory presets first, then the user's.
    pub presets: Vec<(String, Vec<(u64, f32)>)>,
    /// Quick settings: buttons that set these parameters and keep all others.
    pub quick: &'static [QuickSetting],
    /// Id of the "drum mode" parameter, if any.
    pub drum_param: Option<u64>,
    /// Id of the "root key" parameter, if any.
    pub root_param: Option<u64>,
    /// Id of the sidechain on/off switch (effects with a sidechain input). The panel
    /// shows a source-track choice instead of the switch.
    pub sidechain_param: Option<u64>,
    /// Pads of a pad instrument (drum rack): the panel shows a pad grid and only the
    /// selected pad's knobs.
    pub pads: Option<crate::drum_rack::PadLayout>,
    /// Parameters per layer of an A/B instrument (morph synth): the panel shows one
    /// layer's knobs at a time.
    pub layers: Option<u64>,
}

/// Drag payload: an effect (or MIDI effect) being dragged to another track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FxDrag {
    /// Track it comes from.
    pub track: TrackId,
    /// The effect.
    pub device: DeviceId,
    /// It is a MIDI effect (only instrument tracks take it).
    pub midi: bool,
}

/// Drag payload: a track's modulator being dragged onto a knob.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModDrag {
    /// The track.
    pub track: TrackId,
    /// Index into its modulators.
    pub index: usize,
}

/// What an EQ displays: its response curve and the current spectrum (dB at `freqs`).
#[derive(Debug, Clone, Default)]
pub struct EqView {
    /// Frequencies (Hz, log-spaced).
    pub freqs: Vec<f32>,
    /// Response in dB.
    pub curve: Vec<f32>,
    /// Spectrum in dB.
    pub spectrum: Vec<f32>,
}

/// An effect-chain preset offered in the "+ Add effect" menu.
#[derive(Debug, Clone)]
pub struct ChainChoice {
    /// Display name.
    pub name: String,
    /// What it does.
    pub about: String,
    /// Its effects in order: (effect type id, parameter values).
    pub devices: Vec<(&'static str, Vec<(u64, f32)>)>,
}

/// Inputs for [`DevicePanel::ui`].
pub struct PanelInput<'a> {
    /// Changes when another song is opened (device ids start again in every song).
    pub song: u64,
    /// Changes with every undo and redo.
    pub history_moves: u64,
    /// The selected track.
    pub track: Option<TrackId>,
    /// Instrument types.
    pub instruments: &'a [DeviceType],
    /// Effect types.
    pub effects: &'a [DeviceType],
    /// MIDI effect types.
    pub midi_effects: &'a [DeviceType],
    /// Effect-chain presets that fit the song's genre.
    pub chains: &'a [ChainChoice],
    /// Names of audio files.
    pub asset_name: &'a dyn Fn(AssetId) -> String,
    /// EQ displays per device.
    pub eq_views: &'a HashMap<DeviceId, EqView>,
    /// Live output spectrum per effect (dB at 200 log-spaced frequencies, 20 Hz … 20 kHz).
    pub spectra: &'a HashMap<DeviceId, Vec<f32>>,
    /// What each analyzer effect displays.
    pub analyzers: &'a HashMap<DeviceId, AnalyzerFrame>,
    /// Song position in ticks while playing (knobs then show automated values).
    pub playhead: Option<f64>,
    /// Installed plugins that can be added.
    pub plugins: &'a [PluginChoice],
    /// What to show for a plugin device (`None` while it is not loaded).
    pub plugin_view: &'a dyn Fn(DeviceId) -> Option<PluginView>,
}

/// An installed plugin offered in the instrument and effect menus.
#[derive(Debug, Clone)]
pub struct PluginChoice {
    /// Display name ("Surge XT (CLAP)").
    pub label: String,
    /// Maker (menus group by it).
    pub vendor: String,
    /// The device to create.
    pub kind: DeviceKind,
    /// Whether it is an instrument.
    pub instrument: bool,
    /// Presets it can start with: (name, what it is).
    pub presets: Vec<(&'static str, &'static str)>,
}

/// The state of a loaded plugin device, for its panel.
#[derive(Debug, Clone, Default)]
pub struct PluginView {
    /// Its parameters: (id, name, value 0..1, value as text).
    pub params: Vec<(u32, String, f64, String)>,
    /// Why it could not be loaded.
    pub error: Option<String>,
    /// Whether it has its own editor window.
    pub has_editor: bool,
}

/// A device slot for plugin `choice` with id `id`.
fn plugin_slot(id: DeviceId, choice: &PluginChoice) -> DeviceSlot {
    DeviceSlot::new(id, choice.kind.clone())
}

/// Generic controls of a plugin device: an editor button and a slider per parameter.
fn plugin_body(ui: &mut Ui, d: &DeviceSlot, input: &PanelInput, actions: &mut Vec<UiAction>) {
    let Some(view) = (input.plugin_view)(d.id) else {
        ui.weak("Loading…");
        return;
    };
    let DeviceKind::Plugin { sandbox, .. } = &d.kind else {
        return;
    };
    if let Some(e) = &view.error {
        ui.colored_label(ui.visuals().warn_fg_color, format!("Not working: {e}"));
        if ui.button("Restart plugin").clicked() {
            actions.push(UiAction::RestartPlugin(d.id));
        }
        return;
    }
    ui.horizontal(|ui| {
        if view.has_editor && ui.button("Open editor").clicked() {
            actions.push(UiAction::OpenPluginEditor(d.id));
        }
        let mut on = *sandbox;
        if ui
            .checkbox(&mut on, "Run in sandbox")
            .on_hover_text(
                "Runs the plugin in its own process: if it crashes, Musiton keeps running. \
                 Costs a little CPU and one block of latency (compensated).",
            )
            .changed()
        {
            actions.push(UiAction::SetPluginSandbox { device: d.id, on });
        }
    });
    egui::CollapsingHeader::new(format!("Parameters ({})", view.params.len()))
        .id_salt(("plugin-params", d.id))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .max_height(220.0)
                .id_salt(("plugin-params-scroll", d.id))
                .show(ui, |ui| {
                    for (id, name, value, text) in &view.params {
                        ui.horizontal(|ui| {
                            let mut v = *value;
                            let r = ui.add(
                                egui::Slider::new(&mut v, 0.0..=1.0)
                                    .show_value(false)
                                    .text(name),
                            );
                            ui.weak(text);
                            if r.changed() {
                                actions.push(UiAction::PluginParam {
                                    device: d.id,
                                    param: *id,
                                    value: v,
                                });
                            }
                        });
                    }
                });
        });
}

/// Choice of instrument: built-in types, then instrument plugins. Returns the new slot.
fn instrument_menu(
    ui: &mut Ui,
    selected: &str,
    types: &[DeviceType],
    plugins: &[PluginChoice],
    slot_id: DeviceId,
) -> Option<DeviceSlot> {
    let mut out = None;
    egui::ComboBox::from_id_salt("instrument_type")
        .selected_text(selected)
        .show_ui(ui, |ui| {
            for d in types.iter().filter(|d| d.listed || d.name == selected) {
                if ui.selectable_label(d.name == selected, d.name).clicked() {
                    out = Some(DeviceSlot::builtin(slot_id, d.type_id));
                }
            }
            let instruments: Vec<&PluginChoice> = plugins.iter().filter(|p| p.instrument).collect();
            if !instruments.is_empty() {
                ui.separator();
                for p in instruments {
                    if ui.selectable_label(p.label == selected, &p.label).clicked() {
                        out = Some(plugin_slot(slot_id, p));
                    }
                }
            }
        });
    out
}

/// Panel state.
#[derive(Debug, Default)]
pub struct DevicePanel {
    /// The song everything below belongs to.
    song: u64,
    preset_name: String,
    /// Picture size per device.
    sizes: HashMap<DeviceId, PicSize>,
    /// Averages and held peaks per analyzer effect.
    analyzers: HashMap<DeviceId, AnalyzerState>,
    /// The preset last chosen per instrument (for ‹ › stepping).
    preset_at: HashMap<DeviceId, usize>,
    /// The preset last chosen per effect (for ‹ › stepping).
    fx_preset_at: HashMap<DeviceId, usize>,
    /// The A/B settings per effect.
    compare: HashMap<DeviceId, crate::compare::Compare>,
    /// The selected pad per pad instrument (0-based).
    selected_pad: HashMap<DeviceId, u8>,
    /// The layer shown per A/B instrument (0 = A).
    selected_layer: HashMap<DeviceId, u8>,
    /// Devices folded to their title.
    folded: HashSet<DeviceId>,
    /// The path shown per parallel device.
    selected_path: HashMap<DeviceId, u8>,
}

/// The arrow that folds device `id` to its title or opens it again; whether it is folded.
fn fold_button(ui: &mut Ui, folded: &mut HashSet<DeviceId>, id: DeviceId) -> bool {
    let is = folded.contains(&id);
    let tip = if is {
        "Show its controls"
    } else {
        "Fold it to its title"
    };
    let clicked = crate::arrange::folder_toggle(ui, !is)
        .on_hover_text(tip)
        .clicked();
    if clicked && !folded.remove(&id) {
        folded.insert(id);
    }
    is != clicked
}

impl DevicePanel {
    fn memory(&mut self) -> RackMemory<'_> {
        RackMemory {
            sizes: &mut self.sizes,
            preset_at: &mut self.fx_preset_at,
            analyzers: &mut self.analyzers,
            compare: &mut self.compare,
            folds: &mut self.folded,
            paths: &mut self.selected_path,
        }
    }

    /// The pad selected in pad instrument `device` (0-based), if one was clicked.
    pub fn selected_pad(&self, device: DeviceId) -> Option<u8> {
        self.selected_pad.get(&device).copied()
    }
}

/// "S / L / XL" buttons for the picture size of device `id`.
fn size_picker(ui: &mut Ui, sizes: &mut HashMap<DeviceId, PicSize>, id: DeviceId) {
    let current = sizes.get(&id).copied().unwrap_or_default();
    for (s, label) in [(PicSize::S, "S"), (PicSize::L, "L"), (PicSize::XL, "XL")] {
        if ui
            .selectable_label(current == s, label)
            .on_hover_text("Size of the device's picture")
            .clicked()
        {
            sizes.insert(id, s);
        }
    }
}

/// Room a knob takes.
const KNOB_SIZE: egui::Vec2 = egui::vec2(64.0, 70.0);

/// Draws a knob for `info`; returns the response and whether the value changed.
/// An `automated` knob is drawn green and shows the value automation sets. In a wrapping
/// row it moves to the next line when it does not fit.
pub fn knob(
    ui: &mut Ui,
    id: egui::Id,
    info: &ParamInfo,
    value: &mut f32,
    automated: bool,
) -> (egui::Response, bool) {
    knob_with_text(ui, id, info, value, automated, &|v| info.format(v))
}

/// [`knob`] that shows its value as `text` makes it (e.g. "L20 / C / R20" for pan).
pub fn knob_with_text(
    ui: &mut Ui,
    id: egui::Id,
    info: &ParamInfo,
    value: &mut f32,
    automated: bool,
    text: &dyn Fn(f32) -> String,
) -> (egui::Response, bool) {
    let (_, rect) = ui.allocate_space(KNOB_SIZE);
    let resp = ui.interact(rect, id, Sense::click_and_drag());
    let mut changed = false;
    if resp.dragged() {
        let fine = ui.input(|i| i.modifiers.shift);
        let dy = resp.drag_delta().y;
        let step = -dy * if fine { 0.001 } else { 0.005 };
        let step = step * crate::prefs::get(ui.ctx()).knob_speed;
        let now = info.to_normalized(*value);
        let x = crate::look::drag_to(ui, &resp, now, step, 0.0..=1.0);
        let v = info.from_normalized(x);
        changed = v != *value;
        *value = v;
    }
    if resp.double_clicked() && *value != info.default {
        *value = info.default;
        changed = true;
    }
    let painter = ui.painter_at(rect);
    let visuals = ui.visuals();
    let center = Pos2::new(rect.center().x, rect.top() + 31.0);
    let color = if resp.hovered() || resp.dragged() {
        crate::look::BRIGHT
    } else if automated {
        crate::look::AUTOMATED
    } else {
        crate::look::accent(ui.ctx())
    };
    crate::look::paint_knob(ui, center, 16.0, info.to_normalized(*value), color);
    let font = egui::FontId::proportional(9.5);
    let mut name =
        egui::text::LayoutJob::simple_singleline(info.name.to_owned(), font, visuals.text_color());
    name.wrap = egui::text::TextWrapping::truncate_at_width(rect.width());
    let name = ui.fonts_mut(|f| f.layout_job(name));
    let name_cut = name.elided;
    let left = rect.center().x - name.size().x / 2.0;
    painter.galley(Pos2::new(left, rect.top()), name, visuals.text_color());
    painter.text(
        Pos2::new(rect.center().x, rect.bottom()),
        egui::Align2::CENTER_BOTTOM,
        text(*value),
        egui::FontId::monospace(10.0),
        visuals.weak_text_color(),
    );
    let tip = if automated {
        "Automated – the value follows the automation lane"
    } else {
        "Drag up/down (Shift = fine), double-click = default"
    };
    let resp = if name_cut {
        resp.on_hover_text(format!("{}\n{tip}", info.name))
    } else {
        resp.on_hover_text(tip)
    };
    (resp, changed)
}

impl DevicePanel {
    /// Draws the device chain of the selected track.
    pub fn ui(&mut self, ui: &mut Ui, project: &Project, input: &PanelInput) -> Vec<UiAction> {
        if self.song != input.song {
            // Another song reuses the device ids for other devices.
            *self = Self {
                song: input.song,
                ..Self::default()
            };
        }
        let mut actions = Vec::new();
        let Some(t) = input
            .track
            .and_then(|id| project.track(id))
            .filter(|t| t.kind != TrackKind::Folder)
        else {
            ui.weak("Select a track to see its instrument and effects.");
            return actions;
        };
        if t.kind == TrackKind::Instrument {
            // In signal order: the MIDI effects change the notes the instrument plays.
            rack(
                ui,
                project,
                t,
                input,
                Rack::Midi,
                self.memory(),
                &mut actions,
            );
            ui.separator();
            self.instrument(ui, project, t, input, &mut actions);
            ui.separator();
        } else {
            ui.label(crate::look::title(&t.name));
        }
        rack(
            ui,
            project,
            t,
            input,
            Rack::Audio,
            self.memory(),
            &mut actions,
        );
        ui.separator();
        modulators(ui, t, input, &mut actions);
        actions
    }

    fn instrument(
        &mut self,
        ui: &mut Ui,
        project: &Project,
        t: &Track,
        input: &PanelInput,
        actions: &mut Vec<UiAction>,
    ) {
        let types = input.instruments;
        let slot = t.devices.first().cloned();
        if let Some(d) = slot.as_ref().filter(|d| d.is_plugin()) {
            let DeviceKind::Plugin { name, .. } = &d.kind else {
                return;
            };
            let mut folded = false;
            ui.horizontal(|ui| {
                folded = fold_button(ui, &mut self.folded, d.id);
                ui.label(crate::look::title(&t.name));
                ui.label("Instrument");
                if let Some(new) = instrument_menu(ui, name, types, input.plugins, d.id) {
                    let mut devices = t.devices.clone();
                    devices[0] = new;
                    actions.push(UiAction::NewDevice {
                        track: t.id,
                        devices,
                    });
                }
            });
            if !folded {
                plugin_body(ui, d, input, actions);
            }
            return;
        }
        let current = slot
            .as_ref()
            .map_or(types.first().map_or("", |d| d.type_id), |s| s.type_id());
        let Some(ty) = types
            .iter()
            .find(|d| d.type_id == current)
            .or(types.first())
        else {
            return;
        };
        let replace_instrument = |new: DeviceSlot| {
            let mut devices = t.devices.clone();
            match devices.first_mut() {
                Some(d) => *d = new,
                None => devices.push(new),
            }
            UiAction::NewDevice {
                track: t.id,
                devices,
            }
        };
        let slot_id = slot.as_ref().map_or(DeviceId(project.next_id), |s| s.id);
        let mut folded = false;
        ui.horizontal(|ui| {
            folded = fold_button(ui, &mut self.folded, slot_id);
            ui.label(crate::look::title(&t.name));
            ui.label("Instrument");
            if let Some(new) = instrument_menu(ui, ty.name, types, input.plugins, slot_id) {
                if new.type_id() != ty.type_id {
                    actions.push(replace_instrument(new));
                }
            }
            if folded {
                return;
            }
            ui.separator();
            // A new instrument slot with preset `values` (the samples stay).
            let with_preset = |values: &Vec<(u64, f32)>| {
                let mut d = DeviceSlot::builtin(slot_id, ty.type_id);
                let old = slot.as_ref().map_or(&[][..], |s| s.samples());
                if let DeviceKind::Builtin {
                    params, samples, ..
                } = &mut d.kind
                {
                    *params = values.clone();
                    *samples = old.to_vec();
                }
                // The root key belongs to the sample, not to the preset.
                if let Some(root) = ty.root_param.filter(|_| !old.is_empty()) {
                    d.set_param(root, slot.as_ref().and_then(|s| s.param(root)));
                }
                // Pads with a sample keep playing it under a new kit.
                if let Some(layout) = ty.pads {
                    layout.keep_sample_pads(&mut d, old);
                }
                d
            };
            let count = ty.presets.len();
            let at = self.preset_at.get(&slot_id).copied();
            let mut pick = None;
            if ui
                .add_enabled(count > 0, egui::Button::new("‹").small())
                .on_hover_text("Previous preset")
                .clicked()
            {
                pick = Some(at.map_or(count - 1, |i| (i + count - 1) % count));
            }
            let label = at
                .and_then(|i| ty.presets.get(i))
                .map_or("Presets", |(n, _)| n.as_str());
            ui.menu_button(label, |ui| {
                for (i, (name, _)) in ty.presets.iter().enumerate() {
                    if ui.selectable_label(at == Some(i), name).clicked() {
                        pick = Some(i);
                        ui.close();
                    }
                }
            });
            if ui
                .add_enabled(count > 0, egui::Button::new("›").small())
                .on_hover_text("Next preset")
                .clicked()
            {
                pick = Some(at.map_or(0, |i| (i + 1) % count));
            }
            if let Some((i, (_, values))) = pick.and_then(|i| Some((i, ty.presets.get(i)?))) {
                self.preset_at.insert(slot_id, i);
                actions.push(replace_instrument(with_preset(values)));
            }
            ui.separator();
            size_picker(ui, &mut self.sizes, slot_id);
            ui.separator();
            for (name, tip, values) in ty.quick {
                if ui.button(*name).on_hover_text(*tip).clicked() {
                    let mut d = slot
                        .clone()
                        .unwrap_or_else(|| DeviceSlot::builtin(slot_id, ty.type_id));
                    for (p, v) in *values {
                        d.set_param(*p, Some(*v));
                    }
                    actions.push(replace_instrument(d));
                }
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.preset_name)
                    .hint_text("preset name")
                    .desired_width(110.0),
            );
            if ui
                .add_enabled(
                    !self.preset_name.trim().is_empty(),
                    egui::Button::new("Save preset"),
                )
                .clicked()
            {
                actions.push(UiAction::SavePreset {
                    type_id: ty.type_id.to_owned(),
                    name: self.preset_name.trim().to_owned(),
                    params: slot
                        .as_ref()
                        .map(|s| s.params().to_vec())
                        .unwrap_or_default(),
                });
                self.preset_name.clear();
            }
        });
        if folded {
            return;
        }

        let value =
            |id: u64, default: f32| slot.as_ref().and_then(|s| s.param(id)).unwrap_or(default);
        if ty.sfz {
            let file = slot.as_ref().and_then(|s| s.sfz()).map_or_else(
                || "No instrument loaded".to_owned(),
                |p| {
                    crate::gm::preset_name(p).unwrap_or_else(|| {
                        std::path::Path::new(p)
                            .file_stem()
                            .map_or_else(|| p.to_owned(), |n| n.to_string_lossy().into_owned())
                    })
                },
            );
            ui.horizontal(|ui| {
                ui.label(format!("Instrument: {file}"));
                if ui
                    .button("Load SFZ…")
                    .on_hover_text(
                        "A multi-sampled instrument (.sfz), e.g. from Options → Sound library",
                    )
                    .clicked()
                {
                    actions.push(UiAction::LoadSfz { track: t.id });
                }
                let gm = |bank: u16, program: u16| UiAction::LoadGm {
                    track: t.id,
                    bank,
                    program,
                };
                ui.menu_button("GM sound", |ui| {
                    for (f, family) in crate::gm::FAMILIES.iter().enumerate() {
                        ui.menu_button(*family, |ui| {
                            for p in f * 8..f * 8 + 8 {
                                let name = crate::gm::PROGRAMS.get(p).copied().unwrap_or("?");
                                if ui.button(name).clicked() {
                                    actions.push(gm(0, p as u16));
                                    ui.close();
                                }
                            }
                        });
                    }
                    ui.menu_button("Drum kits", |ui| {
                        for (program, name) in crate::gm::DRUM_KITS {
                            if ui.button(name).clicked() {
                                actions.push(gm(crate::gm::DRUM_BANK, program));
                                ui.close();
                            }
                        }
                    });
                })
                .response
                .on_hover_text(
                    "A General MIDI instrument from the GM sound set (Options → Sound library), \
                     or from the SoundFont this instrument plays",
                );
            });
        } else if ty.uses_samples {
            let drum = ty.drum_param.is_some_and(|p| value(p, 0.0) > 0.5);
            let samples = slot
                .as_ref()
                .map(|s| s.samples().to_vec())
                .unwrap_or_default();
            ui.horizontal_wrapped(|ui| {
                if drum {
                    for key in FIRST_PAD..FIRST_PAD + PADS {
                        let name = samples
                            .iter()
                            .find(|z| z.key == key)
                            .map_or("—".to_owned(), |z| (input.asset_name)(z.asset));
                        ui.group(|ui| {
                            ui.set_width(110.0);
                            ui.vertical(|ui| {
                                ui.small(key_name(key));
                                ui.add(egui::Label::new(name).truncate());
                                if ui.small_button("Load…").clicked() {
                                    actions.push(UiAction::LoadSample {
                                        track: t.id,
                                        key: Some(key),
                                    });
                                }
                            });
                        });
                    }
                } else {
                    let name = samples.first().map_or_else(
                        || {
                            let none = if ty.own_sound {
                                "none, it plays the sound chosen below"
                            } else {
                                "none loaded"
                            };
                            none.to_owned()
                        },
                        |z| (input.asset_name)(z.asset),
                    );
                    ui.label(format!("Sample: {name}"));
                    if ui.button("Load sample…").clicked() {
                        actions.push(UiAction::LoadSample {
                            track: t.id,
                            key: None,
                        });
                    }
                    if ty.own_sound
                        && !samples.is_empty()
                        && ui
                            .button("Remove sample")
                            .on_hover_text("Play the instrument's own sound again")
                            .clicked()
                    {
                        if let Some(mut d) = slot.clone() {
                            if let DeviceKind::Builtin { samples, .. } = &mut d.kind {
                                samples.clear();
                            }
                            actions.push(replace_instrument(d));
                        }
                    }
                }
            });
        }
        let mut selected = self.selected_pad.get(&slot_id).copied().unwrap_or(0);
        if let Some(layout) = ty.pads {
            let samples = slot
                .as_ref()
                .map(|s| s.samples().to_vec())
                .unwrap_or_default();
            let default = |id: u64| {
                ty.params
                    .iter()
                    .find(|p| p.id.0 == id)
                    .map_or(0.0, |p| p.default)
            };
            let click = crate::drum_rack::grid(
                ui,
                layout,
                ty.params,
                &|id| value(id, default(id)),
                &samples,
                input.asset_name,
                selected,
            );
            let key_of = |pad: u8| layout.first_key.saturating_add(pad);
            match click {
                Some(crate::drum_rack::PadClick::Select(pad)) => {
                    self.selected_pad.insert(slot_id, pad);
                    actions.push(UiAction::PreviewNote {
                        on: true,
                        key: key_of(pad),
                    });
                    actions.push(UiAction::PreviewNote {
                        on: false,
                        key: key_of(pad),
                    });
                }
                Some(crate::drum_rack::PadClick::LoadSample(pad)) => {
                    self.selected_pad.insert(slot_id, pad);
                    actions.push(UiAction::LoadSample {
                        track: t.id,
                        key: Some(key_of(pad)),
                    });
                }
                None => {}
            }
            selected = self.selected_pad.get(&slot_id).copied().unwrap_or(0);
            ui.horizontal(|ui| {
                ui.label(format!("Pad {}", selected + 1));
                if ui
                    .button("Load sample…")
                    .on_hover_text("Play a sample file on this pad (its Sound becomes \"Sample\")")
                    .clicked()
                {
                    actions.push(UiAction::LoadSample {
                        track: t.id,
                        key: Some(key_of(selected)),
                    });
                }
                ui.weak("Click a pad to hear and edit it; right-click to load a sample.");
            });
        }
        let layer = self.selected_layer.get(&slot_id).copied().unwrap_or(0);
        if let Some(per_layer) = ty.layers {
            let mut layer = layer;
            ui.horizontal(|ui| {
                ui.label("Layer");
                for (l, name) in [(0, "A"), (1, "B")] {
                    if ui
                        .selectable_label(layer == l, name)
                        .on_hover_text("Show this sound's knobs (Morph blends A into B)")
                        .clicked()
                    {
                        layer = l;
                    }
                }
                ui.separator();
                let defaults = |id: u64| {
                    ty.params
                        .iter()
                        .find(|p| p.id.0 == id)
                        .map_or(0.0, |p| p.default)
                };
                let current = slot
                    .clone()
                    .unwrap_or_else(|| DeviceSlot::builtin(slot_id, ty.type_id));
                if ui
                    .button("Copy A to B")
                    .on_hover_text("B becomes the same sound as A")
                    .clicked()
                {
                    let d = crate::layers::copy_layer(&current, per_layer, false, &defaults);
                    actions.push(replace_instrument(d));
                }
                if ui.button("Swap A and B").clicked() {
                    let d = crate::layers::copy_layer(&current, per_layer, true, &defaults);
                    actions.push(replace_instrument(d));
                }
            });
            self.selected_layer.insert(slot_id, layer);
        }
        let layer = self.selected_layer.get(&slot_id).copied().unwrap_or(0);
        // A pad instrument shows the selected pad's knobs and its own (volume); an A/B
        // instrument the shown layer's knobs and its own (morph, volume).
        let show = |id: u64| {
            ty.pads
                .is_none_or(|l| l.pad_of_param(id).is_none_or(|p| p == selected))
                && ty
                    .layers
                    .is_none_or(|n| crate::layers::layer_of_param(id, n).is_none_or(|l| l == layer))
        };
        match &slot {
            Some(d) => param_knobs(
                ui,
                (project, input.playhead),
                t,
                d,
                (ty, &show),
                (self.sizes.get(&d.id).copied().unwrap_or_default(), None),
                actions,
            ),
            None => {
                // No device yet: the first change creates it.
                let d = DeviceSlot::builtin(slot_id, ty.type_id);
                let mut pending = Vec::new();
                param_knobs(
                    ui,
                    (project, input.playhead),
                    t,
                    &d,
                    (ty, &show),
                    (PicSize::default(), None),
                    &mut pending,
                );
                for a in pending {
                    if let UiAction::Edit {
                        edit: Edit::SetDeviceParam { param, value, .. },
                        ..
                    } = a
                    {
                        let mut d = d.clone();
                        d.set_param(param, value);
                        actions.push(replace_instrument(d));
                    }
                }
            }
        }
        let loaded = slot.as_ref().is_some_and(|s| !s.samples().is_empty());
        if let Some(root) = ty.root_param.filter(|_| loaded || !ty.own_sound) {
            let key = value(root, 60.0).round() as u8;
            ui.weak(format!(
                "Root key: {} — the sample plays at its original pitch on this key.",
                key_name(key)
            ));
        }
    }
}

/// Which rack of a track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rack {
    /// The MIDI effects in front of the instrument (no plugins, chains, sidechain or EQ).
    Midi,
    /// The audio effects after the instrument.
    Audio,
}

/// What the panel remembers for the devices of a rack.
struct RackMemory<'a> {
    /// Picture sizes.
    sizes: &'a mut PerDevice<PicSize>,
    /// Chosen presets.
    preset_at: &'a mut PerDevice<usize>,
    analyzers: &'a mut PerDevice<AnalyzerState>,
    /// A/B comparisons.
    compare: &'a mut PerDevice<crate::compare::Compare>,
    /// Devices folded to their title.
    folds: &'a mut HashSet<DeviceId>,
    /// The path shown per parallel device.
    paths: &'a mut PerDevice<u8>,
}

/// What a rack is drawn from.
struct RackView<'a> {
    project: &'a Project,
    t: &'a Track,
    input: &'a PanelInput<'a>,
    midi: bool,
    /// All its devices, also those in parallel paths.
    chain: Vec<DeviceSlot>,
    types: &'a [DeviceType],
    parallel: DeviceType,
}

/// The parallel device as a device type: its knobs, without presets.
fn parallel_type() -> DeviceType {
    DeviceType {
        type_id: parallel::TYPE_ID,
        name: parallel::NAME,
        params: &crate::parallel_view::KNOBS,
        uses_samples: false,
        own_sound: false,
        listed: false,
        sfz: false,
        presets: Vec::new(),
        quick: &[],
        drum_param: None,
        root_param: None,
        sidechain_param: None,
        pads: None,
        layers: None,
    }
}

/// A rack of track `t`: its MIDI effects or its audio effects.
fn rack(
    ui: &mut Ui,
    project: &Project,
    t: &Track,
    input: &PanelInput,
    which: Rack,
    mut memory: RackMemory,
    actions: &mut Vec<UiAction>,
) {
    let midi = which == Rack::Midi;
    let (chain, types): (Vec<DeviceSlot>, &[DeviceType]) = if midi {
        (t.midi_effects.clone(), input.midi_effects)
    } else {
        let first = usize::from(t.kind == TrackKind::Instrument && !t.devices.is_empty());
        (
            t.devices.get(first..).unwrap_or(&[]).to_vec(),
            input.effects,
        )
    };
    let view = RackView {
        project,
        t,
        input,
        midi,
        chain,
        types,
        parallel: parallel_type(),
    };
    ui.horizontal(|ui| {
        ui.label(crate::look::title(if midi {
            "MIDI effects"
        } else {
            "Effects"
        }));
        view.add_menu(ui, None, actions);
        match (view.chain.is_empty(), midi) {
            (true, true) => {
                ui.weak("None yet. They change the notes before the instrument plays them.");
            }
            (true, false) => {
                ui.weak("No effects yet.");
            }
            (false, _) => {
                ui.weak("Drag an effect's name onto another track's header to move it there.");
            }
        }
    });
    view.devices(ui, None, &mut memory, actions);
}

impl RackView<'_> {
    /// The action that makes `chain` the rack's devices.
    fn set_chain(&self, chain: Vec<DeviceSlot>) -> UiAction {
        let t = self.t;
        if self.midi {
            return UiAction::NewMidiEffects {
                track: t.id,
                devices: chain,
            };
        }
        let instrument = t.kind == TrackKind::Instrument;
        let mut devices: Vec<DeviceSlot> = Vec::new();
        if instrument {
            devices.extend(t.devices.first().cloned());
        }
        // An instrument track's first device is its instrument: create the default one.
        if instrument && devices.is_empty() {
            if let Some(ty) = self.input.instruments.first() {
                let id = DeviceId(self.project.next_id);
                devices.push(DeviceSlot::builtin(id, ty.type_id));
            }
        }
        devices.extend(chain);
        UiAction::NewDevice {
            track: t.id,
            devices,
        }
    }

    /// The menu that adds effects at the end of `place` (`None` = the main chain).
    fn add_menu(&self, ui: &mut Ui, place: Option<PathRef>, actions: &mut Vec<UiAction>) {
        let (project, input, midi) = (self.project, self.input, self.midi);
        let (chain, types) = (&self.chain, self.types);
        let set_chain = |mut chain: Vec<DeviceSlot>| {
            for d in chain.iter_mut().skip(self.chain.len()) {
                d.path = place;
            }
            self.set_chain(chain)
        };
        let add = if midi {
            "+ Add MIDI effect"
        } else {
            "+ Add effect"
        };
        ui.menu_button(add, |ui| {
            if !midi && place.is_none() {
                let id = DeviceId(project.next_id);
                for (name, hint, device) in [
                    (
                        "Parallel paths",
                        "Send the sound through several effect chains at once",
                        DeviceSlot::parallel as fn(DeviceId) -> DeviceSlot,
                    ),
                    (
                        "Parallel: lows, mids, highs",
                        "Three paths, each with its own part of the sound",
                        DeviceSlot::parallel_bands,
                    ),
                ] {
                    if ui.button(name).on_hover_text(hint).clicked() {
                        let mut c = chain.clone();
                        c.push(device(id));
                        actions.push(set_chain(c));
                        ui.close();
                    }
                }
                ui.separator();
            }
            for ty in types {
                if ui.button(ty.name).clicked() {
                    let mut c = chain.clone();
                    c.push(DeviceSlot::builtin(DeviceId(project.next_id), ty.type_id));
                    actions.push(set_chain(c));
                    ui.close();
                }
            }
            if midi {
                return;
            }
            if !input.chains.is_empty() {
                ui.separator();
                ui.menu_button("Effect chains", |ui| {
                    for preset in input.chains {
                        if ui
                            .button(&preset.name)
                            .on_hover_text(&preset.about)
                            .clicked()
                        {
                            let mut c = chain.clone();
                            c.extend(preset.devices.iter().map(|(type_id, values)| {
                                let mut d = DeviceSlot::builtin(DeviceId(project.next_id), type_id);
                                for &(p, v) in values {
                                    d.set_param(p, Some(v));
                                }
                                d
                            }));
                            actions.push(set_chain(c));
                            ui.close();
                        }
                    }
                });
            }
            let fx: Vec<&PluginChoice> = input.plugins.iter().filter(|p| !p.instrument).collect();
            if !fx.is_empty() {
                ui.separator();
                ui.menu_button("Plugins", |ui| {
                    let mut vendors: Vec<&str> = fx.iter().map(|p| p.vendor.as_str()).collect();
                    vendors.dedup();
                    for vendor in vendors {
                        let label = if vendor.is_empty() {
                            "(unknown maker)"
                        } else {
                            vendor
                        };
                        ui.menu_button(label, |ui| {
                            for p in fx.iter().filter(|p| p.vendor == vendor) {
                                if ui.button(&p.label).clicked() {
                                    let mut c = chain.clone();
                                    c.push(plugin_slot(DeviceId(project.next_id), p));
                                    actions.push(set_chain(c));
                                    ui.close();
                                }
                            }
                        });
                    }
                });
            }
        });
    }

    /// Draws the effects in `place` (`None` = the main chain), in order.
    fn devices(
        &self,
        ui: &mut Ui,
        place: Option<PathRef>,
        memory: &mut RackMemory,
        actions: &mut Vec<UiAction>,
    ) {
        let places = musiton_project::parallel::chain_at(&self.chain, place);
        for n in 0..places.len() {
            self.device(ui, &places, n, memory, actions);
        }
    }

    /// Draws device `n` of a chain; `places` are the places of the chain's devices in the
    /// rack.
    fn device(
        &self,
        ui: &mut Ui,
        places: &[usize],
        n: usize,
        memory: &mut RackMemory,
        actions: &mut Vec<UiAction>,
    ) {
        let (project, t, input, midi) = (self.project, self.t, self.input, self.midi);
        let chain = &self.chain;
        let Some((i, d)) = places.get(n).and_then(|&i| Some((i, chain.get(i)?))) else {
            return;
        };
        let set_chain = |chain| self.set_chain(chain);
        let ty = if d.is_parallel() {
            Some(&self.parallel)
        } else {
            self.types.iter().find(|x| x.type_id == d.type_id())
        };
        let name = match (&d.kind, ty) {
            (DeviceKind::Plugin { name, .. }, _) => name.as_str(),
            (_, Some(ty)) => ty.name,
            _ => return,
        };
        let [r, g, b] = t.color;
        crate::look::device_box(ui, Color32::from_rgb(r, g, b), |ui| {
            let mut folded = false;
            ui.horizontal(|ui| {
                folded = fold_button(ui, memory.folds, d.id);
                let id = egui::Id::unique(("fx-drag", d.id));
                ui.dnd_drag_source(
                    id,
                    FxDrag {
                        track: t.id,
                        device: d.id,
                        midi,
                    },
                    |ui| {
                        ui.label(crate::look::title(name));
                    },
                );
                let mut on = !d.bypass;
                if ui
                    .checkbox(&mut on, "On")
                    .on_hover_text("Off = bypassed")
                    .changed()
                {
                    let mut c = chain.clone();
                    if let Some(x) = c.get_mut(i) {
                        x.bypass = !on;
                    }
                    actions.push(set_chain(c));
                }
                if folded {
                    return;
                }
                if ui
                    .add_enabled(n > 0, egui::Button::new("<").small())
                    .on_hover_text("Move earlier")
                    .clicked()
                {
                    let mut c = chain.clone();
                    c.swap(i, places.get(n - 1).copied().unwrap_or(i));
                    actions.push(set_chain(c));
                }
                if ui
                    .add_enabled(n + 1 < places.len(), egui::Button::new(">").small())
                    .on_hover_text("Move later")
                    .clicked()
                {
                    let mut c = chain.clone();
                    c.swap(i, places.get(n + 1).copied().unwrap_or(i));
                    actions.push(set_chain(c));
                }
                self.move_menu(ui, i, actions);
                ui.separator();
                if let Some(ty) = ty.filter(|ty| !ty.presets.is_empty()) {
                    if let Some(mut values) = effect_preset_picker(ui, ty, d.id, memory.preset_at) {
                        keep_following(ty, d, &mut values);
                        let mut c = chain.clone();
                        if let Some(x) = c.get_mut(i) {
                            if let DeviceKind::Builtin {
                                params, samples, ..
                            } = &mut x.kind
                            {
                                // A preset with a room of its own replaces the recording.
                                let room = room_param(ty);
                                if values.iter().any(|(id, _)| Some(*id) == room) {
                                    samples.clear();
                                }
                                *params = values;
                            }
                        }
                        actions.push(set_chain(c));
                    }
                    ui.separator();
                }
                if let (DeviceKind::Builtin { params, .. }, false) = (&d.kind, d.is_parallel()) {
                    let mut preset = memory.preset_at.get(&d.id).copied();
                    let new = memory.compare.entry(d.id).or_default().ui(
                        ui,
                        params,
                        &mut preset,
                        input.history_moves,
                    );
                    match preset {
                        Some(at) => memory.preset_at.insert(d.id, at),
                        None => memory.preset_at.remove(&d.id),
                    };
                    if let Some(values) = new {
                        let mut c = chain.clone();
                        if let Some(x) = c.get_mut(i) {
                            if let DeviceKind::Builtin { params, .. } = &mut x.kind {
                                *params = values;
                            }
                        }
                        actions.push(set_chain(c));
                    }
                    ui.separator();
                }
                if !d.is_parallel() {
                    size_picker(ui, memory.sizes, d.id);
                    ui.separator();
                }
                if ui.small_button("x").on_hover_text("Remove").clicked() {
                    let mut c = chain.clone();
                    musiton_project::parallel::remove_device(&mut c, d.id);
                    actions.push(set_chain(c));
                }
                if !midi && ty.is_some_and(|ty| ty.sidechain_param.is_some()) {
                    let mut src = d.sidechain;
                    if sidechain_picker(ui, project, t, d, &mut src) {
                        let mut c = chain.clone();
                        if let Some(x) = c.get_mut(i) {
                            x.sidechain = src;
                        }
                        actions.push(set_chain(c));
                    }
                }
            });
            if folded {
                return;
            }
            if d.is_parallel() {
                self.paths(ui, d, memory, actions);
                return;
            }
            if ty.is_some_and(|ty| ty.uses_samples) {
                if let Some(own) = room_row(ui, t.id, d, input, actions) {
                    let mut c = chain.clone();
                    if let Some(x) = c.get_mut(i) {
                        *x = own;
                    }
                    actions.push(set_chain(c));
                }
            }
            if let Some(view) = input.eq_views.get(&d.id) {
                eq_display(ui, view);
            }
            let frame = input.analyzers.get(&d.id);
            if let Some(frame) = frame {
                let size = memory.sizes.get(&d.id).copied().unwrap_or_default();
                crate::analyzer_view::show(
                    ui,
                    memory.analyzers.entry(d.id).or_default(),
                    frame,
                    size,
                );
            }
            match ty {
                Some(ty) => param_knobs(
                    ui,
                    (project, input.playhead),
                    t,
                    d,
                    (ty, &|id| frame.is_none_or(|f| f.knobs.contains(&id))),
                    (
                        memory.sizes.get(&d.id).copied().unwrap_or_default(),
                        input.spectra.get(&d.id).map(Vec::as_slice),
                    ),
                    actions,
                ),
                None => plugin_body(ui, d, input, actions),
            }
        });
    }

    /// The paths of parallel device `d`, and the effects of the one shown.
    fn paths(
        &self,
        ui: &mut Ui,
        d: &DeviceSlot,
        memory: &mut RackMemory,
        actions: &mut Vec<UiAction>,
    ) {
        use crate::parallel_view::{name_field, path_list, shown_path, uses_bands, PathClick};
        let replace = |new: DeviceSlot| {
            let mut c = self.chain.clone();
            for x in c.iter_mut().filter(|x| x.id == d.id) {
                *x = new.clone();
            }
            self.set_chain(c)
        };
        let (project, t, playhead) = (self.project, self.t, self.input.playhead);
        let shown = shown_path(d, memory.paths.get(&d.id).copied());
        match path_list(ui, project, t, d, (playhead, shown), actions) {
            Some(PathClick::Select(slot)) => {
                memory.paths.insert(d.id, slot);
            }
            Some(PathClick::Change(new)) => {
                // Show the new path.
                memory.paths.remove(&d.id);
                actions.push(replace(new));
            }
            None => {}
        }
        let Some(slot) = shown else {
            return;
        };
        let bands = uses_bands(d);
        let knob = |p: u64| {
            use parallel::id;
            p == id::level(slot)
                || p == id::pan(slot)
                || (bands && (p == id::LOW_SPLIT || p == id::HIGH_SPLIT))
        };
        param_knobs(
            ui,
            (project, playhead),
            t,
            d,
            (&self.parallel, &knob),
            (PicSize::default(), None),
            actions,
        );
        ui.separator();
        let place = PathRef { device: d.id, slot };
        ui.horizontal(|ui| {
            ui.label("Effects of");
            if let Some(renamed) = name_field(ui, d, slot) {
                actions.push(replace(renamed));
            }
            self.add_menu(ui, Some(place), actions);
            if musiton_project::parallel::chain_at(&self.chain, Some(place)).is_empty() {
                ui.weak("None yet: the sound goes through unchanged.");
            }
        });
        self.devices(ui, Some(place), memory, actions);
    }

    /// The menu that moves effect `i` of the rack into another path or out of its path.
    fn move_menu(&self, ui: &mut Ui, i: usize, actions: &mut Vec<UiAction>) {
        let Some(d) = self.chain.get(i).filter(|d| !d.is_parallel()) else {
            return;
        };
        let here = musiton_project::parallel::place_of(&self.chain, d);
        let groups: Vec<&DeviceSlot> = self.chain.iter().filter(|x| x.is_parallel()).collect();
        if self.midi || groups.is_empty() {
            return;
        }
        let paths = groups.iter().flat_map(|g| {
            let device = g.id;
            g.paths.iter().map(move |p| {
                let slot = p.slot;
                (p.name.as_str(), Some(PathRef { device, slot }))
            })
        });
        let places = std::iter::once(("Main chain", None)).chain(paths);
        ui.menu_button("Move to", |ui| {
            for (name, place) in places.filter(|(_, place)| *place != here) {
                if ui.button(name).clicked() {
                    let mut c = self.chain.clone();
                    let mut moved = c.remove(i);
                    moved.path = place;
                    c.push(moved);
                    actions.push(self.set_chain(c));
                    ui.close();
                }
            }
        })
        .response
        .on_hover_text("Put this effect into a parallel path, or back into the main chain");
    }
}

/// The parameter that chooses a built-in room, for an effect that can take a recording
/// instead.
fn room_param(ty: &DeviceType) -> Option<u64> {
    let room = ty.params.iter().find(|p| p.name == "Room");
    room.filter(|_| ty.uses_samples).map(|p| p.id.0)
}

/// The recording a reverb takes its room from: its name, and buttons to load or drop one.
/// Returns the effect without its recording if the user drops it.
fn room_row(
    ui: &mut Ui,
    track: TrackId,
    d: &DeviceSlot,
    input: &PanelInput,
    actions: &mut Vec<UiAction>,
) -> Option<DeviceSlot> {
    let mut dropped = None;
    ui.horizontal(|ui| {
        let own = d.samples().first();
        match own {
            Some(z) => ui.label(format!("Room: {}", (input.asset_name)(z.asset))),
            None => ui.label("Room: the one chosen below"),
        };
        let load = ui.button("Load recording…").on_hover_text(
            "An impulse response: a short recording of a room's echo, as WAV, FLAC or another \
             audio file",
        );
        if load.clicked() {
            actions.push(UiAction::LoadRoom {
                track,
                device: d.id,
            });
        }
        if own.is_some() && ui.button("Use a built-in room").clicked() {
            let mut plain = d.clone();
            if let DeviceKind::Builtin { samples, .. } = &mut plain.kind {
                samples.clear();
            }
            dropped = Some(plain);
        }
    });
    dropped
}

/// A preset that does not choose a key itself leaves "Follow song key" as it is on `d`.
fn keep_following(ty: &DeviceType, d: &DeviceSlot, preset: &mut Vec<(u64, f32)>) {
    let id = |name: &str| ty.params.iter().find(|p| p.name == name).map(|p| p.id.0);
    let Some(follow) = id("Follow song key") else {
        return;
    };
    let chooses = |name| preset.iter().any(|(p, _)| Some(*p) == id(name));
    if chooses("Key") || chooses("Scale") || chooses("Follow song key") {
        return;
    }
    preset.extend(d.param(follow).map(|v| (follow, v)));
}

/// The preset picker of an effect (‹ menu ›, like the instrument's). Returns the values of the
/// preset the user chose; every parameter it does not list goes back to its default.
fn effect_preset_picker(
    ui: &mut Ui,
    ty: &DeviceType,
    device: DeviceId,
    preset_at: &mut HashMap<DeviceId, usize>,
) -> Option<Vec<(u64, f32)>> {
    let count = ty.presets.len();
    let at = preset_at.get(&device).copied();
    let mut pick = None;
    if ui
        .small_button("‹")
        .on_hover_text("Previous preset")
        .clicked()
    {
        pick = Some(at.map_or(count - 1, |i| (i + count - 1) % count));
    }
    let label = at
        .and_then(|i| ty.presets.get(i))
        .map_or("Presets", |(n, _)| n.as_str());
    ui.menu_button(label, |ui| {
        for (i, (name, _)) in ty.presets.iter().enumerate() {
            if ui.selectable_label(at == Some(i), name).clicked() {
                pick = Some(i);
                ui.close();
            }
        }
    });
    if ui.small_button("›").on_hover_text("Next preset").clicked() {
        pick = Some(at.map_or(0, |i| (i + 1) % count));
    }
    let i = pick?;
    let (_, values) = ty.presets.get(i)?;
    preset_at.insert(device, i);
    Some(values.clone())
}

/// "Sidechain from" choice of an effect; returns whether the user changed it.
fn sidechain_picker(
    ui: &mut Ui,
    project: &Project,
    t: &Track,
    d: &DeviceSlot,
    src: &mut Option<TrackId>,
) -> bool {
    let name = |id: Option<TrackId>| match id.and_then(|id| project.track(id)) {
        Some(x) => x.name.clone(),
        None => "Off".to_owned(),
    };
    let before = *src;
    ui.separator();
    ui.label("Sidechain");
    egui::ComboBox::from_id_salt(("sidechain", d.id))
        .width(110.0)
        .selected_text(name(*src))
        .show_ui(ui, |ui| {
            ui.selectable_value(src, None, "Off");
            // Only sources that cannot feed back into this track.
            for x in project
                .tracks
                .iter()
                .filter(|x| project.sidechain_ok(t.id, x.id) || Some(x.id) == before)
            {
                ui.selectable_value(src, Some(x.id), x.name.as_str());
            }
        })
        .response
        .on_hover_text(
            "The effect reacts to this track's signal (before its fader) instead of its own \
             input — e.g. a compressor ducks the bass with the kick",
        );
    *src != before
}

/// The value automation sets for `param` of `device` at `tick` (lanes that are not Off).
pub fn automated_value(t: &Track, device: DeviceId, p: &ParamInfo, tick: f64) -> Option<f32> {
    t.automation
        .iter()
        .find(|l| {
            l.mode != AutoMode::Off
                && l.target
                    == ParamTarget::Device {
                        device,
                        param: p.id.0,
                    }
        })
        .and_then(|l| l.value_at(tick))
        .map(|x| p.from_normalized(x))
}

/// Knobs (and switches/choices) for every parameter of device `d`. Knobs take a
/// modulator dropped on them and show how far modulators move them.
fn param_knobs(
    ui: &mut Ui,
    (project, playhead): (&Project, Option<f64>),
    t: &Track,
    d: &DeviceSlot,
    (ty, show): (&DeviceType, &dyn Fn(u64) -> bool),
    (size, spectrum): (PicSize, Option<&[f32]>),
    actions: &mut Vec<UiAction>,
) {
    let track = t.id;
    let (tempo, midi_maps) = (&project.tempo, &project.midi_maps);
    let notes = if playhead.is_some() && !t.modulators.is_empty() {
        t.note_spans()
    } else {
        Vec::new()
    };
    // What each knob is at now: automated, then moved by the modulators while playing.
    let current = |p: &ParamInfo| {
        let auto = playhead.and_then(|tick| automated_value(t, d.id, p, tick));
        let v = auto.unwrap_or_else(|| d.param(p.id.0).unwrap_or(p.default));
        let Some(tick) =
            playhead.filter(|_| !matches!(p.kind, ParamKind::Toggle | ParamKind::Choice(_)))
        else {
            return v;
        };
        let target = ParamTarget::Device {
            device: d.id,
            param: p.id.0,
        };
        let moved: f32 = t
            .modulators
            .iter()
            .filter_map(|m| Some(m.value_at(tick, tempo, &notes, true) * m.amount(target)?))
            .sum();
        if moved == 0.0 {
            v
        } else {
            p.from_normalized((p.to_normalized(v) + moved).clamp(0.0, 1.0))
        }
    };
    // What each knob is set to, without the modulators (drawn dashed when they move it).
    let base = |p: &ParamInfo| {
        playhead
            .and_then(|tick| automated_value(t, d.id, p, tick))
            .unwrap_or_else(|| d.param(p.id.0).unwrap_or(p.default))
    };
    let tick = playhead.unwrap_or(0.0);
    let meter = project
        .meter()
        .segment(musiton_core::Tick(tick.floor() as i64));
    let look = |value: &dyn Fn(&ParamInfo) -> f32| {
        crate::device_picture::pictures(&crate::device_picture::Look {
            type_id: ty.type_id,
            params: ty.params,
            value,
            bpm: tempo.bpm_at(tick) as f32,
            time: playhead.map(|tick| tempo.tick_to_seconds(tick)),
            beat: playhead.map(|tick| (tick - meter.tick as f64) / musiton_core::PPQ as f64),
            bar: meter.sig.ticks_per_bar() as f32 / musiton_core::PPQ as f32,
            key: project.keys.at(musiton_core::Tick(tick.floor() as i64)),
        })
    };
    let pictures = look(&current);
    let unmodulated = if t.modulators.is_empty() {
        Vec::new()
    } else {
        look(&base)
    };
    crate::device_picture::show(
        ui,
        &pictures,
        &Extras {
            base: &unmodulated,
            spectrum,
            size,
        },
    );
    let steps = ty.type_id == "timeshaper";
    if steps {
        let beat = playhead.map(|tick| (tick - meter.tick as f64) / musiton_core::PPQ as f64);
        let id = egui::Id::unique(("time-steps", d.id));
        let at = |p: &ParamInfo| {
            let auto = playhead.and_then(|tick| automated_value(t, d.id, p, tick));
            let set = d.param(p.id.0).unwrap_or(p.default);
            crate::time_steps::Value {
                now: auto.unwrap_or(set),
                set,
                automated: auto.is_some(),
            }
        };
        if let Some(drawn) = crate::time_steps::show(ui, id, ty.params, &at, beat, size) {
            let set = |&(param, value): &(u64, f32)| {
                let default = ty.params.iter().find(|p| p.id.0 == param);
                Edit::SetDeviceParam {
                    track,
                    device: d.id,
                    param,
                    value: (default.map(|p| p.default) != Some(value)).then_some(value),
                }
            };
            actions.push(UiAction::Edit {
                edit: Edit::Batch(drawn.values.iter().map(set).collect()),
                merge: drawn.merge,
            });
        }
    }
    let mut shown: Vec<&ParamInfo> = ty
        .params
        .iter()
        .filter(|p| Some(p.id.0) != ty.sidechain_param && show(p.id.0))
        .filter(|p| !(steps && crate::time_steps::shows(p.name)))
        // A recording takes the place of the built-in rooms.
        .filter(|p| d.samples().is_empty() || Some(p.id.0) != room_param(ty))
        .collect();
    // An A/B instrument shows its own knobs (Morph, Volume) before the layer's.
    if let Some(n) = ty.layers {
        shown.sort_by_key(|p| crate::layers::layer_of_param(p.id.0, n).is_some());
    }
    let width = crate::device_picture::visible_width(ui).max(KNOB_SIZE.x);
    let mut one = |ui: &mut Ui, p: &ParamInfo| {
        let auto = playhead.and_then(|tick| automated_value(t, d.id, p, tick));
        let mut v = auto.unwrap_or_else(|| d.param(p.id.0).unwrap_or(p.default));
        let (changed, merge, resp) = param_widget(ui, d.id, p, &mut v, auto.is_some());
        let target = ParamTarget::Device {
            device: d.id,
            param: p.id.0,
        };
        if matches!(p.kind, ParamKind::Toggle | ParamKind::Choice(_)) {
            // Steps are not modulated.
        } else {
            let depth: Vec<(usize, f32)> = t
                .modulators
                .iter()
                .enumerate()
                .filter_map(|(i, m)| Some((i, m.amount(target)?)))
                .collect();
            if !depth.is_empty() {
                let base = p.to_normalized(v);
                let live = playhead.map(|tick| {
                    let moved: f32 = depth
                        .iter()
                        .filter_map(|&(i, a)| {
                            Some(t.modulators.get(i)?.value_at(tick, tempo, &notes, true) * a)
                        })
                        .sum();
                    (base + moved).clamp(0.0, 1.0)
                });
                let span: f32 = depth.iter().map(|(_, a)| *a).sum();
                mod_ring(ui, resp.rect, base, span, live);
            }
            if resp.dnd_hover_payload::<ModDrag>().is_some() {
                ui.painter().rect_stroke(
                    resp.rect,
                    0.0,
                    Stroke::new(2.0, MOD_COLOR),
                    egui::StrokeKind::Outside,
                );
            }
            if let Some(drag) = resp.dnd_release_payload::<ModDrag>() {
                if drag.track == track {
                    let mut mods = t.modulators.clone();
                    if let Some(m) = mods.get_mut(drag.index) {
                        if m.amount(target).is_none() {
                            m.targets.push(musiton_project::ModTarget {
                                target,
                                amount: 0.25,
                            });
                            actions.push(UiAction::Edit {
                                edit: Edit::SetModulators {
                                    track,
                                    modulators: mods,
                                },
                                merge: false,
                            });
                        }
                    }
                }
            }
        }
        if changed {
            actions.push(UiAction::Edit {
                edit: Edit::SetDeviceParam {
                    track,
                    device: d.id,
                    param: p.id.0,
                    value: (v != p.default).then_some(v),
                },
                merge,
            });
        }
        knob_menu(ui, &resp, midi_maps, (track, d, p, v), actions);
    };
    let groups = knob_groups(&shown);
    if groups.len() < 2 {
        ui.allocate_ui(egui::vec2(width, 0.0), |ui| {
            ui.horizontal_wrapped(|ui| {
                for p in shown {
                    one(ui, p);
                }
            });
        });
        return;
    }
    // Boxes go in rows that fit the window; a box wider than the window wraps its knobs.
    let spacing = ui.spacing().item_spacing.x;
    let frame = 2.0 * ui.spacing().window_margin.leftf() + 8.0;
    let inner = (width - frame).max(KNOB_SIZE.x);
    let font = egui::TextStyle::Body.resolve(ui.style());
    // How wide each control is drawn (a knob, a menu of choices, a named switch).
    let control = |p: &ParamInfo| match p.kind {
        ParamKind::Choice(_) => 96.0,
        ParamKind::Toggle => {
            let text =
                ui.fonts_mut(|f| f.layout_no_wrap(p.name.to_owned(), font.clone(), Color32::WHITE));
            text.size().x + 28.0
        }
        _ => KNOB_SIZE.x,
    };
    let mut rows: Vec<Vec<KnobBox>> = Vec::new();
    let mut used = f32::INFINITY;
    for (name, params) in groups {
        // The box's own rows of controls, and its width.
        let mut lines: Vec<Vec<&ParamInfo>> = Vec::new();
        let (mut line_used, mut box_inner) = (f32::INFINITY, 0.0_f32);
        for p in params {
            let w = control(p) + spacing;
            if line_used + w > inner {
                lines.push(Vec::new());
                line_used = 0.0;
            }
            line_used += w;
            box_inner = box_inner.max(line_used);
            if let Some(line) = lines.last_mut() {
                line.push(p);
            }
        }
        let w = box_inner + frame + spacing;
        if used + w > width {
            rows.push(Vec::new());
            used = 0.0;
        }
        used += w;
        if let Some(row) = rows.last_mut() {
            row.push((name, lines));
        }
    }
    ui.allocate_ui(egui::vec2(width, 0.0), |ui| {
        for row in rows {
            ui.horizontal_top(|ui| {
                for (name, lines) in row {
                    ui.group(|ui| {
                        ui.vertical(|ui| {
                            ui.label(egui::RichText::new(name).small().strong());
                            for knobs in lines {
                                ui.horizontal(|ui| {
                                    for p in knobs {
                                        one(ui, p);
                                    }
                                });
                            }
                        });
                    });
                }
            });
        }
    });
}

/// A titled box of knobs: its title and its rows of controls.
type KnobBox<'a> = (&'static str, Vec<Vec<&'a ParamInfo>>);

/// The knobs in titled boxes, in the order their first knob comes; knobs without a group
/// go in a last box "More". One entry means: draw them without boxes.
fn knob_groups<'a>(shown: &[&'a ParamInfo]) -> Vec<(&'static str, Vec<&'a ParamInfo>)> {
    let mut groups: Vec<(&'static str, Vec<&'a ParamInfo>)> = Vec::new();
    for &p in shown {
        let name = if p.group.is_empty() { "More" } else { p.group };
        match groups.iter_mut().find(|(g, _)| *g == name) {
            Some((_, v)) => v.push(p),
            None => groups.push((name, vec![p])),
        }
    }
    if let Some(i) = groups.iter().position(|(g, _)| *g == "More") {
        let more = groups.remove(i);
        groups.push(more);
    }
    groups
}

/// The right-click menu of a knob of a built-in device (type its value, set it back, link it
/// to a MIDI controller), and the "CC 74" tag of a linked one.
fn knob_menu(
    ui: &Ui,
    resp: &egui::Response,
    maps: &[MidiMap],
    (track, d, p, value): (TrackId, &DeviceSlot, &ParamInfo, f32),
    actions: &mut Vec<UiAction>,
) {
    if !matches!(d.kind, DeviceKind::Builtin { .. })
        || matches!(p.kind, ParamKind::Toggle | ParamKind::Choice(_))
    {
        return;
    }
    let set = |value: f32, merge| UiAction::Edit {
        edit: Edit::SetDeviceParam {
            track,
            device: d.id,
            param: p.id.0,
            value: (value != p.default).then_some(value),
        },
        merge,
    };
    let linked = maps
        .iter()
        .find(|m| m.device == d.id && m.param == p.id.0)
        .copied();
    if let Some(m) = linked {
        ui.painter().text(
            resp.rect.right_top() + egui::vec2(-2.0, 12.0),
            egui::Align2::RIGHT_TOP,
            format!("CC{}", m.cc),
            egui::FontId::proportional(9.0),
            Color32::from_rgb(240, 170, 60),
        );
    }
    // A click into the number must not close the menu.
    let menu = egui::Popup::context_menu(resp)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    menu.show(|ui| {
        ui.horizontal(|ui| {
            ui.label(p.name);
            let mut v = value;
            let speed = (p.max - p.min).abs() / 400.0;
            let digits = if p.kind == ParamKind::Integer { 0 } else { 3 };
            let field = egui::DragValue::new(&mut v)
                .range(p.min..=p.max)
                .speed(speed)
                .max_decimals(digits)
                .suffix(if p.unit.is_empty() {
                    String::new()
                } else {
                    format!(" {}", p.unit)
                })
                .update_while_editing(false);
            let r = ui
                .add(field)
                .on_hover_text("Click to type a value, or drag");
            if r.changed() {
                actions.push(set(v, r.dragged() && !r.drag_started()));
            }
        });
        if ui
            .add_enabled(value != p.default, egui::Button::new("Set back"))
            .on_hover_text(format!(
                "To {} (a double-click does it, too)",
                p.format(p.default)
            ))
            .clicked()
        {
            actions.push(set(p.default, false));
            ui.close();
        }
        ui.separator();
        if ui.button("Link to MIDI controller").clicked() {
            actions.push(UiAction::MidiLearn {
                track,
                device: d.id,
                param: p.id.0,
            });
            ui.close();
        }
        if let Some(m) = linked {
            if ui
                .button(format!("Remove MIDI link (CC {})", m.cc))
                .clicked()
            {
                actions.push(UiAction::Edit {
                    edit: Edit::SetMidiMaps(maps.iter().filter(|x| **x != m).copied().collect()),
                    merge: false,
                });
                ui.close();
            }
        }
    });
}

/// Display name of `target` on track `t` ("Polysynth: Cutoff").
fn target_name(t: &Track, input: &PanelInput, target: ParamTarget) -> String {
    match target {
        ParamTarget::Volume => "Volume".to_owned(),
        ParamTarget::Pan => "Pan".to_owned(),
        ParamTarget::Device { device, param } => {
            let Some(d) = t.device(device) else {
                return "?".to_owned();
            };
            if d.is_parallel() {
                let p = parallel::PARAMS.iter().find(|p| p.id.0 == param);
                let label = p.and_then(|p| d.param_label(p));
                return format!("{}: {}", parallel::NAME, label.unwrap_or_default());
            }
            let list = if t.is_midi_effect(device) {
                input.midi_effects
            } else if t.kind == TrackKind::Instrument
                && t.devices.first().is_some_and(|x| x.id == device)
            {
                input.instruments
            } else {
                input.effects
            };
            list.iter()
                .find(|x| x.type_id == d.type_id())
                .and_then(|ty| {
                    let p = ty.params.iter().find(|p| p.id.0 == param)?;
                    Some(format!("{}: {}", ty.name, p.name))
                })
                .unwrap_or_else(|| format!("Parameter {param}"))
        }
    }
}

/// The track's modulators: add LFOs, envelopes and macros, set them, drag them onto knobs.
fn modulators(ui: &mut Ui, t: &Track, input: &PanelInput, actions: &mut Vec<UiAction>) {
    use musiton_core::modulation::{Adsr, LfoRate, LfoShape, SYNC_RATES};
    use musiton_project::{ModKind, Modulator};
    let mut mods = t.modulators.clone();
    let changed = std::cell::Cell::new(false);
    let merge = std::cell::Cell::new(false);
    ui.horizontal(|ui| {
        ui.strong("Modulators");
        let add: [(&str, ModKind); 3] = [
            (
                "+ LFO",
                ModKind::Lfo {
                    shape: LfoShape::Sine,
                    rate: LfoRate::Beats(1.0),
                    phase: 0.0,
                },
            ),
            ("+ Envelope", ModKind::Envelope(Adsr::default())),
            ("+ Macro", ModKind::Macro { value: 0.0 }),
        ];
        for (label, kind) in add {
            if ui.button(label).clicked() {
                mods.push(Modulator::new(kind));
                changed.set(true);
            }
        }
        if !mods.is_empty() {
            ui.weak("Drag a modulator's handle onto a knob.");
        }
    });
    let mut remove = None;
    ui.horizontal_wrapped(|ui| {
        for (i, m) in mods.iter_mut().enumerate() {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_width(230.0);
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        let name = format!(":: {} {}", m.kind.label(), i + 1);
                        ui.dnd_drag_source(
                            egui::Id::unique(("mod-drag", t.id, i)),
                            ModDrag {
                                track: t.id,
                                index: i,
                            },
                            |ui| ui.colored_label(MOD_COLOR, name),
                        )
                        .response
                        .on_hover_text("Drag onto a knob to move it with this modulator");
                        if ui.small_button("×").on_hover_text("Remove").clicked() {
                            remove = Some(i);
                        }
                    });
                    let drag = |r: egui::Response| {
                        if r.changed() {
                            changed.set(true);
                            merge.set(merge.get() || (r.dragged() && !r.drag_started()));
                        }
                    };
                    match &mut m.kind {
                        ModKind::Lfo { shape, rate, phase } => {
                            ui.horizontal(|ui| {
                                egui::ComboBox::from_id_salt(("mod-shape", t.id, i))
                                    .width(80.0)
                                    .selected_text(shape.name())
                                    .show_ui(ui, |ui| {
                                        for s in LfoShape::ALL {
                                            if ui.selectable_value(shape, s, s.name()).clicked() {
                                                changed.set(true);
                                            }
                                        }
                                    });
                                let mut sync = matches!(rate, LfoRate::Beats(_));
                                if ui.checkbox(&mut sync, "Sync").changed() {
                                    *rate = if sync {
                                        LfoRate::Beats(1.0)
                                    } else {
                                        LfoRate::Hz(2.0)
                                    };
                                    changed.set(true);
                                }
                            });
                            ui.horizontal(|ui| {
                                match rate {
                                    LfoRate::Beats(b) => {
                                        let label = SYNC_RATES
                                            .iter()
                                            .find(|(x, _)| x == b)
                                            .map_or("?", |(_, l)| l);
                                        egui::ComboBox::from_id_salt(("mod-sync", t.id, i))
                                            .width(80.0)
                                            .selected_text(label)
                                            .show_ui(ui, |ui| {
                                                for (x, l) in SYNC_RATES {
                                                    if ui.selectable_value(b, x, l).clicked() {
                                                        changed.set(true);
                                                    }
                                                }
                                            });
                                    }
                                    LfoRate::Hz(hz) => drag(
                                        ui.add(
                                            egui::DragValue::new(hz)
                                                .range(0.01..=40.0)
                                                .speed(0.02)
                                                .suffix(" Hz"),
                                        ),
                                    ),
                                }
                                ui.label("Phase");
                                drag(ui.add(
                                    egui::DragValue::new(phase).range(0.0..=1.0).speed(0.005),
                                ));
                            });
                        }
                        ModKind::Envelope(e) => {
                            ui.horizontal(|ui| {
                                for (label, v, max) in [
                                    ("A", &mut e.attack, 10.0),
                                    ("D", &mut e.decay, 10.0),
                                    ("S", &mut e.sustain, 1.0),
                                    ("R", &mut e.release, 10.0),
                                ] {
                                    ui.label(label);
                                    drag(ui.add(
                                        egui::DragValue::new(v).range(0.0..=max).speed(0.005),
                                    ));
                                }
                            });
                            ui.weak("Starts with every note of the track's clips.");
                        }
                        ModKind::Macro { value } => {
                            drag(ui.add(egui::Slider::new(value, 0.0..=1.0).text("Value")));
                        }
                    }
                    let mut drop_target = None;
                    for (k, x) in m.targets.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            if ui
                                .small_button("×")
                                .on_hover_text("Stop moving it")
                                .clicked()
                            {
                                drop_target = Some(k);
                            }
                            ui.add(
                                egui::DragValue::new(&mut x.amount)
                                    .range(-1.0..=1.0)
                                    .speed(0.005)
                                    .custom_formatter(|v, _| format!("{:+.0} %", v * 100.0))
                                    .custom_parser(|s| {
                                        s.trim_end_matches('%')
                                            .trim()
                                            .parse::<f64>()
                                            .ok()
                                            .map(|v| v / 100.0)
                                    }),
                            )
                            .changed()
                            .then(|| {
                                changed.set(true);
                                merge.set(true);
                            });
                            ui.small(target_name(t, input, x.target));
                        });
                    }
                    if let Some(k) = drop_target {
                        m.targets.remove(k);
                        changed.set(true);
                    }
                    if m.targets.is_empty() {
                        ui.weak("Moves nothing yet.");
                    }
                });
            });
        }
    });
    if let Some(i) = remove {
        mods.remove(i);
        changed.set(true);
        merge.set(false);
    }
    if changed.get() {
        actions.push(UiAction::Edit {
            edit: Edit::SetModulators {
                track: t.id,
                modulators: mods,
            },
            merge: merge.get(),
        });
    }
}

/// Colour of everything modulation draws.
const MOD_COLOR: Color32 = Color32::from_rgb(190, 120, 255);

/// Draws the modulation range (from `base`, `span` of the range; negative goes down)
/// outside a knob's arc, and the live value as a dot.
fn mod_ring(ui: &Ui, rect: egui::Rect, base: f32, span: f32, live: Option<f32>) {
    let painter = ui.painter_at(rect.expand(4.0));
    let center = Pos2::new(rect.center().x, rect.top() + 28.0);
    let r = 23.0;
    let start = std::f32::consts::PI * 0.75;
    let full = std::f32::consts::PI * 1.5;
    let at = |x: f32| start + full * x.clamp(0.0, 1.0);
    let (a, b) = (at(base), at(base + span));
    let steps = 20;
    let pts: Vec<Pos2> = (0..=steps)
        .map(|i| {
            let ang = a + (b - a) * i as f32 / steps as f32;
            center + egui::vec2(ang.cos(), ang.sin()) * r
        })
        .collect();
    painter.add(egui::Shape::line(pts, Stroke::new(2.0, MOD_COLOR)));
    if let Some(x) = live {
        let ang = at(x);
        painter.circle_filled(
            center + egui::vec2(ang.cos(), ang.sin()) * r,
            3.0,
            MOD_COLOR,
        );
    }
}

/// One parameter control; returns (changed, part of an ongoing drag, its response).
fn param_widget(
    ui: &mut Ui,
    device: DeviceId,
    p: &ParamInfo,
    v: &mut f32,
    automated: bool,
) -> (bool, bool, egui::Response) {
    match p.kind {
        ParamKind::Toggle => {
            let mut on = *v > 0.5;
            let r = ui.checkbox(&mut on, p.name);
            *v = if on { 1.0 } else { 0.0 };
            (r.changed(), false, r)
        }
        ParamKind::Choice(opts) => {
            let mut idx = v.round() as usize;
            let before = idx;
            // A block of widgets does not wrap by itself like a single one does.
            if ui.available_size_before_wrap().x < 90.0 {
                ui.end_row();
            }
            let r = ui
                .vertical(|ui| {
                    ui.small(p.name);
                    egui::ComboBox::from_id_salt(("param", device, p.id))
                        .width(80.0)
                        .selected_text(opts.get(idx).copied().unwrap_or("?"))
                        .show_ui(ui, |ui| {
                            for (i, o) in opts.iter().enumerate() {
                                ui.selectable_value(&mut idx, i, *o);
                            }
                        });
                })
                .response;
            *v = idx as f32;
            (idx != before, false, r)
        }
        _ => {
            let (r, c) = knob(
                ui,
                egui::Id::unique(("knob", device, p.id)),
                p,
                v,
                automated,
            );
            let merge = r.dragged() && !r.drag_started();
            (c, merge, r)
        }
    }
}

/// EQ response curve over the live spectrum.
fn eq_display(ui: &mut Ui, view: &EqView) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().min(520.0), 130.0),
        Sense::hover(),
    );
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, Color32::from_gray(16));
    let n = view.freqs.len().max(2);
    let x = |i: usize| rect.left() + rect.width() * i as f32 / (n - 1) as f32;
    // ±24 dB for the curve, −90…0 dB for the spectrum.
    let y_curve = |db: f32| rect.center().y - db.clamp(-24.0, 24.0) / 24.0 * rect.height() * 0.45;
    let y_spec = |db: f32| rect.bottom() - ((db + 90.0) / 90.0).clamp(0.0, 1.0) * rect.height();
    for f in [100.0_f32, 1_000.0, 10_000.0] {
        let t = (f / 20.0).log10() / 3.0;
        painter.vline(
            rect.left() + rect.width() * t,
            rect.y_range(),
            Stroke::new(1.0, Color32::from_gray(40)),
        );
    }
    painter.hline(
        rect.x_range(),
        rect.center().y,
        Stroke::new(1.0, Color32::from_gray(50)),
    );
    let spec: Vec<Pos2> = view
        .spectrum
        .iter()
        .enumerate()
        .map(|(i, d)| Pos2::new(x(i), y_spec(*d)))
        .collect();
    if spec.len() > 1 {
        painter.add(egui::Shape::line(
            spec,
            Stroke::new(1.0, Color32::from_rgb(90, 120, 160)),
        ));
    }
    let curve: Vec<Pos2> = view
        .curve
        .iter()
        .enumerate()
        .map(|(i, d)| Pos2::new(x(i), y_curve(*d)))
        .collect();
    if curve.len() > 1 {
        painter.add(egui::Shape::line(
            curve,
            Stroke::new(2.0, Color32::from_rgb(255, 210, 80)),
        ));
    }
}

pub use musiton_project::key_name;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_names() {
        assert_eq!(key_name(60), "C4");
        assert_eq!(key_name(36), "C2");
        assert_eq!(key_name(61), "C#4");
    }

    #[test]
    fn knobs_follow_automation_unless_the_lane_is_off() {
        use musiton_core::Tick;
        use musiton_project::{AutoPoint, AutomationLane};
        let p = ParamInfo::new(3, "Cutoff", 0.0, 100.0, 50.0);
        let device = DeviceId(9);
        let point = |tick, value| AutoPoint {
            tick: Tick(tick),
            value,
            curve: 0.0,
        };
        let mut t = Track::default();
        t.automation.push(AutomationLane {
            target: ParamTarget::Device { device, param: 3 },
            points: vec![point(0, 0.0), point(960, 1.0)],
            mode: AutoMode::Read,
        });
        assert_eq!(automated_value(&t, device, &p, 480.0), Some(50.0));
        assert_eq!(automated_value(&t, device, &p, 2000.0), Some(100.0));
        assert_eq!(automated_value(&t, DeviceId(1), &p, 480.0), None);
        t.automation[0].mode = AutoMode::Off;
        assert_eq!(automated_value(&t, device, &p, 480.0), None);
    }

    #[test]
    fn only_a_preset_with_a_key_of_its_own_stops_following_the_song() {
        static PARAMS: [ParamInfo; 3] = [
            ParamInfo::new(0, "Key", 0.0, 11.0, 0.0),
            ParamInfo::new(1, "Scale", 0.0, 9.0, 0.0),
            ParamInfo::toggle(7, "Follow song key", false),
        ];
        let ty = DeviceType {
            type_id: "scale",
            name: "Scale",
            params: &PARAMS,
            uses_samples: false,
            own_sound: false,
            listed: true,
            sfz: false,
            presets: Vec::new(),
            quick: &[],
            drum_param: None,
            root_param: None,
            sidechain_param: None,
            pads: None,
            layers: None,
        };
        let mut d = DeviceSlot::builtin(DeviceId(1), "scale");
        d.set_param(7, Some(1.0));
        let after = |d: &DeviceSlot, preset: &[(u64, f32)]| {
            let mut values = preset.to_vec();
            keep_following(&ty, d, &mut values);
            values
        };
        assert_eq!(after(&d, &[(5, 2.0)]), [(5, 2.0), (7, 1.0)]);
        assert_eq!(after(&d, &[(1, 1.0)]), [(1, 1.0)]);
        d.set_param(7, None);
        assert_eq!(after(&d, &[(5, 2.0)]), [(5, 2.0)]);
    }
}
