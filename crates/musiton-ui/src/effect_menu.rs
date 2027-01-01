//! The "+ Add effect" menu: a search field, all effects at a glance in columns sorted by what
//! they are for, and below them parallel paths, effect chains and plugins.

use egui::{Align, Id, Layout, RichText, Ui};
use musiton_core::ids::DeviceId;
use musiton_project::DeviceSlot;

use crate::device_panel::{plugin_slot, ChainChoice, DeviceType, PluginChoice};

/// Groups per column, in order. A group that is missing here comes last.
const COLUMNS: [&[&str]; 3] = [
    &["Tone", "Space", "Tools"],
    &["Volume", "Distortion"],
    &["Movement"],
];
const COLUMN_WIDTH: f32 = 178.0;

/// What the menu offers.
pub(crate) struct Offer<'a> {
    /// Id for the new device; the app numbers several ones.
    pub id: DeviceId,
    pub types: &'a [DeviceType],
    pub chains: &'a [ChainChoice],
    pub plugins: &'a [PluginChoice],
    /// Offer parallel paths (they cannot be inside one another).
    pub parallel: bool,
}

/// What is typed into the search field, and when the menu was last seen.
#[derive(Clone, Default)]
struct Search {
    text: String,
    seen: u64,
    /// Height of the full menu: results get the same, so that it stays where it is.
    height: f32,
}

/// Name, hint and what it adds.
type ParallelEntry = (&'static str, &'static str, fn(DeviceId) -> DeviceSlot);

const PARALLEL: [ParallelEntry; 2] = [
    (
        "Parallel paths",
        "Send the sound through several effect chains at once",
        DeviceSlot::parallel,
    ),
    (
        "Parallel: lows, mids, highs",
        "Three paths, each with its own part of the sound",
        DeviceSlot::parallel_bands,
    ),
];

/// Draws the menu's contents; returns the devices to add once something is chosen.
pub(crate) fn show(ui: &mut Ui, offer: &Offer) -> Option<Vec<DeviceSlot>> {
    let id = Id::unique("effect menu search");
    let now = ui.ctx().cumulative_pass_nr();
    let mut search: Search = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let opened = now.saturating_sub(search.seen) > 1;
    if opened {
        search.text.clear();
    }
    search.seen = now;
    ui.set_width(COLUMN_WIDTH * COLUMNS.len() as f32 + 2.0 * ui.spacing().item_spacing.x);
    let field = egui::TextEdit::singleline(&mut search.text)
        .hint_text("Search effects, chains and plugins")
        .desired_width(f32::INFINITY);
    let field = ui.add(field);
    if opened {
        field.request_focus();
    }
    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let words = search.text.to_lowercase();
    ui.add_space(2.0);
    let top = ui.cursor().top();
    let chosen = if words.trim().is_empty() {
        let chosen = everything(ui, offer);
        search.height = ui.min_rect().bottom() - top;
        chosen
    } else {
        ui.set_min_height(search.height);
        found(ui, offer, words.trim(), enter)
    };
    ui.data_mut(|d| d.insert_temp(id, search));
    if chosen.is_some() {
        ui.close();
    }
    chosen
}

/// A menu entry over the whole width.
fn entry(ui: &mut Ui, label: &str, hint: &str) -> bool {
    let r = ui.add(egui::Button::new(label).truncate());
    if hint.is_empty() {
        r.clicked()
    } else {
        r.on_hover_text(hint).clicked()
    }
}

fn everything(ui: &mut Ui, offer: &Offer) -> Option<Vec<DeviceSlot>> {
    let mut chosen = None;
    let known = |group: &str| COLUMNS.iter().any(|c| c.contains(&group));
    let mut others: Vec<&str> = offer.types.iter().map(|t| t.group).collect();
    others.retain(|g| !known(g));
    others.dedup();
    ui.horizontal_top(|ui| {
        for (i, groups) in COLUMNS.iter().enumerate() {
            let last = i + 1 == COLUMNS.len();
            let extra = if last { others.as_slice() } else { &[] };
            let layout = Layout::top_down_justified(Align::Min);
            ui.allocate_ui_with_layout(egui::vec2(COLUMN_WIDTH, 0.0), layout, |ui| {
                ui.set_width(COLUMN_WIDTH);
                for group in groups.iter().chain(extra) {
                    let mut types = offer.types.iter().filter(|t| t.group == *group).peekable();
                    if types.peek().is_none() {
                        continue;
                    }
                    if !group.is_empty() {
                        ui.add_space(3.0);
                        ui.label(RichText::new(*group).small().weak());
                    }
                    for ty in types {
                        if entry(ui, ty.name, "") {
                            chosen = Some(vec![DeviceSlot::builtin(offer.id, ty.type_id)]);
                        }
                    }
                }
                if last && offer.parallel {
                    ui.add_space(3.0);
                    ui.label(RichText::new("Several ways at once").small().weak());
                    for (name, hint, device) in PARALLEL {
                        if entry(ui, name, hint) {
                            chosen = Some(vec![device(offer.id)]);
                        }
                    }
                }
            });
        }
    });
    let plugins: Vec<&PluginChoice> = offer.plugins.iter().filter(|p| !p.instrument).collect();
    if offer.chains.is_empty() && plugins.is_empty() {
        return chosen;
    }
    ui.separator();
    if !offer.chains.is_empty() {
        ui.menu_button("Effect chains", |ui| {
            for chain in offer.chains {
                if entry(ui, &chain.name, &chain.about) {
                    chosen = Some(chain_slots(offer.id, chain));
                    ui.close();
                }
            }
        });
    }
    if !plugins.is_empty() {
        ui.menu_button("Plugins", |ui| {
            let mut vendors: Vec<&str> = plugins.iter().map(|p| p.vendor.as_str()).collect();
            vendors.dedup();
            for vendor in vendors {
                let label = if vendor.is_empty() {
                    "(unknown maker)"
                } else {
                    vendor
                };
                ui.menu_button(label, |ui| {
                    for p in plugins.iter().filter(|p| p.vendor == vendor) {
                        if ui.button(&p.label).clicked() {
                            chosen = Some(vec![plugin_slot(offer.id, p)]);
                            ui.close();
                        }
                    }
                });
            }
        });
    }
    chosen
}

/// The entries that contain all `words`; Enter takes the first.
fn found(ui: &mut Ui, offer: &Offer, words: &str, enter: bool) -> Option<Vec<DeviceSlot>> {
    type Make<'a> = Box<dyn Fn() -> Vec<DeviceSlot> + 'a>;
    let id = offer.id;
    // Name, what it is, more words to find it by, and what it adds.
    let mut all: Vec<(&str, &str, &str, Make)> = Vec::new();
    for t in offer.types {
        let make = move || vec![DeviceSlot::builtin(id, t.type_id)];
        all.push((t.name, t.group, "", Box::new(make)));
    }
    if offer.parallel {
        for (name, hint, device) in PARALLEL {
            all.push((name, "Parallel", hint, Box::new(move || vec![device(id)])));
        }
    }
    for c in offer.chains {
        let make = move || chain_slots(id, c);
        all.push((&c.name, "Effect chain", &c.about, Box::new(make)));
    }
    for p in offer.plugins.iter().filter(|p| !p.instrument) {
        let make = move || vec![plugin_slot(id, p)];
        all.push((&p.label, "Plugin", &p.vendor, Box::new(make)));
    }
    all.retain(|(name, kind, more, _)| {
        let text = format!("{name} {kind} {more}").to_lowercase();
        words.split_whitespace().all(|w| text.contains(w))
    });
    // A hit in the name counts more than one in the description.
    let in_name = |name: &str| {
        words
            .split_whitespace()
            .all(|w| name.to_lowercase().contains(w))
    };
    all.sort_by_key(|(name, ..)| !in_name(name));
    if all.is_empty() {
        ui.weak("Nothing found");
        return None;
    }
    if enter {
        return all.first().map(|(.., make)| make());
    }
    let mut chosen = None;
    egui::ScrollArea::vertical()
        .max_height(320.0)
        .show(ui, |ui| {
            ui.with_layout(Layout::top_down_justified(Align::Min), |ui| {
                for (name, kind, more, make) in &all {
                    let button = egui::Button::new(*name).right_text(RichText::new(*kind).weak());
                    let r = ui.add(button.truncate());
                    let r = if more.is_empty() {
                        r
                    } else {
                        r.on_hover_text(*more)
                    };
                    if r.clicked() {
                        chosen = Some(make());
                    }
                }
            });
        });
    chosen
}

/// The effects of a chain preset.
fn chain_slots(id: DeviceId, chain: &ChainChoice) -> Vec<DeviceSlot> {
    let slot = |(type_id, values): &(&'static str, Vec<(u64, f32)>)| {
        let mut d = DeviceSlot::builtin(id, type_id);
        for &(p, v) in values {
            d.set_param(p, Some(v));
        }
        d
    };
    chain.devices.iter().map(slot).collect()
}
