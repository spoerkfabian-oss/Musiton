//! Mallet instruments by modal synthesis: a mallet strike (a short half-sine pulse, shorter
//! for a harder mallet) rings a bank of tuned two-pole resonators, one per mode of the
//! struck bar, bell or tine. Each material has its own mode ratios, levels and decays.

use musiton_core::ids::ParamId;
use musiton_core::params::ParamInfo;
use musiton_dsp::osc::{sin_turns, Noise};
use musiton_engine::node::{AudioIo, AudioNode, Event, ProcessContext};

use crate::shade::Shade;
use crate::voices::{handle_event, note_hz, split_block, Params, Tune, Voice, Voices};

/// Number of voices.
const VOICES: usize = 24;
/// Most modes per voice.
const MODES: usize = 6;
/// Output headroom.
const HEADROOM: f32 = 0.18;

const MATERIALS: &[&str] = &[
    "Marimba",
    "Vibraphone",
    "Xylophone",
    "Glockenspiel",
    "Tubular bells",
    "Kalimba",
];

/// One material: (frequency ratio, level, decay factor) per mode, the fundamental's decay
/// time in seconds at middle C, and the mallet noise level.
struct Material {
    modes: &'static [(f32, f32, f32)],
    decay: f32,
    noise: f32,
}

const MATERIAL: [Material; 6] = [
    // Marimba: bars tuned so the second mode is two octaves up, the third a further 10:1.
    Material {
        modes: &[
            (1.0, 1.0, 1.0),
            (3.99, 0.35, 0.35),
            (9.95, 0.12, 0.15),
            (15.6, 0.04, 0.08),
        ],
        decay: 1.4,
        noise: 0.08,
    },
    // Vibraphone: aluminium bars, long ring, 4:1 and 10:1 overtones.
    Material {
        modes: &[(1.0, 1.0, 1.0), (4.0, 0.25, 0.4), (10.0, 0.08, 0.2)],
        decay: 5.0,
        noise: 0.04,
    },
    // Xylophone: tuned to the twelfth (3:1), short and woody.
    Material {
        modes: &[
            (1.0, 1.0, 1.0),
            (3.0, 0.5, 0.5),
            (6.0, 0.15, 0.3),
            (9.9, 0.1, 0.2),
        ],
        decay: 0.5,
        noise: 0.15,
    },
    // Glockenspiel: steel bars, inharmonic free-bar overtones.
    Material {
        modes: &[
            (1.0, 1.0, 1.0),
            (2.76, 0.5, 0.6),
            (5.40, 0.25, 0.4),
            (8.93, 0.12, 0.3),
        ],
        decay: 3.5,
        noise: 0.05,
    },
    // Tubular bells: the strong partials of a chime, long and shimmering.
    Material {
        modes: &[
            (1.0, 0.7, 1.0),
            (2.0, 0.9, 0.9),
            (2.76, 0.6, 0.8),
            (3.95, 0.5, 0.6),
            (5.40, 0.3, 0.5),
            (6.80, 0.2, 0.4),
        ],
        decay: 7.0,
        noise: 0.03,
    },
    // Kalimba: a plucked steel tine with a bright, quickly dying overtone.
    Material {
        modes: &[(1.0, 1.0, 1.0), (5.8, 0.3, 0.12), (15.0, 0.1, 0.05)],
        decay: 2.2,
        noise: 0.06,
    },
];

/// Parameter ids.
#[allow(missing_docs)]
pub mod id {
    pub const MATERIAL: u64 = 0;
    pub const HARDNESS: u64 = 1;
    pub const DECAY: u64 = 2;
    pub const BRIGHTNESS: u64 = 3;
    pub const DAMPER: u64 = 4;
    pub const TREMOLO: u64 = 5;
    pub const TREMOLO_RATE: u64 = 6;
    pub const WIDTH: u64 = 7;
    pub const VELOCITY: u64 = 8;
    pub const VOLUME: u64 = 9;
}

/// The titled boxes the knobs are drawn in.
const GROUPS: &[(&str, &[u64])] = &[
    ("Sound", &[id::MATERIAL, id::HARDNESS, id::BRIGHTNESS]),
    ("Envelope", &[id::DECAY, id::DAMPER]),
    ("Tremolo", &[id::TREMOLO, id::TREMOLO_RATE]),
    ("Output", &[id::WIDTH, id::VELOCITY, id::VOLUME]),
];

/// All parameters (index = id).
pub const PARAMS: [ParamInfo; 10] = musiton_core::params::grouped(
    [
        ParamInfo::choice(id::MATERIAL, "Material", MATERIALS, 0),
        ParamInfo::new(id::HARDNESS, "Mallet hardness", 0.0, 1.0, 0.5),
        ParamInfo::new(id::DECAY, "Decay", 0.25, 4.0, 1.0)
            .log()
            .unit("×"),
        ParamInfo::new(id::BRIGHTNESS, "Brightness", 0.0, 1.0, 0.5),
        ParamInfo::new(id::DAMPER, "Damper", 0.0, 1.0, 0.0),
        ParamInfo::new(id::TREMOLO, "Tremolo", 0.0, 1.0, 0.0),
        ParamInfo::new(id::TREMOLO_RATE, "Tremolo rate", 1.0, 10.0, 5.0).unit("Hz"),
        ParamInfo::new(id::WIDTH, "Width", 0.0, 1.0, 0.5),
        ParamInfo::new(id::VELOCITY, "Velocity", 0.0, 1.0, 0.8),
        ParamInfo::new(id::VOLUME, "Volume", 0.0, 1.0, 0.7),
    ],
    GROUPS,
);

/// Highest angle per sample of a mode (0.45 of the sample rate).
const TOP_ANGLE: f32 = 0.45 * std::f32::consts::TAU;

/// One mode: a two-pole resonator.
#[derive(Debug, Clone, Copy, Default)]
struct Mode {
    /// Radius r and angle w per sample, untuned.
    r: f32,
    w: f32,
    /// 2 r cos(w) and r².
    /// `r` × cosine and sine of the angle: the rotation of one sample.
    cos: f32,
    sin: f32,
    /// Level the mode rings at.
    gain: f32,
    /// Pan: share in the left channel (0..1).
    left: f32,
    /// The swinging point; `y` is heard. Turning it keeps its distance from the middle, so a
    /// mode that still rings stays as loud when its pitch changes.
    x: f32,
    y: f32,
}

#[derive(Debug, Clone, Default)]
struct MalletVoice {
    /// How far its pitch is moved.
    tune: Tune,
    /// Its pan and filter.
    shade: Shade,
    modes: [Mode; MODES],
    count: usize,
    /// Strike pulse: samples left and length.
    strike: u32,
    strike_len: u32,
    noise_level: f32,
    released: bool,
    /// Extra damping per sample after release (1 = none).
    damp: f32,
    level: f32,
}

impl Voice for MalletVoice {
    fn tune(&mut self) -> &mut Tune {
        &mut self.tune
    }

    fn shade(&mut self) -> &mut Shade {
        &mut self.shade
    }

    fn release(&mut self) {
        self.released = true;
    }

    fn is_active(&self) -> bool {
        self.strike > 0 || self.level > 1e-5
    }
}

/// The mallets node (no inputs, stereo out).
#[derive(Debug)]
pub struct Mallets {
    p: Params<10>,
    voices: Voices<MalletVoice>,
    sample_rate: f32,
    noise: Noise,
    /// Tremolo phase in turns.
    trem: f32,
}

impl Default for Mallets {
    fn default() -> Self {
        Self {
            p: Params::new(&PARAMS),
            voices: Voices::default(),
            sample_rate: 48_000.0,
            noise: Noise::default(),
            trem: 0.0,
        }
    }
}

impl Mallets {
    fn note_on(&mut self, key: u8, vel: f32) {
        let sr = self.sample_rate;
        let sens = self.p.target(id::VELOCITY);
        let vel = 1.0 - sens + sens * vel;
        // A harder mallet (and a harder hit) makes a shorter pulse: more high modes.
        let hard = (self.p.target(id::HARDNESS) + 0.3 * (vel - 0.5)).clamp(0.0, 1.0);
        let pulse_ms = 0.4 + 5.0 * (1.0 - hard) * (1.0 - hard);
        let bright = self.p.target(id::BRIGHTNESS);
        let decay_scale = self.p.target(id::DECAY);
        let width = self.p.target(id::WIDTH);
        let m = MATERIAL
            .get(self.p.index(id::MATERIAL))
            .unwrap_or(&MATERIAL[0]);
        let Some(v) = self.voices.note_on(key) else {
            return;
        };
        let f0 = note_hz(f32::from(key));
        // Higher notes ring shorter, as real bars do.
        let base = m.decay * decay_scale * (261.6 / f0).powf(0.4);
        let mut count = 0;
        for (k, &(ratio, level, decay)) in m.modes.iter().enumerate() {
            let hz = f0 * ratio;
            if hz > sr * 0.45 || count >= MODES {
                break;
            }
            let w = std::f32::consts::TAU * hz / sr;
            let t60 = (base * decay).max(0.02);
            let r = 0.001_f32.powf(1.0 / (t60 * sr));
            let tilt = if k == 0 {
                1.0
            } else {
                (0.3 + 1.4 * bright).powf(k as f32 * 0.7)
            };
            let side = if k % 2 == 0 { -1.0 } else { 1.0 };
            if let Some(mode) = v.modes.get_mut(count) {
                *mode = Mode {
                    r,
                    w,
                    cos: r * w.cos(),
                    sin: r * w.sin(),
                    gain: level * tilt * vel / r,
                    left: 0.5 + 0.5 * side * width * (k as f32 / MODES as f32).min(1.0),
                    x: mode.x,
                    y: mode.y,
                };
            }
            count += 1;
        }
        v.count = count;
        // Modes this note does not have must not ring on in a later one.
        for mode in v.modes.iter_mut().skip(count) {
            *mode = Mode::default();
        }
        v.strike_len = ((pulse_ms / 1000.0 * sr) as u32).max(2);
        v.strike = v.strike_len;
        v.noise_level = m.noise * hard;
        v.released = false;
        v.damp = 1.0;
        v.level = 1.0;
    }

    fn render(&mut self, io: &mut AudioIo, from: usize, to: usize) {
        let sr = self.sample_rate;
        let gain = self.voices.controllers.gain();
        for i in from..to {
            self.p.tick();
            let damper = self.p.get(id::DAMPER);
            // Damper 1: released notes stop within 60 ms; 0: they ring on.
            let damp_time = 0.06 / damper.max(1e-3).powf(1.5);
            let damp = if damper > 0.0 {
                0.001_f32.powf(1.0 / (damp_time * sr))
            } else {
                1.0
            };
            let depth = self.p.get(id::TREMOLO);
            self.trem = (self.trem + self.p.get(id::TREMOLO_RATE) / sr).fract();
            let trem = 1.0 - depth * 0.5 * (1.0 + sin_turns(self.trem));
            let (mut l, mut r) = (0.0, 0.0);
            for v in self.voices.active() {
                let input = if v.strike > 0 {
                    v.strike -= 1;
                    let t = 1.0 - v.strike as f32 / v.strike_len as f32;
                    // Scaled so the pulse's area is 1: a mode well below the pulse's
                    // bandwidth rings at its level whatever the mallet.
                    let norm = std::f32::consts::PI / (2.0 * v.strike_len as f32);
                    (sin_turns(0.5 * t) + v.noise_level * self.noise.next_sample()) * norm
                } else {
                    0.0
                };
                if v.released {
                    v.damp = damp;
                }
                if v.tune.tick() {
                    let factor = v.tune.factor();
                    for m in v.modes.iter_mut().take(v.count) {
                        let (sin, cos) = (m.w * factor).min(TOP_ANGLE).sin_cos();
                        (m.sin, m.cos) = (m.r * sin, m.r * cos);
                    }
                }
                let mut peak = 0.0_f32;
                let (mut a, mut b) = (0.0, 0.0);
                for m in v.modes.iter_mut().take(v.count) {
                    let x = m.x + m.gain * input;
                    let y = x * m.sin + m.y * m.cos;
                    m.x = (x * m.cos - m.y * m.sin) * v.damp;
                    m.y = y * v.damp;
                    peak = peak.max(y.abs());
                    a += y * m.left;
                    b += y * (1.0 - m.left);
                }
                let [a, b] = v.shade.stereo([a, b], sr);
                l += a;
                r += b;
                v.level = peak.max(v.level * 0.9995);
            }
            let k = 2.0 * HEADROOM * self.p.get(id::VOLUME) * gain * trem;
            for (ch, x) in [l, r].into_iter().enumerate() {
                if let Some(o) = io.output(ch).get_mut(i) {
                    *o = x * k;
                }
            }
        }
    }
}

impl AudioNode for Mallets {
    fn is_idle(&self) -> bool {
        !self.voices.sounding()
    }

    fn skip(&mut self, ctx: &ProcessContext) {
        self.p.skip_lfo(
            &mut self.trem,
            id::TREMOLO_RATE,
            ctx.frames,
            self.sample_rate,
        );
    }

    fn num_inputs(&self) -> usize {
        0
    }

    fn num_outputs(&self) -> usize {
        2
    }

    fn prepare(&mut self, sample_rate: f32, _max_block: usize) {
        self.sample_rate = sample_rate;
        self.p.prepare(sample_rate);
        self.voices.prepare(VOICES);
    }

    fn process(&mut self, _ctx: &ProcessContext, io: &mut AudioIo, events: &[Event]) {
        let n = io.frames();
        split_block(
            self,
            n,
            events,
            |s, a, b| s.render(io, a, b),
            |s, e| {
                if let Some((key, vel)) = handle_event(&mut s.voices, &mut s.p, e) {
                    s.note_on(key, vel);
                }
            },
        );
    }

    fn reset(&mut self) {
        for v in self.voices.all() {
            for m in &mut v.modes {
                m.x = 0.0;
                m.y = 0.0;
            }
            v.strike = 0;
            v.level = 0.0;
        }
        self.trem = 0.0;
    }

    fn params(&self) -> &[ParamInfo] {
        &PARAMS
    }

    fn set_param(&mut self, id: ParamId, value: f32) {
        self.p.set(id, value);
    }
}

/// Factory presets.
pub const PRESETS: &[(&str, &[(u64, f32)])] = &[
    ("Marimba", &[]),
    (
        "Vibraphone",
        &[
            (id::MATERIAL, 1.0),
            (id::TREMOLO, 0.35),
            (id::TREMOLO_RATE, 5.5),
            (id::DAMPER, 0.3),
            (id::HARDNESS, 0.4),
        ],
    ),
    (
        "Xylophone",
        &[
            (id::MATERIAL, 2.0),
            (id::HARDNESS, 0.85),
            (id::BRIGHTNESS, 0.7),
        ],
    ),
    (
        "Glockenspiel",
        &[
            (id::MATERIAL, 3.0),
            (id::HARDNESS, 0.9),
            (id::BRIGHTNESS, 0.6),
        ],
    ),
    (
        "Tubular bells",
        &[
            (id::MATERIAL, 4.0),
            (id::HARDNESS, 0.7),
            (id::WIDTH, 0.8),
            (id::DAMPER, 0.15),
            (id::VOLUME, 0.4),
        ],
    ),
    (
        "Kalimba",
        &[
            (id::MATERIAL, 5.0),
            (id::HARDNESS, 0.6),
            (id::BRIGHTNESS, 0.4),
        ],
    ),
    (
        "Soft mallets pad",
        &[
            (id::MATERIAL, 1.0),
            (id::HARDNESS, 0.1),
            (id::DECAY, 2.5),
            (id::DAMPER, 0.15),
            (id::VOLUME, 0.95),
            (id::TREMOLO, 0.2),
            (id::TREMOLO_RATE, 3.0),
            (id::WIDTH, 1.0),
        ],
    ),
    (
        "Music box",
        &[
            (id::MATERIAL, 3.0),
            (id::HARDNESS, 1.0),
            (id::DECAY, 0.6),
            (id::BRIGHTNESS, 0.9),
            (id::WIDTH, 0.3),
        ],
    ),
];
