//! The pitch of a single note over its length: a drawn curve and vibrato. Plain values
//! without heap memory, so notes stay cheap to copy, also on the audio thread.

use serde::{Deserialize, Serialize};

/// Most points of a curve.
pub const MAX_POINTS: usize = 8;
/// Farthest a point lies from the note's key (cents): two octaves.
pub const MAX_CENTS: i16 = 2_400;
/// Positions in a note: 0 is its start, this its end.
pub const FULL: u16 = 1_000;

/// A point of a pitch curve.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BendPoint {
    /// Position in the note (0 to [`FULL`]).
    pub at: u16,
    /// Distance from the note's key in cents (100 = a semitone).
    pub cents: i16,
}

/// A regular wobble of the pitch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Vibrato {
    /// Depth up and down in cents (0 = none).
    pub cents: u16,
    /// Speed in tenths of a hertz.
    pub rate: u16,
    /// Position in the note where it starts (0 to [`FULL`]); it fades in within 150 ms.
    pub from: u16,
}

/// How the pitch of a note moves. The default is a plain note.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Stored", into = "Stored")]
pub struct NoteBend {
    points: [BendPoint; MAX_POINTS],
    len: u8,
    /// Vibrato on top of the curve.
    pub vibrato: Vibrato,
}

/// How it looks in song files.
#[derive(Serialize, Deserialize)]
struct Stored {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    points: Vec<BendPoint>,
    #[serde(default, skip_serializing_if = "is_still")]
    vibrato: Vibrato,
}

fn is_still(v: &Vibrato) -> bool {
    v.cents == 0
}

impl From<Stored> for NoteBend {
    fn from(s: Stored) -> Self {
        let mut bend = Self::new(&s.points);
        bend.vibrato = s.vibrato;
        bend
    }
}

impl From<NoteBend> for Stored {
    fn from(b: NoteBend) -> Self {
        Self {
            points: b.points().to_vec(),
            vibrato: b.vibrato,
        }
    }
}

impl NoteBend {
    /// The curve through `points` (sorted by position; of points at one position the last
    /// counts; at most [`MAX_POINTS`]).
    pub fn new(points: &[BendPoint]) -> Self {
        let mut bend = Self::default();
        for p in points {
            bend.set(*p);
        }
        bend
    }

    /// The curve's points, sorted by position.
    pub fn points(&self) -> &[BendPoint] {
        self.points.get(..usize::from(self.len)).unwrap_or(&[])
    }

    /// Whether the note keeps its pitch.
    pub fn is_plain(&self) -> bool {
        self.vibrato.cents == 0 && self.points().iter().all(|p| p.cents == 0)
    }

    /// Whether nothing was drawn, not even points that leave the pitch where it is.
    pub fn is_empty(&self) -> bool {
        self.len == 0 && is_still(&self.vibrato)
    }

    /// Adds a point, or moves the one at its position. Returns its index; `None` if the
    /// curve is full.
    pub fn set(&mut self, p: BendPoint) -> Option<usize> {
        let p = BendPoint {
            at: p.at.min(FULL),
            cents: p.cents.clamp(-MAX_CENTS, MAX_CENTS),
        };
        let i = self.points().partition_point(|q| q.at < p.at);
        if self.points().get(i).is_some_and(|q| q.at == p.at) {
            *self.points.get_mut(i)? = p;
            return Some(i);
        }
        let len = usize::from(self.len);
        if len >= MAX_POINTS {
            return None;
        }
        self.points.get_mut(i..=len)?.rotate_right(1);
        *self.points.get_mut(i)? = p;
        self.len += 1;
        Some(i)
    }

    /// Removes point `i`.
    pub fn remove(&mut self, i: usize) {
        let len = usize::from(self.len);
        if i < len {
            if let Some(rest) = self.points.get_mut(i..len) {
                rest.rotate_left(1);
            }
            self.len -= 1;
            if let Some(p) = self.points.get_mut(len - 1) {
                *p = BendPoint::default();
            }
        }
    }

    /// The curve at `at` (0 to 1 of the note), without vibrato, in semitones. Between two
    /// points it eases in and out like a finger on a string.
    pub fn curve(&self, at: f32) -> f32 {
        let at = at.clamp(0.0, 1.0) * f32::from(FULL);
        let points = self.points();
        let i = points.partition_point(|p| f32::from(p.at) <= at);
        let before = i.checked_sub(1).and_then(|i| points.get(i));
        let cents = match (before, points.get(i)) {
            (Some(a), Some(b)) => {
                let x = (at - f32::from(a.at)) / f32::from(b.at.saturating_sub(a.at).max(1));
                let ease = x * x * (3.0 - 2.0 * x);
                f32::from(a.cents) + (f32::from(b.cents) - f32::from(a.cents)) * ease
            }
            (Some(p), None) | (None, Some(p)) => f32::from(p.cents),
            (None, None) => 0.0,
        };
        cents / 100.0
    }

    /// Distance from the note's key in semitones, `secs` seconds into a note that lasts
    /// `length` seconds.
    pub fn semitones(&self, secs: f32, length: f32) -> f32 {
        let mut semis = self.curve(secs / length.max(1e-4));
        let v = self.vibrato;
        let since = secs - f32::from(v.from) / f32::from(FULL) * length;
        if v.cents > 0 && since > 0.0 {
            let turns = (since * f32::from(v.rate) / 10.0).fract();
            let depth = f32::from(v.cents) / 100.0 * (since / 0.15).min(1.0);
            semis += depth * (turns * std::f32::consts::TAU).sin();
        }
        semis
    }

    /// The part from `from` to `to` (0 to 1 of the note), for a note that is cut.
    pub fn part(&self, from: f32, to: f32) -> Self {
        if self.is_plain() || to <= from {
            return Self::default();
        }
        let full = f32::from(FULL);
        let into = |at: u16| ((f32::from(at) / full - from) / (to - from) * full).round();
        let cents = |at: f32| (self.curve(at) * 100.0).round() as i16;
        let mut out = Self::default();
        if self.len > 0 {
            let edge = |at, x| BendPoint {
                at,
                cents: cents(x),
            };
            out.set(edge(0, from));
            for p in self.points() {
                let at = into(p.at);
                if at > 0.0 && at < full && usize::from(out.len) < MAX_POINTS - 1 {
                    out.set(BendPoint {
                        at: at as u16,
                        ..*p
                    });
                }
            }
            out.set(edge(FULL, to));
        }
        out.vibrato = self.vibrato;
        out.vibrato.from = into(self.vibrato.from).clamp(0.0, full) as u16;
        if out.vibrato.from == FULL {
            out.vibrato = Vibrato::default();
        }
        out
    }
}

/// A ready-made movement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// From two semitones below into the note.
    SlideUp,
    /// From two semitones above into the note.
    SlideDown,
    /// Up a whole tone and back.
    Bend,
    /// Falls off at the end.
    Fall,
    /// Gentle vibrato after the start.
    Vibrato,
    /// Strong, fast vibrato from the start.
    WideVibrato,
}

impl Shape {
    /// All shapes with their names.
    pub const ALL: [(Self, &'static str); 6] = [
        (Self::SlideUp, "Slide up into it"),
        (Self::SlideDown, "Slide down into it"),
        (Self::Bend, "Bend up and back"),
        (Self::Fall, "Fall off at the end"),
        (Self::Vibrato, "Vibrato"),
        (Self::WideVibrato, "Wide vibrato"),
    ];

    /// `old` with this shape on a note of `secs` seconds: vibrato keeps the curve, a curve
    /// keeps the vibrato.
    pub fn on(self, old: NoteBend, secs: f32) -> NoteBend {
        // Movements take the same time on short and long notes, at most half the note.
        let part = |s: f32| ((s / secs.max(0.01)).min(0.5) * f32::from(FULL)) as u16;
        let p = |at, cents| BendPoint { at, cents };
        let curve = |points: &[BendPoint]| NoteBend {
            vibrato: old.vibrato,
            ..NoteBend::new(points)
        };
        let vibrato = |cents, rate, from| NoteBend {
            vibrato: Vibrato { cents, rate, from },
            ..old
        };
        match self {
            Self::SlideUp => curve(&[p(0, -200), p(part(0.12), 0)]),
            Self::SlideDown => curve(&[p(0, 200), p(part(0.12), 0)]),
            Self::Bend => curve(&[p(250, 0), p(450, 200), p(600, 200), p(800, 0)]),
            Self::Fall => curve(&[p(FULL - part(0.25), 0), p(FULL, -700)]),
            Self::Vibrato => vibrato(30, 55, part(0.25)),
            Self::WideVibrato => vibrato(80, 65, 0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(at: u16, cents: i16) -> BendPoint {
        BendPoint { at, cents }
    }

    #[test]
    fn a_curve_goes_through_its_points() {
        let mut b = NoteBend::new(&[p(500, 200), p(0, -100)]);
        assert_eq!(b.points(), [p(0, -100), p(500, 200)]);
        assert_eq!((b.curve(0.0), b.curve(0.5), b.curve(1.0)), (-1.0, 2.0, 2.0));
        assert!((b.curve(0.25) - 0.5).abs() < 1e-5);
        assert_eq!(b.set(p(500, 300)), Some(1));
        assert_eq!(b.points().len(), 2);
        b.remove(0);
        assert_eq!(b, NoteBend::new(&[p(500, 300)]));
        for i in 0..20 {
            b.set(p(i * 10, 9_999));
        }
        assert_eq!(b.points().len(), MAX_POINTS);
        assert_eq!(b.points()[0].cents, MAX_CENTS);
        assert_eq!(b.set(p(999, 0)), None);
        assert!(NoteBend::default().is_plain() && !b.is_plain());
    }

    #[test]
    fn vibrato_starts_late_and_stays_within_its_depth() {
        let b = Shape::Vibrato.on(NoteBend::default(), 2.0);
        assert_eq!(b.semitones(0.2, 2.0), 0.0);
        let all = (0..2_000).map(|i| b.semitones(i as f32 / 1_000.0, 2.0));
        let (lo, hi) = all.fold((0.0_f32, 0.0_f32), |(a, b), v| (a.min(v), b.max(v)));
        assert!((-0.301..-0.29).contains(&lo) && (0.29..0.301).contains(&hi));
    }

    #[test]
    fn a_shape_keeps_the_other_half() {
        let slide = Shape::SlideUp.on(NoteBend::default(), 1.0);
        let both = Shape::Vibrato.on(slide, 1.0);
        assert_eq!(both.points(), slide.points());
        let bend = Shape::Bend.on(both, 1.0);
        assert_eq!(bend.vibrato, both.vibrato);
        // On a short note a slide takes at most half of it.
        let short = Shape::SlideUp.on(NoteBend::default(), 0.1);
        assert_eq!(short.points()[1].at, FULL / 2);
    }

    #[test]
    fn a_cut_note_keeps_its_movement() {
        let b = Shape::Bend.on(NoteBend::default(), 1.0);
        let (a, z) = (b.part(0.0, 0.5), b.part(0.5, 1.0));
        for i in 0..=10 {
            let x = i as f32 / 10.0;
            assert!((a.curve(x) - b.curve(x / 2.0)).abs() < 0.15, "{x}");
            assert!((z.curve(x) - b.curve(0.5 + x / 2.0)).abs() < 0.15, "{x}");
        }
    }
}
