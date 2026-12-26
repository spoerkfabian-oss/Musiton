//! Small drawn icons (the fonts have no good ones for a transport bar).

use egui::{pos2, vec2, Color32, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, Ui};

/// What an [`IconButton`] shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    /// Back to the start of the song.
    ToStart,
    /// Play.
    Play,
    /// Pause.
    Pause,
    /// Stop.
    Stop,
    /// Record.
    Record,
    /// Metronome.
    Metronome,
    /// Loop.
    Loop,
    /// A frozen track.
    Snowflake,
}

/// A button with an icon. Its name is for screen readers; add a hover text for the mouse.
#[derive(Debug, Clone, Copy)]
pub struct IconButton {
    icon: Icon,
    name: &'static str,
    selected: bool,
    color: Option<Color32>,
}

impl IconButton {
    /// A button called `name`.
    pub fn new(icon: Icon, name: &'static str) -> Self {
        Self {
            icon,
            name,
            selected: false,
            color: None,
        }
    }

    /// Shown pressed in (a switch that is on).
    pub fn selected(mut self, on: bool) -> Self {
        self.selected = on;
        self
    }

    /// Draws the icon in `color` instead of the text colour.
    pub fn color(mut self, color: Color32) -> Self {
        self.color = Some(color);
        self
    }
}

impl egui::Widget for IconButton {
    fn ui(self, ui: &mut Ui) -> Response {
        let size = vec2(30.0, ui.spacing().interact_size.y.max(20.0));
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        resp.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::Role::Button,
                ui.is_enabled(),
                self.selected,
                self.name,
            )
        });
        if ui.is_rect_visible(rect) {
            let look = ui.style().interact_selectable(&resp, self.selected);
            ui.painter().rect(
                rect.expand(look.expansion),
                look.corner_radius,
                look.weak_bg_fill,
                look.bg_stroke,
                egui::StrokeKind::Inside,
            );
            let color = self.color.unwrap_or(look.text_color());
            draw(ui.painter(), self.icon, rect.center(), color);
        }
        resp
    }
}

/// Draws `icon` around `c`, 12 points wide.
fn draw(painter: &Painter, icon: Icon, c: Pos2, color: Color32) {
    let at = |x: f32, y: f32| pos2(c.x + x, c.y + y);
    let block = |x0: f32, y0: f32, x1: f32, y1: f32| {
        painter.rect_filled(Rect::from_min_max(at(x0, y0), at(x1, y1)), 1.0, color);
    };
    let triangle = |points: [Pos2; 3]| {
        painter.add(Shape::convex_polygon(points.into(), color, Stroke::NONE));
    };
    let line = Stroke::new(1.5, color);
    match icon {
        Icon::ToStart => {
            block(-6.0, -5.5, -4.0, 5.5);
            triangle([at(5.5, -5.5), at(5.5, 5.5), at(-3.5, 0.0)]);
        }
        Icon::Play => triangle([at(-4.0, -6.0), at(6.0, 0.0), at(-4.0, 6.0)]),
        Icon::Pause => {
            block(-5.0, -5.5, -1.5, 5.5);
            block(1.5, -5.5, 5.0, 5.5);
        }
        Icon::Stop => block(-5.0, -5.0, 5.0, 5.0),
        Icon::Record => {
            painter.circle_filled(c, 5.5, color);
        }
        Icon::Metronome => {
            let body = vec![at(-2.5, -6.5), at(2.5, -6.5), at(5.5, 6.0), at(-5.5, 6.0)];
            painter.add(Shape::closed_line(body, line));
            painter.line_segment([at(0.0, 3.0), at(5.5, -5.0)], line);
            painter.circle_filled(at(3.4, -2.0), 1.8, color);
        }
        Icon::Snowflake => {
            for i in 0..6 {
                let (sin, cos) = (i as f32 * std::f32::consts::FRAC_PI_3).sin_cos();
                // Along the arm and across it.
                let on = |along: f32, across: f32| {
                    at(sin * along + cos * across, sin * across - cos * along)
                };
                let line = Stroke::new(1.2, color);
                painter.line_segment([c, on(6.0, 0.0)], line);
                painter.line_segment([on(3.2, 0.0), on(5.2, 1.8)], line);
                painter.line_segment([on(3.2, 0.0), on(5.2, -1.8)], line);
            }
        }
        Icon::Loop => {
            let path = vec![
                at(-1.0, -4.0),
                at(-4.0, -4.0),
                at(-6.5, -1.5),
                at(-6.5, 1.5),
                at(-4.0, 4.0),
                at(4.0, 4.0),
                at(6.5, 1.5),
                at(6.5, -1.5),
                at(4.5, -3.7),
            ];
            painter.add(Shape::line(path, line));
            triangle([at(-1.5, -7.0), at(-1.5, -1.0), at(3.0, -4.0)]);
        }
    }
}
