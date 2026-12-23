//! Morph synth: two complete wavetable sounds, A and B, and a Morph knob that blends
//! between them. Continuous settings glide (in knob space, so cutoff and times morph
//! musically); the table and the unison count switch at the middle, the table with a
//! short crossfade inside the wavetable engine. The sound itself is the wavetable synth.

use musiton_core::ids::ParamId;
use musiton_core::params::{ParamInfo, ParamKind};
use musiton_engine::midi_fx::{EventBuf, NOTE_OFF_RESERVE};
use musiton_engine::node::{AudioIo, AudioNode, Event, EventKind, ProcessContext};

use crate::wavetable::{self, id as wt, Wavetable};

/// Settings per layer (the wavetable synth's parameters; its Volume is the layer's Level).
pub const LAYER: usize = 23;

/// Parameter ids: A = wavetable id, B = wavetable id + 23. Stored in songs: never change.
#[allow(missing_docs)]
pub mod id {
    use super::LAYER;
    pub const MORPH: u64 = 2 * LAYER as u64;
    pub const VOLUME: u64 = MORPH + 1;

    /// Id of wavetable parameter `inner` in layer A.
    pub const fn a(inner: u64) -> u64 {
        inner
    }

    /// Id of wavetable parameter `inner` in layer B.
    pub const fn b(inner: u64) -> u64 {
        inner + LAYER as u64
    }
}

/// Number of parameters.
pub const COUNT: usize = 2 * LAYER + 2;

macro_rules! layer_names {
    ($prefix:literal) => {
        [
            concat!($prefix, " Table"),
            concat!($prefix, " Position"),
            concat!($prefix, " Env to position"),
            concat!($prefix, " LFO to position"),
            concat!($prefix, " LFO rate"),
            concat!($prefix, " Unison"),
            concat!($prefix, " Unison detune"),
            concat!($prefix, " Unison width"),
            concat!($prefix, " Sub"),
            concat!($prefix, " Cutoff"),
            concat!($prefix, " Resonance"),
            concat!($prefix, " Filter env"),
            concat!($prefix, " Attack"),
            concat!($prefix, " Decay"),
            concat!($prefix, " Sustain"),
            concat!($prefix, " Release"),
            concat!($prefix, " Mod attack"),
            concat!($prefix, " Mod decay"),
            concat!($prefix, " Mod sustain"),
            concat!($prefix, " Mod release"),
            concat!($prefix, " Level"),
            concat!($prefix, " Velocity"),
            concat!($prefix, " Analog drift"),
        ]
    };
}

const NAMES: [[&str; LAYER]; 2] = [layer_names!("A"), layer_names!("B")];

/// All parameters (index = id): layer A, layer B, Morph, Volume.
pub const PARAMS: [ParamInfo; COUNT] = {
    let mut out = [ParamInfo::new(0, "", 0.0, 1.0, 0.0); COUNT];
    let mut layer = 0;
    while layer < 2 {
        let mut i = 0;
        while i < LAYER {
            let base = wavetable::PARAMS[i];
            let id = (layer * LAYER + i) as u64;
            out[layer * LAYER + i] = ParamInfo {
                id: ParamId(id),
                name: NAMES[layer][i],
                ..base
            };
            i += 1;
        }
        layer += 1;
    }
    out[id::MORPH as usize] = ParamInfo::new(id::MORPH, "Morph", 0.0, 1.0, 0.0).group("A/B");
    out[id::VOLUME as usize] = ParamInfo::new(id::VOLUME, "Volume", 0.0, 1.0, 1.0).group("A/B");
    out
};

/// The inner wavetable value of setting `inner` for the layer values `values`.
fn blend(values: &[f32; COUNT], inner: usize) -> f32 {
    let get = |i: usize| values.get(i).copied().unwrap_or(0.0);
    let (a, b) = (get(inner), get(inner + LAYER));
    let m = get(id::MORPH as usize);
    let v = match wavetable::PARAMS.get(inner) {
        // Exactly A or B at the ends (the knob-space round trip could change a bit).
        _ if m <= 0.0 => a,
        _ if m >= 1.0 => b,
        Some(info) if matches!(info.kind, ParamKind::Linear | ParamKind::Log) => {
            let (x, y) = (info.to_normalized(a), info.to_normalized(b));
            info.from_normalized(x + (y - x) * m)
        }
        // Steps (table, unison): A below the middle, B from it.
        _ if m < 0.5 => a,
        _ => b,
    };
    if inner == wavetable::id::VOLUME as usize {
        v * get(id::VOLUME as usize)
    } else {
        v
    }
}

/// The morph synth node (no inputs, stereo out).
#[derive(Debug)]
pub struct Morph {
    inner: Wavetable,
    values: [f32; COUNT],
    /// What the inner synth was last given.
    sent: [f32; LAYER],
    /// Inner settings (bit = index) that did not fit into a block's events: sent again
    /// at the start of the next block.
    pending: u32,
    buf: EventBuf,
}

impl Default for Morph {
    fn default() -> Self {
        let values = PARAMS.map(|p| p.default);
        let mut m = Self {
            inner: Wavetable::default(),
            values,
            sent: wavetable::PARAMS.map(|p| p.default),
            pending: 0,
            buf: EventBuf::default(),
        };
        m.apply_changed(0..LAYER);
        m
    }
}

impl Morph {
    /// Stores `value` for `id`; returns which inner settings it touches (all for Morph
    /// and Volume).
    fn store(&mut self, id: u64, value: f32) -> Option<std::ops::Range<usize>> {
        let i = usize::try_from(id).ok()?;
        let info = PARAMS.get(i)?;
        *self.values.get_mut(i)? = info.clamp(value);
        Some(if i < 2 * LAYER {
            let inner = i % LAYER;
            inner..inner + 1
        } else if id == id::VOLUME {
            let v = wavetable::id::VOLUME as usize;
            v..v + 1
        } else {
            0..LAYER
        })
    }

    /// Gives the inner synth every changed setting in `range` directly.
    fn apply_changed(&mut self, range: std::ops::Range<usize>) {
        for inner in range {
            let v = blend(&self.values, inner);
            if let Some(sent) = self.sent.get_mut(inner) {
                if *sent != v {
                    self.inner.set_param(ParamId(inner as u64), v);
                    *sent = v;
                }
            }
        }
    }

    /// Queues every changed setting in `range` as the inner synth's event at `offset`,
    /// keeping `keep` slots of the buffer free (for the block's notes). A setting that
    /// does not fit is marked pending and sent at the start of the next block.
    fn queue_changed(&mut self, offset: u32, keep: usize, range: std::ops::Range<usize>) {
        for inner in range {
            let v = blend(&self.values, inner);
            let Some(sent) = self.sent.get_mut(inner) else {
                continue;
            };
            let bit = 1_u32.checked_shl(inner as u32).unwrap_or(0);
            if *sent == v {
                self.pending &= !bit;
                continue;
            }
            let kind = EventKind::Param {
                id: ParamId(inner as u64),
                val: v,
            };
            if self.buf.free() > keep && self.buf.push_at(offset, kind) {
                *sent = v;
                self.pending &= !bit;
            } else {
                self.pending |= bit;
            }
        }
    }
}

impl AudioNode for Morph {
    fn is_idle(&self) -> bool {
        self.pending == 0 && self.inner.is_idle()
    }

    fn skip(&mut self, ctx: &ProcessContext) {
        self.inner.skip(ctx);
    }

    fn num_inputs(&self) -> usize {
        0
    }

    fn num_outputs(&self) -> usize {
        2
    }

    fn prepare(&mut self, sample_rate: f32, max_block: usize) {
        self.inner.prepare(sample_rate, max_block);
    }

    fn process(&mut self, ctx: &ProcessContext, io: &mut AudioIo, events: &[Event]) {
        let is_param = |e: &Event| matches!(e.kind, EventKind::Param { .. });
        if self.pending == 0 && !events.iter().any(is_param) {
            self.inner.process(ctx, io, events);
            return;
        }
        // Layer and Morph changes become the inner synth's own changes at the same
        // offset. The block's notes always fit: settings leave room for them (and for
        // the note-offs a full buffer keeps free); one that does not fit waits a block.
        self.buf.clear();
        let mut notes = events.iter().filter(|e| !is_param(e)).count();
        if self.pending != 0 {
            self.queue_changed(0, notes + NOTE_OFF_RESERVE, 0..LAYER);
        }
        for e in events {
            match e.kind {
                EventKind::Param { id, val } => {
                    if let Some(range) = self.store(id.0, val) {
                        self.queue_changed(e.offset, notes + NOTE_OFF_RESERVE, range);
                    }
                }
                _ => {
                    self.buf.push(*e);
                    notes = notes.saturating_sub(1);
                }
            }
        }
        self.inner.process(ctx, io, self.buf.as_slice());
    }

    fn reset(&mut self) {
        self.inner.reset();
    }

    fn params(&self) -> &[ParamInfo] {
        &PARAMS
    }

    fn set_param(&mut self, id: ParamId, value: f32) {
        if let Some(range) = self.store(id.0, value) {
            self.apply_changed(range);
        }
    }
}

/// Factory presets: (name, values); each sets its own Morph. Unison is the same in A and
/// B (it switches at the middle without a fade).
pub const PRESETS: &[(&str, &[(u64, f32)])] = &[
    ("Init", &[]),
    (
        // A: slow detuned saw pad. B: the same saws as a filter-enveloped pluck.
        "Pad to pluck",
        &[
            (id::a(wt::POSITION), 0.67),
            (id::a(wt::UNISON), 3.0),
            (id::a(wt::DETUNE), 14.0),
            (id::a(wt::WIDTH), 0.9),
            (id::a(wt::CUTOFF), 3_000.0),
            (id::a(wt::AMP_A), 0.8),
            (id::a(wt::AMP_S), 1.0),
            (id::a(wt::AMP_R), 1.5),
            (id::b(wt::POSITION), 0.6),
            (id::b(wt::UNISON), 3.0),
            (id::b(wt::DETUNE), 14.0),
            (id::b(wt::WIDTH), 0.9),
            (id::b(wt::CUTOFF), 800.0),
            (id::b(wt::FILTER_ENV), 0.8),
            (id::b(wt::MOD_D), 0.3),
            (id::b(wt::AMP_D), 0.5),
            (id::b(wt::AMP_S), 0.0),
            (id::b(wt::AMP_R), 0.3),
            (id::MORPH, 0.3),
        ],
    ),
    (
        // A: round triangle bass with sub, filter closed. B: open, resonant saw bass.
        "Dark to bright bass",
        &[
            (id::a(wt::POSITION), 0.33),
            (id::a(wt::SUB), 0.6),
            (id::a(wt::CUTOFF), 300.0),
            (id::a(wt::AMP_S), 1.0),
            (id::a(wt::AMP_R), 0.1),
            (id::a(wt::DRIFT), 0.1),
            (id::a(wt::VOLUME), 0.62),
            (id::b(wt::POSITION), 0.67),
            (id::b(wt::SUB), 0.4),
            (id::b(wt::CUTOFF), 3_000.0),
            (id::b(wt::RESONANCE), 0.3),
            (id::b(wt::FILTER_ENV), 0.3),
            (id::b(wt::MOD_D), 0.25),
            (id::b(wt::AMP_S), 1.0),
            (id::b(wt::AMP_R), 0.1),
            (id::b(wt::DRIFT), 0.1),
            (id::b(wt::VOLUME), 0.55),
            (id::MORPH, 0.25),
        ],
    ),
    (
        // Both on the vocal table: A sings "a" opening to "e", B "o" closing to "u".
        "Vowel morph lead",
        &[
            (id::a(wt::TABLE), 2.0),
            (id::a(wt::POSITION), 0.0),
            (id::a(wt::POS_ENV), 0.25),
            (id::a(wt::MOD_D), 0.6),
            (id::a(wt::UNISON), 2.0),
            (id::a(wt::DETUNE), 8.0),
            (id::a(wt::SUB), 0.25),
            (id::a(wt::VOLUME), 1.0),
            (id::b(wt::TABLE), 2.0),
            (id::b(wt::POSITION), 0.75),
            (id::b(wt::POS_ENV), 0.25),
            (id::b(wt::MOD_D), 0.6),
            (id::b(wt::UNISON), 2.0),
            (id::b(wt::DETUNE), 8.0),
            (id::b(wt::SUB), 0.25),
            (id::b(wt::VOLUME), 1.0),
            (id::MORPH, 0.5),
        ],
    ),
    (
        // A: sustained drawbar organ. B: a bright glass chime on the same table that
        // decays and darkens.
        "Organ to glass",
        &[
            (id::a(wt::TABLE), 3.0),
            (id::a(wt::POSITION), 0.3),
            (id::a(wt::AMP_S), 1.0),
            (id::a(wt::AMP_R), 0.15),
            (id::b(wt::TABLE), 3.0),
            (id::b(wt::POSITION), 0.75),
            (id::b(wt::POS_ENV), -0.6),
            (id::b(wt::MOD_D), 0.8),
            (id::b(wt::AMP_D), 2.0),
            (id::b(wt::AMP_S), 0.2),
            (id::b(wt::AMP_R), 1.0),
            (id::b(wt::VOLUME), 1.0),
            (id::MORPH, 0.0),
        ],
    ),
    (
        // A: narrow, mellow triangle pad. B: wide, bright, slowly moving saw pad.
        "Soft to wide pad",
        &[
            (id::a(wt::POSITION), 0.33),
            (id::a(wt::UNISON), 5.0),
            (id::a(wt::DETUNE), 4.0),
            (id::a(wt::WIDTH), 0.1),
            (id::a(wt::CUTOFF), 2_500.0),
            (id::a(wt::AMP_A), 1.0),
            (id::a(wt::AMP_S), 1.0),
            (id::a(wt::AMP_R), 2.0),
            (id::a(wt::VOLUME), 0.6),
            (id::b(wt::POSITION), 0.67),
            (id::b(wt::POS_LFO), 0.2),
            (id::b(wt::LFO_RATE), 0.2),
            (id::b(wt::UNISON), 5.0),
            (id::b(wt::DETUNE), 25.0),
            (id::b(wt::WIDTH), 1.0),
            (id::b(wt::CUTOFF), 7_000.0),
            (id::b(wt::AMP_A), 1.0),
            (id::b(wt::AMP_S), 1.0),
            (id::b(wt::AMP_R), 2.0),
            (id::b(wt::VOLUME), 0.75),
            (id::MORPH, 0.4),
        ],
    ),
    (
        // A: hollow square bass. B: wobbling digital growl with resonance.
        "Pulse to growl",
        &[
            (id::a(wt::TABLE), 1.0),
            (id::a(wt::POSITION), 0.1),
            (id::a(wt::SUB), 0.5),
            (id::a(wt::CUTOFF), 1_500.0),
            (id::a(wt::AMP_S), 1.0),
            (id::a(wt::AMP_R), 0.08),
            (id::b(wt::TABLE), 4.0),
            (id::b(wt::POSITION), 0.3),
            (id::b(wt::POS_LFO), 0.6),
            (id::b(wt::LFO_RATE), 4.0),
            (id::b(wt::SUB), 0.6),
            (id::b(wt::CUTOFF), 2_500.0),
            (id::b(wt::RESONANCE), 0.35),
            (id::b(wt::AMP_S), 1.0),
            (id::b(wt::AMP_R), 0.08),
            (id::MORPH, 0.0),
        ],
    ),
    (
        // A: thin, nasal 32 % pulse. B: fat, wide detuned saw with sub.
        "Thin to fat lead",
        &[
            (id::a(wt::TABLE), 1.0),
            (id::a(wt::POSITION), 0.4),
            (id::a(wt::VOLUME), 1.0),
            (id::a(wt::UNISON), 3.0),
            (id::a(wt::DETUNE), 5.0),
            (id::a(wt::WIDTH), 0.3),
            (id::b(wt::POSITION), 0.67),
            (id::b(wt::UNISON), 3.0),
            (id::b(wt::DETUNE), 30.0),
            (id::b(wt::WIDTH), 0.9),
            (id::b(wt::SUB), 0.3),
            (id::b(wt::CUTOFF), 9_000.0),
            (id::b(wt::VOLUME), 0.6),
            (id::MORPH, 0.0),
        ],
    ),
];

#[cfg(test)]
mod tests;
