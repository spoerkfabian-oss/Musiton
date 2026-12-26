//! The MusiRaw window: transport, key and style, sounds with big controls, the chord bar,
//! sections with their chords, and the song order.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, RichText};
use musiton_app::assets::AssetStore;
use musiton_app::{engine_graph, export};
use musiton_core::{frame_mark, profile, zone, Tick, PPQ};
use musiton_engine::nodes::MIDI_TRACK_LIVE;
use musiton_engine::{EngineCommand, EngineHandle};
use musiton_io::audio::{self, AudioOutput, OutputRequest};
use musiton_project::Project;

use crate::build;
use crate::chords::{key_chords, uses_sharps, Chord, Quality, NAMES};
use crate::song::{RawSong, Section, Slot, Style, CHORD_SOUNDS, DRUM_KITS, EXTENSION, SUB_SOUNDS};

/// Most undo steps kept.
const UNDO_STEPS: usize = 200;
/// How long a clicked chord sounds.
const PREVIEW: Duration = Duration::from_millis(700);
/// Section names offered by "+ Section".
const SECTION_NAMES: [&str; 6] = ["Intro", "Part", "Chorus", "Build", "Break", "Outro"];

/// The MusiRaw application.
pub struct App {
    song: RawSong,
    path: Option<PathBuf>,
    saved: RawSong,
    undo: Vec<RawSong>,
    redo: Vec<RawSong>,
    /// (what changed, when): changes of the same thing within a moment are one undo step.
    last_edit: Option<(&'static str, Instant)>,
    project: Project,
    built_for: Option<RawSong>,
    assets: AssetStore,
    audio: Option<(AudioOutput, EngineHandle)>,
    audio_error: Option<String>,
    section: usize,
    slot: Option<usize>,
    chord_beats: u32,
    record: bool,
    all_chords: bool,
    preview_off: Vec<(Instant, Vec<u8>)>,
    export: Option<export::ExportTask>,
    status: String,
    title: String,
    /// The recording the UI thread is registered for (see `profile::sync_thread`).
    profiled: u64,
}

/// Colour of a chord block.
fn quality_color(q: Quality) -> Color32 {
    match q {
        Quality::Maj9 => Color32::from_rgb(90, 160, 90),
        Quality::Min9 => Color32::from_rgb(80, 110, 170),
        Quality::Dom9 => Color32::from_rgb(190, 120, 60),
        Quality::Sus2 => Color32::from_rgb(150, 100, 170),
        Quality::Open => Color32::from_rgb(70, 150, 150),
        Quality::Add9 => Color32::from_rgb(150, 150, 70),
    }
}

impl App {
    /// The window, with the song at `open` (or the default song).
    pub fn new(open: Option<PathBuf>) -> Self {
        let (song, path, status) = match open {
            Some(p) => match RawSong::load(&p) {
                Ok(s) => (s, Some(p), String::new()),
                Err(e) => (
                    RawSong::default(),
                    None,
                    format!("Could not open the song: {e}"),
                ),
            },
            None => (RawSong::default(), None, String::new()),
        };
        let mut app = Self {
            saved: song.clone(),
            project: build::project(&song),
            song,
            path,
            undo: Vec::new(),
            redo: Vec::new(),
            last_edit: None,
            built_for: None,
            assets: AssetStore::default(),
            audio: None,
            audio_error: None,
            section: 0,
            slot: None,
            chord_beats: 4,
            record: false,
            all_chords: false,
            preview_off: Vec::new(),
            export: None,
            status,
            title: String::new(),
            profiled: 0,
        };
        app.start_audio();
        app
    }

    fn start_audio(&mut self) {
        let request = OutputRequest {
            device_id: None,
            sample_rate: None,
            buffer_size: Some(256),
        };
        match audio::start_output(&request) {
            Ok(out) => {
                musiton_app::power::raise_sound_threads();
                self.audio = Some(out);
                self.built_for = None;
            }
            Err(e) => self.audio_error = Some(e.to_string()),
        }
    }

    /// Changes the song as one undo step (`what` joins quick repeats, e.g. a drag).
    fn edit(&mut self, what: &'static str, f: impl FnOnce(&mut RawSong)) {
        let now = Instant::now();
        let joins = self
            .last_edit
            .is_some_and(|(w, at)| w == what && now - at < Duration::from_millis(800));
        let before = self.song.clone();
        f(&mut self.song);
        if self.song == before {
            return;
        }
        if !joins {
            self.undo.push(before);
            if self.undo.len() > UNDO_STEPS {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.last_edit = Some((what, now));
    }

    fn undo(&mut self) {
        if let Some(prev) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.song, prev));
            self.last_edit = None;
            self.fix_selection();
        }
    }

    fn redo(&mut self) {
        if let Some(next) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.song, next));
            self.last_edit = None;
            self.fix_selection();
        }
    }

    fn fix_selection(&mut self) {
        self.section = self.section.min(self.song.sections.len().saturating_sub(1));
        let n = self
            .song
            .sections
            .get(self.section)
            .map_or(0, |s| s.chords.len());
        self.slot = self.slot.filter(|&k| k < n);
    }

    // ---- engine -------------------------------------------------------------------------

    /// Rebuilds the sound when the song changed (the running song cross-fades).
    fn sync_engine(&mut self) {
        if self.built_for.as_ref() == Some(&self.song) {
            return;
        }
        self.project = build::project(&self.song);
        self.built_for = Some(self.song.clone());
        let Some((_, engine)) = &mut self.audio else {
            return;
        };
        let built = engine_graph::build(
            &self.project,
            &self.assets,
            &engine_graph::PluginNodes::default(),
            engine.sample_rate(),
            engine.max_block(),
            0,
        );
        match built {
            Ok(built) => {
                engine.send(EngineCommand::SetTempoMap(Box::new(
                    self.project.tempo.clone(),
                )));
                engine.send(EngineCommand::SetMeter(Box::new(self.project.meter())));
                engine.send(EngineCommand::SetKeys(Box::new(self.project.keys.clone())));
                engine.send(EngineCommand::SetLoop(None));
                let live = self
                    .project
                    .tracks
                    .first()
                    .and_then(|t| built.info.midi_node(t.id));
                engine.send(EngineCommand::SwapGraph(Box::new(built.graph)));
                // Clicked chords sound on the chord track.
                if let Some(node) = live {
                    engine.send(EngineCommand::SetParam {
                        node,
                        id: MIDI_TRACK_LIVE,
                        val: 1.0,
                    });
                }
            }
            Err(e) => self.status = format!("Could not build the sound: {e}"),
        }
    }

    /// Song position in beats and whether it plays.
    fn position(&self) -> (f64, bool) {
        match &self.audio {
            Some((_, e)) => {
                let sr = f64::from(e.sample_rate());
                let tick = self
                    .project
                    .tempo
                    .sample_to_tick(e.shared().playhead() as f64, sr);
                (tick / PPQ as f64, e.shared().playing())
            }
            None => (0.0, false),
        }
    }

    fn send(&mut self, cmd: EngineCommand) {
        if let Some((_, e)) = &mut self.audio {
            e.send(cmd);
        }
    }

    /// Starts playing at beat `beat`.
    fn play_from(&mut self, beat: u32) {
        self.sync_engine();
        let Some((_, e)) = &self.audio else {
            self.status = "No audio output.".into();
            return;
        };
        let sr = f64::from(e.sample_rate());
        let pos = self
            .project
            .tempo
            .tick_to_sample(f64::from(beat) * PPQ as f64, sr)
            .round() as u64;
        self.send(EngineCommand::Locate(musiton_core::SamplePos(pos)));
        self.send(EngineCommand::Play);
    }

    fn stop(&mut self) {
        self.send(EngineCommand::Stop);
    }

    /// Plays `chord` once (on the chord track).
    fn preview(&mut self, chord: Chord) {
        let keys = chord.voicing();
        for &key in &keys {
            let vel = f32::from(musiton_app::templates::chord_velocity(key)) / 127.0;
            self.send(EngineCommand::PreviewNote { on: true, key, vel });
        }
        self.preview_off.push((Instant::now() + PREVIEW, keys));
    }

    fn end_previews(&mut self) {
        let now = Instant::now();
        let (due, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut self.preview_off)
            .into_iter()
            .partition(|(at, _)| *at <= now);
        self.preview_off = keep;
        for key in due.into_iter().flat_map(|(_, k)| k) {
            self.send(EngineCommand::PreviewNote {
                on: false,
                key,
                vel: 0.0,
            });
        }
    }

    // ---- chords -------------------------------------------------------------------------

    /// A chord was clicked: while recording it goes where the song plays, else it
    /// replaces the selected chord or is added to the section.
    fn chord_clicked(&mut self, chord: Chord) {
        self.preview(chord);
        let (beat, playing) = self.position();
        if self.record && playing {
            if let Some((i, k)) = self.slot_at(beat) {
                self.edit("record", |s| {
                    if let Some(slot) = s.sections.get_mut(i).and_then(|x| x.chords.get_mut(k)) {
                        slot.chord = chord;
                    }
                });
                self.section = i;
                self.slot = Some(k);
            }
            return;
        }
        let (i, beats) = (self.section, self.chord_beats);
        match self.slot {
            Some(k) => self.edit("replace", |s| {
                if let Some(slot) = s.sections.get_mut(i).and_then(|x| x.chords.get_mut(k)) {
                    slot.chord = chord;
                }
            }),
            None => {
                if self.song.sections.is_empty() {
                    self.edit("section", |s| {
                        s.sections.push(Section {
                            name: "Part".into(),
                            chords: Vec::new(),
                            drums: true,
                        });
                        s.order.push(0);
                    });
                }
                self.edit("add", |s| {
                    if let Some(x) = s.sections.get_mut(i) {
                        x.chords.push(Slot { chord, beats });
                    }
                });
            }
        }
    }

    /// The section and chord that sound at `beat`.
    fn slot_at(&self, beat: f64) -> Option<(usize, usize)> {
        for (i, start) in self.song.timeline() {
            let section = &self.song.sections[i];
            let mut at = f64::from(start);
            for (k, slot) in section.chords.iter().enumerate() {
                if beat >= at && beat < at + f64::from(slot.beats) {
                    return Some((i, k));
                }
                at += f64::from(slot.beats);
            }
        }
        None
    }

    // ---- files --------------------------------------------------------------------------

    fn file_dialog(&self) -> rfd::FileDialog {
        rfd::FileDialog::new().add_filter("MusiRaw song", &[EXTENSION])
    }

    fn open(&mut self) {
        let Some(path) = self.file_dialog().pick_file() else {
            return;
        };
        match RawSong::load(&path) {
            Ok(song) => {
                self.undo.clear();
                self.redo.clear();
                self.saved = song.clone();
                self.song = song;
                self.path = Some(path);
                self.section = 0;
                self.slot = None;
                self.status.clear();
            }
            Err(e) => self.status = format!("Could not open the song: {e}"),
        }
    }

    /// Saves the song and, next to it, the same song for Musiton. Returns the Musiton file.
    fn save(&mut self, ask: bool) -> Option<PathBuf> {
        if ask || self.path.is_none() {
            let path = self
                .file_dialog()
                .set_file_name(format!("Raw song.{EXTENSION}"))
                .save_file()?;
            self.path = Some(path.with_extension(EXTENSION));
        }
        let path = self.path.clone()?;
        let musiton = path.with_extension(musiton_project::EXTENSION);
        let result = self.song.save(&path).and_then(|()| {
            self.sync_engine();
            musiton_project::save(&self.project, &musiton).map_err(anyhow::Error::from)
        });
        match result {
            Ok(()) => {
                self.saved = self.song.clone();
                self.status = format!("Saved {} (and the Musiton song next to it)", path.display());
                Some(musiton)
            }
            Err(e) => {
                self.status = format!("Saving failed: {e}");
                None
            }
        }
    }

    /// Saves and opens the song in Musiton (installed next to MusiRaw).
    fn open_in_musiton(&mut self) {
        let Some(file) = self.save(false) else {
            return;
        };
        let exe = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .map(|d| d.join(format!("musiton{}", std::env::consts::EXE_SUFFIX)));
        match exe.filter(|e| e.exists()) {
            Some(exe) => match std::process::Command::new(exe).arg(&file).spawn() {
                Ok(_) => self.status = "Opened in Musiton.".into(),
                Err(e) => self.status = format!("Could not start Musiton: {e}"),
            },
            None => {
                self.status = format!("Saved; open {} in Musiton.", file.display());
            }
        }
    }

    fn export_wav(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("WAV audio", &["wav"])
            .set_file_name("Raw song.wav")
            .save_file()
        else {
            return;
        };
        self.sync_engine();
        let end = Tick(i64::from(self.song.beats()) * PPQ);
        let job = export::ExportJob {
            range: (Tick(0), end),
            tail_secs: 3.0,
            options: musiton_io::export::ExportOptions {
                format: musiton_io::export::ExportFormat::Wav24,
                normalize: true,
                dither: false,
            },
            stems: false,
            realtime: false,
            path,
        };
        let name = self
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map_or_else(|| "Raw song".into(), |s| s.to_string_lossy().into_owned());
        self.export = Some(export::start(
            job,
            self.project.clone(),
            self.assets.clone(),
            engine_graph::PluginNodes::default(),
            name,
        ));
    }

    // ---- interface ----------------------------------------------------------------------

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        let (beat, playing) = self.position();
        ui.horizontal(|ui| {
            if ui.button("New").clicked() {
                self.edit("new", |s| *s = RawSong::default());
                self.path = None;
                self.section = 0;
                self.slot = None;
            }
            if ui.button("Open…").clicked() {
                self.open();
            }
            if ui.button("Save").clicked() {
                self.save(false);
            }
            if ui.button("Save as…").clicked() {
                self.save(true);
            }
            if ui.button("Export WAV…").clicked() {
                self.export_wav();
            }
            if ui
                .button("Open in Musiton")
                .on_hover_text("Saves the song and opens it in Musiton for mixing and more")
                .clicked()
            {
                self.open_in_musiton();
            }
            ui.separator();
            let play = if playing { "Stop" } else { "Play" };
            if ui
                .add(
                    egui::Button::new(RichText::new(play).size(18.0)).min_size([90.0, 30.0].into()),
                )
                .on_hover_text("Space")
                .clicked()
            {
                if playing {
                    self.stop();
                } else {
                    self.play_from(0);
                }
            }
            let start = self
                .song
                .timeline()
                .iter()
                .find(|(i, _)| *i == self.section)
                .map(|(_, s)| *s);
            if let Some(start) = start {
                if ui
                    .button("Play section")
                    .on_hover_text("Play from the selected section")
                    .clicked()
                {
                    self.play_from(start);
                }
            }
            let rec = RichText::new("Record").size(16.0).color(if self.record {
                Color32::from_rgb(230, 70, 60)
            } else {
                ui.visuals().text_color()
            });
            if ui
                .add(egui::Button::new(rec).selected(self.record))
                .on_hover_text(
                    "While the song plays, a clicked chord replaces the chord that is playing",
                )
                .clicked()
            {
                self.record = !self.record;
            }
            let total = self.song.beats();
            ui.monospace(format!(
                "bar {:>3} / {}",
                (beat / 4.0).floor() as u32 + 1,
                total.div_ceil(4)
            ));
        });
    }

    fn key_row(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Key");
            let mut key = self.song.key;
            egui::ComboBox::from_id_salt("key")
                .selected_text(NAMES[usize::from(key % 12)])
                .width(60.0)
                .show_ui(ui, |ui| {
                    for (k, name) in NAMES.iter().enumerate() {
                        ui.selectable_value(&mut key, k as u8, *name);
                    }
                });
            if key != self.song.key {
                self.edit("key", |s| s.key = key);
            }
            let mut minor = self.song.minor;
            ui.selectable_value(&mut minor, false, "major");
            ui.selectable_value(&mut minor, true, "minor");
            if minor != self.song.minor {
                self.edit("mode", |s| s.minor = minor);
            }
            ui.separator();
            ui.label("Style");
            let mut style = self.song.style;
            egui::ComboBox::from_id_salt("style")
                .selected_text(style.name())
                .show_ui(ui, |ui| {
                    for st in Style::ALL {
                        ui.selectable_value(&mut style, st, st.name());
                    }
                });
            if style != self.song.style {
                self.edit("style", |s| {
                    s.style = style;
                    s.bpm = style.bpm();
                });
            }
            ui.separator();
            ui.label("Tempo");
            let mut bpm = self.song.bpm;
            ui.add(
                egui::DragValue::new(&mut bpm)
                    .range(40.0..=240.0)
                    .suffix(" BPM"),
            );
            if bpm != self.song.bpm {
                self.edit("bpm", |s| s.bpm = bpm);
            }
        });
    }

    fn sound_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let mut sounds = self.song.sounds.clone();
            ui.vertical(|ui| {
                for (label, list, value) in [
                    ("Chords", &CHORD_SOUNDS[..], &mut sounds.chords),
                    ("Sub", &SUB_SOUNDS[..], &mut sounds.sub),
                    ("Drums", &DRUM_KITS[..], &mut sounds.drums),
                ] {
                    ui.horizontal(|ui| {
                        ui.add_sized([50.0, 20.0], egui::Label::new(label));
                        for name in list {
                            if ui.selectable_label(value == name, *name).clicked() {
                                *value = (*name).to_owned();
                            }
                        }
                    });
                }
            });
            if sounds != self.song.sounds {
                self.edit("sounds", |s| s.sounds = sounds);
            }
            ui.separator();
            let mut c = self.song.controls;
            ui.spacing_mut().slider_width = 90.0;
            for (label, tip, value) in [
                ("Bright", "Brightness of the chords", &mut c.brightness),
                (
                    "Body",
                    "The saw an octave below: fuller and deeper",
                    &mut c.body,
                ),
                (
                    "Glide",
                    "How long the chords slide into each other",
                    &mut c.glide,
                ),
                (
                    "Room",
                    "Reverb: the only stereo in the Raw sound",
                    &mut c.room,
                ),
                ("Sub", "Level of the sub under the chords", &mut c.sub),
            ] {
                ui.vertical(|ui| {
                    ui.add(
                        egui::Slider::new(value, 0.0..=1.0)
                            .vertical()
                            .show_value(false),
                    )
                    .on_hover_text(tip);
                    ui.label(RichText::new(label).strong());
                });
            }
            if c != self.song.controls {
                self.edit("controls", |s| s.controls = c);
            }
            if ui
                .small_button("Reset")
                .on_hover_text("The approved Raw sound")
                .clicked()
            {
                self.edit("controls", |s| s.controls = Default::default());
            }
            ui.separator();
            let mut loud = self.song.loud;
            if ui
                .toggle_value(&mut loud, "Loud")
                .on_hover_text(
                    "A limiter on the whole song: louder, peaks stay under −0.3 dB \
                     (the export too)",
                )
                .changed()
            {
                self.edit("loudness", |s| s.loud = loud);
            }
        });
    }

    fn chord_button(&mut self, ui: &mut egui::Ui, chord: Chord, label: &str, size: [f32; 2]) {
        let sharps = uses_sharps(self.song.key, self.song.minor);
        let text = RichText::new(format!("{}\n{label}", chord.name(sharps))).size(15.0);
        let b = egui::Button::new(text)
            .min_size(size.into())
            .fill(quality_color(chord.quality).gamma_multiply(0.55));
        if ui
            .add(b)
            .on_hover_text("Click: play it and add it (or replace the selected chord)")
            .clicked()
        {
            self.chord_clicked(chord);
        }
    }

    fn chord_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.strong("Chords");
            ui.label("Length");
            for (beats, label) in [(2, "½ bar"), (4, "1 bar"), (6, "1½ bars"), (8, "2 bars")] {
                ui.selectable_value(&mut self.chord_beats, beats, label);
            }
            ui.separator();
            ui.checkbox(&mut self.all_chords, "All chords");
            ui.weak("Keys 1–9 play the first chords.");
        });
        let chords = key_chords(self.song.key, self.song.minor);
        ui.horizontal_wrapped(|ui| {
            for (n, (numeral, chord)) in chords.iter().enumerate() {
                let label = if n < 9 {
                    format!("{numeral} · {}", n + 1)
                } else {
                    (*numeral).to_owned()
                };
                self.chord_button(ui, *chord, &label, [88.0, 52.0]);
            }
        });
        if self.all_chords {
            egui::Grid::new("all-chords")
                .spacing([3.0, 3.0])
                .show(ui, |ui| {
                    for root in 0..12_u8 {
                        for q in Quality::ALL {
                            self.chord_button(ui, Chord::new(root, q), "", [70.0, 34.0]);
                        }
                        ui.end_row();
                    }
                });
        }
    }

    fn sections_panel(&mut self, ui: &mut egui::Ui) {
        let (beat, playing) = self.position();
        let now = if playing { self.slot_at(beat) } else { None };
        ui.horizontal(|ui| {
            ui.strong("Sections");
            for i in 0..self.song.sections.len() {
                let name = self.song.sections[i].name.clone();
                if ui.selectable_label(self.section == i, name).clicked() {
                    self.section = i;
                    self.slot = None;
                }
            }
            ui.menu_button("+ Section", |ui| {
                for name in SECTION_NAMES {
                    if ui.button(name).clicked() {
                        self.edit("section", |s| {
                            s.sections.push(Section {
                                name: name.into(),
                                chords: Vec::new(),
                                drums: name != "Intro" && name != "Break",
                            });
                            s.order.push(s.sections.len() - 1);
                        });
                        self.section = self.song.sections.len() - 1;
                        self.slot = None;
                        ui.close();
                    }
                }
            });
        });
        let i = self.section;
        let Some(section) = self.song.sections.get(i).cloned() else {
            ui.weak("Add a section, then click chords.");
            return;
        };
        ui.horizontal(|ui| {
            let mut name = section.name.clone();
            ui.add(egui::TextEdit::singleline(&mut name).desired_width(100.0));
            if name != section.name {
                self.edit("rename", |s| s.sections[i].name = name);
            }
            let mut drums = section.drums;
            if ui.checkbox(&mut drums, "Drums").changed() {
                self.edit("drums", |s| s.sections[i].drums = drums);
            }
            if ui.button("Copy section").clicked() {
                self.edit("section", |s| {
                    let mut copy = s.sections[i].clone();
                    copy.name = format!("{} 2", copy.name);
                    s.sections.push(copy);
                    s.order.push(s.sections.len() - 1);
                });
            }
            if ui.button("Delete section").clicked() {
                self.edit("section", |s| {
                    s.sections.remove(i);
                    s.order.retain(|&x| x != i);
                    for x in &mut s.order {
                        if *x > i {
                            *x -= 1;
                        }
                    }
                });
                self.fix_selection();
                self.slot = None;
            }
            ui.weak(format!("{} bars", section.beats().div_ceil(4)));
        });
        // The chords as blocks, as wide as they are long.
        ui.horizontal_wrapped(|ui| {
            for (k, slot) in section.chords.iter().enumerate() {
                let selected = self.slot == Some(k);
                let sounding = now == Some((i, k));
                let mut fill = quality_color(slot.chord.quality);
                if !selected && !sounding {
                    fill = fill.gamma_multiply(0.6);
                }
                let text =
                    RichText::new(slot.chord.name(uses_sharps(self.song.key, self.song.minor)))
                        .size(16.0)
                        .strong();
                let b = egui::Button::new(text)
                    .min_size([18.0 * slot.beats as f32, 48.0].into())
                    .fill(fill)
                    .stroke(if sounding {
                        egui::Stroke::new(2.0, Color32::WHITE)
                    } else {
                        egui::Stroke::NONE
                    });
                if ui.add(b).clicked() {
                    self.slot = if selected { None } else { Some(k) };
                    self.preview(slot.chord);
                }
            }
            if section.chords.is_empty() {
                ui.weak("Click chords above to add them.");
            }
        });
        if let Some(k) = self.slot.filter(|&k| k < section.chords.len()) {
            ui.horizontal(|ui| {
                ui.label("Selected chord:");
                if ui.button("<").on_hover_text("Move earlier").clicked() && k > 0 {
                    self.edit("move", |s| s.sections[i].chords.swap(k, k - 1));
                    self.slot = Some(k - 1);
                }
                if ui.button(">").on_hover_text("Move later").clicked()
                    && k + 1 < section.chords.len()
                {
                    self.edit("move", |s| s.sections[i].chords.swap(k, k + 1));
                    self.slot = Some(k + 1);
                }
                if ui.button("- beat").clicked() {
                    self.edit("length", |s| {
                        let b = &mut s.sections[i].chords[k].beats;
                        *b = b.saturating_sub(1).max(1);
                    });
                }
                if ui.button("+ beat").clicked() {
                    self.edit("length", |s| {
                        let b = &mut s.sections[i].chords[k].beats;
                        *b = (*b + 1).min(32);
                    });
                }
                ui.weak(format!("{} beats", section.chords[k].beats));
                if ui.button("Delete").on_hover_text("Delete key").clicked() {
                    self.delete_slot();
                }
                ui.weak("Click a chord above to replace it.");
            });
        }
    }

    fn delete_slot(&mut self) {
        let i = self.section;
        if let Some(k) = self.slot {
            self.edit("delete", |s| {
                if let Some(x) = s.sections.get_mut(i) {
                    if k < x.chords.len() {
                        x.chords.remove(k);
                    }
                }
            });
            self.slot = None;
        }
    }

    fn order_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.strong("Song");
            let order = self.song.order.clone();
            for (n, &i) in order.iter().enumerate() {
                let Some(section) = self.song.sections.get(i) else {
                    continue;
                };
                let resp = ui
                    .add(egui::Button::new(&section.name).selected(self.section == i))
                    .on_hover_text("Click: edit this section · right-click: move or remove");
                if resp.clicked() {
                    self.section = i;
                    self.slot = None;
                }
                resp.context_menu(|ui| {
                    if n > 0 && ui.button("Move earlier").clicked() {
                        self.edit("order", |s| s.order.swap(n, n - 1));
                        ui.close();
                    }
                    if n + 1 < order.len() && ui.button("Move later").clicked() {
                        self.edit("order", |s| s.order.swap(n, n + 1));
                        ui.close();
                    }
                    if ui.button("Remove from the song").clicked() {
                        self.edit("order", |s| {
                            s.order.remove(n);
                        });
                        ui.close();
                    }
                });
                ui.weak(">");
            }
            ui.menu_button("+", |ui| {
                for i in 0..self.song.sections.len() {
                    let name = self.song.sections[i].name.clone();
                    if ui.button(name).clicked() {
                        self.edit("order", |s| s.order.push(i));
                        ui.close();
                    }
                }
            });
            let secs = f64::from(self.song.beats()) * 60.0 / f64::from(self.song.bpm.max(1.0));
            ui.weak(format!("{}:{:02}", (secs / 60.0) as u32, secs as u32 % 60));
        });
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let chords = key_chords(self.song.key, self.song.minor);
        let (space, undo, redo, save, delete, digit) = ctx.input(|i| {
            let digit = (1..=9).find(|d| {
                let key = egui::Key::from_name(&d.to_string());
                key.is_some_and(|k| i.key_pressed(k))
            });
            (
                i.key_pressed(egui::Key::Space),
                i.modifiers.command && i.key_pressed(egui::Key::Z) && !i.modifiers.shift,
                i.modifiers.command
                    && (i.key_pressed(egui::Key::Y)
                        || (i.modifiers.shift && i.key_pressed(egui::Key::Z))),
                i.modifiers.command && i.key_pressed(egui::Key::S),
                i.key_pressed(egui::Key::Delete),
                digit.filter(|_| !i.modifiers.command),
            )
        });
        if space {
            if self.position().1 {
                self.stop();
            } else {
                self.play_from(0);
            }
        }
        if undo {
            self.undo();
        }
        if redo {
            self.redo();
        }
        if save {
            self.save(false);
        }
        if delete {
            self.delete_slot();
        }
        if let Some((_, chord)) = digit.and_then(|d| chords.get(d - 1)) {
            self.chord_clicked(*chord);
        }
    }

    fn export_progress(&mut self, ui: &mut egui::Ui) {
        let Some(task) = &self.export else {
            return;
        };
        match task.result() {
            Some(Ok(done)) => {
                self.status = format!(
                    "Exported {}",
                    done.files
                        .first()
                        .map_or(String::new(), |f| f.display().to_string())
                );
                self.export = None;
            }
            Some(Err(e)) => {
                self.status = format!("Export failed: {e}");
                self.export = None;
            }
            None => {
                let p = task.progress.load(std::sync::atomic::Ordering::Relaxed) as f32 / 1000.0;
                ui.add(
                    egui::ProgressBar::new(p)
                        .text("Exporting…")
                        .desired_width(200.0),
                );
            }
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        profile::sync_thread(&mut self.profiled, "UI");
        frame_mark!();
        zone!("UI");
        let ctx = ui.ctx().clone();
        // Commands that did not fit into the engine's queue go now (and the next frame
        // comes soon while some still wait).
        if let Some((_, e)) = &mut self.audio {
            e.flush();
            if e.backlog().0 > 0 {
                ctx.request_repaint_after(std::time::Duration::from_millis(10));
            }
        }
        self.shortcuts(&ctx);
        self.end_previews();
        egui::Panel::top("musiraw-top").show(ui, |ui| {
            ui.add_space(4.0);
            self.top_bar(ui);
            self.key_row(ui);
            ui.add_space(2.0);
        });
        egui::Panel::bottom("musiraw-status").show(ui, |ui| {
            ui.horizontal(|ui| {
                self.export_progress(ui);
                if let Some(e) = &self.audio_error {
                    ui.colored_label(Color32::from_rgb(230, 90, 80), format!("Audio: {e}"));
                }
                ui.label(&self.status);
            });
        });
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.group(|ui| self.sound_panel(ui));
                ui.add_space(6.0);
                ui.group(|ui| self.chord_bar(ui));
                ui.add_space(6.0);
                ui.group(|ui| self.sections_panel(ui));
                ui.add_space(6.0);
                ui.group(|ui| self.order_panel(ui));
            });
        });
        self.sync_engine();
        // The song stops a bar after its end (the reverb rings out).
        let (beat, playing) = self.position();
        if playing && beat >= f64::from(self.song.beats() + 4) {
            self.stop();
            // Back to the start, so the next "Play" (and the bar display) begin there.
            self.send(EngineCommand::Locate(musiton_core::SamplePos(0)));
        }
        let dirty = if self.song != self.saved { "*" } else { "" };
        let name = self
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map_or_else(|| "Untitled".into(), |s| s.to_string_lossy().into_owned());
        let title = format!("{name}{dirty} — MusiRaw");
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        if self.position().1 || !self.preview_off.is_empty() || self.export.is_some() {
            ctx.request_repaint_after(Duration::from_millis(40));
        }
    }
}
