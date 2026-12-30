//! Shared parts of the built-in instruments: voice allocation (with stealing and the
//! sustain pedal), smoothed parameters and splitting a block at its events.

use musiton_core::ids::ParamId;
use musiton_core::params::{ParamInfo, ParamKind};
use musiton_engine::node::{Event, EventKind};

/// Distance at which a smoothed value jumps onto its target (far below audibility).
const SNAP: f32 = 1e-7;

use crate::controllers::{Change, Controllers};
use crate::shade::Shade;
use musiton_core::shade::NoteShade;

/// Samples a [`Tune`] takes to its next value: the distance of two pitch changes from a
/// MIDI track, so a movement is one unbroken line.
const TUNE_GLIDE: u32 = 64;

/// How far a sounding note is away from its key (slides, bends and vibrato of single notes).
#[derive(Debug, Clone, Copy, Default)]
pub struct Tune {
    /// Distance from the key in semitones.
    pub now: f32,
    to: f32,
    left: u32,
    started: bool,
}

impl Tune {
    /// Moves to `semis`; the first time after the note's start it is there at once.
    pub fn set(&mut self, semis: f32) {
        self.to = semis;
        self.left = if self.started { TUNE_GLIDE } else { 1 };
        self.started = true;
    }

    /// Goes on by one sample; returns whether the pitch changed.
    #[inline]
    pub fn tick(&mut self) -> bool {
        if self.left == 0 {
            return false;
        }
        self.now += (self.to - self.now) / self.left as f32;
        self.left -= 1;
        true
    }

    /// Frequency factor of the current distance.
    pub fn factor(&self) -> f32 {
        (self.now / 12.0).exp2()
    }
}

/// One sound of a polyphonic instrument.
pub trait Voice: Clone + Default {
    /// Its distance from the key; the voice ticks it once per sample.
    fn tune(&mut self) -> &mut Tune;
    /// Its pan and filter; the voice puts every sample through it.
    fn shade(&mut self) -> &mut Shade;
    /// The key was released (or the pedal let go of it).
    fn release(&mut self);
    /// Whether it still makes sound.
    fn is_active(&self) -> bool;
}

#[derive(Debug, Clone, Default)]
struct Slot<V> {
    voice: V,
    key: Option<u8>,
    age: u64,
    /// The key was released while the sustain pedal was down.
    pedal_held: bool,
}

/// A fixed set of voices with note allocation and MIDI controllers.
#[derive(Debug, Clone, Default)]
pub struct Voices<V> {
    slots: Vec<Slot<V>>,
    clock: u64,
    /// Mod wheel, volume, expression and sustain pedal.
    pub controllers: Controllers,
}

impl<V: Voice> Voices<V> {
    /// Allocates `count` voices (off the audio thread).
    pub fn prepare(&mut self, count: usize) {
        self.slots = vec![Slot::default(); count];
    }

    /// Picks a voice for `key`: a silent one, else the oldest released one, else the
    /// oldest. The caller starts it.
    pub fn note_on(&mut self, key: u8) -> Option<&mut V> {
        self.clock += 1;
        let i = self
            .slots
            .iter()
            .position(|s| !s.voice.is_active())
            .or_else(|| {
                self.slots
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.key.is_none())
                    .min_by_key(|(_, s)| s.age)
                    .map(|(i, _)| i)
            })
            .or_else(|| {
                self.slots
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, s)| s.age)
                    .map(|(i, _)| i)
            })?;
        let slot = self.slots.get_mut(i)?;
        slot.key = Some(key);
        slot.age = self.clock;
        slot.pedal_held = false;
        *slot.voice.tune() = Tune::default();
        let sounding = slot.voice.is_active();
        slot.voice.shade().restart(sounding);
        Some(&mut slot.voice)
    }

    /// Moves the pitch of `key` to `semis` away from it.
    pub fn tune(&mut self, key: u8, semis: f32) {
        for s in self
            .slots
            .iter_mut()
            .filter(|s| s.key == Some(key) && !s.pedal_held)
        {
            s.voice.tune().set(semis);
        }
    }

    /// Gives `key` its own pan and filter.
    pub fn shade(&mut self, key: u8, shade: NoteShade) {
        let of_key = |s: &&mut Slot<V>| s.key == Some(key) && !s.pedal_held;
        for s in self.slots.iter_mut().filter(of_key) {
            s.voice.shade().set(shade);
        }
    }

    /// Releases the voices of `key` (or keeps them while the sustain pedal is down).
    pub fn note_off(&mut self, key: u8) {
        let sustain = self.controllers.sustain;
        for s in self
            .slots
            .iter_mut()
            .filter(|s| s.key == Some(key) && !s.pedal_held)
        {
            if sustain {
                s.pedal_held = true;
            } else {
                s.key = None;
                s.voice.release();
            }
        }
    }

    /// Releases the voices the pedal holds (every held key with `all`).
    pub fn release_held(&mut self, all: bool) {
        for s in self
            .slots
            .iter_mut()
            .filter(|s| s.key.is_some() && (all || s.pedal_held))
        {
            s.key = None;
            s.pedal_held = false;
            s.voice.release();
        }
    }

    /// Handles a MIDI controller.
    pub fn controller(&mut self, number: u8, val: f32) {
        if self.controllers.set(number, val) == Change::PedalUp {
            self.release_held(false);
        }
    }

    /// Whether a key is down (or held by the pedal).
    pub fn any_held(&self) -> bool {
        self.slots.iter().any(|s| s.key.is_some())
    }

    /// Whether any voice sounds.
    pub fn sounding(&self) -> bool {
        self.slots.iter().any(|s| s.voice.is_active())
    }

    /// Every voice that sounds.
    pub fn active(&mut self) -> impl Iterator<Item = &mut V> {
        self.slots
            .iter_mut()
            .map(|s| &mut s.voice)
            .filter(|v| v.is_active())
    }

    /// Every voice.
    pub fn all(&mut self) -> impl Iterator<Item = &mut V> {
        self.slots.iter_mut().map(|s| &mut s.voice)
    }
}

/// Parameter values with per-sample smoothing of continuous knobs (no zipper noise or
/// clicks when a knob jumps). Whole-number, switch and choice values change at once.
#[derive(Debug, Clone)]
pub struct Params<const N: usize> {
    info: &'static [ParamInfo; N],
    target: [f32; N],
    value: [f32; N],
    coef: f32,
}

impl<const N: usize> Params<N> {
    /// Defaults of `info`.
    pub fn new(info: &'static [ParamInfo; N]) -> Self {
        let target = info.map(|p| p.default);
        Self {
            info,
            target,
            value: target,
            coef: 0.0,
        }
    }

    /// Sets the smoothing for `sample_rate` (about 20 ms) and jumps to the targets.
    pub fn prepare(&mut self, sample_rate: f32) {
        self.coef = (-1.0 / (0.005 * sample_rate)).exp();
        self.value = self.target;
    }

    /// Sets parameter `id` (clamped to its range).
    pub fn set(&mut self, id: ParamId, v: f32) {
        let i = id.0 as usize;
        if let (Some(t), Some(info)) = (self.target.get_mut(i), self.info.get(i)) {
            *t = info.clamp(v);
            if !matches!(info.kind, ParamKind::Linear | ParamKind::Log) {
                if let Some(x) = self.value.get_mut(i) {
                    *x = *t;
                }
            }
        }
    }

    /// Moves every value one sample towards its target (snapping onto it at the end).
    #[inline]
    pub fn tick(&mut self) {
        for (v, t) in self.value.iter_mut().zip(&self.target) {
            let next = t + (*v - t) * self.coef;
            // Land exactly on the target: approaching 0 would otherwise end in denormal
            // numbers, which some CPUs compute up to 100 times slower.
            *v = if (next - t).abs() < SNAP { *t } else { next };
        }
    }

    /// Current (smoothed) value of `id`.
    #[inline]
    pub fn get(&self, id: u64) -> f32 {
        self.value.get(id as usize).copied().unwrap_or(0.0)
    }

    /// Goes on by `frames` samples (for a device that sleeps).
    pub fn skip(&mut self, frames: usize) {
        for _ in 0..frames {
            if self.value == self.target {
                return;
            }
            self.tick();
        }
    }

    /// Like [`Self::skip`], and moves an LFO `phase` on with the rate (Hz) in parameter
    /// `rate`, sample by sample as in `process`.
    pub fn skip_lfo(&mut self, phase: &mut f32, rate: u64, frames: usize, sample_rate: f32) {
        for _ in 0..frames {
            self.tick();
            *phase = (*phase + self.get(rate) / sample_rate).fract();
        }
    }

    /// Target value of `id` (what the knob shows).
    #[inline]
    pub fn target(&self, id: u64) -> f32 {
        self.target.get(id as usize).copied().unwrap_or(0.0)
    }

    /// Choice or whole-number value of `id` as an index.
    #[inline]
    pub fn index(&self, id: u64) -> usize {
        self.target(id).round().max(0.0) as usize
    }
}

/// Renders the stretches of a block between its events and hands each event over in
/// order: `render(node, from, to)` and `event(node, kind)`.
pub fn split_block<N: ?Sized>(
    node: &mut N,
    frames: usize,
    events: &[Event],
    mut render: impl FnMut(&mut N, usize, usize),
    mut event: impl FnMut(&mut N, &EventKind),
) {
    let mut pos = 0;
    for e in events {
        let at = (e.offset as usize).min(frames);
        render(node, pos, at);
        pos = at;
        event(node, &e.kind);
    }
    render(node, pos, frames);
}

/// Applies note-offs, controllers and parameter changes; returns a note-on (key,
/// velocity 0..1) for the instrument to start.
pub fn handle_event<V: Voice, const N: usize>(
    voices: &mut Voices<V>,
    params: &mut Params<N>,
    event: &EventKind,
) -> Option<(u8, f32)> {
    match *event {
        EventKind::NoteOn { key, vel, .. } => return Some((key, vel)),
        EventKind::NoteOff { key, .. } => voices.note_off(key),
        EventKind::Tune { key, semis, .. } => voices.tune(key, semis),
        EventKind::Shade { key, shade, .. } => voices.shade(key, shade),
        EventKind::AllNotesOff => {
            voices.controllers.sustain = false;
            voices.release_held(true);
        }
        EventKind::Param { id, val } => params.set(id, val),
        EventKind::Cc { cc, val, .. } => voices.controller(cc, val),
    }
    None
}

/// Phase (0..1) after `frames` more samples at `hz`. Added up sample by sample as in
/// `process`: one jump would round differently, and the sound would depend on when a
/// device fell asleep, so on the size of the audio blocks (R-5).
pub fn advance_phase(mut phase: f32, hz: f32, frames: usize, sample_rate: f32) -> f32 {
    let step = hz / sample_rate;
    for _ in 0..frames {
        phase = (phase + step).fract();
    }
    phase
}

/// Frequency of MIDI note `pitch` (fractional) in Hz.
#[inline]
pub fn note_hz(pitch: f32) -> f32 {
    440.0 * ((pitch - 69.0) / 12.0).exp2()
}

/// Analog-style drift for one voice: a slow random pitch wander, a fixed random pitch
/// offset per unison copy (new on every note) and random values for start phases.
#[derive(Debug, Clone, Copy)]
pub struct Drift<const N: usize> {
    rng: u32,
    now: f32,
    to: f32,
    /// Fixed offset per copy (−1 … 1).
    pub scatter: [f32; N],
}

impl<const N: usize> Default for Drift<N> {
    fn default() -> Self {
        Self {
            rng: 1,
            now: 0.0,
            to: 0.0,
            scatter: [0.0; N],
        }
    }
}

impl<const N: usize> Drift<N> {
    /// Pitch wander at full drift (semitones).
    pub const WANDER: f32 = 0.10;
    /// Per-copy offset at full drift (semitones).
    pub const SCATTER: f32 = 0.05;
    /// Samples between new wander targets.
    pub const STEP: u32 = 4_096;
    /// Seconds the wander takes to reach a target.
    pub const TIME: f32 = 0.4;

    /// A new note: reseeds from `seed` and draws new per-copy offsets.
    pub fn note(&mut self, seed: u32) {
        self.rng = seed.wrapping_mul(0x9E37_79B9) | 1;
        for k in 0..N {
            let r = self.random();
            if let Some(s) = self.scatter.get_mut(k) {
                *s = r;
            }
        }
    }

    /// Next random value in −1 … 1 (xorshift).
    pub fn random(&mut self) -> f32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        (x as f32 / u32::MAX as f32) * 2.0 - 1.0
    }

    /// Advances one sample and returns the wander (−1 … 1). `retarget` picks a new goal;
    /// `k` is `1 / (TIME × sample rate)`.
    pub fn wander(&mut self, retarget: bool, k: f32) -> f32 {
        if retarget {
            self.to = self.random();
        }
        self.now += (self.to - self.now) * k;
        self.now
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static ONE: [ParamInfo; 1] = [ParamInfo::new(0, "Mix", 0.0, 1.0, 1.0)];

    #[test]
    fn a_value_smoothed_to_zero_ends_exactly_at_zero() {
        let mut p = Params::new(&ONE);
        p.prepare(48_000.0);
        p.set(ParamId(0), 0.0);
        for _ in 0..48_000 {
            p.tick();
        }
        assert_eq!(p.get(0), 0.0);
    }

    #[test]
    fn drift_wanders_slowly_and_scatters_per_note() {
        let mut d = Drift::<4>::default();
        d.note(1);
        let first = d.scatter;
        assert!(first.iter().all(|s| (-1.0..=1.0).contains(s)));
        assert!(first.windows(2).any(|w| w[0] != w[1]), "copies differ");
        d.note(2);
        assert_ne!(d.scatter, first, "a new note gets new offsets");
        let k = 1.0 / (Drift::<4>::TIME * 48_000.0);
        let path: Vec<f32> = (0..96_000_u32)
            .map(|i| d.wander(i % Drift::<4>::STEP == 0, k))
            .collect();
        assert!(path.iter().all(|w| w.abs() <= 1.0));
        let moved = path.iter().fold(0.0_f32, |m, w| m.max(w.abs()));
        assert!(moved > 0.05, "it wanders ({moved})");
        let step = path
            .windows(2)
            .fold(0.0_f32, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(step < 1e-3, "slowly ({step})");
    }

    #[derive(Debug, Clone, Default)]
    struct V {
        on: bool,
        tune: Tune,
        shade: Shade,
    }

    impl Voice for V {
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
            self.on
        }
    }

    #[test]
    fn voices_are_stolen_oldest_first_and_the_pedal_holds_keys() {
        let mut v = Voices::<V>::default();
        v.prepare(2);
        for key in [60, 62, 64] {
            v.note_on(key).unwrap().on = true;
        }
        assert_eq!(v.active().count(), 2);
        v.controller(crate::controllers::cc::SUSTAIN, 1.0);
        v.note_off(64);
        assert_eq!(v.active().count(), 2, "pedal holds");
        v.controller(crate::controllers::cc::SUSTAIN, 0.0);
        assert_eq!(v.active().count(), 1);
        assert!(v.any_held());
    }

    #[test]
    fn the_pitch_of_a_note_starts_at_once_and_glides_afterwards() {
        let mut v = Voices::<V>::default();
        v.prepare(2);
        for key in [60, 64] {
            v.note_on(key).unwrap().on = true;
        }
        let now = |v: &mut Voices<V>| -> Vec<f32> {
            let tuned = v.active().map(|v| {
                v.tune.tick();
                v.tune.now
            });
            tuned.collect()
        };
        v.tune(60, 2.0);
        assert_eq!(now(&mut v), [2.0, 0.0]);
        v.tune(60, 3.0);
        let first = now(&mut v)[0];
        assert!(first > 2.0 && first < 2.1, "{first}");
        for _ in 1..64 {
            now(&mut v);
        }
        assert!((now(&mut v)[0] - 3.0).abs() < 1e-4);
        // The same key struck again starts on its key.
        v.note_on(60).unwrap().on = true;
        assert!(now(&mut v).iter().all(|t| *t == 0.0));
    }

    #[test]
    fn continuous_params_glide_and_choices_jump() {
        static INFO: [ParamInfo; 2] = [
            ParamInfo::new(0, "Level", 0.0, 1.0, 0.0),
            ParamInfo::choice(1, "Mode", &["A", "B"], 0),
        ];
        let mut p = Params::new(&INFO);
        p.prepare(48_000.0);
        p.set(ParamId(0), 1.0);
        p.set(ParamId(1), 1.0);
        p.tick();
        assert!(p.get(0) > 0.0 && p.get(0) < 0.1);
        assert_eq!(p.index(1), 1);
        for _ in 0..4_800 {
            p.tick();
        }
        assert!((p.get(0) - 1.0).abs() < 1e-3);
        p.set(ParamId(0), 5.0);
        assert_eq!(p.target(0), 1.0, "clamped");
    }
}
