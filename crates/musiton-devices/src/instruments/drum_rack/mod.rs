//! Drum rack: 16 pads on keys 36–51 (C2–D#3, General MIDI layout). Each pad plays a
//! synthesized drum sound or its own sample, with level, pan, tune, decay and a choke
//! group: hitting a pad cuts the other pads of its group (a closed hat stops the open one).

mod kits;
mod params;
mod pieces;

use std::sync::Arc;

use musiton_core::audio::AudioData;
use musiton_core::ids::ParamId;
use musiton_core::params::ParamInfo;
use musiton_dsp::osc::Noise;
use musiton_engine::node::{AudioIo, AudioNode, Event, EventKind, ProcessContext};

use crate::controllers::Controllers;
use crate::voices::{split_block, Params};

pub use kits::PRESETS;
pub use params::{id, kit, sound, Pad, CHOKES, COUNT, FIRST_KEY, INIT, PADS, PARAMS, SOUNDS};
use pieces::{Inputs, Voice};

/// Output headroom.
const HEADROOM: f32 = 0.5;
/// Voices per pad: the sounding hit and up to two fading out (fast rolls).
const PER_PAD: usize = 3;
/// Fade of a choked hit (seconds).
const CHOKE_FADE: f32 = 0.005;

/// The drum rack node (no inputs, stereo out).
#[derive(Debug)]
pub struct DrumRack {
    p: Params<COUNT>,
    controllers: Controllers,
    sample_rate: f32,
    noise: Noise,
    voices: [Voice; PADS * PER_PAD],
    /// The sample of each pad (key − 36).
    samples: [Option<Arc<AudioData>>; PADS],
    serial: u64,
}

impl DrumRack {
    /// A rack with the pad samples `samples` (key, audio); keys outside the pads are
    /// ignored.
    pub fn new(samples: &[(u8, Arc<AudioData>)]) -> Self {
        let mut pads: [Option<Arc<AudioData>>; PADS] = Default::default();
        for (key, audio) in samples {
            if let Some(slot) = pad_of(*key).and_then(|p| pads.get_mut(p)) {
                *slot = Some(audio.clone());
            }
        }
        Self {
            p: Params::new(&PARAMS),
            controllers: Controllers::default(),
            sample_rate: 48_000.0,
            noise: Noise::default(),
            voices: std::array::from_fn(|_| Voice::default()),
            samples: pads,
            serial: 0,
        }
    }

    fn note_on(&mut self, key: u8, vel: f32) {
        let Some(pad) = pad_of(key) else {
            return;
        };
        let snd = self.p.index(id::pad(pad, id::SOUND));
        let group = self.p.index(id::pad(pad, id::CHOKE));
        let group = u8::try_from(group).unwrap_or(0);
        if group > 0 {
            for v in self
                .voices
                .iter_mut()
                .filter(|v| v.is_on() && v.group == group && v.pad != pad)
            {
                v.choke();
            }
        }
        let snd = u8::try_from(snd).unwrap_or(0);
        let sample = self.samples.get(pad).and_then(Option::as_ref);
        if !pieces::playable_sound(snd, sample) {
            return;
        }
        let ratio = (self.p.target(id::pad(pad, id::TUNE)) / 12.0).exp2();
        let base = pad * PER_PAD;
        let Some(slots) = self.voices.get_mut(base..base + PER_PAD) else {
            return;
        };
        // The pad's earlier hit fades out; the new one takes the free (or older) slot.
        for v in slots.iter_mut().filter(|v| v.is_on()) {
            v.choke();
        }
        let Some(slot) = slots.iter_mut().min_by_key(|v| (v.is_on(), v.serial)) else {
            return;
        };
        self.serial += 1;
        slot.trigger(
            pad,
            group,
            self.serial,
            snd,
            vel,
            ratio,
            self.sample_rate,
            sample,
        );
    }

    fn render(&mut self, io: &mut AudioIo, from: usize, to: usize) {
        let gain = self.controllers.gain();
        let sr = self.sample_rate;
        let fade_step = 1.0 / (CHOKE_FADE * sr);
        for i in from..to {
            self.p.tick();
            let noise = self.noise.next_sample();
            let (mut l, mut r) = (0.0, 0.0);
            for v in self.voices.iter_mut().filter(|v| v.is_on()) {
                let pad = v.pad;
                let p = &self.p;
                let x = Inputs {
                    noise,
                    ratio: (p.get(id::pad(pad, id::TUNE)) / 12.0).exp2(),
                    decay: p.get(id::pad(pad, id::DECAY)),
                    sr,
                    fade_step,
                };
                let sample = self.samples.get(pad).and_then(|s| s.as_deref());
                let (a, b) = v.next(&x, sample);
                let level = p.get(id::pad(pad, id::LEVEL));
                let pan = p.get(id::pad(pad, id::PAN));
                l += a * level * (1.0 - pan.max(0.0));
                r += b * level * (1.0 + pan.min(0.0));
            }
            let k = HEADROOM * self.p.get(id::VOLUME) * gain;
            for (ch, y) in [l, r].into_iter().enumerate() {
                if let Some(o) = io.output(ch).get_mut(i) {
                    *o = y * k;
                }
            }
        }
    }
}

/// Pad index of `key`.
pub fn pad_of(key: u8) -> Option<usize> {
    let pad = usize::from(key.checked_sub(FIRST_KEY)?);
    (pad < PADS).then_some(pad)
}

impl AudioNode for DrumRack {
    fn num_inputs(&self) -> usize {
        0
    }

    fn num_outputs(&self) -> usize {
        2
    }

    fn prepare(&mut self, sample_rate: f32, _max_block: usize) {
        self.sample_rate = sample_rate;
        self.p.prepare(sample_rate);
    }

    fn process(&mut self, _ctx: &ProcessContext, io: &mut AudioIo, events: &[Event]) {
        let n = io.frames();
        split_block(
            self,
            n,
            events,
            |s, a, b| s.render(io, a, b),
            |s, e| match *e {
                EventKind::NoteOn { key, vel, .. } => s.note_on(key, vel),
                EventKind::Param { id, val } => s.p.set(id, val),
                EventKind::Cc { cc, val, .. } => {
                    s.controllers.set(cc, val);
                }
                // Pads are one-shots: releasing a key changes nothing.
                EventKind::NoteOff { .. } | EventKind::AllNotesOff => {}
            },
        );
    }

    fn reset(&mut self) {
        for v in &mut self.voices {
            *v = Voice::default();
        }
        self.noise = Noise::default();
        self.controllers = Controllers::default();
        self.serial = 0;
    }

    fn params(&self) -> &[ParamInfo] {
        &PARAMS
    }

    fn set_param(&mut self, id: ParamId, value: f32) {
        self.p.set(id, value);
    }
}

#[cfg(test)]
mod tests;
