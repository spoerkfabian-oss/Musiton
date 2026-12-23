//! Musiton's look: fonts, colours, spacing and the frames of the window's areas.

use std::sync::Arc;

use egui::{
    vec2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame, Margin,
    Pos2, Rect, Response, Sense, Shadow, Stroke, Style, TextStyle, Theme, Ui, Visuals,
};

/// Values, the filled part of knobs and faders.
pub const ACCENT: Color32 = Color32::from_rgb(47, 156, 196);
/// The playhead and what the mouse is changing.
pub const BRIGHT: Color32 = Color32::from_rgb(255, 210, 80);
/// Controls that automation moves.
pub const AUTOMATED: Color32 = Color32::from_rgb(110, 210, 130);

/// Corner radius of the window's areas.
const CARD_RADIUS: u8 = 8;
/// Corner radius of buttons and fields.
const RADIUS: u8 = 6;
/// Name of the font for titles.
const SEMIBOLD: &str = "semibold";

/// Colours that `egui::Visuals` has no place for.
#[derive(Debug, Clone, Copy)]
pub struct Shades {
    /// Behind the areas.
    pub back: Color32,
    /// A box on an area (a device, a mixer strip).
    pub raised: Color32,
    /// A hole in an area (the track of a fader, a number display).
    pub sunken: Color32,
    /// The cap of knobs and faders.
    pub cap: Color32,
    /// The line on a cap.
    pub cap_line: Color32,
}

/// The shades that go with `visuals`.
pub fn shades(visuals: &Visuals) -> Shades {
    if visuals.dark_mode {
        Shades {
            back: Color32::from_gray(12),
            raised: Color32::from_gray(35),
            sunken: Color32::from_gray(14),
            cap: Color32::from_gray(58),
            cap_line: Color32::WHITE,
        }
    } else {
        Shades {
            back: Color32::from_gray(222),
            raised: Color32::from_gray(243),
            sunken: Color32::from_gray(214),
            cap: Color32::WHITE,
            cap_line: Color32::from_gray(40),
        }
    }
}

/// The font for titles and names.
pub fn title_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

/// `text` as a title.
pub fn title(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).font(title_font(13.0)).strong()
}

/// Gives the window Musiton's fonts and styles (light and dark).
pub fn apply(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    for theme in [Theme::Dark, Theme::Light] {
        ctx.style_mut_of(theme, |s| set_style(s, theme));
    }
}

fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let inter = [
        (
            "inter",
            &include_bytes!("../assets/fonts/Inter-Medium.otf")[..],
        ),
        (
            SEMIBOLD,
            &include_bytes!("../assets/fonts/Inter-SemiBold.otf")[..],
        ),
    ];
    for (name, bytes) in inter {
        let data = Arc::new(FontData::from_static(bytes));
        fonts.font_data.insert(name.to_owned(), data);
    }
    // egui's own fonts stay behind Inter for signs that it lacks.
    let rest = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let with = |first: &str| {
        let mut list = vec![first.to_owned()];
        list.extend(rest.iter().cloned());
        list
    };
    let titles = with(SEMIBOLD);
    fonts
        .families
        .insert(FontFamily::Proportional, with("inter"));
    fonts
        .families
        .insert(FontFamily::Name(SEMIBOLD.into()), titles);
    fonts
}

fn set_style(style: &mut Style, theme: Theme) {
    let dark = theme == Theme::Dark;
    let gray =
        |on_dark: u8, on_light: u8| Color32::from_gray(if dark { on_dark } else { on_light });
    let v = &mut style.visuals;
    v.panel_fill = gray(27, 252);
    v.window_fill = gray(33, 252);
    v.window_stroke = Stroke::new(1.0, gray(62, 200));
    v.window_corner_radius = CornerRadius::same(CARD_RADIUS);
    v.menu_corner_radius = CornerRadius::same(RADIUS);
    v.extreme_bg_color = gray(16, 236);
    v.faint_bg_color = gray(31, 244);
    v.popup_shadow = Shadow {
        offset: [0, 6],
        blur: 18,
        spread: 0,
        color: Color32::from_black_alpha(if dark { 130 } else { 50 }),
    };
    v.window_shadow = v.popup_shadow;
    v.selection.bg_fill = if dark {
        Color32::from_rgb(0, 92, 128)
    } else {
        Color32::from_rgb(178, 222, 240)
    };
    v.selection.stroke = Stroke::new(
        1.0,
        if dark {
            Color32::from_rgb(213, 241, 255)
        } else {
            Color32::from_rgb(0, 60, 86)
        },
    );
    v.slider_trailing_fill = true;
    v.striped = false;
    let w = &mut v.widgets;
    for (state, fill, text) in [
        (&mut w.noninteractive, gray(27, 252), gray(200, 50)),
        (&mut w.inactive, gray(43, 232), gray(222, 40)),
        (&mut w.hovered, gray(58, 218), gray(255, 0)),
        (&mut w.active, gray(70, 205), gray(255, 0)),
        (&mut w.open, gray(52, 222), gray(255, 0)),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = Stroke::NONE;
        state.fg_stroke = Stroke::new(1.0, text);
        state.corner_radius = CornerRadius::same(RADIUS);
        state.expansion = 0.0;
    }
    // Lines between things, and the border of boxes.
    w.noninteractive.bg_stroke = Stroke::new(1.0, gray(44, 218));
    let s = &mut style.spacing;
    s.item_spacing = vec2(7.0, 6.0);
    s.button_padding = vec2(9.0, 4.0);
    s.interact_size.y = 24.0;
    s.menu_margin = Margin::same(7);
    for (text, size) in [
        (TextStyle::Small, 10.5),
        (TextStyle::Body, 12.5),
        (TextStyle::Button, 12.5),
        (TextStyle::Heading, 17.0),
    ] {
        let family = if text == TextStyle::Heading {
            FontFamily::Name(SEMIBOLD.into())
        } else {
            FontFamily::Proportional
        };
        style.text_styles.insert(text, FontId::new(size, family));
    }
}

/// The frame of one of the window's areas: a rounded card with a gap to its neighbours.
pub fn card(style: &Style) -> Frame {
    Frame::new()
        .fill(style.visuals.panel_fill)
        .corner_radius(CARD_RADIUS)
        .inner_margin(Margin::symmetric(9, 7))
        .outer_margin(Margin::same(3))
}

/// The frame of rows that lie directly on the background (the menu, the status line).
pub fn bare(style: &Style) -> Frame {
    Frame::new()
        .fill(shades(&style.visuals).back)
        .inner_margin(Margin::symmetric(9, 2))
}

/// A box on an area, with a line of `color` at its top.
pub fn device_box<R>(ui: &mut Ui, color: Color32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let shown = Frame::new()
        .fill(shades(ui.visuals()).raised)
        .corner_radius(CARD_RADIUS)
        .inner_margin(Margin::symmetric(10, 9))
        .show(ui, add);
    let r = shown.response.rect;
    let line = Rect::from_min_size(r.min, vec2(r.width(), CARD_RADIUS.into()));
    // Clipped, so that it follows the rounded corners.
    ui.painter()
        .with_clip_rect(Rect::from_min_size(r.min, vec2(r.width(), 3.0)).intersect(ui.clip_rect()))
        .rect_filled(
            line.expand2(vec2(0.0, 8.0)).translate(vec2(0.0, 8.0)),
            CARD_RADIUS,
            color,
        );
    shown.inner
}

/// A number display: text in a dark field.
pub fn display(ui: &mut Ui, text: impl Into<egui::RichText>) -> Response {
    Frame::new()
        .fill(shades(ui.visuals()).sunken)
        .corner_radius(RADIUS)
        .inner_margin(Margin::symmetric(11, 3))
        .show(ui, |ui| ui.monospace(text.into().size(16.0).strong()))
        .response
}

/// Paints a knob around `center`; `x` is its value from 0 to 1.
pub fn paint_knob(ui: &Ui, center: Pos2, radius: f32, x: f32, color: Color32) {
    use std::f32::consts::PI;
    let (start, span) = (PI * 0.75, PI * 1.5);
    let at = |a: f32, r: f32| center + vec2(a.cos(), a.sin()) * r;
    let arc = |from: f32, to: f32, color: Color32| {
        let steps = 28;
        let points = (0..=steps)
            .map(|i| at(from + (to - from) * i as f32 / steps as f32, radius))
            .collect();
        ui.painter()
            .add(egui::Shape::line(points, Stroke::new(4.0, color)));
        for end in [from, to] {
            ui.painter().circle_filled(at(end, radius), 2.0, color);
        }
    };
    let shades = shades(ui.visuals());
    let a = start + span * x.clamp(0.0, 1.0);
    arc(start, start + span, shades.sunken);
    if x > 0.0 {
        arc(start, a, color);
    }
    ui.painter()
        .circle_filled(center, radius * 0.64, shades.cap);
    ui.painter().line_segment(
        [at(a, radius * 0.2), at(a, radius * 0.56)],
        Stroke::new(2.2, shades.cap_line),
    );
}

/// Height of a fader's cap.
const CAP: f32 = 14.0;

/// A vertical fader of `size` for `value` in `range`. Dragging moves it from where it is
/// (Shift = fine), so a click on it changes nothing.
pub fn fader(
    ui: &mut Ui,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    size: egui::Vec2,
) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let (lo, hi) = (*range.start(), *range.end());
    let travel = (rect.height() - CAP).max(1.0);
    if resp.dragged() {
        let fine = if ui.input(|i| i.modifiers.shift) {
            0.2
        } else {
            1.0
        };
        let new = *value - resp.drag_delta().y * fine * (hi - lo) / travel;
        let new = new.clamp(lo, hi);
        if new != *value {
            *value = new;
            resp.mark_changed();
        }
    }
    resp.widget_info(|| egui::WidgetInfo::slider(ui.is_enabled(), f64::from(*value), "Volume"));
    let shades = shades(ui.visuals());
    let x = ((*value - lo) / (hi - lo)).clamp(0.0, 1.0);
    let y = rect.bottom() - CAP / 2.0 - x * travel;
    let slot = Rect::from_center_size(rect.center(), vec2(5.0, rect.height()));
    let painter = ui.painter();
    painter.rect_filled(slot, 2.0, shades.sunken);
    painter.rect_filled(
        Rect::from_min_max(Pos2::new(slot.left(), y), slot.max),
        2.0,
        ACCENT,
    );
    let cap = Rect::from_center_size(Pos2::new(rect.center().x, y), vec2(rect.width(), CAP));
    let color = if resp.dragged() || resp.hovered() {
        BRIGHT
    } else {
        Color32::from_gray(212)
    };
    painter.rect_filled(cap, 3.0, color);
    painter.hline(
        cap.shrink(3.0).x_range(),
        y,
        Stroke::new(1.5, Color32::from_gray(40)),
    );
    resp
}
