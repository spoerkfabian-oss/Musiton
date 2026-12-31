//! Polysynth: 2 oscillators + noise → state-variable filter with envelope → amp ADSR,
//! LFO on pitch and cutoff, glide, unison (up to 7 detuned oscillators per voice, spread
//! across the stereo field), analog-style drift, a drive stage (anti-aliased distortion) and
//! 16 voices with voice stealing. The low end stays mono however wide the unison is.
//!
//! Just intonation (optional): held notes are retuned live to whole-number ratios above
//! the lowest held note (fifth 3:2, major third 5:4, seventh 7:4 …), and osc 2's interval
//! too. Distorted, such chords make difference tones that land exactly on the overtone
//! series instead of beating: the clean but "raw" sound of the owner's reference.

use musiton_core::ids::ParamId;
use musiton_core::params::ParamInfo;
use musiton_dsp::env::Adsr;
use musiton_dsp::filter::{FilterMode, Svf};
use musiton_dsp::osc::{BlepOsc, Noise, Wave};
use musiton_dsp::shaper::{Curve, Shaper};
use musiton_dsp::smooth::LinearRamp;

use crate::controllers::{Change, Controllers};
use crate::shade::Shade;
use crate::voices::{advance_phase, Tune};
use musiton_core::shade::NoteShade;
use musiton_engine::node::{AudioIo, AudioNode, Event, EventKind, ProcessContext};

/// Number of voices.
pub const VOICES: usize = 16;
/// Filter coefficients are recomputed every this many samples.
const FILTER_UPDATE: usize = 8;
/// Output headroom.
const HEADROOM: f32 = 0.25;
/// Vibrato depth (semitones) at full mod wheel.
const MOD_WHEEL_VIBRATO: f32 = 0.5;
/// Most unison oscillators per voice and oscillator.
pub const MAX_UNISON: usize = 9;

/// Below this frequency (Hz) the output is mono (side signal high-passed).
const MONO_BASS_HZ: f32 = 150.0;
/// Most drive (dB) at the top of the knob.
const MAX_DRIVE_DB: f32 = 42.0;
/// Pitch wander (semitones) and fixed per-copy offset (semitones) at full drift.
const DRIFT_WANDER: f32 = 0.10;
const DRIFT_SCATTER: f32 = 0.05;
/// Drift wander: a new target every this many samples, approached with this time (s).
const DRIFT_STEP: u64 = 4_096;
const DRIFT_TIME: f32 = 0.4;

const WAVES: &[&str] = &["Saw", "Square", "Triangle", "Sine"];
const CURVES: &[&str] = &["Soft", "Hard", "Asym", "Fold"];
/// Time (s) held notes take to slide into a new just tuning when the chord changes.
const RETUNE_TIME: f32 = 0.03;

/// Just ratios for the 12 intervals above a root (overtone-series flavoured: the minor
/// seventh is the natural 7:4, the tritone 7:5).
const JUST_RATIOS: [f32; 12] = [
    1.0,
    16.0 / 15.0,
    9.0 / 8.0,
    6.0 / 5.0,
    5.0 / 4.0,
    4.0 / 3.0,
    7.0 / 5.0,
    3.0 / 2.0,
    8.0 / 5.0,
    5.0 / 3.0,
    7.0 / 4.0,
    15.0 / 8.0,
];

/// Overtone tuning: each semitone becomes the nearest harmonic of the root (up to the
/// 27th), so chords are slices of one overtone series (11:8, 13:8, 7:4 …).
const OVERTONE_RATIOS: [f32; 12] = [
    1.0,
    17.0 / 16.0,
    9.0 / 8.0,
    19.0 / 16.0,
    5.0 / 4.0,
    21.0 / 16.0,
    11.0 / 8.0,
    3.0 / 2.0,
    13.0 / 8.0,
    27.0 / 16.0,
    7.0 / 4.0,
    15.0 / 8.0,
];

/// Correction (semitones) that turns the equal-tempered interval `semis` into its just
/// version, e.g. +7 → +0.02 (a pure fifth is 2 cents wider); `overtone` uses the
/// overtone-series table instead.
fn just_offset(semis: i32, overtone: bool) -> f32 {
    let class = semis.rem_euclid(12);
    let table = if overtone {
        &OVERTONE_RATIOS
    } else {
        &JUST_RATIOS
    };
    let ratio = table.get(class as usize).copied().unwrap_or(1.0);
    12.0 * ratio.log2() - class as f32
}

/// Seconds after a note-on during which a retune takes effect at once (the notes of one
/// chord arrive in any order; only later changes slide).
const CHORD_WINDOW: f32 = 0.005;
/// Delay (seconds) of the stereo widener's high band.
const WIDTH_DELAY: f32 = 0.0005;
/// The widener works above this frequency (Hz), so the low end stays centred.
const WIDTH_HZ: f32 = 1_500.0;
/// Ring buffer for the widener's delay (enough for 0.5 ms at 192 kHz).
const WIDTH_BUF: usize = 128;
const ROOTS: &[&str] = &["Lowest note", "Most played", "Fixed key"];
const KEYS: &[&str] = &[
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];
const BEND_FROM: &[&str] = &["Bottom", "Top"];
/// Choosable ratios per interval above the root (index = semitones − 1); the first
/// option, "Table", keeps the ratio of the "Tuning" table.
const INTERVAL_NAMES: [&[&str]; 11] = [
    &["Table", "16/15", "17/16", "15/14", "25/24", "256/243"],
    &["Table", "9/8", "10/9", "8/7"],
    &["Table", "6/5", "19/16", "7/6", "32/27"],
    &["Table", "5/4", "81/64", "9/7", "14/11"],
    &["Table", "4/3", "21/16", "27/20"],
    &["Table", "45/32", "7/5", "11/8", "10/7", "64/45"],
    &["Table", "3/2", "40/27"],
    &["Table", "8/5", "13/8", "25/16", "14/9"],
    &["Table", "5/3", "27/16", "12/7"],
    &["Table", "9/5", "7/4", "16/9"],
    &["Table", "15/8", "243/128", "17/9"],
];
/// The ratios behind [`INTERVAL_NAMES`] (without "Table").
const INTERVAL_RATIOS: [&[f32]; 11] = [
    &[
        16.0 / 15.0,
        17.0 / 16.0,
        15.0 / 14.0,
        25.0 / 24.0,
        256.0 / 243.0,
    ],
    &[9.0 / 8.0, 10.0 / 9.0, 8.0 / 7.0],
    &[6.0 / 5.0, 19.0 / 16.0, 7.0 / 6.0, 32.0 / 27.0],
    &[5.0 / 4.0, 81.0 / 64.0, 9.0 / 7.0, 14.0 / 11.0],
    &[4.0 / 3.0, 21.0 / 16.0, 27.0 / 20.0],
    &[45.0 / 32.0, 7.0 / 5.0, 11.0 / 8.0, 10.0 / 7.0, 64.0 / 45.0],
    &[3.0 / 2.0, 40.0 / 27.0],
    &[8.0 / 5.0, 13.0 / 8.0, 25.0 / 16.0, 14.0 / 9.0],
    &[5.0 / 3.0, 27.0 / 16.0, 12.0 / 7.0],
    &[9.0 / 5.0, 7.0 / 4.0, 16.0 / 9.0],
    &[15.0 / 8.0, 243.0 / 128.0, 17.0 / 9.0],
];
const SLOPES: &[&str] = &["12 dB", "24 dB"];
const GLIDES: &[&str] = &["From last note", "Each voice"];
const TUNINGS: &[&str] = &["Just", "Overtone series"];
const MODES: &[&str] = &["Low-pass", "High-pass", "Band-pass"];

/// Parameter ids.
#[allow(missing_docs)]
pub mod id {
    pub const OSC1_WAVE: u64 = 0;
    pub const OSC1_LEVEL: u64 = 1;
    pub const OSC2_WAVE: u64 = 2;
    pub const OSC2_LEVEL: u64 = 3;
    pub const OSC2_SEMI: u64 = 4;
    pub const OSC2_DETUNE: u64 = 5;
    pub const NOISE: u64 = 6;
    pub const FILTER_MODE: u64 = 7;
    pub const CUTOFF: u64 = 8;
    pub const RESONANCE: u64 = 9;
    pub const FILTER_ENV: u64 = 10;
    pub const AMP_A: u64 = 11;
    pub const AMP_D: u64 = 12;
    pub const AMP_S: u64 = 13;
    pub const AMP_R: u64 = 14;
    pub const FILT_A: u64 = 15;
    pub const FILT_D: u64 = 16;
    pub const FILT_S: u64 = 17;
    pub const FILT_R: u64 = 18;
    pub const LFO_RATE: u64 = 19;
    pub const LFO_PITCH: u64 = 20;
    pub const LFO_CUTOFF: u64 = 21;
    pub const GLIDE: u64 = 22;
    pub const VOLUME: u64 = 23;
    pub const VELOCITY: u64 = 24;
    pub const UNISON: u64 = 25;
    pub const UNISON_DETUNE: u64 = 26;
    pub const UNISON_SPREAD: u64 = 27;
    pub const DRIVE: u64 = 28;
    pub const DRIVE_TYPE: u64 = 29;
    pub const DRIFT: u64 = 30;
    pub const JUST: u64 = 31;
    pub const JUST_ROOT: u64 = 32;
    pub const JUST_KEYS: u64 = 33;
    pub const TUNING: u64 = 34;
    pub const BEND_RANGE: u64 = 35;
    pub const BEND_NOTE: u64 = 36;
    pub const WIDTH: u64 = 37;
    pub const OSC3_LEVEL: u64 = 38;
    pub const OSC3_SEMI: u64 = 39;
    pub const SUB: u64 = 40;
    pub const FILTER_SLOPE: u64 = 41;
    pub const PITCH_ENV: u64 = 42;
    pub const PITCH_DECAY: u64 = 43;
    pub const GLIDE_MODE: u64 = 44;
    pub const JUST_KEY: u64 = 45;
    pub const BEND_FROM: u64 = 46;
    /// First of eleven interval ratios (minor second … major seventh above the root).
    pub const INTERVAL_M2: u64 = 47;
    /// The root is that of the song's key, when it has one. (Not a fourth "Just root": more
    /// options would change what automation of that choice in old songs means.)
    pub const SONG_ROOT: u64 = 58;
}

/// The titled boxes the knobs are drawn in.
const GROUPS: &[(&str, &[u64])] = &[
    (
        "Oscillators",
        &[
            id::OSC1_WAVE,
            id::OSC1_LEVEL,
            id::OSC2_WAVE,
            id::OSC2_LEVEL,
            id::OSC2_SEMI,
            id::OSC2_DETUNE,
            id::OSC3_LEVEL,
            id::OSC3_SEMI,
            id::SUB,
            id::NOISE,
        ],
    ),
    (
        "Filter",
        &[
            id::FILTER_MODE,
            id::FILTER_SLOPE,
            id::CUTOFF,
            id::RESONANCE,
            id::FILTER_ENV,
        ],
    ),
    (
        "Amp envelope",
        &[id::AMP_A, id::AMP_D, id::AMP_S, id::AMP_R],
    ),
    (
        "Filter envelope",
        &[id::FILT_A, id::FILT_D, id::FILT_S, id::FILT_R],
    ),
    ("LFO", &[id::LFO_RATE, id::LFO_PITCH, id::LFO_CUTOFF]),
    (
        "Pitch",
        &[
            id::GLIDE,
            id::GLIDE_MODE,
            id::PITCH_ENV,
            id::PITCH_DECAY,
            id::BEND_RANGE,
            id::BEND_NOTE,
            id::BEND_FROM,
        ],
    ),
    ("Output", &[id::VOLUME, id::VELOCITY]),
    (
        "Unison and drive",
        &[
            id::UNISON,
            id::UNISON_DETUNE,
            id::UNISON_SPREAD,
            id::WIDTH,
            id::DRIVE,
            id::DRIVE_TYPE,
            id::DRIFT,
        ],
    ),
    (
        "Tuning",
        &[
            id::TUNING,
            id::JUST,
            id::JUST_ROOT,
            id::JUST_KEYS,
            id::JUST_KEY,
            id::SONG_ROOT,
            id::INTERVAL_M2,
            id::INTERVAL_M2 + 1,
            id::INTERVAL_M2 + 2,
            id::INTERVAL_M2 + 3,
            id::INTERVAL_M2 + 4,
            id::INTERVAL_M2 + 5,
            id::INTERVAL_M2 + 6,
            id::INTERVAL_M2 + 7,
            id::INTERVAL_M2 + 8,
            id::INTERVAL_M2 + 9,
            id::INTERVAL_M2 + 10,
        ],
    ),
];

/// All parameters (index = id).
pub const PARAMS: [ParamInfo; 59] = musiton_core::params::grouped(
    [
        ParamInfo::choice(id::OSC1_WAVE, "Osc 1", WAVES, 0),
        ParamInfo::new(id::OSC1_LEVEL, "Osc 1 level", 0.0, 1.0, 0.8),
        ParamInfo::choice(id::OSC2_WAVE, "Osc 2", WAVES, 1),
        ParamInfo::new(id::OSC2_LEVEL, "Osc 2 level", 0.0, 1.0, 0.0),
        ParamInfo::new(id::OSC2_SEMI, "Osc 2 pitch", -24.0, 24.0, 0.0)
            .int()
            .unit("st"),
        ParamInfo::new(id::OSC2_DETUNE, "Osc 2 detune", -50.0, 50.0, 7.0).unit("ct"),
        ParamInfo::new(id::NOISE, "Noise", 0.0, 1.0, 0.0),
        ParamInfo::choice(id::FILTER_MODE, "Filter", MODES, 0),
        ParamInfo::new(id::CUTOFF, "Cutoff", 20.0, 20_000.0, 4_000.0)
            .log()
            .unit("Hz"),
        ParamInfo::new(id::RESONANCE, "Resonance", 0.0, 1.0, 0.2),
        ParamInfo::new(id::FILTER_ENV, "Filter env", -1.0, 1.0, 0.3),
        ParamInfo::new(id::AMP_A, "Attack", 0.001, 5.0, 0.005)
            .log()
            .unit("s"),
        ParamInfo::new(id::AMP_D, "Decay", 0.001, 5.0, 0.3)
            .log()
            .unit("s"),
        ParamInfo::new(id::AMP_S, "Sustain", 0.0, 1.0, 0.7),
        ParamInfo::new(id::AMP_R, "Release", 0.001, 10.0, 0.3)
            .log()
            .unit("s"),
        ParamInfo::new(id::FILT_A, "F attack", 0.001, 5.0, 0.005)
            .log()
            .unit("s"),
        ParamInfo::new(id::FILT_D, "F decay", 0.001, 5.0, 0.4)
            .log()
            .unit("s"),
        ParamInfo::new(id::FILT_S, "F sustain", 0.0, 1.0, 0.2),
        ParamInfo::new(id::FILT_R, "F release", 0.001, 10.0, 0.3)
            .log()
            .unit("s"),
        ParamInfo::new(id::LFO_RATE, "LFO rate", 0.05, 20.0, 5.0)
            .log()
            .unit("Hz"),
        ParamInfo::new(id::LFO_PITCH, "LFO to pitch", 0.0, 2.0, 0.0).unit("st"),
        ParamInfo::new(id::LFO_CUTOFF, "LFO to cutoff", 0.0, 1.0, 0.0),
        ParamInfo::new(id::GLIDE, "Glide", 0.0, 2.0, 0.0).unit("s"),
        ParamInfo::new(id::VOLUME, "Volume", 0.0, 1.0, 0.7),
        ParamInfo::new(id::VELOCITY, "Velocity", 0.0, 1.0, 0.7),
        ParamInfo::new(id::UNISON, "Unison", 1.0, MAX_UNISON as f32, 1.0).int(),
        ParamInfo::new(id::UNISON_DETUNE, "Unison detune", 0.0, 100.0, 20.0).unit("ct"),
        ParamInfo::new(id::UNISON_SPREAD, "Unison width", 0.0, 1.0, 0.5),
        ParamInfo::new(id::DRIVE, "Drive", 0.0, 1.0, 0.0),
        ParamInfo::choice(id::DRIVE_TYPE, "Drive type", CURVES, 0),
        ParamInfo::new(id::DRIFT, "Analog drift", 0.0, 1.0, 0.3),
        ParamInfo::toggle(id::JUST, "Just intonation", false),
        ParamInfo::choice(id::JUST_ROOT, "Just root", ROOTS, 0),
        ParamInfo::new(id::JUST_KEYS, "Retune from keys", 1.0, 8.0, 1.0).int(),
        ParamInfo::choice(id::TUNING, "Tuning", TUNINGS, 0),
        ParamInfo::new(id::BEND_RANGE, "Bend range", 0.0, 24.0, 2.0).unit("st"),
        ParamInfo::new(id::BEND_NOTE, "Bend note (0 = all)", 0.0, 8.0, 0.0).int(),
        ParamInfo::new(id::WIDTH, "High width", 0.0, 1.0, 0.0),
        ParamInfo::new(id::OSC3_LEVEL, "Osc 3 level", 0.0, 1.0, 0.0),
        ParamInfo::new(id::OSC3_SEMI, "Osc 3 semitones", -24.0, 24.0, 19.0).int(),
        ParamInfo::new(id::SUB, "Sub (sine −1 oct)", 0.0, 1.0, 0.0),
        ParamInfo::choice(id::FILTER_SLOPE, "Filter slope", SLOPES, 0),
        ParamInfo::new(id::PITCH_ENV, "Pitch env", -48.0, 48.0, 0.0).unit("st"),
        ParamInfo::new(id::PITCH_DECAY, "Pitch decay", 0.001, 2.0, 0.05)
            .log()
            .unit("s"),
        ParamInfo::choice(id::GLIDE_MODE, "Glide mode", GLIDES, 0),
        ParamInfo::choice(id::JUST_KEY, "Fixed root key", KEYS, 0),
        ParamInfo::choice(id::BEND_FROM, "Bend note counted from", BEND_FROM, 0),
        ParamInfo::choice(id::INTERVAL_M2, "Ratio minor 2nd", INTERVAL_NAMES[0], 0),
        ParamInfo::choice(id::INTERVAL_M2 + 1, "Ratio major 2nd", INTERVAL_NAMES[1], 0),
        ParamInfo::choice(id::INTERVAL_M2 + 2, "Ratio minor 3rd", INTERVAL_NAMES[2], 0),
        ParamInfo::choice(id::INTERVAL_M2 + 3, "Ratio major 3rd", INTERVAL_NAMES[3], 0),
        ParamInfo::choice(id::INTERVAL_M2 + 4, "Ratio 4th", INTERVAL_NAMES[4], 0),
        ParamInfo::choice(id::INTERVAL_M2 + 5, "Ratio tritone", INTERVAL_NAMES[5], 0),
        ParamInfo::choice(id::INTERVAL_M2 + 6, "Ratio 5th", INTERVAL_NAMES[6], 0),
        ParamInfo::choice(id::INTERVAL_M2 + 7, "Ratio minor 6th", INTERVAL_NAMES[7], 0),
        ParamInfo::choice(id::INTERVAL_M2 + 8, "Ratio major 6th", INTERVAL_NAMES[8], 0),
        ParamInfo::choice(id::INTERVAL_M2 + 9, "Ratio minor 7th", INTERVAL_NAMES[9], 0),
        ParamInfo::choice(
            id::INTERVAL_M2 + 10,
            "Ratio major 7th",
            INTERVAL_NAMES[10],
            0,
        ),
        ParamInfo::toggle(id::SONG_ROOT, "Root from song key", false),
    ],
    GROUPS,
);

#[derive(Debug, Clone)]
struct Voice {
    key: Option<u8>,
    osc1: [BlepOsc; MAX_UNISON],
    osc2: [BlepOsc; MAX_UNISON],
    /// Third oscillator (osc 1's wave at its own interval).
    osc3: [BlepOsc; MAX_UNISON],
    /// Sub oscillator phase (turns).
    sub: f32,
    /// Pitch envelope level (1 at note-on, decays to 0).
    penv: f32,
    /// Second filter stages for the 24 dB slope.
    filter2: Svf,
    filter2_r: Svf,
    /// Left (or mono) filter.
    filter: Svf,
    /// Right filter, used while unison is spread across the stereo field.
    filter_r: Svf,
    amp: Adsr,
    fenv: Adsr,
    pitch: f32,
    /// How far its pitch is moved.
    tune: Tune,
    /// Its pan and filter.
    shade: Shade,
    target: f32,
    vel_gain: f32,
    age: u64,
    /// The key was released while the sustain pedal was down.
    pedal_held: bool,
    /// Random state (xorshift) for drift and start phases.
    rng: u32,
    /// Slow pitch wander (−1 … 1) and where it is heading.
    drift: f32,
    drift_to: f32,
    /// Fixed random pitch offset per unison copy (−1 … 1), new on every note.
    scatter: [f32; MAX_UNISON],
    /// Just-intonation correction (semitones): wanted and current (it slides).
    just: f32,
    just_now: f32,
    /// Samples left in which a retune applies at once (see [`CHORD_WINDOW`]).
    fresh: u32,
}

impl Voice {
    /// Voice with its own random sequence.
    fn seeded(seed: u32) -> Self {
        Self {
            rng: seed.wrapping_mul(0x9E37_79B9) | 1,
            ..Self::default()
        }
    }

    /// Next random value in −1 … 1.
    fn random(&mut self) -> f32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        (x as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

impl Default for Voice {
    fn default() -> Self {
        // Unison oscillators start at spread-out phases so a chord does not start with
        // every copy in phase (a loud click-like attack). The first one starts at 0.
        let phases = std::array::from_fn(|i| BlepOsc::with_phase(i as f32 * 0.618_034));
        Self {
            key: None,
            osc1: phases.clone(),
            osc2: phases.clone(),
            osc3: phases,
            sub: 0.0,
            penv: 0.0,
            filter: Svf::default(),
            filter_r: Svf::default(),
            filter2: Svf::default(),
            filter2_r: Svf::default(),
            amp: Adsr::default(),
            fenv: Adsr::default(),
            pitch: 0.0,
            tune: Tune::default(),
            shade: Shade::default(),
            target: 0.0,
            vel_gain: 0.0,
            age: 0,
            pedal_held: false,
            rng: 1,
            drift: 0.0,
            drift_to: 0.0,
            scatter: [0.0; MAX_UNISON],
            just: 0.0,
            just_now: 0.0,
            fresh: 0,
        }
    }
}

/// Per-copy pitch offset (semitones) and left/right gains for unison.
#[derive(Debug, Clone, Copy)]
struct UnisonCopy {
    offset: f32,
    left: f32,
    right: f32,
}

/// Pitch offsets and pans of `count` unison copies (`detune` in cents, `width` 0 … 1),
/// scaled so the level stays about the same whatever the count.
fn unison_copies(count: usize, detune: f32, width: f32) -> [UnisonCopy; MAX_UNISON] {
    let count = count.clamp(1, MAX_UNISON);
    let gain = 1.0 / (count as f32).sqrt();
    std::array::from_fn(|i| {
        let pos = if count > 1 {
            2.0 * i as f32 / (count - 1) as f32 - 1.0
        } else {
            0.0
        };
        let pan = pos * width;
        // Inner copies sit closer to the centre than the outer ones (an even spread
        // beats in a regular, "mechanical" pattern).
        let bend = pos * (0.35 + 0.65 * pos * pos);
        UnisonCopy {
            offset: bend * detune / 100.0,
            left: gain * (1.0 - pan.max(0.0)),
            right: gain * (1.0 + pan.min(0.0)),
        }
    })
}

/// The polysynth node (no inputs, stereo out).
#[derive(Debug)]
pub struct Polysynth {
    values: [f32; PARAMS.len()],
    voices: Vec<Voice>,
    sample_rate: f32,
    clock: u64,
    lfo_phase: f32,
    noise: Noise,
    last_pitch: Option<f32>,
    volume: LinearRamp,
    cutoff: LinearRamp,
    /// Smoothed osc 1, osc 2 and noise levels and resonance (no zipper noise on knob moves).
    levels: [LinearRamp; 3],
    resonance: LinearRamp,
    drive: LinearRamp,
    shapers: [Shaper; 2],
    /// Low-passed side signal (removed to keep the bass mono).
    side_low: f32,
    /// Widener: low-pass state (its high band is the input minus this) and the delay.
    wide_low: [f32; 2],
    wide_buf: [f32; WIDTH_BUF],
    wide_pos: usize,
    /// How often each pitch class was played recently (for "Most played" roots).
    played: [f32; 12],
    /// The root of the last chord with enough keys.
    root: Option<u8>,
    /// Root of the song's key, if it has one.
    song_root: Option<u8>,
    /// The key the single-note bend last found: it stays bent while it rings out and no
    /// key is held (between gapless re-struck chords).
    bend_held: Option<u8>,
    controllers: Controllers,
    dirty: bool,
    /// Samples rendered so far (filter updates happen on fixed song-relative samples, so
    /// output does not depend on block sizes).
    counter: u64,
}

impl Default for Polysynth {
    fn default() -> Self {
        Self::new()
    }
}

impl Polysynth {
    /// Synth with default settings.
    pub fn new() -> Self {
        Self {
            values: PARAMS.map(|p| p.default),
            voices: Vec::new(),
            sample_rate: 48_000.0,
            clock: 0,
            lfo_phase: 0.0,
            noise: Noise::default(),
            last_pitch: None,
            volume: LinearRamp::new(0.7, 1),
            cutoff: LinearRamp::new(4_000.0, 1),
            levels: [
                LinearRamp::new(0.8, 1),
                LinearRamp::new(0.0, 1),
                LinearRamp::new(0.0, 1),
            ],
            resonance: LinearRamp::new(0.2, 1),
            drive: LinearRamp::new(0.0, 1),
            shapers: Default::default(),
            side_low: 0.0,
            wide_low: [0.0; 2],
            wide_buf: [0.0; WIDTH_BUF],
            wide_pos: 0,
            played: [0.0; 12],
            root: None,
            song_root: None,
            bend_held: None,
            controllers: Controllers::default(),
            dirty: true,
            counter: 0,
        }
    }

    fn v(&self, id: u64) -> f32 {
        self.values.get(id as usize).copied().unwrap_or(0.0)
    }

    /// Just correction (semitones) of `semis` above the root: the interval's chosen ratio,
    /// or the "Tuning" table's.
    fn just_for(&self, semis: i32) -> f32 {
        let class = semis.rem_euclid(12) as usize;
        let chosen = class
            .checked_sub(1)
            .and_then(|i| {
                let pick = self.v(id::INTERVAL_M2 + i as u64).round() as usize;
                INTERVAL_RATIOS.get(i)?.get(pick.checked_sub(1)?)
            })
            .copied();
        match chosen {
            Some(ratio) => 12.0 * ratio.log2() - class as f32,
            None => just_offset(semis, self.v(id::TUNING) > 0.5),
        }
    }

    fn update_envelopes(&mut self) {
        let sr = self.sample_rate;
        let (a, d, s, r) = (
            self.v(id::AMP_A),
            self.v(id::AMP_D),
            self.v(id::AMP_S),
            self.v(id::AMP_R),
        );
        let (fa, fd, fs, fr) = (
            self.v(id::FILT_A),
            self.v(id::FILT_D),
            self.v(id::FILT_S),
            self.v(id::FILT_R),
        );
        for v in &mut self.voices {
            v.amp.set(a, d, s, r, sr);
            v.fenv.set(fa, fd, fs, fr, sr);
        }
        self.dirty = false;
    }

    fn note_on(&mut self, key: u8, vel: f32) {
        self.clock += 1;
        let idx = self
            .voices
            .iter()
            .position(|v| !v.amp.is_active())
            .or_else(|| {
                self.voices
                    .iter()
                    .enumerate()
                    .filter(|(_, v)| v.key.is_none())
                    .min_by_key(|(_, v)| v.age)
                    .map(|(i, _)| i)
            })
            .or_else(|| {
                self.voices
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, v)| v.age)
                    .map(|(i, _)| i)
            });
        let sens = self.v(id::VELOCITY);
        let glide = self.v(id::GLIDE) > 0.0;
        let just = self.v(id::JUST) > 0.5;
        let fresh = (CHORD_WINDOW * self.sample_rate) as u32;
        let mut from = self.last_pitch;
        // "Each voice" glide: a new note takes over the released voice nearest to it and
        // slides from there, so a whole chord glides into the next one.
        let mut idx = idx;
        if glide && self.v(id::GLIDE_MODE) > 0.5 {
            let target = f32::from(key);
            let nearest = self
                .voices
                .iter()
                .enumerate()
                .filter(|(_, v)| v.key.is_none() && v.amp.is_active())
                .min_by(|(_, a), (_, b)| {
                    (a.pitch - target)
                        .abs()
                        .total_cmp(&(b.pitch - target).abs())
                })
                .map(|(i, v)| (i, v.pitch));
            if let Some((i, p)) = nearest {
                idx = Some(i);
                from = Some(p);
            }
        }
        let clock = self.clock;
        for c in &mut self.played {
            *c *= 0.85;
        }
        if let Some(c) = self.played.get_mut(usize::from(key % 12)) {
            *c += 1.0;
        }
        let Some(v) = idx.and_then(|i| self.voices.get_mut(i)) else {
            return;
        };
        let p = f32::from(key);
        v.key = Some(key);
        v.tune = Tune::default();
        v.shade.restart(v.amp.is_active());
        v.target = p;
        v.pitch = match (glide, from) {
            (true, Some(f)) => f,
            _ => p,
        };
        v.vel_gain = 1.0 - sens + sens * vel;
        v.penv = 1.0;
        v.age = clock;
        v.pedal_held = false;
        v.fresh = fresh;
        if just && v.amp.level() < 1e-4 {
            // Just intonation locks the partials of a chord together; fixed start phases
            // make every stab of it sound the same.
            for (o1, o2) in v.osc1.iter_mut().zip(v.osc2.iter_mut()) {
                *o1 = BlepOsc::with_phase(0.0);
                *o2 = BlepOsc::with_phase(0.0);
            }
        } else if self.values.get(id::DRIFT as usize).copied().unwrap_or(0.0) > 0.0 {
            for k in 0..MAX_UNISON {
                let r = v.random();
                if let Some(s) = v.scatter.get_mut(k) {
                    *s = r;
                }
            }
            // A silent voice starts at random phases like a free-running analog
            // oscillator (jumping a sounding one would click).
            if v.amp.level() < 1e-4 {
                for k in 0..MAX_UNISON {
                    let (a, b) = (v.random(), v.random());
                    if let (Some(o1), Some(o2)) = (v.osc1.get_mut(k), v.osc2.get_mut(k)) {
                        *o1 = BlepOsc::with_phase(a);
                        *o2 = BlepOsc::with_phase(b);
                    }
                }
            }
        }
        v.amp.gate_on();
        v.fenv.gate_on();
        self.last_pitch = Some(p);
        if glide && self.v(id::GLIDE_MODE) > 0.5 {
            self.order_glides();
        }
        self.retune(Some(key));
    }

    /// "Each voice" glide: the notes of a chord arrive one by one, so the nearest-voice
    /// choice can cross. Reassign the starting pitches of the voices started within
    /// [`CHORD_WINDOW`] in order: the lowest new note slides from the lowest old one.
    fn order_glides(&mut self) {
        let mut idx = [0_usize; VOICES];
        let mut from = [0.0_f32; VOICES];
        let mut n = 0;
        for (i, v) in self.voices.iter().enumerate() {
            if v.key.is_some() && v.fresh > 0 {
                if let (Some(a), Some(b)) = (idx.get_mut(n), from.get_mut(n)) {
                    *a = i;
                    *b = v.pitch;
                    n += 1;
                }
            }
        }
        let (Some(idx), Some(from)) = (idx.get_mut(..n), from.get_mut(..n)) else {
            return;
        };
        from.sort_unstable_by(f32::total_cmp);
        idx.sort_unstable_by(|&a, &b| {
            let t = |i: usize| self.voices.get(i).map_or(0.0, |v| v.target);
            t(a).total_cmp(&t(b))
        });
        for (&i, &f) in idx.iter().zip(from.iter()) {
            if let Some(v) = self.voices.get_mut(i) {
                v.pitch = f;
            }
        }
    }

    /// Sets every held voice's just-intonation correction from the chord's root: the
    /// lowest held note or the most played one, recalculated only while at least "Retune
    /// from keys" notes are held (fewer keep the last root, so melody notes over a chord
    /// are tuned to it). Voices started within [`CHORD_WINDOW`] take the new tuning at
    /// once; the others slide.
    fn retune(&mut self, fresh: Option<u8>) {
        let on = self.v(id::JUST) > 0.5;
        let mode = self.v(id::JUST_ROOT).round() as u8;
        let held = self.voices.iter().filter(|v| v.key.is_some()).count();
        let lowest = self.voices.iter().filter_map(|v| v.key).min();
        // With no key held the last root stays (a melody after a chord is tuned to it).
        let song = self.song_root.filter(|_| self.v(id::SONG_ROOT) > 0.5);
        if song.is_some() {
            self.root = song;
        } else if mode == 2 {
            // Fixed key: no dynamic retuning.
            self.root = Some(self.v(id::JUST_KEY).round().clamp(0.0, 11.0) as u8);
        } else if held > 0
            && (held >= self.v(id::JUST_KEYS).round().max(1.0) as usize || self.root.is_none())
        {
            self.root = if mode == 1 {
                let weight = |k: u8| self.played.get(usize::from(k % 12)).copied().unwrap_or(0.0);
                // Most played pitch class; the lowest such note on a tie.
                self.voices
                    .iter()
                    .filter_map(|v| v.key)
                    .fold(None, |best, k| match best {
                        Some(b) if weight(b) > weight(k) || (weight(b) == weight(k) && b < k) => {
                            Some(b)
                        }
                        _ => Some(k),
                    })
            } else {
                lowest
            };
        }
        let root = self.root;
        for i in 0..self.voices.len() {
            let Some(key) = self.voices.get(i).and_then(|v| v.key) else {
                continue;
            };
            let just = match (on, root) {
                (true, Some(r)) => self.just_for(i32::from(key) - i32::from(r)),
                _ => 0.0,
            };
            let Some(v) = self.voices.get_mut(i) else {
                continue;
            };
            v.just = just;
            if Some(key) == fresh || v.fresh > 0 {
                v.just_now = v.just;
            }
        }
    }

    fn note_off(&mut self, key: u8) {
        let sustain = self.controllers.sustain;
        for v in self
            .voices
            .iter_mut()
            .filter(|v| v.key == Some(key) && !v.pedal_held)
        {
            if sustain {
                v.pedal_held = true;
            } else {
                v.key = None;
                v.amp.gate_off();
                v.fenv.gate_off();
            }
        }
        self.retune(None);
    }

    fn shade(&mut self, key: u8, shade: NoteShade) {
        for v in self
            .voices
            .iter_mut()
            .filter(|v| v.key == Some(key) && !v.pedal_held)
        {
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

    /// Releases every voice the sustain pedal is holding (all voices with `all`).
    fn release_held(&mut self, all: bool) {
        for v in self
            .voices
            .iter_mut()
            .filter(|v| v.key.is_some() && (all || v.pedal_held))
        {
            v.key = None;
            v.pedal_held = false;
            v.amp.gate_off();
            v.fenv.gate_off();
        }
        self.retune(None);
    }

    fn controller(&mut self, number: u8, val: f32) {
        if self.controllers.set(number, val) == Change::PedalUp {
            self.release_held(false);
        }
    }

    fn render(&mut self, io: &mut AudioIo, from: usize, to: usize) {
        if self.dirty {
            self.update_envelopes();
        }
        let sr = self.sample_rate;
        let w1 = Wave::from_index(self.v(id::OSC1_WAVE));
        let w2 = Wave::from_index(self.v(id::OSC2_WAVE));
        let osc2_semi = self.v(id::OSC2_SEMI).round();
        let osc2_just = if self.v(id::JUST) > 0.5 {
            self.just_for(osc2_semi as i32)
        } else {
            0.0
        };
        let osc2_offset = osc2_semi + osc2_just + self.v(id::OSC2_DETUNE) / 100.0;
        let osc3_semi = self.v(id::OSC3_SEMI).round();
        let osc3_offset = osc3_semi
            + if self.v(id::JUST) > 0.5 {
                self.just_for(osc3_semi as i32)
            } else {
                0.0
            };
        let l3 = self.v(id::OSC3_LEVEL);
        let sub_level = self.v(id::SUB);
        let steep = self.v(id::FILTER_SLOPE) > 0.5;
        let pitch_env = self.v(id::PITCH_ENV);
        let penv_coef = (-1.0 / (self.v(id::PITCH_DECAY).max(0.001) * sr)).exp();
        let retune_k = 1.0 - (-1.0 / (RETUNE_TIME * sr)).exp();
        let mode = FilterMode::from_index(self.v(id::FILTER_MODE));
        let env_amt = self.v(id::FILTER_ENV) * 6.0;
        let lfo_inc = self.v(id::LFO_RATE) / sr;
        // The mod wheel adds up to half a semitone of vibrato.
        let lfo_pitch = self.v(id::LFO_PITCH) + self.controllers.mod_wheel * MOD_WHEEL_VIBRATO;
        let lfo_cut = self.v(id::LFO_CUTOFF) * 4.0;
        let unison = (self.v(id::UNISON).round() as usize).clamp(1, MAX_UNISON);
        let copies = unison_copies(unison, self.v(id::UNISON_DETUNE), self.v(id::UNISON_SPREAD));
        let stereo = unison > 1 && self.v(id::UNISON_SPREAD) > 0.0;
        let glide = self.v(id::GLIDE);
        let glide_coef = if glide > 0.0 {
            (-4.6 / (glide * sr)).exp()
        } else {
            0.0
        };
        self.volume
            .set_target(self.v(id::VOLUME) * self.controllers.gain());
        self.cutoff.set_target(self.v(id::CUTOFF));
        for (ramp, p) in self
            .levels
            .iter_mut()
            .zip([id::OSC1_LEVEL, id::OSC2_LEVEL, id::NOISE])
        {
            ramp.set_target(self.values.get(p as usize).copied().unwrap_or(0.0));
        }
        self.resonance.set_target(self.v(id::RESONANCE));
        self.drive.set_target(self.v(id::DRIVE));
        let curve = Curve::from_index(self.v(id::DRIVE_TYPE));
        let drift_amt = self.v(id::DRIFT);
        let drift_k = 1.0 / (DRIFT_TIME * sr);
        let mono_k = 1.0 - (-std::f32::consts::TAU * MONO_BASS_HZ / sr).exp();
        // Pitch bend: the whole chord, or only its n-th note from the bottom or top.
        let bend = self.controllers.pitch_bend * self.v(id::BEND_RANGE);
        let bend_note = self.v(id::BEND_NOTE).round() as usize;
        let from_top = self.v(id::BEND_FROM) > 0.5;
        let bend_key = if bend_note == 0 {
            None
        } else {
            let keys = || self.voices.iter().filter_map(|v| v.key);
            let below = |k: u8| {
                keys()
                    .filter(|&o| if from_top { o > k } else { o < k })
                    .count()
            };
            let found = keys().find(|&k| below(k) + 1 == bend_note);
            if found.is_some() {
                self.bend_held = found;
            }
            self.bend_held
        };
        let width = self.v(id::WIDTH);
        let wide_k = 1.0 - (-std::f32::consts::TAU * WIDTH_HZ / sr).exp();
        let wide_delay = ((WIDTH_DELAY * sr) as usize).clamp(1, WIDTH_BUF - 1);

        for i in from..to {
            let lfo = (self.lfo_phase * std::f32::consts::TAU).sin();
            self.lfo_phase = (self.lfo_phase + lfo_inc).fract();
            let base_cut = self.cutoff.next_value();
            let vol = self.volume.next_value() * HEADROOM;
            let [l1, l2, nl] = self.levels.each_mut().map(LinearRamp::next_value);
            let reso = self.resonance.next_value();
            let update = self.counter.is_multiple_of(FILTER_UPDATE as u64);
            let new_drift = self.counter.is_multiple_of(DRIFT_STEP);
            self.counter += 1;
            let (mut out_l, mut out_r) = (0.0, 0.0);
            for v in &mut self.voices {
                if !v.amp.is_active() {
                    continue;
                }
                v.pitch = v.target + (v.pitch - v.target) * glide_coef;
                if new_drift {
                    v.drift_to = v.random();
                }
                v.drift += (v.drift_to - v.drift) * drift_k;
                v.just_now += (v.just - v.just_now) * retune_k;
                v.fresh = v.fresh.saturating_sub(1);
                // A released voice keeps its bend while it rings out (no key reaches it).
                let bent = match (bend_note, bend_key) {
                    (0, _) => bend,
                    (_, Some(k)) if v.key.map_or(v.target == f32::from(k), |key| key == k) => bend,
                    _ => 0.0,
                };
                v.tune.tick();
                let p = v.pitch
                    + v.tune.now
                    + v.just_now
                    + bent
                    + v.penv * pitch_env
                    + lfo * lfo_pitch
                    + v.drift * DRIFT_WANDER * drift_amt;
                v.penv *= penv_coef;
                let (mut sl, mut sr_) = (0.0, 0.0);
                for ((((o1, o2), o3), c), sc) in v
                    .osc1
                    .iter_mut()
                    .zip(v.osc2.iter_mut())
                    .zip(v.osc3.iter_mut())
                    .zip(copies.iter())
                    .zip(v.scatter.iter())
                    .take(unison)
                {
                    let off = c.offset + sc * DRIFT_SCATTER * drift_amt;
                    let hz = 440.0 * ((p + off - 69.0) / 12.0).exp2();
                    let mut s = o1.next_sample(w1, hz / sr) * l1;
                    if l2 > 0.0 {
                        let hz2 = 440.0 * ((p + off + osc2_offset - 69.0) / 12.0).exp2();
                        s += o2.next_sample(w2, hz2 / sr) * l2;
                    }
                    if l3 > 0.0 {
                        let hz3 = 440.0 * ((p + off + osc3_offset - 69.0) / 12.0).exp2();
                        s += o3.next_sample(w1, hz3 / sr) * l3;
                    }
                    sl += s * c.left;
                    if stereo {
                        sr_ += s * c.right;
                    }
                }
                if nl > 0.0 {
                    let n = self.noise.next_sample() * nl;
                    sl += n;
                    sr_ += n;
                }
                if sub_level > 0.0 {
                    // A sine an octave down, centred (one per voice, not per unison copy).
                    v.sub = (v.sub + 440.0 * ((p - 81.0) / 12.0).exp2() / sr).fract();
                    let x = (v.sub * std::f32::consts::TAU).sin() * sub_level;
                    sl += x;
                    sr_ += x;
                }
                let fe = v.fenv.next_value();
                if update {
                    let cut = base_cut * (fe * env_amt + lfo * lfo_cut).exp2();
                    v.filter.set(cut, reso, sr);
                    v.filter_r.set(cut, reso, sr);
                    if steep {
                        // The second stage is not resonant (a 24 dB slope, one peak).
                        v.filter2.set(cut, 0.0, sr);
                        v.filter2_r.set(cut, 0.0, sr);
                    }
                }
                let a = v.amp.next_value();
                let mut yl = v.filter.process(sl, mode);
                if steep {
                    yl = v.filter2.process(yl, mode);
                }
                let yl = yl * a * v.vel_gain;
                let yr = if stereo {
                    let mut yr = v.filter_r.process(sr_, mode);
                    if steep {
                        yr = v.filter2_r.process(yr, mode);
                    }
                    yr * a * v.vel_gain
                } else {
                    // Keep the right filters in step so turning the width up mid-note
                    // does not click.
                    v.filter_r = v.filter.clone();
                    v.filter2_r = v.filter2.clone();
                    yl
                };
                let [yl, yr] = v.shade.stereo([yl, yr], sr);
                out_l += yl;
                out_r += yr;
            }
            // Drive: anti-aliased shaping, crossfaded in over the first 5 % of the knob so
            // that 0 is exactly clean; the make-up gain keeps the level about the same.
            let drive = self.drive.next_value();
            let (mut out_l, mut out_r) = (out_l * HEADROOM, out_r * HEADROOM);
            if drive > 0.0 {
                let g = musiton_core::units::db_to_gain(drive * MAX_DRIVE_DB);
                let makeup = 0.3 + 0.7 / g;
                let wet = (drive * 20.0).min(1.0);
                let [sh_l, sh_r] = &mut self.shapers;
                out_l += (sh_l.process(out_l * g, curve) * makeup - out_l) * wet;
                out_r += (sh_r.process(out_r * g, curve) * makeup - out_r) * wet;
            }
            // Mono bass: take the low part out of the side signal.
            let mid = 0.5 * (out_l + out_r);
            let side = 0.5 * (out_l - out_r);
            let mut side = side;
            // Width without detuning: the delayed high band of the mid goes to the side
            // (cancels in mono; the mono-bass stage below keeps the bass centred).
            if width > 0.0 {
                // Two one-pole high-passes in a row (12 dB/oct).
                let [a, b] = &mut self.wide_low;
                *a += (mid - *a) * wide_k;
                let high = mid - *a;
                *b += (high - *b) * wide_k;
                if let Some(slot) = self.wide_buf.get_mut(self.wide_pos) {
                    *slot = high - *b;
                }
                let read = (self.wide_pos + WIDTH_BUF - wide_delay) % WIDTH_BUF;
                side += self.wide_buf.get(read).copied().unwrap_or(0.0) * width;
                self.wide_pos = (self.wide_pos + 1) % WIDTH_BUF;
            }
            self.side_low += (side - self.side_low) * mono_k;
            let side = side - self.side_low;
            let vol = vol / HEADROOM;
            for (ch, y) in [(mid + side) * vol, (mid - side) * vol]
                .into_iter()
                .enumerate()
            {
                if let Some(o) = io.output(ch).get_mut(i) {
                    *o = y;
                }
            }
        }
    }
}

impl AudioNode for Polysynth {
    fn is_idle(&self) -> bool {
        !self.voices.iter().any(|v| v.amp.is_active())
    }

    fn skip(&mut self, ctx: &ProcessContext) {
        let rate = self.v(id::LFO_RATE);
        self.lfo_phase = advance_phase(self.lfo_phase, rate, ctx.frames, self.sample_rate);
        self.counter += ctx.frames as u64;
        self.volume
            .set_target(self.v(id::VOLUME) * self.controllers.gain());
        self.cutoff.set_target(self.v(id::CUTOFF));
        self.resonance.set_target(self.v(id::RESONANCE));
        self.drive.set_target(self.v(id::DRIVE));
        let levels = [id::OSC1_LEVEL, id::OSC2_LEVEL, id::NOISE].map(|p| self.v(p));
        for (ramp, level) in self.levels.iter_mut().zip(levels) {
            ramp.set_target(level);
            ramp.skip(ctx.frames);
        }
        for ramp in [
            &mut self.volume,
            &mut self.cutoff,
            &mut self.resonance,
            &mut self.drive,
        ] {
            ramp.skip(ctx.frames);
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
        self.voices = (0..VOICES as u32).map(Voice::seeded).collect();
        self.volume = LinearRamp::with_time(self.v(id::VOLUME), 20.0, sample_rate);
        self.cutoff = LinearRamp::with_time(self.v(id::CUTOFF), 20.0, sample_rate);
        for (ramp, p) in self
            .levels
            .iter_mut()
            .zip([id::OSC1_LEVEL, id::OSC2_LEVEL, id::NOISE])
        {
            *ramp = LinearRamp::with_time(
                self.values.get(p as usize).copied().unwrap_or(0.0),
                20.0,
                sample_rate,
            );
        }
        self.resonance = LinearRamp::with_time(self.v(id::RESONANCE), 20.0, sample_rate);
        self.drive = LinearRamp::with_time(self.v(id::DRIVE), 20.0, sample_rate);
        self.dirty = true;
    }

    fn process(&mut self, ctx: &ProcessContext, io: &mut AudioIo, events: &[Event]) {
        let song_root = ctx.key.map(|k| k.root);
        if self.song_root != song_root {
            self.song_root = song_root;
            if self.v(id::SONG_ROOT) > 0.5 {
                self.retune(None);
            }
        }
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
                    self.release_held(true);
                }
                EventKind::Param { id, val } => self.set_param(id, val),
                EventKind::Cc { cc, val, .. } => self.controller(cc, val),
            }
        }
        self.render(io, pos, n);
    }

    fn reset(&mut self) {
        for (i, v) in self.voices.iter_mut().enumerate() {
            *v = Voice::seeded(i as u32);
        }
        for s in &mut self.shapers {
            s.reset();
        }
        self.side_low = 0.0;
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
            if id.0 == id::JUST {
                self.retune(None);
            }
        }
    }
}

mod presets;
#[cfg(test)]
mod tests;

pub use presets::{QuickSetting, PRESETS, QUICK};
