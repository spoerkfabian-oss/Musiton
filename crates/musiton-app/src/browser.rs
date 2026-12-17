//! Browser panel: categories on the left (sounds, instruments, MIDI effects, effects,
//! plugins, sample libraries, the song's folder and the user's own folders), their contents
//! as a folder tree on the right, a search over the shown category, preview on click and
//! drag and drop onto tracks.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use eframe::egui;
use musiton_io::file::is_audio_file;
use musiton_project::{DeviceKind, DeviceSlot};
use musiton_ui::device_panel::{DeviceType, PluginChoice};
use musiton_ui::{DeviceDrop, DeviceRole};

/// Most files a search looks at (keeps typing responsive in huge folders).
const SEARCH_LIMIT: usize = 20_000;
/// Most results a search shows.
const RESULT_LIMIT: usize = 300;

/// A category in the left column.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Category {
    /// One-shot sounds made by Musiton for the song's genre.
    #[default]
    Sounds,
    /// Built-in and plugin instruments with their presets.
    Instruments,
    /// Built-in MIDI effects (arpeggiator, chord, …).
    MidiEffects,
    /// Built-in and plugin effects.
    Effects,
    /// Downloaded sample libraries (Options → Sound library).
    Library,
    /// The song's own folder.
    Project,
    /// One of the user's folders (index into the places).
    Place(usize),
}

/// What the browser needs to know each frame.
pub struct BrowserInput<'a> {
    /// Instrument types (filtered by the song's genre) with presets.
    pub instruments: &'a [DeviceType],
    /// Effect types.
    pub effects: &'a [DeviceType],
    /// MIDI effect types.
    pub midi_effects: &'a [DeviceType],
    /// Installed plugins.
    pub plugins: &'a [PluginChoice],
    /// Folder of the genre's sound pack (may not be made yet).
    pub sounds: Option<PathBuf>,
    /// Folder of the downloaded sample libraries.
    pub library: Option<PathBuf>,
    /// The song's folder (none for an unsaved song).
    pub project: Option<PathBuf>,
    /// The user's folders.
    pub places: &'a [PathBuf],
}

/// What the user did in the browser.
pub enum BrowserAction {
    /// The list of the user's folders changed (remember it in the settings).
    PlacesChanged(Vec<PathBuf>),
    /// Double-clicked a file: add it to the song.
    Import(PathBuf),
    /// Make the genre sound pack (first use of "Sounds").
    MakeSounds,
    /// Play a file once (preview).
    Preview(PathBuf),
    /// Stop the preview.
    StopPreview,
    /// Double-clicked an instrument, MIDI effect or effect: put it on the selected track.
    AddDevice(DeviceDrop),
}

/// Browser state.
#[derive(Default)]
pub struct Browser {
    category: Category,
    search: String,
    /// Play files when they are clicked.
    preview: bool,
    selected: Option<PathBuf>,
    /// Folder listings already read: (sub-folders and files).
    listings: HashMap<PathBuf, Vec<(PathBuf, bool)>>,
    /// Last search: root, query and the files found.
    found: Option<(PathBuf, String, Vec<PathBuf>)>,
}

impl Browser {
    /// A browser that previews files on click.
    pub fn new() -> Self {
        Self {
            preview: true,
            ..Self::default()
        }
    }

    /// Shows the sounds category again from scratch (after the sound pack was made).
    pub fn show_sounds(&mut self) {
        self.category = Category::Sounds;
        self.refresh();
    }

    /// Forgets the folder listings so they are read again.
    pub fn refresh(&mut self) {
        self.listings.clear();
        self.found = None;
    }

    /// Draws the panel.
    pub fn ui(&mut self, ui: &mut egui::Ui, input: &BrowserInput) -> Option<BrowserAction> {
        let mut action = None;
        ui.horizontal(|ui| {
            ui.strong("Browser");
            ui.toggle_value(&mut self.preview, "Preview")
                .on_hover_text("Preview: play files when you click them");
            if ui
                .small_button("Refresh")
                .on_hover_text("Read the folders again")
                .clicked()
            {
                self.refresh();
            }
        });
        let search = ui.add(
            egui::TextEdit::singleline(&mut self.search)
                .hint_text("Search")
                .desired_width(f32::INFINITY),
        );
        if search.changed() {
            self.found = None;
        }
        ui.separator();
        let full = ui.available_rect_before_wrap();
        let cat_width = 92.0_f32.min(full.width() * 0.4);
        let left = egui::Rect::from_min_size(full.min, egui::vec2(cat_width, full.height()));
        let right = egui::Rect::from_min_max(egui::pos2(left.right() + 6.0, full.top()), full.max);
        ui.allocate_rect(full, egui::Sense::hover());
        let mut left_ui = ui.new_child(egui::UiBuilder::new().max_rect(left));
        if let Some(a) = self.categories(&mut left_ui, input) {
            action = Some(a);
        }
        ui.painter().vline(
            left.right() + 3.0,
            full.y_range(),
            ui.visuals().widgets.noninteractive.bg_stroke,
        );
        let mut right_ui = ui.new_child(egui::UiBuilder::new().max_rect(right));
        right_ui.set_clip_rect(right.intersect(ui.clip_rect()));
        egui::ScrollArea::vertical()
            .id_salt("browser-content")
            .auto_shrink([false, false])
            .show(&mut right_ui, |ui| {
                if let Some(a) = self.content(ui, input) {
                    action = Some(a);
                }
            });
        action
    }

    fn categories(&mut self, ui: &mut egui::Ui, input: &BrowserInput) -> Option<BrowserAction> {
        let mut action = None;
        let mut pick = |ui: &mut egui::Ui, cat: Category, label: &str, tip: &str| {
            let on = self.category == cat;
            if ui
                .add(egui::Button::selectable(on, label).truncate())
                .on_hover_text(tip)
                .clicked()
            {
                self.category = cat;
                self.found = None;
            }
        };
        ui.weak("Categories");
        pick(
            ui,
            Category::Sounds,
            "Sounds",
            "One-shot sounds for the song's genre",
        );
        pick(
            ui,
            Category::Instruments,
            "Instruments",
            "Instruments and presets: drag onto a track",
        );
        pick(
            ui,
            Category::MidiEffects,
            "MIDI effects",
            "Arpeggiator, chords, scale …: drag onto an instrument track",
        );
        pick(
            ui,
            Category::Effects,
            "Effects",
            "Effects: drag onto a track",
        );
        pick(
            ui,
            Category::Library,
            "Libraries",
            "Downloaded sample libraries (Options → Sound library)",
        );
        ui.add_space(6.0);
        ui.weak("Places");
        pick(
            ui,
            Category::Project,
            "This song",
            "The song's audio: recordings and imported files",
        );
        let mut remove = None;
        for (i, place) in input.places.iter().enumerate() {
            let on = self.category == Category::Place(i);
            let r = ui
                .add(egui::Button::selectable(on, name(place)).truncate())
                .on_hover_text(place.display().to_string());
            if r.clicked() {
                self.category = Category::Place(i);
                self.found = None;
            }
            r.context_menu(|ui| {
                if ui.button("Remove from Places").clicked() {
                    remove = Some(i);
                    ui.close();
                }
            });
        }
        if let Some(i) = remove {
            let mut places = input.places.to_vec();
            places.remove(i);
            self.category = Category::Sounds;
            action = Some(BrowserAction::PlacesChanged(places));
        }
        if ui
            .small_button("+ Folder…")
            .on_hover_text("Add a folder of your own to Places")
            .clicked()
        {
            if let Some(dir) = rfd::FileDialog::new()
                .set_title("Add a folder to Places")
                .pick_folder()
            {
                let mut places = input.places.to_vec();
                if !places.contains(&dir) {
                    places.push(dir);
                }
                self.category = Category::Place(places.len() - 1);
                action = Some(BrowserAction::PlacesChanged(places));
            }
        }
        action
    }

    fn content(&mut self, ui: &mut egui::Ui, input: &BrowserInput) -> Option<BrowserAction> {
        let query = self.search.trim().to_lowercase();
        match self.category.clone() {
            Category::Instruments => {
                let mut action = devices(ui, input.instruments, DeviceRole::Instrument, &query);
                let plugins: Vec<&PluginChoice> =
                    input.plugins.iter().filter(|p| p.instrument).collect();
                action = action.or(plugin_list(ui, &plugins, &query));
                action
            }
            Category::MidiEffects => {
                devices(ui, input.midi_effects, DeviceRole::MidiEffect, &query)
            }
            Category::Effects => {
                let mut action = devices(ui, input.effects, DeviceRole::Effect, &query);
                let plugins: Vec<&PluginChoice> =
                    input.plugins.iter().filter(|p| !p.instrument).collect();
                action = action.or(plugin_list(ui, &plugins, &query));
                action
            }
            Category::Sounds => {
                match input.sounds.clone().filter(|d| d.is_dir()) {
                    Some(dir) => self.folder(ui, &dir, &query),
                    None => {
                        ui.weak("Musiton makes one-shot sounds (kick, snare, 808 …) for the song's genre.");
                        ui.button("Make sounds")
                            .clicked()
                            .then_some(BrowserAction::MakeSounds)
                    }
                }
            }
            Category::Library => match input.library.clone().filter(|d| d.is_dir()) {
                Some(dir) => self.folder(ui, &dir, &query),
                None => {
                    ui.weak("No sample library yet. Options → Sound library downloads free ones.");
                    None
                }
            },
            Category::Project => match input.project.clone() {
                Some(dir) => self.song_folder(ui, &dir, &query),
                None => {
                    ui.weak("Save the song to see its folder here.");
                    None
                }
            },
            Category::Place(i) => match input.places.get(i).cloned() {
                Some(dir) => self.folder(ui, &dir, &query),
                None => None,
            },
        }
    }

    /// A folder as a tree, or the files matching `query` under it.
    fn folder(&mut self, ui: &mut egui::Ui, root: &Path, query: &str) -> Option<BrowserAction> {
        if !query.is_empty() {
            let stale = self
                .found
                .as_ref()
                .is_none_or(|(r, q, _)| r != root || q != query);
            if stale {
                self.found = Some((root.to_path_buf(), query.to_owned(), search(root, query)));
            }
            let files = self
                .found
                .as_ref()
                .map(|(_, _, f)| f.clone())
                .unwrap_or_default();
            if files.is_empty() {
                ui.weak("Nothing found.");
            }
            let mut action = None;
            for f in &files {
                if let Some(a) = self.file(ui, f) {
                    action = Some(a);
                }
            }
            if files.len() == RESULT_LIMIT {
                ui.weak("More found: type more letters.");
            }
            return action;
        }
        self.tree(ui, root)
    }

    /// "This song": only the song's own sound folders (`audio/`, `samples/`), not the rest
    /// of the folder the song file happens to be in (a song saved in Downloads would
    /// otherwise list everything there).
    fn song_folder(&mut self, ui: &mut egui::Ui, dir: &Path, query: &str) -> Option<BrowserAction> {
        let roots: Vec<PathBuf> = SONG_SOUND_FOLDERS
            .iter()
            .map(|f| dir.join(f))
            .filter(|d| d.is_dir())
            .collect();
        if roots.is_empty() {
            ui.weak("No audio in this song yet. Recordings and imported files appear here.");
            return None;
        }
        let single = roots.len() == 1;
        let mut action = None;
        for root in roots {
            let r = if single {
                self.folder(ui, &root, query)
            } else {
                egui::CollapsingHeader::new(name(&root))
                    .id_salt(("song-dir", &root))
                    .default_open(true)
                    .show(ui, |ui| self.folder(ui, &root, query))
                    .body_returned
                    .flatten()
            };
            if r.is_some() {
                action = r;
            }
        }
        action
    }

    fn tree(&mut self, ui: &mut egui::Ui, dir: &Path) -> Option<BrowserAction> {
        let entries = self
            .listings
            .entry(dir.to_path_buf())
            .or_insert_with(|| list(dir))
            .clone();
        if entries.is_empty() {
            ui.weak("(empty)");
        }
        let mut action = None;
        for (path, is_dir) in entries {
            if is_dir {
                egui::CollapsingHeader::new(name(&path))
                    .id_salt(("browser-dir", &path))
                    .show(ui, |ui| {
                        if let Some(a) = self.tree(ui, &path) {
                            action = Some(a);
                        }
                    });
            } else if let Some(a) = self.file(ui, &path) {
                action = Some(a);
            }
        }
        action
    }

    /// A file row: click to select (and preview), double-click to add, drag onto a track.
    fn file(&mut self, ui: &mut egui::Ui, path: &Path) -> Option<BrowserAction> {
        let selected = self.selected.as_deref() == Some(path);
        let id = egui::Id::unique(("browser-file", path));
        let r = ui
            .dnd_drag_source(id, path.to_path_buf(), |ui| {
                ui.add(
                    egui::Button::selectable(selected, name(path))
                        .truncate()
                        .sense(egui::Sense::click()),
                )
            })
            .inner;
        let sfz = is_sfz(path);
        let tip = if sfz {
            "SFZ instrument: drag onto an instrument track, or double-click"
        } else {
            "Click to hear it · drag into a track · double-click to add it"
        };
        let r = r.on_hover_text(tip);
        if r.double_clicked() {
            return Some(BrowserAction::Import(path.to_path_buf()));
        }
        if r.clicked() {
            if selected {
                self.selected = None;
                return Some(BrowserAction::StopPreview);
            }
            self.selected = Some(path.to_path_buf());
            if self.preview && !sfz {
                return Some(BrowserAction::Preview(path.to_path_buf()));
            }
        }
        None
    }
}

/// Built-in device types and their presets matching `query`; each is a drag source.
fn devices(
    ui: &mut egui::Ui,
    types: &[DeviceType],
    role: DeviceRole,
    query: &str,
) -> Option<BrowserAction> {
    let mut action = None;
    for t in types.iter().filter(|t| t.listed) {
        let type_hit = matches(t.name, query);
        let presets: Vec<&(String, Vec<(u64, f32)>)> = t
            .presets
            .iter()
            .filter(|(n, _)| type_hit || matches(n, query))
            .collect();
        if !type_hit && presets.is_empty() {
            continue;
        }
        let drop = |preset: Option<&(String, Vec<(u64, f32)>)>| DeviceDrop {
            slot: builtin_slot(t.type_id, preset.map(|(_, v)| v.as_slice()).unwrap_or(&[])),
            role,
            name: preset.map_or(t.name.to_owned(), |(n, _)| n.clone()),
        };
        let id = ui.make_persistent_id(("browser-type", t.type_id));
        let open = !query.is_empty() && !presets.is_empty();
        let mut state =
            egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
        if open {
            state.set_open(true);
        }
        let (_, header, body) = state
            .show_header(ui, |ui| {
                device_row(ui, ("type", t.type_id), t.name, drop(None))
            })
            .body(|ui| {
                if presets.is_empty() {
                    ui.weak("No presets");
                }
                let mut picked = None;
                for p in presets {
                    let key = ("preset", t.type_id, p.0.as_str());
                    if let Some(a) = device_row(ui, key, &p.0, drop(Some(p))) {
                        picked = Some(a);
                    }
                }
                picked
            });
        if let Some(a) = header.inner.or(body.and_then(|b| b.inner)) {
            action = Some(a);
        }
    }
    action
}

/// Plugins matching `query`, grouped by maker.
fn plugin_list(ui: &mut egui::Ui, plugins: &[&PluginChoice], query: &str) -> Option<BrowserAction> {
    let shown: Vec<&&PluginChoice> = plugins
        .iter()
        .filter(|p| matches(&p.label, query) || matches(&p.vendor, query))
        .collect();
    if shown.is_empty() {
        return None;
    }
    let mut action = None;
    ui.add_space(4.0);
    ui.weak("Plugins");
    let mut vendors: Vec<&str> = shown.iter().map(|p| p.vendor.as_str()).collect();
    vendors.sort_unstable();
    vendors.dedup();
    for vendor in vendors {
        let label = if vendor.is_empty() {
            "(unknown maker)"
        } else {
            vendor
        };
        egui::CollapsingHeader::new(label)
            .id_salt(("browser-vendor", vendor))
            .default_open(!query.is_empty())
            .show(ui, |ui| {
                for p in shown.iter().filter(|p| p.vendor == vendor) {
                    let drop = DeviceDrop {
                        slot: DeviceSlot {
                            id: musiton_core::ids::DeviceId(0),
                            bypass: false,
                            kind: p.kind.clone(),
                            sidechain: None,
                        },
                        role: if p.instrument {
                            DeviceRole::Instrument
                        } else {
                            DeviceRole::Effect
                        },
                        name: p.label.clone(),
                    };
                    if let Some(a) = device_row(ui, ("plugin", &p.label), &p.label, drop) {
                        action = Some(a);
                    }
                }
            });
    }
    action
}

/// One draggable device row; double-click adds it to the selected track.
fn device_row(
    ui: &mut egui::Ui,
    key: impl std::hash::Hash + std::fmt::Debug,
    label: &str,
    drop: DeviceDrop,
) -> Option<BrowserAction> {
    let id = egui::Id::unique(("browser-device", key));
    let r = ui
        .dnd_drag_source(id, drop.clone(), |ui| {
            ui.add(
                egui::Label::new(label)
                    .truncate()
                    .selectable(false)
                    .sense(egui::Sense::click()),
            )
        })
        .inner
        .on_hover_text("Drag onto a track, or double-click to put it on the selected track");
    r.double_clicked().then_some(BrowserAction::AddDevice(drop))
}

/// A built-in device with preset `values`.
fn builtin_slot(type_id: &str, values: &[(u64, f32)]) -> DeviceSlot {
    let mut slot = DeviceSlot::builtin(musiton_core::ids::DeviceId(0), type_id);
    if let DeviceKind::Builtin { params, .. } = &mut slot.kind {
        *params = values.to_vec();
    }
    slot
}

/// Sub-folders first, then audio and SFZ files, each sorted by name; hidden ones left out.
/// Subfolders of a song folder that hold its sounds.
const SONG_SOUND_FOLDERS: [&str; 2] = ["audio", "samples"];

fn list(dir: &Path) -> Vec<(PathBuf, bool)> {
    let mut entries: Vec<(PathBuf, bool)> = std::fs::read_dir(dir)
        .map(|it| {
            it.filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| !hidden(p))
                .map(|p| {
                    let is_dir = p.is_dir();
                    (p, is_dir)
                })
                .filter(|(p, is_dir)| *is_dir || shown_file(p))
                .collect()
        })
        .unwrap_or_default();
    entries.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| name(&a.0).to_lowercase().cmp(&name(&b.0).to_lowercase()))
    });
    entries
}

/// Audio and SFZ files under `root` whose name contains every word of `query`.
fn search(root: &Path, query: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut seen = 0;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(it) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in it.filter_map(Result::ok) {
            let p = e.path();
            seen += 1;
            if seen > SEARCH_LIMIT || found.len() >= RESULT_LIMIT {
                return found;
            }
            if hidden(&p) {
                continue;
            }
            if p.is_dir() {
                stack.push(p);
            } else if shown_file(&p) && matches(&name(&p), query) {
                found.push(p);
            }
        }
    }
    found.sort();
    found
}

/// Whether every word of `query` (lower case) appears in `text`.
fn matches(text: &str, query: &str) -> bool {
    let text = text.to_lowercase();
    query.split_whitespace().all(|w| text.contains(w))
}

fn shown_file(p: &Path) -> bool {
    is_audio_file(p) || is_sfz(p)
}

/// Whether `p` is an SFZ instrument file.
pub fn is_sfz(p: &Path) -> bool {
    p.extension()
        .is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case("sfz"))
}

fn hidden(p: &Path) -> bool {
    p.file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with('.'))
}

fn name(p: &Path) -> String {
    p.file_name().map_or_else(
        || p.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_finds_audio_by_every_word_in_sub_folders() {
        let dir = std::env::temp_dir().join(format!("musiton-browser-{}", std::process::id()));
        let deep = dir.join("Drums").join("Kicks");
        std::fs::create_dir_all(&deep).unwrap();
        for f in [
            "Kick Hard.wav",
            "Kick Soft.flac",
            "notes.txt",
            ".hidden.wav",
        ] {
            std::fs::write(deep.join(f), b"").unwrap();
        }
        std::fs::write(dir.join("Piano.sfz"), b"").unwrap();
        let names = |v: Vec<PathBuf>| v.iter().map(|p| name(p)).collect::<Vec<_>>();
        assert_eq!(
            names(search(&dir, "kick")),
            ["Kick Hard.wav", "Kick Soft.flac"]
        );
        assert_eq!(names(search(&dir, "soft kick")), ["Kick Soft.flac"]);
        assert_eq!(names(search(&dir, "piano")), ["Piano.sfz"]);
        assert!(search(&dir, "notes").is_empty());
        // Folders first, then files; text files and hidden files are left out.
        let top = list(&dir);
        assert_eq!(top.len(), 2);
        assert!(top[0].1 && !top[1].1);
        assert_eq!(list(&deep).len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn presets_become_device_settings() {
        let slot = builtin_slot("polysynth", &[(3, 0.5)]);
        let DeviceKind::Builtin {
            type_id, params, ..
        } = slot.kind
        else {
            panic!("not built-in");
        };
        assert_eq!(type_id, "polysynth");
        assert_eq!(params, vec![(3, 0.5)]);
    }
}
