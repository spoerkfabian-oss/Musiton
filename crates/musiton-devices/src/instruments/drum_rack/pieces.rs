//! The synthesized pad sounds of the drum rack, one voice each. The recipes follow the
//! drum synth (`drums.rs`), but every voice has its own phases and filters so pads can
//! play the same sound tuned differently. They are copies on purpose: the drum synth
//! shares its oscillators between pieces and its golden renders must not change.

use crate::shade::Shade;
use std::sync::Arc;

use musiton_core::audio::AudioData;
use musiton_dsp::filter::{FilterMode, Svf};
use musiton_dsp::osc::{sin_turns, BlepOsc, Wave};

use super::params::sound;

/// Square-wave partials of the metallic hi-hat and cymbal sound (Hz).
const METAL: [f32; 6] = [205.3, 304.4, 369.6, 522.7, 540.0, 800.0];
/// Frames over which the end of a sample fades out.
const END_FADE: f64 = 64.0;
/// Loudness below which a voice counts as silent.
const SILENT: f32 = 1e-5;

/// How a sound is made.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Kind {
    #[default]
    Off,
    Sample,
    Kick,
    Snare,
    Clap,
    Rim,
    Hat,
    Crash,
    Ride,
    Tom,
    Cowbell,
}

/// Fixed settings of one sound.
#[derive(Debug, Clone, Copy, Default)]
struct Recipe {
    kind: Kind,
    /// Base pitch or filter frequency (Hz).
    hz: f32,
    /// Seconds to −60 dB.
    decay: f32,
    /// Kick pitch sweep / snare body share.
    punch: f32,
    /// Kick click.
    click: f32,
    /// Output gain.
    gain: f32,
}

const fn r(kind: Kind, hz: f32, decay: f32, punch: f32, click: f32, gain: f32) -> Recipe {
    Recipe {
        kind,
        hz,
        decay,
        punch,
        click,
        gain,
    }
}

fn recipe(s: u8) -> Recipe {
    use Kind::*;
    match s {
        sound::SAMPLE => r(Sample, 0.0, 1.0, 0.0, 0.0, 1.0),
        sound::KICK => r(Kick, 52.0, 0.45, 0.6, 0.3, 1.0),
        sound::KICK_808 => r(Kick, 45.0, 1.2, 0.3, 0.1, 1.0),
        sound::KICK_HARD => r(Kick, 60.0, 0.3, 1.0, 0.7, 1.0),
        sound::SNARE => r(Snare, 185.0, 0.22, 0.4, 0.0, 1.0),
        sound::SNARE_TIGHT => r(Snare, 220.0, 0.15, 0.55, 0.0, 1.0),
        sound::CLAP => r(Clap, 1_200.0, 0.25, 0.0, 0.0, 2.0),
        sound::RIM => r(Rim, 1_700.0, 0.03, 0.0, 0.0, 1.0),
        sound::CLOSED_HAT => r(Hat, 8_000.0, 0.06, 0.0, 0.0, 3.0),
        sound::PEDAL_HAT => r(Hat, 6_500.0, 0.03, 0.0, 0.0, 3.0),
        sound::OPEN_HAT => r(Hat, 8_000.0, 0.5, 0.0, 0.0, 3.0),
        sound::TOM_LOW => r(Tom, 90.0, 0.5, 0.0, 0.0, 1.0),
        sound::TOM_MID => r(Tom, 125.0, 0.45, 0.0, 0.0, 1.0),
        sound::TOM_HIGH => r(Tom, 165.0, 0.4, 0.0, 0.0, 1.0),
        sound::CRASH => r(Crash, 4_500.0, 1.5, 0.0, 0.0, 2.0),
        sound::RIDE => r(Ride, 5_200.0, 1.8, 0.0, 0.0, 1.6),
        sound::COWBELL => r(Cowbell, 800.0, 0.35, 0.0, 0.0, 1.0),
        _ => Recipe::default(),
    }
}

/// Whether `kind` makes sound with the pad's `sample` (a file needs frames and a rate).
pub(super) fn playable_sound(sound: u8, sample: Option<&Arc<AudioData>>) -> bool {
    playable(recipe(sound).kind, sample)
}

fn playable(kind: Kind, sample: Option<&Arc<AudioData>>) -> bool {
    match kind {
        Kind::Off => false,
        Kind::Sample => sample.is_some_and(|a| a.frames() > 0 && a.sample_rate > 0),
        _ => true,
    }
}

/// What a voice reads each sample.
#[derive(Debug, Clone, Copy)]
pub(super) struct Inputs {
    /// White noise shared by every voice.
    pub noise: f32,
    /// Pitch factor of the pad's Tune.
    pub ratio: f32,
    /// The pad's Decay factor.
    pub decay: f32,
    /// Sample rate.
    pub sr: f32,
    /// Fade per sample of a choked voice.
    pub fade_step: f32,
}

/// One sounding hit of a pad.
#[derive(Debug, Clone, Default)]
pub(super) struct Voice {
    /// Pad index.
    pub pad: usize,
    /// Choke group it was hit in (0 = none).
    pub group: u8,
    /// Order of the hit (higher = newer).
    pub serial: u64,
    /// Its pan and filter.
    pub shade: Shade,
    recipe: Recipe,
    amp: f32,
    level: f32,
    vel: f32,
    /// Samples since the hit.
    age: u32,
    phase: [f32; 2],
    f1: Svf,
    f2: Svf,
    metal: [BlepOsc; 6],
    /// Sample read position (frames) and the file's rate against the engine's.
    pos: f64,
    rate: f64,
    /// 1 while playing; falls to 0 once choked.
    fade: f32,
    fading: bool,
    on: bool,
}

impl Voice {
    /// Whether it sounds.
    pub fn is_on(&self) -> bool {
        self.on
    }

    /// Starts `sound` at velocity `vel` (0–1); `ratio` is the pitch factor, `sample` the
    /// pad's file. Off pads and Sample pads without a file leave the voice as it is.
    #[allow(clippy::too_many_arguments)]
    pub fn trigger(
        &mut self,
        pad: usize,
        group: u8,
        serial: u64,
        sound: u8,
        vel: f32,
        ratio: f32,
        sr: f32,
        sample: Option<&Arc<AudioData>>,
    ) {
        let rc = recipe(sound);
        if !playable(rc.kind, sample) {
            return;
        }
        self.on = true;
        self.pad = pad;
        self.group = group;
        self.serial = serial;
        self.shade = Shade::default();
        self.recipe = rc;
        self.amp = 1.0;
        self.level = 0.0;
        self.vel = 0.3 + 0.7 * vel.clamp(0.0, 1.0);
        self.age = 0;
        self.phase = [0.0; 2];
        self.fade = 1.0;
        self.fading = false;
        self.pos = 0.0;
        self.rate = sample.map_or(1.0, |a| f64::from(a.sample_rate) / f64::from(sr.max(1.0)));
        self.f1.reset();
        self.f2.reset();
        let max = sr * 0.45;
        let hz = (rc.hz * ratio).min(max);
        match rc.kind {
            Kind::Snare => self.f1.set((1_800.0 * ratio).min(max), 0.1, sr),
            Kind::Clap => self.f1.set(hz, 0.4, sr),
            Kind::Hat => {
                self.f1.set(hz, 0.3, sr);
                self.f2.set((6_000.0 * ratio).min(max), 0.0, sr);
            }
            Kind::Crash => self.f1.set(hz, 0.1, sr),
            Kind::Ride => {
                self.f1.set(hz, 0.5, sr);
                self.f2.set((2_500.0 * ratio).min(max), 0.0, sr);
            }
            Kind::Cowbell => self.f1.set(hz, 0.5, sr),
            _ => {}
        }
    }

    /// Fades the voice out quickly (a choke or a new hit on its pad).
    pub fn choke(&mut self) {
        self.fading = true;
    }

    /// Next stereo sample (before pan and level); `sample` is the pad's file.
    pub fn next(&mut self, x: &Inputs, sample: Option<&AudioData>) -> (f32, f32) {
        if !self.on {
            return (0.0, 0.0);
        }
        let rc = self.recipe;
        let sr = x.sr;
        let age = self.age as f32 / sr;
        self.age = self.age.saturating_add(1);
        let (l, r) = if rc.kind == Kind::Sample {
            self.sample(x, sample)
        } else {
            let coef = (-6.9 / (rc.decay * x.decay * sr).max(1.0)).exp();
            self.amp *= coef;
            let y = self.synth(rc, x, age);
            (y, y)
        };
        self.level += (self.amp - self.level) * 0.35;
        let mut g = self.level * self.vel * rc.gain;
        if self.fading {
            self.fade -= x.fade_step;
            if self.fade <= 0.0 {
                self.on = false;
                return (0.0, 0.0);
            }
            g *= self.fade;
        }
        if self.amp < SILENT && self.level < SILENT {
            self.on = false;
        }
        (l * g, r * g)
    }

    fn sample(&mut self, x: &Inputs, audio: Option<&AudioData>) -> (f32, f32) {
        let Some(a) = audio else {
            self.on = false;
            return (0.0, 0.0);
        };
        let len = a.frames();
        let i = self.pos as usize;
        if i >= len {
            self.on = false;
            return (0.0, 0.0);
        }
        let frac = (self.pos - i as f64) as f32;
        // Past the last frame the file reads as silence, so its end glides to zero.
        let read = |ch: &Vec<f32>| {
            let s0 = ch.get(i).copied().unwrap_or(0.0);
            let s1 = ch.get(i + 1).copied().unwrap_or(0.0);
            s0 + (s1 - s0) * frac
        };
        // The last frames fade out, so a file that does not end at zero does not click.
        let tail = ((len as f64 - self.pos) / END_FADE).min(1.0) as f32;
        let l = a.channels.first().map_or(0.0, read) * tail;
        let r = a.channels.get(1).map_or(l, |c| read(c) * tail);
        self.pos += self.rate * f64::from(x.ratio);
        // Shorter than the file: fade to −60 dB at `decay × length`.
        if x.decay < 1.0 {
            let secs = len as f32 / (self.rate as f32 * x.sr) * x.decay;
            self.amp *= (-6.9 / (secs * x.sr).max(1.0)).exp();
        }
        (l, r)
    }

    fn synth(&mut self, rc: Recipe, x: &Inputs, age: f32) -> f32 {
        let sr = x.sr;
        let t = x.ratio;
        let noise = x.noise;
        match rc.kind {
            Kind::Kick => {
                // Pitch falls from up to 7× the tune to the tune within ~40 ms.
                let sweep = 1.0 + 6.0 * rc.punch * (-age / 0.012).exp();
                self.phase[0] = (self.phase[0] + rc.hz * t * sweep / sr).fract();
                let click = rc.click * noise * (-age / 0.002).exp();
                (sin_turns(self.phase[0]) * 1.4 + click).tanh()
            }
            Kind::Snare => {
                let hz = rc.hz * t * (1.0 + 0.5 * (-age / 0.01).exp());
                for (ph, k) in self.phase.iter_mut().zip([1.0, 1.6]) {
                    *ph = (*ph + hz * k / sr).fract();
                }
                let body = (sin_turns(self.phase[0]) + 0.6 * sin_turns(self.phase[1]))
                    * (-age / (rc.decay * x.decay * 0.35)).exp();
                let rattle = self.f1.process(noise, FilterMode::HighPass);
                body * rc.punch + rattle * (1.0 - 0.5 * rc.punch)
            }
            Kind::Clap => {
                // Three quick claps (10 ms apart) before the tail.
                let burst = if age < 0.03 {
                    (-(age / 0.01).fract() * 8.0).exp() * 2.0
                } else {
                    1.0
                };
                self.f1.process(noise, FilterMode::BandPass) * burst
            }
            Kind::Rim => sin_turns(age * rc.hz * t) + 0.3 * noise,
            Kind::Hat => {
                let m = self.metal(t, sr);
                let y = self.f1.process(m + 0.3 * noise, FilterMode::BandPass);
                self.f2.process(y, FilterMode::HighPass)
            }
            Kind::Crash => {
                let m = self.metal(t, sr);
                self.f1.process(m * 0.6 + noise * 0.6, FilterMode::HighPass)
            }
            Kind::Ride => {
                // Metal through a ringing band plus a little bell ping.
                let m = self.metal(t, sr);
                self.phase[0] = (self.phase[0] + 1_150.0 * t / sr).fract();
                let ping = sin_turns(self.phase[0]) * 0.25 * (-age / 0.25).exp();
                let y = self.f1.process(m * 0.8 + noise * 0.2, FilterMode::BandPass);
                self.f2.process(y, FilterMode::HighPass) + ping
            }
            Kind::Tom => {
                let hz = rc.hz * t * (1.0 + 0.3 * (-age / 0.03).exp());
                self.phase[0] = (self.phase[0] + hz / sr).fract();
                sin_turns(self.phase[0])
            }
            Kind::Cowbell => {
                let y: f32 = self
                    .metal
                    .iter_mut()
                    .zip([540.0, 800.0])
                    .map(|(o, hz)| o.next_sample(Wave::Square, (hz * t / sr).min(0.45)))
                    .sum();
                self.f1.process(y, FilterMode::BandPass)
            }
            Kind::Off | Kind::Sample => 0.0,
        }
    }

    fn metal(&mut self, t: f32, sr: f32) -> f32 {
        self.metal
            .iter_mut()
            .zip(METAL)
            .map(|(o, hz)| o.next_sample(Wave::Square, (hz * 1.7 * t / sr).min(0.45)))
            .sum::<f32>()
            / 6.0
    }
}
