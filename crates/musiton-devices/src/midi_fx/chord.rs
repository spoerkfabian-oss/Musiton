//! Chord: every note becomes a chord, either from fixed intervals or from the steps of a
//! key and scale.

use musiton_core::ids::ParamId;
use musiton_core::params::ParamInfo;
use musiton_core::scale::{Scale, KEY_NAMES};
use musiton_engine::midi_fx::{Clock, EventBuf, MidiEffect, NoteLedger};
use musiton_engine::node::{Event, ProcessContext};

use super::{map_notes, scale_in, KeyMap, Values, MAX_MAPPED, SCALE_NAMES};

/// Parameter ids.
pub mod id {
    /// Intervals or Scale chord.
    pub const MODE: u64 = 0;
    /// First of the six interval shifts (−24..24 semitones, 0 = off); the others follow.
    pub const SHIFT_1: u64 = 1;
    /// Velocity of the added notes, % of the played one.
    pub const VELOCITY: u64 = 7;
    /// Root key of the scale (Scale chord).
    pub const KEY: u64 = 8;
    /// Scale (Scale chord).
    pub const SCALE: u64 = 9;
    /// Chord type (Scale chord).
    pub const TYPE: u64 = 10;
    /// Inversion 0..3: how many of the lowest notes move up an octave (Scale chord).
    pub const INVERSION: u64 = 11;
    /// Use the song's key instead of Key and Scale, when it has one (Scale chord).
    pub const FOLLOW: u64 = 12;
}

/// Modes.
pub const MODES: &[&str] = &["Intervals", "Scale chord"];
/// Chord types of the scale mode.
pub const TYPES: &[&str] = &["Triad", "7th", "9th", "Sus2", "Sus4", "Power", "Octaves"];

/// Parameters.
pub const PARAMS: [ParamInfo; 13] = [
    ParamInfo::choice(id::MODE, "Mode", MODES, 0),
    ParamInfo::new(1, "Shift 1", -24.0, 24.0, 4.0)
        .int()
        .unit("st"),
    ParamInfo::new(2, "Shift 2", -24.0, 24.0, 7.0)
        .int()
        .unit("st"),
    ParamInfo::new(3, "Shift 3", -24.0, 24.0, 0.0)
        .int()
        .unit("st"),
    ParamInfo::new(4, "Shift 4", -24.0, 24.0, 0.0)
        .int()
        .unit("st"),
    ParamInfo::new(5, "Shift 5", -24.0, 24.0, 0.0)
        .int()
        .unit("st"),
    ParamInfo::new(6, "Shift 6", -24.0, 24.0, 0.0)
        .int()
        .unit("st"),
    ParamInfo::new(id::VELOCITY, "Added velocity", 10.0, 100.0, 100.0).unit("%"),
    ParamInfo::choice(id::KEY, "Key", &KEY_NAMES, 0),
    ParamInfo::choice(id::SCALE, "Scale", &SCALE_NAMES, 0),
    ParamInfo::choice(id::TYPE, "Chord type", TYPES, 0),
    ParamInfo::new(id::INVERSION, "Inversion", 0.0, 3.0, 0.0).int(),
    ParamInfo::toggle(id::FOLLOW, "Follow song key", false),
];

/// Factory presets.
pub const PRESETS: crate::effects::presets::Presets = &[
    ("Init", &[]),
    ("Minor", &[(1, 3.0), (2, 7.0)]),
    // Root, fifth, octave, third: clear down to C2, where close thirds get muddy.
    (
        "Major wide",
        &[(1, 7.0), (2, 12.0), (3, 16.0), (id::VELOCITY, 85.0)],
    ),
    (
        "Minor wide",
        &[(1, 7.0), (2, 12.0), (3, 15.0), (id::VELOCITY, 85.0)],
    ),
    ("Power", &[(1, 7.0), (2, 12.0)]),
    // Shift 2 is a fifth by default: off here.
    ("Octaves", &[(1, 12.0), (2, 0.0), (id::VELOCITY, 85.0)]),
    (
        "Maj7",
        &[(1, 7.0), (2, 11.0), (3, 16.0), (id::VELOCITY, 80.0)],
    ),
    (
        "Min9",
        &[(1, 3.0), (2, 10.0), (3, 14.0), (id::VELOCITY, 80.0)],
    ),
    ("C minor triads", &[(id::MODE, 1.0), (id::SCALE, 1.0)]),
    (
        "C minor 7ths",
        &[
            (id::MODE, 1.0),
            (id::SCALE, 1.0),
            (id::TYPE, 1.0),
            (id::VELOCITY, 85.0),
        ],
    ),
];

/// The chord effect.
pub struct Chord {
    p: Values<13>,
    keys: KeyMap,
    ledger: NoteLedger,
}

impl Default for Chord {
    fn default() -> Self {
        Self {
            p: Values::new(&PARAMS),
            keys: KeyMap::default(),
            ledger: NoteLedger::default(),
        }
    }
}

impl Chord {
    /// The chord for `key` in the effect's own scale (played note first); returns how many keys it wrote.
    pub fn chord(&self, key: u8, out: &mut [u8; MAX_MAPPED]) -> usize {
        chord_of(&self.p, None, key, out)
    }
}

/// Adds `pitch` to `out[..n]` unless it is out of range or already there.
fn add(out: &mut [u8; MAX_MAPPED], n: &mut usize, pitch: i32) {
    let Ok(p) = u8::try_from(pitch) else {
        return;
    };
    if p > 127 || out.get(..*n).unwrap_or_default().contains(&p) {
        return;
    }
    if let Some(slot) = out.get_mut(*n) {
        *slot = p;
        *n += 1;
    }
}

/// The chord for `key` with the parameters `p` in a song with the key `song`, first note the played (or root) note.
fn chord_of(p: &Values<13>, song: Option<Scale>, key: u8, out: &mut [u8; MAX_MAPPED]) -> usize {
    let mut n = 0;
    if p.index(id::MODE as usize) == 0 {
        add(out, &mut n, i32::from(key));
        for i in 0..6 {
            let shift = p.get(id::SHIFT_1 as usize + i).round() as i32;
            if shift != 0 {
                add(out, &mut n, i32::from(key) + shift);
            }
        }
        return n;
    }
    let (own_key, own_scale) = (p.index(id::KEY as usize), p.index(id::SCALE as usize));
    let scale = scale_in(song, p.on(id::FOLLOW as usize), own_key, own_scale);
    let base = scale.snap_down(key);
    let steps = scale.kind.steps;
    let class = (base % 12 + 12 - scale.root % 12) % 12;
    let start = steps.iter().position(|&s| s == class).unwrap_or(0);
    let octave = i32::from(base) - i32::from(class);
    // Pitch `d` scale steps above the base.
    let degree = |d: usize| {
        let i = start + d;
        let len = steps.len().max(1);
        octave + steps.get(i % len).copied().map_or(0, i32::from) + 12 * (i / len) as i32
    };
    let semis = |s: i32| i32::from(base) + s;
    match p.index(id::TYPE as usize) {
        0 => [0, 2, 4].iter().for_each(|&d| add(out, &mut n, degree(d))),
        1 => [0, 2, 4, 6]
            .iter()
            .for_each(|&d| add(out, &mut n, degree(d))),
        2 => [0, 2, 4, 6, 8]
            .iter()
            .for_each(|&d| add(out, &mut n, degree(d))),
        3 => [0, 1, 4].iter().for_each(|&d| add(out, &mut n, degree(d))),
        4 => [0, 3, 4].iter().for_each(|&d| add(out, &mut n, degree(d))),
        5 => [0, 7, 12].iter().for_each(|&s| add(out, &mut n, semis(s))),
        _ => [0, 12].iter().for_each(|&s| add(out, &mut n, semis(s))),
    }
    // Inversions: the lowest notes move up an octave (while they fit).
    for _ in 0..p.index(id::INVERSION as usize).min(3) {
        let Some((i, &low)) = out
            .get(..n)
            .unwrap_or_default()
            .iter()
            .enumerate()
            .min_by_key(|(_, k)| **k)
        else {
            break;
        };
        let up = low + 12;
        if up > 127 || out.get(..n).unwrap_or_default().contains(&up) {
            break;
        }
        if let Some(k) = out.get_mut(i) {
            *k = up;
        }
    }
    n
}

impl MidiEffect for Chord {
    fn params(&self) -> &[ParamInfo] {
        self.p.params()
    }

    fn set_param(&mut self, id: ParamId, value: f32) {
        self.p.set(id, value);
    }

    fn prepare(&mut self, _sample_rate: f32) {}

    fn process(&mut self, ctx: &ProcessContext, _: Clock, input: &[Event], out: &mut EventBuf) {
        let Self { p, keys, ledger } = self;
        let added = p.get(id::VELOCITY as usize) / 100.0;
        map_notes(input, out, keys, ledger, |key, vel, notes| {
            let mut chord = [0u8; MAX_MAPPED];
            let n = chord_of(p, ctx.key, key, &mut chord);
            for (i, (slot, &k)) in notes.iter_mut().zip(chord.iter()).take(n).enumerate() {
                *slot = (k, if i == 0 { vel } else { vel * added });
            }
            n
        });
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
