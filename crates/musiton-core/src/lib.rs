//! Shared types for Musiton: musical time, IDs, units. Depends on no other Musiton crate.

pub mod audio;
pub mod bend;
pub mod files;
pub mod ids;
pub mod modulation;
pub mod parallel;
pub mod params;
pub mod profile;
pub mod scale;
pub mod shade;
pub mod time;
pub mod units;

pub use time::{
    BarBeatTick, Meter, MeterChange, MeterSegment, SamplePos, TempoMap, TempoPoint, Tick, TimeSig,
    PPQ,
};
