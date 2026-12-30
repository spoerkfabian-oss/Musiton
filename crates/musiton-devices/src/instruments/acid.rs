//! Acid bass: one voice (saw or square) through a resonant 24 dB ladder filter with a
//! decaying envelope. Overlapping notes slide in pitch without a new attack; loud notes
//! (velocity ≥ 0.75) are accented: louder, with more filter sweep.

use musiton_core::ids::ParamId;
use musiton_core::params::ParamInfo;
use musiton_dsp::filter::Ladder;
use musiton_dsp::no_denormal;
use musiton_dsp::osc::{BlepOsc, Wave};
use musiton_engine::node::{AudioIo, AudioNode, Event, EventKind, ProcessContext};

use crate::controllers::{Change, Controllers};
use crate::shade::Shade;
use crate::voices::{note_hz, split_block, Params, Tune};
use musiton_core::shade::NoteShade;

/// Output headroom.
const HEADROOM: f32 = 0.5;
/// Velocity from which a note is accented.
const ACCENT_VELOCITY: f32 = 0.75;
/// Filter coefficients are recomputed every this many samples.
const FILTER_UPDATE: u32 = 4;
/// Most keys remembered for returning to a held note.
const STACK: usize = 16;

const WAVES: &[&str] = &["Saw", "Square"];

/// Parameter ids.
#[allow(missing_docs)]
pub mod id {
    pub const WAVE: u64 = 0;
    pub const TUNE: u64 = 1;
    pub const CUTOFF: u64 = 2;
    pub const RESONANCE: u64 = 3;
    pub const ENV_MOD: u64 = 4;
    pub const DECAY: u64 = 5;
    pub const ACCENT: u64 = 6;
    pub const SLIDE: u64 = 7;
    pub const DRIVE: u64 = 8;
    pub const VOLUME: u64 = 9;
}

/// The titled boxes the knobs are drawn in.
const GROUPS: &[(&str, &[u64])] = &[
    ("Oscillator", &[id::WAVE, id::TUNE]),
    (
        "Filter",
        &[id::CUTOFF, id::RESONANCE, id::ENV_MOD, id::DECAY],
    ),
    ("Playing", &[id::ACCENT, id::SLIDE]),
    ("Output", &[id::DRIVE, id::VOLUME]),
];

/// All parameters (index = id).
pub const PARAMS: [ParamInfo; 10] = musiton_core::params::grouped(
    [
        ParamInfo::choice(id::WAVE, "Wave", WAVES, 0),
        ParamInfo::new(id::TUNE, "Tune", -12.0, 12.0, 0.0).unit("st"),
        ParamInfo::new(id::CUTOFF, "Cutoff", 40.0, 8_000.0, 500.0)
            .log()
            .unit("Hz"),
        ParamInfo::new(id::RESONANCE, "Resonance", 0.0, 0.95, 0.6),
        ParamInfo::new(id::ENV_MOD, "Env mod", 0.0, 1.0, 0.5),
        ParamInfo::new(id::DECAY, "Decay", 0.05, 2.0, 0.3)
            .log()
            .unit("s"),
        ParamInfo::new(id::ACCENT, "Accent", 0.0, 1.0, 0.5),
        ParamInfo::new(id::SLIDE, "Slide", 0.01, 0.5, 0.06)
            .log()
            .unit("s"),
        ParamInfo::new(id::DRIVE, "Drive", 0.0, 1.0, 0.2),
        ParamInfo::new(id::VOLUME, "Volume", 0.0, 1.0, 0.7),
    ],
    GROUPS,
);

/// The acid bass node (no inputs, stereo out).
#[derive(Debug)]
pub struct Acid {
    p: Params<10>,
    controllers: Controllers,
    sample_rate: f32,
    osc: BlepOsc,
    filter: Ladder,
    /// Held keys, most recent last.
    stack: [u8; STACK],
    held: usize,
    /// Keys let go while the sustain pedal was down (bit per key).
    released: u128,
    pitch: f32,
    target: f32,
    /// Amplitude (follows the gate with a few milliseconds of attack and release).
    amp: f32,
    gate: bool,
    /// Filter envelope (1 at a new note, decaying).
    fenv: f32,
    accent: bool,
    /// How far the sounding note is moved from its pitch.
    tune: Tune,
    /// Its pan and filter.
    shade: Shade,
    /// Those of every key, for going back to one still held.
    shades: [NoteShade; 128],
    counter: u32,
    slide: Last,
    decay: Last,
    hz: Last,
}

impl Default for Acid {
    fn default() -> Self {
        Self {
            p: Params::new(&PARAMS),
            controllers: Controllers::default(),
            sample_rate: 48_000.0,
            osc: BlepOsc::default(),
            filter: Ladder::default(),
            stack: [0; STACK],
            held: 0,
            released: 0,
            pitch: 36.0,
            tune: Tune::default(),
            shade: Shade::default(),
            shades: [NoteShade::default(); 128],
            target: 36.0,
            amp: 0.0,
            gate: false,
            fenv: 0.0,
            accent: false,
            counter: 0,
            slide: Last::default(),
            decay: Last::default(),
            hz: Last::default(),
        }
    }
}

impl Acid {
    fn note_on(&mut self, key: u8, vel: f32) {
        self.shade.restart(self.gate || self.amp > 1e-7);
        if let Some(s) = self.shades.get_mut(usize::from(key)) {
            *s = NoteShade::default();
        }
        self.released &= !(1u128 << (key & 127));
        // A key struck again (e.g. under the pedal) is held once, not twice.
        if let Some(i) = self.stack.iter().take(self.held).position(|&k| k == key) {
            self.stack.copy_within(i + 1..self.held, i);
            self.held -= 1;
        }
        let legato = self.held > 0 && self.gate;
        if self.held == STACK {
            self.stack.copy_within(1.., 0);
            self.held -= 1;
        }
        if let Some(slot) = self.stack.get_mut(self.held) {
            *slot = key;
            self.held += 1;
        }
        self.go_to(key);
        if !legato {
            // A new phrase: jump to the pitch and restart the envelopes.
            self.pitch = self.target;
            self.fenv = 1.0;
            self.accent = vel >= ACCENT_VELOCITY;
        }
        self.gate = true;
    }

    fn note_off(&mut self, key: u8) {
        if self.controllers.sustain {
            self.released |= 1u128 << (key & 127);
            return;
        }
        self.remove(key);
    }

    /// Pedal up: lets go of the keys released while it was down (keys still held stay).
    fn pedal_up(&mut self) {
        let released = std::mem::take(&mut self.released);
        for key in 0..128u8 {
            if released & (1u128 << key) != 0 {
                self.remove(key);
            }
        }
    }

    fn remove(&mut self, key: u8) {
        let Some(i) = self.stack.iter().take(self.held).position(|&k| k == key) else {
            return;
        };
        self.stack.copy_within(i + 1..self.held, i);
        self.held -= 1;
        match self.held.checked_sub(1).and_then(|i| self.stack.get(i)) {
            // Back to the key still held: slide there (unless an older one ended).
            Some(&k) if f32::from(k) != self.target => {
                self.go_to(k);
                let own = self.shades.get(usize::from(k)).copied();
                self.shade.set(own.unwrap_or_default());
            }
            Some(_) => {}
            None => self.gate = false,
        }
    }

    /// Aims at `key`, from wherever a slide or bend has taken the pitch.
    fn go_to(&mut self, key: u8) {
        self.target = f32::from(key);
        self.pitch += self.tune.now;
        self.tune = Tune::default();
    }

    fn release_all(&mut self) {
        self.held = 0;
        self.released = 0;
        self.gate = false;
    }

    /// One sample out of the filter; moves everything on. Also runs while the synth sleeps:
    /// oscillator and filter never stop, so a note starts the same after any silence.
    #[inline]
    fn step(&mut self, c: &Coefs) -> f32 {
        let sr = self.sample_rate;
        self.p.tick();
        let p = &self.p;
        let slide = self.slide.of(p.get(id::SLIDE), |s| (-4.6 / (s * sr)).exp());
        self.pitch = self.target + (self.pitch - self.target) * slide;
        let decay = self.decay.of(p.get(id::DECAY), |s| (-4.6 / (s * sr)).exp());
        self.fenv = no_denormal(self.fenv * decay);
        let accent = self.accent();
        if self.counter.is_multiple_of(FILTER_UPDATE) {
            let sweep = p.get(id::ENV_MOD) * (1.0 + accent) * self.fenv;
            let cutoff = p.get(id::CUTOFF) * (sweep * 5.0).exp2();
            self.filter
                .set(cutoff, p.get(id::RESONANCE) * (1.0 - 0.3 * accent), sr);
        }
        self.counter = self.counter.wrapping_add(1);
        let (target_amp, coef) = if self.gate {
            (1.0, c.attack)
        } else {
            (0.0, c.release)
        };
        self.amp = no_denormal(self.amp + (target_amp - self.amp) * coef);
        self.tune.tick();
        let pitch = self.pitch + self.tune.now + p.get(id::TUNE);
        let hz = self.hz.of(pitch, note_hz);
        let x = self.osc.next_sample(c.wave, hz / sr);
        self.filter.process(x)
    }

    /// Extra level and sweep of an accented note.
    fn accent(&self) -> f32 {
        if self.accent {
            self.p.get(id::ACCENT)
        } else {
            0.0
        }
    }

    fn coefs(&self) -> Coefs {
        let sr = self.sample_rate;
        Coefs {
            wave: if self.p.index(id::WAVE) == 1 {
                Wave::Square
            } else {
                Wave::Saw
            },
            attack: 1.0 - (-1.0 / (0.002 * sr)).exp(),
            release: 1.0 - (-1.0 / (0.008 * sr)).exp(),
        }
    }

    fn render(&mut self, io: &mut AudioIo, from: usize, to: usize) {
        let gain = self.controllers.gain();
        let coefs = self.coefs();
        for i in from..to {
            let y = self.step(&coefs);
            let p = &self.p;
            let drive = 1.0 + 6.0 * p.get(id::DRIVE);
            let shaped = (y * drive).tanh() / drive.sqrt();
            let level = p.get(id::VOLUME) * gain * HEADROOM * (1.0 + 0.6 * self.accent());
            let s = shaped * self.amp * level;
            let sides = self.shade.stereo([s, s], self.sample_rate);
            for (ch, s) in sides.into_iter().enumerate() {
                if let Some(o) = io.output(ch).get_mut(i) {
                    *o = s;
                }
            }
        }
    }
}

/// The last result of a slow function: knobs and pitch stand still most of the time.
#[derive(Debug, Default)]
struct Last(Option<(f32, f32)>);

impl Last {
    #[inline]
    fn of(&mut self, x: f32, f: impl FnOnce(f32) -> f32) -> f32 {
        match self.0 {
            Some((at, y)) if at == x => y,
            _ => {
                let y = f(x);
                self.0 = Some((x, y));
                y
            }
        }
    }
}

/// What stays the same between two events.
struct Coefs {
    wave: Wave,
    attack: f32,
    release: f32,
}

impl AudioNode for Acid {
    fn is_idle(&self) -> bool {
        !self.gate && self.amp < 1e-7
    }

    fn skip(&mut self, ctx: &ProcessContext) {
        let coefs = self.coefs();
        for _ in 0..ctx.frames {
            self.step(&coefs);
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
        // They depend on the sample rate.
        (self.slide, self.decay) = (Last::default(), Last::default());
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
                EventKind::NoteOff { key, .. } => s.note_off(key),
                EventKind::Tune { key, semis, .. } => {
                    if s.gate && s.target == f32::from(key) {
                        s.tune.set(semis);
                    }
                }
                EventKind::Shade { key, shade, .. } => {
                    if let Some(own) = s.shades.get_mut(usize::from(key)) {
                        *own = shade;
                    }
                    if s.gate && s.target == f32::from(key) {
                        s.shade.set(shade);
                    }
                }
                EventKind::AllNotesOff => {
                    s.controllers.sustain = false;
                    s.release_all();
                }
                EventKind::Param { id, val } => s.p.set(id, val),
                EventKind::Cc { cc, val, .. } => {
                    if s.controllers.set(cc, val) == Change::PedalUp {
                        s.pedal_up();
                    }
                }
            },
        );
    }

    fn reset(&mut self) {
        self.release_all();
        self.amp = 0.0;
        self.fenv = 0.0;
        self.filter.reset();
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
        "Squelch",
        &[
            (id::CUTOFF, 300.0),
            (id::RESONANCE, 0.85),
            (id::ENV_MOD, 0.8),
            (id::DECAY, 0.2),
            (id::ACCENT, 0.8),
            (id::DRIVE, 0.5),
        ],
    ),
    (
        "Deep square",
        &[
            (id::WAVE, 1.0),
            (id::CUTOFF, 250.0),
            (id::RESONANCE, 0.4),
            (id::ENV_MOD, 0.3),
            (id::DECAY, 0.5),
            (id::DRIVE, 0.1),
        ],
    ),
    (
        "Screamer",
        &[
            (id::CUTOFF, 900.0),
            (id::RESONANCE, 0.92),
            (id::ENV_MOD, 0.6),
            (id::DECAY, 0.12),
            (id::DRIVE, 1.0),
            (id::VOLUME, 0.5),
        ],
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_core::{MeterSegment, TempoMap};

    #[test]
    fn pedal_up_keeps_keys_that_are_still_held() {
        let mut s = Acid::default();
        s.note_on(48, 1.0);
        s.controllers.set(64, 1.0);
        s.note_on(52, 1.0);
        s.note_off(52);
        if s.controllers.set(64, 0.0) == Change::PedalUp {
            s.pedal_up();
        }
        // C is still down: the gate stays open and the bass slides back to it.
        assert!(s.gate);
        assert_eq!(s.held, 1);
        assert_eq!(s.target, 48.0);
    }

    #[test]
    fn a_key_struck_twice_under_the_pedal_ends_on_pedal_up() {
        let mut s = Acid::default();
        s.controllers.set(64, 1.0);
        for _ in 0..2 {
            s.note_on(48, 1.0);
            s.note_off(48);
        }
        if s.controllers.set(64, 0.0) == Change::PedalUp {
            s.pedal_up();
        }
        assert!(!s.gate);
        assert_eq!(s.held, 0);
    }

    fn render(events: &[Event], frames: usize) -> Vec<f32> {
        let mut s = Acid::default();
        s.prepare(48_000.0, frames);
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

    fn ev(offset: u32, kind: EventKind) -> Event {
        Event { offset, kind }
    }

    fn period(x: &[f32]) -> f32 {
        let zc: Vec<usize> = (1..x.len())
            .filter(|&i| x[i - 1] < 0.0 && x[i] >= 0.0)
            .collect();
        (zc[zc.len() - 1] - zc[0]) as f32 / (zc.len() - 1) as f32
    }

    #[test]
    fn overlapping_notes_slide_and_return_to_the_held_key() {
        let on = |o, key| {
            ev(
                o,
                EventKind::NoteOn {
                    ch: 0,
                    key,
                    vel: 0.5,
                },
            )
        };
        let off = |o, key| ev(o, EventKind::NoteOff { ch: 0, key });
        // 45 (110 Hz) held, 57 (220 Hz) on top, then released again.
        let out = render(&[on(0, 45), on(24_000, 57), off(48_000, 57)], 72_000);
        let p1 = period(&out[12_000..23_000]);
        let p2 = period(&out[36_000..47_000]);
        let p3 = period(&out[60_000..71_000]);
        assert!((p1 - 436.4).abs() < 3.0, "{p1}");
        assert!((p2 - 218.2).abs() < 2.0, "{p2}");
        assert!((p3 - 436.4).abs() < 3.0, "{p3}");
        // No new attack: the level does not dip at the slide.
        let level = |r: std::ops::Range<usize>| out[r].iter().fold(0.0_f32, |m, s| m.max(s.abs()));
        assert!(level(23_900..24_300) > 0.3 * level(20_000..23_900));
    }
}
