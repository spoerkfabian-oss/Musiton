//! What the user likes about the window: the colour of its controls, how high tracks are, how
//! fast knobs turn. The app installs them; the widgets read them from the context.

use egui::{Color32, Context, Id, Stroke, Theme};
use serde::{Deserialize, Serialize};

/// Colour of values, knobs, faders and what is selected.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[allow(missing_docs)]
pub enum Accent {
    #[default]
    Blue,
    Turquoise,
    Green,
    Orange,
    Red,
    Pink,
    Violet,
}

impl Accent {
    /// All of them with their names.
    pub const ALL: [(Self, &'static str); 7] = [
        (Self::Blue, "Blue"),
        (Self::Turquoise, "Turquoise"),
        (Self::Green, "Green"),
        (Self::Orange, "Orange"),
        (Self::Red, "Red"),
        (Self::Pink, "Pink"),
        (Self::Violet, "Violet"),
    ];

    /// The colour.
    pub fn color(self) -> Color32 {
        match self {
            Self::Blue => Color32::from_rgb(47, 156, 196),
            Self::Turquoise => Color32::from_rgb(38, 176, 160),
            Self::Green => Color32::from_rgb(98, 176, 72),
            Self::Orange => Color32::from_rgb(222, 132, 44),
            Self::Red => Color32::from_rgb(214, 84, 76),
            Self::Pink => Color32::from_rgb(210, 88, 156),
            Self::Violet => Color32::from_rgb(142, 112, 220),
        }
    }

    /// Fill and text of selected things.
    fn selection(self, dark: bool) -> (Color32, Color32) {
        let c = self.color();
        match (self, dark) {
            (Self::Blue, true) => (
                Color32::from_rgb(0, 92, 128),
                Color32::from_rgb(213, 241, 255),
            ),
            (Self::Blue, false) => (
                Color32::from_rgb(178, 222, 240),
                Color32::from_rgb(0, 60, 86),
            ),
            (_, true) => (
                c.lerp_to_gamma(Color32::BLACK, 0.45),
                c.lerp_to_gamma(Color32::WHITE, 0.85),
            ),
            (_, false) => (
                c.lerp_to_gamma(Color32::WHITE, 0.62),
                c.lerp_to_gamma(Color32::BLACK, 0.65),
            ),
        }
    }
}

/// The user's wishes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Colour of the controls.
    pub accent: Accent,
    /// Height of a track in the arrangement (points).
    pub track_height: f32,
    /// How fast knobs turn (1 = the whole way in 200 points).
    pub knob_speed: f32,
    /// Velocity of notes drawn in the piano roll and the step grid.
    pub note_velocity: u8,
    /// Notes in the piano roll are heard when they are dragged.
    pub hear_notes: bool,
}

impl Prefs {
    /// Lowest and highest track (two rows of controls must fit).
    pub const TRACK_HEIGHTS: std::ops::RangeInclusive<f32> = 56.0..=140.0;
    /// Slowest and fastest knob.
    pub const KNOB_SPEEDS: std::ops::RangeInclusive<f32> = 0.25..=3.0;
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            accent: Accent::Blue,
            track_height: 56.0,
            knob_speed: 1.0,
            note_velocity: 100,
            hear_notes: true,
        }
    }
}

/// The wishes of the window `ctx` belongs to.
pub fn get(ctx: &Context) -> Prefs {
    ctx.data(|d| d.get_temp(Id::NULL)).unwrap_or_default()
}

/// Makes `prefs` those of the window (values out of range are pulled in).
pub fn install(ctx: &Context, prefs: &Prefs) {
    let new = Prefs {
        track_height: within(prefs.track_height, &Prefs::TRACK_HEIGHTS),
        knob_speed: within(prefs.knob_speed, &Prefs::KNOB_SPEEDS),
        note_velocity: prefs.note_velocity.clamp(1, 127),
        ..*prefs
    };
    let old = get(ctx);
    if new == old {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(Id::NULL, new));
    for theme in [Theme::Dark, Theme::Light] {
        let (fill, text) = new.accent.selection(theme == Theme::Dark);
        ctx.style_mut_of(theme, |s| {
            s.visuals.selection.bg_fill = fill;
            s.visuals.selection.stroke = Stroke::new(1.0, text);
        });
    }
}

/// `value` inside `range`; its lower end for what is no number.
fn within(value: f32, range: &std::ops::RangeInclusive<f32>) -> f32 {
    if value.is_finite() {
        value.clamp(*range.start(), *range.end())
    } else {
        *range.start()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wishes_out_of_range_are_pulled_in() {
        let ctx = Context::default();
        assert_eq!(get(&ctx), Prefs::default());
        let wild = Prefs {
            accent: Accent::Green,
            track_height: f32::NAN,
            knob_speed: 99.0,
            note_velocity: 0,
            hear_notes: false,
        };
        install(&ctx, &wild);
        let p = get(&ctx);
        assert_eq!(
            (p.track_height, p.knob_speed, p.note_velocity),
            (56.0, 3.0, 1)
        );
        assert!(!p.hear_notes);
        let fill = ctx.style_of(Theme::Dark).visuals.selection.bg_fill;
        assert_eq!(fill, Accent::Green.selection(true).0);
    }

    #[test]
    fn blue_looks_as_the_style_does() {
        let ctx = Context::default();
        crate::look::apply(&ctx);
        for theme in [Theme::Dark, Theme::Light] {
            let s = ctx.style_of(theme).visuals.selection;
            let (fill, text) = Accent::Blue.selection(theme == Theme::Dark);
            assert_eq!((s.bg_fill, s.stroke.color), (fill, text));
        }
    }
}
