//! Sampler: plays a sample across the keyboard (root key, ADSR, loop, velocity), or in
//! drum mode one sample per key (pads).

use std::sync::Arc;

use musiton_core::audio::AudioData;
use musiton_core::ids::ParamId;
use musiton_core::params::ParamInfo;
use musiton_dsp::env::Adsr;
use musiton_dsp::resample::Mipmap;
use musiton_dsp::smooth::LinearRamp;
use musiton_engine::node::{AudioIo, AudioNode, Event, EventKind, ProcessContext};

use crate::controllers::{Change, Controllers};
use crate::shade::Shade;
use crate::voices::Tune;
use musiton_core::shade::NoteShade;

/// Number of voices.
pub const VOICES: usize = 16;
/// Shortest loop in frames.
const MIN_LOOP: f64 = 32.0;

/// Parameter ids.
#[allow(missing_docs)]
pub mod id {
    pub const ROOT: u64 = 0;
    pub const TUNE: u64 = 1;
    pub const ATTACK: u64 = 2;
    pub const DECAY: u64 = 3;
    pub const SUSTAIN: u64 = 4;
    pub const RELEASE: u64 = 5;
    pub const LOOP: u64 = 6;
    pub const LOOP_START: u64 = 7;
    pub const LOOP_END: u64 = 8;
    pub const VELOCITY: u64 = 9;
    pub const VOLUME: u64 = 10;
    pub const DRUM: u64 = 11;
}

/// The titled boxes the knobs are drawn in.
const GROUPS: &[(&str, &[u64])] = &[
    ("Sample", &[id::ROOT, id::TUNE, id::DRUM]),
    (
        "Envelope",
        &[id::ATTACK, id::DECAY, id::SUSTAIN, id::RELEASE],
    ),
    ("Loop", &[id::LOOP, id::LOOP_START, id::LOOP_END]),
    ("Output", &[id::VELOCITY, id::VOLUME]),
];

/// All parameters (index = id).
pub const PARAMS: [ParamInfo; 12] = musiton_core::params::grouped(
    [
        ParamInfo::new(id::ROOT, "Root key", 0.0, 127.0, 60.0).int(),
        ParamInfo::new(id::TUNE, "Tune", -24.0, 24.0, 0.0).unit("st"),
        ParamInfo::new(id::ATTACK, "Attack", 0.001, 5.0, 0.002)
            .log()
            .unit("s"),
        ParamInfo::new(id::DECAY, "Decay", 0.001, 5.0, 0.3)
            .log()
            .unit("s"),
        ParamInfo::new(id::SUSTAIN, "Sustain", 0.0, 1.0, 1.0),
        ParamInfo::new(id::RELEASE, "Release", 0.001, 10.0, 0.2)
            .log()
            .unit("s"),
        ParamInfo::toggle(id::LOOP, "Loop", false),
        ParamInfo::new(id::LOOP_START, "Loop start", 0.0, 1.0, 0.0),
        ParamInfo::new(id::LOOP_END, "Loop end", 0.0, 1.0, 1.0),
        ParamInfo::new(id::VELOCITY, "Velocity", 0.0, 1.0, 0.8),
        ParamInfo::new(id::VOLUME, "Volume", 0.0, 1.0, 0.8),
        ParamInfo::toggle(id::DRUM, "Drum mode", false),
    ],
    GROUPS,
);

/// Key / velocity mapping of a zone. `None` fields mean "as before": the root key is the
/// "Root key" parameter and the zone answers every key and velocity.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ZoneMap {
    /// Key played at original pitch.
    pub root: Option<u8>,
    /// Lowest key.
    pub lo_key: Option<u8>,
    /// Highest key.
    pub hi_key: Option<u8>,
    /// Lowest velocity (1-127).
    pub lo_vel: Option<u8>,
    /// Highest velocity (1-127).
    pub hi_vel: Option<u8>,
    /// Fine tune in cents.
    pub tune_cents: f32,
}

impl ZoneMap {
    fn is_mapped(&self) -> bool {
        self.root.is_some()
            || self.lo_key.is_some()
            || self.hi_key.is_some()
            || self.lo_vel.is_some()
            || self.hi_vel.is_some()
    }

    fn accepts(&self, key: u8, vel: f32) -> bool {
        let v = (vel.clamp(0.0, 1.0) * 127.0).round().max(1.0) as u8;
        (self.lo_key.unwrap_or(0)..=self.hi_key.unwrap_or(127)).contains(&key)
            && (self.lo_vel.unwrap_or(1)..=self.hi_vel.unwrap_or(127)).contains(&v)
    }
}

/// A sample prepared for playback (built off the audio thread).
#[derive(Debug, Clone)]
pub struct Zone {
    /// Root key (melodic mode) or pad key (drum mode).
    pub key: u8,
    map: ZoneMap,
    channels: Vec<Mipmap>,
    rate: f64,
    len: usize,
}

impl Zone {
    /// Prepares `audio` for the key `key`.
    pub fn new(key: u8, audio: &Arc<AudioData>) -> Self {
        Self::mapped(key, ZoneMap::default(), audio)
    }

    /// Prepares `audio` with a key / velocity mapping.
    pub fn mapped(key: u8, map: ZoneMap, audio: &Arc<AudioData>) -> Self {
        Self {
            key,
            map,
            channels: audio
                .channels
                .iter()
                .take(2)
                .map(|c| Mipmap::new(c))
                .collect(),
            rate: f64::from(audio.sample_rate.max(1)),
            len: audio.frames(),
        }
    }
}

/// The sound of a stolen voice, faded out over [`STEAL_FADE`] instead of cut off (a cut
/// in the middle of a waveform clicks).
#[derive(Debug, Clone, Default)]
struct Fade {
    shade: Shade,
    zone: usize,
    pos: f64,
    ratio: f64,
    /// Current gain (velocity × envelope level when stolen), falling to 0.
    gain: f32,
    /// Gain lost per sample.
    step: f32,
}

/// Fade-out time of a stolen voice in seconds.
const STEAL_FADE: f32 = 0.004;
/// Stolen sounds that can fade out at once (a voice stolen again while its old sound
/// still fades starts a second fade instead of cutting the first).
const FADES: usize = 2 * VOICES;

#[derive(Debug, Clone, Default)]
struct Voice {
    key: Option<u8>,
    zone: usize,
    pos: f64,
    /// Samples of the file per sample played: at the key's pitch, and as it is moved now.
    key_ratio: f64,
    ratio: f64,
    tune: Tune,
    /// Its pan and filter.
    shade: Shade,
    env: Adsr,
    gain: f32,
    age: u64,
    one_shot: bool,
    playing: bool,
    /// The key was released while the sustain pedal was down.
    pedal_held: bool,
}

/// The sampler node (no inputs, stereo out).
#[derive(Debug)]
pub struct Sampler {
    values: [f32; PARAMS.len()],
    zones: Vec<Zone>,
    voices: Vec<Voice>,
    /// Sounds of stolen voices, fading out.
    fades: [Option<Fade>; FADES],
    sample_rate: f32,
    clock: u64,
    volume: LinearRamp,
    controllers: Controllers,
    dirty: bool,
}

impl Sampler {
    /// Sampler with the given zones (first zone = the melodic sample).
    pub fn new(zones: Vec<Zone>) -> Self {
        Self {
            values: PARAMS.map(|p| p.default),
            zones,
            voices: Vec::new(),
            fades: std::array::from_fn(|_| None),
            sample_rate: 48_000.0,
            clock: 0,
            volume: LinearRamp::new(0.8, 1),
            controllers: Controllers::default(),
            dirty: true,
        }
    }

    fn v(&self, id: u64) -> f32 {
        self.values.get(id as usize).copied().unwrap_or(0.0)
    }

    fn drum(&self) -> bool {
        self.v(id::DRUM) > 0.5
    }

    fn note_on(&mut self, key: u8, vel: f32) {
        let drum = self.drum();
        let zone = if drum {
            self.zones.iter().position(|z| {
                if z.map.is_mapped() {
                    z.map.accepts(key, vel)
                } else {
                    z.key == key
                }
            })
        } else if self.zones.iter().any(|z| z.map.is_mapped()) {
            // Zones with a mapping: the first one that answers this key and velocity.
            self.zones
                .iter()
                .position(|z| z.map.is_mapped() && z.map.accepts(key, vel))
        } else {
            (!self.zones.is_empty()).then_some(0)
        };
        let Some(zone_idx) = zone else {
            return;
        };
        let Some(z) = self.zones.get(zone_idx) else {
            return;
        };
        let root = z
            .map
            .root
            .map_or(f64::from(self.v(id::ROOT).round()), f64::from);
        let semis = f64::from(z.map.tune_cents) / 100.0
            + if drum {
                f64::from(self.v(id::TUNE))
            } else {
                f64::from(key) - root + f64::from(self.v(id::TUNE))
            };
        let ratio = (semis / 12.0).exp2() * z.rate / f64::from(self.sample_rate);
        self.clock += 1;
        let idx = self.voices.iter().position(|v| !v.playing).or_else(|| {
            self.voices
                .iter()
                .enumerate()
                .min_by_key(|(_, v)| v.age)
                .map(|(i, _)| i)
        });
        let sens = self.v(id::VELOCITY);
        let clock = self.clock;
        let Some(v) = idx.and_then(|i| self.voices.get_mut(i)) else {
            return;
        };
        if v.playing {
            // A stolen voice keeps its envelope level (no jump) and restarts the sample;
            // the old sound fades out next to it, in a free fade slot (or in place of the
            // quietest fade when all are busy).
            let gain = v.gain * v.env.level();
            let fade = Fade {
                shade: v.shade.clone(),
                zone: v.zone,
                pos: v.pos,
                ratio: v.ratio,
                gain,
                step: gain / (STEAL_FADE * self.sample_rate).max(1.0),
            };
            let slot = self.fades.iter().position(Option::is_none).or_else(|| {
                (0..FADES).min_by(|&a, &b| {
                    let g = |i: usize| self.fades[i].as_ref().map_or(0.0, |f| f.gain);
                    g(a).total_cmp(&g(b))
                })
            });
            if let Some(f) = slot.and_then(|i| self.fades.get_mut(i)) {
                *f = Some(fade);
            }
        }
        v.key = Some(key);
        v.zone = zone_idx;
        v.pos = 0.0;
        (v.key_ratio, v.ratio) = (ratio, ratio);
        v.tune = Tune::default();
        v.shade = Shade::default();
        v.gain = 1.0 - sens + sens * vel;
        v.age = clock;
        v.one_shot = drum;
        v.playing = true;
        v.pedal_held = false;
        v.env.gate_on();
    }

    fn note_off(&mut self, key: u8) {
        let sustain = self.controllers.sustain;
        for v in self
            .voices
            .iter_mut()
            .filter(|v| v.key == Some(key) && !v.one_shot && !v.pedal_held)
        {
            if sustain {
                v.pedal_held = true;
            } else {
                v.key = None;
                v.env.gate_off();
            }
        }
    }

    fn shade(&mut self, key: u8, shade: NoteShade) {
        // One-shots of earlier hits may still sound.
        let of_key = |v: &&mut Voice| v.playing && v.key == Some(key) && !v.pedal_held;
        let newest = self.voices.iter_mut().filter(of_key).max_by_key(|v| v.age);
        if let Some(v) = newest {
            v.shade.set(shade);
        }
    }

    fn tune(&mut self, key: u8, semis: f32) {
        for v in self
            .voices
            .iter_mut()
            .filter(|v| v.key == Some(key) && !v.pedal_held)
        {
            v.tune.set(semis);
        }
    }

    fn controller(&mut self, number: u8, val: f32) {
        if self.controllers.set(number, val) == Change::PedalUp {
            for v in self.voices.iter_mut().filter(|v| v.pedal_held) {
                v.key = None;
                v.pedal_held = false;
                v.env.gate_off();
            }
        }
    }

    fn render(&mut self, io: &mut AudioIo, from: usize, to: usize) {
        let sr = self.sample_rate;
        if self.dirty {
            let (a, d, s, r) = (
                self.v(id::ATTACK),
                self.v(id::DECAY),
                self.v(id::SUSTAIN),
                self.v(id::RELEASE),
            );
            let drum = self.drum();
            for v in &mut self.voices {
                // Drum pads play the whole sample at full level.
                if drum {
                    v.env.set(0.0005, 5.0, 1.0, r, sr);
                } else {
                    v.env.set(a, d, s, r, sr);
                }
            }
            self.dirty = false;
        }
        let looping = self.v(id::LOOP) > 0.5 && !self.drum();
        let (ls, le) = (
            f64::from(self.v(id::LOOP_START)),
            f64::from(self.v(id::LOOP_END)),
        );
        self.volume
            .set_target(self.v(id::VOLUME) * self.controllers.gain());
        for i in from..to {
            let vol = self.volume.next_value();
            let mut out = [0.0_f32; 2];
            for slot in &mut self.fades {
                if let Some(f) = slot {
                    if let Some(z) = self.zones.get(f.zone).filter(|z| f.pos < z.len as f64) {
                        let left = z.channels.first();
                        let right = z.channels.get(1).or(left);
                        let sides = [left, right]
                            .map(|c| c.map_or(0.0, |m| m.read(f.pos, f.ratio) * f.gain));
                        for (o, x) in out.iter_mut().zip(f.shade.stereo(sides, sr)) {
                            *o += x;
                        }
                    }
                    f.pos += f.ratio;
                    f.gain -= f.step;
                    if f.gain <= 0.0 {
                        *slot = None;
                    }
                }
            }
            for v in &mut self.voices {
                if !v.playing {
                    continue;
                }
                let Some(z) = self.zones.get(v.zone) else {
                    v.playing = false;
                    continue;
                };
                if v.tune.tick() {
                    v.ratio = v.key_ratio * f64::from(v.tune.factor());
                }
                let e = v.env.next_value();
                if !v.env.is_active() || v.pos >= z.len as f64 {
                    v.playing = false;
                    v.key = None;
                    continue;
                }
                let left = z.channels.first();
                let right = z.channels.get(1).or(left);
                let sides =
                    [left, right].map(|c| c.map_or(0.0, |m| m.read(v.pos, v.ratio) * e * v.gain));
                for (o, x) in out.iter_mut().zip(v.shade.stereo(sides, sr)) {
                    *o += x;
                }
                v.pos += v.ratio;
                if looping && v.key.is_some() {
                    let len = z.len as f64;
                    let (start, end) = (ls.min(le) * len, ls.max(le) * len);
                    if end - start >= MIN_LOOP && v.pos >= end {
                        v.pos -= end - start;
                    }
                }
            }
            for (ch, y) in out.iter().enumerate() {
                if let Some(o) = io.output(ch).get_mut(i) {
                    *o = y * vol;
                }
            }
        }
    }
}

impl AudioNode for Sampler {
    fn is_idle(&self) -> bool {
        !self.voices.iter().any(|v| v.playing) && self.fades.iter().all(Option::is_none)
    }

    fn skip(&mut self, ctx: &ProcessContext) {
        self.volume
            .set_target(self.v(id::VOLUME) * self.controllers.gain());
        self.volume.skip(ctx.frames);
    }

    fn num_inputs(&self) -> usize {
        0
    }

    fn num_outputs(&self) -> usize {
        2
    }

    fn prepare(&mut self, sample_rate: f32, _max_block: usize) {
        self.sample_rate = sample_rate;
        self.voices = vec![Voice::default(); VOICES];
        self.fades = std::array::from_fn(|_| None);
        self.volume = LinearRamp::with_time(self.v(id::VOLUME), 20.0, sample_rate);
        self.dirty = true;
    }

    fn process(&mut self, _ctx: &ProcessContext, io: &mut AudioIo, events: &[Event]) {
        let n = io.frames();
        let mut pos = 0;
        for e in events {
            let at = (e.offset as usize).min(n);
            self.render(io, pos, at);
            pos = at;
            match e.kind {
                EventKind::NoteOn { key, vel, .. } => self.note_on(key, vel),
                EventKind::NoteOff { key, .. } => self.note_off(key),
                EventKind::Tune { key, semis, .. } => self.tune(key, semis),
                EventKind::Shade { key, shade, .. } => self.shade(key, shade),
                EventKind::AllNotesOff => {
                    self.controllers.sustain = false;
                    for v in &mut self.voices {
                        v.key = None;
                        v.pedal_held = false;
                        v.env.gate_off();
                    }
                }
                EventKind::Param { id, val } => self.set_param(id, val),
                EventKind::Cc { cc, val, .. } => self.controller(cc, val),
            }
        }
        self.render(io, pos, n);
    }

    fn reset(&mut self) {
        for v in &mut self.voices {
            *v = Voice::default();
        }
        self.fades = std::array::from_fn(|_| None);
        self.dirty = true;
    }

    fn params(&self) -> &[ParamInfo] {
        &PARAMS
    }

    fn set_param(&mut self, id: ParamId, value: f32) {
        if let (Some(slot), Some(info)) = (
            self.values.get_mut(id.0 as usize),
            PARAMS.get(id.0 as usize),
        ) {
            *slot = info.clamp(value);
            self.dirty = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_core::{MeterSegment, TempoMap};

    fn sine(hz: f32, secs: f32) -> Arc<AudioData> {
        let n = (48_000.0 * secs) as usize;
        Arc::new(AudioData {
            sample_rate: 48_000,
            channels: vec![(0..n)
                .map(|i| (std::f32::consts::TAU * hz * i as f32 / 48_000.0).sin() * 0.5)
                .collect()],
        })
    }

    fn render(s: &mut Sampler, events: &[Event], frames: usize) -> Vec<f32> {
        let tempo = TempoMap::default();
        let mut outs = vec![vec![0.0; frames]; 2];
        let ctx = ProcessContext {
            sample_rate: 48_000.0,
            frames,
            playing: true,
            sample_pos: 0,
            tempo: &tempo,
            meter: MeterSegment::default(),
            key: None,
            metronome: None,
            inputs: &[],
            recording: false,
            punch: None,
            live_midi: &[],
        };
        s.process(&ctx, &mut AudioIo::new(&[], &mut outs, frames), events);
        outs.swap_remove(0)
    }

    fn sampler(zones: Vec<Zone>, settings: &[(u64, f32)]) -> Sampler {
        let mut s = Sampler::new(zones);
        for &(i, v) in settings {
            s.set_param(ParamId(i), v);
        }
        s.prepare(48_000.0, 96_000);
        s
    }

    fn ev(offset: u32, key: u8, on: bool, vel: f32) -> Event {
        let kind = if on {
            EventKind::NoteOn { ch: 0, key, vel }
        } else {
            EventKind::NoteOff { ch: 0, key }
        };
        Event { offset, kind }
    }

    fn crossings(x: &[f32]) -> usize {
        x.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count()
    }

    #[test]
    fn pitch_follows_the_keyboard() {
        let z = Zone::new(60, &sine(440.0, 2.0));
        let mut s = sampler(vec![z.clone()], &[(id::VELOCITY, 0.0)]);
        let root = render(&mut s, &[ev(0, 60, true, 1.0)], 48_000);
        let mut s = sampler(vec![z], &[(id::VELOCITY, 0.0)]);
        let up = render(&mut s, &[ev(0, 72, true, 1.0)], 24_000);
        assert!((439..=441).contains(&crossings(&root)));
        assert!(
            (439..=441).contains(&crossings(&up)),
            "octave up: {}",
            crossings(&up)
        );
    }

    #[test]
    fn the_pitch_of_a_note_moves_its_sample() {
        let z = Zone::new(60, &sine(440.0, 2.0));
        let mut s = sampler(vec![z], &[(id::VELOCITY, 0.0)]);
        let tune = |offset, key, semis| Event {
            offset,
            kind: EventKind::Tune { ch: 0, key, semis },
        };
        let events = [
            ev(0, 60, true, 1.0),
            tune(0, 60, 12.0),
            tune(0, 61, 5.0),
            tune(24_000, 60, -12.0),
        ];
        let out = render(&mut s, &events, 48_000);
        let (up, down) = out.split_at(24_000);
        assert!((438..=441).contains(&crossings(up)), "{}", crossings(up));
        assert!(
            (109..=112).contains(&crossings(down)),
            "{}",
            crossings(down)
        );
    }

    #[test]
    fn mapped_zones_use_root_key_range_velocity_and_tune() {
        let lo = ZoneMap {
            root: Some(48),
            lo_key: Some(0),
            hi_key: Some(59),
            ..ZoneMap::default()
        };
        let hi = ZoneMap {
            root: Some(72),
            lo_key: Some(60),
            hi_key: Some(127),
            tune_cents: 1200.0,
            ..ZoneMap::default()
        };
        let a = sine(440.0, 2.0);
        let zones = vec![Zone::mapped(48, lo, &a), Zone::mapped(72, hi, &a)];
        let settings = [(id::VELOCITY, 0.0)];
        let hz = |key: u8| {
            let mut s = sampler(zones.clone(), &settings);
            crossings(&render(&mut s, &[ev(0, key, true, 1.0)], 48_000))
        };
        // Low zone, root 48: key 48 plays 440 Hz, key 60 would be an octave up but that is
        // the high zone (root 72, +1 octave tune): key 72 = 880 Hz.
        assert!((439..=441).contains(&hz(48)), "root 48: {}", hz(48));
        assert!((219..=221).contains(&hz(36)), "octave down: {}", hz(36));
        assert!(
            (879..=881).contains(&hz(72)),
            "tune +1200 cents: {}",
            hz(72)
        );
        // Velocity ranges: only the soft zone answers vel 0.2.
        let soft = ZoneMap {
            root: Some(60),
            hi_vel: Some(64),
            ..ZoneMap::default()
        };
        let mut s = sampler(vec![Zone::mapped(60, soft, &a)], &settings);
        let loud = render(&mut s, &[ev(0, 60, true, 1.0)], 4_800);
        assert!(loud.iter().all(|x| *x == 0.0), "velocity out of range");
        let mut s = sampler(vec![Zone::mapped(60, soft, &a)], &settings);
        let quiet = render(&mut s, &[ev(0, 60, true, 0.3)], 4_800);
        assert!(quiet.iter().any(|x| x.abs() > 0.01));
        // Key outside every range is silent.
        let narrow = ZoneMap {
            root: Some(60),
            lo_key: Some(60),
            hi_key: Some(62),
            ..ZoneMap::default()
        };
        let mut s = sampler(vec![Zone::mapped(60, narrow, &a)], &settings);
        let out = render(&mut s, &[ev(0, 70, true, 1.0)], 4_800);
        assert!(out.iter().all(|x| *x == 0.0));
    }

    #[test]
    fn a_stolen_voice_fades_out_without_a_click() {
        let z = Zone::new(60, &sine(50.0, 2.0));
        let mut s = sampler(
            vec![z],
            &[(id::VELOCITY, 0.0), (id::ATTACK, 0.0), (id::SUSTAIN, 1.0)],
        );
        // 16 voices busy; the 17th note steals the first one in the middle of its wave.
        let mut events: Vec<Event> = (0..VOICES as u32)
            .map(|i| ev(i * 100, 60, true, 1.0))
            .collect();
        events.push(ev(3_000, 60, true, 1.0));
        let out = render(&mut s, &events, 4_000);
        let step = |a: usize, b: usize| {
            out[a..b]
                .windows(2)
                .fold(0.0_f32, |m, w| m.max((w[1] - w[0]).abs()))
        };
        let normal = step(2_000, 2_990);
        let at_steal = step(2_990, 3_020);
        assert!(at_steal < 2.0 * normal, "{at_steal} vs {normal}");
    }

    #[test]
    fn a_voice_stolen_twice_in_a_row_keeps_both_fades() {
        let z = Zone::new(60, &sine(50.0, 2.0));
        let mut s = sampler(
            vec![z],
            &[(id::VELOCITY, 0.0), (id::ATTACK, 0.0), (id::SUSTAIN, 1.0)],
        );
        // 16 voices busy, then 17 notes within 3 ms: the first stolen voice is stolen
        // again while its first sound still fades. Both sounds fade out (17 fades),
        // neither is cut off.
        let mut events: Vec<Event> = (0..VOICES as u32)
            .map(|i| ev(i * 100, 60, true, 1.0))
            .collect();
        events.extend((0..=VOICES as u32).map(|i| ev(3_000 + i * 8, 60, true, 1.0)));
        render(&mut s, &events, 3_140);
        let fading = s.fades.iter().filter(|f| f.is_some()).count();
        assert_eq!(fading, VOICES + 1);
    }

    #[test]
    fn velocity_scales_volume() {
        let z = Zone::new(60, &sine(440.0, 1.0));
        let peak = |vel: f32| {
            let mut s = sampler(vec![z.clone()], &[(id::VELOCITY, 1.0)]);
            render(&mut s, &[ev(0, 60, true, vel)], 4_800)[1_000..]
                .iter()
                .fold(0.0_f32, |m, x| m.max(x.abs()))
        };
        assert!((peak(0.5) / peak(1.0) - 0.5).abs() < 0.02);
    }

    #[test]
    fn loop_sustains_past_the_sample_end() {
        let z = Zone::new(60, &sine(480.0, 0.5));
        let mut s = sampler(
            vec![z],
            &[
                (id::LOOP, 1.0),
                (id::LOOP_START, 0.25),
                (id::LOOP_END, 0.75),
            ],
        );
        let out = render(&mut s, &[ev(0, 60, true, 1.0)], 96_000);
        assert!(
            out[90_000..].iter().any(|x| x.abs() > 0.1),
            "still sounding after 1.9 s"
        );
        let mut s = sampler(vec![Zone::new(60, &sine(480.0, 0.5))], &[]);
        let out = render(&mut s, &[ev(0, 60, true, 1.0)], 48_000);
        assert!(
            out[25_000..].iter().all(|x| *x == 0.0),
            "no loop: stops at the end"
        );
    }

    #[test]
    fn drum_mode_plays_one_sample_per_key_ignoring_note_off() {
        let kick = Zone::new(36, &sine(100.0, 0.5));
        let hat = Zone::new(42, &sine(4_000.0, 0.1));
        let mut s = sampler(vec![kick, hat], &[(id::DRUM, 1.0)]);
        let out = render(
            &mut s,
            &[
                ev(0, 42, true, 1.0),
                ev(10, 42, false, 0.0),
                ev(9_600, 40, true, 1.0),
            ],
            9_600 + 2_000,
        );
        assert!((390..=410).contains(&crossings(&out[..4_800])), "hat pitch");
        assert!(
            out[9_600..].iter().all(|x| *x == 0.0),
            "key without pad is silent"
        );
    }

    #[test]
    fn a_pan_leaves_earlier_hits_that_still_sound_alone() {
        let pan = |offset, pan| Event {
            offset,
            kind: EventKind::Shade {
                ch: 0,
                key: 36,
                shade: NoteShade { pan, tone: 0 },
            },
        };
        let hits = |second: &[Event]| {
            let mut s = sampler(vec![Zone::new(36, &sine(100.0, 0.5))], &[(id::DRUM, 1.0)]);
            let mut events = vec![ev(0, 36, true, 1.0), pan(0, 100)];
            events.extend_from_slice(second);
            // The left side.
            render(&mut s, &events, 9_600)
        };
        assert!(hits(&[]).iter().all(|x| *x == 0.0));
        let both = hits(&[ev(4_800, 36, true, 1.0), pan(4_800, -100)]);
        let mut alone = sampler(vec![Zone::new(36, &sine(100.0, 0.5))], &[(id::DRUM, 1.0)]);
        let alone = render(&mut alone, &[ev(4_800, 36, true, 1.0)], 9_600);
        assert_eq!(both, alone, "only the second hit is heard on the left");
    }

    #[test]
    fn high_notes_do_not_alias() {
        let z = Zone::new(60, &sine(8_000.0, 1.0));
        let mut s = sampler(vec![z], &[]);
        // +2 octaves → 32 kHz, which would fold to 16 kHz without the octave filters.
        let out = render(&mut s, &[ev(0, 84, true, 1.0)], 9_600);
        let rms = (out[2_000..].iter().map(|x| x * x).sum::<f32>() / 7_600.0).sqrt();
        assert!(rms < 0.005, "aliased energy {rms}");
    }
}
