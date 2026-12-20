//! Morph synth: two complete wavetable sounds, A and B, and a Morph knob that blends
//! between them. Continuous settings glide (in knob space, so cutoff and times morph
//! musically); the table and the unison count switch at the middle, the table with a
//! short crossfade inside the wavetable engine. The sound itself is the wavetable synth.

use musiton_core::ids::ParamId;
use musiton_core::params::{ParamInfo, ParamKind};
use musiton_engine::midi_fx::EventBuf;
use musiton_engine::node::{AudioIo, AudioNode, Event, EventKind, ProcessContext};

use crate::wavetable::{self, Wavetable};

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
    out[id::MORPH as usize] = ParamInfo::new(id::MORPH, "Morph", 0.0, 1.0, 0.0);
    out[id::VOLUME as usize] = ParamInfo::new(id::VOLUME, "Volume", 0.0, 1.0, 1.0);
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
    buf: EventBuf,
}

impl Default for Morph {
    fn default() -> Self {
        let values = PARAMS.map(|p| p.default);
        let mut m = Self {
            inner: Wavetable::default(),
            values,
            sent: wavetable::PARAMS.map(|p| p.default),
            buf: EventBuf::default(),
        };
        m.send_changed(None, 0..LAYER);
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

    /// Gives the inner synth every changed setting in `range`: as events at `offset` when
    /// given (inside a block), else directly.
    fn send_changed(&mut self, offset: Option<u32>, range: std::ops::Range<usize>) {
        for inner in range {
            let v = blend(&self.values, inner);
            let Some(sent) = self.sent.get_mut(inner) else {
                continue;
            };
            if *sent == v {
                continue;
            }
            *sent = v;
            let pid = ParamId(inner as u64);
            match offset {
                Some(o) => {
                    self.buf.push_at(o, EventKind::Param { id: pid, val: v });
                }
                None => self.inner.set_param(pid, v),
            }
        }
    }
}

impl AudioNode for Morph {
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
        if !events
            .iter()
            .any(|e| matches!(e.kind, EventKind::Param { .. }))
        {
            self.inner.process(ctx, io, events);
            return;
        }
        // Layer and Morph changes become the inner synth's own changes at the same offset.
        self.buf.clear();
        for e in events {
            match e.kind {
                EventKind::Param { id, val } => {
                    if let Some(range) = self.store(id.0, val) {
                        self.send_changed(Some(e.offset), range);
                    }
                }
                _ => {
                    self.buf.push(*e);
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
            self.send_changed(None, range);
        }
    }
}

/// Factory presets: (name, values); each sets its own Morph.
pub const PRESETS: &[(&str, &[(u64, f32)])] = &[("Init", &[])];

#[cfg(test)]
mod tests;
