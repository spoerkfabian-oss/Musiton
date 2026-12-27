//! How a warped audio clip maps its file to the song: the file's own tempo, and markers that
//! hold single moments of the file (hits) at places of the song.
//!
//! Everything is counted from the clip's start, which plays `source_offset`: the start is a
//! fixed point itself. Between two fixed points the audio is stretched evenly; before the
//! first and after the last one it runs at the file's tempo.

use musiton_core::{Tick, PPQ};
use serde::{Deserialize, Serialize};

/// Least distance between two markers in the song (ticks) and in the file (seconds).
const MIN_TICKS: i64 = 15;
const MIN_SECS: f64 = 0.005;
/// Files are stretched to at most this many times their length between two markers, and
/// squeezed as much, when a marker is dragged.
const MOST_STRETCH: f64 = 8.0;

/// A moment of the file held at a place of the song.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WarpMarker {
    /// Seconds of the file after the clip's start.
    pub secs: f64,
    /// Where it plays, after the clip's start. Negative markers lie before the start (the
    /// clip was trimmed) and count again when it is pulled out.
    pub tick: Tick,
}

/// How a warped clip maps its audio to the song.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Warp {
    /// Tempo of the audio in the file (BPM): one beat of the file lasts `60 / bpm` s.
    pub bpm: f64,
    /// Moments held in place, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<WarpMarker>,
}

impl Warp {
    /// The file runs evenly at `bpm`.
    pub fn new(bpm: f64) -> Self {
        Self {
            bpm,
            markers: Vec::new(),
        }
    }

    /// Ticks per second of the file away from the markers.
    fn speed(&self) -> f64 {
        self.bpm.max(1.0) / 60.0 * PPQ as f64
    }

    /// The fixed points (seconds, ticks) in order: the markers and the clip's start.
    fn points(&self) -> impl Iterator<Item = (f64, f64)> + '_ {
        let at = |m: &WarpMarker| (m.secs, m.tick.0 as f64);
        let before = self.markers.iter().filter(|m| m.tick.0 < 0).map(at);
        let after = self.markers.iter().filter(|m| m.tick.0 > 0).map(at);
        before.chain(std::iter::once((0.0, 0.0))).chain(after)
    }

    /// The fixed points around the first one for which `beyond` holds.
    fn around(&self, beyond: impl Fn((f64, f64)) -> bool) -> [Option<(f64, f64)>; 2] {
        let mut last = None;
        for p in self.points() {
            if beyond(p) {
                return [last, Some(p)];
            }
            last = Some(p);
        }
        [last, None]
    }

    /// Seconds of the file (after the clip's start) that play `tick` ticks after the start.
    pub fn secs_at(&self, tick: f64) -> f64 {
        match self.around(|p| p.1 > tick) {
            [Some(a), Some(b)] => a.0 + (tick - a.1) * (b.0 - a.0) / (b.1 - a.1).max(1.0),
            [Some(p), None] | [None, Some(p)] => p.0 + (tick - p.1) / self.speed(),
            [None, None] => tick / self.speed(),
        }
    }

    /// Where (in ticks after the clip's start) `secs` seconds of the file play.
    pub fn tick_at(&self, secs: f64) -> f64 {
        match self.around(|p| p.0 > secs) {
            [Some(a), Some(b)] => a.1 + (secs - a.0) * (b.1 - a.1) / (b.0 - a.0).max(1e-6),
            [Some(p), None] | [None, Some(p)] => p.1 + (secs - p.0) * self.speed(),
            [None, None] => secs * self.speed(),
        }
    }

    /// The same for a clip that starts `ticks` later, `secs` seconds later in the file: every
    /// moment stays where it is in the song.
    pub fn from_later_start(&self, ticks: i64, secs: f64) -> Self {
        let mut points: Vec<(f64, f64)> = self.points().collect();
        // The old start only counts as a marker where the stretching changes at it.
        let bent = |points: &[(f64, f64)]| {
            let i = points.iter().position(|p| p.1 == 0.0)?;
            let slope = |a: (f64, f64), b: (f64, f64)| (b.1 - a.1) / (b.0 - a.0).max(1e-6);
            let start = (0.0, 0.0);
            let before = i.checked_sub(1).and_then(|i| points.get(i));
            let before = before.map_or(self.speed(), |a| slope(*a, start));
            let after = points.get(i + 1).map_or(self.speed(), |b| slope(start, *b));
            Some((before / after - 1.0).abs() > 0.002)
        };
        if bent(&points) != Some(true) {
            points.retain(|p| p.1 != 0.0);
        }
        let markers = points.into_iter().map(|(s, t)| WarpMarker {
            secs: s - secs,
            tick: Tick(t as i64 - ticks),
        });
        Self {
            bpm: self.bpm,
            markers: markers.filter(|m| m.tick.0 != 0).collect(),
        }
    }

    /// The same for a clip of `length` ticks that plays its part of the file backwards.
    pub fn reversed(&self, length: Tick) -> Self {
        let mut new = Self::new(self.bpm);
        if self.markers.is_empty() {
            return new;
        }
        let end = length.0 as f64;
        let used = self.secs_at(end);
        // Where the stretching changes at the start, it now does so at the end.
        for (secs, tick) in self.points().filter(|p| p.1 >= 0.0 && p.1 < end) {
            new.markers.push(WarpMarker {
                secs: used - secs,
                tick: Tick(length.0 - tick as i64),
            });
        }
        new.markers.reverse();
        new
    }

    /// The same for a file of `bpm`: markers keep their beat of the file.
    pub fn with_bpm(&self, bpm: f64) -> Self {
        let factor = bpm / self.bpm.max(1.0);
        let mut new = Self::new(bpm);
        for m in &self.markers {
            let tick = Tick((m.tick.0 as f64 * factor).round() as i64);
            new.put(m.secs, tick);
        }
        new
    }

    /// Holds the moment `secs` of the file at `tick`, as near as the markers around it allow.
    /// A marker already at that moment moves. Returns where it is now, or `None` if there is
    /// no room (or it would be the clip's start, which is always held).
    pub fn put(&mut self, secs: f64, tick: Tick) -> Option<Tick> {
        if !secs.is_finite() || secs.abs() < MIN_SECS {
            return None;
        }
        let old = self.markers.clone();
        self.markers.retain(|m| (m.secs - secs).abs() >= MIN_SECS);
        let [a, b] = self.around(|p| p.0 > secs);
        // Room between the neighbours: some ticks, and no extreme stretching.
        let speed = self.speed();
        let least = |d: f64| (d * speed / MOST_STRETCH).max(MIN_TICKS as f64);
        let most = |d: f64| d * speed * MOST_STRETCH;
        let (mut low, mut high) = (f64::MIN, f64::MAX);
        if let Some(a) = a {
            low = a.1 + least(secs - a.0);
            high = a.1 + most(secs - a.0);
        }
        if let Some(b) = b {
            low = low.max(b.1 - most(b.0 - secs));
            high = high.min(b.1 - least(b.0 - secs));
        }
        let (low, high) = (low.ceil(), high.floor());
        if low > high {
            self.markers = old;
            return None;
        }
        let tick = Tick((tick.0 as f64).clamp(low, high) as i64);
        let i = self.markers.partition_point(|m| m.secs < secs);
        self.markers.insert(i, WarpMarker { secs, tick });
        Some(tick)
    }

    /// Takes the marker at the moment `secs` away. Returns whether there was one.
    pub fn remove(&mut self, secs: f64) -> bool {
        let n = self.markers.len();
        self.markers.retain(|m| (m.secs - secs).abs() >= MIN_SECS);
        self.markers.len() < n
    }

    /// Moves the hit at `secs` alone: the hits next to it (of `hits`, in order) are held
    /// where they are.
    pub fn move_hit(&mut self, secs: f64, tick: Tick, hits: &[f64]) -> Option<Tick> {
        let before = hits.iter().rev().find(|h| **h < secs - MIN_SECS);
        let after = hits.iter().find(|h| **h > secs + MIN_SECS);
        let old = self.clone();
        for h in before.into_iter().chain(after) {
            if !self.markers.iter().any(|m| (m.secs - h).abs() < MIN_SECS) {
                let at = self.tick_at(*h).round() as i64;
                self.put(*h, Tick(at));
            }
        }
        let moved = self.put(secs, tick);
        if moved.is_none() {
            *self = old;
        }
        moved
    }

    /// Holds every one of `hits` (in order) at the place `target` gives for where it plays
    /// now, `strength` (0..1) of the way there.
    pub fn quantize(&mut self, hits: &[f64], strength: f64, target: impl Fn(f64) -> f64) {
        let old = self.clone();
        self.markers.clear();
        // Two hits drawn to the same place: the nearer one gets it, the other lies evenly
        // between its neighbours.
        let mut wanted: Vec<(f64, f64, f64)> = Vec::new();
        for &h in hits {
            let now = old.tick_at(h);
            let to = target(now);
            let far = (to - now).abs();
            match wanted.last() {
                Some(w) if (w.1 - to).abs() < MIN_TICKS as f64 && far >= w.2 => continue,
                Some(w) if (w.1 - to).abs() < MIN_TICKS as f64 => drop(wanted.pop()),
                _ => {}
            }
            wanted.push((h, to, far));
        }
        for (h, to, _) in wanted {
            let now = old.tick_at(h);
            let at = now + (to - now) * strength.clamp(0.0, 1.0);
            self.put(h, Tick(at.round() as i64));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 120 BPM: a second of the file lasts 1920 ticks.
    fn warp(markers: &[(f64, i64)]) -> Warp {
        let mut w = Warp::new(120.0);
        for &(secs, tick) in markers {
            assert_eq!(w.put(secs, Tick(tick)), Some(Tick(tick)));
        }
        w
    }

    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-6, "{a} {b}");
    }

    #[test]
    fn audio_stretches_evenly_between_the_markers() {
        let w = warp(&[(1.0, 2400), (2.0, 3840)]);
        for (secs, tick) in [
            (0.5, 1200.0),
            (1.0, 2400.0),
            (1.5, 3120.0),
            (3.0, 5760.0),
            (-1.0, -1920.0),
        ] {
            near(w.tick_at(secs), tick);
            near(w.secs_at(tick), secs);
        }
        near(Warp::new(120.0).secs_at(960.0), 0.5);
    }

    #[test]
    fn another_start_leaves_every_moment_in_place() {
        let w = warp(&[(1.0, 2400), (2.0, 3840)]);
        // Later, between the markers; back again; and before the old start.
        for ticks in [1200_i64, 3000, 5000, -960] {
            let secs = w.secs_at(ticks as f64);
            let new = w.from_later_start(ticks, secs);
            for t in [-900.0, 0.0, 700.0, 2400.0, 3500.0, 6000.0] {
                near(new.secs_at(t - ticks as f64) + secs, w.secs_at(t));
            }
            let back = new.from_later_start(-ticks, -secs);
            near(back.secs_at(3000.0), w.secs_at(3000.0));
            assert!(back.markers.len() <= w.markers.len() + 1);
        }
        // Without markers there is nothing to keep.
        let plain = Warp::new(90.0).from_later_start(500, 0.3);
        assert!(plain.markers.is_empty());
    }

    #[test]
    fn a_reversed_clip_plays_the_same_moments_backwards() {
        // The last marker lies behind the clip's end.
        let w = warp(&[(0.5, 1200), (1.5, 3000), (4.0, 9000)]);
        let length = 3840_i64;
        let used = w.secs_at(length as f64);
        let back = w.reversed(Tick(length));
        for t in [0.0, 500.0, 1200.0, 2000.0, 3000.0, 3839.0] {
            near(back.secs_at(length as f64 - t), used - w.secs_at(t));
        }
        assert!(Warp::new(90.0).reversed(Tick(100)).markers.is_empty());
    }

    #[test]
    fn markers_cannot_pass_each_other_or_the_start() {
        let mut w = warp(&[(1.0, 1920), (2.0, 3840)]);
        let t = w.put(1.0, Tick(9_000)).unwrap();
        assert!(t.0 < 3840 && t.0 > 3000);
        let t = w.put(1.0, Tick(-50)).unwrap();
        assert!(t.0 > 0);
        assert_eq!(w.put(0.0, Tick(100)), None);
        assert_eq!(w.put(f64::NAN, Tick(100)), None);
        assert_eq!(w.markers.len(), 2);
        assert!(w.remove(1.0) && !w.remove(1.0));
        near(w.tick_at(1.0), 1920.0);
    }

    #[test]
    fn a_moved_hit_leaves_the_others_alone() {
        let hits = [0.0, 0.5, 1.0, 1.5, 2.0];
        let mut w = Warp::new(120.0);
        assert_eq!(w.move_hit(1.0, Tick(2100), &hits), Some(Tick(2100)));
        for (h, tick) in [(0.5, 960.0), (1.0, 2100.0), (1.5, 2880.0), (2.0, 3840.0)] {
            near(w.tick_at(h), tick);
        }
    }

    #[test]
    fn quantizing_draws_hits_to_the_grid() {
        let hits = [0.01, 0.26, 0.27, 0.49, 0.77];
        let grid = |t: f64| (t / 480.0).round() * 480.0;
        let mut w = Warp::new(120.0);
        w.quantize(&hits, 1.0, grid);
        for (h, tick) in [(0.26, 480.0), (0.49, 960.0), (0.77, 1440.0)] {
            near(w.tick_at(h), tick);
        }
        // Half the way.
        let mut w = Warp::new(120.0);
        w.quantize(&hits, 0.5, grid);
        assert!((w.tick_at(0.49) - 950.0).abs() <= 1.0);
        // Again on the full grid: from where the hits are now.
        w.quantize(&hits, 1.0, grid);
        near(w.tick_at(0.49), 960.0);
    }

    #[test]
    fn a_new_file_tempo_keeps_the_beats_of_the_markers() {
        let w = warp(&[(1.0, 2400)]).with_bpm(60.0);
        assert_eq!(w.markers[0].tick, Tick(1200));
        assert_eq!(w.bpm, 60.0);
    }

    #[test]
    fn a_plain_warp_is_saved_as_before() {
        let text = ron::to_string(&Warp::new(98.5)).unwrap();
        assert_eq!(text, "(bpm:98.5)");
        assert_eq!(ron::from_str::<Warp>(&text).unwrap(), Warp::new(98.5));
        let w = warp(&[(1.0, 2400)]);
        assert_eq!(
            ron::from_str::<Warp>(&ron::to_string(&w).unwrap()).unwrap(),
            w
        );
    }
}
