//! Effect-chain presets: named, ordered lists of effects, each with a factory preset or
//! explicit parameter values. Inserting one onto a track appends all its devices. Like the
//! genre environments they are plain data; a chain can name the genres it fits.

/// One effect of a chain.
#[derive(Debug, Clone, Copy)]
pub enum Step {
    /// An effect type id and the name of one of its factory presets.
    Preset(&'static str, &'static str),
    /// An effect type id and explicit parameter values (the rest stay at their defaults).
    Params(&'static str, &'static [(u64, f32)]),
}

/// One device of a chain: (effect type id, parameter values).
pub type ChainDevice = (&'static str, Vec<(u64, f32)>);

/// A named chain of effects.
#[derive(Debug, Clone, Copy)]
pub struct Chain {
    /// Display name.
    pub name: &'static str,
    /// Genre ids (see `genres`) it fits; empty = every genre.
    pub genres: &'static [&'static str],
    /// What it does, in a few words.
    pub about: &'static str,
    /// The effects, first to last.
    pub steps: &'static [Step],
}

impl Chain {
    /// Whether the chain fits genre `id` (chains without genres fit all).
    pub fn has_genre(&self, id: &str) -> bool {
        self.genres.is_empty() || self.genres.contains(&id)
    }

    /// The devices to create: (effect type id, parameter values), in order. Fails when an
    /// effect or preset name does not exist.
    pub fn devices(&self) -> Result<Vec<ChainDevice>, String> {
        self.steps
            .iter()
            .map(|step| match *step {
                Step::Preset(effect, preset) => {
                    let ty = crate::effect_type(effect)
                        .ok_or_else(|| format!("chain {}: unknown effect {effect}", self.name))?;
                    let (_, values) =
                        ty.presets
                            .iter()
                            .find(|(n, _)| *n == preset)
                            .ok_or_else(|| {
                                format!("chain {}: {effect} has no preset {preset}", self.name)
                            })?;
                    Ok((ty.type_id, values.to_vec()))
                }
                Step::Params(effect, values) => {
                    let ty = crate::effect_type(effect)
                        .ok_or_else(|| format!("chain {}: unknown effect {effect}", self.name))?;
                    Ok((ty.type_id, values.to_vec()))
                }
            })
            .collect()
    }
}

use crate::effects::{bitcrusher, reverb, transient, utility};
use Step::{Params, Preset};

const EDM: &[&str] = &["edm", "house", "hyperpop"];
const BASS_GENRES: &[&str] = &[
    "edm",
    "hardstyle",
    "techno",
    "house",
    "tekk",
    "raw",
    "trap",
    "phonk",
];
const HARD: &[&str] = &["hardstyle", "raw", "tekk"];

/// All chain presets, in menu order.
pub const CHAINS: &[Chain] = &[
    Chain {
        name: "Festival saw lead chain",
        genres: &["edm", "hardstyle", "house", "tekk"],
        about: "Low cut, hard saturation, 6:1 fast compressor, light chorus, short reverb",
        steps: &[
            Preset("eq", "Festival lead tone"),
            Preset("saturation", "Hard 24 dB"),
            Preset("compressor", "Lead 6:1 fast"),
            Preset("chorus", "Light"),
            Preset("reverb", "Festival lead"),
        ],
    },
    Chain {
        name: "Big room lead",
        genres: &["edm", "house"],
        about: "Presence EQ, glue compressor, warm tube, dotted echo, plate, pumping",
        steps: &[
            Preset("eq", "Lead presence"),
            Preset("compressor", "Lead glue"),
            Preset("saturation", "Warm tube"),
            Preset("delay", "1/8 dotted"),
            Preset("reverb", "Plate"),
            Preset("ducker", "Big room pump"),
        ],
    },
    Chain {
        name: "Supersaw pad",
        genres: EDM,
        about: "Cleaned and widened pad with a hall and gentle pumping",
        steps: &[
            Preset("eq", "Pad clean"),
            Preset("chorus", "Wide ensemble"),
            Preset("reverb", "Big hall"),
            Preset("ducker", "Gentle pump"),
        ],
    },
    Chain {
        name: "Pluck",
        genres: &["edm", "house", "trap", "hyperpop", "techno"],
        about: "Low cut, punchy attack, dotted echo and plate",
        steps: &[
            Preset("eq", "Low cut 100"),
            Preset("transient", "Punch"),
            Preset("delay", "1/8 dotted"),
            Preset("reverb", "Plate"),
        ],
    },
    Chain {
        name: "Rolling bass",
        genres: BASS_GENRES,
        about: "Rumble cut, warm saturation, 4:1 compressor and offbeat ducking",
        steps: &[
            Preset("eq", "Rumble cut 30"),
            Preset("saturation", "Warm tube"),
            Preset("compressor", "Bass 4:1"),
            Preset("ducker", "Big room pump"),
        ],
    },
    Chain {
        name: "Sub",
        genres: BASS_GENRES,
        about: "Only the lows, mono, even level, ducked by the kick rhythm",
        steps: &[
            Preset("eq", "Sub only"),
            Params("utility", &[(2, 0.0)]),
            Preset("compressor", "Bass 4:1"),
            Preset("ducker", "Big room pump"),
        ],
    },
    Chain {
        name: "Kick (big room)",
        genres: &["edm", "house"],
        about: "Kick EQ, punch, tape glue and a punchy compressor",
        steps: &[
            Preset("eq", "Kick shape"),
            Preset("transient", "Punch"),
            Preset("saturation", "Tape glue"),
            Preset("compressor", "Punchy drums"),
        ],
    },
    Chain {
        name: "Drum bus",
        genres: &[],
        about: "Rumble cut, punchy compressor, tape glue and a little more attack",
        steps: &[
            Preset("eq", "Rumble cut 30"),
            Preset("compressor", "Punchy drums"),
            Preset("saturation", "Tape glue"),
            Preset("transient", "Punch"),
        ],
    },
    Chain {
        name: "Master (EDM loud)",
        genres: &[
            "edm",
            "house",
            "techno",
            "hardstyle",
            "tekk",
            "raw",
            "hyperpop",
        ],
        about: "Glue, master clip and a loud limiter; peaks stay below -0.3 dB",
        steps: &[
            Preset("eq", "Rumble cut 30"),
            Preset("compressor", "Glue bus"),
            Preset("saturation", "Master clip"),
            Preset("limiter", "Loud"),
        ],
    },
    Chain {
        name: "Master (gentle)",
        genres: &[],
        about: "Light glue and a gentle limiter",
        steps: &[
            Preset("eq", "Rumble cut 30"),
            Preset("compressor", "Glue bus"),
            Preset("limiter", "Gentle"),
        ],
    },
    Chain {
        name: "Hardstyle kick",
        genres: HARD,
        about: "Punch, grit, kick EQ, compressor and a clipper",
        steps: &[
            Preset("transient", "Punch"),
            Preset("saturation", "Hard grit"),
            Preset("eq", "Kick shape"),
            Preset("compressor", "Punchy drums"),
            Preset("saturation", "Master clip"),
        ],
    },
    Chain {
        name: "Reese bass",
        genres: &["hardstyle", "techno", "tekk", "raw", "edm", "phonk", "trap"],
        about: "Rumble cut, grit, slow phaser and a 4:1 compressor",
        steps: &[
            Preset("eq", "Rumble cut 30"),
            Preset("saturation", "Hard grit"),
            Preset("phaser", "Slow 8"),
            Preset("compressor", "Bass 4:1"),
        ],
    },
    Chain {
        name: "Vocal",
        genres: &["edm", "house", "trap", "hyperpop"],
        about: "Clean-up EQ, vocal compressor, tape glue, dotted echo and plate",
        steps: &[
            Preset("eq", "Vocal clean"),
            Preset("compressor", "Vocal"),
            Preset("saturation", "Tape glue"),
            Preset("delay", "1/8 dotted"),
            Preset("reverb", "Vocal plate"),
        ],
    },
    // The compressor comes before the tape, so it does not pump the hiss.
    Chain {
        name: "Lo-fi beat",
        genres: &["trap", "phonk"],
        about: "Sampler grain, glue and a worn cassette",
        steps: &[
            Preset("bitcrusher", "12-bit sampler"),
            Preset("compressor", "Glue bus"),
            Preset("vintage", "Lo-fi beat"),
        ],
    },
    // Crusher and tape flatten the hits: the transient shaper brings them back.
    Chain {
        name: "Phonk drums",
        genres: &["phonk"],
        about: "Crushed, taped and still punchy",
        steps: &[
            Preset("eq", "Rumble cut 30"),
            Preset("bitcrusher", "Phonk grit"),
            Preset("vintage", "Phonk tape"),
            Params(
                "transient",
                &[(transient::id::ATTACK, 0.4), (transient::id::SUSTAIN, -0.1)],
            ),
        ],
    },
    Chain {
        name: "Trance gate pad",
        genres: &["edm", "hardstyle", "techno", "hyperpop"],
        about: "A pad chopped in 1/16, with echoes in the gaps",
        steps: &[
            Preset("eq", "Pad clean"),
            Preset("tremolo", "Trance gate 1/16"),
            Preset("delay", "1/8 dotted"),
            Preset("reverb", "Plate"),
            // The low cut and the gaps take away about 8 dB.
            Params("utility", &[(utility::id::GAIN, 7.0)]),
        ],
    },
    Chain {
        name: "Hyperpop lead",
        genres: &["hyperpop", "edm"],
        about: "Digital edge, squashed and wide",
        steps: &[
            Preset("eq", "Low cut 100"),
            Params(
                "bitcrusher",
                &[
                    (bitcrusher::id::BITS, 8.0),
                    (bitcrusher::id::RATE, 16_000.0),
                    (bitcrusher::id::TONE, 12_000.0),
                    (bitcrusher::id::MIX, 0.35),
                ],
            ),
            Preset("multiband", "Full squash"),
            Preset("chorus", "Light"),
            Preset("delay", "1/16 bounce"),
            Preset("reverb", "Plate"),
            Params("utility", &[(utility::id::GAIN, 4.0)]),
        ],
    },
    Chain {
        name: "Drum fills",
        genres: &["techno", "tekk", "hardstyle", "house", "trap", "hyperpop"],
        about: "A stutter fill every four bars, then punch and glue",
        steps: &[
            Preset("beatrepeat", "Fill every 4 bars"),
            Preset("compressor", "Punchy drums"),
            Preset("saturation", "Tape glue"),
        ],
    },
    Chain {
        name: "Orchestra bus",
        genres: &["orchestral"],
        about: "Gentle glue and a hall around everything",
        steps: &[
            Preset("eq", "Rumble cut 30"),
            Preset("multiband", "Soft glue"),
            Params(
                "reverb",
                &[
                    (reverb::id::DECAY, 2.8),
                    (reverb::id::SIZE, 1.4),
                    (reverb::id::DAMPING, 5_500.0),
                    (reverb::id::PREDELAY, 0.025),
                    (reverb::id::MIX, 0.12),
                ],
            ),
        ],
    },
];

/// Looks up a chain by name (ignoring case).
pub fn chain(name: &str) -> Option<&'static Chain> {
    CHAINS.iter().find(|c| c.name.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{effect_type, genres};

    #[test]
    fn every_chain_loads_with_valid_ids_and_values() {
        for c in CHAINS {
            let devices = c.devices().unwrap_or_else(|e| panic!("{e}"));
            assert!(!devices.is_empty(), "{}", c.name);
            for (type_id, values) in devices {
                let ty = effect_type(type_id).unwrap();
                for (id, v) in values {
                    let info = ty
                        .params
                        .get(id as usize)
                        .unwrap_or_else(|| panic!("{}: {type_id} has no parameter {id}", c.name));
                    assert!(
                        (info.min..=info.max).contains(&v),
                        "{}: {type_id} {} = {v}",
                        c.name,
                        info.name
                    );
                }
            }
            for g in c.genres {
                assert!(genres::genre(g).is_some(), "{}: unknown genre {g}", c.name);
            }
        }
    }

    #[test]
    fn chain_names_are_unique_and_the_required_ones_exist() {
        let mut names: Vec<_> = CHAINS.iter().map(|c| c.name.to_lowercase()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), CHAINS.len());
        for n in [
            "Festival saw lead chain",
            "Big room lead",
            "Supersaw pad",
            "Pluck",
            "Rolling bass",
            "Sub",
            "Kick (big room)",
            "Drum bus",
            "Master (EDM loud)",
            "Master (gentle)",
            "Hardstyle kick",
            "Reese bass",
            "Vocal",
        ] {
            assert!(chain(n).is_some(), "{n}");
        }
    }

    #[test]
    fn the_festival_saw_lead_chain_has_the_agreed_settings() {
        let d = chain("festival saw lead chain").unwrap().devices().unwrap();
        let types: Vec<_> = d.iter().map(|(t, _)| *t).collect();
        assert_eq!(
            types,
            ["eq", "saturation", "compressor", "chorus", "reverb"]
        );
        let get = |i: usize, id: u64| d[i].1.iter().find(|(p, _)| *p == id).map(|(_, v)| *v);
        // EQ: low cut 100 Hz, low shelf 330 Hz -5 dB, high shelf 5 kHz +5 dB.
        assert_eq!(get(0, 0), Some(3.0));
        assert_eq!(get(0, 1), Some(100.0));
        assert_eq!((get(0, 6), get(0, 7)), (Some(330.0), Some(-5.0)));
        assert_eq!((get(0, 31), get(0, 32)), (Some(5_000.0), Some(5.0)));
        // Saturation: hard, 24 dB, output -10, mix 1.
        assert_eq!(
            (get(1, 0), get(1, 1), get(1, 3), get(1, 4)),
            (Some(24.0), Some(1.0), Some(-10.0), Some(1.0))
        );
        // Compressor: -24 dB, 6:1, 2 / 100 ms, makeup 9.
        assert_eq!(
            (get(2, 0), get(2, 1), get(2, 2), get(2, 3), get(2, 5)),
            (Some(-24.0), Some(6.0), Some(0.002), Some(0.1), Some(9.0))
        );
        assert_eq!(get(3, 5), Some(0.25));
        assert_eq!((get(4, 0), get(4, 4)), (Some(1.2), Some(0.1)));
    }
}
