//! Parameter automation on the audio thread.

use musiton_core::ids::ParamId;
use musiton_core::modulation::{lfo, Adsr, LfoRate, LfoShape};
use musiton_core::params::{curve_shape, ParamInfo};
use musiton_core::TempoMap;

use crate::graph::NodeIdx;

/// Automation is applied at sub-blocks of this many samples, aligned to the song position
/// (so renders don't depend on the device buffer size).
pub const AUTOMATION_BLOCK: u64 = 32;

/// One automated parameter as the engine sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct AutoLane {
    /// Node in the running graph.
    pub node: NodeIdx,
    /// Parameter of that node.
    pub param: ParamId,
    /// Maps the normalized lane values to plain parameter values.
    pub info: ParamInfo,
    /// The plain value is in dB and the node wants a linear gain (track volume).
    pub db_to_gain: bool,
    /// (tick, normalized value, curve to the next point), sorted by tick.
    pub points: Vec<(f64, f32, f32)>,
}

impl AutoLane {
    /// Plain parameter value at `tick` (`None` without points).
    pub fn value_at(&self, tick: f64) -> Option<f32> {
        Some(plain(&self.info, self.db_to_gain, self.norm_at(tick)?))
    }

    /// Normalized lane value at `tick` (`None` without points).
    pub fn norm_at(&self, tick: f64) -> Option<f32> {
        let first = self.points.first()?;
        let i = self.points.partition_point(|p| p.0 <= tick);
        let norm = if i == 0 {
            first.1
        } else {
            let a = self.points.get(i - 1)?;
            match self.points.get(i) {
                Some(b) => {
                    let x = ((tick - a.0) / (b.0 - a.0).max(1.0)) as f32;
                    a.1 + (b.1 - a.1) * curve_shape(x, a.2)
                }
                None => a.1,
            }
        };
        Some(norm)
    }
}

/// The value a node gets for normalized `norm`.
fn plain(info: &ParamInfo, db_to_gain: bool, norm: f32) -> f32 {
    let v = info.from_normalized(norm);
    if !db_to_gain {
        v
    } else if v <= -144.0 {
        0.0
    } else {
        10f32.powf(v / 20.0)
    }
}

/// A modulation source as the engine sees it.
#[derive(Debug, Clone, PartialEq)]
pub enum ModSource {
    /// A wave −1..1.
    Lfo {
        /// Wave shape.
        shape: LfoShape,
        /// Speed.
        rate: LfoRate,
        /// Start offset in cycles.
        phase: f32,
    },
    /// An envelope 0..1 started by these notes: (on, off) in ticks, sorted by `on`.
    Envelope {
        /// Shape.
        adsr: Adsr,
        /// The track's notes.
        notes: Vec<(f64, f64)>,
    },
    /// A fixed value 0..1.
    Macro(f32),
}

/// Where the song is, for the modulators.
#[derive(Debug, Clone, Copy)]
pub struct ModTime<'a> {
    /// Song position in ticks.
    pub tick: f64,
    /// Song position in samples.
    pub pos: u64,
    /// Seconds for free-running LFOs (song time while playing, free time while stopped).
    pub seconds: f64,
    /// Whether the transport plays (envelopes rest while stopped).
    pub playing: bool,
    /// The song's tempo.
    pub tempo: &'a TempoMap,
    /// Sample rate.
    pub sample_rate: f64,
}

impl ModSource {
    /// Current output.
    pub fn value(&self, t: &ModTime) -> f32 {
        match self {
            ModSource::Lfo { shape, rate, phase } => lfo(*shape, *rate, *phase, t.tick, t.seconds),
            ModSource::Macro(v) => *v,
            ModSource::Envelope { adsr, notes } => {
                if !t.playing {
                    return 0.0;
                }
                let i = notes.partition_point(|n| n.0 <= t.tick);
                let Some(&(on, off)) = i.checked_sub(1).and_then(|i| notes.get(i)) else {
                    return 0.0;
                };
                let at = |tick: f64| t.tempo.tick_to_sample(tick, t.sample_rate);
                let start = at(on);
                let since = (t.pos as f64 - start) / t.sample_rate;
                let held = (at(off) - start) / t.sample_rate;
                adsr.level(since, held)
            }
        }
    }
}

/// One modulated parameter.
#[derive(Debug, Clone, PartialEq)]
pub struct ModRoute {
    /// Node in the running graph.
    pub node: NodeIdx,
    /// Parameter of that node.
    pub param: ParamId,
    /// Maps normalized values to plain parameter values.
    pub info: ParamInfo,
    /// The plain value is in dB and the node wants a linear gain.
    pub db_to_gain: bool,
    /// Normalized setting the modulation moves around (when no lane automates it).
    pub base: f32,
    /// Index of the automation lane that sets the base instead.
    pub lane: Option<usize>,
    /// (index into the sources, depth −1..1).
    pub sources: Vec<(usize, f32)>,
}

/// All automation and modulation for the running graph.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Automation {
    /// Automation lanes.
    pub lanes: Vec<AutoLane>,
    /// Modulators.
    pub sources: Vec<ModSource>,
    /// Modulated parameters.
    pub routes: Vec<ModRoute>,
}

impl Automation {
    /// Whether nothing is automated or modulated.
    pub fn is_empty(&self) -> bool {
        self.lanes.is_empty() && self.routes.is_empty()
    }

    /// Calls `set(node, param, value)` for every automated or modulated parameter at `t`.
    pub fn apply(&self, t: &ModTime, mut set: impl FnMut(NodeIdx, ParamId, f32)) {
        for lane in &self.lanes {
            if let Some(v) = lane.value_at(t.tick) {
                set(lane.node, lane.param, v);
            }
        }
        for r in &self.routes {
            let base = r
                .lane
                .and_then(|i| self.lanes.get(i))
                .and_then(|l| l.norm_at(t.tick))
                .unwrap_or(r.base);
            let moved: f32 = r
                .sources
                .iter()
                .filter_map(|&(i, amount)| Some(self.sources.get(i)?.value(t) * amount))
                .sum();
            set(
                r.node,
                r.param,
                plain(&r.info, r.db_to_gain, (base + moved).clamp(0.0, 1.0)),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modulation_moves_around_the_setting_or_the_lane() {
        let tempo = TempoMap::constant(120.0);
        let info = ParamInfo::new(1, "Amount", 0.0, 100.0, 50.0);
        let auto = Automation {
            lanes: vec![AutoLane {
                node: NodeIdx(2),
                param: ParamId(1),
                info,
                db_to_gain: false,
                points: vec![(0.0, 0.2, 0.0)],
            }],
            sources: vec![
                ModSource::Macro(1.0),
                ModSource::Envelope {
                    adsr: Adsr {
                        attack: 0.0,
                        decay: 0.0,
                        sustain: 1.0,
                        release: 0.0,
                    },
                    notes: vec![(0.0, 960.0)],
                },
            ],
            routes: vec![
                ModRoute {
                    node: NodeIdx(1),
                    param: ParamId(1),
                    info,
                    db_to_gain: false,
                    base: 0.5,
                    lane: None,
                    sources: vec![(0, 0.25), (1, 0.5)],
                },
                ModRoute {
                    node: NodeIdx(2),
                    param: ParamId(1),
                    info,
                    db_to_gain: false,
                    base: 0.9,
                    lane: Some(0),
                    sources: vec![(0, -0.1)],
                },
            ],
        };
        let mut got = Vec::new();
        let mut at = |tick: f64, playing: bool| {
            got.clear();
            let t = ModTime {
                tick,
                pos: tempo.tick_to_sample(tick, 48_000.0) as u64,
                seconds: 0.0,
                playing,
                tempo: &tempo,
                sample_rate: 48_000.0,
            };
            auto.apply(&t, |n, _, v| got.push((n.0, v)));
            got.clone()
        };
        // Lane 20, then macro 0.5+0.25 and envelope +0.5 (clamped), then lane 0.2 − 0.1.
        let v = at(480.0, true);
        assert_eq!(v.len(), 3);
        assert!((v[1].1 - 100.0).abs() < 1e-3, "{v:?}");
        assert!((v[2].1 - 10.0).abs() < 1e-3, "{v:?}");
        // Stopped: the envelope rests.
        let v = at(480.0, false);
        assert!((v[1].1 - 75.0).abs() < 1e-3, "{v:?}");
    }

    #[test]
    fn lane_maps_through_the_parameter_scale() {
        let lane = AutoLane {
            node: NodeIdx(0),
            param: ParamId(8),
            info: ParamInfo::new(8, "Cutoff", 20.0, 20_000.0, 1000.0).log(),
            db_to_gain: false,
            points: vec![(0.0, 0.0, 0.0), (100.0, 1.0, 0.0)],
        };
        assert_eq!(lane.value_at(-1.0), Some(20.0));
        assert!((lane.value_at(50.0).unwrap() - 632.46).abs() < 0.1);
        assert!((lane.value_at(200.0).unwrap() - 20_000.0).abs() < 0.5);
        let vol = AutoLane {
            info: ParamInfo::new(0, "Volume", -60.0, 6.0, 0.0),
            db_to_gain: true,
            points: vec![(0.0, 60.0 / 66.0, 0.0)],
            ..lane
        };
        assert!((vol.value_at(0.0).unwrap() - 1.0).abs() < 1e-4);
    }
}
