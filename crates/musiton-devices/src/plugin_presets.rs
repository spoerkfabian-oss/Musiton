//! Factory presets for plugins Musiton knows. A preset names the plugin's parameters and
//! gives each value as the plugin itself writes it ("-6.0 dB", "Sync"); parameters it does
//! not name keep the plugin's default.

/// One preset of a plugin.
#[derive(Debug, Clone, Copy)]
pub struct PluginPreset {
    /// Display name.
    pub name: &'static str,
    /// What it sounds like and is good for, in a few words.
    pub about: &'static str,
    /// Genre ids (see [`crate::genres`]) it fits.
    pub genres: &'static [&'static str],
    /// (parameter name, value as text).
    pub values: &'static [(&'static str, &'static str)],
}

impl PluginPreset {
    /// Whether the preset fits genre `id`.
    pub fn has_genre(&self, id: &str) -> bool {
        self.genres.contains(&id)
    }
}

/// The ids of Soundify: as a CLAP and as a VST3 plugin.
const SOUNDIFY_IDS: [&str; 2] = ["org.soundify.synth", "536F756E64696679576176657461626C"];

/// The presets for the plugin with `plugin_id` (none for plugins Musiton does not know).
pub fn plugin_presets(plugin_id: &str) -> &'static [PluginPreset] {
    if SOUNDIFY_IDS.contains(&plugin_id) {
        SOUNDIFY
    } else {
        &[]
    }
}

/// Presets for Soundify. It has no filter: brightness comes from the wavetable position and
/// the warp modes.
const SOUNDIFY: &[PluginPreset] = &[
    PluginPreset {
        name: "Wide saw lead",
        about: "Big detuned saws with an octave on top, for drops and hooks",
        genres: &["edm", "hardstyle", "house", "hyperpop"],
        values: &[
            ("A Wavetable", "Basic Shapes"),
            ("A WT Position", "67 %"),
            ("A Unison", "7"),
            ("A Detune", "18 ct"),
            ("A Width", "90 %"),
            ("B On", "On"),
            ("B Wavetable", "Saw to Square"),
            ("B Octave", "+1 oct"),
            ("B Unison", "5"),
            ("B Detune", "14 ct"),
            ("B Level", "-9 dB"),
            ("Amp Sustain", "-2 dB"),
            ("Amp Release", "180 ms"),
        ],
    },
    PluginPreset {
        name: "Reese with sub",
        about: "Slowly beating detuned saws over a clean sine sub",
        genres: &["raw", "hardstyle", "techno", "trap"],
        values: &[
            ("A Octave", "-1 oct"),
            ("A Unison", "3"),
            ("A Detune", "20 ct"),
            ("A Width", "40 %"),
            ("B On", "On"),
            ("B Wavetable", "Saw to Square"),
            ("B Octave", "-1 oct"),
            ("B Fine", "9 ct"),
            ("B Level", "-6 dB"),
            ("Sub On", "On"),
            ("Sub Octave", "-2 oct"),
            ("Sub Level", "-3 dB"),
            ("Amp Sustain", "0 dB"),
            ("Amp Release", "90 ms"),
        ],
    },
    PluginPreset {
        name: "Sync screech",
        about: "Hard-synced saw that cuts through; automate \"A Warp Amount\"",
        genres: &["raw", "hardstyle", "tekk"],
        values: &[
            ("A Warp Mode", "Sync"),
            ("A Warp Amount", "45 %"),
            ("A Unison", "3"),
            ("A Detune", "12 ct"),
            ("A Width", "50 %"),
            ("Amp Sustain", "0 dB"),
            ("Amp Release", "70 ms"),
        ],
    },
    PluginPreset {
        name: "FM bell keys",
        about: "Glassy bell that rings out",
        genres: &["phonk", "trap", "house", "hyperpop", "orchestral"],
        values: &[
            ("A WT Position", "0 %"),
            ("A Warp Mode", "FM"),
            ("A Warp Amount", "30 %"),
            ("A Unison", "1"),
            ("B Wavetable", "Basic Shapes"),
            ("B WT Position", "0 %"),
            ("B Octave", "+2 oct"),
            ("B Semitones", "-5 st"),
            ("Amp Decay", "1.80 s"),
            ("Amp Sustain", "-inf dB"),
            ("Amp Release", "1.20 s"),
            ("Master", "2 dB"),
        ],
    },
    PluginPreset {
        name: "Vowel pad",
        about: "Soft choir-like pad that swells in",
        genres: &["orchestral", "edm", "house", "trap", "phonk"],
        values: &[
            ("A Wavetable", "Vocal"),
            ("A WT Position", "20 %"),
            ("A Unison", "7"),
            ("A Detune", "11 ct"),
            ("A Width", "100 %"),
            ("B On", "On"),
            ("B Wavetable", "Vocal"),
            ("B WT Position", "75 %"),
            ("B Unison", "5"),
            ("B Detune", "9 ct"),
            ("B Level", "-5 dB"),
            ("Amp Attack", "600 ms"),
            ("Amp Sustain", "-1 dB"),
            ("Amp Release", "1.50 s"),
        ],
    },
    PluginPreset {
        name: "Fifth stab",
        about: "Short hollow stab with a fifth built in",
        genres: &["techno", "house", "tekk"],
        values: &[
            ("A Wavetable", "Saw to Square"),
            ("A WT Position", "40 %"),
            ("A Warp Mode", "PWM"),
            ("A Warp Amount", "30 %"),
            ("A Unison", "3"),
            ("A Detune", "9 ct"),
            ("B On", "On"),
            ("B Semitones", "+7 st"),
            ("B Level", "-5 dB"),
            ("Amp Decay", "480 ms"),
            ("Amp Sustain", "-inf dB"),
            ("Amp Release", "140 ms"),
            ("Master", "3 dB"),
        ],
    },
    PluginPreset {
        name: "FM growl bass",
        about: "Metallic talking bass; automate \"A WT Position\"",
        genres: &["edm", "trap", "phonk", "raw"],
        values: &[
            ("A Wavetable", "Digital FM"),
            ("A WT Position", "50 %"),
            ("A Warp Mode", "Bend +"),
            ("A Warp Amount", "35 %"),
            ("A Octave", "-1 oct"),
            ("A Unison", "2"),
            ("A Detune", "8 ct"),
            ("A Width", "30 %"),
            ("Sub On", "On"),
            ("Sub Octave", "-2 oct"),
            ("Sub Level", "-4 dB"),
            ("Amp Sustain", "0 dB"),
            ("Amp Release", "80 ms"),
        ],
    },
    PluginPreset {
        name: "Air pluck",
        about: "Bright short pluck with a breath of noise",
        genres: &["edm", "hyperpop", "house", "trap", "hardstyle"],
        values: &[
            ("A Unison", "5"),
            ("A Detune", "13 ct"),
            ("A Width", "85 %"),
            ("Noise On", "On"),
            ("Noise Type", "Pink"),
            ("Noise Level", "-24 dB"),
            ("Amp Attack", "1 ms"),
            ("Amp Decay", "560 ms"),
            ("Amp Sustain", "-inf dB"),
            ("Amp Release", "200 ms"),
            ("Master", "5 dB"),
        ],
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn presets_are_named_once_and_every_genre_has_one() {
        for id in SOUNDIFY_IDS {
            let presets = plugin_presets(id);
            let names: HashSet<_> = presets.iter().map(|p| p.name).collect();
            assert_eq!(names.len(), presets.len());
            for p in presets {
                let set: HashSet<_> = p.values.iter().map(|(n, _)| n).collect();
                assert_eq!(set.len(), p.values.len(), "{}: a parameter twice", p.name);
                for g in p.genres {
                    assert!(crate::genres::genre(g).is_some(), "{}: {g}", p.name);
                }
            }
            for g in crate::genres::GENRES {
                assert!(presets.iter().any(|p| p.has_genre(g.id)), "{}", g.id);
            }
        }
        assert!(plugin_presets("other").is_empty());
    }
}
