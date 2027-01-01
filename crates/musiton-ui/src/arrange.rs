//! Arrangement view: toolbar, bar/beat ruler, track headers and timeline lanes.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use egui::{Align2, Color32, FontId, Key, Pos2, Rect, Sense, Stroke, Ui, UiBuilder};
use musiton_core::audio::Peaks;
use musiton_core::ids::{AssetId, ClipId, LinkId, TrackId};
use musiton_core::params::ParamInfo;
use musiton_core::{Meter, TempoMap, TempoPoint, Tick};
use musiton_project::{
    AudioClip, AutoMode, AutoPoint, AutomationLane, ChannelStrip, Clip, DeviceKind, Edit, MidiClip,
    ParamTarget, Project, Track, TrackKind,
};

use crate::accompany_view;
use crate::clip_view::{paint_clip, ClipPaint, TITLE_HEIGHT};
use crate::icons::{Icon, IconButton};
use crate::keymap::{self, Command};
use crate::view::TimelineView;
use crate::{SliceTo, UiAction};
use musiton_project::clip_edit;
use musiton_project::comp;
use musiton_project::links;
use musiton_project::snap::Snap;

/// Width of the track header column.
pub const HEADER_WIDTH: f32 = 220.0;
/// Height of the ruler.
pub const RULER_HEIGHT: f32 = 26.0;

/// Colours given to new tracks in turn.
pub const TRACK_COLORS: [[u8; 3]; 8] = [
    [231, 76, 60],
    [230, 126, 34],
    [241, 196, 15],
    [46, 204, 113],
    [26, 188, 156],
    [52, 152, 219],
    [155, 89, 182],
    [236, 112, 160],
];

/// A new empty track of `kind` named `name`, with a fresh id from `project` and the colour
/// for track number `n` (usually `project.tracks.len()`, where it is added).
pub fn new_track(project: &mut Project, name: String, kind: TrackKind, n: usize) -> Track {
    Track {
        id: TrackId(project.alloc_id()),
        name,
        kind,
        color: TRACK_COLORS[n % TRACK_COLORS.len()],
        ..Track::default()
    }
}

/// The snowflake of a frozen track; `fits` = its rendering is played.
fn frozen_mark(ui: &mut Ui, fits: bool) -> egui::Response {
    let (color, text) = if fits {
        let text = "Frozen: plays a rendering to save CPU. Click to unfreeze";
        (Color32::from_rgb(120, 200, 255), text)
    } else {
        let text = "Frozen, but tempo or key have changed since: it plays its devices. \
                    Click to unfreeze, then freeze it again";
        (crate::MUTE_COLOR, text)
    };
    let button = IconButton::new(Icon::Snowflake, "Unfreeze").color(color);
    ui.add(button).on_hover_text(text)
}

/// One vertical grid line in the timeline.
#[derive(Clone, Copy)]
struct GridLine {
    x: f32,
    /// 0 = snap subdivision, 1 = beat, 2 = bar, 3 = labelled bar.
    level: u8,
    bar: i64,
}

/// Per-frame inputs of the arrangement view.
pub struct ArrangeInput<'a> {
    /// Song position in ticks.
    pub playhead: Option<f64>,
    /// Whether the transport runs.
    pub playing: bool,
    /// Waveform peaks of loaded audio files.
    pub peaks: &'a HashMap<AssetId, Arc<Peaks>>,
    /// What each track can automate: (target, name, parameter scale).
    pub auto_targets: &'a HashMap<TrackId, Vec<AutoTarget>>,
    /// Current RMS level (linear, left/right) per track, for the header meters.
    pub levels: &'a HashMap<TrackId, [f32; 2]>,
    /// Tempo (BPM) of audio files, where it is clear.
    pub file_tempo: &'a HashMap<AssetId, f64>,
}

/// An automatable parameter: (target, display name, scale).
pub type AutoTarget = (ParamTarget, String, ParamInfo);

/// An automation point being dragged (previewed; committed on release).
#[derive(Debug, Clone)]
struct AutoDrag {
    track: TrackId,
    target: ParamTarget,
    /// Index of the dragged point, or of the segment's left point when bending.
    index: usize,
    bend: bool,
    origin: Pos2,
    orig: Vec<AutoPoint>,
}

/// What a clip drag changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragKind {
    Move,
    TrimStart,
    TrimEnd,
    FadeIn,
    FadeOut,
    /// Alt+drag of the right edge: copies of the clip fill the dragged length.
    Repeat,
    /// Alt+drag of the clips: linked copies of them.
    LinkedCopy,
}

/// A clip drag in progress (previewed; committed as one edit on release).
#[derive(Debug)]
struct ClipDrag {
    kind: DragKind,
    origin: Pos2,
    /// Current pointer offset in ticks and rows.
    delta_ticks: f64,
    delta_rows: isize,
    /// (track index, clip) of every dragged clip as it was when the drag started.
    items: Vec<(usize, Clip)>,
}

/// State of the arrangement view.
#[derive(Debug, Default)]
pub struct Arrange {
    /// Zoom and horizontal scroll.
    pub view: TimelineView,
    /// Snap grid.
    pub snap: Snap,
    /// Scroll with the playhead while playing.
    pub follow: bool,
    /// Follow smoothly (playhead held at a third of the view) instead of page by page.
    pub smooth_follow: bool,
    /// Selected track.
    pub selected: Option<TrackId>,
    /// Selected clips.
    pub selected_clips: HashSet<ClipId>,
    renaming: Option<(TrackId, String)>,
    drag: Option<ClipDrag>,
    /// Sample rates of the loaded audio files (updated per frame).
    rates: HashMap<AssetId, f64>,
    /// Actions produced inside popups (collected, returned at the end of the frame).
    pending: Vec<UiAction>,
    /// A MIDI clip to create (track, start, length) once the project is mutable again.
    pending_clip: Option<(TrackId, Tick, Tick)>,
    /// "Consolidate selected clips" was chosen in a clip's menu.
    pending_consolidate: bool,
    /// These clips get linked copies / are unlinked (chosen in a clip's menu).
    pending_linked_copy: Vec<ClipId>,
    pending_unlink: Vec<ClipId>,
    /// Links with more than one clip, and those of the selected clips (updated per frame).
    links: HashSet<LinkId>,
    selected_links: HashSet<LinkId>,
    /// Display names of the built-in instruments by type id (filled by the app), shown in
    /// the track headers.
    pub instrument_names: HashMap<&'static str, &'static str>,
    /// Show and edit automation instead of clips.
    pub automation_view: bool,
    /// The lane shown per track in automation view.
    auto_target: HashMap<TrackId, ParamTarget>,
    auto_drag: Option<AutoDrag>,
    /// Automatable parameters per track (copied from the input each frame).
    targets: HashMap<TrackId, Vec<AutoTarget>>,
    /// Rubber-band selection in progress: start point and the selection it adds to.
    box_select: Option<(Pos2, HashSet<ClipId>)>,
    /// Screen rectangles of the clips drawn this frame (for rubber-band selection).
    clip_rects: Vec<(ClipId, Rect)>,
    /// Folder tracks shown closed (their tracks are hidden).
    collapsed: HashSet<TrackId>,
    /// Show the tempo lane under the ruler.
    pub show_tempo: bool,
    /// Whether the chord lane is shown.
    pub show_chords: bool,
    chord_lane: crate::chord_lane::ChordLane,
    part_lane: crate::part_lane::PartLane,
    /// The popup of the key flags in the ruler.
    key_popup: crate::key_edit::KeyPopup,
    /// Where the ruler was last right-clicked (for "Key change here").
    ruler_click: Option<(Tick, Pos2)>,
    /// Show the takes of audio tracks as rows under them (comping).
    pub show_takes: bool,
    /// "Load" in the "View" menu was clicked (the app opens the window and resets this).
    pub open_load: bool,
    /// Take swipe in progress: track, take, start tick.
    take_drag: Option<(TrackId, AssetId, f64)>,
    /// A comp to apply once the project is mutable again: track, take, range.
    pending_comp: Option<(TrackId, AssetId, Tick, Tick)>,
    /// Tempo point being dragged: its index and the BPM range of the lane at drag start.
    tempo_drag: Option<(usize, f64, f64)>,
    /// Clips copied with Ctrl+C: (track they came from, clip).
    clipboard: Vec<(TrackId, Clip)>,
}

impl Arrange {
    /// New view with follow on.
    pub fn new() -> Self {
        Self {
            follow: true,
            smooth_follow: true,
            ..Self::default()
        }
    }

    /// Draws the view. `playhead` is the song position in ticks.
    /// Id allocation for new tracks happens directly on `project` (ids are never undone);
    /// all other changes come back as actions.
    pub fn ui(
        &mut self,
        ui: &mut Ui,
        project: &mut Project,
        input: &ArrangeInput,
    ) -> Vec<UiAction> {
        let ArrangeInput {
            playhead, playing, ..
        } = *input;
        let mut actions = Vec::new();
        self.targets.clone_from(input.auto_targets);
        let rates = input.peaks.iter();
        self.rates = rates
            .map(|(id, p)| (*id, f64::from(p.sample_rate.max(1))))
            .collect();
        if keymap::pressed(ui.ctx(), Command::Automation) {
            self.automation_view = !self.automation_view;
        }
        self.shortcuts(ui, project, playhead, &mut actions);
        self.toolbar(ui, project, &mut actions);
        self.links = links::active(project);
        let selected = project.tracks.iter().flat_map(|t| &t.clips);
        let selected = selected.filter(|c| self.selected_clips.contains(&c.id()));
        let selected = selected.filter_map(Clip::link);
        self.selected_links = selected.filter(|l| self.links.contains(l)).collect();

        let full = ui.available_rect_before_wrap();
        let lane_left = full.left() + HEADER_WIDTH;
        let lane_width = (full.width() - HEADER_WIDTH).max(1.0);

        // Wheel: Ctrl = zoom, horizontal (Shift) = scroll in time. Vertical is the scroll area's.
        if ui.rect_contains_pointer(full) {
            let pinch = crate::view::pinch(ui.ctx());
            let (zoom, dx, pointer) = ui.input(|i| {
                (
                    i.zoom_delta() * pinch,
                    i.smooth_scroll_delta.x,
                    i.pointer.hover_pos(),
                )
            });
            if zoom != 1.0 {
                let anchor = pointer.map_or(0.0, |p| p.x - lane_left).max(0.0);
                self.view.zoom(zoom, anchor);
            }
            if dx != 0.0 {
                self.view.scroll_px(-dx);
            }
        }
        if playing && self.follow {
            if let Some(t) = playhead {
                if self.smooth_follow {
                    self.view.glide(t, lane_width);
                } else {
                    self.view.follow(t, lane_width);
                }
            }
        }

        let grid = self.grid(&project.meter(), lane_width);
        self.ruler(
            ui,
            project,
            &grid,
            lane_left,
            lane_width,
            playhead,
            &mut actions,
        );

        self.part_lane.show(
            ui,
            project,
            &self.view,
            self.snap,
            lane_left,
            playhead,
            &mut actions,
        );
        if self.show_chords {
            self.chord_lane.show(
                ui,
                project,
                &self.view,
                self.snap,
                lane_left,
                playhead,
                &mut actions,
            );
        }
        if self.show_tempo {
            self.tempo_lane(ui, project, lane_left, playhead, &mut actions);
        }

        let preview = self.preview(project);
        let rows = self.rows(project);
        self.clip_rects.clear();
        let mut new_track_drop = None;
        // Rows touch each other (each leaves a thin gap itself), so that a drag over n rows
        // is n times the row height.
        let gap = std::mem::take(&mut ui.spacing_mut().item_spacing.y);
        let row_height = crate::prefs::get(ui.ctx()).track_height;
        egui::ScrollArea::vertical()
            .id_salt("tracks")
            .auto_shrink([false, false])
            .show_rows(ui, row_height, rows.len(), |ui, range| {
                for r in range {
                    let Some(&(i, kind)) = rows.get(r) else {
                        continue;
                    };
                    let Some(track) = project.tracks.get(i) else {
                        continue;
                    };
                    let row = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), row_height),
                        Sense::hover(),
                    );
                    let header =
                        Rect::from_min_size(row.0.min, egui::vec2(HEADER_WIDTH, row_height));
                    let lane =
                        Rect::from_min_max(Pos2::new(header.right(), row.0.top()), row.0.max);
                    if let RowKind::Take(asset, n) = kind {
                        self.take_lane(ui, track, asset, n, (header, lane), &grid, project);
                        continue;
                    }
                    if let RowKind::Lane(target) = kind {
                        let rects = (header, lane);
                        self.extra_lane(
                            ui,
                            track,
                            target,
                            rects,
                            &grid,
                            playhead,
                            project,
                            &mut actions,
                        );
                        continue;
                    }
                    let indent = FOLDER_INDENT * project.depth(track.id) as f32;
                    let header = Rect::from_min_max(
                        Pos2::new(header.left() + indent, header.top()),
                        header.max,
                    );
                    self.header(ui, i, track, project, header, &mut actions);
                    if let Some(level) = input.levels.get(&track.id) {
                        header_meter(ui, header, *level);
                    }
                    let lane_input = LaneInput {
                        index: i,
                        grid: &grid,
                        playhead,
                        preview: &preview,
                        arrange: input,
                        project,
                    };
                    self.lane(ui, track, lane, &lane_input, &mut actions);
                }
                let rest = ui.available_rect_before_wrap();
                if rest.height() > 0.0 {
                    let r = ui.allocate_rect(rest, Sense::click());
                    if r.clicked() {
                        self.selected = None;
                        self.selected_clips.clear();
                    }
                    if let Some(path) = r.dnd_release_payload::<PathBuf>() {
                        new_track_drop = Some((vec![(*path).clone()], r.interact_pointer_pos()));
                    }
                    if let Some(drop) = r.dnd_release_payload::<crate::DeviceDrop>() {
                        actions.push(UiAction::DropDevice {
                            track: None,
                            drop: (*drop).clone(),
                        });
                    }
                    if r.contains_pointer() {
                        new_track_drop = new_track_drop.take().or_else(|| {
                            let files = dropped_files(ui);
                            (!files.is_empty())
                                .then(|| (files, ui.input(|i| i.pointer.latest_pos())))
                        });
                    }
                }
            });
        ui.spacing_mut().item_spacing.y = gap;
        if let Some((files, pos)) = new_track_drop {
            let tick = pos.map_or(0.0, |p| self.view.tick(p.x - lane_left).max(0.0));
            actions.push(UiAction::Import {
                files,
                track: None,
                at: self.snap.round(tick, &project.meter()),
            });
        }
        self.update_box_select(ui);
        self.update_drag(ui, project, &mut actions);
        if let Some((track, take, t0, t1)) = self.pending_comp.take() {
            if let Some(t) = project.track(track).cloned() {
                let song = f64::from(project.sample_rate);
                let rate = |id| self.rates.get(&id).copied().unwrap_or(song);
                let tempo = project.tempo.clone();
                let mut next = || ClipId(project.alloc_id());
                if let Some(new) = comp::comp(&t.clips, take, (t0, t1), &tempo, &rate, &mut next) {
                    actions.push(UiAction::Edit {
                        edit: comp::edits(&t, &new),
                        merge: false,
                    });
                }
            }
        }
        if let Some((track, start, length)) = self.pending_clip.take() {
            let clip = ClipId(project.alloc_id());
            actions.push(UiAction::Edit {
                edit: Edit::AddClip {
                    track,
                    clip: Some(Clip::Midi(musiton_project::MidiClip {
                        id: clip,
                        start,
                        length,
                        notes: Vec::new(),
                        cc: Vec::new(),
                        link: None,
                        accompany: None,
                    })),
                },
                merge: false,
            });
            actions.push(UiAction::OpenEditor {
                track,
                clip,
                full: false,
            });
            self.selected_clips = [clip].into_iter().collect();
        }
        if std::mem::take(&mut self.pending_consolidate) {
            let list = self.selected_clip_list(project);
            actions.extend(consolidate(project, &list));
        }
        let ids = std::mem::take(&mut self.pending_linked_copy);
        let clips = clip_list(project, |id| ids.contains(&id));
        self.duplicate_linked(project, &clips, &mut actions);
        let ids = std::mem::take(&mut self.pending_unlink);
        let edits = links::unlink(project, &clip_list(project, |id| ids.contains(&id)));
        if !edits.is_empty() {
            actions.push(batch(edits));
        }
        actions.append(&mut self.pending);
        actions
    }

    /// Clips as they would be after the current drag: (track index, clip).
    fn preview(&self, project: &Project) -> Vec<(usize, Clip)> {
        let Some(d) = &self.drag else {
            return Vec::new();
        };
        let meter = project.meter();
        d.items
            .iter()
            .flat_map(|(ti, c)| {
                let sr = self.rate(project, c);
                if d.kind == DragKind::Repeat {
                    let until = self.snap.round(c.end().0 as f64 + d.delta_ticks, &meter);
                    let copies = clip_edit::repeats(c, until, &project.tempo, sr);
                    return std::iter::once(c.clone())
                        .chain(copies)
                        .map(|c| (*ti, c))
                        .collect::<Vec<_>>();
                }
                if d.kind == DragKind::LinkedCopy {
                    let copy = clip_edit::moved(c, d.delta_ticks, self.snap, &meter);
                    return vec![(*ti, c.clone()), (self.drop_row(project, d, *ti), copy)];
                }
                let tempo = &project.tempo;
                let at = c.start().0 as f64 + d.delta_ticks;
                let clip = match d.kind {
                    DragKind::Move | DragKind::LinkedCopy => {
                        clip_edit::moved(c, d.delta_ticks, self.snap, &meter)
                    }
                    DragKind::TrimStart => {
                        clip_edit::trimmed_start(c, d.delta_ticks, self.snap, &meter, tempo, sr)
                    }
                    DragKind::TrimEnd | DragKind::Repeat => {
                        clip_edit::trimmed_end(c, d.delta_ticks, self.snap, &meter, tempo, sr, None)
                    }
                    DragKind::FadeIn => {
                        let fade_end = match c {
                            Clip::Audio(a) => (a.start.0 + a.fade_in.0) as f64,
                            Clip::Midi(_) => at,
                        };
                        clip_edit::with_fade_in(c, fade_end + d.delta_ticks)
                    }
                    DragKind::FadeOut => {
                        let fade_start = match c {
                            Clip::Audio(a) => (a.start.0 + a.length.0 - a.fade_out.0) as f64,
                            Clip::Midi(_) => at,
                        };
                        clip_edit::with_fade_out(c, fade_start + d.delta_ticks)
                    }
                };
                let row = if d.kind == DragKind::Move {
                    self.drop_row(project, d, *ti)
                } else {
                    *ti
                };
                vec![(row, clip)]
            })
            .collect()
    }

    /// The track (index) a clip dragged from track `from` lands on: clips only move between
    /// tracks of the same kind.
    fn drop_row(&self, project: &Project, d: &ClipDrag, from: usize) -> usize {
        let last = project.tracks.len().saturating_sub(1) as isize;
        let row = (from as isize + d.delta_rows).clamp(0, last) as usize;
        let kind = |i: usize| project.tracks.get(i).map(|t| t.kind);
        if kind(row) == kind(from) {
            row
        } else {
            from
        }
    }

    /// Follows the pointer while a clip drag runs and commits it on release.
    fn update_drag(&mut self, ui: &Ui, project: &mut Project, actions: &mut Vec<UiAction>) {
        let Some(d) = &mut self.drag else {
            return;
        };
        let (pos, down) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down()));
        if let Some(p) = pos {
            d.delta_ticks = f64::from((p.x - d.origin.x) / self.view.px_per_tick);
            d.delta_rows =
                ((p.y - d.origin.y) / crate::prefs::get(ui.ctx()).track_height).round() as isize;
        }
        if down {
            return;
        }
        let preview = self.preview(project);
        let Some(d) = self.drag.take() else {
            return;
        };
        if d.kind == DragKind::LinkedCopy {
            // The preview holds each clip followed by its copy.
            let copies = preview.into_iter().skip(1).step_by(2);
            let moved = copies.zip(&d.items);
            let copies: Vec<(TrackId, Clip)> = moved
                .filter(|((to, copy), (from, c))| to != from || copy != c)
                .filter_map(|((to, copy), _)| Some((project.tracks.get(to)?.id, copy)))
                .collect();
            self.add_linked_copies(project, &copies, |_| {}, actions);
            return;
        }
        let mut edits = Vec::new();
        if d.kind == DragKind::Repeat {
            // The preview holds each clip followed by its copies; the copies are new clips.
            for (row, mut copy) in preview {
                let Some(track) = project.tracks.get(row).map(|t| t.id) else {
                    continue;
                };
                if d.items
                    .iter()
                    .any(|(_, c)| c.id() == copy.id() && *c == copy)
                {
                    continue;
                }
                let id = ClipId(project.alloc_id());
                copy.set_id(id);
                edits.push(Edit::AddClip {
                    track,
                    clip: Some(copy),
                });
            }
            if !edits.is_empty() {
                actions.push(batch(edits));
            }
            return;
        }
        for ((from_i, old), (to_i, new)) in d.items.iter().zip(preview) {
            let (Some(from), Some(to)) = (project.tracks.get(*from_i), project.tracks.get(to_i))
            else {
                continue;
            };
            if from.id != to.id {
                edits.push(Edit::MoveClipToTrack {
                    clip: old.id(),
                    from: from.id,
                    to: to.id,
                    index: None,
                });
            }
            if new != *old {
                edits.push(Edit::ReplaceClip {
                    track: to.id,
                    clip: new,
                });
            }
        }
        if !edits.is_empty() {
            actions.push(UiAction::Edit {
                edit: Edit::Batch(edits),
                merge: false,
            });
        }
    }

    /// (track id, clip) of every selected clip.
    fn selected_clip_list(&self, project: &Project) -> Vec<(TrackId, Clip)> {
        clip_list(project, |id| self.selected_clips.contains(&id))
    }

    /// Adds linked copies of `clips` (see [`links::linked_copies`]) and selects them.
    fn add_linked_copies(
        &mut self,
        project: &mut Project,
        clips: &[(TrackId, Clip)],
        place: impl FnMut(&mut Clip),
        actions: &mut Vec<UiAction>,
    ) {
        if clips.is_empty() {
            return;
        }
        let (edits, ids) = links::linked_copies(project, clips, place);
        self.selected_clips = ids.into_iter().collect();
        actions.push(batch(edits));
    }

    /// Puts a linked copy after each of `clips`.
    fn duplicate_linked(
        &mut self,
        project: &mut Project,
        clips: &[(TrackId, Clip)],
        actions: &mut Vec<UiAction>,
    ) {
        self.add_linked_copies(project, clips, |c| c.set_start(c.end()), actions);
    }

    fn toolbar(&mut self, ui: &mut Ui, project: &mut Project, actions: &mut Vec<UiAction>) {
        ui.horizontal(|ui| {
            for (label, kind) in [
                ("+ Audio", TrackKind::Audio),
                ("+ Instrument", TrackKind::Instrument),
                ("+ Bus", TrackKind::Bus),
                ("+ Folder", TrackKind::Folder),
            ] {
                if ui.button(label).clicked() {
                    actions.push(self.add_track(project, kind));
                }
            }
            ui.separator();
            ui.label("Snap");
            egui::ComboBox::from_id_salt("snap")
                .width(60.0)
                .selected_text(self.snap.label())
                .show_ui(ui, |ui| {
                    for s in Snap::ALL {
                        ui.selectable_value(&mut self.snap, s, s.label());
                    }
                });
            egui::containers::menu::MenuButton::new("View")
                .config(
                    egui::containers::menu::MenuConfig::new()
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
                )
                .ui(ui, |ui| self.view_menu(ui))
                .0
                .on_hover_text("Automation, chords, tempo, takes and following the playhead");
            ui.separator();
            if ui
                .button("−")
                .on_hover_text("Zoom out (Ctrl+wheel)")
                .clicked()
            {
                self.view.zoom(0.5, 0.0);
            }
            if ui
                .button("+")
                .on_hover_text("Zoom in (Ctrl+wheel)")
                .clicked()
            {
                self.view.zoom(2.0, 0.0);
            }
        });
    }

    /// What the arrangement shows (the "View" menu).
    fn view_menu(&mut self, ui: &mut Ui) {
        ui.checkbox(&mut self.automation_view, "Automation")
            .on_hover_text(keymap::hint(
                ui.ctx(),
                "Show and edit automation",
                Command::Automation,
            ));
        ui.checkbox(&mut self.show_chords, "Chords")
            .on_hover_text("Show the chord lane: chord symbols the piano roll follows");
        ui.checkbox(&mut self.show_tempo, "Tempo")
            .on_hover_text("Show the tempo lane: tempo changes and ramps");
        ui.checkbox(&mut self.show_takes, "Takes").on_hover_text(
            "Show recorded takes under their tracks: drag over a take to use it there",
        );
        ui.separator();
        ui.checkbox(&mut self.follow, "Follow the playhead");
        ui.add_enabled_ui(self.follow, |ui| {
            ui.radio_value(&mut self.smooth_follow, true, "Smooth (playhead stays put)");
            ui.radio_value(&mut self.smooth_follow, false, "Page by page");
        });
        ui.separator();
        if ui
            .button("Load (CPU and graphics)")
            .on_hover_text("What each track and effect costs, in a window of its own")
            .clicked()
        {
            self.open_load = true;
            ui.close();
        }
    }

    /// Builds the edit that adds a track of `kind` after the selected one (or at the end).
    fn add_track(&mut self, project: &mut Project, kind: TrackKind) -> UiAction {
        let n = project.tracks.iter().filter(|t| t.kind == kind).count() + 1;
        let base = match kind {
            TrackKind::Audio => "Audio",
            TrackKind::Instrument => "Instrument",
            TrackKind::Bus => "Bus",
            TrackKind::Folder => "Folder",
        };
        let index = self
            .selected
            .and_then(|s| project.track_index(s))
            .map_or(project.tracks.len(), |i| i + 1);
        // New tracks go into the selected folder (or the folder of the selected track).
        let parent = self.selected.and_then(|s| {
            let t = project.track(s)?;
            if t.kind == TrackKind::Folder {
                Some(t.id)
            } else {
                t.parent
            }
        });
        let count = project.tracks.len();
        let track = Track {
            parent,
            ..new_track(project, format!("{base} {n}"), kind, count)
        };
        self.selected = Some(track.id);
        UiAction::Edit {
            edit: Edit::AddTrack {
                index,
                track: Some(track),
            },
            merge: false,
        }
    }

    /// Sample rate of the file `clip` plays.
    fn rate(&self, project: &Project, clip: &Clip) -> f64 {
        let song = f64::from(project.sample_rate);
        clip_edit::clip_rate(clip, &|id| self.rates.get(&id).copied().unwrap_or(song))
    }

    fn shortcuts(
        &mut self,
        ui: &mut Ui,
        project: &mut Project,
        playhead: Option<f64>,
        actions: &mut Vec<UiAction>,
    ) {
        if crate::text_input_focused(ui.ctx()) {
            return;
        }
        let ctx = ui.ctx().clone();
        let shortcut = |command| keymap::pressed(&ctx, command);
        if shortcut(Command::AddInstrumentTrack) {
            actions.push(self.add_track(project, TrackKind::Instrument));
        } else if shortcut(Command::AddAudioTrack) {
            actions.push(self.add_track(project, TrackKind::Audio));
        }
        if shortcut(Command::DuplicateTrack) {
            if let Some(sel) = self.selected.filter(|s| project.track(*s).is_some()) {
                actions.push(UiAction::DuplicateTrack(sel));
            }
            return;
        }
        if shortcut(Command::ZoomToFit) {
            let width = (ui.available_width() - HEADER_WIDTH).max(1.0);
            self.zoom_to_fit(project, width);
        }
        let linked = shortcut(Command::PasteLinked);
        if linked || crate::take_paste(ui) {
            self.paste(project, playhead, linked, actions);
            return;
        }
        let clips = self.selected_clip_list(project);
        if !clips.is_empty() {
            let cut = crate::take_cut(ui);
            if cut || crate::take_copy(ui) {
                crate::mark_clipboard(ui.ctx(), "clips");
                if cut {
                    let edits = clips
                        .iter()
                        .map(|(t, c)| Edit::RemoveClip {
                            track: *t,
                            clip: c.id(),
                            removed: None,
                        })
                        .collect();
                    actions.push(batch(edits));
                    self.selected_clips.clear();
                }
                self.clipboard = clips;
                return;
            }
            if shortcut(Command::DuplicateLinked) {
                self.duplicate_linked(project, &clips, actions);
                return;
            }
            if shortcut(Command::Unlink) {
                let edits = links::unlink(project, &clips);
                if !edits.is_empty() {
                    actions.push(batch(edits));
                }
                return;
            }
            if shortcut(Command::LoopClips) {
                if let Some((a, b)) = clip_span(clips.iter().map(|(_, c)| c)) {
                    project.loop_enabled = true;
                    actions.push(UiAction::Edit {
                        edit: Edit::SetLoop(Some((Tick(a), Tick(b)))),
                        merge: false,
                    });
                }
                return;
            }
            let sig = project.time_sig;
            let step = self.snap.step(sig).unwrap_or(sig.ticks_per_beat());
            let nudge = if shortcut(Command::MoveLeft) {
                -step
            } else if shortcut(Command::MoveRight) {
                step
            } else {
                0
            };
            if nudge != 0 {
                let edits = clips
                    .iter()
                    .filter(|(_, c)| c.start().0 + nudge >= 0)
                    .map(|(t, c)| {
                        let mut c = c.clone();
                        c.set_start(Tick(c.start().0 + nudge));
                        Edit::ReplaceClip { track: *t, clip: c }
                    })
                    .collect::<Vec<_>>();
                if !edits.is_empty() {
                    actions.push(batch(edits));
                }
                return;
            }
            if shortcut(Command::Delete) {
                let edits = clips
                    .iter()
                    .map(|(t, c)| Edit::RemoveClip {
                        track: *t,
                        clip: c.id(),
                        removed: None,
                    })
                    .collect();
                actions.push(batch(edits));
                self.selected_clips.clear();
                return;
            }
            if shortcut(Command::Duplicate) {
                self.selected_clips.clear();
                let edits = clips
                    .into_iter()
                    .map(|(t, mut c)| {
                        let end = c.end();
                        let id = ClipId(project.alloc_id());
                        c.set_id(id);
                        c.set_start(end);
                        self.selected_clips.insert(id);
                        Edit::AddClip {
                            track: t,
                            clip: Some(c),
                        }
                    })
                    .collect();
                actions.push(batch(edits));
                return;
            }
            if shortcut(Command::Consolidate) {
                actions.extend(consolidate(project, &clips));
                return;
            }
            if shortcut(Command::Split) {
                let at = Tick(playhead.unwrap_or(0.0).round() as i64);
                let mut edits = Vec::new();
                for (t, c) in clips {
                    let id = ClipId(project.next_id);
                    let sr = self.rate(project, &c);
                    if let Some((l, r)) = clip_edit::split(&c, at, id, &project.tempo, sr) {
                        project.alloc_id();
                        edits.push(Edit::ReplaceClip { track: t, clip: l });
                        edits.push(Edit::AddClip {
                            track: t,
                            clip: Some(r),
                        });
                    }
                }
                if !edits.is_empty() {
                    actions.push(batch(edits));
                }
                return;
            }
        }
        let Some(sel) = self.selected.filter(|s| project.track(*s).is_some()) else {
            return;
        };
        if shortcut(Command::Delete) {
            actions.push(UiAction::Edit {
                edit: Edit::RemoveTrack {
                    id: sel,
                    removed: None,
                },
                merge: false,
            });
            self.selected = None;
        }
        if shortcut(Command::RenameTrack) {
            if let Some(t) = project.track(sel) {
                self.renaming = Some((sel, t.name.clone()));
            }
        }
    }

    /// Zooms to the selected clips, or to the whole song when none is selected.
    fn zoom_to_fit(&mut self, project: &Project, width: f32) {
        let selected = self.selected_clip_list(project);
        let span = if selected.is_empty() {
            clip_span(project.tracks.iter().flat_map(|t| &t.clips)).map(|(_, b)| (0, b))
        } else {
            clip_span(selected.iter().map(|(_, c)| c))
        };
        let (a, b) = span.unwrap_or((0, project.meter().bar_tick(4).0));
        self.view.fit(a as f64, b as f64, width);
    }

    /// Pastes the copied clips at the playhead: onto the selected track when they all came
    /// from one track of the same kind, otherwise onto the tracks they came from. `linked`:
    /// as linked copies.
    fn paste(
        &mut self,
        project: &mut Project,
        playhead: Option<f64>,
        linked: bool,
        actions: &mut Vec<UiAction>,
    ) {
        let Some((first, _)) = clip_span(self.clipboard.iter().map(|(_, c)| c)) else {
            return;
        };
        let at = self
            .snap
            .round(playhead.unwrap_or(0.0).max(0.0), &project.meter())
            .0;
        let one_track = self
            .clipboard
            .iter()
            .all(|(t, _)| Some(t) == self.clipboard.first().map(|(t, _)| t));
        let kind = |id: TrackId| project.track(id).map(|t| t.kind);
        let placed: Vec<(TrackId, Clip)> = self
            .clipboard
            .iter()
            .map(|(from, clip)| {
                let target = match self.selected {
                    Some(sel) if one_track && kind(sel).is_some() && kind(sel) == kind(*from) => {
                        sel
                    }
                    _ => *from,
                };
                (target, clip.clone())
            })
            .filter(|(target, _)| kind(*target).is_some())
            .collect();
        if linked {
            let place = |c: &mut Clip| c.set_start(Tick(c.start().0 - first + at));
            self.add_linked_copies(project, &placed, place, actions);
            return;
        }
        let mut edits = Vec::new();
        let mut pasted = HashSet::new();
        for (target, mut c) in placed {
            let id = ClipId(project.alloc_id());
            c.set_id(id);
            c.set_start(Tick(c.start().0 - first + at));
            pasted.insert(id);
            edits.push(Edit::AddClip {
                track: target,
                clip: Some(c),
            });
        }
        if !edits.is_empty() {
            self.selected_clips = pasted;
            actions.push(batch(edits));
        }
    }

    /// Grid lines visible in a lane `width` px wide (bars follow the time signatures).
    fn grid(&self, meter: &Meter, width: f32) -> Vec<GridLine> {
        let view_start = Tick(self.view.scroll.floor() as i64);
        let view_end = Tick(self.view.tick(width).ceil() as i64);
        let label_step = self.view.bar_label_step(meter.sig_at(view_start), 48.0);
        let mut lines = Vec::new();
        for (bar, bar_tick, sig) in meter.bars(view_start, view_end) {
            let bar_ticks = sig.ticks_per_bar();
            let beat_ticks = sig.ticks_per_beat();
            let bar_px = bar_ticks as f32 * self.view.px_per_tick;
            let beat_px = beat_ticks as f32 * self.view.px_per_tick;
            let snap_step = self
                .snap
                .step(sig)
                .filter(|s| *s < beat_ticks && *s as f32 * self.view.px_per_tick >= 14.0);
            let x = self.view.x(bar_tick.0 as f64);
            if bar % label_step == 0 {
                lines.push(GridLine { x, level: 3, bar });
            } else if bar_px >= 6.0 {
                lines.push(GridLine { x, level: 2, bar });
            }
            if beat_px >= 12.0 {
                for b in 0..i64::from(sig.num) {
                    let beat_tick = bar_tick.0 + b * beat_ticks;
                    if b > 0 {
                        lines.push(GridLine {
                            x: self.view.x(beat_tick as f64),
                            level: 1,
                            bar,
                        });
                    }
                    if let Some(step) = snap_step {
                        let mut t = beat_tick + step;
                        while t < beat_tick + beat_ticks {
                            lines.push(GridLine {
                                x: self.view.x(t as f64),
                                level: 0,
                                bar,
                            });
                            t += step;
                        }
                    }
                }
            }
        }
        lines.retain(|l| l.x >= 0.0 && l.x <= width);
        lines
    }

    #[allow(clippy::too_many_arguments)]
    fn ruler(
        &mut self,
        ui: &mut Ui,
        project: &Project,
        grid: &[GridLine],
        lane_left: f32,
        lane_width: f32,
        playhead: Option<f64>,
        actions: &mut Vec<UiAction>,
    ) {
        let (row, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), RULER_HEIGHT),
            Sense::hover(),
        );
        let rect = Rect::from_min_size(
            Pos2::new(lane_left, row.top()),
            egui::vec2(lane_width, RULER_HEIGHT),
        );
        let resp = ui.interact(rect, ui.scope_id().with("ruler"), Sense::click_and_drag());
        if resp.clicked() || resp.dragged() {
            if let Some(p) = resp.interact_pointer_pos() {
                let tick = self.view.tick(p.x - rect.left()).max(0.0);
                actions.push(UiAction::Locate(self.snap.round(tick, &project.meter())));
            }
        }
        if resp.secondary_clicked() {
            self.ruler_click = resp.interact_pointer_pos().map(|p| {
                let tick = self.view.tick(p.x - rect.left()).max(0.0);
                let snap = if self.snap == Snap::Off {
                    Snap::Bar
                } else {
                    self.snap
                };
                (snap.floor(tick, &project.meter()), p)
            });
        }
        resp.context_menu(|ui| {
            let label = if project.keys.is_empty() {
                "Set the song's key…"
            } else {
                "Key change here…"
            };
            if ui.button(label).clicked() {
                if let Some((tick, at)) = self.ruler_click {
                    self.key_popup.open(&project.keys, tick, at);
                }
                ui.close();
            }
            let tip = "Name a part of the song: Intro, Chorus …";
            if ui.button("Song part here…").on_hover_text(tip).clicked() {
                if let Some((tick, at)) = self.ruler_click {
                    self.part_lane.open(project, tick, at);
                }
                ui.close();
            }
        });
        let painter = ui.painter_at(rect);
        let visuals = ui.visuals();
        painter.rect_filled(rect, 0.0, visuals.extreme_bg_color);

        if let Some((a, b)) = project.loop_range {
            let x0 = rect.left() + self.view.x(a.0 as f64);
            let x1 = rect.left() + self.view.x(b.0 as f64);
            let color = if project.loop_enabled {
                Color32::from_rgba_unmultiplied(80, 160, 255, 90)
            } else {
                Color32::from_rgba_unmultiplied(160, 160, 160, 40)
            };
            painter.rect_filled(
                Rect::from_x_y_ranges(x0..=x1, rect.top()..=rect.top() + 6.0),
                0.0,
                color,
            );
        }
        let text = visuals.text_color();
        let weak = visuals.weak_text_color();
        for l in grid {
            let x = rect.left() + l.x;
            let (h, c) = match l.level {
                3 => (RULER_HEIGHT, text),
                2 => (10.0, weak),
                1 => (6.0, weak),
                _ => continue,
            };
            painter.line_segment(
                [Pos2::new(x, rect.bottom() - h), Pos2::new(x, rect.bottom())],
                Stroke::new(1.0, c),
            );
            if l.level == 3 {
                painter.text(
                    Pos2::new(x + 3.0, rect.top() + 6.0),
                    Align2::LEFT_TOP,
                    (l.bar + 1).to_string(),
                    FontId::proportional(12.0),
                    text,
                );
            }
        }
        // Time signature changes: "3/4" at the bottom of the ruler where each one starts.
        let meter = project.meter();
        for c in meter.changes() {
            let x = rect.left() + self.view.x(meter.bar_tick(c.bar - 1).0 as f64);
            if rect.x_range().contains(x) {
                painter.text(
                    Pos2::new(x + 3.0, rect.bottom() - 1.0),
                    Align2::LEFT_BOTTOM,
                    format!("{}/{}", c.sig.num, c.sig.den),
                    FontId::proportional(10.0),
                    visuals.warn_fg_color,
                );
            }
        }
        let x_of = |t: Tick| rect.left() + self.view.x(t.0 as f64);
        // Right of the bar number, and of a time signature that starts there.
        let shift = |t: Tick| {
            let bar = meter.bar_index(t);
            if meter.bar_tick(bar) != t {
                return 1.0;
            }
            let number = 5.0 + 7.0 * (bar + 1).to_string().len() as f32;
            let changes = meter.changes();
            let sig = changes.iter().any(|c| meter.bar_tick(c.bar - 1) == t);
            if sig {
                number.max(26.0)
            } else {
                number
            }
        };
        let clicked = crate::key_edit::flags(ui, &project.keys, rect, x_of, shift);
        if let Some((tick, at)) = clicked {
            self.key_popup.open(&project.keys, tick, at);
        }
        if let Some(keys) = self.key_popup.show(ui, &project.keys) {
            actions.push(UiAction::ChangeKeys(keys));
        }
        if let Some(t) = playhead {
            let x = rect.left() + self.view.x(t);
            if rect.x_range().contains(x) {
                let c = playhead_color();
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        Pos2::new(x - 6.0, rect.top()),
                        Pos2::new(x + 6.0, rect.top()),
                        Pos2::new(x, rect.top() + 10.0),
                    ],
                    c,
                    Stroke::NONE,
                ));
                painter.line_segment(
                    [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
                    Stroke::new(1.0, c),
                );
            }
        }
    }

    fn header(
        &mut self,
        ui: &mut Ui,
        index: usize,
        track: &Track,
        project: &Project,
        rect: Rect,
        actions: &mut Vec<UiAction>,
    ) {
        let id = ui.scope_id().with(("header", track.id));
        let resp = ui.interact(rect, id, Sense::click_and_drag());
        let selected = self.selected == Some(track.id);
        let visuals = ui.visuals();
        let bg = if selected {
            visuals.selection.bg_fill.gamma_multiply(0.5)
        } else {
            visuals.faint_bg_color
        };
        let painter = ui.painter_at(rect);
        let row = rect.shrink2(egui::vec2(0.0, 1.0));
        painter.rect_filled(row, 0.0, bg);
        let [r, g, b] = track.color;
        painter.rect_filled(
            Rect::from_min_size(row.min, egui::vec2(5.0, row.height())),
            0.0,
            Color32::from_rgb(r, g, b),
        );

        // Drag & drop reordering.
        if resp.drag_started() {
            resp.dnd_set_drag_payload(index);
        }
        if let Some(from) = resp.dnd_hover_payload::<usize>() {
            if *from != index {
                let y = if *from < index {
                    rect.bottom()
                } else {
                    rect.top()
                };
                painter.hline(
                    rect.x_range(),
                    y,
                    Stroke::new(2.0, visuals.selection.stroke.color),
                );
            }
        }
        if let Some(drop) = resp.dnd_release_payload::<crate::DeviceDrop>() {
            actions.push(UiAction::DropDevice {
                track: Some(track.id),
                drop: (*drop).clone(),
            });
        }
        if let Some(fx) = resp.dnd_release_payload::<crate::device_panel::FxDrag>() {
            // MIDI effects only go to instrument tracks.
            let fits = if fx.midi {
                track.kind == TrackKind::Instrument
            } else {
                track.kind != TrackKind::Folder
            };
            if fx.track != track.id && fits {
                actions.push(UiAction::MoveDevice {
                    from: fx.track,
                    device: fx.device,
                    to: track.id,
                });
            }
        }
        if resp
            .dnd_hover_payload::<crate::device_panel::FxDrag>()
            .is_some()
            || resp.dnd_hover_payload::<crate::DeviceDrop>().is_some()
        {
            painter.rect_stroke(
                rect,
                0.0,
                Stroke::new(2.0, visuals.selection.stroke.color),
                egui::StrokeKind::Inside,
            );
        }
        if let Some(from) = resp.dnd_release_payload::<usize>() {
            if *from != index {
                actions.push(UiAction::Edit {
                    edit: Edit::MoveTrack {
                        from: *from,
                        to: index,
                    },
                    merge: false,
                });
            }
        }
        if resp.clicked() {
            self.selected = Some(track.id);
        }
        if resp.double_clicked() {
            self.renaming = Some((track.id, track.name.clone()));
        }
        resp.context_menu(|ui| self.header_menu(ui, project, track, actions));

        let inner = rect.shrink2(egui::vec2(12.0, 6.0));
        let content = |ui: &mut Ui| {
            ui.horizontal(|ui| {
                if track.kind == TrackKind::Folder {
                    let open = !self.collapsed.contains(&track.id);
                    let r = folder_toggle(ui, open).on_hover_text(if open {
                        "Close folder"
                    } else {
                        "Open folder"
                    });
                    if r.clicked() && !self.collapsed.remove(&track.id) {
                        self.collapsed.insert(track.id);
                    }
                }
                match &mut self.renaming {
                    Some((rid, text)) if *rid == track.id => {
                        let edit = ui.add(egui::TextEdit::singleline(text).desired_width(130.0));
                        edit.request_focus();
                        let enter = ui.input(|i| i.key_pressed(Key::Enter));
                        let escape = ui.input(|i| i.key_pressed(Key::Escape));
                        if escape {
                            self.renaming = None;
                        } else if edit.lost_focus() || enter {
                            let name = text.trim().to_owned();
                            if !name.is_empty() && name != track.name {
                                actions.push(UiAction::Edit {
                                    edit: Edit::RenameTrack { id: track.id, name },
                                    merge: false,
                                });
                            }
                            self.renaming = None;
                        }
                    }
                    _ => {
                        ui.add(egui::Label::new(crate::look::title(&track.name)).truncate());
                    }
                }
            });
            if self.automation_view && track.kind != TrackKind::Folder {
                self.auto_header(ui, track, actions);
                return;
            }
            ui.horizontal(|ui| {
                let kind = header_kind(track, &self.instrument_names);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut strip = track.strip.clone();
                    let s = crate::toggle_chip(ui, strip.solo, "S", crate::SOLO_COLOR)
                        .on_hover_text("Solo");
                    let m = crate::toggle_chip(ui, strip.mute, "M", crate::MUTE_COLOR)
                        .on_hover_text("Mute");
                    if m.clicked() {
                        strip.mute = !strip.mute;
                    }
                    if s.clicked() {
                        strip.solo = !strip.solo;
                    }
                    if m.clicked() || s.clicked() {
                        actions.push(set_strip(track.id, strip));
                    }
                    if track.kind == TrackKind::Audio {
                        let armed = track.record.armed;
                        let text = egui::RichText::new("R").color(if armed {
                            Color32::from_rgb(255, 70, 70)
                        } else {
                            ui.visuals().text_color()
                        });
                        if ui
                            .selectable_label(armed, text)
                            .on_hover_text("Arm for recording")
                            .clicked()
                        {
                            let mut record = track.record;
                            record.armed = !armed;
                            actions.push(UiAction::Edit {
                                edit: Edit::SetRecord {
                                    id: track.id,
                                    record,
                                },
                                merge: false,
                            });
                        }
                    }
                    // The rest of the row, left of the buttons.
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        if track.frozen.is_some() {
                            let fits = track.plays_frozen(project).is_some();
                            if frozen_mark(ui, fits).clicked() {
                                actions.push(UiAction::Unfreeze(track.id));
                            }
                        }
                        ui.add(egui::Label::new(egui::RichText::new(&kind).small()).truncate())
                            .on_hover_text(kind.as_str());
                    });
                });
            });
        };
        in_row(ui, inner, content);
    }

    fn header_menu(
        &mut self,
        ui: &mut Ui,
        project: &Project,
        track: &Track,
        actions: &mut Vec<UiAction>,
    ) {
        let keys = keymap::text(ui.ctx(), Command::DuplicateTrack);
        let duplicate = egui::Button::new("Duplicate track").shortcut_text(keys);
        if ui.add(duplicate).clicked() {
            actions.push(UiAction::DuplicateTrack(track.id));
            ui.close();
        }
        if ui.button("Rename (F2)").clicked() {
            self.renaming = Some((track.id, track.name.clone()));
            ui.close();
        }
        ui.horizontal(|ui| {
            ui.label("Colour");
            let mut color = track.color;
            if ui.color_edit_button_srgb(&mut color).changed() {
                actions.push(UiAction::Edit {
                    edit: Edit::SetTrackColor {
                        id: track.id,
                        color,
                    },
                    merge: true,
                });
            }
        });
        ui.horizontal_wrapped(|ui| {
            for c in TRACK_COLORS {
                let (r, swatch) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), Sense::click());
                ui.painter()
                    .rect_filled(r, 0.0, Color32::from_rgb(c[0], c[1], c[2]));
                if swatch.clicked() {
                    actions.push(UiAction::Edit {
                        edit: Edit::SetTrackColor {
                            id: track.id,
                            color: c,
                        },
                        merge: false,
                    });
                }
            }
        });
        ui.separator();
        if track.frozen.is_some() {
            if ui.button("Unfreeze").clicked() {
                actions.push(UiAction::Unfreeze(track.id));
                ui.close();
            }
        } else if track.can_freeze() {
            let freeze = ui.button("Freeze").on_hover_text(
                "Renders the track to audio: saves CPU. Notes and devices are locked until you unfreeze it",
            );
            if freeze.clicked() {
                actions.push(UiAction::Freeze(track.id));
                ui.close();
            }
        }
        if track.can_freeze() {
            let bounce = ui
                .button("Bounce to audio track")
                .on_hover_text("Renders the track to a new audio track and mutes this one");
            if bounce.clicked() {
                actions.push(UiAction::Bounce(track.id));
                ui.close();
            }
        }
        self.folder_menu(ui, project, track, actions);
        if ui.button("Delete track (Del)").clicked() {
            actions.push(UiAction::Edit {
                edit: Edit::RemoveTrack {
                    id: track.id,
                    removed: None,
                },
                merge: false,
            });
            ui.close();
        }
    }

    fn lane(
        &mut self,
        ui: &mut Ui,
        track: &Track,
        rect: Rect,
        input: &LaneInput,
        actions: &mut Vec<UiAction>,
    ) {
        let sense = if self.automation_view {
            Sense::click()
        } else {
            Sense::click_and_drag()
        };
        let resp = ui.interact(rect, ui.scope_id().with(("lane", track.id)), sense);
        if resp.clicked() {
            self.selected = Some(track.id);
            self.selected_clips.clear();
        }
        if resp.drag_started() {
            if let Some(p) = resp.interact_pointer_pos() {
                let add = ui.input(|i| i.modifiers.shift || i.modifiers.command);
                let base = if add {
                    self.selected_clips.clone()
                } else {
                    HashSet::new()
                };
                self.box_select = Some((p, base));
            }
        }
        if resp.double_clicked() && track.kind == TrackKind::Instrument {
            if let Some(p) = resp.interact_pointer_pos() {
                let meter = input.project.meter();
                let start = Snap::Bar.floor(self.view.tick(p.x - rect.left()).max(0.0), &meter);
                self.pending_clip = Some((track.id, start, Tick(meter.bar_len_at(start))));
            }
        }
        let meter = input.project.meter();
        let pointer_tick = |p: Pos2| {
            self.snap
                .round(self.view.tick(p.x - rect.left()).max(0.0), &meter)
        };
        if let Some(path) = resp.dnd_release_payload::<PathBuf>() {
            actions.push(UiAction::Import {
                files: vec![(*path).clone()],
                track: Some(track.id),
                at: resp.interact_pointer_pos().map_or(Tick(0), pointer_tick),
            });
        }
        if let Some(drop) = resp.dnd_release_payload::<crate::DeviceDrop>() {
            actions.push(UiAction::DropDevice {
                track: Some(track.id),
                drop: (*drop).clone(),
            });
        }
        if resp.contains_pointer() {
            let files = dropped_files(ui);
            if !files.is_empty() {
                let at = ui
                    .input(|i| i.pointer.latest_pos())
                    .map_or(Tick(0), pointer_tick);
                actions.push(UiAction::Import {
                    files,
                    track: Some(track.id),
                    at,
                });
            }
        }

        let painter = ui.painter_at(rect);
        let visuals = ui.visuals();
        let selected = self.selected == Some(track.id);
        let hovered_drop = resp.dnd_hover_payload::<PathBuf>().is_some()
            || resp.dnd_hover_payload::<crate::DeviceDrop>().is_some()
            || (resp.contains_pointer() && ui.input(|i| !i.raw.hovered_files.is_empty()));
        let bg = if hovered_drop {
            visuals.selection.bg_fill.gamma_multiply(0.4)
        } else if selected {
            visuals.faint_bg_color.gamma_multiply(1.6)
        } else {
            visuals.extreme_bg_color
        };
        painter.rect_filled(rect.shrink2(egui::vec2(0.0, 1.0)), 0.0, bg);
        let base = visuals.weak_text_color();
        for l in input.grid {
            let alpha = match l.level {
                3 | 2 => 0.35,
                1 => 0.15,
                _ => 0.07,
            };
            let x = rect.left() + l.x;
            painter.vline(
                x,
                rect.y_range(),
                Stroke::new(1.0, base.gamma_multiply(alpha)),
            );
        }

        let dragged: HashSet<ClipId> = self
            .drag
            .iter()
            .flat_map(|d| d.items.iter().map(|(_, c)| c.id()))
            .collect();
        let clip_area = rect.shrink2(egui::vec2(0.0, 3.0));
        for clip in &track.clips {
            let crect = self.clip_rect(clip, clip_area);
            if crect.right() < rect.left() || crect.left() > rect.right() {
                continue;
            }
            if !dragged.contains(&clip.id()) {
                self.paint(&painter, clip, crect, rect, track, input);
            }
            self.clip_rects.push((clip.id(), crect.intersect(rect)));
            if !self.automation_view {
                self.clip_interaction(ui, input, clip, crect);
            }
        }
        for (_, clip) in input.preview.iter().filter(|(row, _)| *row == input.index) {
            let crect = self.clip_rect(clip, clip_area);
            self.paint(&painter, clip, crect, rect, track, input);
        }

        if self.automation_view && track.kind != TrackKind::Folder {
            let target = self.shown_target(track.id);
            self.auto_lane(ui, track, target, rect, input.project, actions);
        }
        if let Some(t) = input.playhead {
            let x = rect.left() + self.view.x(t);
            if rect.x_range().contains(x) {
                painter.vline(x, rect.y_range(), Stroke::new(1.0, playhead_color()));
            }
        }
    }

    fn clip_rect(&self, clip: &Clip, area: Rect) -> Rect {
        let x0 = area.left() + self.view.x(clip.start().0 as f64);
        let x1 = area.left() + self.view.x(clip.end().0 as f64);
        Rect::from_x_y_ranges(x0..=x1.max(x0 + 2.0), area.y_range())
    }

    fn paint(
        &self,
        painter: &egui::Painter,
        clip: &Clip,
        crect: Rect,
        lane: Rect,
        track: &Track,
        input: &LaneInput,
    ) {
        let (name, peaks) = match clip {
            Clip::Audio(a) => {
                let name = input
                    .project
                    .assets
                    .iter()
                    .find(|x| x.id == a.asset)
                    .and_then(|x| std::path::Path::new(&x.file).file_stem())
                    .map_or("audio".to_owned(), |s| s.to_string_lossy().into_owned());
                (name, input.arrange.peaks.get(&a.asset).map(|p| p.as_ref()))
            }
            Clip::Midi(m) => (accompany_view::title(&track.name, m), None),
        };
        paint_clip(
            painter,
            &ClipPaint {
                clip,
                rect: crect,
                clip_to: lane,
                color: track.color,
                selected: self.selected_clips.contains(&clip.id()),
                linked: clip.link().is_some_and(|l| self.links.contains(&l)),
                partner: clip
                    .link()
                    .is_some_and(|l| self.selected_links.contains(&l)),
                name: &name,
                peaks,
                view: &self.view,
                lane_left: lane.left(),
                fade_handles: true,
                tempo: &input.project.tempo,
            },
        );
    }

    fn clip_interaction(&mut self, ui: &mut Ui, input: &LaneInput, clip: &Clip, crect: Rect) {
        let resp = ui.interact(
            crect,
            ui.scope_id().with(("clip", clip.id())),
            Sense::click_and_drag(),
        );
        let px = self.view.px_per_tick;
        let kind = |p: Pos2| {
            let edge = 6.0_f32.min(crect.width() / 4.0);
            let near_top =
                p.y < crect.top() + TITLE_HEIGHT + 5.0 && p.y > crect.top() + TITLE_HEIGHT - 5.0;
            if let Clip::Audio(a) = clip {
                let fi = crect.left() + (a.fade_in.0 as f32) * px;
                let fo = crect.right() - (a.fade_out.0 as f32) * px;
                if near_top && (p.x - fi).abs() < 6.0 {
                    return DragKind::FadeIn;
                }
                if near_top && (p.x - fo).abs() < 6.0 {
                    return DragKind::FadeOut;
                }
            }
            if p.x < crect.left() + edge {
                DragKind::TrimStart
            } else if p.x > crect.right() - edge {
                DragKind::TrimEnd
            } else {
                DragKind::Move
            }
        };
        if let Some(p) = resp.hover_pos() {
            match kind(p) {
                DragKind::TrimStart | DragKind::TrimEnd => {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                }
                DragKind::FadeIn | DragKind::FadeOut => {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
                }
                DragKind::Move if ui.input(|i| i.modifiers.alt) => {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Copy);
                }
                DragKind::Move | DragKind::Repeat | DragKind::LinkedCopy => {}
            }
        }
        let additive = ui.input(|i| i.modifiers.shift || i.modifiers.command);
        if resp.clicked() {
            self.select_clip(clip.id(), additive);
        }
        if let Some(t) = input.project.tracks.get(input.index) {
            if resp.double_clicked() || resp.clicked() {
                self.pending.push(UiAction::OpenEditor {
                    track: t.id,
                    clip: clip.id(),
                    full: resp.double_clicked(),
                });
            }
        }
        if resp.drag_started() {
            if let Some(origin) = resp.interact_pointer_pos() {
                if !self.selected_clips.contains(&clip.id()) {
                    self.select_clip(clip.id(), additive);
                }
                let alt = ui.input(|i| i.modifiers.alt);
                let kind = match kind(origin) {
                    DragKind::TrimEnd if alt => DragKind::Repeat,
                    DragKind::Move if alt => DragKind::LinkedCopy,
                    k => k,
                };
                let items = if matches!(kind, DragKind::Move | DragKind::LinkedCopy) {
                    input
                        .project
                        .tracks
                        .iter()
                        .enumerate()
                        .flat_map(|(i, t)| t.clips.iter().map(move |c| (i, c)))
                        .filter(|(_, c)| self.selected_clips.contains(&c.id()))
                        .map(|(i, c)| (i, c.clone()))
                        .collect()
                } else {
                    vec![(input.index, clip.clone())]
                };
                self.drag = Some(ClipDrag {
                    kind,
                    origin,
                    delta_ticks: 0.0,
                    delta_rows: 0,
                    items,
                });
            }
        }
        if matches!(clip, Clip::Midi(_)) {
            resp.context_menu(|ui| {
                if let (Clip::Midi(m), Some(t)) = (clip, input.project.tracks.get(input.index)) {
                    if let Some(a) = accompany_view::menu(ui, input.project, t.id, m) {
                        self.show_chords = true;
                        self.pending.push(a);
                    }
                }
                self.link_menu(ui, clip);
                let several =
                    self.selected_clips.len() > 1 && self.selected_clips.contains(&clip.id());
                if several
                    && ui
                        .button("Consolidate selected clips")
                        .on_hover_text(keymap::hint(
                            ui.ctx(),
                            "Merge the selected clips of each track into one",
                            Command::Consolidate,
                        ))
                        .clicked()
                {
                    self.pending_consolidate = true;
                    ui.close();
                }
            });
        }
        if let Clip::Audio(a) = clip {
            let track_id = input.project.tracks.get(input.index).map(|t| t.id);
            resp.context_menu(|ui| {
                let mut gain = a.gain_db;
                ui.horizontal(|ui| {
                    ui.label("Clip gain");
                    let r = ui.add(
                        egui::DragValue::new(&mut gain)
                            .range(-60.0..=24.0)
                            .speed(0.1)
                            .suffix(" dB"),
                    );
                    if r.changed() {
                        if let Some(t) = track_id {
                            let mut c = a.clone();
                            c.gain_db = gain;
                            self.pending.push(UiAction::Edit {
                                edit: Edit::ReplaceClip {
                                    track: t,
                                    clip: Clip::Audio(c),
                                },
                                merge: !r.drag_started(),
                            });
                        }
                    }
                });
                let mut warped = a.warp.is_some();
                let song_bpm = input.project.tempo.bpm_at(a.start.0 as f64);
                let file_bpm = input.arrange.file_tempo.get(&a.asset).copied();
                let mut bpm = warp_start(a, file_bpm, song_bpm);
                ui.horizontal(|ui| {
                    let toggled = ui
                        .checkbox(&mut warped, "Warp to tempo")
                        .on_hover_text(
                            "Stretch the audio to follow the song tempo (pitch stays). \
                             Set the file's own tempo next to it.",
                        )
                        .changed();
                    let r = ui.add_enabled(
                        warped,
                        egui::DragValue::new(&mut bpm)
                            .range(20.0..=999.0)
                            .speed(0.1)
                            .max_decimals(2)
                            // A typed tempo is one step, not one per key.
                            .update_while_editing(false)
                            .suffix(" BPM"),
                    );
                    let mut octave = false;
                    for (text, factor) in [("÷2", 0.5), ("×2", 2.0)] {
                        let r = ui.add_enabled(warped, egui::Button::new(text).small());
                        if r.on_hover_text("Half or double the file's tempo").clicked() {
                            bpm = (bpm * factor).clamp(20.0, 999.0);
                            octave = true;
                        }
                    }
                    if toggled || octave || r.changed() {
                        if let Some(t) = track_id {
                            let edits = links::warp(input.project, t, a, warped.then_some(bpm));
                            self.pending.push(UiAction::Edit {
                                edit: Edit::Batch(edits),
                                merge: r.dragged() && !r.drag_started(),
                            });
                        }
                    }
                });
                let move_hits = ui.button("Move hits…").on_hover_text(
                    "Opens the clip in the editor (a double-click does it, too): drag single \
                     hits to another place or draw all of them to the grid",
                );
                if let Some(track) = track_id.filter(|_| move_hits.clicked()) {
                    self.pending.push(UiAction::OpenEditor {
                        track,
                        clip: a.id,
                        full: true,
                    });
                    ui.close();
                }
                envelope_ui(ui, a, track_id, &mut self.pending);
                self.link_menu(ui, clip);
                ui.menu_button("Melody to notes", |ui| {
                    for (bends, text, hover) in [
                        (
                            true,
                            "With slides and vibrato",
                            "A new track plays the melody as it was sung: every note with its \
                             own pitch curve",
                        ),
                        (false, "Only the notes", "Straight notes, in tune"),
                    ] {
                        if ui.button(text).on_hover_text(hover).clicked() {
                            if let Some(track) = track_id {
                                self.pending.push(UiAction::MelodyToNotes {
                                    track,
                                    clip: a.id,
                                    bends,
                                });
                            }
                            ui.close();
                        }
                    }
                });
                ui.menu_button("Slice at hits", |ui| {
                    for (to, text, hover) in [
                        (
                            SliceTo::DrumRack,
                            "Drum rack",
                            "Every hit on its own pad with its own level, pan and tune \
                             (the 16 strongest hits)",
                        ),
                        (
                            SliceTo::Sampler,
                            "Sampler",
                            "Every hit on its own key of one sampler (up to 64)",
                        ),
                    ] {
                        if ui.button(text).on_hover_text(hover).clicked() {
                            if let Some(track) = track_id {
                                self.pending.push(UiAction::SliceClip {
                                    track,
                                    clip: a.id,
                                    to,
                                });
                            }
                            ui.close();
                        }
                    }
                });
                if ui
                    .button("Reverse audio")
                    .on_hover_text("Play the clip backwards (writes a reversed copy of its file)")
                    .clicked()
                {
                    if let Some(t) = track_id {
                        self.pending.push(UiAction::ReverseClip {
                            track: t,
                            clip: a.id,
                        });
                    }
                    ui.close();
                }
                if self.selected_clips.len() > 1
                    && self.selected_clips.contains(&a.id)
                    && ui
                        .button("Consolidate selected clips")
                        .on_hover_text(keymap::hint(
                            ui.ctx(),
                            "Mix the selected clips of each track into one",
                            Command::Consolidate,
                        ))
                        .clicked()
                {
                    self.pending_consolidate = true;
                    ui.close();
                }
                let label = if a.muted { "Unmute clip" } else { "Mute clip" };
                if ui.button(label).clicked() {
                    if let Some(t) = track_id {
                        let mut c = a.clone();
                        c.muted = !c.muted;
                        self.pending.push(UiAction::Edit {
                            edit: Edit::ReplaceClip {
                                track: t,
                                clip: Clip::Audio(c),
                            },
                            merge: false,
                        });
                    }
                    ui.close();
                }
                let keys = [
                    (Command::Duplicate, "duplicate"),
                    (Command::Consolidate, "consolidate"),
                    (Command::Split, "split at playhead"),
                    (Command::Delete, "delete"),
                ]
                .map(|(c, what)| (keymap::text(ui.ctx(), c), what));
                let keys = keys.iter().filter(|(k, _)| !k.is_empty());
                let keys: Vec<_> = keys.map(|(k, what)| format!("{k} {what}")).collect();
                ui.weak(keys.join(" · "));
            });
        }
    }

    /// The entries for linked copies in the menu of `clip` (for all selected clips when it is
    /// one of them).
    fn link_menu(&mut self, ui: &mut Ui, clip: &Clip) {
        let targets = || {
            if self.selected_clips.contains(&clip.id()) {
                self.selected_clips.iter().copied().collect()
            } else {
                vec![clip.id()]
            }
        };
        let copy = ui.button("Duplicate linked").on_hover_text(keymap::hint(
            ui.ctx(),
            "Add a copy that stays linked: changing the notes or sound of one changes all. \
             Alt+drag the clip does it too",
            Command::DuplicateLinked,
        ));
        if copy.clicked() {
            self.pending_linked_copy = targets();
            ui.close();
        }
        if clip.link().is_some_and(|l| self.links.contains(&l)) {
            let unlink = ui.button("Unlink").on_hover_text(keymap::hint(
                ui.ctx(),
                "Make it independent of its linked copies",
                Command::Unlink,
            ));
            if unlink.clicked() {
                self.pending_unlink = targets();
                ui.close();
            }
        }
    }

    fn select_clip(&mut self, id: ClipId, additive: bool) {
        if additive {
            if !self.selected_clips.remove(&id) {
                self.selected_clips.insert(id);
            }
        } else {
            self.selected_clips.clear();
            self.selected_clips.insert(id);
        }
    }
}

/// Inputs for drawing one lane.
struct LaneInput<'a> {
    index: usize,
    grid: &'a [GridLine],
    playhead: Option<f64>,
    preview: &'a [(usize, Clip)],
    arrange: &'a ArrangeInput<'a>,
    project: &'a Project,
}

fn dropped_files(ui: &Ui) -> Vec<PathBuf> {
    ui.input(|i| {
        i.raw
            .dropped_files
            .iter()
            .map(|f| f.path().to_path_buf())
            .filter(|p| !p.as_os_str().is_empty())
            .collect()
    })
}

/// The file tempo the clip menu shows: the clip's own, else that of its file, else the
/// song's (then warping changes nothing until another tempo is set).
fn warp_start(a: &AudioClip, file: Option<f64>, song: f64) -> f64 {
    a.warp.as_ref().map_or_else(
        || file.map_or(song, |f| clip_edit::loop_tempo(f, song)),
        |w| w.bpm,
    )
}

/// First start and last end of `clips` in ticks.
fn clip_span<'a>(clips: impl Iterator<Item = &'a Clip>) -> Option<(i64, i64)> {
    clips.fold(None, |span, c| {
        let (s, e) = (c.start().0, c.end().0);
        Some(span.map_or((s, e), |(a, b): (i64, i64)| (a.min(s), b.max(e))))
    })
}

/// (track id, clip) of the clips `wanted`.
fn clip_list(project: &Project, wanted: impl Fn(ClipId) -> bool) -> Vec<(TrackId, Clip)> {
    let tracks = project.tracks.iter();
    let clips = tracks.flat_map(|t| t.clips.iter().map(move |c| (t.id, c)));
    clips
        .filter(|(_, c)| wanted(c.id()))
        .map(|(t, c)| (t, c.clone()))
        .collect()
}

fn batch(edits: Vec<Edit>) -> UiAction {
    UiAction::Edit {
        edit: Edit::Batch(edits),
        merge: false,
    }
}

pub(crate) fn playhead_color() -> Color32 {
    Color32::from_rgb(255, 210, 80)
}

/// What the grey line of a track header says: the instrument's name on instrument tracks,
/// otherwise the kind of track.
pub fn header_kind(
    track: &Track,
    instrument_names: &HashMap<&'static str, &'static str>,
) -> String {
    if track.kind != TrackKind::Instrument {
        return kind_label(track.kind).to_owned();
    }
    match track.devices.first().map(|d| &d.kind) {
        Some(DeviceKind::Builtin { type_id, .. }) => instrument_names
            .get(type_id.as_str())
            .map_or_else(|| "No instrument".to_owned(), |n| (*n).to_owned()),
        // The first slot plays the notes whatever the plugin says it is.
        Some(DeviceKind::Plugin { name, .. }) => name.clone(),
        // No device: the engine plays a Polysynth.
        None => instrument_names
            .get("polysynth")
            .map_or_else(|| "No instrument".to_owned(), |n| (*n).to_owned()),
    }
}

fn kind_label(kind: TrackKind) -> &'static str {
    match kind {
        TrackKind::Audio => "Audio",
        TrackKind::Instrument => "Instrument",
        TrackKind::Bus => "Bus",
        TrackKind::Folder => "Folder",
    }
}

fn set_strip(id: TrackId, strip: ChannelStrip) -> UiAction {
    UiAction::Edit {
        edit: Edit::SetStrip {
            track: Some(id),
            strip,
        },
        merge: false,
    }
}

const AUTO_MODES: [(AutoMode, &str); 5] = [
    (AutoMode::Off, "Off"),
    (AutoMode::Read, "Read"),
    (AutoMode::Write, "Write"),
    (AutoMode::Touch, "Touch"),
    (AutoMode::Latch, "Latch"),
];

/// Point handle radius.
const POINT_R: f32 = 4.0;

impl Arrange {
    /// The target shown for `track` (default: volume).
    fn shown_target(&self, track: TrackId) -> ParamTarget {
        self.auto_target
            .get(&track)
            .copied()
            .unwrap_or(ParamTarget::Volume)
    }

    fn auto_edit(
        track: &Track,
        target: ParamTarget,
        change: impl FnOnce(&mut AutomationLane),
    ) -> UiAction {
        let mut lanes = track.automation.clone();
        let i = match lanes.iter().position(|l| l.target == target) {
            Some(i) => i,
            None => {
                lanes.push(AutomationLane {
                    target,
                    points: Vec::new(),
                    mode: AutoMode::Read,
                });
                lanes.len() - 1
            }
        };
        if let Some(l) = lanes.get_mut(i) {
            change(l);
            l.points.sort_by_key(|p| p.tick);
        }
        UiAction::Edit {
            edit: Edit::SetAutomation {
                track: track.id,
                lanes,
            },
            merge: false,
        }
    }

    /// Header row in automation view: parameter and mode.
    fn auto_header(&mut self, ui: &mut Ui, track: &Track, actions: &mut Vec<UiAction>) {
        let targets = self.targets.get(&track.id).cloned().unwrap_or_default();
        let mut target = self.shown_target(track.id);
        let lane = track.automation.iter().find(|l| l.target == target);
        ui.horizontal(|ui| {
            let name = targets
                .iter()
                .find(|t| t.0 == target)
                .map_or("?".to_owned(), |t| t.1.clone());
            egui::ComboBox::from_id_salt(("auto_target", track.id))
                .width(110.0)
                .selected_text(name)
                .show_ui(ui, |ui| {
                    for (t, n, _) in &targets {
                        let used = track
                            .automation
                            .iter()
                            .any(|l| l.target == *t && !l.points.is_empty());
                        let label = if used {
                            format!("● {n}").replace('●', "*")
                        } else {
                            n.clone()
                        };
                        ui.selectable_value(&mut target, *t, label);
                    }
                });
            self.auto_target.insert(track.id, target);
            let mut mode = lane.map_or(AutoMode::Read, |l| l.mode);
            let before = mode;
            egui::ComboBox::from_id_salt(("auto_mode", track.id))
                .width(54.0)
                .selected_text(AUTO_MODES.iter().find(|m| m.0 == mode).map_or("", |m| m.1))
                .show_ui(ui, |ui| {
                    for (m, n) in AUTO_MODES {
                        ui.selectable_value(&mut mode, m, n);
                    }
                });
            if mode != before {
                actions.push(Self::auto_edit(track, target, |l| l.mode = mode));
            }
        });
    }

    /// "Move into folder" / "Move out of folder" entries of the track menu.
    fn folder_menu(
        &mut self,
        ui: &mut Ui,
        project: &Project,
        track: &Track,
        actions: &mut Vec<UiAction>,
    ) {
        let folders: Vec<&Track> = project
            .tracks
            .iter()
            .filter(|f| {
                f.kind == TrackKind::Folder
                    && f.id != track.id
                    && Some(f.id) != track.parent
                    && !project.ancestors(f.id).any(|a| a == track.id)
            })
            .collect();
        if !folders.is_empty() {
            ui.menu_button("Move into folder", |ui| {
                for f in folders {
                    if ui.button(&f.name).clicked() {
                        actions.extend(move_into_folder(project, track.id, Some(f.id)));
                        ui.close();
                    }
                }
            });
        }
        if let Some(parent) = track.parent {
            if ui.button("Move out of folder").clicked() {
                let outer = project.track(parent).and_then(|p| p.parent);
                actions.extend(move_into_folder(project, track.id, outer));
                ui.close();
            }
        }
        ui.separator();
    }

    /// The tempo lane: tempo points (steps or ramps) drawn as a curve; click adds a point,
    /// drag moves one, double-click toggles its ramp, right-click deletes it.
    fn tempo_lane(
        &mut self,
        ui: &mut Ui,
        project: &Project,
        lane_left: f32,
        playhead: Option<f64>,
        actions: &mut Vec<UiAction>,
    ) {
        let (row, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), TEMPO_HEIGHT),
            Sense::hover(),
        );
        let header = Rect::from_min_max(row.min, Pos2::new(lane_left, row.bottom()));
        let rect = Rect::from_min_max(Pos2::new(lane_left, row.top()), row.max);
        let visuals = ui.visuals().clone();
        let painter = ui.painter_at(row);
        painter.rect_filled(
            header.shrink2(egui::vec2(0.0, 1.0)),
            0.0,
            visuals.faint_bg_color,
        );
        painter.rect_filled(
            rect.shrink2(egui::vec2(0.0, 1.0)),
            0.0,
            visuals.extreme_bg_color,
        );
        let tempo = &project.tempo;
        painter.text(
            header.left_center() + egui::vec2(12.0, 0.0),
            egui::Align2::LEFT_CENTER,
            format!("Tempo  {:.1} BPM", tempo.bpm_at(playhead.unwrap_or(0.0))),
            egui::FontId::proportional(13.0),
            visuals.text_color(),
        );

        let points = tempo.points().to_vec();
        let (lo, hi) = self
            .tempo_drag
            .map_or_else(|| tempo_range(&points), |(_, lo, hi)| (lo, hi));
        let area = rect.shrink2(egui::vec2(0.0, 6.0));
        let y_of = |bpm: f64| {
            let x = ((bpm - lo) / (hi - lo)).clamp(0.0, 1.0) as f32;
            area.bottom() - x * area.height()
        };
        let bpm_of = |y: f32| {
            let x = f64::from((area.bottom() - y) / area.height()).clamp(0.0, 1.0);
            ((lo + x * (hi - lo)) * 10.0).round() / 10.0
        };
        let x_of = |tick: f64| rect.left() + self.view.x(tick);
        let accent = Color32::from_rgb(240, 170, 60);

        // Curve: sample the map across the visible width (shows steps and ramps alike).
        let mut line = Vec::new();
        let mut x = rect.left();
        while x <= rect.right() {
            let tick = self.view.tick(x - rect.left()).max(0.0);
            line.push(Pos2::new(x, y_of(tempo.bpm_at(tick))));
            x += 2.0;
        }
        painter.add(egui::Shape::line(line, Stroke::new(1.5, accent)));
        for p in &points {
            let c = Pos2::new(x_of(p.tick.0 as f64), y_of(p.bpm));
            if rect.x_range().contains(c.x) {
                if p.ramp {
                    painter.circle_stroke(c, POINT_R, Stroke::new(2.0, accent));
                } else {
                    painter.circle_filled(c, POINT_R, accent);
                }
            }
        }
        if let Some(t) = playhead {
            let x = x_of(t);
            if rect.x_range().contains(x) {
                painter.vline(x, rect.y_range(), Stroke::new(1.0, playhead_color()));
            }
        }

        let resp = ui.interact(
            rect,
            ui.scope_id().with("tempo_lane"),
            Sense::click_and_drag(),
        );
        let hit = |p: Pos2| {
            points.iter().position(|pt| {
                (x_of(pt.tick.0 as f64) - p.x).abs() <= POINT_R + 3.0
                    && (y_of(pt.bpm) - p.y).abs() <= POINT_R + 3.0
            })
        };
        let meter = project.meter();
        let set = |points: Vec<TempoPoint>, merge: bool| UiAction::Edit {
            edit: Edit::SetTempo(TempoMap::from_points(points)),
            merge,
        };
        if let Some(p) = resp.hover_pos() {
            let tick = self.view.tick(p.x - rect.left()).max(0.0);
            resp.clone().on_hover_text(format!(
                "{:.1} BPM\nClick: add tempo change · drag: move · double-click: ramp on/off \
                 · right-click: delete",
                tempo.bpm_at(tick)
            ));
        }
        let pointer = resp.interact_pointer_pos();
        if resp.double_clicked() {
            if let Some(i) = pointer.and_then(hit) {
                let mut v = points.clone();
                if let Some(pt) = v.get_mut(i) {
                    pt.ramp = !pt.ramp;
                }
                actions.push(set(v, false));
            }
        } else if resp.clicked() {
            if let Some(p) = pointer.filter(|p| hit(*p).is_none()) {
                let tick = self
                    .snap
                    .round(self.view.tick(p.x - rect.left()).max(0.0), &meter);
                let mut v = points.clone();
                v.retain(|pt| pt.tick != tick || tick.0 == 0);
                v.push(TempoPoint::step(tick, bpm_of(p.y)));
                actions.push(set(v, false));
            }
        }
        if resp.secondary_clicked() {
            if let Some(i) = pointer.and_then(hit).filter(|i| *i > 0) {
                let mut v = points.clone();
                v.remove(i);
                actions.push(set(v, false));
            }
        }
        if resp.drag_started() {
            if let Some(i) = pointer.and_then(hit) {
                let (lo, hi) = tempo_range(&points);
                self.tempo_drag = Some((i, lo, hi));
            }
        }
        if let (Some((i, _, _)), Some(p)) = (self.tempo_drag, pointer) {
            if resp.dragged() {
                let mut v = points.clone();
                // Keep the point between its neighbours so its index stays the same.
                let min = v.get(i.wrapping_sub(1)).map_or(0, |n| n.tick.0 + 1);
                let max = v.get(i + 1).map_or(i64::MAX, |n| n.tick.0 - 1);
                if let Some(pt) = v.get_mut(i) {
                    if i > 0 {
                        let t = self
                            .snap
                            .round(self.view.tick(p.x - rect.left()).max(0.0), &meter);
                        pt.tick = Tick(t.0.clamp(min, max.max(min)));
                    }
                    pt.bpm = bpm_of(p.y);
                }
                actions.push(set(v, !resp.drag_started()));
            }
        }
        if resp.drag_stopped() || !ui.input(|i| i.pointer.primary_down()) {
            self.tempo_drag = None;
        }
    }

    /// Rubber-band selection: selects the clips the rectangle touches while dragging.
    fn update_box_select(&mut self, ui: &Ui) {
        let Some((origin, base)) = &self.box_select else {
            return;
        };
        let (pos, down) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down()));
        let Some(pos) = pos else {
            return;
        };
        let area = Rect::from_two_pos(*origin, pos);
        let mut selected = base.clone();
        selected.extend(
            self.clip_rects
                .iter()
                .filter(|(_, r)| r.intersects(area))
                .map(|(id, _)| *id),
        );
        self.selected_clips = selected;
        if down {
            let painter = ui.ctx().layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("box_select"),
            ));
            let color = ui.visuals().selection.bg_fill;
            painter.rect_filled(area, 0.0, color.gamma_multiply(0.15));
            painter.rect_stroke(area, 0.0, Stroke::new(1.0, color), egui::StrokeKind::Inside);
        } else {
            self.box_select = None;
        }
    }

    /// Rows of the track list: (track index, extra automation lane). In automation view
    /// every lane with points (other than the one shown over the clips) gets its own row
    /// under its track.
    fn rows(&self, project: &Project) -> Vec<(usize, RowKind)> {
        let mut rows = Vec::with_capacity(project.tracks.len());
        for (i, t) in project.tracks.iter().enumerate() {
            if project.ancestors(t.id).any(|f| self.collapsed.contains(&f)) {
                continue;
            }
            rows.push((i, RowKind::Track));
            if self.show_takes {
                rows.extend(
                    comp::takes(t)
                        .into_iter()
                        .enumerate()
                        .map(|(n, a)| (i, RowKind::Take(a, n + 1))),
                );
            }
            if !self.automation_view || t.kind == TrackKind::Folder {
                continue;
            }
            let shown = self.shown_target(t.id);
            rows.extend(
                t.automation
                    .iter()
                    .filter(|l| l.target != shown && !l.points.is_empty())
                    .map(|l| (i, RowKind::Lane(l.target))),
            );
        }
        rows
    }

    /// A take row: the take's clips (bright where it plays, dim where another take plays).
    /// Dragging over it uses this take for that range; clicking a piece uses it there.
    #[allow(clippy::too_many_arguments)]
    fn take_lane(
        &mut self,
        ui: &mut Ui,
        track: &Track,
        asset: AssetId,
        n: usize,
        (header, rect): (Rect, Rect),
        grid: &[GridLine],
        project: &Project,
    ) {
        let visuals = ui.visuals().clone();
        let painter = ui.painter_at(header.union(rect));
        painter.rect_filled(
            header.shrink2(egui::vec2(0.0, 1.0)),
            0.0,
            visuals.faint_bg_color,
        );
        let [r, g, b] = track.color;
        let color = Color32::from_rgb(r, g, b);
        painter.rect_filled(
            Rect::from_min_size(header.min, egui::vec2(6.0, header.height())),
            0.0,
            color.gamma_multiply(0.5),
        );
        painter.text(
            header.left_center() + egui::vec2(16.0, 0.0),
            egui::Align2::LEFT_CENTER,
            format!("Take {n}"),
            egui::FontId::proportional(13.0),
            visuals.text_color(),
        );
        painter.rect_filled(
            rect.shrink2(egui::vec2(0.0, 1.0)),
            0.0,
            visuals.extreme_bg_color,
        );
        for l in grid.iter().filter(|l| l.level >= 2) {
            painter.vline(
                rect.left() + l.x,
                rect.y_range(),
                Stroke::new(1.0, visuals.weak_text_color().gamma_multiply(0.25)),
            );
        }
        let x_of = |t: i64| rect.left() + self.view.x(t as f64);
        let pieces: Vec<(i64, i64, bool)> = track
            .clips
            .iter()
            .filter_map(|c| match c {
                Clip::Audio(a) if a.asset == asset => {
                    Some((a.start.0, a.start.0 + a.length.0, !a.muted))
                }
                _ => None,
            })
            .collect();
        for &(s, e, active) in &pieces {
            let r = Rect::from_min_max(
                Pos2::new(x_of(s), rect.top() + 4.0),
                Pos2::new(x_of(e), rect.bottom() - 4.0),
            );
            if r.right() < rect.left() || r.left() > rect.right() {
                continue;
            }
            let fill = if active {
                color.gamma_multiply(0.85)
            } else {
                color.gamma_multiply(0.2)
            };
            painter.rect_filled(r, 0.0, fill);
            if active {
                painter.rect_stroke(
                    r,
                    0.0,
                    Stroke::new(1.0, ui.visuals().strong_text_color()),
                    egui::StrokeKind::Inside,
                );
            }
        }

        let resp = ui.interact(
            rect,
            ui.scope_id().with(("take", track.id, asset)),
            Sense::click_and_drag(),
        );
        let tick_at = |x: f32| self.view.tick(x - rect.left()).max(0.0);
        let meter = project.meter();
        if resp.clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                let t = tick_at(p.x) as i64;
                if let Some(&(s, e, _)) = pieces.iter().find(|(s, e, _)| (*s..*e).contains(&t)) {
                    self.pending_comp = Some((track.id, asset, Tick(s), Tick(e)));
                }
            }
        }
        if resp.drag_started() {
            if let Some(p) = resp.interact_pointer_pos() {
                self.take_drag = Some((track.id, asset, tick_at(p.x)));
            }
        }
        if let Some((tid, a, from)) = self.take_drag.filter(|d| d.0 == track.id && d.1 == asset) {
            let to = ui
                .input(|i| i.pointer.latest_pos())
                .map_or(from, |p| tick_at(p.x));
            let (t0, t1) = (
                self.snap.round(from.min(to), &meter),
                self.snap.round(from.max(to), &meter),
            );
            painter.rect_filled(
                Rect::from_min_max(
                    Pos2::new(x_of(t0.0), rect.top()),
                    Pos2::new(x_of(t1.0), rect.bottom()),
                ),
                0.0,
                visuals.selection.bg_fill.gamma_multiply(0.35),
            );
            if !ui.input(|i| i.pointer.primary_down()) {
                self.take_drag = None;
                if t1 > t0 {
                    self.pending_comp = Some((tid, a, t0, t1));
                }
            }
        }
        if resp.hovered() && self.take_drag.is_none() {
            resp.on_hover_text(format!(
                "Take {n}: drag to use it for a range, click a piece to use it there"
            ));
        }
    }

    /// An extra automation row: name and mode on the left, the curve on the right.
    #[allow(clippy::too_many_arguments)]
    fn extra_lane(
        &mut self,
        ui: &mut Ui,
        track: &Track,
        target: ParamTarget,
        (header, rect): (Rect, Rect),
        grid: &[GridLine],
        playhead: Option<f64>,
        project: &Project,
        actions: &mut Vec<UiAction>,
    ) {
        let visuals = ui.visuals().clone();
        let painter = ui.painter_at(header);
        painter.rect_filled(
            header.shrink2(egui::vec2(0.0, 1.0)),
            0.0,
            visuals.faint_bg_color,
        );
        let [r, g, b] = track.color;
        painter.rect_filled(
            Rect::from_min_size(header.min, egui::vec2(6.0, header.height())),
            0.0,
            Color32::from_rgb(r, g, b).gamma_multiply(0.5),
        );
        let name = self
            .targets
            .get(&track.id)
            .and_then(|v| v.iter().find(|t| t.0 == target))
            .map_or("?".to_owned(), |t| t.1.clone());
        let lane = track.automation.iter().find(|l| l.target == target);
        in_row(ui, header.shrink2(egui::vec2(16.0, 6.0)), |ui| {
            ui.add(egui::Label::new(egui::RichText::new(name).small()).truncate());
            ui.horizontal(|ui| {
                let mut mode = lane.map_or(AutoMode::Read, |l| l.mode);
                let before = mode;
                egui::ComboBox::from_id_salt(("auto_mode", track.id, target))
                    .width(54.0)
                    .selected_text(AUTO_MODES.iter().find(|m| m.0 == mode).map_or("", |m| m.1))
                    .show_ui(ui, |ui| {
                        for (m, n) in AUTO_MODES {
                            ui.selectable_value(&mut mode, m, n);
                        }
                    });
                if mode != before {
                    actions.push(Self::auto_edit(track, target, |l| l.mode = mode));
                }
                if ui
                    .small_button("Show")
                    .on_hover_text("Show this lane over the clips")
                    .clicked()
                {
                    self.auto_target.insert(track.id, target);
                }
            });
        });
        let painter = ui.painter_at(rect);
        painter.rect_filled(
            rect.shrink2(egui::vec2(0.0, 1.0)),
            0.0,
            visuals.extreme_bg_color,
        );
        let base = visuals.weak_text_color();
        for l in grid.iter().filter(|l| l.level >= 2) {
            painter.vline(
                rect.left() + l.x,
                rect.y_range(),
                Stroke::new(1.0, base.gamma_multiply(0.25)),
            );
        }
        self.auto_lane(ui, track, target, rect, project, actions);
        if let Some(t) = playhead {
            let x = rect.left() + self.view.x(t);
            if rect.x_range().contains(x) {
                ui.painter_at(rect)
                    .vline(x, rect.y_range(), Stroke::new(1.0, playhead_color()));
            }
        }
    }

    /// Automation curve over a track lane, with point editing.
    fn auto_lane(
        &mut self,
        ui: &mut Ui,
        track: &Track,
        target: ParamTarget,
        rect: Rect,
        project: &Project,
        actions: &mut Vec<UiAction>,
    ) {
        let info = self
            .targets
            .get(&track.id)
            .and_then(|v| v.iter().find(|t| t.0 == target))
            .map(|t| t.2);
        let stored = track.automation.iter().find(|l| l.target == target);
        let dragging = self
            .auto_drag
            .clone()
            .filter(|d| d.track == track.id && d.target == target);
        let mut points = stored.map(|l| l.points.clone()).unwrap_or_default();
        let (pointer, down) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down()));
        let area = rect.shrink2(egui::vec2(0.0, 6.0));
        let y_of = |v: f32| area.bottom() - v.clamp(0.0, 1.0) * area.height();
        let v_of = |y: f32| ((area.bottom() - y) / area.height()).clamp(0.0, 1.0);
        let x_of = |t: i64| rect.left() + self.view.x(t as f64);
        let meter = project.meter();

        // Drag preview.
        if let (Some(d), Some(p)) = (dragging.as_ref(), pointer) {
            points = d.orig.clone();
            if d.bend {
                let dv = (d.origin.y - p.y) / area.height();
                if let Some(pt) = points.get_mut(d.index) {
                    pt.curve = (pt.curve + dv * 2.0).clamp(-1.0, 1.0);
                }
            } else if let Some(pt) = points.get_mut(d.index) {
                let tick = self.view.tick(p.x - rect.left()).max(0.0);
                pt.tick = self.snap.round(tick, &meter);
                pt.value = v_of(p.y);
            }
            points.sort_by_key(|p| p.tick);
        }

        // Draw: dim the clips, then the curve and the points.
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, Color32::from_black_alpha(110));
        let color = Color32::from_rgb(255, 170, 60);
        let lane = AutomationLane {
            target,
            points: points.clone(),
            mode: stored.map_or(AutoMode::Read, |l| l.mode),
        };
        if !points.is_empty() {
            let mut line = Vec::new();
            let mut x = rect.left();
            while x <= rect.right() {
                let tick = self.view.tick(x - rect.left());
                if let Some(v) = lane.value_at(tick) {
                    line.push(Pos2::new(x, y_of(v)));
                }
                x += 3.0;
            }
            painter.add(egui::Shape::line(line, Stroke::new(1.5, color)));
            for p in &points {
                let c = Pos2::new(x_of(p.tick.0), y_of(p.value));
                if rect.x_range().contains(c.x) {
                    painter.circle_filled(c, POINT_R, color);
                }
            }
        } else {
            painter.text(
                Pos2::new(rect.left() + 8.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                "Click to add automation points",
                egui::FontId::proportional(11.0),
                Color32::from_gray(150),
            );
        }
        if lane.mode == AutoMode::Off {
            painter.rect_filled(rect, 0.0, Color32::from_black_alpha(80));
        }

        // Hover value.
        let resp = ui.interact(
            rect,
            ui.scope_id().with(("auto", track.id, target)),
            Sense::click_and_drag(),
        );
        let hit = |p: Pos2| {
            points.iter().position(|pt| {
                (x_of(pt.tick.0) - p.x).abs() <= POINT_R + 2.0
                    && (y_of(pt.value) - p.y).abs() <= POINT_R + 2.0
            })
        };
        if let (Some(p), Some(info)) = (resp.hover_pos(), info) {
            let v = lane
                .value_at(self.view.tick(p.x - rect.left()))
                .unwrap_or(v_of(p.y));
            resp.clone().on_hover_text(format!(
                "{}\nClick: add point · drag: move · right-click: delete · Alt+drag: bend",
                info.format(info.from_normalized(v))
            ));
        }
        if resp.secondary_clicked() {
            if let Some(i) = resp.interact_pointer_pos().and_then(hit) {
                actions.push(Self::auto_edit(track, target, |l| {
                    if i < l.points.len() {
                        l.points.remove(i);
                    }
                }));
            }
        }
        if resp.clicked() {
            if let Some(p) = resp.interact_pointer_pos().filter(|p| hit(*p).is_none()) {
                let tick = self
                    .snap
                    .round(self.view.tick(p.x - rect.left()).max(0.0), &meter);
                let value = v_of(p.y);
                actions.push(Self::auto_edit(track, target, |l| {
                    l.points.retain(|pt| pt.tick != tick);
                    l.points.push(AutoPoint {
                        tick,
                        value,
                        curve: 0.0,
                    });
                }));
            }
        }
        if resp.drag_started() {
            if let Some(p) = resp.interact_pointer_pos() {
                let alt = ui.input(|i| i.modifiers.alt);
                let start = match hit(p) {
                    Some(i) if !alt => Some((i, false)),
                    _ if alt => {
                        let tick = self.view.tick(p.x - rect.left());
                        let i = points.partition_point(|pt| (pt.tick.0 as f64) <= tick);
                        (i > 0 && i < points.len()).then(|| (i - 1, true))
                    }
                    _ => None,
                };
                if let Some((index, bend)) = start {
                    self.auto_drag = Some(AutoDrag {
                        track: track.id,
                        target,
                        index,
                        bend,
                        origin: p,
                        orig: points.clone(),
                    });
                }
            }
        }
        if dragging.is_some() && !down {
            self.auto_drag = None;
            actions.push(Self::auto_edit(track, target, |l| l.points = points));
        }
    }
}

/// Two thin level bars (left/right RMS, −60…0 dB) at the right edge of a track header.
fn header_meter(ui: &Ui, header: Rect, level: [f32; 2]) {
    let painter = ui.painter_at(header);
    let h = header.height() - 12.0;
    for (k, v) in level.into_iter().enumerate() {
        let db = musiton_core::units::gain_to_db(v);
        let x = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
        let left = header.right() - 9.0 + k as f32 * 4.0;
        let bar = Rect::from_min_max(
            Pos2::new(left, header.bottom() - 6.0 - h * x),
            Pos2::new(left + 3.0, header.bottom() - 6.0),
        );
        let color = if db > -3.0 {
            Color32::from_rgb(240, 80, 60)
        } else if db > -12.0 {
            Color32::from_rgb(230, 200, 60)
        } else {
            Color32::from_rgb(90, 200, 110)
        };
        painter.rect_filled(bar, 0.0, color);
    }
}

/// Puts widgets into `rect` of a row that is already allocated. A scope would move the
/// place of the next row to the end of the widgets.
fn in_row<R>(ui: &mut Ui, rect: Rect, add: impl FnOnce(&mut Ui) -> R) -> R {
    add(&mut ui.new_child(UiBuilder::new().max_rect(rect)))
}

/// Open/close triangle of a folder header.
pub(crate) fn folder_toggle(ui: &mut Ui, open: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), Sense::click());
    let c = rect.center();
    let color = if resp.hovered() {
        ui.visuals().strong_text_color()
    } else {
        ui.visuals().text_color()
    };
    let pts = if open {
        vec![
            c + egui::vec2(-5.0, -3.0),
            c + egui::vec2(5.0, -3.0),
            c + egui::vec2(0.0, 4.0),
        ]
    } else {
        vec![
            c + egui::vec2(-3.0, -5.0),
            c + egui::vec2(4.0, 0.0),
            c + egui::vec2(-3.0, 5.0),
        ]
    };
    ui.painter()
        .add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
    resp
}

/// Header indentation per folder level.
const FOLDER_INDENT: f32 = 14.0;

/// One undo step that moves `id` into `folder` (`None` = top level) and places it after
/// the folder's last track, so folder contents stay together. A folder takes its whole
/// contents along. Moving a folder into itself or one of its subfolders does nothing.
fn move_into_folder(project: &Project, id: TrackId, folder: Option<TrackId>) -> Option<UiAction> {
    Some(UiAction::Edit {
        edit: folder_edit(project, id, folder)?,
        merge: false,
    })
}

/// The edit that moves `id` with its contents into `folder` (`None` = top level), behind the
/// folder's last track; `None` when it would end up inside itself.
pub fn folder_edit(project: &Project, id: TrackId, folder: Option<TrackId>) -> Option<Edit> {
    let inside = |t: TrackId, f: TrackId| t == f || project.ancestors(t).any(|a| a == f);
    if folder.is_some_and(|f| inside(f, id)) {
        return None;
    }
    project.track_index(id)?;
    let order: Vec<TrackId> = project.tracks.iter().map(|t| t.id).collect();
    let (block, mut rest): (Vec<TrackId>, Vec<TrackId>) =
        order.iter().partition(|&&t| inside(t, id));
    if let Some(f) = folder {
        let end = rest.iter().rposition(|&t| inside(t, f))?;
        let at = end + 1;
        rest.splice(at..at, block);
    } else {
        // Moving out keeps the position.
        rest = order.clone();
    }
    let mut edits = reorder(order, &rest);
    edits.push(Edit::SetParent { id, parent: folder });
    Some(Edit::Batch(edits))
}

/// The edit that puts `id` with its contents at row `place` (0 = the top), or as near to it as
/// it can be without landing inside another folder; `None` when it is there already.
pub fn place_edit(project: &Project, id: TrackId, place: usize) -> Option<Edit> {
    let order: Vec<TrackId> = project.tracks.iter().map(|t| t.id).collect();
    let inside = |t: TrackId, f: TrackId| t == f || project.ancestors(t).any(|a| a == f);
    let (block, mut rest): (Vec<TrackId>, Vec<TrackId>) =
        order.iter().partition(|&&t| inside(t, id));
    let parent = project.track(id)?.parent;
    // It can stand before any track of the same folder, or behind the folder's last one.
    let end = match parent {
        Some(f) => rest.iter().rposition(|&t| inside(t, f))? + 1,
        None => rest.len(),
    };
    let beside = |t: &TrackId| project.track(*t).is_some_and(|t| t.parent == parent);
    let places = (0..rest.len()).filter(|i| rest.get(*i).is_some_and(beside));
    let at = places.chain([end]).min_by_key(|i| i.abs_diff(place))?;
    rest.splice(at..at, block);
    let edits = reorder(order, &rest);
    (!edits.is_empty()).then_some(Edit::Batch(edits))
}

/// `MoveTrack` edits that turn the track order `current` into `target` (same tracks).
fn reorder(mut current: Vec<TrackId>, target: &[TrackId]) -> Vec<Edit> {
    let mut edits = Vec::new();
    for (to, id) in target.iter().enumerate() {
        let Some(from) = current.iter().position(|t| t == id) else {
            continue;
        };
        if from != to {
            let t = current.remove(from);
            current.insert(to, t);
            edits.push(Edit::MoveTrack { from, to });
        }
    }
    edits
}

/// What a row of the track list shows.
#[derive(Debug, Clone, Copy, PartialEq)]
enum RowKind {
    /// The track itself.
    Track,
    /// An extra automation lane of the track.
    Lane(ParamTarget),
    /// A recorded take of the track (asset, number shown).
    Take(AssetId, usize),
}

/// Height of the tempo lane.
const TEMPO_HEIGHT: f32 = 48.0;

/// BPM range shown by the tempo lane: the points' range with some room, at least 60…180.
fn tempo_range(points: &[TempoPoint]) -> (f64, f64) {
    let (min, max) = points.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| {
        (lo.min(p.bpm), hi.max(p.bpm))
    });
    ((min - 20.0).clamp(10.0, 60.0), (max + 20.0).max(180.0))
}

/// Decay and sustain of an audio clip's volume envelope (attack and release are the fades).
fn envelope_ui(ui: &mut Ui, a: &AudioClip, track: Option<TrackId>, pending: &mut Vec<UiAction>) {
    let mut beats = a.decay.0 as f64 / musiton_core::PPQ as f64;
    let mut sustain = a.sustain_db;
    ui.horizontal(|ui| {
        ui.label("Envelope").on_hover_text(
            "After the fade-in the level falls during the decay to the sustain level \
                 and stays there until the fade-out",
        );
        let d = ui.add(
            egui::DragValue::new(&mut beats)
                .range(0.0..=64.0)
                .speed(0.05)
                .max_decimals(2)
                .prefix("decay ")
                .suffix(" beats"),
        );
        let s = ui.add(
            egui::DragValue::new(&mut sustain)
                .range(-60.0..=0.0)
                .speed(0.2)
                .max_decimals(1)
                .prefix("sustain ")
                .suffix(" dB"),
        );
        if let (true, Some(t)) = (d.changed() || s.changed(), track) {
            let mut c = a.clone();
            c.decay = Tick((beats * musiton_core::PPQ as f64).round() as i64);
            c.sustain_db = sustain;
            pending.push(UiAction::Edit {
                edit: Edit::ReplaceClip {
                    track: t,
                    clip: Clip::Audio(c),
                },
                merge: !(d.drag_started() || s.drag_started()),
            });
        }
    });
}

/// The steps that consolidate `clips`: per track with two or more of them, MIDI clips are
/// merged here, audio clips are mixed by the app.
fn consolidate(project: &mut Project, clips: &[(TrackId, Clip)]) -> Vec<UiAction> {
    let mut tracks: Vec<TrackId> = clips.iter().map(|(t, _)| *t).collect();
    tracks.dedup();
    let mut out = Vec::new();
    let mut edits = Vec::new();
    for t in tracks {
        let mine: Vec<&Clip> = clips
            .iter()
            .filter(|(x, _)| *x == t)
            .map(|(_, c)| c)
            .collect();
        let midi: Vec<&MidiClip> = mine
            .iter()
            .filter_map(|c| match c {
                Clip::Midi(m) => Some(m),
                Clip::Audio(_) => None,
            })
            .collect();
        if midi.len() == mine.len() {
            let id = ClipId(project.next_id);
            if let Some(m) = clip_edit::consolidate_midi(&midi, id) {
                project.alloc_id();
                edits.extend(mine.iter().map(|c| Edit::RemoveClip {
                    track: t,
                    clip: c.id(),
                    removed: None,
                }));
                edits.push(Edit::AddClip {
                    track: t,
                    clip: Some(Clip::Midi(m)),
                });
            }
        } else if mine.len() > 1 {
            out.push(UiAction::ConsolidateAudio {
                track: t,
                clips: mine.iter().map(|c| c.id()).collect(),
            });
        }
    }
    if !edits.is_empty() {
        out.insert(
            0,
            UiAction::Edit {
                edit: Edit::Batch(edits),
                merge: false,
            },
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_project::UndoStack;

    fn project() -> Project {
        let mut p = Project::default();
        for (id, kind) in [
            (1, TrackKind::Audio),
            (2, TrackKind::Folder),
            (3, TrackKind::Audio),
            (4, TrackKind::Audio),
        ] {
            p.tracks.push(Track {
                id: TrackId(id),
                kind,
                ..Track::default()
            });
        }
        p.tracks[2].parent = Some(TrackId(2));
        p
    }

    fn apply(p: &mut Project, a: Option<UiAction>) {
        let Some(UiAction::Edit { edit, .. }) = a else {
            panic!("no edit");
        };
        UndoStack::default().perform(p, edit, false).unwrap();
    }

    fn order(p: &Project) -> Vec<(u64, Option<u64>)> {
        p.tracks
            .iter()
            .map(|t| (t.id.0, t.parent.map(|x| x.0)))
            .collect()
    }

    #[test]
    fn warping_starts_at_the_tempo_of_the_file() {
        let mut a = AudioClip::default();
        assert_eq!(warp_start(&a, None, 120.0), 120.0);
        assert_eq!(warp_start(&a, Some(140.0), 120.0), 140.0);
        // Heard an octave too fast: ticking the box must not change a loop that fits.
        assert_eq!(warp_start(&a, Some(170.0), 85.0), 85.0);
        a.warp = Some(musiton_project::Warp::new(99.0));
        assert_eq!(warp_start(&a, Some(140.0), 120.0), 99.0);
    }

    #[test]
    fn moving_into_a_folder_places_the_track_after_its_contents() {
        // Track 1 (above the folder) moves in after track 3.
        let mut p = project();
        let a = move_into_folder(&p, TrackId(1), Some(TrackId(2)));
        apply(&mut p, a);
        assert_eq!(
            order(&p),
            [(2, None), (3, Some(2)), (1, Some(2)), (4, None)]
        );
        // Track 4 (below) moves in at the end of the folder (it already is).
        let mut p = project();
        let a = move_into_folder(&p, TrackId(4), Some(TrackId(2)));
        apply(&mut p, a);
        assert_eq!(
            order(&p),
            [(1, None), (2, None), (3, Some(2)), (4, Some(2))]
        );
        // Moving out keeps the position.
        let a = move_into_folder(&p, TrackId(3), None);
        apply(&mut p, a);
        assert_eq!(order(&p), [(1, None), (2, None), (3, None), (4, Some(2))]);
    }

    #[test]
    fn a_folder_moves_into_another_folder_with_its_tracks() {
        // 1, folder 2 [3], 4, folder 5 [6]: folder 2 moves into folder 5.
        let mut p = project();
        for (id, kind, parent) in [(5, TrackKind::Folder, None), (6, TrackKind::Audio, Some(5))] {
            p.tracks.push(Track {
                id: TrackId(id),
                kind,
                parent: parent.map(TrackId),
                ..Track::default()
            });
        }
        let a = move_into_folder(&p, TrackId(2), Some(TrackId(5)));
        apply(&mut p, a);
        assert_eq!(
            order(&p),
            [
                (1, None),
                (4, None),
                (5, None),
                (6, Some(5)),
                (2, Some(5)),
                (3, Some(2))
            ]
        );
        // A folder cannot move into its own subfolder.
        assert!(move_into_folder(&p, TrackId(5), Some(TrackId(2))).is_none());
    }

    #[test]
    fn closed_folders_hide_their_tracks() {
        let p = project();
        let mut a = Arrange::new();
        assert_eq!(a.rows(&p).len(), 4);
        a.collapsed.insert(TrackId(2));
        let shown: Vec<usize> = a.rows(&p).into_iter().map(|(i, _)| i).collect();
        assert_eq!(shown, [0, 1, 3]);
    }
}

#[cfg(test)]
mod header_tests {
    use super::*;
    use musiton_core::ids::DeviceId;
    use musiton_project::DeviceSlot;

    #[test]
    fn the_header_names_the_instrument() {
        let names = HashMap::from([("polysynth", "Polysynth")]);
        let mut t = Track {
            kind: TrackKind::Instrument,
            ..Track::default()
        };
        assert_eq!(header_kind(&t, &names), "Polysynth", "the engine's default");
        t.devices
            .push(DeviceSlot::builtin(DeviceId(1), "polysynth"));
        assert_eq!(header_kind(&t, &names), "Polysynth");
        t.devices[0] = DeviceSlot::builtin(DeviceId(1), "eq");
        assert_eq!(header_kind(&t, &names), "No instrument");
        t.kind = TrackKind::Audio;
        assert_eq!(header_kind(&t, &names), "Audio");
    }
}
