//! Scale: moves every note into a key and scale (or removes the wrong ones), with a
//! transpose and a key range.

use musiton_core::ids::ParamId;
use musiton_core::params::ParamInfo;
use musiton_core::scale::{Snap, KEY_NAMES};
use musiton_engine::midi_fx::{Clock, EventBuf, MidiEffect, NoteLedger};
use musiton_engine::node::{Event, ProcessContext};

use super::{map_notes, scale_of, KeyMap, Values, MAX_MAPPED, SCALE_NAMES};

/// Parameter ids.
pub mod id {
    /// Root key (C = 0).
    pub const KEY: u64 = 0;
    /// Scale (index into `musiton_core::scale::SCALES`).
    pub const SCALE: u64 = 1;
    /// Transpose −12..12 semitones, before moving into the scale.
    pub const TRANSPOSE: u64 = 2;
    /// Notes outside the scale: Nearest, Down, Up or Remove.
    pub const OUT_OF_SCALE: u64 = 3;
    /// Lowest key let through.
    pub const LOWEST: u64 = 4;
    /// Highest key let through.
    pub const HIGHEST: u64 = 5;
    /// Notes outside the range move by octaves into it (off: they are removed).
    pub const FOLD: u64 = 6;
}

/// What happens to notes outside the scale.
pub const OUT_OF_SCALE: &[&str] = &["Nearest", "Down", "Up", "Remove"];

/// Parameters.
pub const PARAMS: [ParamInfo; 7] = [
    ParamInfo::choice(id::KEY, "Key", &KEY_NAMES, 0),
    ParamInfo::choice(id::SCALE, "Scale", &SCALE_NAMES, 0),
    ParamInfo::new(id::TRANSPOSE, "Transpose", -12.0, 12.0, 0.0)
        .int()
        .unit("st"),
    ParamInfo::choice(id::OUT_OF_SCALE, "Out of scale", OUT_OF_SCALE, 0),
    ParamInfo::new(id::LOWEST, "Lowest", 0.0, 127.0, 0.0).int(),
    ParamInfo::new(id::HIGHEST, "Highest", 0.0, 127.0, 127.0).int(),
    ParamInfo::toggle(id::FOLD, "Fold", true),
];

/// Factory presets.
pub const PRESETS: crate::effects::presets::Presets = &[
    ("Init", &[]),
    // C as the root: the white keys play the scale in order.
    ("C minor", &[(id::SCALE, 1.0)]),
    ("C harmonic minor", &[(id::SCALE, 2.0)]),
    ("C phrygian", &[(id::SCALE, 4.0)]),
    ("C dorian", &[(id::SCALE, 3.0)]),
    ("C minor pentatonic", &[(id::SCALE, 8.0)]),
    ("C major pentatonic", &[(id::SCALE, 7.0)]),
    ("C minor only", &[(id::SCALE, 1.0), (id::OUT_OF_SCALE, 3.0)]),
    // E1 to G2: a C4 plays C2.
    (
        "C minor bass",
        &[
            (id::SCALE, 1.0),
            (id::LOWEST, 28.0),
            (id::HIGHEST, 43.0),
            (id::FOLD, 1.0),
        ],
    ),
];

/// The scale effect.
pub struct ScaleFx {
    p: Values<7>,
    keys: KeyMap,
    ledger: NoteLedger,
}

impl Default for ScaleFx {
    fn default() -> Self {
        Self {
            p: Values::new(&PARAMS),
            keys: KeyMap::default(),
            ledger: NoteLedger::default(),
        }
    }
}

impl ScaleFx {
    /// Where `key` goes (`None`: removed).
    pub fn map(&self, key: u8) -> Option<u8> {
        map_key(&self.p, key)
    }
}

/// Where `key` goes with the parameters `p` (`None`: removed).
fn map_key(p: &Values<7>, key: u8) -> Option<u8> {
    let scale = scale_of(p.index(id::KEY as usize), p.index(id::SCALE as usize));
    let t = i32::from(key) + p.get(id::TRANSPOSE as usize).round() as i32;
    let mut pitch = u8::try_from(t).ok().filter(|p| *p <= 127)?;
    if !scale.contains(pitch) {
        let rule = match p.index(id::OUT_OF_SCALE as usize) {
            0 => Snap::Nearest,
            1 => Snap::Down,
            2 => Snap::Up,
            _ => return None,
        };
        pitch = scale.snap(pitch, rule);
    }
    let a = p.get(id::LOWEST as usize).round() as i32;
    let b = p.get(id::HIGHEST as usize).round() as i32;
    let (lo, hi) = (a.min(b), a.max(b));
    let mut out = i32::from(pitch);
    if out < lo || out > hi {
        if !p.on(id::FOLD as usize) {
            return None;
        }
        while out < lo {
            out += 12;
        }
        while out > hi {
            out -= 12;
        }
        if out < lo {
            return None;
        }
    }
    u8::try_from(out).ok()
}

impl MidiEffect for ScaleFx {
    fn params(&self) -> &[ParamInfo] {
        self.p.params()
    }

    fn set_param(&mut self, id: ParamId, value: f32) {
        self.p.set(id, value);
    }

    fn prepare(&mut self, _sample_rate: f32) {}

    fn process(&mut self, _: &ProcessContext, _: Clock, input: &[Event], out: &mut EventBuf) {
        let Self { p, keys, ledger } = self;
        map_notes(
            input,
            out,
            keys,
            ledger,
            |key, vel, notes: &mut [(u8, f32); MAX_MAPPED]| match map_key(p, key) {
                Some(k) => {
                    notes[0] = (k, vel);
                    1
                }
                None => 0,
            },
        );
    }

    fn stop_output(&mut self, out: &mut EventBuf, offset: u32) {
        self.ledger.release_all(out, offset);
        self.keys.swallow_all();
    }

    fn forget(&mut self) {
        self.keys.clear();
        self.ledger.clear();
    }
}
