//! Built-in instruments and effects for Musiton (they implement `musiton_engine::node::AudioNode`).

pub mod acid;
pub mod controllers;
pub mod drums;
pub mod effects;
pub mod epiano;
pub mod fm;
pub mod genres;
pub mod mallets;
pub mod organ;
pub mod pluck;
pub mod polysynth;
pub mod sampler;
pub mod sfz_player;
pub mod strings;
pub mod voices;
pub mod wavetable;

use std::sync::Arc;

use musiton_core::audio::AudioData;
use musiton_core::ids::ParamId;
use musiton_core::params::ParamInfo;
use musiton_engine::node::AudioNode;

/// Type id of the polysynth.
pub const POLYSYNTH: &str = "polysynth";
/// Type id of the sampler.
pub const SAMPLER: &str = "sampler";
/// Type id of the sample instrument (SFZ player).
pub const SFZ: &str = "sfz";

/// A built-in instrument type.
#[derive(Debug, Clone, Copy)]
pub struct InstrumentType {
    /// Stable id stored in projects.
    pub type_id: &'static str,
    /// Display name.
    pub name: &'static str,
    /// Its parameters.
    pub params: &'static [ParamInfo],
    /// Whether it plays audio samples.
    pub uses_samples: bool,
    /// Factory presets: (name, parameter values).
    pub presets: &'static [(&'static str, &'static [(u64, f32)])],
}

/// All built-in instruments.
pub const INSTRUMENTS: [InstrumentType; 12] = [
    InstrumentType {
        type_id: POLYSYNTH,
        name: "Polysynth",
        params: &polysynth::PARAMS,
        uses_samples: false,
        presets: polysynth::PRESETS,
    },
    InstrumentType {
        type_id: SAMPLER,
        name: "Sampler",
        params: &sampler::PARAMS,
        uses_samples: true,
        presets: &[],
    },
    InstrumentType {
        type_id: "fm",
        name: "FM synth",
        params: &fm::PARAMS,
        uses_samples: false,
        presets: fm::PRESETS,
    },
    InstrumentType {
        type_id: "acid",
        name: "Acid bass",
        params: &acid::PARAMS,
        uses_samples: false,
        presets: acid::PRESETS,
    },
    InstrumentType {
        type_id: "organ",
        name: "Organ",
        params: &organ::PARAMS,
        uses_samples: false,
        presets: organ::PRESETS,
    },
    InstrumentType {
        type_id: "epiano",
        name: "Electric piano",
        params: &epiano::PARAMS,
        uses_samples: false,
        presets: epiano::PRESETS,
    },
    InstrumentType {
        type_id: "pluck",
        name: "Plucked strings",
        params: &pluck::PARAMS,
        uses_samples: false,
        presets: pluck::PRESETS,
    },
    InstrumentType {
        type_id: "strings",
        name: "String ensemble",
        params: &strings::PARAMS,
        uses_samples: false,
        presets: strings::PRESETS,
    },
    InstrumentType {
        type_id: "drums",
        name: "Drum synth",
        params: &drums::PARAMS,
        uses_samples: false,
        presets: drums::PRESETS,
    },
    InstrumentType {
        type_id: "wavetable",
        name: "Wavetable synth",
        params: &wavetable::PARAMS,
        uses_samples: false,
        presets: wavetable::PRESETS,
    },
    InstrumentType {
        type_id: "mallets",
        name: "Mallets",
        params: &mallets::PARAMS,
        uses_samples: false,
        presets: mallets::PRESETS,
    },
    InstrumentType {
        type_id: SFZ,
        name: "Sample instrument",
        params: &sfz_player::PARAMS,
        uses_samples: true,
        presets: &[("Init", &[])],
    },
];

/// A built-in effect type.
#[derive(Debug, Clone, Copy)]
pub struct EffectType {
    /// Stable id stored in projects.
    pub type_id: &'static str,
    /// Display name.
    pub name: &'static str,
    /// Its parameters.
    pub params: &'static [ParamInfo],
    /// The switch that makes the effect listen to its sidechain input (inputs 2 and 3).
    pub sidechain_param: Option<u64>,
}

/// All built-in effects.
pub const EFFECTS: [EffectType; 14] = [
    EffectType {
        type_id: "eq",
        name: "EQ",
        params: &effects::eq::PARAMS,
        sidechain_param: None,
    },
    EffectType {
        type_id: "compressor",
        name: "Compressor",
        params: &effects::compressor::PARAMS,
        sidechain_param: Some(effects::compressor::id::SIDECHAIN),
    },
    EffectType {
        type_id: "delay",
        name: "Delay",
        params: &effects::delay::PARAMS,
        sidechain_param: None,
    },
    EffectType {
        type_id: "reverb",
        name: "Reverb",
        params: &effects::reverb::PARAMS,
        sidechain_param: None,
    },
    EffectType {
        type_id: "saturation",
        name: "Saturation",
        params: &effects::saturation::PARAMS,
        sidechain_param: None,
    },
    EffectType {
        type_id: "limiter",
        name: "Limiter",
        params: &effects::limiter::PARAMS,
        sidechain_param: None,
    },
    EffectType {
        type_id: "utility",
        name: "Utility",
        params: &effects::utility::PARAMS,
        sidechain_param: None,
    },
    EffectType {
        type_id: "chorus",
        name: "Chorus",
        params: &effects::modulation::chorus::PARAMS,
        sidechain_param: None,
    },
    EffectType {
        type_id: "flanger",
        name: "Flanger",
        params: &effects::modulation::flanger::PARAMS,
        sidechain_param: None,
    },
    EffectType {
        type_id: "phaser",
        name: "Phaser",
        params: &effects::phaser::PARAMS,
        sidechain_param: None,
    },
    EffectType {
        type_id: "autofilter",
        name: "Auto filter / wah",
        params: &effects::autofilter::PARAMS,
        sidechain_param: None,
    },
    EffectType {
        type_id: "gate",
        name: "Gate",
        params: &effects::gate::PARAMS,
        sidechain_param: Some(effects::gate::id::SIDECHAIN),
    },
    EffectType {
        type_id: "transient",
        name: "Transient shaper",
        params: &effects::transient::PARAMS,
        sidechain_param: None,
    },
    EffectType {
        type_id: "ducker",
        name: "Ducker (pumping)",
        params: &effects::ducker::PARAMS,
        sidechain_param: None,
    },
];

/// Looks up an effect type.
pub fn effect_type(type_id: &str) -> Option<&'static EffectType> {
    EFFECTS.iter().find(|t| t.type_id == type_id)
}

/// Creates an effect (off the audio thread). The EQ also returns the analyzer its output
/// feeds (for the spectrum display). Unknown types give a utility.
pub fn create_effect(
    type_id: &str,
    params: &[(u64, f32)],
) -> (
    Box<dyn AudioNode>,
    Option<Arc<musiton_engine::nodes::Analyzer>>,
) {
    use effects::*;
    let mut analyzer = None;
    let mut node: Box<dyn AudioNode> = match type_id {
        "eq" => {
            let a = musiton_engine::nodes::Analyzer::new();
            analyzer = Some(a.clone());
            Box::new(eq::Eq::new(a))
        }
        "compressor" => Box::<compressor::Compressor>::default(),
        "delay" => Box::<delay::Delay>::default(),
        "reverb" => Box::<reverb::Reverb>::default(),
        "saturation" => Box::<saturation::Saturation>::default(),
        "limiter" => Box::<limiter::Limiter>::default(),
        "chorus" => Box::new(modulation::Modulation::chorus()),
        "flanger" => Box::new(modulation::Modulation::flanger()),
        "phaser" => Box::<phaser::Phaser>::default(),
        "autofilter" => Box::<autofilter::AutoFilter>::default(),
        "gate" => Box::<gate::Gate>::default(),
        "transient" => Box::<transient::Transient>::default(),
        "ducker" => Box::<ducker::Ducker>::default(),
        _ => Box::<utility::Utility>::default(),
    };
    for &(id, value) in params {
        node.set_param(ParamId(id), value);
    }
    (node, analyzer)
}

/// Looks up an instrument type.
pub fn instrument_type(type_id: &str) -> Option<&'static InstrumentType> {
    INSTRUMENTS.iter().find(|t| t.type_id == type_id)
}

/// Creates a sample instrument playing `regions` (off the audio thread).
pub fn create_sfz(
    params: &[(u64, f32)],
    regions: Vec<sfz_player::SfzRegion>,
    setup: sfz_player::SfzSetup,
) -> Box<dyn AudioNode> {
    let mut node: Box<dyn AudioNode> = Box::new(sfz_player::SfzPlayer::new(regions, setup));
    for &(id, value) in params {
        node.set_param(ParamId(id), value);
    }
    node
}

/// Creates an instrument (off the audio thread). Unknown types give a polysynth.
/// `samples` are (key, audio) pairs: the root sample, or one per pad in drum mode.
pub fn create_instrument(
    type_id: &str,
    params: &[(u64, f32)],
    samples: &[(u8, Arc<AudioData>)],
) -> Box<dyn AudioNode> {
    let mut node: Box<dyn AudioNode> = match type_id {
        SFZ => Box::new(sfz_player::SfzPlayer::new(Vec::new(), Default::default())),
        SAMPLER => Box::new(sampler::Sampler::new(
            samples
                .iter()
                .map(|(k, a)| sampler::Zone::new(*k, a))
                .collect(),
        )),
        "fm" => Box::<fm::Fm>::default(),
        "acid" => Box::<acid::Acid>::default(),
        "organ" => Box::<organ::Organ>::default(),
        "epiano" => Box::<epiano::EPiano>::default(),
        "pluck" => Box::<pluck::Pluck>::default(),
        "strings" => Box::<strings::Strings>::default(),
        "drums" => Box::<drums::Drums>::default(),
        "wavetable" => Box::<wavetable::Wavetable>::default(),
        "mallets" => Box::<mallets::Mallets>::default(),
        _ => Box::new(polysynth::Polysynth::new()),
    };
    for &(id, value) in params {
        node.set_param(ParamId(id), value);
    }
    node
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_ids_match_param_indices() {
        for t in INSTRUMENTS {
            for (i, p) in t.params.iter().enumerate() {
                assert_eq!(p.id.0, i as u64, "{} param {}", t.name, p.name);
                assert!(p.id.0 < 100, "ids ≥ 100 are reserved for the track");
            }
            for (name, values) in t.presets {
                assert!(
                    values.iter().all(|(id, _)| (*id as usize) < t.params.len()),
                    "{name}"
                );
            }
        }
        for t in EFFECTS {
            for (i, p) in t.params.iter().enumerate() {
                assert_eq!(p.id.0, i as u64, "{} param {}", t.name, p.name);
            }
            let (n, a) = create_effect(t.type_id, &[]);
            assert_eq!(n.num_outputs(), 2);
            assert_eq!(a.is_some(), t.type_id == "eq");
        }
        assert!(instrument_type("nope").is_none());
        let n = create_instrument(SAMPLER, &[(sampler::id::DRUM, 1.0)], &[]);
        assert_eq!(n.num_outputs(), 2);
    }
}
