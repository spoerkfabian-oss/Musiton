//! Velocity: reshapes how hard notes are played (curve, output range, or one fixed value).

use musiton_core::ids::ParamId;
use musiton_core::params::ParamInfo;
use musiton_engine::midi_fx::{Clock, EventBuf, MidiEffect};
use musiton_engine::node::{Event, EventKind, ProcessContext};

use super::{vel_of, Values};

/// Parameter ids.
pub mod id {
    /// Curve −100..100 %: above 0 notes get louder, below 0 softer.
    pub const CURVE: u64 = 0;
    /// Lowest output velocity 1..127.
    pub const OUT_MIN: u64 = 1;
    /// Highest output velocity 1..127.
    pub const OUT_MAX: u64 = 2;
    /// Every note at the fixed value.
    pub const FIXED: u64 = 3;
    /// The fixed velocity 1..127.
    pub const FIXED_VALUE: u64 = 4;
}

/// Parameters.
pub const PARAMS: [ParamInfo; 5] = [
    ParamInfo::new(id::CURVE, "Curve", -100.0, 100.0, 0.0).unit("%"),
    ParamInfo::new(id::OUT_MIN, "Out min", 1.0, 127.0, 1.0).int(),
    ParamInfo::new(id::OUT_MAX, "Out max", 1.0, 127.0, 127.0).int(),
    ParamInfo::toggle(id::FIXED, "Fixed", false),
    ParamInfo::new(id::FIXED_VALUE, "Fixed value", 1.0, 127.0, 100.0).int(),
];

/// Factory presets.
pub const PRESETS: crate::effects::presets::Presets = &[
    ("Init", &[]),
    (
        "Soft",
        &[
            (id::CURVE, -25.0),
            (id::OUT_MIN, 10.0),
            (id::OUT_MAX, 100.0),
        ],
    ),
    ("Hard", &[(id::CURVE, 40.0), (id::OUT_MIN, 40.0)]),
    ("Compress", &[(id::OUT_MIN, 60.0), (id::OUT_MAX, 110.0)]),
    ("Accents", &[(id::CURVE, -60.0), (id::OUT_MIN, 20.0)]),
    ("Fixed 100", &[(id::FIXED, 1.0), (id::FIXED_VALUE, 100.0)]),
    ("Fixed 127", &[(id::FIXED, 1.0), (id::FIXED_VALUE, 127.0)]),
];

/// The velocity effect (keeps no notes: each note-on is changed on its way through).
pub struct Velocity {
    p: Values<5>,
}

impl Default for Velocity {
    fn default() -> Self {
        Self {
            p: Values::new(&PARAMS),
        }
    }
}

impl Velocity {
    /// The output velocity (0..1) for input velocity `vel` (0..1).
    pub fn map(&self, vel: f32) -> f32 {
        if self.p.on(id::FIXED as usize) {
            return vel_of(self.p.get(id::FIXED_VALUE as usize));
        }
        let x = ((vel * 127.0 - 1.0) / 126.0).clamp(0.0, 1.0);
        let curve = self.p.get(id::CURVE as usize) / 100.0;
        let shaped = x.powf(4f32.powf(-curve));
        let (lo, hi) = (
            self.p.get(id::OUT_MIN as usize),
            self.p.get(id::OUT_MAX as usize),
        );
        vel_of(lo + (hi - lo) * shaped)
    }
}

impl MidiEffect for Velocity {
    fn params(&self) -> &[ParamInfo] {
        self.p.params()
    }

    fn set_param(&mut self, id: ParamId, value: f32) {
        self.p.set(id, value);
    }

    fn prepare(&mut self, _sample_rate: f32) {}

    fn process(&mut self, _: &ProcessContext, _: Clock, input: &[Event], out: &mut EventBuf) {
        for e in input {
            let kind = match e.kind {
                EventKind::NoteOn { ch, key, vel } => EventKind::NoteOn {
                    ch,
                    key,
                    vel: self.map(vel),
                },
                other => other,
            };
            out.push_at(e.offset, kind);
        }
    }

    fn stop_output(&mut self, _: &mut EventBuf, _: u32) {}

    fn forget(&mut self) {}
}
