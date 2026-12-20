//! Parameters of the drum rack: six per pad (`id = pad × 6 + field`) and the volume.
//! The ids and the order of [`SOUNDS`] are stored in songs: they never change, new
//! sounds only go at the end.

use musiton_core::params::ParamInfo;

/// Number of pads.
pub const PADS: usize = 16;
/// Key of pad 1 (C2, the General MIDI kick); pad `n` sits on `FIRST_KEY + n`.
pub const FIRST_KEY: u8 = 36;

/// Sounds a pad can play ("Sample" plays the pad's sample file).
pub const SOUNDS: &[&str] = &[
    "Off",
    "Sample",
    "Kick",
    "Kick 808",
    "Kick hard",
    "Snare",
    "Snare tight",
    "Clap",
    "Rim",
    "Closed hat",
    "Pedal hat",
    "Open hat",
    "Tom low",
    "Tom mid",
    "Tom high",
    "Crash",
    "Ride",
    "Cowbell",
];

/// Choke groups ("Off" = never cut).
pub const CHOKES: &[&str] = &["Off", "1", "2", "3", "4", "5", "6", "7", "8"];

/// Parameter ids.
#[allow(missing_docs)]
pub mod id {
    pub const SOUND: u64 = 0;
    pub const LEVEL: u64 = 1;
    pub const PAN: u64 = 2;
    pub const TUNE: u64 = 3;
    pub const DECAY: u64 = 4;
    pub const CHOKE: u64 = 5;
    /// Settings per pad.
    pub const FIELDS: u64 = 6;
    pub const VOLUME: u64 = 96;

    /// Id of `field` of pad `pad` (0-based).
    pub const fn pad(pad: usize, field: u64) -> u64 {
        pad as u64 * FIELDS + field
    }
}

/// Index of a sound in [`SOUNDS`].
#[allow(missing_docs)]
pub mod sound {
    pub const OFF: u8 = 0;
    pub const SAMPLE: u8 = 1;
    pub const KICK: u8 = 2;
    pub const KICK_808: u8 = 3;
    pub const KICK_HARD: u8 = 4;
    pub const SNARE: u8 = 5;
    pub const SNARE_TIGHT: u8 = 6;
    pub const CLAP: u8 = 7;
    pub const RIM: u8 = 8;
    pub const CLOSED_HAT: u8 = 9;
    pub const PEDAL_HAT: u8 = 10;
    pub const OPEN_HAT: u8 = 11;
    pub const TOM_LOW: u8 = 12;
    pub const TOM_MID: u8 = 13;
    pub const TOM_HIGH: u8 = 14;
    pub const CRASH: u8 = 15;
    pub const RIDE: u8 = 16;
    pub const COWBELL: u8 = 17;
}

/// One pad's settings, as kits write them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pad {
    /// Index in [`SOUNDS`].
    pub sound: u8,
    /// Level 0–1.
    pub level: f32,
    /// Pan −1 (left) … 1 (right).
    pub pan: f32,
    /// Semitones.
    pub tune: f32,
    /// Factor on the sound's own decay.
    pub decay: f32,
    /// Choke group (0 = off).
    pub choke: u8,
}

impl Pad {
    /// A pad playing `sound` at default level, centred, untuned.
    pub const fn new(sound: u8) -> Self {
        Self {
            sound,
            level: 0.8,
            pan: 0.0,
            tune: 0.0,
            decay: 1.0,
            choke: 0,
        }
    }

    /// With a level.
    pub const fn level(mut self, level: f32) -> Self {
        self.level = level;
        self
    }

    /// With a pan position.
    pub const fn pan(mut self, pan: f32) -> Self {
        self.pan = pan;
        self
    }

    /// With a tuning in semitones.
    pub const fn tune(mut self, tune: f32) -> Self {
        self.tune = tune;
        self
    }

    /// With a decay factor.
    pub const fn decay(mut self, decay: f32) -> Self {
        self.decay = decay;
        self
    }

    /// In choke group `group`.
    pub const fn choke(mut self, group: u8) -> Self {
        self.choke = group;
        self
    }
}

/// The Init kit, laid out like the General MIDI drum map (hats choke each other).
pub const INIT: [Pad; PADS] = {
    use sound::*;
    [
        Pad::new(KICK).level(0.9),
        Pad::new(RIM).level(0.6).pan(0.2),
        Pad::new(SNARE).pan(-0.1),
        Pad::new(CLAP).level(0.7).pan(0.15),
        Pad::new(SNARE_TIGHT).pan(-0.1),
        Pad::new(TOM_LOW).level(0.7).pan(-0.4),
        Pad::new(CLOSED_HAT).level(0.5).pan(0.3).choke(1),
        Pad::new(TOM_LOW).level(0.7).pan(-0.3).tune(3.0),
        Pad::new(PEDAL_HAT).level(0.5).pan(0.3).choke(1),
        Pad::new(TOM_MID).level(0.7).pan(-0.1),
        Pad::new(OPEN_HAT).level(0.5).pan(0.3).choke(1),
        Pad::new(TOM_MID).level(0.7).pan(0.1).tune(2.0),
        Pad::new(TOM_HIGH).level(0.7).pan(0.3),
        Pad::new(CRASH).level(0.4).pan(0.3),
        Pad::new(TOM_HIGH).level(0.7).pan(0.4).tune(3.0),
        Pad::new(RIDE).level(0.4).pan(-0.35),
    ]
};

macro_rules! names {
    ($($n:literal),*) => {
        [$([
            concat!("Pad ", $n, " sound"),
            concat!("Pad ", $n, " level"),
            concat!("Pad ", $n, " pan"),
            concat!("Pad ", $n, " tune"),
            concat!("Pad ", $n, " decay"),
            concat!("Pad ", $n, " choke"),
        ]),*]
    };
}

const NAMES: [[&str; 6]; PADS] = names!(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16);

/// Number of parameters.
pub const COUNT: usize = PADS * id::FIELDS as usize + 1;

/// All parameters (index = id); the defaults are the [`INIT`] kit.
pub const PARAMS: [ParamInfo; COUNT] = {
    let mut out = [ParamInfo::new(0, "", 0.0, 1.0, 0.0); COUNT];
    let mut p = 0;
    while p < PADS {
        let d = INIT[p];
        let n = NAMES[p];
        out[p * 6] = ParamInfo::choice(id::pad(p, id::SOUND), n[0], SOUNDS, d.sound as usize);
        out[p * 6 + 1] = ParamInfo::new(id::pad(p, id::LEVEL), n[1], 0.0, 1.0, d.level);
        out[p * 6 + 2] = ParamInfo::new(id::pad(p, id::PAN), n[2], -1.0, 1.0, d.pan);
        out[p * 6 + 3] = ParamInfo::new(id::pad(p, id::TUNE), n[3], -24.0, 24.0, d.tune).unit("st");
        out[p * 6 + 4] = ParamInfo::new(id::pad(p, id::DECAY), n[4], 0.1, 4.0, d.decay)
            .log()
            .unit("×");
        out[p * 6 + 5] = ParamInfo::choice(id::pad(p, id::CHOKE), n[5], CHOKES, d.choke as usize);
        p += 1;
    }
    out[COUNT - 1] = ParamInfo::new(id::VOLUME, "Volume", 0.0, 1.0, 0.8);
    out
};

/// Parameter values of a kit: every pad setting (a kit replaces the whole rack).
pub const fn kit(pads: [Pad; PADS]) -> [(u64, f32); PADS * 6] {
    let mut out = [(0, 0.0); PADS * 6];
    let mut p = 0;
    while p < PADS {
        let d = pads[p];
        out[p * 6] = (id::pad(p, id::SOUND), d.sound as f32);
        out[p * 6 + 1] = (id::pad(p, id::LEVEL), d.level);
        out[p * 6 + 2] = (id::pad(p, id::PAN), d.pan);
        out[p * 6 + 3] = (id::pad(p, id::TUNE), d.tune);
        out[p * 6 + 4] = (id::pad(p, id::DECAY), d.decay);
        out[p * 6 + 5] = (id::pad(p, id::CHOKE), d.choke as f32);
        p += 1;
    }
    out
}
