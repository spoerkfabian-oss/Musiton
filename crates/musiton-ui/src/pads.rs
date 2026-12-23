//! Looper pads view: a 4 × 4 grid of loops to start and stop live, record into, or fill
//! from a clip.

use egui::{Color32, Sense, Stroke, Ui};
use musiton_core::ids::{ClipId, TrackId};
use musiton_project::{pads_shown, Pad, Project, PAD_COLUMNS};

/// What a pad shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PadState {
    /// No loop.
    Empty,
    /// A loop, not running.
    Idle,
    /// Starts at the next bar.
    Queued,
    /// Running; how far through its loop (0..1).
    Playing(f32),
    /// Running, stops at the next bar.
    Stopping(f32),
    /// Waiting for the bar where its recording starts.
    Armed,
    /// Recording; how far (0..1).
    Recording(f32),
}

/// What the person did on the pads.
#[derive(Debug, Clone, PartialEq)]
pub enum PadAction {
    /// Start or stop a pad.
    Press(usize),
    /// Record the live input of the selected track into a pad.
    Record(usize),
    /// Stop recording.
    CancelRecord,
    /// Copy a clip into a pad.
    TakeClip {
        /// The pad.
        pad: usize,
        /// The clip's track.
        track: TrackId,
        /// The clip.
        clip: ClipId,
    },
    /// Empty a pad.
    Clear(usize),
    /// Stop every pad at the next bar.
    StopAll,
    /// Write what the pads play into the song (on/off).
    WriteToSong(bool),
    /// Bars a recording lasts.
    RecordBars(u32),
}

/// Inputs for [`pads_ui`].
pub struct PadsInput<'a> {
    /// What each pad shows.
    pub states: &'a [PadState],
    /// The selected instrument track (what "Record" records).
    pub track: Option<TrackId>,
    /// A MIDI clip to copy into a pad (the open or selected one).
    pub clip: Option<(TrackId, ClipId)>,
    /// Whether what the pads play is written into the song.
    pub write_to_song: bool,
    /// Bars a recording lasts.
    pub record_bars: u32,
}

/// Draws the pads; returns what the person did.
pub fn pads_ui(ui: &mut Ui, project: &Project, input: &PadsInput) -> Vec<PadAction> {
    let mut out = Vec::new();
    ui.horizontal(|ui| {
        if ui
            .button("Stop all")
            .on_hover_text("Every pad stops at the next bar")
            .clicked()
        {
            out.push(PadAction::StopAll);
        }
        let mut write = input.write_to_song;
        if ui
            .checkbox(&mut write, "Write to song")
            .on_hover_text("When the song stops, what the pads played becomes clips")
            .changed()
        {
            out.push(PadAction::WriteToSong(write));
        }
        ui.separator();
        ui.label("Record");
        for bars in [1, 2, 4, 8] {
            let label = if bars == 1 {
                "1 bar".to_owned()
            } else {
                format!("{bars} bars")
            };
            if ui
                .selectable_label(input.record_bars == bars, label)
                .clicked()
            {
                out.push(PadAction::RecordBars(bars));
            }
        }
        ui.weak("Click a pad to start or stop it on the next bar; right-click for more.");
    });
    let track_name = |id: TrackId| project.track(id).map_or("—", |t| t.name.as_str());
    let size = egui::vec2(
        ((ui.available_width() - 30.0) / 4.0).clamp(90.0, 170.0),
        ((ui.available_height() - 30.0) / 4.0).clamp(40.0, 70.0),
    );
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Grid::new("looper-pads")
                .spacing([6.0, 6.0])
                .show(ui, |ui| {
                    for i in 0..pads_shown(&project.pads) {
                        let pad = project.pads.get(i).and_then(Option::as_ref);
                        let state = input.states.get(i).copied().unwrap_or(PadState::Empty);
                        let resp = pad_button(ui, size, i, pad, state, &track_name);
                        if resp.clicked() {
                            match (state, pad) {
                                (PadState::Armed | PadState::Recording(_), _) => {
                                    out.push(PadAction::CancelRecord);
                                }
                                (_, Some(_)) => out.push(PadAction::Press(i)),
                                (_, None) => {
                                    if input.track.is_some() {
                                        out.push(PadAction::Record(i));
                                    }
                                }
                            }
                        }
                        resp.context_menu(|ui| {
                            let rec = ui.add_enabled(
                                input.track.is_some(),
                                egui::Button::new(match input.track {
                                    Some(t) => format!("Record from \"{}\"", track_name(t)),
                                    None => "Record (select an instrument track)".to_owned(),
                                }),
                            );
                            if rec.clicked() {
                                out.push(PadAction::Record(i));
                                ui.close();
                            }
                            if let Some((track, clip)) = input.clip {
                                if ui.button("Take the selected clip").clicked() {
                                    out.push(PadAction::TakeClip {
                                        pad: i,
                                        track,
                                        clip,
                                    });
                                    ui.close();
                                }
                            }
                            if pad.is_some() && ui.button("Clear").clicked() {
                                out.push(PadAction::Clear(i));
                                ui.close();
                            }
                        });
                        if i % PAD_COLUMNS == PAD_COLUMNS - 1 {
                            ui.end_row();
                        }
                    }
                });
        });
    out
}

fn pad_button<'a>(
    ui: &mut Ui,
    size: egui::Vec2,
    i: usize,
    pad: Option<&Pad>,
    state: PadState,
    track_name: &dyn Fn(TrackId) -> &'a str,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let v = ui.visuals();
    let accent = Color32::from_rgb(90, 200, 120);
    let red = Color32::from_rgb(220, 70, 60);
    let (fill, border) = match state {
        PadState::Empty => (v.faint_bg_color, v.widgets.noninteractive.bg_stroke.color),
        PadState::Idle => (
            v.widgets.inactive.bg_fill,
            v.widgets.inactive.bg_stroke.color,
        ),
        PadState::Queued | PadState::Stopping(_) => (v.widgets.active.bg_fill, accent),
        PadState::Playing(_) => (accent.gamma_multiply(0.45), accent),
        PadState::Armed => (v.widgets.active.bg_fill, red),
        PadState::Recording(_) => (red.gamma_multiply(0.45), red),
    };
    let painter = ui.painter_at(rect);
    let fill = if resp.hovered() {
        fill.gamma_multiply(1.3)
    } else {
        fill
    };
    painter.rect_filled(rect, 6.0, fill);
    // Blink while waiting for the bar.
    let blink = (ui.input(|inp| inp.time) * 4.0) as i64 % 2 == 0;
    let width = match state {
        PadState::Queued | PadState::Armed | PadState::Stopping(_) if blink => 3.0,
        _ => 1.5,
    };
    painter.rect_stroke(
        rect,
        6.0,
        Stroke::new(width, border),
        egui::StrokeKind::Inside,
    );
    if let PadState::Playing(x) | PadState::Stopping(x) | PadState::Recording(x) = state {
        let bar = egui::Rect::from_min_size(
            egui::pos2(rect.left() + 4.0, rect.bottom() - 6.0),
            egui::vec2((rect.width() - 8.0) * x.clamp(0.0, 1.0), 3.0),
        );
        painter.rect_filled(bar, 1.0, border);
    }
    let (title, sub) = match pad {
        Some(p) => (
            p.name.clone(),
            format!("{} · {} notes", track_name(p.track), p.notes.len()),
        ),
        None => (format!("Pad {}", i + 1), "empty".to_owned()),
    };
    let text = v.strong_text_color();
    painter.text(
        rect.left_top() + egui::vec2(8.0, 6.0),
        egui::Align2::LEFT_TOP,
        title,
        egui::FontId::proportional(13.0),
        text,
    );
    painter.text(
        rect.left_top() + egui::vec2(8.0, 24.0),
        egui::Align2::LEFT_TOP,
        sub,
        egui::FontId::proportional(10.0),
        v.weak_text_color(),
    );
    let hint = match (state, pad) {
        (PadState::Armed, _) => "Recording starts on the next bar — click to cancel",
        (PadState::Recording(_), _) => "Recording — click to cancel",
        (PadState::Queued, _) => "Starts on the next bar",
        (PadState::Stopping(_), _) => "Stops on the next bar",
        (PadState::Playing(_), _) => "Playing — click to stop on the next bar",
        (_, Some(_)) => "Click to start on the next bar",
        (_, None) => "Click to record the selected track's live input into this pad",
    };
    resp.on_hover_text(hint)
}
