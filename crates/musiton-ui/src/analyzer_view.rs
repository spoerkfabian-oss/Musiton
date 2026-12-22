//! The analyzer effect's display in the device panel: a spectrum with averages and peak
//! hold, a waveform, or a stereo picture with a mono check.

use egui::{Align2, Color32, FontId, Mesh, Painter, Pos2, Rect, Sense, Shape, Stroke, Ui};

use crate::device_picture::PicSize;

/// What the display shows now (worked out by the app from the latest sound).
#[derive(Debug, Clone, PartialEq)]
pub struct AnalyzerFrame {
    /// The chosen view with its data.
    pub trace: Trace,
    /// How alike left and right are: 1 = mono, 0 = unrelated, below 0 = out of phase.
    /// `None` in silence.
    pub correlation: Option<f32>,
    /// Seconds the averages need to follow the sound.
    pub speed: f32,
    /// Ids of the parameters that matter in this view (the panel hides the others).
    pub knobs: &'static [u64],
}

/// The data of one view.
#[derive(Debug, Clone, PartialEq)]
pub enum Trace {
    /// Nothing to show: the effect is switched off or no audio device runs.
    Off,
    /// Level over frequency.
    Spectrum {
        /// dB at log-spaced frequencies, 20 Hz … 20 kHz.
        db: Vec<f32>,
        /// Tilt in dB per octave around 1 kHz.
        tilt: f32,
        /// dB from the bottom to the top of the display.
        range: f32,
        /// Whether the highest levels stay visible for a while.
        peak_hold: bool,
    },
    /// Lowest and highest sample per column, left and right, oldest first.
    Wave {
        /// The columns.
        columns: [Vec<[f32; 2]>; 2],
        /// Length shown.
        seconds: f32,
    },
    /// The latest samples as (left, right).
    Stereo(Vec<[f32; 2]>),
}

/// What the display remembers of one device between frames.
#[derive(Debug, Clone, Default)]
pub struct AnalyzerState {
    time: f64,
    average: Vec<f32>,
    /// Held level and seconds since it was reached, per frequency.
    peaks: Vec<(f32, f32)>,
    correlation: Option<f32>,
    /// Loudest sample of the stereo view (it is drawn as large as fits).
    loudest: f32,
}

/// Below this level (dB) nothing is drawn.
const FLOOR: f32 = -160.0;
/// How long a peak stays, and how fast it falls then (dB per second).
const HOLD_SECS: f32 = 2.0;
const PEAK_FALL: f32 = 20.0;
/// The stereo view magnifies quiet sound up to this level (−48 dB) to its full size.
const QUIETEST: f32 = 0.004;

impl AnalyzerState {
    /// Takes in `frame`, `dt` seconds after the last one.
    fn follow(&mut self, frame: &AnalyzerFrame, dt: f32) {
        let share = |secs: f32| 1.0 - (-dt / secs.max(1e-3)).exp();
        self.correlation = match (self.correlation, frame.correlation) {
            (Some(old), Some(new)) => Some(old + (new - old) * share(frame.speed)),
            (_, new) => new,
        };
        match &frame.trace {
            Trace::Spectrum { db, .. } => {
                if self.average.len() != db.len() {
                    self.average = vec![FLOOR; db.len()];
                    self.peaks = vec![(FLOOR, 0.0); db.len()];
                }
                // Up three times as fast as down, so hits show.
                let (up, down) = (share(frame.speed / 3.0), share(frame.speed));
                for ((avg, peak), &x) in self.average.iter_mut().zip(&mut self.peaks).zip(db) {
                    let x = x.max(FLOOR);
                    *avg += (x - *avg) * if x > *avg { up } else { down };
                    peak.1 += dt;
                    if peak.1 > HOLD_SECS {
                        peak.0 = (peak.0 - PEAK_FALL * dt).max(FLOOR);
                    }
                    if x >= peak.0 {
                        *peak = (x, 0.0);
                    }
                }
            }
            Trace::Stereo(points) => {
                let max = points.iter().flatten().fold(0.0_f32, |m, x| m.max(x.abs()));
                let k = if max > self.loudest { 1.0 } else { share(1.0) };
                self.loudest += (max - self.loudest) * k;
            }
            Trace::Off | Trace::Wave { .. } => {}
        }
    }
}

struct Colors {
    main: Color32,
    alt: Color32,
    grid: Color32,
    text: Color32,
    strong: Color32,
    warn: Color32,
}

/// Draws the display as wide as the panel.
pub fn show(ui: &mut Ui, state: &mut AnalyzerState, frame: &AnalyzerFrame, size: PicSize) {
    let now = ui.input(|i| i.time);
    let dt = (now - state.time).clamp(0.0, 0.5) as f32;
    state.time = now;
    state.follow(frame, dt);
    let height = match size {
        PicSize::S => 140.0,
        PicSize::L => 260.0,
        PicSize::XL => 400.0,
    };
    let width = crate::device_picture::visible_width(ui).max(320.0);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, height), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let v = ui.visuals();
    let colors = Colors {
        main: if v.dark_mode {
            Color32::from_rgb(255, 210, 80)
        } else {
            Color32::from_rgb(190, 120, 0)
        },
        alt: Color32::from_rgb(90, 140, 210),
        grid: v.weak_text_color().gamma_multiply(0.25),
        text: v.weak_text_color(),
        strong: v.strong_text_color(),
        warn: v.warn_fg_color,
    };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, v.extreme_bg_color);
    let mouse = resp.hover_pos();
    let inner = rect.shrink2(egui::vec2(6.0, 4.0));
    match &frame.trace {
        Trace::Off => label(
            &painter,
            rect.center(),
            Align2::CENTER_CENTER,
            "Switched off",
            colors.text,
        ),
        Trace::Spectrum {
            tilt,
            range,
            peak_hold,
            ..
        } => spectrum(
            &painter,
            inner,
            state,
            (*tilt, *range, *peak_hold),
            mouse,
            &colors,
        ),
        Trace::Wave { columns, seconds } => {
            wave(&painter, inner, columns, *seconds, mouse, &colors);
        }
        Trace::Stereo(points) => stereo(&painter, inner, state, points, &colors),
    }
    if !matches!(frame.trace, Trace::Off | Trace::Stereo(_)) {
        let (text, color) = match state.correlation {
            Some(c) if c < 0.0 => (format!("Stereo match {c:+.2}"), colors.warn),
            Some(c) => (format!("Stereo match {c:+.2}"), colors.text),
            None => ("Stereo match –".to_owned(), colors.text),
        };
        label(&painter, inner.right_top(), Align2::RIGHT_TOP, text, color);
    }
}

fn label(p: &Painter, at: Pos2, align: Align2, text: impl ToString, color: Color32) {
    p.text(at, align, text, FontId::proportional(11.0), color);
}

/// Frequency at `x` (0..1) of the display and back.
fn freq_at(x: f32) -> f32 {
    20.0 * 1_000.0_f32.powf(x)
}

fn x_of(freq: f32) -> f32 {
    (freq / 20.0).log10() / 3.0
}

fn freq_text(f: f32) -> String {
    if f >= 1_000.0 {
        format!("{:.2} kHz", f / 1_000.0)
    } else {
        format!("{f:.1} Hz")
    }
}

/// The note nearest to `freq` with its distance: "A2 +12 cents".
fn note_text(freq: f32) -> String {
    let key = 69.0 + 12.0 * (freq / 440.0).log2();
    let near = key.round().clamp(0.0, 127.0);
    let cents = ((key - near) * 100.0).round();
    let name = musiton_project::key_name(near as u8);
    if cents == 0.0 {
        name
    } else {
        format!("{name} {cents:+.0} cents")
    }
}

fn spectrum(
    p: &Painter,
    rect: Rect,
    state: &AnalyzerState,
    (tilt, range, peak_hold): (f32, f32, bool),
    mouse: Option<Pos2>,
    c: &Colors,
) {
    let n = state.average.len();
    if n < 2 {
        return;
    }
    let left = |x: f32| rect.left() + x * rect.width();
    let top = |db: f32| rect.top() + (-db / range).clamp(0.0, 1.0) * rect.height();
    for f in [
        50.0_f32, 100.0, 200.0, 500.0, 1_000.0, 2_000.0, 5_000.0, 10_000.0,
    ] {
        let x = left(x_of(f));
        p.vline(x, rect.y_range(), Stroke::new(1.0, c.grid));
        let text = if f < 1_000.0 {
            format!("{f}")
        } else {
            format!("{}k", f / 1_000.0)
        };
        let at = Pos2::new(x + 3.0, rect.bottom());
        label(p, at, Align2::LEFT_BOTTOM, text, c.text);
    }
    let step = range / 6.0;
    for i in 1..6 {
        let db = -step * i as f32;
        p.hline(rect.x_range(), top(db), Stroke::new(1.0, c.grid));
        let at = Pos2::new(rect.left(), top(db));
        label(p, at, Align2::LEFT_BOTTOM, format!("{db:.0}"), c.text);
    }
    let x01 = |i: usize| i as f32 / (n - 1) as f32;
    // Tilt is relative to 1 kHz.
    let raised = |i: usize, db: f32| db + tilt * (freq_at(x01(i)) / 1_000.0).log2();
    let line: Vec<Pos2> = state
        .average
        .iter()
        .enumerate()
        .map(|(i, db)| Pos2::new(left(x01(i)), top(raised(i, *db))))
        .collect();
    let fill = c.main.gamma_multiply(0.18);
    let mut mesh = Mesh::default();
    for (i, at) in line.iter().enumerate() {
        mesh.colored_vertex(Pos2::new(at.x, rect.bottom()), fill);
        mesh.colored_vertex(*at, fill);
        if i > 0 {
            let k = 2 * i as u32;
            mesh.add_triangle(k - 2, k - 1, k);
            mesh.add_triangle(k - 1, k + 1, k);
        }
    }
    p.add(Shape::mesh(mesh));
    if peak_hold {
        let peaks: Vec<Pos2> = state
            .peaks
            .iter()
            .enumerate()
            .map(|(i, (db, _))| Pos2::new(left(x01(i)), top(raised(i, *db))))
            .collect();
        p.add(Shape::line(peaks, Stroke::new(1.0, c.alt)));
    }
    p.add(Shape::line(line, Stroke::new(1.5, c.main)));
    let Some(mouse) = mouse.filter(|m| rect.contains(*m)) else {
        return;
    };
    let x = (mouse.x - rect.left()) / rect.width();
    let i = (x * (n - 1) as f32).round() as usize;
    let db = state.average.get(i).copied().unwrap_or(FLOOR);
    p.vline(mouse.x, rect.y_range(), Stroke::new(1.0, c.text));
    let f = freq_at(x);
    let mut text = format!("{}   {}   {db:.1} dB", freq_text(f), note_text(f));
    if peak_hold {
        let peak = state.peaks.get(i).map_or(FLOOR, |p| p.0);
        text += &format!("   peak {peak:.1} dB");
    }
    let at = rect.center_top();
    label(p, at, Align2::CENTER_TOP, text, c.strong);
}

fn to_db(x: f32) -> f32 {
    20.0 * x.max(1e-8).log10()
}

fn wave(
    p: &Painter,
    rect: Rect,
    columns: &[Vec<[f32; 2]>; 2],
    seconds: f32,
    mouse: Option<Pos2>,
    c: &Colors,
) {
    let lane_h = rect.height() / 2.0;
    for (ch, (name, col)) in ["L", "R"].into_iter().zip(columns).enumerate() {
        let mid = rect.top() + (ch as f32 + 0.5) * lane_h;
        let half = lane_h * 0.46;
        let y = |v: f32| mid - v.clamp(-1.0, 1.0) * half;
        for v in [-1.0, 0.0, 1.0] {
            p.hline(rect.x_range(), y(v), Stroke::new(1.0, c.grid));
        }
        let dx = rect.width() / col.len().max(1) as f32;
        let mut mesh = Mesh::default();
        let mut last = col.first().copied().unwrap_or_default();
        for (i, now) in col.iter().enumerate() {
            let x = rect.left() + i as f32 * dx;
            // Reaches to the column before it, so the wave has no gaps, and is at least one
            // point high, so silence is a line.
            let (lo, hi) = (now[0].min(last[1]), now[1].max(last[0]));
            last = *now;
            let (a, b) = (y(hi), y(lo).max(y(hi) + 1.0));
            mesh.add_colored_rect(
                Rect::from_min_max(Pos2::new(x, a), Pos2::new(x + dx, b)),
                c.main,
            );
        }
        p.add(Shape::mesh(mesh));
        let loudest = col.iter().flatten().fold(0.0_f32, |m, v| m.max(v.abs()));
        let text = if loudest > 1e-6 {
            format!("{name}   peak {:.1} dB", to_db(loudest))
        } else {
            name.to_owned()
        };
        let clips = loudest > 1.0;
        let at = Pos2::new(rect.left(), rect.top() + ch as f32 * lane_h);
        let color = if clips { c.warn } else { c.text };
        label(p, at, Align2::LEFT_TOP, text, color);
    }
    let at = rect.right_bottom();
    let length = format!("{seconds:.2} s");
    label(p, at, Align2::RIGHT_BOTTOM, length, c.text);
    if let Some(m) = mouse.filter(|m| rect.contains(*m)) {
        p.vline(m.x, rect.y_range(), Stroke::new(1.0, c.text));
        let x = (m.x - rect.left()) / rect.width();
        let ch = usize::from(m.y > rect.center().y);
        let col = &columns[ch];
        let level = col
            .get((x * col.len() as f32) as usize)
            .map_or(0.0, |[lo, hi]| hi.max(-lo));
        let ago = (1.0 - x) * seconds * 1_000.0;
        let text = format!("{ago:.0} ms ago   {:.1} dB", to_db(level));
        label(p, rect.center_top(), Align2::CENTER_TOP, text, c.strong);
    }
}

fn stereo(p: &Painter, rect: Rect, state: &AnalyzerState, points: &[[f32; 2]], c: &Colors) {
    // The picture on the left (mono = a vertical line), the mono check beside it.
    let r = rect.height() * 0.46;
    let mid = Pos2::new(rect.left() + r * 1.3, rect.center().y);
    let diagonal = r * std::f32::consts::FRAC_1_SQRT_2;
    let guide = Stroke::new(1.0, c.grid);
    p.circle_stroke(mid, r, guide);
    p.line_segment([mid - egui::vec2(0.0, r), mid + egui::vec2(0.0, r)], guide);
    for (side, name, align) in [
        (-1.0, "L", Align2::RIGHT_BOTTOM),
        (1.0, "R", Align2::LEFT_BOTTOM),
    ] {
        let to = egui::vec2(side * diagonal, -diagonal);
        p.line_segment([mid - to, mid + to], guide);
        label(p, mid + to, align, name, c.text);
    }
    let k = r / state.loudest.max(QUIETEST) / std::f32::consts::SQRT_2;
    let dot = c.main.gamma_multiply(0.6);
    let mut mesh = Mesh::default();
    for [left, right] in points {
        let at = mid + egui::vec2(right - left, -(left + right)) * k * 0.5_f32.sqrt();
        mesh.add_colored_rect(Rect::from_center_size(at, egui::vec2(2.0, 2.0)), dot);
    }
    p.add(Shape::mesh(mesh));

    let bar = Rect::from_min_max(
        Pos2::new(mid.x + r * 1.5, rect.center().y - 7.0),
        Pos2::new(rect.right() - 12.0, rect.center().y + 7.0),
    );
    if bar.width() < 60.0 {
        return;
    }
    let bar = bar.with_max_x(bar.right().min(bar.left() + 420.0));
    p.rect_stroke(bar, 2.0, guide, egui::StrokeKind::Outside);
    let x = |v: f32| bar.left() + (v + 1.0) / 2.0 * bar.width();
    for (v, name) in [(-1.0, "−1 out of phase"), (0.0, "0 wide"), (1.0, "mono +1")] {
        p.vline(x(v), bar.y_range(), guide);
        let align = match v {
            v if v < 0.0 => Align2::LEFT_TOP,
            v if v > 0.0 => Align2::RIGHT_TOP,
            _ => Align2::CENTER_TOP,
        };
        let at = Pos2::new(x(v), bar.bottom() + 4.0);
        label(p, at, align, name, c.text);
    }
    let at = bar.left_top() - egui::vec2(0.0, 6.0);
    let Some(match_) = state.correlation else {
        label(p, at, Align2::LEFT_BOTTOM, "No sound", c.text);
        return;
    };
    let (verdict, color) = verdict(match_, c);
    let marker = Rect::from_center_size(
        Pos2::new(x(match_.clamp(-1.0, 1.0)), bar.center().y),
        egui::vec2(5.0, bar.height()),
    );
    p.rect_filled(marker, 2.0, color);
    let text = format!("Stereo match {match_:+.2}: {verdict}");
    label(p, at, Align2::LEFT_BOTTOM, text, color);
}

fn verdict(correlation: f32, c: &Colors) -> (&'static str, Color32) {
    if correlation < -0.05 {
        ("parts vanish on mono speakers", c.warn)
    } else if correlation < 0.5 {
        ("wide, check it in mono", c.strong)
    } else {
        ("sounds fine in mono", c.strong)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(trace: Trace) -> AnalyzerFrame {
        AnalyzerFrame {
            trace,
            correlation: Some(0.5),
            speed: 0.3,
            knobs: &[],
        }
    }

    fn flat(db: f32) -> AnalyzerFrame {
        frame(Trace::Spectrum {
            db: vec![db; 8],
            tilt: 0.0,
            range: 90.0,
            peak_hold: true,
        })
    }

    #[test]
    fn averages_follow_and_peaks_hold_then_fall() {
        let mut s = AnalyzerState::default();
        for _ in 0..60 {
            s.follow(&flat(-20.0), 0.05);
        }
        assert!((s.average[3] + 20.0).abs() < 0.1, "{}", s.average[3]);
        assert_eq!(s.peaks[3].0, -20.0);
        for _ in 0..30 {
            s.follow(&flat(-80.0), 0.05);
        }
        assert!(s.average[3] < -75.0, "{}", s.average[3]);
        assert_eq!(s.peaks[3].0, -20.0, "held for two seconds");
        for _ in 0..100 {
            s.follow(&flat(-80.0), 0.05);
        }
        assert_eq!(s.peaks[3].0, -80.0, "and gone later");
        // Silence has no stereo match.
        let mut silent = flat(-160.0);
        silent.correlation = None;
        s.follow(&silent, 0.05);
        assert_eq!(s.correlation, None);
    }

    #[test]
    fn notes_are_named_with_their_distance() {
        assert_eq!(note_text(440.0), "A4");
        assert_eq!(note_text(440.0 * 2.0_f32.powf(0.12 / 12.0)), "A4 +12 cents");
        assert!(note_text(20.0).starts_with("D#0"), "{}", note_text(20.0));
        assert!((freq_at(x_of(123.0)) - 123.0).abs() < 0.01);
    }

    /// Every view draws at every size and setting, with and without sound and mouse.
    #[test]
    fn it_draws_at_every_setting() {
        let loud: Vec<[f32; 2]> = (0..480).map(|i| [-1.5, i as f32 / 200.0]).collect();
        let mut traces = vec![
            Trace::Off,
            Trace::Wave {
                columns: [loud.clone(), vec![[0.0; 2]; 480]],
                seconds: 0.5,
            },
            Trace::Wave {
                columns: [Vec::new(), Vec::new()],
                seconds: 0.0,
            },
            Trace::Stereo(loud),
            Trace::Stereo(Vec::new()),
        ];
        for tilt in [0.0, 3.0, 4.5] {
            for range in [60.0, 90.0, 120.0] {
                for peak_hold in [false, true] {
                    for level in [-200.0, -30.0, 20.0] {
                        traces.push(Trace::Spectrum {
                            db: vec![level; 480],
                            tilt,
                            range,
                            peak_hold,
                        });
                    }
                }
            }
        }
        let ctx = egui::Context::default();
        let mut state = AnalyzerState::default();
        for (i, trace) in traces.into_iter().enumerate() {
            for size in [PicSize::S, PicSize::L, PicSize::XL] {
                let mut f = frame(trace.clone());
                f.correlation = [None, Some(-1.0), Some(1.0)][i % 3];
                let mouse = Pos2::new(300.0, 60.0);
                let raw = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 500.0))),
                    events: vec![egui::Event::PointerMoved(mouse)],
                    ..egui::RawInput::default()
                };
                let mut out = ctx.run_ui(raw, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        show(ui, &mut state, &f, size);
                    });
                });
                out.textures_delta.clear();
                assert!(out.shapes.len() > 2);
                let shapes = ctx.tessellate(out.shapes, 1.0);
                let finite = shapes.iter().all(|s| match &s.primitive {
                    egui::epaint::Primitive::Mesh(m) => m
                        .vertices
                        .iter()
                        .all(|v| v.pos.x.is_finite() && v.pos.y.is_finite()),
                    egui::epaint::Primitive::Callback(_) => true,
                });
                assert!(finite);
            }
        }
    }
}
