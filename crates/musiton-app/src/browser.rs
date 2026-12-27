//! Browser panel: categories on the left (sounds, instruments, MIDI effects, effects,
//! plugins, sample libraries, the song's folder and the user's own folders), their contents
//! as a folder tree on the right, a search over the shown category, the tempo, key or note
//! of each sample, a search for similar sounds, preview on click and drag and drop onto
//! tracks.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use eframe::egui;
use musiton_app::sample_index::{self, SampleIndex};
use musiton_io::file::is_audio_file;
use musiton_project::{DeviceKind, DeviceSlot};
use musiton_ui::device_panel::{DeviceType, PluginChoice};
use musiton_ui::{DeviceDrop, DeviceRole};

/// Most files a search looks at (keeps typing responsive in huge folders).
pub const SEARCH_LIMIT: usize = 20_000;
/// Most results a search shows.
const RESULT_LIMIT: usize = 300;
/// Width kept free for the scroll bar right of the files.
const SCROLL_BAR: f32 = 10.0;
/// Most sounds a search for similar ones shows.
const SIMILAR_LIMIT: usize = 50;
/// Time between two updates of the similar sounds while files are still being heard.
const RANK_EVERY: Duration = Duration::from_millis(700);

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
    /// Sounds other apps sent.
    Received,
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
    /// Folder of the sounds other apps sent.
    pub received: Option<PathBuf>,
    /// The user's folders.
    pub places: &'a [PathBuf],
    /// Folder of all genres' sound packs.
    pub all_sounds: Option<PathBuf>,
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
    /// Shown instead of the folders: sounds like one of them.
    similar: Option<Similar>,
}

/// A search for sounds like another one.
struct Similar {
    to: PathBuf,
    /// Look through the downloaded libraries too.
    library: bool,
    /// The files to compare, collected on a thread of its own; `false` = there are more.
    collecting: Option<mpsc::Receiver<(Vec<PathBuf>, bool)>>,
    files: Vec<PathBuf>,
    all: bool,
    /// The nearest files so far, made from the results known at this revision.
    nearest: Vec<PathBuf>,
    revision: Option<u64>,
    ranked: Instant,
    /// Files compared, counted at this revision.
    compared: (Option<u64>, usize),
}

impl Similar {
    fn new(to: PathBuf, library: bool, input: &BrowserInput) -> Self {
        let mut folders: Vec<PathBuf> = input.all_sounds.iter().cloned().collect();
        folders.extend(input.places.iter().cloned());
        folders.extend(song_sounds(input.project.as_deref()));
        folders.extend(input.received.clone());
        if library {
            folders.extend(input.library.clone());
        }
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(sample_index::audio_files(&folders, SEARCH_LIMIT));
        });
        Self {
            to,
            library,
            collecting: Some(rx),
            files: Vec::new(),
            all: true,
            nearest: Vec::new(),
            revision: None,
            ranked: Instant::now(),
            compared: (None, 0),
        }
    }

    /// Takes in new results; returns how many files were compared.
    fn update(&mut self, samples: &mut SampleIndex) -> usize {
        let Some(to) = samples.look(&self.to) else {
            return 0;
        };
        if let Some(done) = self.collecting.as_ref().map(mpsc::Receiver::try_recv) {
            match done {
                Ok((files, all)) => {
                    samples.listen_to(&files);
                    (self.files, self.all, self.collecting) = (files, all, None);
                    self.compared.0 = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => self.collecting = None,
            }
        }
        let now = Some(samples.revision());
        if self.compared.0 != now {
            let heard = self.files.iter().filter(|f| samples.known(f).is_some());
            self.compared = (now, heard.count());
        }
        let compared = self.compared.1;
        // Not on every result (the list would jump about all the time), but after the last.
        let due = compared == self.files.len() || self.ranked.elapsed() > RANK_EVERY;
        if due && !self.files.is_empty() && self.revision != now {
            let known = self
                .files
                .iter()
                .filter(|f| **f != self.to)
                .filter_map(|f| {
                    let heard = samples.known(f)?.as_deref()?;
                    Some((f, heard))
                });
            self.nearest = sample_index::rank(&to, known, SIMILAR_LIMIT)
                .into_iter()
                .map(|(f, _)| f)
                .collect();
            self.revision = now;
            self.ranked = Instant::now();
        }
        compared
    }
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
    pub fn show_sounds(&mut self, samples: &mut SampleIndex) {
        self.category = Category::Sounds;
        self.close_similar(samples);
        self.refresh();
    }

    /// Shows the received sounds after one more came.
    pub fn show_received(&mut self, samples: &mut SampleIndex) {
        self.category = Category::Received;
        self.search.clear();
        self.close_similar(samples);
        self.refresh();
    }

    /// Forgets the folder listings so they are read again.
    pub fn refresh(&mut self) {
        self.listings.clear();
        self.found = None;
    }

    /// Draws the panel.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        input: &BrowserInput,
        samples: &mut SampleIndex,
    ) -> Option<BrowserAction> {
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
                samples.stop_search();
                samples.refresh();
                if let Some(s) = self.similar.take() {
                    self.similar = Some(Similar::new(s.to, s.library, input));
                }
            }
        });
        let search = ui.add(
            egui::TextEdit::singleline(&mut self.search)
                .hint_text("Search")
                .desired_width(f32::INFINITY),
        );
        if search.changed() {
            self.found = None;
            self.close_similar(samples);
        }
        ui.separator();
        let full = ui.available_rect_before_wrap();
        let cat_width = 92.0_f32.min(full.width() * 0.4);
        let left = egui::Rect::from_min_size(full.min, egui::vec2(cat_width, full.height()));
        let right = egui::Rect::from_min_max(egui::pos2(left.right() + 6.0, full.top()), full.max);
        ui.allocate_rect(full, egui::Sense::hover());
        let mut left_ui = ui.new_child(egui::UiBuilder::new().max_rect(left));
        let before = self.category.clone();
        if let Some(a) = self.categories(&mut left_ui, input) {
            action = Some(a);
        }
        if self.category != before {
            self.close_similar(samples);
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
                let a = if self.similar.is_some() {
                    self.similar_ui(ui, input, samples)
                } else {
                    self.content(ui, input, samples)
                };
                if let Some(a) = a {
                    action = Some(a);
                }
            });
        action
    }

    fn close_similar(&mut self, samples: &mut SampleIndex) {
        if self.similar.take().is_some() {
            samples.stop_search();
        }
    }

    /// The sounds like the one a search was started from.
    fn similar_ui(
        &mut self,
        ui: &mut egui::Ui,
        input: &BrowserInput,
        samples: &mut SampleIndex,
    ) -> Option<BrowserAction> {
        let back = ui.button("Back").on_hover_text("Back to the folders");
        if back.clicked() {
            self.close_similar(samples);
            return None;
        }
        let similar = self.similar.as_mut()?;
        ui.add(egui::Label::new(format!("Sounds like {}", name(&similar.to))).truncate());
        let mut library = similar.library;
        ui.checkbox(&mut library, "Include libraries")
            .on_hover_text("Also look through the downloaded sample libraries (takes longer)");
        if library != similar.library {
            let to = similar.to.clone();
            samples.stop_search();
            self.similar = Some(Similar::new(to, library, input));
            return None;
        }
        let compared = similar.update(samples);
        if samples.known(&similar.to).is_some_and(Option::is_none) {
            ui.weak("This file cannot be read.");
            return None;
        }
        let total = similar.files.len();
        if similar.collecting.is_some() || compared < total {
            ui.weak(format!("Listening: {compared} of {total} files"));
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        } else if similar.nearest.is_empty() {
            ui.weak("Nothing found. Add your sample folders under Places.");
        }
        if !similar.all {
            ui.weak(format!("Only the first {SEARCH_LIMIT} files are compared."));
        }
        ui.separator();
        let mut action = None;
        for f in similar.nearest.clone() {
            if let Some(a) = self.file(ui, &f, input, samples) {
                action = Some(a);
            }
        }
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
        // Only once something came.
        if input.received.as_ref().is_some_and(|d| d.is_dir()) {
            pick(
                ui,
                Category::Received,
                "Received",
                "Sounds that other apps sent to Musiton (\"Send to Musiton\")",
            );
        }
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

    fn content(
        &mut self,
        ui: &mut egui::Ui,
        input: &BrowserInput,
        samples: &mut SampleIndex,
    ) -> Option<BrowserAction> {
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
                    Some(dir) => self.folder(ui, &dir, &query, input, samples),
                    None => {
                        ui.weak("Musiton makes one-shot sounds (kick, snare, 808 …) for the song's genre.");
                        ui.button("Make sounds")
                            .clicked()
                            .then_some(BrowserAction::MakeSounds)
                    }
                }
            }
            Category::Library => match input.library.clone().filter(|d| d.is_dir()) {
                Some(dir) => self.folder(ui, &dir, &query, input, samples),
                None => {
                    ui.weak("No sample library yet. Options → Sound library downloads free ones.");
                    None
                }
            },
            Category::Project => match input.project.clone() {
                Some(dir) => self.song_folder(ui, &dir, &query, input, samples),
                None => {
                    ui.weak("Save the song to see its folder here.");
                    None
                }
            },
            Category::Received => {
                let dir = input.received.clone()?;
                self.folder(ui, &dir, &query, input, samples)
            }
            Category::Place(i) => match input.places.get(i).cloned() {
                Some(dir) => self.folder(ui, &dir, &query, input, samples),
                None => None,
            },
        }
    }

    /// A folder as a tree, or the files matching `query` under it.
    fn folder(
        &mut self,
        ui: &mut egui::Ui,
        root: &Path,
        query: &str,
        input: &BrowserInput,
        samples: &mut SampleIndex,
    ) -> Option<BrowserAction> {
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
                if let Some(a) = self.file(ui, f, input, samples) {
                    action = Some(a);
                }
            }
            if files.len() == RESULT_LIMIT {
                ui.weak("More found: type more letters.");
            }
            return action;
        }
        self.tree(ui, root, input, samples)
    }

    /// "This song": only the song's own sound folders (`audio/`, `samples/`), not the rest
    /// of the folder the song file happens to be in (a song saved in Downloads would
    /// otherwise list everything there).
    fn song_folder(
        &mut self,
        ui: &mut egui::Ui,
        dir: &Path,
        query: &str,
        input: &BrowserInput,
        samples: &mut SampleIndex,
    ) -> Option<BrowserAction> {
        let roots: Vec<PathBuf> = song_sounds(Some(dir)).collect();
        if roots.is_empty() {
            ui.weak("No audio in this song yet. Recordings and imported files appear here.");
            return None;
        }
        let single = roots.len() == 1;
        let mut action = None;
        for root in roots {
            let r = if single {
                self.folder(ui, &root, query, input, samples)
            } else {
                egui::CollapsingHeader::new(name(&root))
                    .id_salt(("song-dir", &root))
                    .default_open(true)
                    .show(ui, |ui| self.folder(ui, &root, query, input, samples))
                    .body_returned
                    .flatten()
            };
            if r.is_some() {
                action = r;
            }
        }
        action
    }

    fn tree(
        &mut self,
        ui: &mut egui::Ui,
        dir: &Path,
        input: &BrowserInput,
        samples: &mut SampleIndex,
    ) -> Option<BrowserAction> {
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
                        if let Some(a) = self.tree(ui, &path, input, samples) {
                            action = Some(a);
                        }
                    });
            } else if let Some(a) = self.file(ui, &path, input, samples) {
                action = Some(a);
            }
        }
        action
    }

    /// A file row with its tempo and key or its note: click to select (and preview),
    /// double-click to add, drag onto a track, right-click to find similar sounds.
    fn file(
        &mut self,
        ui: &mut egui::Ui,
        path: &Path,
        input: &BrowserInput,
        samples: &mut SampleIndex,
    ) -> Option<BrowserAction> {
        let selected = self.selected.as_deref() == Some(path);
        let sfz = is_sfz(path);
        let heard = samples.known(path).and_then(Clone::clone);
        let label = heard.as_deref().map(sample_index::label);
        let label = label.filter(|l| !l.is_empty()).map(|l| {
            let font = egui::TextStyle::Small.resolve(ui.style());
            let color = ui.visuals().weak_text_color();
            ui.painter().layout_no_wrap(l, font, color)
        });
        let full = ui.available_rect_before_wrap();
        // Room for the label and the scroll bar next to it.
        let taken = label.as_ref().map_or(0.0, |l| l.size().x + 6.0) + SCROLL_BAR;
        let button = egui::Button::selectable(selected, name(path)).truncate();
        let r = ui
            .scope(|ui| {
                ui.set_max_width((full.width() - taken).max(40.0));
                drag_row(ui, button, &name(path), || path.to_path_buf())
            })
            .inner;
        if let Some(l) = label {
            let left = (full.right() - SCROLL_BAR - l.size().x).max(r.rect.right() + 4.0);
            let at = egui::pos2(left, r.rect.center().y - l.size().y / 2.0);
            ui.painter().galley(at, l, ui.visuals().weak_text_color());
        }
        if !sfz && ui.is_rect_visible(r.rect) {
            samples.look(path);
        }
        let tip = if sfz {
            "SFZ instrument: drag onto an instrument track, or double-click".to_owned()
        } else {
            let what = heard.as_deref().map(sample_index::describe);
            let what = what.filter(|w| !w.is_empty()).map(|w| w + "\n");
            what.unwrap_or_default()
                + "Click to hear it · drag into a track · double-click to add it · \
                   right-click for similar sounds"
        };
        let r = r.on_hover_text(tip);
        if !sfz {
            r.context_menu(|ui| {
                if ui
                    .button("Find similar sounds")
                    .on_hover_text("Search Musiton's sounds and your folders for sounds like this")
                    .clicked()
                {
                    samples.stop_search();
                    let library = self.similar.as_ref().is_some_and(|s| s.library);
                    self.similar = Some(Similar::new(path.to_path_buf(), library, input));
                    ui.close();
                }
            });
        }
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
            plugin_preset: None,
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
        .filter(|p| {
            matches(&p.label, query)
                || matches(&p.vendor, query)
                || p.presets.iter().any(|(n, _)| matches(n, query))
        })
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
                    let drop = |preset: Option<&'static str>| DeviceDrop {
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
                        name: preset.unwrap_or(&p.label).to_owned(),
                        plugin_preset: preset,
                    };
                    if let Some(a) = device_row(ui, ("plugin", &p.label), &p.label, drop(None)) {
                        action = Some(a);
                    }
                    ui.indent(("plugin-presets", &p.label), |ui| {
                        for &(name, about) in &p.presets {
                            let key = ("plugin-preset", &p.label, name);
                            let row = ui.scope(|ui| device_row(ui, key, name, drop(Some(name))));
                            row.response.on_hover_text(about);
                            action = row.inner.or(action.take());
                        }
                    });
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
    let text = egui::Label::new(label).truncate().selectable(false);
    let r = ui
        .push_id(("browser-device", key), |ui| {
            drag_row(ui, text, label, || drop.clone())
        })
        .inner
        .on_hover_text("Drag onto a track, or double-click to put it on the selected track");
    r.double_clicked().then_some(BrowserAction::AddDevice(drop))
}

/// A row that can be clicked, double-clicked and dragged with `payload`. (egui's own drag
/// source lies on top of what it contains and takes its clicks.)
fn drag_row<P: std::any::Any + Send + Sync>(
    ui: &mut egui::Ui,
    row: impl egui::Widget,
    label: &str,
    payload: impl FnOnce() -> P,
) -> egui::Response {
    let r = ui.add(row).interact(egui::Sense::click_and_drag());
    if r.drag_started() {
        egui::DragAndDrop::set_payload(ui.ctx(), payload());
    }
    if let Some(at) = r.interact_pointer_pos().filter(|_| r.dragged()) {
        egui::Area::new(r.id.with("dragged"))
            .order(egui::Order::Tooltip)
            .interactable(false)
            .fixed_pos(at + egui::vec2(12.0, 4.0))
            .show(ui.ctx(), |ui| ui.label(label));
    }
    r
}

/// A built-in device with preset `values`.
fn builtin_slot(type_id: &str, values: &[(u64, f32)]) -> DeviceSlot {
    let mut slot = DeviceSlot::builtin(musiton_core::ids::DeviceId(0), type_id);
    if let DeviceKind::Builtin { params, .. } = &mut slot.kind {
        *params = values.to_vec();
    }
    slot
}

/// Subfolders of a song folder that hold its sounds.
const SONG_SOUND_FOLDERS: [&str; 2] = ["audio", "samples"];

/// The folders with the sounds of the song in `dir`.
pub fn song_sounds(dir: Option<&Path>) -> impl Iterator<Item = PathBuf> + '_ {
    dir.into_iter()
        .flat_map(|d| SONG_SOUND_FOLDERS.map(|f| d.join(f)))
        .filter(|d| d.is_dir())
}

/// Sub-folders first, then audio and SFZ files, each sorted by name; hidden ones left out.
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

    #[test]
    fn rows_show_what_was_heard_and_only_visible_ones_are_listened_to() {
        let dir = std::env::temp_dir().join(format!("musiton-rows-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..200 {
            // Not audio, but the tempo in the first name needs none.
            std::fs::write(dir.join(format!("Loop {i:03}.wav")), b"").unwrap();
        }
        let wave = (0..24_000)
            .map(|i| (std::f32::consts::TAU * 440.0 * i as f32 / 48_000.0).sin() * 0.5)
            .collect();
        let audio = musiton_core::audio::AudioData {
            sample_rate: 48_000,
            channels: vec![wave],
        };
        let long = "A tone with a very long name that does not fit into the narrow panel.wav";
        musiton_io::file::write_wav(&audio, &dir.join(long)).unwrap();
        // Another tone, below everything that is visible.
        musiton_io::file::write_wav(&audio, &dir.join("Tone Z.wav")).unwrap();
        let mut samples = SampleIndex::new(None);
        let mut browser = Browser::new();
        browser.category = Category::Place(0);
        let places = [dir.clone()];
        let input = BrowserInput {
            instruments: &[],
            effects: &[],
            midi_effects: &[],
            plugins: &[],
            sounds: None,
            library: None,
            project: None,
            received: None,
            places: &places,
            all_sounds: None,
        };
        let ctx = egui::Context::default();
        let mut texts = Vec::new();
        let start = Instant::now();
        let raw = |events| egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(300.0, 400.0),
            )),
            events,
            ..egui::RawInput::default()
        };
        loop {
            let mut out = ctx.run_ui(raw(vec![]), |ui| {
                egui::CentralPanel::default_margins().show(ui, |ui| {
                    browser.ui(ui, &input, &mut samples);
                });
            });
            out.textures_delta.clear();
            texts.clear();
            for s in &out.shapes {
                if let egui::Shape::Text(t) = &s.shape {
                    texts.push((t.galley.text().to_owned(), t.visual_bounding_rect()));
                }
            }
            let idle = !samples.poll(false, false) && samples.revision() > 0;
            if idle && texts.iter().any(|(t, _)| t == "A4") {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(60), "{texts:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
        let note = texts.iter().find(|(t, _)| t == "A4").unwrap().1;
        assert!(note.right() <= 300.0, "{note:?}");
        assert!(samples.known(&dir.join("Loop 000.wav")).is_some());
        assert!(samples.known(&dir.join("Loop 199.wav")).is_none());
        assert!(samples.revision() < 60, "{}", samples.revision());

        // A click plays the file, a second one adds it, a drag carries it.
        let row = texts.iter().find(|(t, _)| t.starts_with("A tone"));
        let at = row.unwrap().1.center();
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut seen = Vec::new();
        let mut dragged = false;
        let away = at + egui::vec2(60.0, 40.0);
        for events in [
            vec![egui::Event::PointerMoved(at)],
            vec![button(at, true)],
            vec![button(at, false)],
            vec![button(at, true)],
            vec![button(at, false)],
            vec![button(at, true)],
            vec![egui::Event::PointerMoved(away)],
            vec![egui::Event::PointerMoved(away)],
        ] {
            let mut out = ctx.run_ui(raw(events), |ui| {
                egui::CentralPanel::default_margins().show(ui, |ui| {
                    seen.extend(browser.ui(ui, &input, &mut samples));
                });
            });
            out.textures_delta.clear();
            dragged |=
                egui::DragAndDrop::payload::<PathBuf>(&ctx).is_some_and(|p| p.ends_with(long));
        }
        assert!(matches!(&seen[0], BrowserAction::Preview(p) if p.ends_with(long)));
        assert!(matches!(&seen[1], BrowserAction::Import(p) if p.ends_with(long)));
        assert!(dragged);

        // Similar sounds: the search compares every file and leaves the sound itself out.
        let mut similar = Similar::new(dir.join(long), false, &input);
        let start = Instant::now();
        while similar.update(&mut samples) < 202 {
            samples.poll(false, false);
            assert!(start.elapsed() < Duration::from_secs(60));
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(similar.nearest, [dir.join("Tone Z.wav")]);
        assert!(similar.all);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
