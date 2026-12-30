//! Piano roll editor for one MIDI clip.

mod bends;
mod grooves;

use std::collections::{BTreeMap, HashSet};

use egui::{Color32, Pos2, Rect, Sense, Stroke, Ui};
use musiton_core::ids::{ClipId, TrackId};
use musiton_core::{Meter, Tick, TimeSig};
use musiton_project::{stacked, CcEvent, Clip, Edit, MidiClip, Note, Project, SHAPES};

use crate::accompany_view;
use crate::generate_panel::{GeneratePanel, Inputs};
use crate::keymap::{self, Command};
use crate::view::TimelineView;
use crate::UiAction;
use musiton_core::scale::{Scale, Snap as ScaleSnap, SongKeys, KEY_NAMES, SCALES};
use musiton_project::cc_edit;
use musiton_project::groove::{Amount, Groove};
use musiton_project::lyrics;
use musiton_project::note_edit::{self, ArpOrder};
use musiton_project::note_tools::{self, Cells, RHYTHMS};
use musiton_project::snap::Snap;

const KEYBOARD_WIDTH: f32 = 44.0;
const VELOCITY_HEIGHT: f32 = 60.0;
const KEY_HEIGHT: f32 = 12.0;
/// Height of the bar numbers above the notes.
const RULER_HEIGHT: f32 = 16.0;
/// Notes at least this wide show their name.
const NAMED_WIDTH: f32 = 26.0;
const EDGE: f32 = 6.0;
/// Ticks between the notes of a strummed chord (a 1/128 note).
const STRUM_GAP: i64 = 30;
/// Width of the note generators' column beside the notes.
const GENERATE_WIDTH: f32 = 250.0;

/// What a click with a drawing tool adds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stamp {
    Note,
    /// This many notes in thirds of the scale.
    Scale(usize),
    /// A chord of its own (index in `SHAPES`), whatever the scale.
    Shape(usize),
}

impl Stamp {
    fn label(self) -> String {
        match self {
            Stamp::Note => "Single notes".into(),
            Stamp::Scale(3) => "Scale triads".into(),
            Stamp::Scale(4) => "Scale 7ths".into(),
            Stamp::Scale(_) => "Scale 9ths".into(),
            Stamp::Shape(i) => match SHAPES.get(i).map(|(_, s)| *s) {
                Some("") | None => "Major".into(),
                Some("m") => "Minor".into(),
                Some(s) => s.to_owned(),
            },
        }
    }
}

/// Editing tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tool {
    /// Click to add notes, drag to set their length.
    #[default]
    Draw,
    /// Drag to fill every grid cell the mouse passes.
    Paint,
    /// Drag a straight line that is filled with notes of the scale.
    Line,
    /// Click to select, drag on empty space for a selection rectangle.
    Select,
    /// Drag on a note to draw how its pitch moves.
    Pitch,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum DragKind {
    Move {
        grabbed: usize,
    },
    Resize {
        grabbed: usize,
    },
    /// All selected notes longer or shorter as one phrase.
    Stretch {
        grabbed: usize,
    },
    Stroke {
        line: bool,
    },
    Box,
    /// The value of the lane (velocity or chance) of note `index`.
    Level {
        index: usize,
    },
    /// A point of a note's pitch curve (`None` = a new one).
    Bend {
        note: usize,
        point: Option<usize>,
    },
}

#[derive(Debug)]
struct Drag {
    kind: DragKind,
    origin: Pos2,
    /// Where the pointer was last seen (a finger that lifts has no position any more).
    at: Pos2,
    orig: Vec<Note>,
    idx: Vec<usize>,
}

/// What the lane under the notes shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Lane {
    /// How hard each note is struck.
    #[default]
    Velocity,
    /// How often each note is played.
    Chance,
    /// A controller.
    Cc(u8),
}

impl Lane {
    /// Value of `n` in this lane, from 0 to 1.
    fn level(self, n: &Note) -> f32 {
        match self {
            Lane::Chance => 1.0 - f32::from(n.skip.min(100)) / 100.0,
            _ => f32::from(n.velocity) / 127.0,
        }
    }

    fn set_level(self, n: &mut Note, level: f32) {
        match self {
            // A note that is never played would only be confusing.
            Lane::Chance => n.skip = 100 - (level * 100.0).round().clamp(1.0, 100.0) as u8,
            _ => n.velocity = (level * 127.0).round().clamp(1.0, 127.0) as u8,
        }
    }
}

/// Piano roll state.
#[derive(Debug)]
pub struct PianoRoll {
    /// The clip being edited.
    pub clip: Option<(TrackId, ClipId)>,
    view: TimelineView,
    /// Highest key visible at the top.
    top_key: i32,
    tool: Tool,
    snap: Snap,
    strength: f32,
    selected: HashSet<usize>,
    drag: Option<Drag>,
    working: Option<Vec<Note>>,
    preview_key: Option<u8>,
    last_len: i64,
    /// Scroll to the clip's notes on the next frame.
    center: bool,
    /// Keys that fitted into the view when `top_key` was last moved for its height.
    keys_shown: Option<i32>,
    /// What the lane under the notes shows.
    pub lane: Lane,
    /// Controller changes while a stroke is being drawn (committed on release).
    cc_working: Option<Vec<CcEvent>>,
    /// Last pointer position of the stroke: (tick, value).
    cc_stroke: Option<(i64, u8)>,
    /// Notes copied with Ctrl+C (shared by all clips).
    clipboard: Vec<Note>,
    /// Tick under the pointer in the note grid (where Ctrl+V pastes).
    hover_tick: Option<f64>,
    /// Show the notes of the other MIDI clips faintly behind this clip's.
    ghosts: bool,
    /// Other clips' notes for this frame: (start relative to this clip, length, pitch).
    ghost_notes: Vec<(i64, i64, u8)>,
    /// Shade the tones of the chord-lane chord sounding above each part of the clip.
    chord_tones: bool,
    /// The chord-lane chords over this clip: (start, end relative to the clip, pitch
    /// classes, root).
    chord_spans: Vec<(i64, i64, Vec<u8>, u8)>,
    /// Scale whose keys are highlighted (and that chords are built from).
    scale: ScaleChoice,
    /// The scales over this clip in this frame: (start, end relative to the clip, scale).
    scale_spans: Vec<(i64, i64, Option<Scale>)>,
    /// What a drawing tool adds.
    stamp: Stamp,
    /// A stroke: its cells (start → key), its first and its last point (tick, key). Not on
    /// the screen: the view may scroll while drawing.
    stroke: BTreeMap<i64, i32>,
    stroke_from: (f64, i32),
    stroke_at: (f64, i32),
    /// The clip's notes in the last frame, and those of this editor's last edit: other
    /// notes come from elsewhere (undo), and the selection may not fit them.
    seen: Vec<Note>,
    committed: Option<Vec<Note>>,
    /// The last rhythm of the chopper (index in `RHYTHMS`), for its shortcut.
    rhythm: usize,
    /// The note generators' panel.
    generate: GeneratePanel,
    /// The lyrics' text field.
    lyrics: LyricsField,
    /// The notes after the last move of a vibrato slider: while they are still the same,
    /// further moves join its undo step.
    sliding: Option<Vec<Note>>,
    /// Grooves kept from clips (the app stores them).
    pub grooves: Vec<Groove>,
    groove_amount: Amount,
    worn: Option<grooves::Worn>,
    /// The right-click menu is the one of notes, not of an empty spot.
    menu_of_notes: bool,
    /// Seconds per tick at the clip's start.
    tick_secs: f32,
    /// A press on the notes is closing the right-click menu (ignored until released).
    dismissing: bool,
    /// The song position (ticks), shown as a line.
    pub playhead: Option<f64>,
    /// Colour of the clip's track: its notes have it too.
    color: Color32,
    track_name: String,
    /// What the user likes, read once per frame.
    prefs: crate::prefs::Prefs,
    /// The key under the mouse.
    hover_key: Option<i32>,
}

/// Name of `key` with its octave (60 = C4).
fn key_name(key: i32) -> String {
    let name = KEY_NAMES.get(key.rem_euclid(12) as usize).unwrap_or(&"");
    format!("{name}{}", key.div_euclid(12) - 1)
}

/// `a` moved towards `b` by `amount` (0 … 1).
fn blend(a: Color32, b: Color32, amount: f32) -> Color32 {
    let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * amount) as u8;
    Color32::from_rgb(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()))
}

/// Colour of a note on a track of colour `track`: quiet notes are closer to the ground,
/// selected ones brighter.
fn note_color(v: &egui::Visuals, track: Color32, velocity: u8, selected: bool) -> Color32 {
    let loud = f32::from(velocity.min(127)) / 127.0;
    let c = blend(crate::look::gray(v, 48), track, 0.35 + 0.65 * loud);
    if selected {
        blend(c, Color32::WHITE, 0.45)
    } else {
        c
    }
}

/// The text field for the lyrics of the selected notes (or all).
#[derive(Debug, Default)]
struct LyricsField {
    open: bool,
    /// Just opened: the field takes the keyboard.
    focus: bool,
    text: String,
    /// The clip and selection the text belongs to.
    of: Option<(ClipId, Vec<usize>)>,
    /// What the notes had after the last change here. While that is so, the text stays as
    /// typed, with the words that found no note.
    written: String,
    /// The clip's notes after the last change typed here; while they are still the same,
    /// further typing joins its undo step.
    typed: Option<Vec<Note>>,
    /// Syllables that found no note.
    left_over: usize,
}

/// Which scale the piano roll shows.
#[derive(Debug, Clone, Copy, PartialEq)]
enum ScaleChoice {
    /// The song's key, with its changes.
    Song,
    Off,
    Own(Scale),
}

impl Default for PianoRoll {
    fn default() -> Self {
        Self {
            clip: None,
            view: TimelineView {
                px_per_tick: 0.12,
                scroll: 0.0,
            },
            top_key: 84,
            tool: Tool::Draw,
            snap: Snap::Note {
                n: 16,
                triplet: false,
            },
            strength: 1.0,
            selected: HashSet::new(),
            drag: None,
            working: None,
            preview_key: None,
            last_len: 240,
            center: false,
            keys_shown: None,
            lane: Lane::Velocity,
            cc_working: None,
            cc_stroke: None,
            clipboard: Vec::new(),
            hover_tick: None,
            ghosts: true,
            ghost_notes: Vec::new(),
            chord_tones: true,
            chord_spans: Vec::new(),
            scale: ScaleChoice::Song,
            scale_spans: Vec::new(),
            stamp: Stamp::Note,
            stroke: BTreeMap::new(),
            stroke_from: (0.0, 0),
            stroke_at: (0.0, 0),
            seen: Vec::new(),
            committed: None,
            rhythm: 0,
            generate: GeneratePanel::default(),
            lyrics: LyricsField::default(),
            sliding: None,
            grooves: Vec::new(),
            groove_amount: Amount::default(),
            worn: None,
            menu_of_notes: false,
            tick_secs: 60.0 / (120.0 * musiton_core::PPQ as f32),
            dismissing: false,
            playhead: None,
            color: Color32::from_rgb(120, 160, 220),
            track_name: String::new(),
            prefs: Default::default(),
            hover_key: None,
        }
    }
}

impl PianoRoll {
    /// Opens `clip` for editing.
    pub fn open(&mut self, track: TrackId, clip: ClipId) {
        if self.clip != Some((track, clip)) {
            self.clip = Some((track, clip));
            self.selected.clear();
            self.drag = None;
            self.working = None;
            self.cc_working = None;
            self.cc_stroke = None;
            self.view.scroll = 0.0;
            self.center = true;
            self.generate.end();
        }
    }

    /// Draws the editor.
    pub fn ui(&mut self, ui: &mut Ui, project: &Project) -> Vec<UiAction> {
        let mut actions = Vec::new();
        self.prefs = crate::prefs::get(ui.ctx());
        let found = self.clip.and_then(|(t, c)| {
            let clip = project.track(t)?.clips.iter().find(|x| x.id() == c)?;
            match clip {
                Clip::Midi(m) => Some((t, m.clone())),
                Clip::Audio(_) => None,
            }
        });
        let Some((track, clip)) = found else {
            ui.weak("Double-click an instrument track to create a MIDI clip, or double-click a clip to edit it.");
            return actions;
        };
        if let Some(t) = project.track(track) {
            let [r, g, b] = t.color;
            self.color = Color32::from_rgb(r, g, b);
            self.track_name.clone_from(&t.name);
        }
        if clip.notes != self.seen {
            if self.committed.take().as_ref() != Some(&clip.notes) {
                self.keep_selection(&clip.notes);
            }
            self.seen.clone_from(&clip.notes);
        }
        // Notes are relative to the clip: its grid uses the signature at the clip start.
        let sig = project.meter().sig_at(clip.start);
        let bpm = project.tempo.bpm_at(clip.start.0 as f64);
        self.tick_secs = (60.0 / (bpm.max(1.0) * musiton_core::PPQ as f64)) as f32;
        let centered = std::mem::take(&mut self.center);
        if centered {
            let (lo, hi) = clip.notes.iter().fold((127, 0), |(lo, hi), n| {
                (lo.min(i32::from(n.pitch)), hi.max(i32::from(n.pitch)))
            });
            let room = ui.available_height() - VELOCITY_HEIGHT - RULER_HEIGHT;
            let visible = (room / KEY_HEIGHT) as i32;
            self.top_key = if lo > hi {
                84
            } else {
                ((lo + hi) / 2 + visible / 2).clamp(20, 127)
            };
        }
        // Another height (full height, own window): the middle stays in the middle.
        let keys = ((ui.available_height() - VELOCITY_HEIGHT - RULER_HEIGHT) / KEY_HEIGHT) as i32;
        let before = self.keys_shown.filter(|_| !centered).unwrap_or(keys);
        let shift = (keys - before) / 2;
        if shift != 0 {
            self.top_key = (self.top_key + shift).clamp(20, 127);
        }
        // An odd key is kept for the next frame, else slow dragging would add up nothing.
        self.keys_shown = Some(before + 2 * shift);
        self.scale_spans = scale_spans(self.scale, &project.keys, clip.start, clip.length);
        self.chord_spans.clear();
        if self.chord_tones {
            let marks = &project.chords;
            for (i, m) in marks.iter().enumerate() {
                let end = marks.get(i + 1).map_or(i64::MAX, |n| n.tick.0);
                let (a, b) = (m.tick.0 - clip.start.0, end.saturating_sub(clip.start.0));
                if b > 0 && a < clip.length.0 {
                    self.chord_spans.push((a, b, m.pitch_classes(), m.root));
                }
            }
        }
        self.ghost_notes.clear();
        if self.ghosts {
            let here = (clip.start.0, clip.start.0 + clip.length.0);
            for c in project.tracks.iter().flat_map(|t| &t.clips) {
                let Clip::Midi(m) = c else {
                    continue;
                };
                if m.id == clip.id || m.start.0 >= here.1 || m.start.0 + m.length.0 <= here.0 {
                    continue;
                }
                self.ghost_notes.extend(
                    m.notes
                        .iter()
                        .filter(|n| n.start.0 < m.length.0)
                        .map(|n| (m.start.0 + n.start.0 - here.0, n.length.0, n.pitch)),
                );
            }
        }
        self.toolbar(ui, project, track, &clip, sig, &mut actions);
        if clip.accompany.is_some() {
            egui::Panel::top("pr_accompany")
                .resizable(false)
                .show(ui, |ui| {
                    actions.extend(accompany_view::bar(ui, project, track, &clip));
                });
        }
        if self.lyrics.open {
            egui::Panel::top("pr_lyrics")
                .resizable(false)
                .show(ui, |ui| self.lyrics_ui(ui, track, &clip, &mut actions));
        }
        if self.generate.open {
            let selection = self.sel().iter().filter_map(|&i| clip.notes.get(i)).fold(
                None,
                |span: Option<(i64, i64)>, n| {
                    let (a, b) = (n.start.0, n.start.0 + n.length.0);
                    Some(span.map_or((a, b), |(x, y)| (x.min(a), y.max(b))))
                },
            );
            let inputs = Inputs {
                track,
                clip: &clip,
                scale: self.scale_at(0),
                chords: &project.chords,
                loop_range: project.loop_range,
                selection,
                step: self.snap.step(sig).unwrap_or(sig.ticks_per_beat() / 4),
                sig,
                bar_origin: project.meter().bar_start(clip.start).0,
            };
            // A column beside the notes, so the notes it writes stay in view.
            let made = egui::Panel::right("pr_generate")
                .resizable(false)
                .exact_size(GENERATE_WIDTH)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .show(ui, |ui| self.generate.ui(ui, &inputs))
                        .inner
                })
                .inner;
            if let Some(a) = made {
                // Indices of the old notes mean nothing in the new ones.
                self.selected.clear();
                actions.push(a);
            }
        } else {
            self.generate.end();
        }
        self.shortcuts(ui, track, &clip, sig, &mut actions);

        let area = ui.available_rect_before_wrap();
        let grid = Rect::from_min_max(
            Pos2::new(area.left() + KEYBOARD_WIDTH, area.top() + RULER_HEIGHT),
            Pos2::new(area.right(), area.bottom() - VELOCITY_HEIGHT),
        );
        let vel_rect = Rect::from_min_max(Pos2::new(grid.left(), grid.bottom()), area.max);
        let keys = Rect::from_min_max(
            Pos2::new(area.left(), grid.top()),
            Pos2::new(grid.left(), grid.bottom()),
        );
        let ruler = Rect::from_min_max(Pos2::new(grid.left(), area.top()), grid.right_top());
        ui.allocate_rect(area, Sense::hover());

        if ui.rect_contains_pointer(area) {
            let (zoom, delta, pointer) =
                ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta, i.pointer.hover_pos()));
            if zoom != 1.0 {
                let anchor = pointer.map_or(0.0, |p| p.x - grid.left()).max(0.0);
                self.view.zoom(zoom, anchor);
            }
            if delta.x != 0.0 {
                self.view.scroll_px(-delta.x);
            }
            if delta.y != 0.0 {
                self.top_key =
                    (self.top_key + (delta.y / KEY_HEIGHT).round() as i32).clamp(20, 127);
            }
        }

        let notes = self.working.clone().unwrap_or_else(|| clip.notes.clone());
        self.ruler(ui, ruler, &project.meter(), &clip, sig, &mut actions);
        self.keyboard(ui, keys, &mut actions);
        self.grid_ui(ui, grid, track, &clip, &notes, sig, &mut actions);
        match self.lane {
            Lane::Velocity | Lane::Chance => self.level_ui(ui, vel_rect, &notes),
            Lane::Cc(controller) => {
                self.cc_ui(ui, vel_rect, track, &clip, controller, sig, &mut actions);
            }
        }
        if let Some(at) = self.playhead {
            let x = grid.left() + self.view.x(at - clip.start.0 as f64);
            if (0.0..=clip.length.0 as f64).contains(&(at - clip.start.0 as f64)) {
                ui.painter_at(ruler.union(vel_rect)).vline(
                    x,
                    area.y_range(),
                    Stroke::new(1.5, crate::look::BRIGHT),
                );
            }
        }
        self.finish_drag(ui, grid, vel_rect, track, &clip, sig, &mut actions);
        for a in &actions {
            if let UiAction::Edit {
                edit:
                    Edit::ReplaceClip {
                        clip: Clip::Midi(new),
                        ..
                    },
                ..
            } = a
            {
                self.committed = Some(new.notes.clone());
            }
        }
        actions
    }

    /// The clip got other `notes` from outside: the selection stays only when nothing but
    /// the selected notes changed (an undone move, not an undone cut).
    fn keep_selection(&mut self, notes: &[Note]) {
        let fits = notes.len() == self.seen.len()
            && (notes.iter().zip(&self.seen).enumerate())
                .all(|(i, (a, b))| a == b || self.selected.contains(&i));
        if !fits {
            self.selected.clear();
        }
    }

    fn y_of(&self, grid: Rect, key: i32) -> f32 {
        grid.top() + (self.top_key - key) as f32 * KEY_HEIGHT
    }

    fn key_at(&self, grid: Rect, y: f32) -> i32 {
        self.top_key - ((y - grid.top()) / KEY_HEIGHT).floor() as i32
    }

    fn note_rect(&self, grid: Rect, n: &Note) -> Rect {
        let x0 = grid.left() + self.view.x(n.start.0 as f64);
        let x1 = grid.left() + self.view.x((n.start.0 + n.length.0) as f64);
        let y = self.y_of(grid, i32::from(n.pitch));
        Rect::from_min_max(
            Pos2::new(x0, y + 1.0),
            Pos2::new(x1.max(x0 + 3.0), y + KEY_HEIGHT - 1.0),
        )
    }

    /// Index of the topmost note under `p`, and whether `p` is on its right edge.
    fn hit(&self, grid: Rect, notes: &[Note], p: Pos2) -> Option<(usize, bool)> {
        notes.iter().enumerate().rev().find_map(|(i, n)| {
            let r = self.note_rect(grid, n);
            r.contains(p).then(|| (i, p.x > r.right() - EDGE))
        })
    }

    /// The one toolbar row: tools, grid, scale, what drawing adds, and the "Notes" and
    /// "View" menus.
    #[allow(clippy::too_many_arguments)]
    fn toolbar(
        &mut self,
        ui: &mut Ui,
        project: &Project,
        track: TrackId,
        clip: &MidiClip,
        sig: TimeSig,
        actions: &mut Vec<UiAction>,
    ) {
        ui.horizontal(|ui| {
            for (tool, name, command, what) in [
                (
                    Tool::Draw,
                    "Draw",
                    Command::ToolDraw,
                    "Click to add notes, drag to set their length, Shift+right-click deletes",
                ),
                (
                    Tool::Paint,
                    "Paint",
                    Command::ToolPaint,
                    "Drag to fill every grid step you pass; notes already there stay",
                ),
                (
                    Tool::Line,
                    "Line",
                    Command::ToolLine,
                    "Drag a line: it is filled with notes of the scale, or every semitone \
                     when the scale is off",
                ),
                (
                    Tool::Select,
                    "Select",
                    Command::ToolSelect,
                    "Drag a rectangle to select",
                ),
                (
                    Tool::Pitch,
                    "Pitch",
                    Command::ToolPitch,
                    "Drag on a note to bend its pitch, right-click a point to remove it. Whole \
                     semitones, with Alt anything between",
                ),
            ] {
                ui.selectable_value(&mut self.tool, tool, name)
                    .on_hover_text(keymap::hint(ui.ctx(), what, command));
            }
            ui.separator();
            ui.label("Grid");
            egui::ComboBox::from_id_salt("pr_snap")
                .width(60.0)
                .selected_text(self.snap.label())
                .show_ui(ui, |ui| {
                    for s in Snap::ALL {
                        ui.selectable_value(&mut self.snap, s, s.label());
                    }
                });
            ui.separator();
            self.scale_picker(ui);
            ui.separator();
            self.stamp_picker(ui);
            ui.separator();
            // Menus stay open while their sliders, numbers and transpose buttons are used.
            let stay = || {
                egui::containers::menu::MenuConfig::new()
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            };
            egui::containers::menu::MenuButton::new("Notes")
                .config(stay())
                .ui(ui, |ui| {
                    self.note_actions(ui, track, clip, sig, actions);
                    actions.extend(accompany_view::menu(ui, project, track, clip));
                })
                .0
                .on_hover_text(
                    "Quantize, transpose, arpeggiate, strum, chop, stretch, groove and generate \
                     (also with a right-click on an empty spot)",
                );
            egui::containers::menu::MenuButton::new("View")
                .config(stay())
                .ui(ui, |ui| self.view_menu(ui, clip))
                .0
                .on_hover_text("Ghost notes, chord tones and what the lane under the notes shows");
            ui.separator();
            ui.weak(format!("{} / {}", self.selected.len(), clip.notes.len()))
                .on_hover_text("Selected notes / all notes");
        });
    }

    /// Everything that changes the selected notes (or all): the "Notes" menu and the
    /// right-click menu on an empty spot.
    fn note_actions(
        &mut self,
        ui: &mut Ui,
        track: TrackId,
        clip: &MidiClip,
        sig: TimeSig,
        actions: &mut Vec<UiAction>,
    ) {
        ui.weak(if self.selected.is_empty() {
            "All notes"
        } else {
            "Selected notes"
        });
        let keys = keymap::text(ui.ctx(), Command::Quantize);
        let quantize = egui::Button::new("Quantize").shortcut_text(keys);
        if ui.add(quantize).clicked() {
            self.quantize(track, clip, sig, actions);
            ui.close();
        }
        ui.add(
            egui::Slider::new(&mut self.strength, 0.0..=1.0)
                .text("Quantize strength")
                .custom_formatter(|v, _| format!("{:.0} %", v * 100.0)),
        );
        ui.horizontal(|ui| {
            ui.label("Transpose");
            for (label, st) in [("-12", -12), ("-1", -1), ("+1", 1), ("+12", 12)] {
                if ui
                    .small_button(label)
                    .on_hover_text("↑/↓, Shift = octave")
                    .clicked()
                {
                    self.transpose(track, clip, st, actions);
                }
            }
        });
        ui.separator();
        let sel = self.sel_or_all(clip);
        ui.menu_button("Arpeggiate", |ui| {
            for (order, name) in [
                (ArpOrder::Up, "Up"),
                (ArpOrder::Down, "Down"),
                (ArpOrder::UpDown, "Up-down"),
            ] {
                if ui.button(name).clicked() {
                    let step = self.snap.step(sig).unwrap_or(sig.ticks_per_beat() / 4);
                    let (notes, new) = note_edit::arpeggiate(&clip.notes, &sel, step, order);
                    self.selected = new.into_iter().collect();
                    actions.push(Self::commit(track, clip, notes));
                    ui.close();
                }
            }
        })
        .response
        .on_hover_text("Plays each chord as a run of grid-long notes");
        if ui
            .button("Strum")
            .on_hover_text("Spreads each chord like a guitar strum")
            .clicked()
        {
            let (notes, new) = note_edit::strum(&clip.notes, &sel, STRUM_GAP);
            self.selected = new.into_iter().collect();
            actions.push(Self::commit(track, clip, notes));
            ui.close();
        }
        self.shape_menus(ui, track, clip, sig, actions);
        ui.menu_button("Groove", |ui| {
            self.groove_menu(ui, track, clip, sig, actions);
        })
        .response
        .on_hover_text(
            "Swing and feel: moves the notes a little beside the grid and makes some louder",
        );
        ui.menu_button("Pitch", |ui| self.bend_menu(ui, track, clip, &sel, actions))
            .response
            .on_hover_text("Slides, bends and vibrato (or draw them with the Pitch tool)");
        ui.separator();
        if ui
            .button(if self.lyrics.open {
                "Hide lyrics"
            } else {
                "Lyrics…"
            })
            .on_hover_text("Write words under the notes, one syllable per note")
            .clicked()
        {
            if self.lyrics.open {
                self.lyrics.open = false;
            } else {
                self.show_lyrics();
            }
            ui.close();
        }
        if ui
            .button(if self.generate.open {
                "Hide generators"
            } else {
                "Generate…"
            })
            .on_hover_text("Note generators: rhythms, euclidean beats, melodies, chords and shapes")
            .clicked()
        {
            self.generate.open = !self.generate.open;
            ui.close();
        }
    }

    /// The right-click menu of the selected notes.
    fn note_menu(
        &mut self,
        ui: &mut Ui,
        track: TrackId,
        clip: &MidiClip,
        actions: &mut Vec<UiAction>,
    ) {
        let keys = keymap::text(ui.ctx(), Command::DeleteNotes);
        let delete = ui
            .add(egui::Button::new("Delete").shortcut_text(keys))
            .on_hover_text("Or at once with Shift+right-click on a note");
        if delete.clicked() {
            actions.push(self.delete_selected(track, clip));
            ui.close();
            return;
        }
        ui.separator();
        self.chance_slider(ui, track, clip, actions);
        ui.separator();
        ui.weak("Pitch");
        self.bend_menu(ui, track, clip, &self.sel(), actions);
    }

    /// How often the selected notes are played.
    fn chance_slider(
        &mut self,
        ui: &mut Ui,
        track: TrackId,
        clip: &MidiClip,
        actions: &mut Vec<UiAction>,
    ) {
        let sel = self.sel();
        let Some(first) = sel.first().and_then(|&i| clip.notes.get(i)) else {
            return;
        };
        let old = 100 - first.skip.min(99);
        let mut chance = old;
        let slider = egui::Slider::new(&mut chance, 1..=100).suffix(" %");
        ui.add(slider.text("Chance"))
            .on_hover_text("How often the note is played: at 50 % it is left out half of the time");
        if chance == old {
            return;
        }
        let mut notes = clip.notes.clone();
        for &i in &sel {
            if let Some(n) = notes.get_mut(i) {
                n.skip = 100 - chance;
            }
        }
        let merge = self.sliding.as_ref() == Some(&clip.notes);
        self.sliding = Some(notes.clone());
        let mut action = Self::commit(track, clip, notes);
        if let UiAction::Edit { merge: m, .. } = &mut action {
            *m = merge;
        }
        actions.push(action);
    }

    fn delete_selected(&mut self, track: TrackId, clip: &MidiClip) -> UiAction {
        let rest = clip.notes.iter().enumerate();
        let rest = rest.filter(|(i, _)| !self.selected.contains(i));
        let notes = rest.map(|(_, n)| *n).collect();
        self.selected.clear();
        Self::commit(track, clip, notes)
    }

    /// The "View" menu: ghost notes, chord tones and the lane under the notes.
    fn view_menu(&mut self, ui: &mut Ui, clip: &MidiClip) {
        ui.checkbox(&mut self.ghosts, "Ghost notes")
            .on_hover_text("Show the notes of the other clips that play at the same time");
        ui.checkbox(&mut self.chord_tones, "Chord tones")
            .on_hover_text("Shade the notes of the chord-lane chords (green; the root stronger)");
        ui.separator();
        self.lane_picker(ui, clip);
    }

    /// Chooses what the lane under the notes shows (inside the "View" menu).
    fn lane_picker(&mut self, ui: &mut Ui, clip: &MidiClip) {
        let label = |lane: Lane| match lane {
            Lane::Velocity => "Velocity".to_owned(),
            Lane::Chance => "Chance".to_owned(),
            Lane::Cc(c) => {
                // Controllers that have changes in this clip are marked.
                let used = clip.cc.iter().any(|e| e.controller == c);
                format!("{}{}", cc_edit::name(c), if used { " *" } else { "" })
            }
        };
        ui.weak("Lane under the notes");
        ui.radio_value(&mut self.lane, Lane::Velocity, label(Lane::Velocity));
        ui.radio_value(&mut self.lane, Lane::Chance, label(Lane::Chance))
            .on_hover_text(
                "How often each note is played: a note at half height is left out in half of \
                 the rounds",
            );
        ui.menu_button(
            match self.lane {
                Lane::Cc(c) => format!("Controller: {}", label(Lane::Cc(c))),
                _ => "Controller".to_owned(),
            },
            |ui| {
                egui::ScrollArea::vertical()
                    .max_height(360.0)
                    .show(ui, |ui| {
                        for (c, _) in cc_edit::NAMED {
                            ui.radio_value(&mut self.lane, Lane::Cc(c), label(Lane::Cc(c)));
                        }
                        // Other controllers this clip uses (e.g. from an imported MIDI file).
                        let mut others: Vec<u8> = clip
                            .cc
                            .iter()
                            .map(|e| e.controller)
                            .filter(|c| !cc_edit::NAMED.iter().any(|(n, _)| n == c))
                            .collect();
                        others.sort_unstable();
                        others.dedup();
                        for c in others {
                            ui.radio_value(&mut self.lane, Lane::Cc(c), label(Lane::Cc(c)));
                        }
                    });
            },
        )
        .response
        .on_hover_text("The lane shows and edits a MIDI controller (* = used in this clip)");
        if let Lane::Cc(c) = &mut self.lane {
            ui.add(egui::DragValue::new(c).range(0..=127).prefix("CC "))
                .on_hover_text("Controller number");
        }
    }

    /// The controller lane: the controller's values as steps. Drag with the left button
    /// to draw values (one per grid step), with the right button to erase.
    #[allow(clippy::too_many_arguments)]
    fn cc_ui(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        track: TrackId,
        clip: &MidiClip,
        controller: u8,
        sig: TimeSig,
        actions: &mut Vec<UiAction>,
    ) {
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, crate::look::gray(ui.visuals(), 16));
        painter.hline(
            rect.x_range(),
            rect.top(),
            Stroke::new(1.0, crate::look::gray(ui.visuals(), 60)),
        );
        let height = rect.height() - 4.0;
        let y_of = |v: u8| rect.bottom() - height * f32::from(v) / 127.0;
        let at = |p: Pos2| {
            let tick = self.view.tick(p.x - rect.left()) as i64;
            let value = ((rect.bottom() - p.y) / height * 127.0)
                .round()
                .clamp(0.0, 127.0) as u8;
            (tick, value)
        };

        let resp = ui.interact(rect, ui.scope_id().with("pr_cc"), Sense::click_and_drag());
        let (pos, primary, secondary) = ui.input(|i| {
            (
                i.pointer.latest_pos(),
                i.pointer.primary_down(),
                i.pointer.secondary_down(),
            )
        });
        if let (true, Some(p)) = (resp.is_pointer_button_down_on(), pos) {
            if primary || secondary {
                let cur = at(p);
                let prev = self.cc_stroke.unwrap_or(cur);
                let events = self.cc_working.get_or_insert_with(|| clip.cc.clone());
                if primary {
                    let step = self.snap.step(sig).unwrap_or(30);
                    cc_edit::paint(events, controller, prev, cur, step, clip.length.0);
                } else {
                    cc_edit::erase(events, controller, prev.0, cur.0);
                }
                self.cc_stroke = Some(cur);
            }
        } else if !primary && !secondary {
            self.cc_stroke = None;
            if let Some(events) = self.cc_working.take() {
                if events != clip.cc {
                    let mut c = clip.clone();
                    c.cc = events;
                    actions.push(UiAction::Edit {
                        edit: Edit::ReplaceClip {
                            track,
                            clip: Clip::Midi(c),
                        },
                        merge: false,
                    });
                }
            }
        }

        let events = self.cc_working.as_ref().unwrap_or(&clip.cc);
        let mut mine: Vec<&CcEvent> = events
            .iter()
            .filter(|e| e.controller == controller)
            .collect();
        mine.sort_by_key(|e| e.tick);
        let color = Color32::from_rgb(120, 200, 150);
        let clip_end = rect.left() + self.view.x(clip.length.0 as f64);
        for (i, e) in mine.iter().enumerate() {
            let x0 = rect.left() + self.view.x(e.tick.0 as f64);
            let x1 = mine
                .get(i + 1)
                .map_or(clip_end, |n| rect.left() + self.view.x(n.tick.0 as f64));
            if x1 < rect.left() || x0 > rect.right() {
                continue;
            }
            let y = y_of(e.value);
            painter.rect_filled(
                Rect::from_min_max(Pos2::new(x0, y), Pos2::new(x1, rect.bottom())),
                0.0,
                color.gamma_multiply(0.25),
            );
            painter.line_segment(
                [Pos2::new(x0, y), Pos2::new(x1, y)],
                Stroke::new(1.5, color),
            );
            painter.circle_filled(Pos2::new(x0, y), 2.5, color);
        }
        if mine.is_empty() {
            painter.text(
                Pos2::new(rect.left() + 8.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                format!(
                    "{}: drag to draw values, right-drag to erase",
                    cc_edit::name(controller)
                ),
                egui::FontId::proportional(11.0),
                Color32::from_gray(150),
            );
        }
        if let Some(p) = resp.hover_pos() {
            let (tick, _) = at(p);
            let value = cc_edit::value_at(events, controller, tick)
                .map_or("not set".to_owned(), |v| v.to_string());
            resp.on_hover_text(format!(
                "{}: {value}\nDrag: draw · right-drag: erase",
                cc_edit::name(controller)
            ));
        }
    }

    fn sel(&self) -> Vec<usize> {
        let mut v: Vec<usize> = self.selected.iter().copied().collect();
        v.sort_unstable();
        v
    }

    fn sel_or_all(&self, clip: &MidiClip) -> Vec<usize> {
        if self.selected.is_empty() {
            (0..clip.notes.len()).collect()
        } else {
            self.sel()
        }
    }

    fn commit(track: TrackId, clip: &MidiClip, notes: Vec<Note>) -> UiAction {
        let mut c = clip.clone();
        c.notes = notes;
        UiAction::Edit {
            edit: Edit::ReplaceClip {
                track,
                clip: Clip::Midi(c),
            },
            merge: false,
        }
    }

    /// Opens the lyrics field.
    pub fn show_lyrics(&mut self) {
        self.lyrics.open = true;
        self.lyrics.focus = true;
    }

    /// The field with the lyrics of the selected notes (or all). Every change goes under the
    /// notes at once.
    fn lyrics_ui(
        &mut self,
        ui: &mut Ui,
        track: TrackId,
        clip: &MidiClip,
        actions: &mut Vec<UiAction>,
    ) {
        let selected = self.sel();
        let idx = if selected.is_empty() {
            lyrics::heard(clip)
        } else {
            selected.clone()
        };
        let of = Some((clip.id, selected));
        let field = &mut self.lyrics;
        let now = lyrics::text(&clip.notes, &idx);
        if field.of != of || field.written != now {
            field.text.clone_from(&now);
            field.written = now;
            field.of = of;
            field.left_over = 0;
        }
        let mut place = false;
        ui.horizontal(|ui| {
            ui.label(if self.selected.is_empty() {
                "Lyrics"
            } else {
                "Lyrics of the selected notes"
            });
            ui.weak("Space = next note   - = same word goes on   _ = hold the last syllable");
            if field.left_over > 0 {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    match field.left_over {
                        1 => "1 syllable has no note".to_owned(),
                        n => format!("{n} syllables have no note"),
                    },
                );
                place = ui
                    .small_button("Place again")
                    .on_hover_text("Put the words under the notes again, after adding notes")
                    .clicked();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Close").clicked() {
                    field.open = false;
                }
            });
        });
        let resp = egui::ScrollArea::vertical()
            .max_height(60.0)
            .show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut field.text)
                        .id_salt("pr_lyrics_text")
                        .hint_text("Twin-kle twin-kle lit-tle star")
                        .desired_rows(2)
                        .desired_width(f32::INFINITY),
                )
            })
            .inner;
        if std::mem::take(&mut field.focus) {
            resp.request_focus();
        }
        if !resp.has_focus() {
            field.typed = None;
        }
        if resp.changed() || place {
            let mut notes = clip.notes.clone();
            field.left_over = lyrics::set(&mut notes, &idx, &field.text);
            if notes != clip.notes {
                field.written = lyrics::text(&notes, &idx);
                let same_step = field.typed.as_ref() == Some(&clip.notes);
                field.typed = Some(notes.clone());
                let mut action = Self::commit(track, clip, notes);
                if let UiAction::Edit { merge, .. } = &mut action {
                    *merge = same_step;
                }
                actions.push(action);
            }
        }
    }

    fn quantize(
        &mut self,
        track: TrackId,
        clip: &MidiClip,
        sig: TimeSig,
        actions: &mut Vec<UiAction>,
    ) {
        let mut notes = clip.notes.clone();
        note_edit::quantize(
            &mut notes,
            &self.sel_or_all(clip),
            self.snap,
            &Meter::constant(sig),
            self.strength,
        );
        actions.push(Self::commit(track, clip, notes));
    }

    fn transpose(&mut self, track: TrackId, clip: &MidiClip, st: i32, actions: &mut Vec<UiAction>) {
        if self.selected.is_empty() {
            return;
        }
        let mut notes = clip.notes.clone();
        note_edit::transpose(&mut notes, &self.sel(), st);
        actions.push(Self::commit(track, clip, notes));
    }

    fn shortcuts(
        &mut self,
        ui: &mut Ui,
        track: TrackId,
        clip: &MidiClip,
        sig: TimeSig,
        actions: &mut Vec<UiAction>,
    ) {
        let pointer_here = ui.rect_contains_pointer(ui.available_rect_before_wrap());
        if !pointer_here || crate::text_input_focused(ui.ctx()) {
            return;
        }
        let ctx = ui.ctx().clone();
        let sc = |command| keymap::pressed(&ctx, command);
        if sc(Command::SelectAllNotes) {
            self.selected = (0..clip.notes.len()).collect();
        }
        if sc(Command::DeleteNotes) && !self.selected.is_empty() {
            actions.push(self.delete_selected(track, clip));
        }
        let cut = crate::take_cut(ui);
        if (cut || crate::take_copy(ui)) && !self.selected.is_empty() {
            self.clipboard = self
                .sel()
                .iter()
                .filter_map(|&i| clip.notes.get(i).copied())
                .collect();
            crate::mark_clipboard(ui.ctx(), "notes");
            if cut {
                actions.push(self.delete_selected(track, clip));
                return;
            }
        }
        if crate::take_paste(ui) && !self.clipboard.is_empty() {
            let at = match self.hover_tick {
                Some(t) => self.snap.floor(t, &Meter::constant(sig)).0,
                None => clip
                    .notes
                    .iter()
                    .map(|n| n.start.0 + n.length.0)
                    .max()
                    .unwrap_or(0),
            };
            let mut notes = clip.notes.clone();
            let new = note_edit::paste(&mut notes, &self.clipboard, at);
            self.selected = new.into_iter().collect();
            actions.push(Self::commit(track, clip, notes));
            return;
        }
        if !self.selected.is_empty() {
            let step = self.snap.step(sig).unwrap_or(sig.ticks_per_beat());
            let dt = if sc(Command::NotesBarLeft) {
                -sig.ticks_per_bar()
            } else if sc(Command::NotesBarRight) {
                sig.ticks_per_bar()
            } else if sc(Command::NotesLeft) {
                -step
            } else if sc(Command::NotesRight) {
                step
            } else {
                0
            };
            if dt != 0 {
                let notes = note_edit::moved(
                    &clip.notes,
                    &self.sel(),
                    dt as f64,
                    0,
                    Snap::Off,
                    &Meter::constant(sig),
                );
                if notes != clip.notes {
                    actions.push(Self::commit(track, clip, notes));
                }
                return;
            }
        }
        if sc(Command::DuplicateNotes) && !self.selected.is_empty() {
            let mut notes = clip.notes.clone();
            let new = note_edit::duplicate(&mut notes, &self.sel());
            self.selected = new.into_iter().collect();
            actions.push(Self::commit(track, clip, notes));
        }
        if sc(Command::Quantize) {
            self.quantize(track, clip, sig, actions);
        }
        for (command, tool) in [
            (Command::ToolDraw, Tool::Draw),
            (Command::ToolPaint, Tool::Paint),
            (Command::ToolLine, Tool::Line),
            (Command::ToolSelect, Tool::Select),
            (Command::ToolPitch, Tool::Pitch),
        ] {
            if sc(command) {
                self.tool = tool;
            }
        }
        if sc(Command::Chop) {
            self.chop(track, clip, sig, self.rhythm, actions);
        }
        for (command, st) in [
            (Command::NotesOctaveUp, 12),
            (Command::NotesOctaveDown, -12),
            (Command::NotesUp, 1),
            (Command::NotesDown, -1),
        ] {
            if sc(command) {
                self.transpose(track, clip, st, actions);
            }
        }
    }

    /// The song's bar numbers above the notes; a click moves the song position.
    fn ruler(
        &self,
        ui: &mut Ui,
        rect: Rect,
        meter: &Meter,
        clip: &MidiClip,
        sig: TimeSig,
        actions: &mut Vec<UiAction>,
    ) {
        let painter = ui.painter_at(rect);
        let v = ui.visuals();
        painter.rect_filled(rect, 0.0, crate::look::gray(v, 38));
        let (bar, beat) = (sig.ticks_per_bar().max(1), sig.ticks_per_beat().max(1));
        let px = |ticks: i64| ticks as f32 * self.view.px_per_tick;
        // Beats where there is room for them, else every bar, every 2nd, 4th …
        let mut step = if px(beat) >= 36.0 { beat } else { bar };
        while px(step) < 28.0 {
            step *= 2;
        }
        let mut t = (self.view.scroll.max(0.0) as i64 / step) * step;
        while t < clip.length.0 && self.view.x(t as f64) < rect.width() {
            let x = rect.left() + self.view.x(t as f64);
            let at = meter.bbt(Tick(clip.start.0 + t));
            let whole = at.beat == 1 && at.tick == 0;
            let text = if whole {
                at.bar.to_string()
            } else {
                format!("{}.{}", at.bar, at.beat)
            };
            let gray = if whole { 220 } else { 130 };
            painter.vline(
                x,
                rect.y_range(),
                Stroke::new(1.0, crate::look::gray(v, 70)),
            );
            painter.text(
                Pos2::new(x + 3.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                text,
                egui::FontId::proportional(if whole { 11.0 } else { 9.0 }),
                crate::look::gray(v, gray),
            );
            t += step;
        }
        let resp = ui
            .interact(rect, ui.scope_id().with("pr_ruler"), Sense::click())
            .on_hover_text("Bars of the song — click to play from here");
        if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.clicked()) {
            let tick = self.view.tick(p.x - rect.left()).max(0.0);
            let at = self.snap.floor(tick, &Meter::constant(sig));
            actions.push(UiAction::Locate(Tick(clip.start.0 + at.0)));
        }
    }

    fn keyboard(&mut self, ui: &mut Ui, rect: Rect, actions: &mut Vec<UiAction>) {
        let painter = ui.painter_at(rect);
        let resp = ui.interact(rect, ui.scope_id().with("pr_keys"), Sense::click_and_drag());
        let grid_like = Rect::from_min_max(Pos2::new(rect.right(), rect.top()), rect.max);
        let bottom_key = self.key_at(grid_like, rect.bottom());
        for k in bottom_key.max(0)..=self.top_key.min(127) {
            let y = self.y_of(grid_like, k);
            let r = Rect::from_min_max(
                Pos2::new(rect.left(), y),
                Pos2::new(rect.right(), y + KEY_HEIGHT),
            );
            let black = matches!(k % 12, 1 | 3 | 6 | 8 | 10);
            let pressed = self.preview_key == Some(k as u8);
            let hovered = self.hover_key == Some(k);
            let fill = match (pressed, hovered, black) {
                (true, _, _) => crate::look::BRIGHT,
                (_, true, _) => crate::look::accent(ui.ctx()),
                (_, _, true) => Color32::from_gray(30),
                _ => Color32::from_gray(200),
            };
            painter.rect_filled(r.shrink2(egui::vec2(0.0, 0.5)), 0.0, fill);
            // Every C stands out; a black key shows its name under the mouse.
            if !black || hovered || pressed {
                let c = k % 12 == 0;
                painter.text(
                    Pos2::new(r.right() - 3.0, r.center().y),
                    egui::Align2::RIGHT_CENTER,
                    key_name(k),
                    egui::FontId::proportional(if c { 11.0 } else { 9.0 }),
                    if c || hovered || pressed {
                        Color32::BLACK
                    } else {
                        Color32::from_gray(95)
                    },
                );
            }
        }
        if resp.is_pointer_button_down_on() {
            if let Some(p) = resp.interact_pointer_pos() {
                let key = self.key_at(grid_like, p.y).clamp(0, 127) as u8;
                if self.preview_key != Some(key) {
                    if let Some(old) = self.preview_key.take() {
                        actions.push(UiAction::PreviewNote {
                            on: false,
                            key: old,
                        });
                    }
                    actions.push(UiAction::PreviewNote { on: true, key });
                    self.preview_key = Some(key);
                }
            }
        } else if self.drag.is_none() {
            if let Some(old) = self.preview_key.take() {
                actions.push(UiAction::PreviewNote {
                    on: false,
                    key: old,
                });
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn grid_ui(
        &mut self,
        ui: &mut Ui,
        grid: Rect,
        track: TrackId,
        clip: &MidiClip,
        notes: &[Note],
        sig: TimeSig,
        actions: &mut Vec<UiAction>,
    ) {
        let painter = ui.painter_at(grid);
        let v = ui.visuals();
        painter.rect_filled(grid, 0.0, crate::look::gray(v, 24));
        let bottom_key = self.key_at(grid, grid.bottom());
        for k in bottom_key.max(0)..=self.top_key.min(127) {
            let y = self.y_of(grid, k);
            let row = Rect::from_min_max(
                Pos2::new(grid.left(), y),
                Pos2::new(grid.right(), y + KEY_HEIGHT),
            );
            for (a, b, scale) in &self.scale_spans {
                let color = match scale {
                    Some(sc) if sc.is_root(k as u8) => v.selection.bg_fill.gamma_multiply(0.5),
                    Some(sc) if sc.contains(k as u8) => crate::look::gray(v, 38),
                    Some(_) => crate::look::gray(v, 16),
                    None if matches!(k % 12, 1 | 3 | 6 | 8 | 10) => crate::look::gray(v, 18),
                    None => continue,
                };
                let x = |t: i64| (grid.left() + self.view.x(t as f64)).min(grid.right());
                let (x0, x1) = (x(*a).max(grid.left()), x(*b));
                if x1 > x0 {
                    let part = Rect::from_x_y_ranges(x0..=x1, row.y_range());
                    painter.rect_filled(part, 0.0, color);
                }
            }
            for (a, b, classes, root) in &self.chord_spans {
                let pc = (k % 12) as u8;
                if !classes.contains(&pc) {
                    continue;
                }
                let x0 = (grid.left() + self.view.x(*a as f64)).max(grid.left());
                let x1 =
                    (grid.left() + self.view.x((*b).min(clip.length.0) as f64)).min(grid.right());
                if x1 > x0 {
                    let alpha = if pc == *root { 60 } else { 36 };
                    painter.rect_filled(
                        Rect::from_x_y_ranges(x0..=x1, row.y_range()),
                        0.0,
                        Color32::from_rgba_unmultiplied(110, 200, 140, alpha),
                    );
                }
            }
            if k % 12 == 0 {
                let y = self.y_of(grid, k) + KEY_HEIGHT;
                painter.hline(
                    grid.x_range(),
                    y,
                    Stroke::new(1.0, crate::look::gray(v, 45)),
                );
            }
        }
        // Vertical grid: snap lines, beats, bars.
        let step = self.snap.step(sig).unwrap_or(sig.ticks_per_beat()).max(1);
        let step = if step as f32 * self.view.px_per_tick < 6.0 {
            sig.ticks_per_beat()
        } else {
            step
        };
        let mut t = (self.view.scroll as i64 / step) * step;
        while grid.left() + self.view.x(t as f64) < grid.right() {
            let x = grid.left() + self.view.x(t as f64);
            let c = if t % sig.ticks_per_bar() == 0 {
                65
            } else if t % sig.ticks_per_beat() == 0 {
                45
            } else {
                32
            };
            painter.vline(x, grid.y_range(), Stroke::new(1.0, crate::look::gray(v, c)));
            t += step;
        }
        let end_x = grid.left() + self.view.x(clip.length.0 as f64);
        painter.rect_filled(
            Rect::from_min_max(Pos2::new(end_x.max(grid.left()), grid.top()), grid.max),
            0.0,
            Color32::from_black_alpha(if v.dark_mode { 90 } else { 30 }),
        );
        painter.vline(
            end_x,
            grid.y_range(),
            Stroke::new(2.0, crate::look::gray(v, 140)),
        );

        for &(start, length, pitch) in &self.ghost_notes {
            let ghost = Note {
                pitch,
                velocity: 0,
                start: Tick(start),
                length: Tick(length),
                channel: 0,
                lyric: Default::default(),
                bend: Default::default(),
                skip: 0,
                shade: Default::default(),
            };
            let r = self.note_rect(grid, &ghost);
            if r.intersects(grid) {
                painter.rect_filled(r, 0.0, crate::look::mark(v.dark_mode, 28));
            }
        }
        for (i, n) in notes.iter().enumerate() {
            let r = self.note_rect(grid, n);
            if !r.intersects(grid) {
                continue;
            }
            let selected = self.selected.contains(&i);
            let mut fill = note_color(v, self.color, n.velocity, selected);
            if n.skip > 0 {
                // Rarely played notes are pale.
                let missing = f32::from(n.skip.min(100)) / 100.0;
                fill = blend(fill, crate::look::gray(v, 16), 0.2 + 0.5 * missing);
            }
            painter.rect_filled(r, 0.0, fill);
            let (width, edge) = if selected {
                (2.0, v.strong_text_color())
            } else {
                (1.0, blend(fill, Color32::BLACK, 0.45))
            };
            painter.rect_stroke(r, 0.0, Stroke::new(width, edge), egui::StrokeKind::Inside);
            // On a bent note the name would lie under its curve.
            if r.width() >= NAMED_WIDTH && n.bend.is_plain() {
                let dark = fill.intensity() > 0.45;
                painter.with_clip_rect(r.intersect(grid)).text(
                    // The name stays in view while the note's start is scrolled out.
                    Pos2::new(r.left().max(grid.left()) + 4.0, r.center().y),
                    egui::Align2::LEFT_CENTER,
                    key_name(i32::from(n.pitch)),
                    egui::FontId::proportional(9.0),
                    if dark { Color32::BLACK } else { Color32::WHITE },
                );
            }
        }
        self.paint_bends(&painter, grid, notes);
        for n in notes.iter().filter(|n| !n.lyric.is_empty()) {
            let r = self.note_rect(grid, n);
            if r.intersects(grid) {
                let font = egui::FontId::proportional(11.0);
                let text = painter.layout_no_wrap(n.lyric.shown(), font, Color32::WHITE);
                let at = Pos2::new(r.left() + 1.0, r.bottom());
                // Readable on the notes and lines below.
                let back = Rect::from_min_size(at, text.size()).expand2(egui::vec2(1.0, 0.0));
                painter.rect_filled(back, 0.0, Color32::from_black_alpha(170));
                painter.galley(at, text, Color32::WHITE);
            }
        }
        if let Some(Drag {
            kind: DragKind::Box,
            origin,
            ..
        }) = &self.drag
        {
            if let Some(p) = ui.input(|i| i.pointer.latest_pos()) {
                let r = Rect::from_two_pos(*origin, p);
                painter.rect_filled(r, 0.0, crate::look::mark(v.dark_mode, 20));
                painter.rect_stroke(
                    r,
                    0.0,
                    Stroke::new(1.0, v.strong_text_color()),
                    egui::StrokeKind::Inside,
                );
            }
        }

        let resp = ui.interact(grid, ui.scope_id().with("pr_grid"), Sense::click_and_drag());
        self.hover_tick = resp
            .hover_pos()
            .map(|p| self.view.tick(p.x - grid.left()).max(0.0));
        self.hover_key = resp.hover_pos().map(|p| self.key_at(grid, p.y));
        if let Some(p) = resp.hover_pos() {
            if self.hit(grid, notes, p).is_some_and(|(_, edge)| edge) {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
        }
        let (shift, alt) =
            ui.input(|i| (i.modifiers.shift || i.modifiers.command, i.modifiers.alt));
        // In the drawing tools, Shift/Ctrl+drag on empty space selects instead of drawing.
        let draw = !matches!(self.tool, Tool::Select | Tool::Pitch) && !shift;
        let view = self.view;
        let tick_at = |p: Pos2| view.tick(p.x - grid.left()).max(0.0);
        let mut open_menu = false;
        if resp.secondary_clicked() {
            let p = resp.interact_pointer_pos();
            let bend = p.filter(|_| self.tool == Tool::Pitch);
            let bend = bend.and_then(|p| self.bend_hit(grid, notes, p));
            let hit = p.and_then(|p| self.hit(grid, notes, p)).map(|(i, _)| i);
            if let Some((i, Some(k))) = bend {
                let mut v = clip.notes.clone();
                if let Some(n) = v.get_mut(i) {
                    n.bend.remove(k);
                }
                actions.push(Self::commit(track, clip, v));
            } else if let Some(i) = hit.filter(|_| shift) {
                let mut v = clip.notes.clone();
                if i < v.len() {
                    v.remove(i);
                }
                self.selected.clear();
                actions.push(Self::commit(track, clip, v));
            } else {
                // The menu of the notes, or on an empty spot the "Notes" menu.
                if let Some(i) = hit.filter(|i| !self.selected.contains(i)) {
                    self.select(i, false);
                }
                self.menu_of_notes = hit.is_some();
                open_menu = true;
            }
        }
        let menu = egui::Popup::menu(&resp);
        // A press on the notes that closes the menu does nothing else, up to its release.
        if egui::Popup::is_id_open(ui.ctx(), menu.get_id())
            && resp.hovered()
            && ui.input(|i| i.pointer.primary_pressed())
        {
            self.dismissing = true;
        }
        menu.open_memory(open_menu.then_some(egui::SetOpenCommand::Bool(true)))
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .at_pointer_fixed()
            .show(|ui| {
                if self.menu_of_notes {
                    self.note_menu(ui, track, clip, actions);
                } else {
                    self.note_actions(ui, track, clip, sig, actions);
                }
            });
        if self.dismissing {
            if !ui.input(|i| i.pointer.primary_down()) {
                self.dismissing = false;
            }
            return;
        }
        if resp.clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                match self.hit(grid, notes, p) {
                    Some((i, _)) => self.select(i, shift),
                    None if draw && self.tool != Tool::Draw => {
                        // A stroke of one cell.
                        let at = (tick_at(p), self.key_at(grid, p.y));
                        let line = self.tool == Tool::Line;
                        self.stroke.clear();
                        self.stroke_from = at;
                        let v = self.stroke_to(at, at, line, clip, sig);
                        if v.len() > clip.notes.len() {
                            actions.push(Self::commit(track, clip, v));
                        }
                    }
                    None if draw => {
                        let mut v = clip.notes.clone();
                        let base = v.len();
                        v.extend(self.drawn(tick_at(p), self.key_at(grid, p.y), sig));
                        self.selected = (base..v.len()).collect();
                        actions.push(Self::commit(track, clip, v));
                    }
                    None if !shift => self.selected.clear(),
                    None => {}
                }
            }
        }
        if resp.drag_started_by(egui::PointerButton::Primary) {
            // Where the button went down: the mouse has moved on a little since.
            let pressed = ui.input(|i| i.pointer.press_origin());
            if let Some(p) = pressed.or(resp.interact_pointer_pos()) {
                let mut orig = clip.notes.clone();
                let bend = (self.tool == Tool::Pitch && !shift)
                    .then(|| self.bend_hit(grid, notes, p))
                    .flatten();
                let kind = match (bend, self.hit(grid, notes, p)) {
                    (Some((note, point)), _) => {
                        self.select(note, false);
                        DragKind::Bend { note, point }
                    }
                    (None, Some((i, edge))) => {
                        if !self.selected.contains(&i) {
                            self.select(i, shift);
                        }
                        if let Some(n) = orig.get(i).filter(|_| self.prefs.hear_notes) {
                            actions.push(UiAction::PreviewNote {
                                on: true,
                                key: n.pitch,
                            });
                            self.preview_key = Some(n.pitch);
                        }
                        if edge && alt {
                            DragKind::Stretch { grabbed: i }
                        } else if edge {
                            DragKind::Resize { grabbed: i }
                        } else if alt {
                            // Alt+drag moves copies; the originals stay.
                            let sel = self.sel();
                            let base = orig.len();
                            orig.extend(sel.iter().filter_map(|&j| clip.notes.get(j).copied()));
                            let grabbed = sel.iter().position(|&j| j == i).map_or(i, |k| base + k);
                            self.selected = (base..orig.len()).collect();
                            DragKind::Move { grabbed }
                        } else {
                            DragKind::Move { grabbed: i }
                        }
                    }
                    (None, None) if draw && self.tool != Tool::Draw => {
                        self.stroke.clear();
                        self.stroke_from = (tick_at(p), self.key_at(grid, p.y));
                        self.stroke_at = self.stroke_from;
                        DragKind::Stroke {
                            line: self.tool == Tool::Line,
                        }
                    }
                    (None, None) if draw => {
                        let base = orig.len();
                        orig.extend(self.drawn(tick_at(p), self.key_at(grid, p.y), sig));
                        self.selected = (base..orig.len()).collect();
                        DragKind::Resize { grabbed: base }
                    }
                    (None, None) => {
                        if !shift {
                            self.selected.clear();
                        }
                        DragKind::Box
                    }
                };
                self.drag = Some(Drag {
                    kind,
                    origin: p,
                    at: p,
                    orig,
                    idx: self.sel(),
                });
            }
        }
    }

    /// The scale at `tick` (relative to the clip).
    fn scale_at(&self, tick: i64) -> Option<Scale> {
        let mut spans = self.scale_spans.iter();
        spans.find(|(a, b, _)| (*a..*b).contains(&tick))?.2
    }

    /// The notes a drawing tool adds at `tick` / `key`: one, or a chord.
    fn drawn(&self, tick: f64, key: i32, sig: TimeSig) -> Vec<Note> {
        let one = self.new_note(tick, key, sig);
        let keys = match self.stamp {
            Stamp::Note => return vec![one],
            Stamp::Scale(size) => {
                let scale = self.scale_at(tick as i64).unwrap_or(Scale {
                    root: one.pitch % 12,
                    kind: SCALES[0],
                });
                scale.chord(one.pitch, size)
            }
            Stamp::Shape(i) => {
                let shape = SHAPES.get(i).map_or("", |(_, s)| *s);
                stacked(one.pitch, shape)
            }
        };
        keys.into_iter()
            .map(|pitch| Note { pitch, ..one })
            .collect()
    }

    /// The notes of `stroke`, one stamp per cell; a line stays in the scale.
    fn stroke_notes(&self, stroke: &BTreeMap<i64, i32>, line: bool, step: i64) -> Vec<Note> {
        let mut out = Vec::new();
        for (&start, &key) in stroke {
            let mut pitch = key.clamp(0, 127) as u8;
            if let Some(scale) = self.scale_at(start).filter(|_| line) {
                pitch = scale.snap(pitch, ScaleSnap::Nearest);
            }
            // The start is on the grid already, whatever the grid is.
            let notes = self.drawn(start as f64, i32::from(pitch), TimeSig::default());
            out.extend(notes.into_iter().map(|n| Note {
                start: Tick(start),
                length: Tick(step),
                ..n
            }));
        }
        out
    }

    /// The clip's notes with the stroke from `from` (the start of a line, the last point of
    /// a painted one) on to `to`; its notes are selected.
    fn stroke_to(
        &mut self,
        from: (f64, i32),
        to: (f64, i32),
        line: bool,
        clip: &MidiClip,
        sig: TimeSig,
    ) -> Vec<Note> {
        let step = self.snap.step(sig);
        let start = if line { from } else { self.stroke_from };
        let cells = Cells {
            // Without a grid the cells begin where the stroke did.
            origin: step.map_or(start.0 as i64, |_| 0),
            step: step.unwrap_or(self.last_len).max(note_edit::MIN_NOTE),
            clip_len: clip.length.0,
        };
        note_tools::stroke_cells(&mut self.stroke, from, to, cells);
        let mut notes = clip.notes.clone();
        let new = self.stroke_notes(&self.stroke, line, cells.step);
        let added = note_tools::add_free(&mut notes, &new, cells.clip_len);
        self.selected = added.into_iter().collect();
        notes
    }

    /// Goes on with a stroke of the Paint or Line tool; commits it when the button is up.
    fn stroke_drag(
        &mut self,
        ui: &Ui,
        grid: Rect,
        line: bool,
        (track, clip): (TrackId, &MidiClip),
        sig: TimeSig,
        actions: &mut Vec<UiAction>,
    ) {
        let (pos, down) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down()));
        let to = pos.map_or(self.stroke_at, |p| {
            let tick = self.view.tick(p.x - grid.left()).max(0.0);
            (tick, self.key_at(grid, p.y).clamp(0, 127))
        });
        let from = if line {
            self.stroke.clear();
            self.stroke_from
        } else {
            self.stroke_at
        };
        let notes = self.stroke_to(from, to, line, clip, sig);
        self.stroke_at = to;
        if down {
            self.working = Some(notes);
            return;
        }
        self.working = None;
        self.drag = None;
        self.stroke.clear();
        if notes.len() > clip.notes.len() {
            actions.push(Self::commit(track, clip, notes));
        }
    }

    /// Cuts the selected notes (or all) into rhythm `rhythm`.
    fn chop(
        &mut self,
        track: TrackId,
        clip: &MidiClip,
        sig: TimeSig,
        rhythm: usize,
        actions: &mut Vec<UiAction>,
    ) {
        self.rhythm = rhythm;
        let Some((_, parts)) = RHYTHMS.get(rhythm) else {
            return;
        };
        let step = self.snap.step(sig).unwrap_or(musiton_core::PPQ / 4);
        let (notes, new) = note_tools::chop(&clip.notes, &self.sel_or_all(clip), step, parts);
        // Nothing long enough to cut: no empty undo step.
        if notes.len() > clip.notes.len() {
            self.selected = new.into_iter().collect();
            actions.push(Self::commit(track, clip, notes));
        }
    }

    /// The "Chop" and "Stretch" menus.
    fn shape_menus(
        &mut self,
        ui: &mut Ui,
        track: TrackId,
        clip: &MidiClip,
        sig: TimeSig,
        actions: &mut Vec<UiAction>,
    ) {
        let chop = ui.menu_button("Chop", |ui| {
            for (i, (name, _)) in RHYTHMS.iter().enumerate() {
                if ui.button(*name).clicked() {
                    self.chop(track, clip, sig, i, actions);
                    ui.close();
                }
            }
        });
        chop.response.on_hover_text(
            "Cuts the selected notes (or all) into a rhythm of grid steps (C: the last one again)",
        );
        let stretch = ui.menu_button("Stretch", |ui| {
            for (name, old, new) in [
                ("Half as long", 2, 1),
                ("2/3 (to triplets)", 3, 2),
                ("1 1/2 times (from triplets)", 2, 3),
                ("Twice as long", 1, 2),
            ] {
                if ui.button(name).clicked() {
                    let sel = self.sel_or_all(clip);
                    let notes = note_tools::stretched(&clip.notes, &sel, old, new);
                    if notes != clip.notes {
                        actions.push(Self::commit(track, clip, notes));
                    }
                    ui.close();
                }
            }
        });
        stretch.response.on_hover_text(
            "Makes the selected notes (or all) longer or shorter as one phrase, from the first \
             one on (or Alt+drag the right end of a selected note)",
        );
    }

    /// The scale the keys are shaded in, and its root for a scale of its own.
    fn scale_picker(&mut self, ui: &mut Ui) {
        ui.label("Scale");
        let here = self.scale_at(0);
        let label = match (self.scale, here) {
            (ScaleChoice::Off, _) => "Off".to_owned(),
            (ScaleChoice::Song, None) => "Song key (none)".to_owned(),
            (ScaleChoice::Song, Some(s)) => format!("Song key ({})", s.name()),
            (ScaleChoice::Own(s), _) => s.name(),
        };
        egui::ComboBox::from_id_salt("pr_scale")
            .width(150.0)
            .selected_text(label)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.scale, ScaleChoice::Song, "Song key")
                    .on_hover_text("Set it with \"Key\" at the top of the window");
                ui.selectable_value(&mut self.scale, ScaleChoice::Off, "Off");
                // Another scale starts on the root seen so far.
                let root = here.map_or(0, |s| s.root);
                for kind in SCALES {
                    let own = ScaleChoice::Own(Scale { root, kind });
                    ui.selectable_value(&mut self.scale, own, kind.name);
                }
            })
            .response
            .on_hover_text("Highlights the scale's keys; chords are built from it");
        if let ScaleChoice::Own(sc) = &mut self.scale {
            egui::ComboBox::from_id_salt("pr_root")
                .width(48.0)
                .selected_text(KEY_NAMES[usize::from(sc.root % 12)])
                .show_ui(ui, |ui| {
                    for (i, name) in KEY_NAMES.iter().enumerate() {
                        ui.selectable_value(&mut sc.root, i as u8, *name);
                    }
                });
        }
    }

    /// What Draw, Paint and Line add: single notes or chords.
    fn stamp_picker(&mut self, ui: &mut Ui) {
        ui.label("Add");
        egui::ComboBox::from_id_salt("pr_chord")
            .width(105.0)
            .selected_text(self.stamp.label())
            .show_ui(ui, |ui| {
                let scale = [3, 4, 5].map(Stamp::Scale);
                for stamp in std::iter::once(Stamp::Note).chain(scale) {
                    ui.selectable_value(&mut self.stamp, stamp, stamp.label());
                }
                ui.separator();
                for stamp in (0..SHAPES.len()).map(Stamp::Shape) {
                    ui.selectable_value(&mut self.stamp, stamp, stamp.label());
                }
            })
            .response
            .on_hover_text(
                "What Draw, Paint and Line add: single notes, chords from the scale (major \
                 without one), or a chord of your choice on the key you click",
            );
    }

    fn new_note(&self, tick: f64, key: i32, sig: TimeSig) -> Note {
        Note {
            pitch: key.clamp(0, 127) as u8,
            velocity: self.prefs.note_velocity,
            start: self.snap.floor(tick, &Meter::constant(sig)),
            length: Tick(
                self.snap
                    .step(sig)
                    .unwrap_or(self.last_len)
                    .max(note_edit::MIN_NOTE),
            ),
            channel: 0,
            lyric: Default::default(),
            bend: Default::default(),
            skip: 0,
            shade: Default::default(),
        }
    }

    fn select(&mut self, i: usize, additive: bool) {
        if additive {
            if !self.selected.remove(&i) {
                self.selected.insert(i);
            }
        } else {
            self.selected.clear();
            self.selected.insert(i);
        }
    }

    /// The lane with one bar per note: velocity or chance.
    fn level_ui(&mut self, ui: &mut Ui, rect: Rect, notes: &[Note]) {
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, crate::look::gray(ui.visuals(), 16));
        painter.hline(
            rect.x_range(),
            rect.top(),
            Stroke::new(1.0, crate::look::gray(ui.visuals(), 60)),
        );
        for (i, n) in notes.iter().enumerate() {
            let x = rect.left() + self.view.x(n.start.0 as f64);
            if !rect.x_range().contains(x) {
                continue;
            }
            let h = (rect.height() - 4.0) * self.lane.level(n);
            let c = if self.selected.contains(&i) {
                ui.visuals().strong_text_color()
            } else {
                note_color(ui.visuals(), self.color, n.velocity, false)
            };
            painter.line_segment(
                [Pos2::new(x, rect.bottom()), Pos2::new(x, rect.bottom() - h)],
                Stroke::new(3.0, c),
            );
        }
        let resp = ui.interact(rect, ui.scope_id().with("pr_vel"), Sense::drag());
        if resp.drag_started() {
            if let Some(p) = resp.interact_pointer_pos() {
                let near = notes
                    .iter()
                    .enumerate()
                    .map(|(i, n)| (i, (rect.left() + self.view.x(n.start.0 as f64) - p.x).abs()))
                    .filter(|(_, d)| *d < 6.0)
                    .min_by(|a, b| a.1.total_cmp(&b.1));
                if let Some((i, _)) = near {
                    let idx = if self.selected.contains(&i) {
                        self.sel()
                    } else {
                        vec![i]
                    };
                    self.drag = Some(Drag {
                        kind: DragKind::Level { index: i },
                        origin: p,
                        at: p,
                        orig: notes.to_vec(),
                        idx,
                    });
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_drag(
        &mut self,
        ui: &Ui,
        grid: Rect,
        vel: Rect,
        track: TrackId,
        clip: &MidiClip,
        sig: TimeSig,
        actions: &mut Vec<UiAction>,
    ) {
        if let Some(DragKind::Stroke { line }) = self.drag.as_ref().map(|d| d.kind) {
            self.stroke_drag(ui, grid, line, (track, clip), sig, actions);
            return;
        }
        let (pos, down) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down()));
        if let (Some(d), Some(pos)) = (&mut self.drag, pos) {
            d.at = pos;
        }
        let Some(d) = &self.drag else {
            return;
        };
        let p = d.at;
        let dt = f64::from((p.x - d.origin.x) / self.view.px_per_tick);
        let working = match d.kind {
            DragKind::Move { .. } => {
                let dp = self.key_at(grid, p.y) - self.key_at(grid, d.origin.y);
                Some(note_edit::moved(
                    &d.orig,
                    &d.idx,
                    dt,
                    dp,
                    self.snap,
                    &Meter::constant(sig),
                ))
            }
            DragKind::Resize { grabbed } => Some(note_edit::resized(
                &d.orig,
                &d.idx,
                grabbed,
                dt,
                self.snap,
                &Meter::constant(sig),
            )),
            DragKind::Stretch { grabbed } => {
                let starts = d.idx.iter().filter_map(|&i| d.orig.get(i));
                let first = starts.map(|n| n.start.0).min().unwrap_or(0);
                let end = d.orig.get(grabbed).map_or(0, |n| n.start.0 + n.length.0);
                let to = self.snap.round(end as f64 + dt, &Meter::constant(sig)).0;
                let new = (to - first).max(note_edit::MIN_NOTE);
                Some(note_tools::stretched(&d.orig, &d.idx, end - first, new))
            }
            DragKind::Level { .. } => {
                let level = ((vel.bottom() - p.y) / (vel.height() - 4.0)).clamp(0.0, 1.0);
                let mut out = d.orig.clone();
                for &i in &d.idx {
                    if let Some(n) = out.get_mut(i) {
                        self.lane.set_level(n, level);
                    }
                }
                Some(out)
            }
            DragKind::Bend { note, point } => {
                let free = ui.input(|i| i.modifiers.alt);
                let mut out = d.orig.clone();
                if let Some(n) = out.get_mut(note) {
                    n.bend = self.bend_to(grid, n, point, p, free);
                }
                Some(out)
            }
            DragKind::Box | DragKind::Stroke { .. } => None,
        };
        if down {
            self.working = working;
            return;
        }
        let Some(d) = self.drag.take() else {
            return;
        };
        self.working = None;
        if let Some(old) = self.preview_key.take() {
            actions.push(UiAction::PreviewNote {
                on: false,
                key: old,
            });
        }
        match d.kind {
            DragKind::Box => {
                let r = Rect::from_two_pos(d.origin, p);
                let t0 = self.view.tick(r.left() - grid.left()) as i64;
                let t1 = self.view.tick(r.right() - grid.left()) as i64;
                let p1 = self.key_at(grid, r.top()).clamp(0, 127) as u8;
                let p0 = self.key_at(grid, r.bottom()).clamp(0, 127) as u8;
                self.selected
                    .extend(note_edit::in_rect(&clip.notes, t0, t1, p0, p1));
            }
            DragKind::Resize { grabbed } => {
                if let Some(n) = working.as_ref().and_then(|w| w.get(grabbed)) {
                    self.last_len = n.length.0;
                }
                if let Some(w) = working {
                    actions.push(Self::commit(track, clip, w));
                }
            }
            _ => {
                // An Alt+drag that did not move leaves no stacked copies behind.
                let unmoved = working
                    .as_ref()
                    .is_some_and(|w| d.idx.iter().all(|&i| w.get(i) == d.orig.get(i)));
                if unmoved {
                    self.selected.retain(|&i| i < clip.notes.len());
                    return;
                }
                if let Some(w) = working.filter(|w| *w != clip.notes) {
                    actions.push(Self::commit(track, clip, w));
                }
            }
        }
    }
}

/// The scales `choice` shows over a clip at `start` of `length`, as (start, end, scale)
/// relative to it; together they cover everything.
fn scale_spans(
    choice: ScaleChoice,
    keys: &SongKeys,
    start: Tick,
    length: Tick,
) -> Vec<(i64, i64, Option<Scale>)> {
    let all = |scale| vec![(i64::MIN / 4, i64::MAX / 4, scale)];
    match choice {
        ScaleChoice::Off => all(None),
        ScaleChoice::Own(s) => all(Some(s)),
        ScaleChoice::Song => {
            let mut spans = all(keys.at(start));
            let mut at = start;
            while let Some(next) = keys.next_after(at).filter(|n| n.0 < start.0 + length.0) {
                if let Some(last) = spans.last_mut() {
                    last.1 = next.0 - start.0;
                }
                spans.push((next.0 - start.0, i64::MAX / 4, keys.at(next)));
                at = next;
            }
            spans
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scale_follows_the_song_key_through_the_clip() {
        let mark = |tick, root| musiton_core::scale::KeyMark {
            tick: Tick(tick),
            root,
            scale: 0,
        };
        let keys = SongKeys::from(vec![
            mark(0, 0),
            mark(960, 2),
            mark(1_920, 4),
            mark(9_600, 5),
        ]);
        let spans = |choice| scale_spans(choice, &keys, Tick(1_000), Tick(3_840));
        let roots: Vec<_> = spans(ScaleChoice::Song)
            .iter()
            .map(|(a, _, s)| ((*a).max(0), s.map(|s| s.root)))
            .collect();
        // The key before the clip counts at its start, one after its end does not show.
        assert_eq!(roots, [(0, Some(2)), (920, Some(4))]);
        let mut roll = PianoRoll {
            stamp: Stamp::Scale(3),
            scale_spans: spans(ScaleChoice::Song),
            ..PianoRoll::default()
        };
        assert_eq!(roll.scale_at(919).map(|s| s.root), Some(2));
        assert_eq!(roll.scale_at(920).map(|s| s.root), Some(4));
        // F sharp: a chord of D major before the change, of E major after it.
        let sig = TimeSig::default();
        let chord = |roll: &PianoRoll, tick| -> Vec<u8> {
            let notes = roll.drawn(tick, 66, sig);
            notes.iter().map(|n| n.pitch).collect()
        };
        assert_eq!(chord(&roll, 0.0), [66, 69, 73]);
        assert_eq!(chord(&roll, 1_000.0), [66, 69, 73]);
        // A chord of its own does not care about the scale.
        roll.stamp = Stamp::Shape(1);
        assert_eq!(roll.stamp.label(), "Minor");
        assert_eq!(chord(&roll, 0.0), [66, 69, 73]);
        assert_eq!(chord(&roll, 1_000.0), [66, 69, 73]);
        roll.stamp = Stamp::Scale(3);
        roll.scale_spans = spans(ScaleChoice::Off);
        assert_eq!(roll.scale_at(0), None);
        assert_eq!(chord(&roll, 0.0), [66, 70, 73]);
    }
}
