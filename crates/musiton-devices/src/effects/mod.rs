//! Built-in audio effects (stereo in, stereo out; the compressor also has a sidechain).

// Per-channel loops over fixed `[_; 2]` arrays read more clearly with an index.
#![allow(clippy::needless_range_loop)]

pub mod analyzer;
pub mod autofilter;
pub mod beatrepeat;
pub mod bitcrusher;
pub mod compressor;
pub mod convolution;
pub mod delay;
pub mod ducker;
pub mod eq;
pub mod gate;
pub mod limiter;
pub mod loudness;
pub mod modulation;
pub mod multiband;
pub mod multidrive;
pub mod phaser;
pub mod presets;
pub mod reverb;
pub mod rooms;
pub mod saturation;
pub(crate) mod song_clock;
pub mod timeshaper;
pub(crate) mod tone;
pub mod transient;
pub mod tremolo;
pub mod utility;
pub mod vintage;

use musiton_core::params::ParamInfo;

/// Stores a parameter value clamped to its range; returns `false` for unknown ids.
pub(crate) fn store(values: &mut [f32], params: &[ParamInfo], id: u64, v: f32) -> bool {
    match (values.get_mut(id as usize), params.get(id as usize)) {
        (Some(slot), Some(info)) => {
            *slot = info.clamp(v);
            true
        }
        _ => false,
    }
}

/// dB to linear gain.
#[inline]
pub(crate) fn db(x: f32) -> f32 {
    musiton_core::units::db_to_gain(x)
}
