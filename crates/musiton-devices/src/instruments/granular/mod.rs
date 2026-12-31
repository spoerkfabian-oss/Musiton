//! Granular instrument: every note plays a cloud of short grains out of a sound (a sample,
//! or one of the built-in sounds while none is loaded). Each grain is a windowed piece from
//! around a place that wanders through the sound, so its time and its pitch are independent.

mod presets;
mod sounds;

use std::sync::Arc;

use musiton_core::audio::AudioData;
use musiton_core::ids::ParamId;
use musiton_core::params::ParamInfo;
use musiton_dsp::env::Adsr;
use musiton_dsp::filter::{FilterMode, Svf};
use musiton_dsp::osc::{sin_turns, Noise};
use musiton_dsp::resample::Mipmap;
use musiton_engine::node::{AudioIo, AudioNode, Event, ProcessContext};

use crate::shade::Shade;
use crate::voices::{handle_event, split_block, Params, Tune, Voice, Voices};
pub use presets::PRESETS;

/// Number of voices.
const VOICES: usize = 10;
/// Grains a voice can play at once.
const GRAINS: usize = 14;
/// Most grains over each other on average (longer ones start less often).
const MAX_OVERLAP: f32 = 12.0;
/// Shortest fade at a grain's ends in seconds.
const MIN_FADE: f32 = 0.0015;
/// Farthest random place of a grain, in seconds.
const SPRAY: f32 = 0.6;
/// Output headroom.
const HEADROOM: f32 = 0.85;

/// Options of the grain rate, with their length in beats (0 = by the density).
const SYNC: &[&str] = &["Free", "1/4", "1/8", "1/8 triplet", "1/16", "1/32"];
const SYNC_BEATS: [f64; 6] = [0.0, 1.0, 0.5, 1.0 / 3.0, 0.25, 0.125];

/// Parameter ids.
#[allow(missing_docs)]
pub mod id {
    pub const SOUND: u64 = 0;
    pub const ROOT: u64 = 1;
    pub const TUNE: u64 = 2;
    pub const POSITION: u64 = 3;
    pub const SPEED: u64 = 4;
    pub const SPRAY: u64 = 5;
    pub const SIZE: u64 = 6;
    pub const DENSITY: u64 = 7;
    pub const SYNC: u64 = 8;
    pub const SHAPE: u64 = 9;
    pub const PITCH_SPREAD: u64 = 10;
    pub const OCTAVES: u64 = 11;
    pub const REVERSE: u64 = 12;
    pub const WIDTH: u64 = 13;
    pub const CUTOFF: u64 = 14;
    pub const RESONANCE: u64 = 15;
    pub const ATTACK: u64 = 16;
    pub const DECAY: u64 = 17;
    pub const SUSTAIN: u64 = 18;
    pub const RELEASE: u64 = 19;
    pub const VELOCITY: u64 = 20;
    pub const VOLUME: u64 = 21;
}

/// The titled boxes the knobs are drawn in.
const GROUPS: &[(&str, &[u64])] = &[
    ("Sound", &[id::SOUND, id::ROOT, id::TUNE]),
    ("Place", &[id::POSITION, id::SPEED, id::SPRAY]),
    ("Grains", &[id::SIZE, id::DENSITY, id::SYNC, id::SHAPE]),
    (
        "Chance",
        &[id::PITCH_SPREAD, id::OCTAVES, id::REVERSE, id::WIDTH],
    ),
    ("Filter", &[id::CUTOFF, id::RESONANCE]),
    (
        "Envelope",
        &[id::ATTACK, id::DECAY, id::SUSTAIN, id::RELEASE],
    ),
    ("Output", &[id::VELOCITY, id::VOLUME]),
];

/// All parameters (index = id).
pub const PARAMS: [ParamInfo; 22] = musiton_core::params::grouped(
    [
        ParamInfo::choice(id::SOUND, "Sound", sounds::SOUNDS, 0),
        ParamInfo::new(id::ROOT, "Root key", 0.0, 127.0, 60.0).int(),
        ParamInfo::new(id::TUNE, "Tune", -24.0, 24.0, 0.0).unit("st"),
        ParamInfo::new(id::POSITION, "Position", 0.0, 1.0, 0.1),
        ParamInfo::new(id::SPEED, "Speed", -2.0, 2.0, 0.25).unit("×"),
        ParamInfo::new(id::SPRAY, "Spray", 0.0, 1.0, 0.1),
        ParamInfo::new(id::SIZE, "Grain size", 0.01, 0.5, 0.12)
            .log()
            .unit("s"),
        ParamInfo::new(id::DENSITY, "Density", 1.0, 200.0, 40.0)
            .log()
            .unit("/s"),
        ParamInfo::choice(id::SYNC, "Grain rate", SYNC, 0),
        ParamInfo::new(id::SHAPE, "Hardness", 0.0, 1.0, 0.0),
        ParamInfo::new(id::PITCH_SPREAD, "Pitch spread", 0.0, 12.0, 0.0).unit("st"),
        ParamInfo::new(id::OCTAVES, "Octaves", 0.0, 1.0, 0.0),
        ParamInfo::new(id::REVERSE, "Reverse", 0.0, 1.0, 0.0),
        ParamInfo::new(id::WIDTH, "Width", 0.0, 1.0, 0.6),
        ParamInfo::new(id::CUTOFF, "Cutoff", 40.0, 18_000.0, 12_000.0)
            .log()
            .unit("Hz"),
        ParamInfo::new(id::RESONANCE, "Resonance", 0.0, 0.95, 0.0),
        ParamInfo::new(id::ATTACK, "Attack", 0.001, 5.0, 0.03)
            .log()
            .unit("s"),
        ParamInfo::new(id::DECAY, "Decay", 0.01, 5.0, 0.5)
            .log()
            .unit("s"),
        ParamInfo::new(id::SUSTAIN, "Sustain", 0.0, 1.0, 1.0),
        ParamInfo::new(id::RELEASE, "Release", 0.01, 10.0, 0.4)
            .log()
            .unit("s"),
        ParamInfo::new(id::VELOCITY, "Velocity", 0.0, 1.0, 0.6),
        ParamInfo::new(id::VOLUME, "Volume", 0.0, 1.0, 0.7),
    ],
    GROUPS,
);

/// A sound prepared for grains (built off the audio thread).
#[derive(Debug, Clone, Default)]
struct Source {
    channels: Vec<Mipmap>,
    rate: f64,
    len: usize,
}

impl Source {
    fn builtin(x: &[f32], rate: f32) -> Self {
        Self {
            channels: vec![Mipmap::new(x)],
            rate: f64::from(rate),
            len: x.len(),
        }
    }

    fn of(audio: &AudioData) -> Self {
        let channels = audio.channels.iter().take(2);
        Self {
            channels: channels.map(|c| Mipmap::new(c)).collect(),
            rate: f64::from(audio.sample_rate.max(1)),
            len: audio.frames(),
        }
    }

    #[inline]
    fn read(&self, channel: usize, pos: f64, level: usize) -> f32 {
        let m = self.channels.get(channel).or(self.channels.first());
        m.map_or(0.0, |m| m.read_level(pos, level))
    }
}

/// One grain. All it needs is fixed when it starts, so turning a knob never clicks.
#[derive(Debug, Clone, Copy, Default)]
struct Grain {
    /// Which built-in sound it plays (when no sample is loaded).
    sound: usize,
    /// Place in the sound, and its step per sample (negative = backwards).
    pos: f64,
    step: f64,
    /// Octave level of the sound that suits the step.
    level: usize,
    /// Samples played, and its length.
    age: f32,
    len: f32,
    /// One over the length of its fades.
    fade: f32,
    left: f32,
    right: f32,
}

#[derive(Debug, Clone, Default)]
struct GrainVoice {
    tune: Tune,
    /// Its pan and filter.
    shade: Shade,
    env: Adsr,
    key: f32,
    /// By its velocity; taken over by the grains that start.
    gain: f32,
    /// How far it has wandered from "Position", in samples of the sound.
    head: f64,
    /// Samples until the next grain.
    wait: f64,
    grains: [Option<Grain>; GRAINS],
    filters: [Svf; 2],
}

impl Voice for GrainVoice {
    fn tune(&mut self) -> &mut Tune {
        &mut self.tune
    }

    fn shade(&mut self) -> &mut Shade {
        &mut self.shade
    }

    fn release(&mut self) {
        self.env.gate_off();
    }

    fn is_active(&self) -> bool {
        self.env.is_active()
    }
}

/// The granular node (no inputs, stereo out).
#[derive(Debug)]
pub struct Granular {
    p: Params<22>,
    voices: Voices<GrainVoice>,
    /// The loaded sample.
    sample: Option<Source>,
    builtin: &'static [Source],
    noise: Noise,
    filter: Svf,
    sample_rate: f32,
}

impl Granular {
    /// Plays `sample`, or the built-in sounds without one. Not for the audio thread.
    pub fn new(sample: Option<&Arc<AudioData>>) -> Self {
        let sample = sample.map(|a| Source::of(a)).filter(|s| s.len > 0);
        Self {
            p: Params::new(&PARAMS),
            voices: Voices::default(),
            sample,
            builtin: sounds::all(),
            noise: Noise::default(),
            filter: Svf::default(),
            sample_rate: 48_000.0,
        }
    }

    fn note_on(&mut self, key: u8, vel: f32) {
        let sens = self.p.target(id::VELOCITY);
        let Some(v) = self.voices.note_on(key) else {
            return;
        };
        if !v.env.is_active() {
            v.grains = [None; GRAINS];
            v.filters.iter_mut().for_each(Svf::reset);
        }
        v.key = f32::from(key);
        v.gain = 1.0 - sens + sens * vel;
        v.head = 0.0;
        v.wait = 0.0;
        v.env.gate_on();
    }

    fn render(&mut self, ctx: &ProcessContext, io: &mut AudioIo, from: usize, to: usize) {
        let sr = self.sample_rate;
        let env = [id::ATTACK, id::DECAY, id::SUSTAIN, id::RELEASE].map(|i| self.p.target(i));
        for v in self.voices.all() {
            v.env.set(env[0], env[1], env[2], env[3], sr);
        }
        let gain = self.voices.controllers.gain();
        for i in from..to {
            self.p.tick();
            let sounding = self.voices.sounding();
            if sounding {
                let (cutoff, res) = (self.p.get(id::CUTOFF), self.p.get(id::RESONANCE));
                self.filter.set(cutoff, res, sr);
            }
            let mut out = [0.0_f32; 2];
            for v in self.voices.active() {
                v.tune.tick();
                let sound = self.p.index(id::SOUND);
                let source = self.sample.as_ref().or(self.builtin.get(sound));
                let Some(source) = source else {
                    continue;
                };
                if v.wait <= 0.0 {
                    let beat = SYNC_BEATS.get(self.p.index(id::SYNC)).copied();
                    let every = beat.filter(|b| *b > 0.0).map(|b| {
                        let pos = ctx.sample_pos as f64 + i as f64;
                        let tick = ctx.tempo.sample_to_tick(pos, f64::from(sr));
                        (b * 60.0 / ctx.tempo.bpm_at(tick)) as f32
                    });
                    let own = self.sample.is_some();
                    v.start_grain(source, sound, own, &self.p, every, &mut self.noise, sr);
                }
                v.wait -= 1.0;
                v.head += f64::from(self.p.get(id::SPEED)) * source.rate / f64::from(sr);
                let dry = v.grains(self.sample.as_ref(), self.builtin);
                let level = v.env.next_value();
                let mut sides = [0.0_f32; 2];
                for ((o, x), filter) in sides.iter_mut().zip(dry).zip(&mut v.filters) {
                    filter.set_like(&self.filter);
                    *o = filter.process(x, FilterMode::LowPass) * level;
                }
                for (o, x) in out.iter_mut().zip(v.shade.stereo(sides, sr)) {
                    *o += x;
                }
            }
            let k = HEADROOM * self.p.get(id::VOLUME) * gain;
            for (ch, x) in out.into_iter().enumerate() {
                if let Some(o) = io.output(ch).get_mut(i) {
                    *o = x * k;
                }
            }
        }
    }
}

impl GrainVoice {
    /// Starts the next grain; `every` = seconds between two (`None` = by the density).
    #[allow(clippy::too_many_arguments)]
    fn start_grain(
        &mut self,
        source: &Source,
        sound: usize,
        own: bool,
        p: &Params<22>,
        every: Option<f32>,
        noise: &mut Noise,
        sr: f32,
    ) {
        // Always the same number of random values, whatever the knobs say.
        let [place, pitch, octave, reverse, pan] = [(); 5].map(|()| noise.next_sample());
        let root = if own { p.target(id::ROOT) } else { 60.0 };
        let mut semis =
            self.key - root + p.get(id::TUNE) + self.tune.now + pitch * p.get(id::PITCH_SPREAD);
        if octave * 0.5 + 0.5 < p.get(id::OCTAVES) {
            semis += 12.0;
        }
        let ratio = f64::from(semis / 12.0).exp2() * source.rate / f64::from(sr);
        let total = source.len as f64;
        // It must fit into the sound.
        let size = p.get(id::SIZE).min((total * 0.9 / ratio) as f32 / sr);
        let every = every
            .unwrap_or_else(|| 1.0 / p.get(id::DENSITY).max(0.1))
            .max(size / MAX_OVERLAP);
        self.wait += f64::from((every * sr).max(1.0));
        let len = (size * sr).max(8.0);
        let span = f64::from(len) * ratio;

        let spray = f64::from(place * p.get(id::SPRAY) * SPRAY) * source.rate;
        // The same place for every pitch: a part of the whole, wrapped at the ends.
        let position = f64::from(p.get(id::POSITION).min(0.999));
        let at = (position + (self.head + spray) / total).rem_euclid(1.0);
        let start = 1.0 + at * (total - span - 2.0).max(1.0);
        let backwards = reverse * 0.5 + 0.5 < p.get(id::REVERSE);
        let (pos, step) = if backwards {
            (start + span, -ratio)
        } else {
            (start, ratio)
        };

        let min_fade = (MIN_FADE * sr / len).min(0.5);
        let fade = (0.5 * (1.0 - p.get(id::SHAPE))).max(min_fade);
        // Grains over each other add up like noise.
        let gain = self.gain / (size / every).max(1.0).sqrt();
        let side = pan * p.get(id::WIDTH);
        let grain = Grain {
            sound,
            pos,
            step,
            level: Mipmap::level(ratio),
            age: 0.0,
            len,
            fade: 1.0 / (fade * len),
            left: gain * (1.0 - side).min(1.0),
            right: gain * (1.0 + side).min(1.0),
        };
        if let Some(slot) = self.grains.iter_mut().find(|g| g.is_none()) {
            *slot = Some(grain);
        }
    }

    /// The next sample of all its grains.
    #[inline]
    fn grains(&mut self, sample: Option<&Source>, builtin: &[Source]) -> [f32; 2] {
        let mut out = [0.0_f32; 2];
        for slot in &mut self.grains {
            let Some(g) = slot else { continue };
            let Some(source) = sample.or(builtin.get(g.sound)) else {
                *slot = None;
                continue;
            };
            // Distance to the nearer end, in fades: 0 … 1, along a raised cosine.
            let edge = (g.age.min(g.len - g.age) * g.fade).clamp(0.0, 1.0);
            let window = 0.5 - 0.5 * sin_turns(0.25 + 0.5 * edge);
            let l = source.read(0, g.pos, g.level) * window;
            let r = if source.channels.len() > 1 {
                source.read(1, g.pos, g.level) * window
            } else {
                l
            };
            out[0] += l * g.left;
            out[1] += r * g.right;
            g.pos += g.step;
            g.age += 1.0;
            if g.age >= g.len {
                *slot = None;
            }
        }
        out
    }
}

impl AudioNode for Granular {
    fn is_idle(&self) -> bool {
        !self.voices.sounding()
    }

    fn skip(&mut self, ctx: &ProcessContext) {
        self.p.skip(ctx.frames);
    }

    fn num_inputs(&self) -> usize {
        0
    }

    fn num_outputs(&self) -> usize {
        2
    }

    fn prepare(&mut self, sample_rate: f32, _max_block: usize) {
        self.sample_rate = sample_rate;
        self.voices.prepare(VOICES);
        self.p.prepare(sample_rate);
    }

    fn process(&mut self, ctx: &ProcessContext, io: &mut AudioIo, events: &[Event]) {
        let n = io.frames();
        split_block(
            self,
            n,
            events,
            |s, from, to| s.render(ctx, io, from, to),
            |s, kind| {
                if let Some((key, vel)) = handle_event(&mut s.voices, &mut s.p, kind) {
                    s.note_on(key, vel);
                }
            },
        );
    }

    fn reset(&mut self) {
        for v in self.voices.all() {
            *v = GrainVoice::default();
        }
        self.noise = Noise::default();
    }

    fn params(&self) -> &[ParamInfo] {
        &PARAMS
    }

    fn set_param(&mut self, id: ParamId, value: f32) {
        self.p.set(id, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_core::{MeterSegment, TempoMap};
    use musiton_engine::node::EventKind;

    const SR: usize = 48_000;

    fn sine(hz: f32, secs: f32) -> Arc<AudioData> {
        let n = (SR as f32 * secs) as usize;
        let x = (0..n).map(|i| 0.5 * (std::f32::consts::TAU * hz * i as f32 / SR as f32).sin());
        Arc::new(AudioData {
            sample_rate: SR as u32,
            channels: vec![x.collect()],
        })
    }

    fn play(
        sample: Option<&Arc<AudioData>>,
        settings: &[(u64, f32)],
        key: u8,
        block: usize,
        frames: usize,
    ) -> [Vec<f32>; 2] {
        let mut g = Granular::new(sample);
        for &(i, v) in settings {
            g.set_param(ParamId(i), v);
        }
        g.prepare(SR as f32, block);
        let tempo = TempoMap::constant(120.0);
        let mut out = [Vec::new(), Vec::new()];
        while out[0].len() < frames {
            let pos = out[0].len();
            let n = block.min(frames - pos);
            let mut part = vec![vec![0.0; n]; 2];
            let ctx = ProcessContext {
                sample_rate: SR as f32,
                frames: n,
                playing: true,
                sample_pos: pos as u64,
                tempo: &tempo,
                meter: MeterSegment::default(),
                key: None,
                metronome: None,
                inputs: &[],
                recording: false,
                punch: None,
                live_midi: &[],
            };
            let kind = EventKind::NoteOn {
                ch: 0,
                key,
                vel: 1.0,
            };
            let on = [Event { offset: 0, kind }];
            let events = if pos == 0 { &on[..] } else { &[] };
            g.process(&ctx, &mut AudioIo::new(&[], &mut part, n), events);
            for (all, new) in out.iter_mut().zip(part) {
                all.extend(new);
            }
        }
        out
    }

    fn level(x: &[f32], hz: f32) -> f32 {
        let (mut re, mut im) = (0.0_f32, 0.0_f32);
        for (i, s) in x.iter().enumerate() {
            let at = i as f32 / SR as f32;
            let window = sin_turns(0.5 * i as f32 / x.len() as f32);
            re += s * window * sin_turns((at * hz).fract());
            im += s * window * sin_turns((at * hz + 0.25).fract());
        }
        re.hypot(im)
    }

    const PLAIN: [(u64, f32); 3] = [(id::SPRAY, 0.0), (id::SPEED, 1.0), (id::WIDTH, 0.0)];

    #[test]
    fn it_plays_its_sample_at_the_pitch_of_the_key() {
        let s = sine(440.0, 1.0);
        for (key, hz) in [(60, 440.0), (72, 880.0), (53, 293.66)] {
            let out = play(Some(&s), &PLAIN, key, 256, SR);
            let at = level(&out[0][9_600..], hz);
            for off in [0.7, 1.4, 0.5, 2.0] {
                assert!(at > 5.0 * level(&out[0][9_600..], hz * off), "{key} {off}");
            }
        }
        // Another root key, and the pitch of the sample no longer depends on its speed.
        let settings = [(id::ROOT, 72.0), (id::SPEED, 0.0), (id::SPRAY, 0.0)];
        let out = play(Some(&s), &settings, 72, 256, SR);
        assert!(level(&out[0][9_600..], 440.0) > 5.0 * level(&out[0][9_600..], 880.0));
    }

    #[test]
    fn a_held_note_goes_on_after_the_end_of_the_sample() {
        let s = sine(300.0, 0.3);
        for speed in [2.0, -2.0] {
            let out = play(Some(&s), &[(id::SPEED, speed)], 60, 256, 3 * SR);
            for part in out[0][4_800..].chunks_exact(4_800) {
                let peak = part.iter().fold(0.0_f32, |m, x| m.max(x.abs()));
                assert!(peak > 0.03, "{speed}: {peak}");
            }
        }
    }

    #[test]
    fn short_samples_play_without_gaps() {
        // Grains of 0.5 s do not fit into 20 ms: shorter ones come more often instead.
        let s = sine(1_000.0, 0.02);
        let out = play(Some(&s), &[(id::SIZE, 0.5)], 60, 256, SR);
        for part in out[0][9_600..].chunks_exact(480) {
            assert!(part.iter().any(|x| x.abs() > 0.02));
        }
    }

    #[test]
    fn every_key_starts_at_the_same_place() {
        // Silence, but for the second half.
        let mut s = (*sine(500.0, 1.0)).clone();
        s.channels[0][..SR / 2].fill(0.0);
        let s = Arc::new(s);
        let still = [(id::SPEED, 0.0), (id::SPRAY, 0.0), (id::SIZE, 0.05)];
        for key in [48, 60, 72] {
            for (position, sounds) in [(0.3, false), (0.7, true), (1.0, true)] {
                let settings = [still[0], still[1], still[2], (id::POSITION, position)];
                let out = play(Some(&s), &settings, key, 256, 9_600);
                let heard = out[0].iter().any(|x| x.abs() > 0.05);
                assert_eq!(heard, sounds, "{key} {position}");
            }
        }
    }

    #[test]
    fn tiny_samples_and_extreme_knobs_are_safe() {
        for len in [0.000_03, 0.001, 0.02] {
            let s = sine(1_000.0, len);
            for high in [false, true] {
                let all: Vec<(u64, f32)> = PARAMS
                    .iter()
                    .map(|p| (p.id.0, if high { p.max } else { p.min }))
                    .collect();
                for key in [0, 127] {
                    let out = play(Some(&s), &all, key, 256, 9_600);
                    assert!(out[0].iter().all(|x| x.is_finite() && x.abs() < 4.0));
                }
            }
        }
    }

    #[test]
    fn it_sounds_the_same_at_any_block_size() {
        let settings = [(id::SYNC, 4.0), (id::REVERSE, 0.5), (id::OCTAVES, 0.5)];
        let a = play(None, &settings, 57, 256, SR);
        for block in [61, 1_000] {
            assert_eq!(play(None, &settings, 57, block, SR), a, "{block}");
        }
    }

    #[test]
    fn a_grain_rate_of_an_eighth_follows_the_tempo() {
        // 120 BPM: an eighth is 0.25 s, the grains are 0.05 s long.
        let settings = [(id::SYNC, 2.0), (id::SIZE, 0.05), (id::ATTACK, 0.001)];
        let out = play(None, &settings, 60, 256, SR);
        let peak = |from: f32, to: f32| {
            let part = &out[0][(from * SR as f32) as usize..(to * SR as f32) as usize];
            part.iter().fold(0.0_f32, |m, x| m.max(x.abs()))
        };
        for k in 0..4 {
            let start = k as f32 * 0.25;
            assert!(peak(start, start + 0.05) > 0.05, "{k}");
            assert!(peak(start + 0.06, start + 0.24) < 0.01, "{k}");
        }
    }
}
