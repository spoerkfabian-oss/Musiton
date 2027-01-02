//! A MusiRaw song: key, tempo, rhythm style, sounds with a few big controls, and sections
//! of chords played in an order. Saved as JSON (`.musiraw`); a Musiton song is made from
//! it (see `build.rs`).

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::chords::{Chord, Quality};

/// File extension of MusiRaw songs.
pub const EXTENSION: &str = "musiraw";

/// How the chords are played, after the Raw templates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Style {
    /// Gapless sixteenths accented by velocity, sliding 60 ms into each chord.
    Raw,
    /// Held chords that slide into each other, 120 BPM.
    Flow,
    /// Two-beat slides.
    Slides,
    /// Slowed: held chords, half-time drums, 90 BPM.
    Slowed,
    /// Ambient: long held chords, long room, no drums, 70 BPM.
    Ambient,
}

impl Style {
    /// All styles, in menu order.
    pub const ALL: [Style; 5] = [
        Style::Raw,
        Style::Flow,
        Style::Slides,
        Style::Slowed,
        Style::Ambient,
    ];

    /// Name in the menu.
    pub fn name(self) -> &'static str {
        match self {
            Style::Raw => "Raw (sixteenths)",
            Style::Flow => "Flow",
            Style::Slides => "Slides",
            Style::Slowed => "Slowed",
            Style::Ambient => "Ambient",
        }
    }

    /// The tempo the style is made for.
    pub fn bpm(self) -> f32 {
        match self {
            Style::Raw | Style::Flow | Style::Slides => 120.0,
            Style::Slowed => 90.0,
            Style::Ambient => 70.0,
        }
    }

    /// Seconds every voice slides into the next chord.
    pub fn glide(self) -> f32 {
        match self {
            Style::Raw => 0.06,
            Style::Slides => 0.15,
            Style::Flow => 0.2,
            Style::Slowed => 0.25,
            Style::Ambient => 0.4,
        }
    }
}

/// The few big controls (each 0 … 1).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Controls {
    /// Brightness of the chords (low-pass 2 … 18 kHz).
    pub brightness: f32,
    /// Level of the saw an octave below (the body).
    pub body: f32,
    /// How long the chords slide into each other (×¼ … ×4 of the style's glide).
    pub glide: f32,
    /// Reverb (the only stereo).
    pub room: f32,
    /// Level of the sub under the chords.
    pub sub: f32,
}

impl Default for Controls {
    fn default() -> Self {
        // The approved Raw sound: 12 kHz, octave saw 0.8, the style's glide, reverb
        // mix 0.25, sub −5 dB.
        Self {
            brightness: (12_000.0_f32 / 2_000.0).ln() / 9.0_f32.ln(),
            body: 0.8,
            glide: 0.5,
            room: 0.25 / 0.6,
            sub: 15.0 / 24.0,
        }
    }
}

/// The sounds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sounds {
    /// Polysynth preset of the chords.
    pub chords: String,
    /// Polysynth preset of the sub.
    pub sub: String,
    /// Drum-synth preset, or "None".
    pub drums: String,
}

impl Default for Sounds {
    fn default() -> Self {
        Self {
            chords: CHORD_SOUNDS[0].into(),
            sub: SUB_SOUNDS[0].into(),
            drums: DRUM_KITS[0].into(),
        }
    }
}

/// Chord sounds (polysynth presets of the Raw environment).
pub const CHORD_SOUNDS: [&str; 3] = ["Raw stab", "Raw reese", "Supersaw"];
/// Sub sounds.
pub const SUB_SOUNDS: [&str; 3] = ["Sine sub", "Dirty sub", "Bass"];
/// Drum kits ("None" = no drums).
pub const DRUM_KITS: [&str; 3] = ["Punchy", "808 style", "None"];

/// One chord in a section.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Slot {
    /// The chord.
    pub chord: Chord,
    /// Length in beats.
    pub beats: u32,
}

/// A section: chords one after another.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Section {
    /// Name ("Intro", "Part", "Chorus" …).
    pub name: String,
    /// The chords.
    pub chords: Vec<Slot>,
    /// Drums play in it.
    pub drums: bool,
}

impl Section {
    /// Length in beats.
    pub fn beats(&self) -> u32 {
        self.chords.iter().map(|c| c.beats).sum()
    }
}

/// A MusiRaw song.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RawSong {
    /// File format version (see [`RawSong::VERSION`]).
    pub version: u32,
    /// Key root (0 = C).
    pub key: u8,
    /// Minor key.
    pub minor: bool,
    /// Tempo.
    pub bpm: f32,
    /// Rhythm style.
    pub style: Style,
    /// Sounds.
    pub sounds: Sounds,
    /// Big controls.
    pub controls: Controls,
    /// The sections.
    pub sections: Vec<Section>,
    /// Section indices in playing order.
    pub order: Vec<usize>,
    /// Louder master: a limiter on a master bus (off = the dynamic Raw sound).
    pub loud: bool,
}

impl Default for RawSong {
    /// The Raw template's chords (B major: Bmaj9, C#9, D#maj7, C#9) as intro, part and
    /// chorus.
    fn default() -> Self {
        let slot = |root, quality, beats| Slot {
            chord: Chord::new(root, quality),
            beats,
        };
        let main = vec![
            slot(11, Quality::Maj9, 4),
            slot(1, Quality::Dom9, 4),
            slot(3, Quality::Open, 4),
            slot(1, Quality::Dom9, 4),
        ];
        Self {
            version: Self::VERSION,
            key: 11,
            minor: false,
            bpm: Style::Raw.bpm(),
            style: Style::Raw,
            sounds: Sounds::default(),
            controls: Controls::default(),
            sections: vec![
                Section {
                    name: "Intro".into(),
                    chords: main.clone(),
                    drums: false,
                },
                Section {
                    name: "Part".into(),
                    chords: main,
                    drums: true,
                },
                Section {
                    name: "Chorus".into(),
                    chords: vec![
                        slot(8, Quality::Min9, 4),
                        slot(4, Quality::Maj9, 4),
                        slot(11, Quality::Maj9, 4),
                        slot(6, Quality::Dom9, 4),
                    ],
                    drums: true,
                },
            ],
            order: vec![0, 1, 2, 1, 2],
            loud: false,
        }
    }
}

impl RawSong {
    /// Current file format version (older files without the field load as this one).
    pub const VERSION: u32 = 1;

    /// Reads a song; refuses files written by a newer MusiRaw.
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let song: Self = serde_json::from_str(&musiton_core::files::read_text(path, 64 << 20)?)?;
        anyhow::ensure!(
            song.version <= Self::VERSION,
            "this song was saved by a newer MusiRaw (format {}); please update",
            song.version
        );
        Ok(song)
    }

    /// Writes the song (atomically: a crash leaves the old or the new file).
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        let song = Self {
            version: Self::VERSION,
            ..self.clone()
        };
        musiton_project::write_atomic(path, serde_json::to_string_pretty(&song)?.as_bytes())?;
        Ok(())
    }

    /// The sections in playing order with their start (in beats).
    pub fn timeline(&self) -> Vec<(usize, u32)> {
        let mut at = 0;
        self.order
            .iter()
            .filter(|&&i| i < self.sections.len())
            .map(|&i| {
                let start = at;
                at += self.sections[i].beats();
                (i, start)
            })
            .collect()
    }

    /// Length in beats.
    pub fn beats(&self) -> u32 {
        self.timeline()
            .last()
            .map_or(0, |&(i, start)| start + self.sections[i].beats())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn songs_are_saved_with_a_version_and_newer_ones_are_refused() {
        let path = std::env::temp_dir().join(format!("musiraw-v-{}.musiraw", std::process::id()));
        let song = RawSong::default();
        song.save(&path).unwrap();
        assert_eq!(RawSong::load(&path).unwrap(), song);
        let newer = RawSong {
            version: RawSong::VERSION + 1,
            ..RawSong::default()
        };
        std::fs::write(&path, serde_json::to_string(&newer).unwrap()).unwrap();
        assert!(RawSong::load(&path).is_err());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn songs_round_trip_and_old_files_get_defaults() {
        let song = RawSong::default();
        let text = serde_json::to_string(&song).unwrap();
        assert_eq!(serde_json::from_str::<RawSong>(&text).unwrap(), song);
        let old: RawSong = serde_json::from_str(r#"{"bpm": 100.0}"#).unwrap();
        assert_eq!(old.bpm, 100.0);
        assert_eq!(old.sounds, Sounds::default());
        assert_eq!(song.beats(), 5 * 16);
        assert_eq!(song.timeline()[2], (2, 32));
    }
}
