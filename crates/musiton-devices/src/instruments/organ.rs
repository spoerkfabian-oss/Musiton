//! Drawbar organ: nine sine drawbars per voice (the tonewheels above the top wheel fold
//! back an octave, as on the real instrument), percussion on the second or third harmonic
//! (only on notes played after all keys were up), key click, the vibrato / chorus scanner,
//! and a rotary speaker whose treble horn and bass drum turn at their own speeds and
//! spin up at their own pace.

use musiton_core::ids::ParamId;
use musiton_core::params::ParamInfo;
use musiton_dsp::delay::DelayLine;
use musiton_dsp::osc::{sin_turns, Noise};
use musiton_engine::node::{AudioIo, AudioNode, Event, ProcessContext};

use crate::shade::Shade;
use crate::voices::{
    advance_phase, handle_event, note_hz, split_block, Params, Tune, Voice, Voices,
};

/// Number of voices.
const VOICES: usize = 16;
/// Output headroom.
const HEADROOM: f32 = 0.06;
/// Pitch of each drawbar relative to the played note (16' … 1').
const FOOTAGES: [f32; 9] = [0.5, 1.5, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0];
/// Rotary horn speeds (Hz) for slow and fast, and its spin-up time (s).
const HORN_SLOW: f32 = 0.8;
const HORN_FAST: f32 = 6.8;
const HORN_SPIN: f32 = 0.7;
/// The bass drum: slower, and heavier to spin up.
const DRUM_SLOW: f32 = 0.7;
const DRUM_FAST: f32 = 5.9;
const DRUM_SPIN: f32 = 2.5;
/// Crossover between drum and horn (Hz).
const CROSSOVER: f32 = 800.0;
/// The highest tonewheel's pitch: drawbars above it fold back an octave.
const TOP_WHEEL_HZ: f32 = 5_920.0;
/// Scanner rate (Hz) and depth per setting (ms of delay sweep): V1 … V3 / C1 … C3.
const SCANNER_HZ: f32 = 6.9;
const SCANNER_DEPTH_MS: [f32; 3] = [0.25, 0.5, 0.9];

const ROTARY: &[&str] = &["Off", "Slow", "Fast"];
const PERC_HARMONIC: &[&str] = &["Second", "Third"];
const SCANNER: &[&str] = &["Off", "V1", "V2", "V3", "C1", "C2", "C3"];

/// Parameter ids. Drawbar `n` (0..9, 16' first) is `DRAWBAR + n`.
#[allow(missing_docs)]
pub mod id {
    pub const DRAWBAR: u64 = 0;
    pub const PERCUSSION: u64 = 9;
    pub const PERC_HARMONIC: u64 = 10;
    pub const PERC_DECAY: u64 = 11;
    pub const CLICK: u64 = 12;
    pub const ROTARY: u64 = 13;
    pub const DRIVE: u64 = 14;
    pub const VOLUME: u64 = 15;
    pub const SCANNER: u64 = 16;
}

const fn drawbar(n: u64, name: &'static str, default: f32) -> ParamInfo {
    ParamInfo::new(id::DRAWBAR + n, name, 0.0, 8.0, default)
}

/// The titled boxes the knobs are drawn in.
const GROUPS: &[(&str, &[u64])] = &[
    (
        "Drawbars",
        &[
            id::DRAWBAR,
            id::DRAWBAR + 1,
            id::DRAWBAR + 2,
            id::DRAWBAR + 3,
            id::DRAWBAR + 4,
            id::DRAWBAR + 5,
            id::DRAWBAR + 6,
            id::DRAWBAR + 7,
            id::DRAWBAR + 8,
        ],
    ),
    (
        "Percussion",
        &[id::PERCUSSION, id::PERC_HARMONIC, id::PERC_DECAY, id::CLICK],
    ),
    ("Effects", &[id::ROTARY, id::SCANNER, id::DRIVE]),
    ("Output", &[id::VOLUME]),
];

/// All parameters (index = id).
pub const PARAMS: [ParamInfo; 17] = musiton_core::params::grouped(
    [
        drawbar(0, "16'", 6.0),
        drawbar(1, "5⅓'", 0.0),
        drawbar(2, "8'", 8.0),
        drawbar(3, "4'", 4.0),
        drawbar(4, "2⅔'", 0.0),
        drawbar(5, "2'", 0.0),
        drawbar(6, "1⅗'", 0.0),
        drawbar(7, "1⅓'", 0.0),
        drawbar(8, "1'", 0.0),
        ParamInfo::toggle(id::PERCUSSION, "Percussion", false),
        ParamInfo::choice(id::PERC_HARMONIC, "Perc harmonic", PERC_HARMONIC, 1),
        ParamInfo::new(id::PERC_DECAY, "Perc decay", 0.1, 1.5, 0.4)
            .log()
            .unit("s"),
        ParamInfo::new(id::CLICK, "Key click", 0.0, 1.0, 0.3),
        ParamInfo::choice(id::ROTARY, "Rotary", ROTARY, 1),
        ParamInfo::new(id::DRIVE, "Drive", 0.0, 1.0, 0.2),
        ParamInfo::new(id::VOLUME, "Volume", 0.0, 1.0, 0.7),
        ParamInfo::choice(id::SCANNER, "Vibrato / chorus", SCANNER, 6),
    ],
    GROUPS,
);

#[derive(Debug, Clone, Default)]
struct OrganVoice {
    /// How far its pitch is moved.
    tune: Tune,
    /// Its pan and filter.
    shade: Shade,
    pitch: f32,
    phase: [f32; 9],
    /// Key contact (0 … 1, a few milliseconds each way).
    level: f32,
    on: bool,
    perc: f32,
    click: f32,
}

impl Voice for OrganVoice {
    fn tune(&mut self) -> &mut Tune {
        &mut self.tune
    }

    fn shade(&mut self) -> &mut Shade {
        &mut self.shade
    }

    fn release(&mut self) {
        self.on = false;
    }

    fn is_active(&self) -> bool {
        self.on || self.level > 1e-4
    }
}

/// The organ node (no inputs, stereo out).
#[derive(Debug)]
pub struct Organ {
    p: Params<17>,
    voices: Voices<OrganVoice>,
    sample_rate: f32,
    noise: Noise,
    /// Rotary speaker: horn and drum rotor phases (turns) and speeds (Hz).
    horn: f32,
    drum: f32,
    horn_speed: f32,
    drum_speed: f32,
    /// Crossover low-pass state.
    split: f32,
    /// Doppler delays: horn left, horn right, drum left, drum right.
    doppler: [DelayLine; 4],
    /// Vibrato scanner: phase (turns) and its delay line.
    scan: f32,
    scanner: DelayLine,
}

impl Default for Organ {
    fn default() -> Self {
        Self {
            p: Params::new(&PARAMS),
            voices: Voices::default(),
            sample_rate: 48_000.0,
            noise: Noise::default(),
            horn: 0.0,
            drum: 0.25,
            horn_speed: HORN_SLOW,
            drum_speed: DRUM_SLOW,
            split: 0.0,
            doppler: Default::default(),
            scan: 0.0,
            scanner: DelayLine::default(),
        }
    }
}

impl Organ {
    fn note_on(&mut self, key: u8) {
        // Percussion only sounds on a note played after every key was up.
        let fresh = !self.voices.any_held();
        let click = self.p.target(id::CLICK);
        if let Some(v) = self.voices.note_on(key) {
            v.pitch = f32::from(key);
            v.on = true;
            v.perc = if fresh { 1.0 } else { 0.0 };
            v.click = click;
        }
    }

    fn render(&mut self, io: &mut AudioIo, from: usize, to: usize) {
        let sr = self.sample_rate;
        let gain = self.voices.controllers.gain();
        let contact = 1.0 - (-1.0 / (0.003 * sr)).exp();
        let click_decay = (-1.0 / (0.004 * sr)).exp();
        let rotary = self.p.index(id::ROTARY);
        let fast = rotary == 2;
        let horn_target = if fast { HORN_FAST } else { HORN_SLOW };
        let drum_target = if fast { DRUM_FAST } else { DRUM_SLOW };
        let horn_spin = 1.0 - (-1.0 / (HORN_SPIN * sr)).exp();
        let drum_spin = 1.0 - (-1.0 / (DRUM_SPIN * sr)).exp();
        let split_coef = 1.0 - (-std::f32::consts::TAU * CROSSOVER / sr).exp();
        let scanner = self.p.index(id::SCANNER);
        let scan_depth = match scanner {
            1..=3 => SCANNER_DEPTH_MS.get(scanner - 1),
            4..=6 => SCANNER_DEPTH_MS.get(scanner - 4),
            _ => None,
        }
        .map(|ms| ms / 1000.0 * sr);
        let chorus = scanner >= 4;
        let perc_on = self.p.target(id::PERCUSSION) > 0.5;
        let perc_bar = if self.p.index(id::PERC_HARMONIC) == 0 {
            3
        } else {
            4
        };
        for i in from..to {
            self.p.tick();
            let p = &self.p;
            let bars: [f32; 9] = std::array::from_fn(|b| p.get(id::DRAWBAR + b as u64) / 8.0);
            let perc_decay = (-4.6 / (p.get(id::PERC_DECAY) * sr)).exp();
            let mut out = 0.0;
            for v in self.voices.active() {
                let target = if v.on { 1.0 } else { 0.0 };
                v.level += (target - v.level) * contact;
                v.tune.tick();
                let base = note_hz(v.pitch + v.tune.now) / sr;
                let mut s = 0.0;
                for (b, (ph, ratio)) in v.phase.iter_mut().zip(FOOTAGES).enumerate() {
                    // Above the top tonewheel the drawbar folds back an octave (or more).
                    let mut inc = base * ratio;
                    while inc * sr > TOP_WHEEL_HZ {
                        inc *= 0.5;
                    }
                    if inc < 0.45 {
                        let w = sin_turns(*ph);
                        s += w * bars.get(b).copied().unwrap_or(0.0);
                        if perc_on && b == perc_bar {
                            s += w * v.perc * 1.5;
                        }
                    }
                    *ph = (*ph + inc).fract();
                }
                v.perc *= perc_decay;
                let click = v.click * self.noise.next_sample() * 0.5;
                v.click *= click_decay;
                // All notes go through the same drive and speaker, so they have no pan.
                out += v.shade.mono((s + click) * v.level, sr);
            }
            // Gentle tube-like drive.
            let drive = 1.0 + 4.0 * p.get(id::DRIVE);
            let mut x = (out * HEADROOM * drive).tanh() / drive.sqrt() * p.get(id::VOLUME) * gain;
            // The scanner: a delay swept at 6.9 Hz (vibrato), mixed with the dry sound for
            // the chorus settings.
            if let Some(depth) = scan_depth {
                self.scan = (self.scan + SCANNER_HZ / sr).fract();
                self.scanner.push(x);
                let tri = 1.0 - 2.0 * (2.0 * self.scan - 1.0).abs();
                let wet = self.scanner.read(1.0 + depth * (0.5 + 0.5 * tri));
                x = if chorus { 0.5 * (x + wet) } else { wet };
            }
            let (l, r) = if rotary == 0 {
                (x, x)
            } else {
                self.horn_speed += (horn_target - self.horn_speed) * horn_spin;
                self.drum_speed += (drum_target - self.drum_speed) * drum_spin;
                self.horn = (self.horn + self.horn_speed / sr).fract();
                self.drum = (self.drum + self.drum_speed / sr).fract();
                self.split += (x - self.split) * split_coef;
                let (low, high) = (self.split, x - self.split);
                let h = sin_turns(self.horn);
                let d = sin_turns(self.drum);
                // Each rotor swings towards one side and away from the other: level and
                // pitch (doppler) move in opposite directions; the horn moves more.
                let mut side = [0.0; 2];
                for (ch, sign) in [1.0_f32, -1.0].into_iter().enumerate() {
                    let horn_out = self.doppler.get_mut(ch).map_or(0.0, |line| {
                        line.push(high);
                        line.read(sr * (0.0010 + 0.0004 * sign * h)) * (1.0 + 0.45 * sign * h)
                    });
                    let drum_out = self.doppler.get_mut(ch + 2).map_or(0.0, |line| {
                        line.push(low);
                        line.read(sr * (0.0008 + 0.0002 * sign * d)) * (1.0 + 0.25 * sign * d)
                    });
                    if let Some(s) = side.get_mut(ch) {
                        *s = horn_out + drum_out;
                    }
                }
                (side[0], side[1])
            };
            for (ch, y) in [l, r].into_iter().enumerate() {
                if let Some(o) = io.output(ch).get_mut(i) {
                    *o = y;
                }
            }
        }
    }
}

impl AudioNode for Organ {
    fn is_idle(&self) -> bool {
        !self.voices.sounding()
    }

    fn skip(&mut self, ctx: &ProcessContext) {
        self.p.skip(ctx.frames);
        let sr = self.sample_rate;
        if self.p.index(id::SCANNER) > 0 {
            self.scan = advance_phase(self.scan, SCANNER_HZ, ctx.frames, sr);
        }
        let rotary = self.p.index(id::ROTARY);
        if rotary > 0 {
            let (horn, drum) = if rotary == 2 {
                (HORN_FAST, DRUM_FAST)
            } else {
                (HORN_SLOW, DRUM_SLOW)
            };
            let horn_spin = 1.0 - (-1.0 / (HORN_SPIN * sr)).exp();
            let drum_spin = 1.0 - (-1.0 / (DRUM_SPIN * sr)).exp();
            for _ in 0..ctx.frames {
                self.horn_speed += (horn - self.horn_speed) * horn_spin;
                self.drum_speed += (drum - self.drum_speed) * drum_spin;
                self.horn = (self.horn + self.horn_speed / sr).fract();
                self.drum = (self.drum + self.drum_speed / sr).fract();
            }
        }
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
        let len = (sample_rate * 0.01) as usize;
        self.doppler = std::array::from_fn(|_| DelayLine::new(len));
        self.scanner = DelayLine::new((sample_rate * 0.004) as usize + 4);
    }

    fn process(&mut self, _ctx: &ProcessContext, io: &mut AudioIo, events: &[Event]) {
        let n = io.frames();
        split_block(
            self,
            n,
            events,
            |s, a, b| s.render(io, a, b),
            |s, e| {
                if let Some((key, _)) = handle_event(&mut s.voices, &mut s.p, e) {
                    s.note_on(key);
                }
            },
        );
    }

    fn reset(&mut self) {
        for v in self.voices.all() {
            *v = OrganVoice::default();
        }
        for d in &mut self.doppler {
            d.clear();
        }
        self.scanner.clear();
        self.split = 0.0;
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
    ("Init", &[]),
    (
        "Full organ",
        &[
            (id::DRAWBAR, 8.0),
            (id::DRAWBAR + 1, 8.0),
            (id::DRAWBAR + 3, 8.0),
            (id::DRAWBAR + 4, 8.0),
            (id::DRAWBAR + 5, 8.0),
            (id::DRAWBAR + 6, 6.0),
            (id::DRAWBAR + 7, 6.0),
            (id::DRAWBAR + 8, 8.0),
            (id::ROTARY, 2.0),
            (id::DRIVE, 0.5),
        ],
    ),
    (
        "Jazz",
        &[
            (id::DRAWBAR, 8.0),
            (id::DRAWBAR + 1, 8.0),
            (id::DRAWBAR + 2, 8.0),
            (id::PERCUSSION, 1.0),
            (id::CLICK, 0.5),
        ],
    ),
    (
        "Gospel",
        &[
            (id::DRAWBAR, 8.0),
            (id::DRAWBAR + 1, 8.0),
            (id::DRAWBAR + 3, 8.0),
            (id::DRAWBAR + 8, 8.0),
            (id::ROTARY, 2.0),
            (id::DRIVE, 0.4),
        ],
    ),
    (
        "Rock organ",
        &[
            (id::DRAWBAR, 8.0),
            (id::DRAWBAR + 1, 8.0),
            (id::DRAWBAR + 2, 8.0),
            (id::DRAWBAR + 3, 6.0),
            (id::DRAWBAR + 8, 4.0),
            (id::ROTARY, 2.0),
            (id::DRIVE, 0.8),
            (id::CLICK, 0.6),
        ],
    ),
    (
        "Ballad",
        &[
            (id::DRAWBAR, 6.0),
            (id::DRAWBAR + 2, 8.0),
            (id::DRAWBAR + 3, 4.0),
            (id::DRAWBAR + 5, 2.0),
            (id::ROTARY, 1.0),
            (id::DRIVE, 0.1),
            (id::CLICK, 0.1),
            (id::SCANNER, 6.0),
        ],
    ),
    (
        "Church",
        &[
            (id::DRAWBAR, 8.0),
            (id::DRAWBAR + 2, 8.0),
            (id::DRAWBAR + 3, 8.0),
            (id::DRAWBAR + 5, 6.0),
            (id::DRAWBAR + 8, 4.0),
            (id::ROTARY, 0.0),
            (id::DRIVE, 0.0),
            (id::CLICK, 0.0),
            (id::SCANNER, 0.0),
        ],
    ),
    (
        "Soft flute",
        &[
            (id::DRAWBAR, 0.0),
            (id::DRAWBAR + 2, 6.0),
            (id::CLICK, 0.0),
            (id::DRIVE, 0.0),
        ],
    ),
];
