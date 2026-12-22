//! Vintage: tape, cassette and vinyl in one effect. Saturation, a wobbling pitch (wow =
//! slow, flutter = fast), low and high cut, hiss and crackle.

use musiton_core::ids::ParamId;
use musiton_core::params::ParamInfo;
use musiton_dsp::delay::DelayLine;
use musiton_dsp::filter::{FilterMode, Svf};
use musiton_dsp::osc::{sin_turns, Noise};
use musiton_dsp::shaper::{Curve, Shaper};
use musiton_dsp::smooth::{LinearRamp, OnePole};
use musiton_engine::node::{AudioIo, AudioNode, Event, ProcessContext};

use super::tone::{HighCut, Level, FLAT};
use crate::voices::Params;

/// Delay of the whole effect (seconds): room for the pitch to wobble in both directions.
const LATENCY_SECS: f32 = 0.005;
/// Below this drive (dB) the saturation blends out; at 0 dB there is none.
const DRIVE_FADE: f32 = 2.0;
/// Level at which the saturation keeps the loudness, whatever the drive.
const REFERENCE: f32 = 0.3;
/// "With the sound": the noise opens at −60 dB, holds, then fades out.
const NOISE_OPENS: f32 = 1e-3;
const NOISE_HOLD_SECS: f32 = 0.3;
const NOISE_FADE_SECS: f32 = 0.8;
/// Fade-in of the noise, and its fade-out in the other modes.
const NOISE_IN_SECS: f32 = 0.05;
/// Input below −120 dB for this long, with no noise: the effect rests and outputs silence.
const SILENCE: f32 = 1e-6;
const REST_AFTER_SECS: f32 = 0.5;

const STYLES: &[&str] = &["Tape", "Cassette", "Vinyl"];
const NOISE_PLAYS: &[&str] = &["With the sound", "While playing", "Always"];

/// What a style sounds like.
struct Style {
    curve: Curve,
    /// Pitch wobble at full "Wow" / "Flutter": cycles per second, delay swing in seconds.
    wow: (f32, f32),
    flutter: (f32, f32),
    /// Band (Hz) and level of the noise.
    noise: (f32, f32, f32),
}

/// In the order of [`STYLES`]. Wow reaches about ±24 cents in each. Vinyl's is one turn of
/// the record at 33⅓ rpm.
const SOUND: [Style; 3] = [
    Style {
        curve: Curve::Soft,
        wow: (0.5, 0.004),
        flutter: (6.0, 0.000_15),
        noise: (500.0, 10_000.0, 0.05),
    },
    Style {
        curve: Curve::Soft,
        wow: (0.8, 0.002_8),
        flutter: (8.5, 0.000_2),
        noise: (1_000.0, 7_000.0, 0.07),
    },
    Style {
        curve: Curve::Asym,
        wow: (0.556, 0.004),
        flutter: (4.0, 0.000_15),
        noise: (40.0, 2_500.0, 0.08),
    },
];

/// Parameter ids.
#[allow(missing_docs)]
pub mod id {
    pub const STYLE: u64 = 0;
    pub const DRIVE: u64 = 1;
    pub const WOW: u64 = 2;
    pub const FLUTTER: u64 = 3;
    pub const LOW_CUT: u64 = 4;
    pub const HIGH_CUT: u64 = 5;
    pub const NOISE: u64 = 6;
    pub const CRACKLE: u64 = 7;
    pub const NOISE_PLAYS: u64 = 8;
    pub const OUTPUT: u64 = 9;
    pub const MIX: u64 = 10;
}

/// Parameters.
pub const PARAMS: [ParamInfo; 11] = [
    ParamInfo::choice(id::STYLE, "Style", STYLES, 0),
    ParamInfo::new(id::DRIVE, "Drive", 0.0, 24.0, 4.0).unit("dB"),
    ParamInfo::new(id::WOW, "Wow", 0.0, 1.0, 0.2),
    ParamInfo::new(id::FLUTTER, "Flutter", 0.0, 1.0, 0.15),
    ParamInfo::new(id::LOW_CUT, "Low cut", 20.0, 1_000.0, 20.0)
        .log()
        .unit("Hz"),
    ParamInfo::new(id::HIGH_CUT, "High cut", 1_000.0, 20_000.0, 14_000.0)
        .log()
        .unit("Hz"),
    ParamInfo::new(id::NOISE, "Noise", 0.0, 1.0, 0.0),
    ParamInfo::new(id::CRACKLE, "Crackle", 0.0, 1.0, 0.0),
    ParamInfo::choice(id::NOISE_PLAYS, "Noise plays", NOISE_PLAYS, 0),
    ParamInfo::new(id::OUTPUT, "Output", -24.0, 6.0, 0.0).unit("dB"),
    ParamInfo::new(id::MIX, "Mix", 0.0, 1.0, 1.0),
];

/// Factory presets.
pub const PRESETS: super::presets::Presets = &[
    (
        "Warm tape",
        &[
            (id::DRIVE, 6.0),
            (id::WOW, 0.1),
            (id::FLUTTER, 0.1),
            (id::HIGH_CUT, 15_000.0),
        ],
    ),
    (
        "Worn cassette",
        &[
            (id::STYLE, 1.0),
            (id::DRIVE, 8.0),
            (id::WOW, 0.5),
            (id::FLUTTER, 0.5),
            (id::LOW_CUT, 60.0),
            (id::HIGH_CUT, 9_000.0),
            (id::NOISE, 0.35),
        ],
    ),
    (
        "Old vinyl",
        &[
            (id::STYLE, 2.0),
            (id::WOW, 0.35),
            (id::LOW_CUT, 40.0),
            (id::HIGH_CUT, 11_000.0),
            (id::NOISE, 0.2),
            (id::CRACKLE, 0.5),
        ],
    ),
    (
        "Lo-fi beat",
        &[
            (id::STYLE, 1.0),
            (id::DRIVE, 6.0),
            (id::WOW, 0.4),
            (id::FLUTTER, 0.3),
            (id::LOW_CUT, 35.0),
            (id::HIGH_CUT, 7_000.0),
            (id::NOISE, 0.25),
            (id::CRACKLE, 0.25),
        ],
    ),
    (
        "Seasick",
        &[(id::WOW, 1.0), (id::FLUTTER, 0.6), (id::HIGH_CUT, 10_000.0)],
    ),
    (
        "Old radio",
        &[
            (id::STYLE, 2.0),
            (id::DRIVE, 12.0),
            (id::WOW, 0.0),
            (id::FLUTTER, 0.0),
            (id::LOW_CUT, 300.0),
            (id::HIGH_CUT, 3500.0),
            (id::NOISE, 0.4),
            (id::CRACKLE, 0.3),
            (id::OUTPUT, 1.0),
        ],
    ),
    (
        "Phonk tape",
        &[
            (id::STYLE, 1.0),
            (id::DRIVE, 14.0),
            (id::WOW, 0.3),
            (id::LOW_CUT, 35.0),
            (id::HIGH_CUT, 8_000.0),
            (id::NOISE, 0.3),
            (id::OUTPUT, -2.0),
        ],
    ),
    (
        "Dust only",
        &[
            (id::STYLE, 2.0),
            (id::DRIVE, 0.0),
            (id::WOW, 0.0),
            (id::FLUTTER, 0.0),
            (id::HIGH_CUT, 20_000.0),
            (id::CRACKLE, 0.6),
        ],
    ),
    // Tape warmth without the wobble.
    (
        "Drum tape",
        &[
            (id::DRIVE, 8.0),
            (id::WOW, 0.0),
            (id::FLUTTER, 0.0),
            (id::LOW_CUT, 25.0),
            (id::HIGH_CUT, 16000.0),
        ],
    ),
];

/// Tape or record saturation of one channel, evened out in level.
#[derive(Debug, Default)]
struct Saturator {
    soft: Shaper,
    asym: Shaper,
}

/// Input gain and level make-up of the saturation for one drive setting.
#[derive(Debug, Default)]
struct Drive {
    /// "Drive" the rest was computed for.
    db: Option<f32>,
    gain: f32,
    /// Make-up of the soft and the asymmetric curve.
    makeup: [f32; 2],
}

impl Drive {
    #[inline]
    fn set(&mut self, db: f32) {
        if self.db == Some(db) {
            return;
        }
        self.db = Some(db);
        self.gain = super::db(db);
        self.makeup = [Curve::Soft, Curve::Asym].map(|c| {
            let at = |x: f32| c.value(x * self.gain);
            2.0 * REFERENCE / (at(REFERENCE) - at(-REFERENCE))
        });
    }
}

impl Saturator {
    /// Shapes `x`; `vinyl` 0..1 blends from the soft to the asymmetric curve.
    #[inline]
    fn process(&mut self, x: f32, drive: &Drive, vinyl: f32) -> f32 {
        let hot = x * drive.gain;
        let mut y = 0.0;
        if vinyl < 1.0 {
            y += (1.0 - vinyl) * drive.makeup[0] * self.soft.process(hot, Curve::Soft);
        }
        if vinyl > 0.0 {
            y += vinyl * drive.makeup[1] * self.asym.process(hot, Curve::Asym);
        }
        y
    }
}

/// Hiss and crackle.
#[derive(Debug)]
struct Dust {
    random: Noise,
    /// Smoothed low edge, high edge (as one-pole coefficients) and level of the hiss.
    colour: [OnePole; 3],
    /// Per channel: the hiss filters' states.
    hiss: [[f32; 2]; 2],
    /// Per channel: a click dying away, and the click rounded off.
    click: [[f32; 2]; 2],
    /// Decay and rounding of the clicks per sample.
    click_decay: f32,
    click_round: f32,
}

impl Dust {
    fn new(style: &Style, sample_rate: f32) -> Self {
        Self {
            random: Noise::default(),
            colour: Self::colour(style, sample_rate).map(|v| OnePole::new(v, 30.0, sample_rate)),
            hiss: [[0.0; 2]; 2],
            click: [[0.0; 2]; 2],
            click_decay: (-1.0 / (0.000_25 * sample_rate)).exp(),
            click_round: pole(5_000.0, sample_rate),
        }
    }

    fn colour(style: &Style, sample_rate: f32) -> [f32; 3] {
        let (low, high, level) = style.noise;
        // The same noise spread over more samples per second would be quieter to the ear.
        let level = level * (sample_rate / 48_000.0).sqrt();
        [pole(low, sample_rate), pole(high, sample_rate), level]
    }

    /// The next sample of both channels. "Noise" and "Crackle" are the knobs (0..1),
    /// `rate` is the length of a sample in seconds.
    #[inline]
    fn next(&mut self, noise: f32, crackle: f32, rate: f32) -> [f32; 2] {
        let [low, high, level] = self.colour.each_mut().map(OnePole::next_value);
        let mut out = [0.0; 2];
        if noise > 0.0 {
            for ch in 0..2 {
                let [hp, lp] = &mut self.hiss[ch];
                *lp += (self.random.next_sample() - *lp) * high;
                *hp += (*lp - *hp) * low;
                out[ch] = (*lp - *hp) * level * noise * noise;
            }
        }
        if crackle > 0.0 {
            // 2 … 20 clicks per second, most of them small, each somewhere in the stereo
            // field.
            let chance = (2.0 + 18.0 * crackle) * rate;
            if self.random.next_sample() > 1.0 - 2.0 * chance {
                let size = self.random.next_sample();
                let pan = 0.4 * self.random.next_sample();
                let size = size.powi(3) + 0.1 * size.signum();
                self.click[0][0] += size * (1.0 - pan);
                self.click[1][0] += size * (1.0 + pan);
            }
            for ch in 0..2 {
                let [click, round] = &mut self.click[ch];
                *round += (*click - *round) * self.click_round;
                *click *= self.click_decay;
                if click.abs() < 1e-9 {
                    *click = 0.0;
                }
                out[ch] += *round * 0.25 * crackle;
            }
        }
        out
    }
}

/// Coefficient of a one-pole low-pass at `hz`.
fn pole(hz: f32, sample_rate: f32) -> f32 {
    1.0 - (-std::f32::consts::TAU * hz / sample_rate).exp()
}

/// The vintage effect.
#[derive(Debug)]
pub struct Vintage {
    p: Params<11>,
    sample_rate: f32,
    drive: Drive,
    saturation: [Saturator; 2],
    /// 0 = soft curve, 1 = the asymmetric one of vinyl.
    vinyl: LinearRamp,
    wet: [DelayLine; 2],
    dry: [DelayLine; 2],
    /// Phase (cycles) and swing (samples) of wow and flutter.
    phase: [f64; 2],
    swing: [OnePole; 2],
    low_cut: [Svf; 2],
    low_cut_hz: f32,
    high_cut: HighCut,
    output: Level,
    dust: Dust,
    /// How far the noise is faded in (0..1).
    open: f32,
    /// Samples since the input was last above [`NOISE_OPENS`] / above [`SILENCE`].
    quiet: usize,
    silent: usize,
}

impl Default for Vintage {
    fn default() -> Self {
        let sample_rate = 48_000.0;
        Self {
            p: Params::new(&PARAMS),
            sample_rate,
            drive: Drive::default(),
            saturation: Default::default(),
            vinyl: LinearRamp::new(0.0, 1),
            wet: Default::default(),
            dry: Default::default(),
            phase: [0.0; 2],
            swing: Default::default(),
            low_cut: Default::default(),
            low_cut_hz: 0.0,
            high_cut: HighCut::default(),
            output: Level::default(),
            dust: Dust::new(&SOUND[0], sample_rate),
            open: 0.0,
            quiet: usize::MAX,
            silent: usize::MAX,
        }
    }
}

impl Vintage {
    fn style(&self) -> &'static Style {
        SOUND.get(self.p.index(id::STYLE)).unwrap_or(&SOUND[0])
    }

    /// Swing (samples) of wow and flutter the knobs ask for.
    fn wanted_swing(&self) -> [f32; 2] {
        let style = self.style();
        [
            self.p.target(id::WOW) * style.wow.1 * self.sample_rate,
            self.p.target(id::FLUTTER) * style.flutter.1 * self.sample_rate,
        ]
    }

    /// Fades the noise in or out for one sample with input peak `peak`; returns its gain.
    #[inline]
    fn noise_gain(&mut self, peak: f32, playing: bool) -> f32 {
        if peak >= NOISE_OPENS {
            self.quiet = 0;
        } else {
            self.quiet = self.quiet.saturating_add(1);
        }
        let sr = self.sample_rate;
        let (open, fade) = match self.p.index(id::NOISE_PLAYS) {
            0 => {
                let hold = (NOISE_HOLD_SECS * sr) as usize;
                (self.quiet < hold, NOISE_FADE_SECS)
            }
            1 => (playing, NOISE_IN_SECS),
            _ => (true, NOISE_IN_SECS),
        };
        self.open = if open {
            (self.open + 1.0 / (NOISE_IN_SECS * sr)).min(1.0)
        } else {
            (self.open - 1.0 / (fade * sr)).max(0.0)
        };
        self.open * self.open
    }
}

impl AudioNode for Vintage {
    fn num_inputs(&self) -> usize {
        2
    }

    fn num_outputs(&self) -> usize {
        2
    }

    fn latency(&self) -> u32 {
        (LATENCY_SECS * self.sample_rate).round() as u32
    }

    fn prepare(&mut self, sample_rate: f32, _max_block: usize) {
        self.sample_rate = sample_rate;
        self.p.prepare(sample_rate);
        let len = 2 * self.latency() as usize + 4;
        self.wet = [DelayLine::new(len), DelayLine::new(len)];
        self.dry = self.wet.clone();
        let vinyl = self.style().curve == Curve::Asym;
        self.vinyl = LinearRamp::with_time(f32::from(u8::from(vinyl)), 30.0, sample_rate);
        // A quarter of a second to 63 %: a depth change is a pitch bend while it glides.
        self.swing = self
            .wanted_swing()
            .map(|v| OnePole::new(v, 1_150.0, sample_rate));
        self.low_cut_hz = 0.0;
        self.high_cut = HighCut::default();
        self.dust = Dust::new(self.style(), sample_rate);
        self.reset();
    }

    fn process(&mut self, ctx: &ProcessContext, io: &mut AudioIo, _events: &[Event]) {
        let sr = self.sample_rate;
        let style = self.style();
        let latency = self.latency() as f32;
        let rest_after = (REST_AFTER_SECS * sr) as usize;
        self.vinyl
            .set_target(f32::from(u8::from(style.curve == Curve::Asym)));
        let wanted = self.wanted_swing();
        for (swing, wanted) in self.swing.iter_mut().zip(wanted) {
            swing.set(wanted);
        }
        for (c, wanted) in self.dust.colour.iter_mut().zip(Dust::colour(style, sr)) {
            c.set(wanted);
        }
        for i in 0..io.frames() {
            self.p.tick();
            let x = [0, 1].map(|ch| io.input(ch).get(i).copied().unwrap_or(0.0));
            let peak = x[0].abs().max(x[1].abs());

            // Wow and flutter run on, whatever happens to the sound.
            for (phase, hz) in self.phase.iter_mut().zip([style.wow.0, style.flutter.0]) {
                *phase = (*phase + f64::from(hz / sr)).fract();
            }
            let [wow, flutter] = self.swing.each_mut().map(OnePole::next_value);
            let vinyl = self.vinyl.next_value();
            let open = self.noise_gain(peak, ctx.playing);
            let (noise, crackle) = (self.p.get(id::NOISE), self.p.get(id::CRACKLE));
            let noisy = open > 0.0 && (noise > 0.0 || crackle > 0.0);

            self.silent = if peak >= SILENCE {
                0
            } else {
                self.silent.saturating_add(1)
            };
            if self.silent > rest_after && !noisy {
                for ch in 0..2 {
                    if let Some(o) = io.output(ch).get_mut(i) {
                        *o = 0.0;
                    }
                }
                continue;
            }

            let drive = self.p.get(id::DRIVE);
            self.drive.set(drive);
            let warmth = (drive / DRIVE_FADE).min(1.0);
            let low_cut = self.p.get(id::LOW_CUT);
            if low_cut != self.low_cut_hz {
                self.low_cut_hz = low_cut;
                self.low_cut
                    .iter_mut()
                    .for_each(|f| f.set(low_cut, FLAT, sr));
            }
            self.high_cut.set(self.p.get(id::HIGH_CUT), sr);
            let dust = if noisy {
                self.dust.next(noise, crackle, 1.0 / sr).map(|v| v * open)
            } else {
                [0.0; 2]
            };
            let mix = self.p.get(id::MIX);
            let gain = mix * self.output.at(self.p.get(id::OUTPUT));
            // The sample written last is one sample back.
            let still = latency + 1.0;
            let delay = still
                + wow * sin_turns(self.phase[0] as f32)
                + flutter * sin_turns(self.phase[1] as f32);
            for ch in 0..2 {
                let mut y = x[ch];
                if warmth > 0.0 {
                    y += (self.saturation[ch].process(y, &self.drive, vinyl) - y) * warmth;
                }
                self.wet[ch].push(y);
                self.dry[ch].push(x[ch]);
                let y = self.wet[ch].read_cubic(delay);
                let y = self.low_cut[ch].process(y, FilterMode::HighPass);
                let y = self.high_cut.process(ch, y) + dust[ch];
                if let Some(o) = io.output(ch).get_mut(i) {
                    *o = self.dry[ch].read(still) * (1.0 - mix) + y * gain;
                }
            }
        }
    }

    fn reset(&mut self) {
        self.saturation = Default::default();
        for line in self.wet.iter_mut().chain(&mut self.dry) {
            line.clear();
        }
        self.phase = [0.0; 2];
        self.low_cut.iter_mut().for_each(Svf::reset);
        self.high_cut.reset();
        self.dust.random = Noise::default();
        self.dust.hiss = [[0.0; 2]; 2];
        self.dust.click = [[0.0; 2]; 2];
        self.open = 0.0;
        self.quiet = usize::MAX;
        self.silent = usize::MAX;
    }

    fn params(&self) -> &[ParamInfo] {
        &PARAMS
    }

    fn set_param(&mut self, id: ParamId, value: f32) {
        self.p.set(id, value);
    }
}
