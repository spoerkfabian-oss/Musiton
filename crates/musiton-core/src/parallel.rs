//! Parallel effect paths: the parameters of a "parallel" device, which sends a track's
//! sound through several effect chains at once and mixes them again. The song model, the
//! engine and the window all need them, so they are here.

use crate::params::ParamInfo;

/// Type id of the device (stored in songs).
pub const TYPE_ID: &str = "parallel";
/// Display name.
pub const NAME: &str = "Parallel";
/// Paths one device can have. A path keeps its slot (0 …) for as long as it exists.
pub const SLOTS: usize = 16;
/// At this level (dB) a path is silent.
pub const SILENT_DB: f32 = -60.0;
/// Level of a new path (dB): quiet, so that adding it does not make the sound louder.
pub const NEW_PATH_DB: f32 = -12.0;

/// Parameter ids.
pub mod id {
    /// Frequency between the lows and the mids.
    pub const LOW_SPLIT: u64 = 0;
    /// Frequency between the mids and the highs.
    pub const HIGH_SPLIT: u64 = 1;
    /// The first parameter of the first path.
    const PATHS: u64 = 2;
    /// Parameters per path.
    const PER_PATH: u64 = 5;

    /// Level of path `slot` (dB).
    pub const fn level(slot: u8) -> u64 {
        PATHS + PER_PATH * slot as u64
    }
    /// Pan of path `slot` (−1 … 1).
    pub const fn pan(slot: u8) -> u64 {
        level(slot) + 1
    }
    /// Mute switch of path `slot`.
    pub const fn mute(slot: u8) -> u64 {
        level(slot) + 2
    }
    /// Solo switch of path `slot`.
    pub const fn solo(slot: u8) -> u64 {
        level(slot) + 3
    }
    /// What path `slot` hears (see [`HEARS`](super::HEARS)).
    pub const fn hears(slot: u8) -> u64 {
        level(slot) + 4
    }
    /// The path that parameter `id` belongs to.
    pub fn slot_of(id: u64) -> Option<u8> {
        let slot = id.checked_sub(PATHS)? / PER_PATH;
        u8::try_from(slot)
            .ok()
            .filter(|s| usize::from(*s) < super::SLOTS)
    }
}

/// What a path can hear, by parameter value.
pub const HEARS: &[&str] = &["Everything", "Lows", "Mids", "Highs"];

macro_rules! params {
    ($($slot:literal $n:literal),*) => {
        [
            ParamInfo::new(id::LOW_SPLIT, "Low split", 40.0, 800.0, 150.0).log().unit("Hz"),
            ParamInfo::new(id::HIGH_SPLIT, "High split", 1_000.0, 12_000.0, 2_500.0)
                .log()
                .unit("Hz"),
            $(
                ParamInfo::new(id::level($slot), concat!("Path ", $n, " level"), SILENT_DB, 12.0, 0.0)
                    .unit("dB"),
                ParamInfo::new(id::pan($slot), concat!("Path ", $n, " pan"), -1.0, 1.0, 0.0),
                ParamInfo::toggle(id::mute($slot), concat!("Path ", $n, " mute"), false),
                ParamInfo::toggle(id::solo($slot), concat!("Path ", $n, " solo"), false),
                ParamInfo::choice(id::hears($slot), concat!("Path ", $n, " hears"), HEARS, 0),
            )*
        ]
    };
}

/// Parameters, in the order of their ids.
pub const PARAMS: [ParamInfo; 2 + 5 * SLOTS] = params!(
    0 "1", 1 "2", 2 "3", 3 "4", 4 "5", 5 "6", 6 "7", 7 "8",
    8 "9", 9 "10", 10 "11", 11 "12", 12 "13", 13 "14", 14 "15", 15 "16"
);

/// The parameters that change how the paths are wired (what each path hears): they count
/// when the audio graph is built and cannot be automated.
pub const FIXED: [u64; SLOTS] = {
    let mut ids = [0; SLOTS];
    let mut slot = 0;
    while slot < SLOTS {
        ids[slot] = id::hears(slot as u8);
        slot += 1;
    }
    ids
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_the_places_in_the_list_and_know_their_path() {
        for (i, p) in PARAMS.iter().enumerate() {
            assert_eq!(p.id.0, i as u64);
            let path = p.name.strip_prefix("Path ").map(|rest| {
                let n: u8 = rest.split(' ').next().unwrap().parse().unwrap();
                n - 1
            });
            assert_eq!(id::slot_of(p.id.0), path, "{}", p.name);
        }
        assert_eq!(id::slot_of(PARAMS.len() as u64), None);
        for (slot, fixed) in FIXED.iter().enumerate() {
            assert!(PARAMS[*fixed as usize].name.ends_with("hears"));
            assert_eq!(id::slot_of(*fixed), Some(slot as u8));
        }
    }
}
