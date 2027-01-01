//! The editor of an audio clip: its waveform large, with its hits, which can be dragged to
//! another place in the song (warp markers) or drawn to the grid all at once.

use egui::{Color32, Pos2, Rect, Sense, Stroke, Ui};
use musiton_core::audio::Peaks;
use musiton_core::ids::{ClipId, TrackId};
use musiton_core::Tick;
use musiton_project::snap::Snap;
use musiton_project::{clip_edit, links, AudioClip, Clip, Edit, Project};

use crate::clip_view::{paint_clip, ClipPaint};
use crate::view::TimelineView;
use crate::UiAction;

/// Height of the bar numbers.
const RULER: f32 = 20.0;
/// Height of the strip with the handles of the hits.
const HANDLES: f32 = 16.0;
/// How near the mouse must be to a handle (points).
const REACH: f32 = 7.0;
/// Grid lines closer than this are left out (points).
const LEAST_GRID: f32 = 7.0;

/// What the view needs besides the song.
pub struct AudioInput<'a> {
    /// The clip.
    pub clip: (TrackId, ClipId),
    /// Where its file has hits (seconds from the start of the file); `None` while it listens.
    pub hits: Option<&'a [f64]>,
    /// The waveform.
    pub peaks: Option<&'a Peaks>,
    /// Song position in ticks.
    pub playhead: Option<f64>,
}

/// A marker or hit being dragged.
struct Drag {
    /// Which moment of the file (seconds after the clip's start).
    secs: f64,
    /// Mouse position minus place of the moment when the drag began (points).
    grip: f32,
    /// The clip as it will be.
    clip: AudioClip,
}

/// State of the view.
pub struct AudioView {
    view: TimelineView,
    /// The clip it was fitted to, and where that began.
    shown: Option<(ClipId, Tick)>,
    grid: Snap,
    strength: f32,
    drag: Option<Drag>,
}

impl Default for AudioView {
    fn default() -> Self {
        Self {
            view: TimelineView::default(),
            shown: None,
            grid: Snap::Note {
                n: 16,
                triplet: false,
            },
            strength: 1.0,
            drag: None,
        }
    }
}

/// Seconds of the file before the clip's start.
fn offset(a: &AudioClip, peaks: &Peaks) -> f64 {
    a.source_offset.0 as f64 / f64::from(peaks.sample_rate.max(1))
}

impl AudioView {
    /// Draws the editor of the clip `input.clip` (nothing if it is gone).
    pub fn ui(&mut self, ui: &mut Ui, project: &Project, input: &AudioInput) -> Vec<UiAction> {
        let mut actions = Vec::new();
        let (track, id) = input.clip;
        let found = project
            .track(track)
            .and_then(|t| Some((t, t.clips.iter().find(|c| c.id() == id)?)));
        let Some((t, Clip::Audio(a))) = found else {
            return actions;
        };
        let Some(peaks) = input.peaks else {
            ui.weak("The clip's audio is not loaded.");
            return actions;
        };
        // Its hits, counted from the clip's start like the markers.
        let start = offset(a, peaks);
        let hits: Vec<f64> = input
            .hits
            .unwrap_or(&[])
            .iter()
            .map(|h| h - start)
            .collect();
        self.toolbar(
            ui,
            project,
            (track, a),
            (&hits, input.hits.is_some()),
            &mut actions,
        );

        let area = ui.available_rect_before_wrap();
        if area.height() < RULER + HANDLES + 20.0 || area.width() < 40.0 {
            return actions;
        }
        if self.shown != Some((id, a.start)) {
            self.shown = Some((id, a.start));
            self.drag = None;
            let (from, to) = (a.start.0, a.start.0 + a.length.0);
            self.view.fit(from as f64, to as f64, area.width());
        }
        let ruler = Rect::from_min_size(area.min, egui::vec2(area.width(), RULER));
        let wave = Rect::from_min_max(Pos2::new(area.left(), ruler.bottom()), area.max);
        self.zoom(ui, area);
        let r = ui.interact(
            ruler,
            ui.scope_id().with("audio_ruler"),
            Sense::click_and_drag(),
        );
        if let Some(p) = r
            .interact_pointer_pos()
            .filter(|_| r.clicked() || r.dragged())
        {
            let tick = self.view.tick(p.x - area.left()).max(0.0);
            let at = if ui.input(|i| i.modifiers.alt) {
                Tick(tick as i64)
            } else {
                self.grid.round(tick, &project.meter())
            };
            actions.push(UiAction::Locate(at));
        }
        self.edit(ui, project, (track, a), &hits, wave, &mut actions);
        let clip = self.drag.as_ref().map_or(a, |d| &d.clip).clone();
        self.paint(
            ui,
            project,
            (t.color, &t.name),
            &clip,
            &hits,
            input,
            (ruler, wave),
        );
        ui.allocate_rect(area, Sense::hover());
        actions
    }

    fn toolbar(
        &mut self,
        ui: &mut Ui,
        project: &Project,
        (track, a): (TrackId, &AudioClip),
        (hits, listened): (&[f64], bool),
        actions: &mut Vec<UiAction>,
    ) {
        ui.horizontal_wrapped(|ui| {
            let mut warped = a.warp.is_some();
            let r = ui.checkbox(&mut warped, "Warp to tempo").on_hover_text(
                "Stretch the audio to follow the song tempo (pitch stays). Moving a hit \
                 switches it on.",
            );
            if r.changed() {
                let bpm = project.tempo.bpm_at(a.start.0 as f64);
                let edits = links::warp(project, track, a, warped.then_some(bpm));
                actions.push(UiAction::Edit {
                    edit: Edit::Batch(edits),
                    merge: false,
                });
            }
            if let Some(w) = &a.warp {
                ui.weak(format!("{:.1} BPM", w.bpm));
            }
            ui.separator();
            ui.label("Grid");
            egui::ComboBox::from_id_salt("audio_grid")
                .width(60.0)
                .selected_text(self.grid.label())
                .show_ui(ui, |ui| {
                    for s in Snap::ALL {
                        ui.selectable_value(&mut self.grid, s, s.label());
                    }
                });
            let ready = !hits.is_empty() && self.grid != Snap::Off;
            let r = ui
                .add_enabled(ready, egui::Button::new("Hits to grid"))
                .on_hover_text("Moves every hit of the clip to the nearest line of the grid")
                .on_disabled_hover_text("Needs a grid and a clip with clear hits");
            if r.clicked() {
                let sr = f64::from(project.sample_rate);
                let mut c = clip_edit::warping(a, &project.tempo, sr);
                clip_edit::quantize_hits(
                    &mut c,
                    hits,
                    self.grid,
                    f64::from(self.strength),
                    &project.meter(),
                );
                actions.push(replace(project, track, a, c));
            }
            ui.add(
                egui::Slider::new(&mut self.strength, 0.0..=1.0)
                    .custom_formatter(|v, _| format!("{:.0} %", v * 100.0))
                    .custom_parser(|t| {
                        let v = t.trim_end_matches('%').trim().parse::<f64>().ok()?;
                        Some(v / 100.0)
                    }),
            )
            .on_hover_text("How far the hits move: less keeps some of the feeling");
            let markers = a.warp.as_ref().map_or(0, |w| w.markers.len());
            let r = ui
                .add_enabled(markers > 0, egui::Button::new("Remove markers"))
                .on_hover_text("Every hit goes back to where it was played");
            if r.clicked() {
                let mut c = a.clone();
                if let Some(w) = &mut c.warp {
                    w.markers.clear();
                }
                actions.push(replace(project, track, a, c));
            }
            ui.separator();
            ui.weak(match (listened, hits.is_empty()) {
                (false, _) => "Looking for hits…",
                (true, true) => "No clear hits. Double-click the waveform to set a marker.",
                (true, false) => {
                    "Drag a hit to move it (Alt: without the grid). Double-click sets or \
                     removes a marker."
                }
            });
        });
    }

    /// Wheel and Ctrl+wheel as in the piano roll.
    fn zoom(&mut self, ui: &Ui, area: Rect) {
        if !ui.rect_contains_pointer(area) {
            return;
        }
        let (zoom, delta, pointer) =
            ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta, i.pointer.hover_pos()));
        let zoom = zoom * crate::view::pinch(ui.ctx());
        if zoom != 1.0 {
            let anchor = pointer.map_or(0.0, |p| p.x - area.left()).max(0.0);
            self.view.zoom(zoom, anchor);
        }
        let dx = delta.x + delta.y;
        if dx != 0.0 {
            self.view.scroll_px(-dx);
        }
    }

    /// Screen position of the moment `secs` of `a`.
    fn x(&self, project: &Project, a: &AudioClip, secs: f64, area: Rect) -> f32 {
        area.left() + self.view.x(a.tick_at_source_secs(&project.tempo, secs))
    }

    /// The marker or, if there is none, the hit nearest to `x`.
    fn near(
        &self,
        project: &Project,
        a: &AudioClip,
        hits: &[f64],
        x: f32,
        area: Rect,
    ) -> Option<f64> {
        let markers = a.warp.iter().flat_map(|w| &w.markers).map(|m| m.secs);
        let away = |s: &f64| (self.x(project, a, *s, area) - x).abs();
        let inside = |s: &f64| {
            let t = a.tick_at_source_secs(&project.tempo, *s) - a.start.0 as f64;
            t > 0.0 && t < a.length.0 as f64 && away(s) <= REACH
        };
        let nearest = |a: &f64, b: &f64| away(a).total_cmp(&away(b));
        let marker = markers.filter(inside).min_by(nearest);
        marker.or_else(|| hits.iter().copied().filter(inside).min_by(nearest))
    }

    fn edit(
        &mut self,
        ui: &Ui,
        project: &Project,
        (track, a): (TrackId, &AudioClip),
        hits: &[f64],
        wave: Rect,
        actions: &mut Vec<UiAction>,
    ) {
        let r = ui.interact(
            wave,
            ui.scope_id().with("audio_wave"),
            Sense::click_and_drag(),
        );
        let sr = f64::from(project.sample_rate);
        let pointer = r.hover_pos().or(r.interact_pointer_pos());
        if self.drag.is_some()
            || pointer.is_some_and(|p| self.near(project, a, hits, p.x, wave).is_some())
        {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        if r.double_clicked() {
            if let Some(p) = pointer {
                let mut c = clip_edit::warping(a, &project.tempo, sr);
                let tick = self.view.tick(p.x - wave.left());
                let secs = self.near(project, a, hits, p.x, wave);
                let secs = secs.unwrap_or_else(|| a.source_secs(&project.tempo, tick));
                let inside = tick > a.start.0 as f64 && tick < (a.start.0 + a.length.0) as f64;
                let changed = c.warp.as_mut().is_some_and(|w| {
                    let here = Tick(w.tick_at(secs).round() as i64);
                    w.remove(secs) || inside && w.put(secs, here).is_some()
                });
                if changed {
                    actions.push(replace(project, track, a, c));
                }
            }
        }
        if r.drag_started_by(egui::PointerButton::Primary) {
            // Where the button went down: the mouse has moved on a little since.
            let press = ui.input(|i| i.pointer.press_origin());
            let grabbed = press.and_then(|p| {
                let secs = self.near(project, a, hits, p.x, wave)?;
                Some((secs, p.x - self.x(project, a, secs, wave)))
            });
            self.drag = grabbed.map(|(secs, grip)| Drag {
                secs,
                grip,
                clip: a.clone(),
            });
        }
        if let (Some(d), Some(p)) = (&mut self.drag, r.interact_pointer_pos()) {
            let tick = self.view.tick(p.x - d.grip - wave.left());
            let free = ui.input(|i| i.modifiers.alt);
            let tick = if free {
                Tick(tick.round() as i64)
            } else {
                self.grid.round(tick, &project.meter())
            };
            d.clip = clip_edit::warping(a, &project.tempo, sr);
            let warp = d.clip.warp.as_mut();
            let to = Tick(tick.0 - a.start.0);
            if warp.and_then(|w| w.move_hit(d.secs, to, hits)).is_none() {
                // No room: nothing changes, warping stays off if it was.
                d.clip = a.clone();
            }
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.drag = None;
        }
        if r.drag_stopped() {
            if let Some(d) = self.drag.take().filter(|d| d.clip != *a) {
                actions.push(replace(project, track, a, d.clip));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint(
        &self,
        ui: &Ui,
        project: &Project,
        (color, name): ([u8; 3], &str),
        a: &AudioClip,
        hits: &[f64],
        input: &AudioInput,
        (ruler, wave): (Rect, Rect),
    ) {
        let shades = crate::look::shades(ui.visuals());
        let p = ui.painter().with_clip_rect(ruler.union(wave));
        p.rect_filled(ruler, 0.0, shades.sunken);
        p.rect_filled(wave, 0.0, shades.sunken);
        let left = wave.left();
        let body = Rect::from_min_max(Pos2::new(left, wave.top() + HANDLES), wave.max);
        let clip = Clip::Audio(a.clone());
        let (from, to) = (a.start.0 as f64, (a.start.0 + a.length.0) as f64);
        paint_clip(
            &p,
            &ClipPaint {
                clip: &clip,
                rect: Rect::from_x_y_ranges(
                    left + self.view.x(from)..=left + self.view.x(to),
                    body.y_range(),
                ),
                clip_to: body,
                color,
                selected: false,
                linked: links::is_linked(project, &clip),
                partner: false,
                name,
                peaks: input.peaks,
                view: &self.view,
                lane_left: left,
                fade_handles: false,
                tempo: &project.tempo,
            },
        );
        self.paint_grid(ui, &p, project, ruler, wave);

        // The hits as small marks, the markers as handles with a line.
        let weak = ui.visuals().weak_text_color();
        let accent = crate::look::accent(ui.ctx());
        let inside = |secs: f64| {
            let t = a.tick_at_source_secs(&project.tempo, secs);
            (t >= from && t <= to).then(|| left + self.view.x(t))
        };
        let foot = wave.top() + HANDLES;
        for x in hits.iter().filter_map(|h| inside(*h)) {
            let head = Rect::from_center_size(Pos2::new(x, foot - 5.0), egui::vec2(5.0, 9.0));
            p.rect_filled(head, 0.0, weak);
        }
        for m in a.warp.iter().flat_map(|w| &w.markers) {
            let Some(x) = inside(m.secs) else { continue };
            let held = self
                .drag
                .as_ref()
                .is_some_and(|d| (d.secs - m.secs).abs() < 1e-3);
            let color = if held { crate::look::BRIGHT } else { accent };
            let head = Rect::from_center_size(Pos2::new(x, foot - 6.0), egui::vec2(9.0, 12.0));
            p.rect_filled(head, 0.0, color);
            p.vline(x, wave.y_range(), Stroke::new(1.0, color));
        }
        if let Some(t) = input.playhead {
            let x = left + self.view.x(t);
            let color = crate::look::mark(ui.visuals().dark_mode, 255);
            p.vline(x, ruler.top()..=wave.bottom(), Stroke::new(1.0, color));
        }
    }

    /// Bars with their numbers, and the lines of the grid where there is room.
    fn paint_grid(&self, ui: &Ui, p: &egui::Painter, project: &Project, ruler: Rect, wave: Rect) {
        let meter = project.meter();
        let dark = ui.visuals().dark_mode;
        let left = wave.left();
        let from = Tick(self.view.tick(0.0).max(0.0) as i64);
        let to = Tick(self.view.tick(wave.width()).ceil() as i64);
        let mut last_label = f32::MIN;
        for (bar, tick, sig) in meter.bars(meter.bar_start(from), to) {
            let x = left + self.view.x(tick.0 as f64);
            p.vline(
                x,
                ruler.top()..=wave.bottom(),
                Stroke::new(1.0, crate::look::mark(dark, 110)),
            );
            if x - last_label > 34.0 {
                last_label = x;
                p.text(
                    Pos2::new(x + 4.0, ruler.center().y),
                    egui::Align2::LEFT_CENTER,
                    format!("{}", bar + 1),
                    egui::FontId::proportional(11.0),
                    ui.visuals().text_color(),
                );
            }
            let Some(step) = self.grid.step(sig).filter(|s| *s > 0) else {
                continue;
            };
            if step as f32 * self.view.px_per_tick < LEAST_GRID {
                continue;
            }
            let bar_len = sig.ticks_per_bar();
            let beat = sig.ticks_per_beat().max(1);
            for t in (step..bar_len).step_by(step as usize) {
                let x = left + self.view.x((tick.0 + t) as f64);
                let alpha = if t % beat == 0 { 70 } else { 32 };
                let color: Color32 = crate::look::mark(dark, alpha);
                p.vline(x, wave.y_range(), Stroke::new(1.0, color));
            }
        }
    }
}

/// The edit that puts `c` in the place of `a`. Where that switches warping on, copies linked to
/// it keep the audio they cover, as with the checkbox.
fn replace(project: &Project, track: TrackId, a: &AudioClip, c: AudioClip) -> UiAction {
    let bpm = c.warp.as_ref().filter(|_| a.warp.is_none()).map(|w| w.bpm);
    let mut edits = match bpm {
        Some(bpm) => links::warp(project, track, a, Some(bpm)),
        None => Vec::new(),
    };
    edits.push(Edit::ReplaceClip {
        track,
        clip: Clip::Audio(c),
    });
    UiAction::Edit {
        edit: Edit::Batch(edits),
        merge: false,
    }
}
