//! Bit crusher: a lower sample rate (sample and hold) and fewer bits (rounding), as in old
//! consoles and samplers. The aliasing is the effect, so nothing here removes it.

use musiton_core::ids::ParamId;
use musiton_core::params::ParamInfo;
use musiton_dsp::osc::Noise;
use musiton_engine::node::{AudioIo, AudioNode, Event, ProcessContext};

use super::tone::{HighCut, Level};
use crate::voices::Params;

/// Input below this level (−120 dB) counts as silence.
const SILENCE: f32 = 1e-6;
/// After this much silence the hold starts afresh with the next sound (seconds). Long
/// before the effect may sleep (see `FxSlot`), so waking up sounds the same every time.
const RESTART_SECS: f32 = 0.1;
/// Cross-fade to a new "Bits" value. (Gliding there instead would pass through coarse
/// settings in between that are much louder than both ends.)
const BITS_FADE_SECS: f32 = 0.005;

/// Parameter ids.
#[allow(missing_docs)]
pub mod id {
    pub const BITS: u64 = 0;
    pub const RATE: u64 = 1;
    pub const JITTER: u64 = 2;
    pub const DRIVE: u64 = 3;
    pub const TONE: u64 = 4;
    pub const OUTPUT: u64 = 5;
    pub const MIX: u64 = 6;
}

/// Parameters.
pub const PARAMS: [ParamInfo; 7] = [
    ParamInfo::new(id::BITS, "Bits", 1.0, 16.0, 8.0),
    ParamInfo::new(id::RATE, "Rate", 500.0, 48_000.0, 12_000.0)
        .log()
        .unit("Hz"),
    ParamInfo::new(id::JITTER, "Jitter", 0.0, 1.0, 0.0),
    ParamInfo::new(id::DRIVE, "Drive", 0.0, 24.0, 0.0).unit("dB"),
    ParamInfo::new(id::TONE, "Tone", 500.0, 20_000.0, 20_000.0)
        .log()
        .unit("Hz"),
    ParamInfo::new(id::OUTPUT, "Output", -24.0, 6.0, 0.0).unit("dB"),
    ParamInfo::new(id::MIX, "Mix", 0.0, 1.0, 1.0),
];

/// Factory presets.
pub const PRESETS: super::presets::Presets = &[
    ("8-bit console", &[(id::BITS, 8.0), (id::RATE, 11_025.0)]),
    (
        "12-bit sampler",
        &[
            (id::BITS, 12.0),
            (id::RATE, 26_000.0),
            (id::DRIVE, 3.0),
            (id::TONE, 12_000.0),
            (id::OUTPUT, -3.0),
        ],
    ),
    (
        "Old handheld",
        &[(id::BITS, 6.0), (id::RATE, 8_000.0), (id::TONE, 3_400.0)],
    ),
    (
        "Crushed drums",
        &[
            (id::BITS, 6.0),
            (id::RATE, 14_000.0),
            (id::DRIVE, 6.0),
            (id::OUTPUT, -5.0),
            (id::MIX, 0.5),
        ],
    ),
    (
        "Phonk grit",
        &[
            (id::BITS, 8.0),
            (id::RATE, 16000.0),
            (id::DRIVE, 10.0),
            (id::TONE, 9000.0),
            (id::OUTPUT, -8.0),
            (id::MIX, 0.7),
        ],
    ),
    (
        "Broken chip",
        &[
            (id::BITS, 5.0),
            (id::RATE, 6_000.0),
            (id::JITTER, 0.6),
            (id::TONE, 5_000.0),
            (id::MIX, 0.8),
        ],
    ),
    (
        "Robot",
        &[
            (id::BITS, 4.0),
            (id::RATE, 4000.0),
            (id::DRIVE, 6.0),
            (id::OUTPUT, -6.0),
        ],
    ),
    // Only the ringing of a low sample rate, for hats and percussion.
    (
        "Metal tops",
        &[(id::BITS, 16.0), (id::RATE, 7000.0), (id::MIX, 0.5)],
    ),
    (
        "Hyper smash",
        &[
            (id::BITS, 5.0),
            (id::RATE, 20000.0),
            (id::DRIVE, 9.0),
            (id::TONE, 14000.0),
            (id::OUTPUT, -8.0),
        ],
    ),
];

/// Rounds to a number of bits; a new number fades in.
#[derive(Debug)]
struct Bits {
    /// The "Bits" value being faded to.
    bits: f32,
    /// Steps per polarity before and after the change.
    steps: [f32; 2],
    /// Position of the cross-fade (1 = done).
    fade: f32,
}

impl Bits {
    fn new(bits: f32) -> Self {
        Self {
            bits,
            steps: [(bits - 1.0).exp2(); 2],
            fade: 1.0,
        }
    }

    /// Moves the fade on by `step` and starts the next one if the knob moved.
    #[inline]
    fn tick(&mut self, bits: f32, step: f32) {
        if self.fade < 1.0 {
            self.fade = (self.fade + step).min(1.0);
        } else if bits != self.bits {
            self.bits = bits;
            self.steps = [self.steps[1], (bits - 1.0).exp2()];
            self.fade = 0.0;
        }
    }

    /// `x` on the nearest step, so silence stays at exactly 0.
    #[inline]
    fn round(&self, x: f32) -> f32 {
        let [from, to] = self.steps.map(|s| ((x * s).round() / s).clamp(-1.0, 1.0));
        if self.fade < 1.0 {
            from + (to - from) * self.fade
        } else {
            to
        }
    }
}

/// The bit crusher effect.
#[derive(Debug)]
pub struct BitCrusher {
    p: Params<7>,
    sample_rate: f32,
    /// Hold position: a new sample is taken when it reaches the current hold length.
    phase: f32,
    /// The held input (after the drive, before rounding).
    held: [f32; 2],
    jitter: Noise,
    /// Random part (−1..1) of the current hold length.
    wobble: f32,
    /// Samples of silent input so far.
    quiet: usize,
    /// [`RESTART_SECS`] in samples.
    restart: usize,
    drive: Level,
    output: Level,
    bits: Bits,
    tone: HighCut,
}

impl Default for BitCrusher {
    fn default() -> Self {
        Self {
            p: Params::new(&PARAMS),
            sample_rate: 48_000.0,
            phase: 1.0,
            held: [0.0; 2],
            jitter: Noise::default(),
            wobble: 0.0,
            quiet: 0,
            restart: 4_800,
            drive: Level::default(),
            output: Level::default(),
            bits: Bits::new(8.0),
            tone: HighCut::default(),
        }
    }
}

impl BitCrusher {
    /// The next input is taken at once and the random hold lengths start over.
    fn restart(&mut self) {
        self.phase = 1.0;
        self.held = [0.0; 2];
        self.jitter = Noise::default();
        self.wobble = 0.0;
        self.tone.reset();
    }
}

impl AudioNode for BitCrusher {
    fn sleeps_in_silence(&self) -> bool {
        true
    }

    fn num_inputs(&self) -> usize {
        2
    }

    fn num_outputs(&self) -> usize {
        2
    }

    fn prepare(&mut self, sample_rate: f32, _max_block: usize) {
        self.sample_rate = sample_rate;
        self.p.prepare(sample_rate);
        self.bits = Bits::new(self.p.target(id::BITS));
        self.tone = HighCut::default();
        self.restart = (RESTART_SECS * sample_rate) as usize;
        self.reset();
    }

    fn process(&mut self, _ctx: &ProcessContext, io: &mut AudioIo, _events: &[Event]) {
        let bits_step = 1.0 / (BITS_FADE_SECS * self.sample_rate);
        for i in 0..io.frames() {
            self.p.tick();
            let x = [0, 1].map(|ch| io.input(ch).get(i).copied().unwrap_or(0.0));
            if x[0].abs().max(x[1].abs()) >= SILENCE {
                self.quiet = 0;
            } else if self.quiet < self.restart {
                self.quiet += 1;
            }
            let drive = self.drive.at(self.p.get(id::DRIVE));
            self.bits.tick(self.p.target(id::BITS), bits_step);
            if self.quiet >= self.restart {
                self.restart();
            } else {
                let length = 1.0 + 0.9 * self.p.get(id::JITTER) * self.wobble;
                if self.phase >= length {
                    self.phase = (self.phase - length).min(1.0);
                    self.wobble = self.jitter.next_sample();
                    // Like a real converter it cannot go above full scale.
                    self.held = x.map(|v| (v * drive).clamp(-1.0, 1.0));
                }
                self.phase += (self.p.get(id::RATE) / self.sample_rate).min(1.0);
            }
            self.tone.set(self.p.get(id::TONE), self.sample_rate);
            let mix = self.p.get(id::MIX);
            let wet = mix * self.output.at(self.p.get(id::OUTPUT));
            for ch in 0..2 {
                let y = self.tone.process(ch, self.bits.round(self.held[ch]));
                if let Some(o) = io.output(ch).get_mut(i) {
                    *o = x[ch] * (1.0 - mix) + y * wet;
                }
            }
        }
    }

    fn reset(&mut self) {
        // As after a long silence, so the first sound comes out like every later one.
        self.quiet = self.restart;
        self.restart();
    }

    fn params(&self) -> &[ParamInfo] {
        &PARAMS
    }

    fn set_param(&mut self, id: ParamId, value: f32) {
        self.p.set(id, value);
    }
}
