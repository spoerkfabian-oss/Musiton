//! Musical and audio time: ticks, sample positions, tempo map, time signature.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Ticks per quarter note.
pub const PPQ: i64 = 960;

/// A musical position in ticks ([`PPQ`] per quarter note).
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Tick(pub i64);

/// An absolute position in samples.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct SamplePos(pub u64);

/// Lowest and highest tempo accepted (BPM).
pub const BPM_RANGE: (f64, f64) = (10.0, 999.0);

/// A tempo change at `tick`: a step, or (with `ramp`) a linear glide to the next point.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TempoPoint {
    /// Where the tempo starts.
    pub tick: Tick,
    /// Beats (quarter notes) per minute.
    pub bpm: f64,
    /// Glide linearly (in BPM over ticks) to the next point's tempo.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ramp: bool,
}

impl TempoPoint {
    /// A step change to `bpm` at `tick`.
    pub fn step(tick: Tick, bpm: f64) -> Self {
        Self {
            tick,
            bpm,
            ramp: false,
        }
    }
}

/// Tempo changes over time with tick ↔ seconds ↔ samples conversion.
///
/// Lookups are binary searches over a cached table: no allocation, safe on the audio thread.
/// Serialized as its list of points.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "Vec<TempoPoint>", into = "Vec<TempoPoint>")]
pub struct TempoMap {
    points: Vec<TempoPoint>,
    /// Seconds elapsed at each point.
    secs: Vec<f64>,
}

impl Default for TempoMap {
    fn default() -> Self {
        Self::constant(120.0)
    }
}

impl TempoMap {
    /// A single tempo for the whole song.
    pub fn constant(bpm: f64) -> Self {
        Self::from_points(vec![TempoPoint::step(Tick(0), bpm)])
    }

    /// Builds a map from arbitrary points: sorted, BPM clamped to [`BPM_RANGE`],
    /// later duplicates of a tick win, and a point at tick 0 is guaranteed.
    pub fn from_points(mut points: Vec<TempoPoint>) -> Self {
        for p in &mut points {
            p.bpm = if p.bpm.is_finite() {
                p.bpm.clamp(BPM_RANGE.0, BPM_RANGE.1)
            } else {
                120.0
            };
            p.tick.0 = p.tick.0.max(0);
        }
        points.sort_by_key(|p| p.tick);
        points.reverse();
        points.dedup_by_key(|p| p.tick);
        points.reverse();
        if points.first().is_none_or(|p| p.tick.0 != 0) {
            let bpm = points.first().map_or(120.0, |p| p.bpm);
            points.insert(0, TempoPoint::step(Tick(0), bpm));
        }
        // The last point has nothing to ramp to.
        if let Some(last) = points.last_mut() {
            last.ramp = false;
        }
        let mut map = Self {
            secs: Vec::with_capacity(points.len()),
            points,
        };
        let mut acc = 0.0;
        for i in 0..map.points.len() {
            if i > 0 {
                let len = map.points[i].tick.0 - map.points[i - 1].tick.0;
                acc += map.segment_secs(i - 1, len as f64);
            }
            map.secs.push(acc);
        }
        map
    }

    /// Tempo change per tick in segment `i` (0 for steps).
    fn slope(&self, i: usize) -> f64 {
        match (self.points.get(i), self.points.get(i + 1)) {
            (Some(a), Some(b)) if a.ramp && b.tick.0 > a.tick.0 => {
                (b.bpm - a.bpm) / (b.tick.0 - a.tick.0) as f64
            }
            _ => 0.0,
        }
    }

    /// Seconds from the start of segment `i` to `dt` ticks into it.
    fn segment_secs(&self, i: usize, dt: f64) -> f64 {
        let Some(p) = self.points.get(i) else {
            return 0.0;
        };
        let k = self.slope(i);
        if k.abs() < 1e-12 || dt <= 0.0 {
            return dt * secs_per_tick(p.bpm);
        }
        // ∫ 60 / (PPQ · (b0 + k·t)) dt
        60.0 / (PPQ as f64 * k) * ((p.bpm + k * dt) / p.bpm).ln()
    }

    /// Ticks into segment `i` after `s` seconds (inverse of `segment_secs`).
    fn segment_ticks(&self, i: usize, s: f64) -> f64 {
        let Some(p) = self.points.get(i) else {
            return 0.0;
        };
        let k = self.slope(i);
        if k.abs() < 1e-12 || s <= 0.0 {
            return s / secs_per_tick(p.bpm);
        }
        p.bpm * ((s * PPQ as f64 * k / 60.0).exp() - 1.0) / k
    }

    /// A copy where the tempo point in effect at `tick` has tempo `bpm` (ramps are kept).
    pub fn with_bpm_at(&self, tick: f64, bpm: f64) -> Self {
        let mut points = self.points.clone();
        if let Some(p) = points.get_mut(self.index_by_tick(tick)) {
            p.bpm = bpm;
        }
        Self::from_points(points)
    }

    /// The tempo points (first one is at tick 0).
    pub fn points(&self) -> &[TempoPoint] {
        &self.points
    }

    /// Tempo at `tick`.
    pub fn bpm_at(&self, tick: f64) -> f64 {
        let i = self.index_by_tick(tick);
        let (_, p) = self.segment(i);
        p.bpm + self.slope(i) * (tick - p.tick.0 as f64).max(0.0)
    }

    /// Seconds from song start to `tick` (negative ticks extrapolate the first tempo).
    pub fn tick_to_seconds(&self, tick: f64) -> f64 {
        let i = self.index_by_tick(tick);
        let (secs, p) = self.segment(i);
        let dt = tick - p.tick.0 as f64;
        if dt < 0.0 {
            return secs + dt * secs_per_tick(p.bpm);
        }
        secs + self.segment_secs(i, dt)
    }

    /// Tick at `seconds` from song start.
    pub fn seconds_to_tick(&self, seconds: f64) -> f64 {
        let i = self
            .secs
            .partition_point(|&s| s <= seconds)
            .saturating_sub(1);
        let (secs, p) = self.segment(i);
        let ds = seconds - secs;
        if ds < 0.0 {
            return p.tick.0 as f64 + ds / secs_per_tick(p.bpm);
        }
        p.tick.0 as f64 + self.segment_ticks(i, ds)
    }

    /// Sample position (fractional) of `tick` at `sample_rate`.
    pub fn tick_to_sample(&self, tick: f64, sample_rate: f64) -> f64 {
        self.tick_to_seconds(tick) * sample_rate
    }

    /// Tick (fractional) at sample position `sample`.
    pub fn sample_to_tick(&self, sample: f64, sample_rate: f64) -> f64 {
        if sample_rate <= 0.0 {
            return 0.0;
        }
        self.seconds_to_tick(sample / sample_rate)
    }

    fn index_by_tick(&self, tick: f64) -> usize {
        self.points
            .partition_point(|p| p.tick.0 as f64 <= tick)
            .saturating_sub(1)
    }

    fn segment(&self, i: usize) -> (f64, TempoPoint) {
        let p = self
            .points
            .get(i)
            .copied()
            .unwrap_or(TempoPoint::step(Tick(0), 120.0));
        (self.secs.get(i).copied().unwrap_or(0.0), p)
    }
}

impl From<Vec<TempoPoint>> for TempoMap {
    fn from(points: Vec<TempoPoint>) -> Self {
        Self::from_points(points)
    }
}

impl From<TempoMap> for Vec<TempoPoint> {
    fn from(map: TempoMap) -> Self {
        map.points
    }
}

#[inline]
fn secs_per_tick(bpm: f64) -> f64 {
    60.0 / (bpm * PPQ as f64)
}

/// A time signature such as 4/4 or 6/8.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TimeSig {
    /// Beats per bar (1..=32).
    pub num: u8,
    /// Beat unit: 1, 2, 4, 8, 16 or 32.
    pub den: u8,
}

impl Default for TimeSig {
    fn default() -> Self {
        Self { num: 4, den: 4 }
    }
}

impl TimeSig {
    /// Creates a time signature, clamping to valid values.
    pub fn new(num: u8, den: u8) -> Self {
        let den = [1u8, 2, 4, 8, 16, 32]
            .into_iter()
            .min_by_key(|d| d.abs_diff(den))
            .unwrap_or(4);
        Self {
            num: num.clamp(1, 32),
            den,
        }
    }

    /// Ticks per beat (beat unit = `den`).
    pub fn ticks_per_beat(&self) -> i64 {
        PPQ * 4 / i64::from(self.den.max(1))
    }

    /// Ticks per bar.
    pub fn ticks_per_bar(&self) -> i64 {
        self.ticks_per_beat() * i64::from(self.num)
    }
}

/// A time signature change at the start of a bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MeterChange {
    /// Bar number (1-based) where the new signature starts.
    pub bar: i64,
    /// The new signature.
    pub sig: TimeSig,
}

/// One stretch of constant time signature (what the audio thread gets per block).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MeterSegment {
    /// Start in ticks (a bar start).
    pub tick: i64,
    /// Index (0-based) of its first bar.
    pub bar: i64,
    /// The signature.
    pub sig: TimeSig,
}

impl MeterSegment {
    /// The whole song in one signature.
    pub fn constant(sig: TimeSig) -> Self {
        Self {
            tick: 0,
            bar: 0,
            sig,
        }
    }
}

/// The time signatures of a song: where bars and beats are. Built from the first
/// signature and the changes; lookups do not allocate (usable on the audio thread).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Meter {
    /// Sorted by tick; never empty.
    segments: Vec<MeterSegment>,
}

impl Default for Meter {
    fn default() -> Self {
        Self::constant(TimeSig::default())
    }
}

/// Bars are counted up to here.
const FARTHEST_BAR: i64 = 1_000_000_000;

impl Meter {
    /// One signature for the whole song.
    pub fn constant(sig: TimeSig) -> Self {
        Self {
            segments: vec![MeterSegment {
                tick: 0,
                bar: 0,
                sig,
            }],
        }
    }

    /// `first` from bar 1, then each change from its bar (a change at bar 1 replaces
    /// `first`; later changes at the same bar win; changes equal to the running
    /// signature are dropped).
    pub fn new(first: TimeSig, changes: &[MeterChange]) -> Self {
        let mut sorted: Vec<MeterChange> = changes.to_vec();
        sorted.sort_by_key(|c| c.bar.max(1));
        let mut meter = Self::constant(first);
        for c in sorted {
            let bar = c.bar.max(1) - 1;
            let tick = meter.bar_tick(bar).0;
            let Some(last) = meter.segments.last_mut() else {
                continue;
            };
            if last.bar == bar {
                last.sig = c.sig;
            } else if last.sig != c.sig {
                meter.segments.push(MeterSegment {
                    tick,
                    bar,
                    sig: c.sig,
                });
            }
        }
        // Merging at the same bar can leave two equal neighbours.
        meter.segments.dedup_by(|b, a| a.sig == b.sig);
        meter
    }

    /// The signature changes after bar 1 (for saving).
    pub fn changes(&self) -> Vec<MeterChange> {
        self.segments
            .iter()
            .skip(1)
            .map(|s| MeterChange {
                bar: s.bar + 1,
                sig: s.sig,
            })
            .collect()
    }

    /// Whether the signature never changes.
    pub fn is_constant(&self) -> bool {
        self.segments.len() <= 1
    }

    /// The stretch of constant signature containing `tick`.
    pub fn segment(&self, tick: Tick) -> MeterSegment {
        self.segment_at_tick(tick.0)
    }

    fn segment_at_tick(&self, tick: i64) -> MeterSegment {
        let i = self.segments.partition_point(|s| s.tick <= tick);
        self.segments
            .get(i.saturating_sub(1))
            .copied()
            .unwrap_or_default()
    }

    fn segment_at_bar(&self, bar: i64) -> MeterSegment {
        let i = self.segments.partition_point(|s| s.bar <= bar);
        self.segments
            .get(i.saturating_sub(1))
            .copied()
            .unwrap_or_default()
    }

    /// Signature at `tick`.
    pub fn sig_at(&self, tick: Tick) -> TimeSig {
        self.segment_at_tick(tick.0).sig
    }

    /// Signature of bar `bar` (0-based).
    pub fn sig_of_bar(&self, bar: i64) -> TimeSig {
        self.segment_at_bar(bar).sig
    }

    /// Index (0-based) of the bar containing `tick` (negative before the song start).
    pub fn bar_index(&self, tick: Tick) -> i64 {
        let s = self.segment_at_tick(tick.0);
        s.bar + (tick.0 - s.tick).div_euclid(s.sig.ticks_per_bar().max(1))
    }

    /// Start of bar `bar` (0-based).
    pub fn bar_tick(&self, bar: i64) -> Tick {
        // Far beyond any song, but safe to count in ticks.
        let bar = bar.clamp(-FARTHEST_BAR, FARTHEST_BAR);
        let s = self.segment_at_bar(bar);
        Tick(s.tick + (bar - s.bar) * s.sig.ticks_per_bar())
    }

    /// Start of the bar containing `tick`.
    pub fn bar_start(&self, tick: Tick) -> Tick {
        self.bar_tick(self.bar_index(tick))
    }

    /// Start of the first bar at or after `tick`.
    pub fn bar_ceil(&self, tick: Tick) -> Tick {
        let start = self.bar_start(tick);
        if start == tick {
            start
        } else {
            self.bar_tick(self.bar_index(tick) + 1)
        }
    }

    /// Tick at a fractional bar position (0.0 = song start, 1.5 = middle of bar 2).
    pub fn at_bars(&self, bars: f64) -> Tick {
        let bars = bars.clamp(-FARTHEST_BAR as f64, FARTHEST_BAR as f64);
        let whole = bars.floor() as i64;
        let start = self.bar_tick(whole).0;
        let len = self.sig_of_bar(whole).ticks_per_bar() as f64;
        Tick(start + ((bars - whole as f64) * len).round() as i64)
    }

    /// Fractional bar position of `tick` (the inverse of [`Meter::at_bars`]).
    pub fn bars_at(&self, tick: Tick) -> f64 {
        let bar = self.bar_index(tick);
        let start = self.bar_tick(bar).0;
        let len = self.sig_of_bar(bar).ticks_per_bar().max(1) as f64;
        bar as f64 + (tick.0 - start) as f64 / len
    }

    /// Length of the bar containing `tick`.
    pub fn bar_len_at(&self, tick: Tick) -> i64 {
        self.sig_at(tick).ticks_per_bar()
    }

    /// Start of the stretch of constant signature containing `tick` (a bar start).
    pub fn segment_start(&self, tick: Tick) -> Tick {
        Tick(self.segment_at_tick(tick.0).tick)
    }

    /// Bar, beat and tick of `tick`.
    pub fn bbt(&self, tick: Tick) -> BarBeatTick {
        let bar = self.bar_index(tick);
        let sig = self.sig_of_bar(bar);
        let in_bar = tick.0 - self.bar_tick(bar).0;
        let beat_len = sig.ticks_per_beat().max(1);
        BarBeatTick {
            bar: bar + 1,
            beat: in_bar / beat_len + 1,
            tick: in_bar % beat_len,
        }
    }

    /// Bar lines (index, tick, signature) from the bar containing `from` up to `to`.
    pub fn bars(&self, from: Tick, to: Tick) -> impl Iterator<Item = (i64, Tick, TimeSig)> + '_ {
        let first = self.bar_index(from);
        (first..)
            .map(|b| (b, self.bar_tick(b), self.sig_of_bar(b)))
            .take_while(move |(_, t, _)| t.0 <= to.0)
    }
}

/// A position as bar.beat.tick, 1-based bar and beat (e.g. `1.1.000` = song start).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BarBeatTick {
    /// Bar, starting at 1.
    pub bar: i64,
    /// Beat within the bar, starting at 1.
    pub beat: i64,
    /// Ticks within the beat.
    pub tick: i64,
}

impl BarBeatTick {
    /// Converts a tick position using a single time signature.
    pub fn from_tick(tick: Tick, sig: TimeSig) -> Self {
        let bar_len = sig.ticks_per_bar();
        let beat_len = sig.ticks_per_beat();
        let bar = tick.0.div_euclid(bar_len);
        let in_bar = tick.0.rem_euclid(bar_len);
        Self {
            bar: bar + 1,
            beat: in_bar / beat_len + 1,
            tick: in_bar % beat_len,
        }
    }
}

impl fmt::Display for BarBeatTick {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{:03}", self.bar, self.beat, self.tick)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;
    use proptest::prelude::*;

    #[test]
    fn meter_changes_move_the_bars() {
        // 4/4 for two bars, then 3/4 from bar 3, then 6/8 from bar 5.
        let m = Meter::new(
            TimeSig::new(4, 4),
            &[
                MeterChange {
                    bar: 5,
                    sig: TimeSig::new(6, 8),
                },
                MeterChange {
                    bar: 3,
                    sig: TimeSig::new(3, 4),
                },
            ],
        );
        assert_eq!(m.bar_tick(2), Tick(8 * PPQ));
        assert_eq!(m.bar_tick(3), Tick(11 * PPQ));
        assert_eq!(m.bar_tick(4), Tick(14 * PPQ));
        assert_eq!(m.bar_tick(5), Tick(17 * PPQ));
        assert_eq!(m.bar_index(Tick(12 * PPQ)), 3);
        assert_eq!(m.sig_at(Tick(15 * PPQ)), TimeSig::new(6, 8));
        let bbt = m.bbt(Tick(14 * PPQ + PPQ / 2 + 10));
        assert_eq!((bbt.bar, bbt.beat, bbt.tick), (5, 2, 10));
        assert_eq!(m.bar_start(Tick(13 * PPQ)), Tick(11 * PPQ));
        assert_eq!(m.bar_ceil(Tick(13 * PPQ)), Tick(14 * PPQ));
        assert_eq!(m.bar_ceil(Tick(14 * PPQ)), Tick(14 * PPQ));
        assert_eq!(m.at_bars(2.5), Tick(9 * PPQ + PPQ / 2));
        assert!((m.bars_at(Tick(9 * PPQ + PPQ / 2)) - 2.5).abs() < 1e-9);
        assert_eq!(
            m.changes(),
            vec![
                MeterChange {
                    bar: 3,
                    sig: TimeSig::new(3, 4)
                },
                MeterChange {
                    bar: 5,
                    sig: TimeSig::new(6, 8)
                }
            ]
        );
        let lines: Vec<i64> = m
            .bars(Tick(0), Tick(14 * PPQ))
            .map(|(_, t, _)| t.0 / PPQ)
            .collect();
        assert_eq!(lines, [0, 4, 8, 11, 14]);
    }

    #[test]
    fn meter_matches_the_single_signature() {
        let sig = TimeSig::new(7, 8);
        let m = Meter::new(sig, &[MeterChange { bar: 4, sig }]);
        assert!(m.is_constant());
        for t in [0, 1, 419, 420, 5_000, 123_456] {
            assert_eq!(m.bbt(Tick(t)), BarBeatTick::from_tick(Tick(t), sig));
        }
        assert_eq!(m.bar_index(Tick(-1)), -1);
    }

    #[test]
    fn constant_120_bpm() {
        let m = TempoMap::constant(120.0);
        assert_relative_eq!(m.tick_to_seconds(PPQ as f64), 0.5);
        assert_relative_eq!(m.tick_to_sample(4.0 * PPQ as f64, 48_000.0), 96_000.0);
        assert_relative_eq!(m.sample_to_tick(24_000.0, 48_000.0), PPQ as f64);
    }

    #[test]
    fn step_change() {
        // 1 bar (4 beats) at 120 = 2 s, then 60 BPM: one beat = 1 s.
        let m = TempoMap::from_points(vec![
            TempoPoint::step(Tick(0), 120.0),
            TempoPoint::step(Tick(4 * PPQ), 60.0),
        ]);
        assert_relative_eq!(m.tick_to_seconds(5.0 * PPQ as f64), 3.0);
        assert_relative_eq!(m.seconds_to_tick(3.0), 5.0 * PPQ as f64);
        assert_relative_eq!(m.bpm_at(4.0 * PPQ as f64), 60.0);
        assert_relative_eq!(m.bpm_at(4.0 * PPQ as f64 - 1.0), 120.0);
    }

    #[test]
    fn ramp_glides_linearly_between_points() {
        // 60 → 120 BPM over 4 beats: the average beat lasts ln(2) s (∫ 60/bpm).
        let m = TempoMap::from_points(vec![
            TempoPoint {
                tick: Tick(0),
                bpm: 60.0,
                ramp: true,
            },
            TempoPoint::step(Tick(4 * PPQ), 120.0),
        ]);
        assert_relative_eq!(m.bpm_at(2.0 * PPQ as f64), 90.0);
        let ramp_secs = 4.0 * std::f64::consts::LN_2;
        assert_relative_eq!(
            m.tick_to_seconds(4.0 * PPQ as f64),
            ramp_secs,
            epsilon = 1e-9
        );
        // After the ramp: steady 120 BPM (0.5 s per beat).
        assert_relative_eq!(
            m.tick_to_seconds(5.0 * PPQ as f64),
            ramp_secs + 0.5,
            epsilon = 1e-9
        );
        for t in [0.0, 100.0, 1_500.0, 3_839.0, 4_000.0] {
            assert_relative_eq!(m.seconds_to_tick(m.tick_to_seconds(t)), t, epsilon = 1e-6);
        }
        // The last point cannot ramp.
        let m = TempoMap::from_points(vec![TempoPoint {
            tick: Tick(0),
            bpm: 100.0,
            ramp: true,
        }]);
        assert!(!m.points()[0].ramp);
    }

    #[test]
    fn editing_the_tempo_at_a_position_changes_only_that_section() {
        let m = TempoMap::from_points(vec![
            TempoPoint::step(Tick(0), 100.0),
            TempoPoint {
                tick: Tick(4 * PPQ),
                bpm: 120.0,
                ramp: true,
            },
            TempoPoint::step(Tick(8 * PPQ), 140.0),
        ]);
        let e = m.with_bpm_at(5.0 * PPQ as f64, 90.0);
        let bpms: Vec<f64> = e.points().iter().map(|p| p.bpm).collect();
        assert_eq!(bpms, [100.0, 90.0, 140.0]);
        assert!(e.points()[1].ramp);
        assert_eq!(m.with_bpm_at(0.0, 80.0).points()[0].bpm, 80.0);
    }

    #[test]
    fn from_points_normalises() {
        let m = TempoMap::from_points(vec![
            TempoPoint::step(Tick(960), 90.0),
            TempoPoint::step(Tick(960), 100.0),
            TempoPoint::step(Tick(0), 5000.0),
        ]);
        assert_eq!(m.points().len(), 2);
        assert_eq!(m.points()[0].bpm, BPM_RANGE.1);
        assert_eq!(m.points()[1].bpm, 100.0);
        assert_eq!(TempoMap::from_points(vec![]).points()[0].tick, Tick(0));
    }

    #[test]
    fn bar_beat_tick() {
        let s = TimeSig::new(4, 4);
        assert_eq!(BarBeatTick::from_tick(Tick(0), s).to_string(), "1.1.000");
        assert_eq!(
            BarBeatTick::from_tick(Tick(4 * PPQ + PPQ + 5), s).to_string(),
            "2.2.005"
        );
        let s68 = TimeSig::new(6, 8);
        assert_eq!(s68.ticks_per_beat(), 480);
        assert_eq!(s68.ticks_per_bar(), 2880);
        assert_eq!(TimeSig::new(3, 5).den, 4);
    }

    fn arb_map() -> impl Strategy<Value = TempoMap> {
        prop::collection::vec((0i64..200_000, 20.0f64..300.0, any::<bool>()), 0..8).prop_map(|v| {
            TempoMap::from_points(
                v.into_iter()
                    .map(|(t, bpm, ramp)| TempoPoint {
                        tick: Tick(t),
                        bpm,
                        ramp,
                    })
                    .collect(),
            )
        })
    }

    proptest! {
        #[test]
        fn tick_sample_round_trip(m in arb_map(), tick in 0.0f64..1_000_000.0) {
            let s = m.tick_to_sample(tick, 48_000.0);
            let back = m.sample_to_tick(s, 48_000.0);
            prop_assert!((back - tick).abs() < 1e-6 * tick.max(1.0));
        }

        #[test]
        fn monotonic(m in arb_map(), a in 0.0f64..500_000.0, d in 0.001f64..500_000.0) {
            prop_assert!(m.tick_to_seconds(a + d) > m.tick_to_seconds(a));
        }
    }
}
