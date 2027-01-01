//! Built-in instruments and effects for Musiton (they implement `musiton_engine::node::AudioNode`).

pub mod chains;
pub mod controllers;
pub mod effects;
pub mod genres;
pub mod instruments;
pub mod midi_fx;
pub mod plugin_presets;
pub mod shade;
pub mod voices;

pub use instruments::{
    acid, drum_rack, drums, epiano, fm, granular, mallets, morph, organ, pluck, polysynth, sampler,
    sfz_player, strings, wavetable,
};

use std::sync::Arc;

use musiton_core::audio::AudioData;
use musiton_core::ids::ParamId;
use musiton_core::parallel;
use musiton_core::params::ParamInfo;
use musiton_engine::node::AudioNode;

/// Type id of the polysynth.
pub const POLYSYNTH: &str = "polysynth";
/// Type id of the sampler.
pub const SAMPLER: &str = "sampler";
/// Type id of the drum rack.
pub const DRUM_RACK: &str = "drumrack";
/// Type id of the morph synth.
pub const MORPH: &str = "morph";
/// Type id of the granular instrument.
pub const GRANULAR: &str = "granular";
/// Type id of the convolution reverb.
pub const CONVOLUTION: &str = "convolution";
/// Type id of the sample instrument (SFZ player).
pub const SFZ: &str = "sfz";

/// The parameter that holds the key at which an instrument plays its sample as it is.
pub fn root_param(type_id: &str) -> Option<u64> {
    match type_id {
        SAMPLER => Some(sampler::id::ROOT),
        GRANULAR => Some(granular::id::ROOT),
        _ => None,
    }
}

/// Makes an instrument from (key, audio) samples.
pub type CreateInstrument = fn(&[(u8, Arc<AudioData>)]) -> Box<dyn AudioNode>;
/// Makes an effect, with the analyzer its output feeds when it has a display.
pub type CreateEffect = fn() -> (
    Box<dyn AudioNode>,
    Option<Arc<musiton_engine::nodes::Analyzer>>,
);

/// A built-in instrument type.
#[derive(Debug, Clone, Copy)]
pub struct InstrumentType {
    /// Stable id stored in projects.
    pub type_id: &'static str,
    /// Display name.
    pub name: &'static str,
    /// Its parameters.
    pub params: &'static [ParamInfo],
    /// Whether it needs samples to make any sound.
    pub uses_samples: bool,
    /// Factory presets: (name, parameter values).
    pub presets: &'static [(&'static str, &'static [(u64, f32)])],
    /// Makes a new instance from (key, audio) samples (off the audio thread).
    pub create: CreateInstrument,
}

/// All built-in instruments.
pub const INSTRUMENTS: [InstrumentType; 15] = [
    InstrumentType {
        type_id: POLYSYNTH,
        create: |_| Box::new(polysynth::Polysynth::new()),
        name: "Polysynth",
        params: &polysynth::PARAMS,
        uses_samples: false,
        presets: polysynth::PRESETS,
    },
    InstrumentType {
        type_id: SAMPLER,
        create: |samples| {
            Box::new(sampler::Sampler::new(
                samples
                    .iter()
                    .map(|(k, a)| sampler::Zone::new(*k, a))
                    .collect(),
            ))
        },
        name: "Sampler",
        params: &sampler::PARAMS,
        uses_samples: true,
        presets: &[],
    },
    InstrumentType {
        type_id: "fm",
        create: |_| Box::<fm::Fm>::default(),
        name: "FM synth",
        params: &fm::PARAMS,
        uses_samples: false,
        presets: fm::PRESETS,
    },
    InstrumentType {
        type_id: "acid",
        create: |_| Box::<acid::Acid>::default(),
        name: "Acid bass",
        params: &acid::PARAMS,
        uses_samples: false,
        presets: acid::PRESETS,
    },
    InstrumentType {
        type_id: "organ",
        create: |_| Box::<organ::Organ>::default(),
        name: "Organ",
        params: &organ::PARAMS,
        uses_samples: false,
        presets: organ::PRESETS,
    },
    InstrumentType {
        type_id: "epiano",
        create: |_| Box::<epiano::EPiano>::default(),
        name: "Electric piano",
        params: &epiano::PARAMS,
        uses_samples: false,
        presets: epiano::PRESETS,
    },
    InstrumentType {
        type_id: "pluck",
        create: |_| Box::<pluck::Pluck>::default(),
        name: "Plucked strings",
        params: &pluck::PARAMS,
        uses_samples: false,
        presets: pluck::PRESETS,
    },
    InstrumentType {
        type_id: "strings",
        create: |_| Box::<strings::Strings>::default(),
        name: "String ensemble",
        params: &strings::PARAMS,
        uses_samples: false,
        presets: strings::PRESETS,
    },
    InstrumentType {
        type_id: "drums",
        create: |_| Box::<drums::Drums>::default(),
        name: "Drum synth",
        params: &drums::PARAMS,
        uses_samples: false,
        presets: drums::PRESETS,
    },
    InstrumentType {
        type_id: DRUM_RACK,
        create: |samples| Box::new(drum_rack::DrumRack::new(samples)),
        name: "Drum rack",
        params: &drum_rack::PARAMS,
        uses_samples: false,
        presets: drum_rack::PRESETS,
    },
    InstrumentType {
        type_id: "wavetable",
        create: |_| Box::<wavetable::Wavetable>::default(),
        name: "Wavetable synth",
        params: &wavetable::PARAMS,
        uses_samples: false,
        presets: wavetable::PRESETS,
    },
    InstrumentType {
        type_id: MORPH,
        create: |_| Box::<morph::Morph>::default(),
        name: "Morph synth",
        params: &morph::PARAMS,
        uses_samples: false,
        presets: morph::PRESETS,
    },
    InstrumentType {
        type_id: "mallets",
        create: |_| Box::<mallets::Mallets>::default(),
        name: "Mallets",
        params: &mallets::PARAMS,
        uses_samples: false,
        presets: mallets::PRESETS,
    },
    InstrumentType {
        type_id: GRANULAR,
        create: |samples| Box::new(granular::Granular::new(samples.first().map(|s| &s.1))),
        name: "Granular",
        params: &granular::PARAMS,
        uses_samples: false,
        presets: granular::PRESETS,
    },
    InstrumentType {
        type_id: SFZ,
        create: |_| Box::new(sfz_player::SfzPlayer::new(Vec::new(), Default::default())),
        name: "Sample instrument",
        params: &sfz_player::PARAMS,
        uses_samples: true,
        presets: &[("Init", &[])],
    },
];

/// What an effect is for; the menu that adds effects is sorted by it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum EffectGroup {
    Tone,
    Space,
    Tools,
    Volume,
    Distortion,
    Movement,
}

impl EffectGroup {
    /// Display name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Tone => "Tone",
            Self::Space => "Space",
            Self::Tools => "Tools",
            Self::Volume => "Volume",
            Self::Distortion => "Distortion",
            Self::Movement => "Movement",
        }
    }
}

/// A built-in effect type.
#[derive(Debug, Clone, Copy)]
pub struct EffectType {
    /// What it is for.
    pub group: EffectGroup,
    /// Stable id stored in projects.
    pub type_id: &'static str,
    /// Display name.
    pub name: &'static str,
    /// Its parameters.
    pub params: &'static [ParamInfo],
    /// The switch that makes the effect listen to its sidechain input (inputs 2 and 3).
    pub sidechain_param: Option<u64>,
    /// Factory presets: (name, parameter values). Parameters a preset does not list are at
    /// their defaults.
    pub presets: effects::presets::Presets,
    /// Makes a new instance, with the analyzer its output feeds when it has a display.
    pub create: CreateEffect,
}

/// A built-in MIDI effect type (runs before the instrument of an instrument track).
pub struct MidiEffectType {
    /// Stable id stored in song files (never renamed).
    pub type_id: &'static str,
    /// Display name.
    pub name: &'static str,
    /// Parameters (ids are their index).
    pub params: &'static [ParamInfo],
    /// Factory presets: (name, parameter values); "Init" first.
    pub presets: effects::presets::Presets,
    /// Makes a new instance with default parameters.
    pub create: fn() -> Box<dyn musiton_engine::midi_fx::MidiEffect>,
}

/// All built-in MIDI effects (type ids are stored in songs: never renamed).
pub const MIDI_EFFECTS: &[MidiEffectType] = &[
    MidiEffectType {
        type_id: "arp",
        name: "Arpeggiator",
        params: &midi_fx::arp::PARAMS,
        presets: midi_fx::arp::PRESETS,
        create: || Box::<midi_fx::arp::Arp>::default(),
    },
    MidiEffectType {
        type_id: "chord",
        name: "Chord",
        params: &midi_fx::chord::PARAMS,
        presets: midi_fx::chord::PRESETS,
        create: || Box::<midi_fx::chord::Chord>::default(),
    },
    MidiEffectType {
        type_id: "scale",
        name: "Scale",
        params: &midi_fx::scale::PARAMS,
        presets: midi_fx::scale::PRESETS,
        create: || Box::<midi_fx::scale::ScaleFx>::default(),
    },
    MidiEffectType {
        type_id: "velocity",
        name: "Velocity",
        params: &midi_fx::velocity::PARAMS,
        presets: midi_fx::velocity::PRESETS,
        create: || Box::<midi_fx::velocity::Velocity>::default(),
    },
    MidiEffectType {
        type_id: "random",
        name: "Random",
        params: &midi_fx::random::PARAMS,
        presets: midi_fx::random::PRESETS,
        create: || Box::<midi_fx::random::Random>::default(),
    },
    MidiEffectType {
        type_id: "notelength",
        name: "Note length",
        params: &midi_fx::note_length::PARAMS,
        presets: midi_fx::note_length::PRESETS,
        create: || Box::<midi_fx::note_length::NoteLength>::default(),
    },
];

/// The MIDI effect type with `type_id`.
pub fn midi_effect_type(type_id: &str) -> Option<&'static MidiEffectType> {
    MIDI_EFFECTS.iter().find(|t| t.type_id == type_id)
}

/// A new MIDI effect of `type_id` with `params` (id, plain value) set; `None` for an
/// unknown type.
pub fn create_midi_effect(
    type_id: &str,
    params: &[(u64, f32)],
) -> Option<Box<dyn musiton_engine::midi_fx::MidiEffect>> {
    let mut fx = (midi_effect_type(type_id)?.create)();
    for &(id, v) in params {
        fx.set_param(musiton_core::ids::ParamId(id), v);
    }
    Some(fx)
}

/// All built-in effects.
pub const EFFECTS: [EffectType; 24] = [
    EffectType {
        group: EffectGroup::Tone,
        type_id: "eq",
        create: || {
            let a = musiton_engine::nodes::Analyzer::new();
            (Box::new(effects::eq::Eq::new(a.clone())), Some(a))
        },
        name: "EQ",
        params: &effects::eq::PARAMS,
        sidechain_param: None,
        presets: effects::presets::EQ,
    },
    EffectType {
        group: EffectGroup::Volume,
        type_id: "compressor",
        create: || (Box::<effects::compressor::Compressor>::default(), None),
        name: "Compressor",
        params: &effects::compressor::PARAMS,
        sidechain_param: Some(effects::compressor::id::SIDECHAIN),
        presets: effects::presets::COMPRESSOR,
    },
    EffectType {
        group: EffectGroup::Space,
        type_id: "delay",
        create: || (Box::<effects::delay::Delay>::default(), None),
        name: "Delay",
        params: &effects::delay::PARAMS,
        sidechain_param: None,
        presets: effects::presets::DELAY,
    },
    EffectType {
        group: EffectGroup::Space,
        type_id: "reverb",
        create: || (Box::<effects::reverb::Reverb>::default(), None),
        name: "Reverb",
        params: &effects::reverb::PARAMS,
        sidechain_param: None,
        presets: effects::presets::REVERB,
    },
    EffectType {
        group: EffectGroup::Distortion,
        type_id: "saturation",
        create: || (Box::<effects::saturation::Saturation>::default(), None),
        name: "Saturation",
        params: &effects::saturation::PARAMS,
        sidechain_param: None,
        presets: effects::presets::SATURATION,
    },
    EffectType {
        group: EffectGroup::Volume,
        type_id: "limiter",
        create: || (Box::<effects::limiter::Limiter>::default(), None),
        name: "Limiter",
        params: &effects::limiter::PARAMS,
        sidechain_param: None,
        presets: effects::presets::LIMITER,
    },
    EffectType {
        group: EffectGroup::Tools,
        type_id: "utility",
        create: || (Box::<effects::utility::Utility>::default(), None),
        name: "Utility",
        params: &effects::utility::PARAMS,
        sidechain_param: None,
        presets: effects::presets::UTILITY,
    },
    EffectType {
        group: EffectGroup::Movement,
        type_id: "chorus",
        create: || (Box::new(effects::modulation::Modulation::chorus()), None),
        name: "Chorus",
        params: &effects::modulation::chorus::PARAMS,
        sidechain_param: None,
        presets: effects::presets::CHORUS,
    },
    EffectType {
        group: EffectGroup::Movement,
        type_id: "flanger",
        create: || (Box::new(effects::modulation::Modulation::flanger()), None),
        name: "Flanger",
        params: &effects::modulation::flanger::PARAMS,
        sidechain_param: None,
        presets: effects::presets::FLANGER,
    },
    EffectType {
        group: EffectGroup::Movement,
        type_id: "phaser",
        create: || (Box::<effects::phaser::Phaser>::default(), None),
        name: "Phaser",
        params: &effects::phaser::PARAMS,
        sidechain_param: None,
        presets: effects::presets::PHASER,
    },
    EffectType {
        group: EffectGroup::Tone,
        type_id: "autofilter",
        create: || (Box::<effects::autofilter::AutoFilter>::default(), None),
        name: "Auto filter / wah",
        params: &effects::autofilter::PARAMS,
        sidechain_param: None,
        presets: effects::presets::AUTOFILTER,
    },
    EffectType {
        group: EffectGroup::Volume,
        type_id: "gate",
        create: || (Box::<effects::gate::Gate>::default(), None),
        name: "Gate",
        params: &effects::gate::PARAMS,
        sidechain_param: Some(effects::gate::id::SIDECHAIN),
        presets: effects::presets::GATE,
    },
    EffectType {
        group: EffectGroup::Volume,
        type_id: "transient",
        create: || (Box::<effects::transient::Transient>::default(), None),
        name: "Transient shaper",
        params: &effects::transient::PARAMS,
        sidechain_param: None,
        presets: effects::presets::TRANSIENT,
    },
    EffectType {
        group: EffectGroup::Volume,
        type_id: "ducker",
        create: || (Box::<effects::ducker::Ducker>::default(), None),
        name: "Ducker (pumping)",
        params: &effects::ducker::PARAMS,
        sidechain_param: None,
        presets: effects::presets::DUCKER,
    },
    EffectType {
        group: EffectGroup::Movement,
        type_id: "tremolo",
        create: || (Box::<effects::tremolo::Tremolo>::default(), None),
        name: "Tremolo / auto pan",
        params: &effects::tremolo::PARAMS,
        sidechain_param: None,
        presets: effects::tremolo::PRESETS,
    },
    EffectType {
        group: EffectGroup::Distortion,
        type_id: "bitcrusher",
        create: || (Box::<effects::bitcrusher::BitCrusher>::default(), None),
        name: "Bit crusher",
        params: &effects::bitcrusher::PARAMS,
        sidechain_param: None,
        presets: effects::bitcrusher::PRESETS,
    },
    EffectType {
        group: EffectGroup::Volume,
        type_id: "multiband",
        create: || (Box::<effects::multiband::Multiband>::default(), None),
        name: "Multiband dynamics",
        params: &effects::multiband::PARAMS,
        sidechain_param: Some(effects::multiband::id::SIDECHAIN),
        presets: effects::multiband::PRESETS,
    },
    EffectType {
        group: EffectGroup::Distortion,
        type_id: "multidrive",
        create: || (Box::<effects::multidrive::MultiDrive>::default(), None),
        name: "Multiband distortion",
        params: &effects::multidrive::PARAMS,
        sidechain_param: None,
        presets: effects::multidrive::PRESETS,
    },
    EffectType {
        group: EffectGroup::Distortion,
        type_id: "vintage",
        create: || (Box::<effects::vintage::Vintage>::default(), None),
        name: "Vintage",
        params: &effects::vintage::PARAMS,
        sidechain_param: None,
        presets: effects::vintage::PRESETS,
    },
    EffectType {
        group: EffectGroup::Movement,
        type_id: "beatrepeat",
        create: || (Box::<effects::beatrepeat::BeatRepeat>::default(), None),
        name: "Beat repeat",
        params: &effects::beatrepeat::PARAMS,
        sidechain_param: None,
        presets: effects::beatrepeat::PRESETS,
    },
    EffectType {
        group: EffectGroup::Movement,
        type_id: "timeshaper",
        create: || (Box::<effects::timeshaper::TimeShaper>::default(), None),
        name: "Time shaper",
        params: &effects::timeshaper::PARAMS,
        sidechain_param: None,
        presets: effects::timeshaper::PRESETS,
    },
    EffectType {
        group: EffectGroup::Tools,
        type_id: "loudness",
        create: || (Box::<effects::loudness::Loudness>::default(), None),
        name: "Loudness (one knob)",
        params: &effects::loudness::PARAMS,
        sidechain_param: None,
        presets: effects::loudness::PRESETS,
    },
    EffectType {
        group: EffectGroup::Space,
        type_id: CONVOLUTION,
        create: || (Box::new(effects::convolution::Convolution::new(None)), None),
        name: "Convolution reverb",
        params: &effects::convolution::PARAMS,
        sidechain_param: None,
        presets: effects::convolution::PRESETS,
    },
    EffectType {
        group: EffectGroup::Tools,
        type_id: "analyzer",
        create: || {
            let a = musiton_engine::nodes::Analyzer::stereo(effects::analyzer::HISTORY);
            let fx = effects::analyzer::AnalyzerFx::new(a.clone());
            (Box::new(fx), Some(a))
        },
        name: "Analyzer",
        params: &effects::analyzer::PARAMS,
        sidechain_param: None,
        presets: effects::analyzer::PRESETS,
    },
];

/// Parallel effect paths (`musiton_core::parallel`). Not in [`EFFECTS`]: the audio graph
/// is wired around it, and as a plain effect it lets the sound through.
static PARALLEL: EffectType = EffectType {
    group: EffectGroup::Tools,
    type_id: parallel::TYPE_ID,
    create: || (Box::new(musiton_engine::nodes::Mix::new(2)), None),
    name: parallel::NAME,
    params: &parallel::PARAMS,
    sidechain_param: None,
    presets: &[],
};

/// Looks up an effect type.
pub fn effect_type(type_id: &str) -> Option<&'static EffectType> {
    if type_id == PARALLEL.type_id {
        return Some(&PARALLEL);
    }
    EFFECTS.iter().find(|t| t.type_id == type_id)
}

/// Creates an effect (off the audio thread). Effects with a display of their own (EQ,
/// analyzer) also return the analyzer they feed. Unknown types give a utility.
pub fn create_effect(
    type_id: &str,
    params: &[(u64, f32)],
) -> (
    Box<dyn AudioNode>,
    Option<Arc<musiton_engine::nodes::Analyzer>>,
) {
    let (mut node, analyzer) = effect_type(type_id)
        .or_else(|| effect_type("utility"))
        .map_or_else(
            || {
                (
                    Box::<effects::utility::Utility>::default() as Box<dyn AudioNode>,
                    None,
                )
            },
            |t| (t.create)(),
        );
    for &(id, value) in params {
        node.set_param(ParamId(id), value);
    }
    (node, analyzer)
}

/// Like [`create_effect`], for an effect that can play a recording of the user: the
/// convolution reverb takes the room from it.
pub fn create_effect_with(
    type_id: &str,
    params: &[(u64, f32)],
    recording: Option<Arc<AudioData>>,
) -> (
    Box<dyn AudioNode>,
    Option<Arc<musiton_engine::nodes::Analyzer>>,
) {
    if type_id != CONVOLUTION || recording.is_none() {
        return create_effect(type_id, params);
    }
    let mut node = Box::new(effects::convolution::Convolution::new(recording));
    for &(id, value) in params {
        node.set_param(ParamId(id), value);
    }
    (node, None)
}

/// Parameters of an effect that only count when it is made: a change needs a new instance,
/// so they cannot be automated.
pub fn fixed_params(type_id: &str) -> &'static [u64] {
    match type_id {
        CONVOLUTION => &effects::convolution::FIXED,
        parallel::TYPE_ID => &parallel::FIXED,
        _ => &[],
    }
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

/// Creates the plain Sampler from mapped zones (off the audio thread).
pub fn create_sampler(
    params: &[(u64, f32)],
    zones: &[(u8, sampler::ZoneMap, Arc<AudioData>)],
) -> Box<dyn AudioNode> {
    let mut node: Box<dyn AudioNode> = Box::new(sampler::Sampler::new(
        zones
            .iter()
            .map(|(k, m, a)| sampler::Zone::mapped(*k, *m, a))
            .collect(),
    ));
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
    let ty = instrument_type(type_id).or_else(|| instrument_type(POLYSYNTH));
    let mut node = ty.map_or_else(
        || Box::new(polysynth::Polysynth::new()) as Box<dyn AudioNode>,
        |t| (t.create)(samples),
    );
    for &(id, value) in params {
        node.set_param(ParamId(id), value);
    }
    node
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_engine::node::{AudioIo, ProcessContext};

    #[test]
    fn every_registered_device_is_created_by_its_entry() {
        let mut ids: Vec<&str> = INSTRUMENTS
            .iter()
            .map(|t| t.type_id)
            .chain(EFFECTS.iter().map(|t| t.type_id))
            .chain(MIDI_EFFECTS.iter().map(|t| t.type_id))
            .collect();
        for t in MIDI_EFFECTS {
            let mut fx = (t.create)();
            fx.prepare(48_000.0);
            assert_eq!(fx.params().len(), t.params.len(), "{}", t.type_id);
            assert!(create_midi_effect(t.type_id, &[(0, 1.0)]).is_some());
        }
        assert!(create_midi_effect("nope", &[]).is_none());
        for t in INSTRUMENTS {
            let mut n = (t.create)(&[]);
            n.prepare(48_000.0, 64);
        }
        for t in EFFECTS {
            let (mut n, analyzer) = (t.create)();
            n.prepare(48_000.0, 64);
            // An effect that returns an analyzer of its own also feeds it.
            if let Some(a) = analyzer {
                let ins = vec![vec![0.5; 64]; n.num_inputs()];
                let mut outs = vec![vec![0.0; 64]; n.num_outputs()];
                let tempo = musiton_core::TempoMap::default();
                let ctx = ProcessContext {
                    sample_rate: 48_000.0,
                    frames: 64,
                    playing: false,
                    sample_pos: 0,
                    tempo: &tempo,
                    meter: Default::default(),
                    key: None,
                    metronome: None,
                    inputs: &[],
                    recording: false,
                    punch: None,
                    live_midi: &[],
                };
                n.process(&ctx, &mut AudioIo::new(&ins, &mut outs, 64), &[]);
                assert!(a.latest(64).iter().all(|x| *x != 0.0), "{}", t.type_id);
            }
        }
        let all = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), all, "type ids must be unique");
    }

    #[test]
    fn every_knob_of_a_big_instrument_has_a_group() {
        // The drum rack shows one pad at a time, the SFZ player has four knobs.
        for t in INSTRUMENTS
            .iter()
            .filter(|t| ![DRUM_RACK, SFZ].contains(&t.type_id))
        {
            for p in t.params {
                assert!(
                    !p.group.is_empty(),
                    "{}: {} has no group",
                    t.type_id,
                    p.name
                );
            }
        }
    }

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
            assert_eq!(a.is_some(), (t.create)().1.is_some(), "{}", t.type_id);
        }
        for t in MIDI_EFFECTS {
            for (i, p) in t.params.iter().enumerate() {
                assert_eq!(p.id.0, i as u64, "{} param {}", t.name, p.name);
                assert!(p.id.0 < musiton_engine::midi_fx::MIDI_FX_BYPASS);
            }
        }
        assert!(instrument_type("nope").is_none());
        let n = create_instrument(SAMPLER, &[(sampler::id::DRUM, 1.0)], &[]);
        assert_eq!(n.num_outputs(), 2);
    }
}
