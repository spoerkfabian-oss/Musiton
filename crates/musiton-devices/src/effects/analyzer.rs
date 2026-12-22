//! Analyzer: passes the sound through untouched and hands it to the display in the device
//! panel (spectrum, waveform or stereo picture). All its parameters belong to the display.

use std::sync::Arc;

use musiton_core::params::ParamInfo;
use musiton_engine::node::{AudioIo, AudioNode, Event, ProcessContext};
use musiton_engine::nodes::Analyzer;

/// Samples per channel the display can look back (1.4 s at 48 kHz).
pub const HISTORY: usize = 65_536;

const VIEWS: &[&str] = &["Spectrum", "Wave", "Stereo"];
const TILTS: &[&str] = &["Flat", "3 dB/oct", "4.5 dB/oct"];
const SPEEDS: &[&str] = &["Slow", "Medium", "Fast"];
const RANGES: &[&str] = &["60 dB", "90 dB", "120 dB"];

/// Parameter ids.
#[allow(missing_docs)]
pub mod id {
    pub const VIEW: u64 = 0;
    pub const TILT: u64 = 1;
    pub const SPEED: u64 = 2;
    pub const RANGE: u64 = 3;
    pub const PEAK_HOLD: u64 = 4;
}

/// Parameters.
pub const PARAMS: [ParamInfo; 5] = [
    ParamInfo::choice(id::VIEW, "View", VIEWS, 0),
    ParamInfo::choice(id::TILT, "Tilt", TILTS, 2),
    ParamInfo::choice(id::SPEED, "Speed", SPEEDS, 1),
    ParamInfo::choice(id::RANGE, "Range", RANGES, 1),
    ParamInfo::toggle(id::PEAK_HOLD, "Peak hold", true),
];

/// Factory presets.
pub const PRESETS: super::presets::Presets = &[
    ("Mix balance", &[(id::TILT, 2.0), (id::SPEED, 0.0)]),
    ("Bass check", &[(id::TILT, 0.0), (id::RANGE, 0.0)]),
    ("Drum hits", &[(id::VIEW, 1.0), (id::SPEED, 2.0)]),
    ("Mono check", &[(id::VIEW, 2.0)]),
];

/// The analyzer effect.
pub struct AnalyzerFx {
    analyzer: Arc<Analyzer>,
}

impl AnalyzerFx {
    /// An effect that feeds `analyzer` (see [`Analyzer::stereo`]).
    pub fn new(analyzer: Arc<Analyzer>) -> Self {
        Self { analyzer }
    }
}

impl AudioNode for AnalyzerFx {
    fn num_inputs(&self) -> usize {
        2
    }

    fn num_outputs(&self) -> usize {
        2
    }

    fn prepare(&mut self, _sample_rate: f32, _max_block: usize) {}

    fn process(&mut self, _ctx: &ProcessContext, io: &mut AudioIo, _events: &[Event]) {
        for i in 0..io.frames() {
            let [l, r] = [0, 1].map(|ch| {
                let x = io.input(ch).get(i).copied().unwrap_or(0.0);
                if let Some(o) = io.output(ch).get_mut(i) {
                    *o = x;
                }
                x
            });
            self.analyzer.push_stereo(l, r);
        }
    }

    fn reset(&mut self) {}

    fn sleeps_in_silence(&self) -> bool {
        true
    }

    /// Falls asleep only when the display has nothing but silence left to show.
    fn tail_frames(&self) -> usize {
        HISTORY
    }

    fn params(&self) -> &[ParamInfo] {
        &PARAMS
    }
}
