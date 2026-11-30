//! Raw chords: the measured Raw voicings for any root, chord names, and the chords that
//! fit a key.

use serde::{Deserialize, Serialize};

/// A chord colour, each voiced as one of the measured Raw overtone stacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Quality {
    /// Major ninth (root, fifth, tenth, major seventh, ninth, third, seventh): `RAW_B`.
    Maj9,
    /// Minor ninth.
    Min9,
    /// Dominant ninth with the natural seventh on top: `RAW_CS`.
    Dom9,
    /// Seventh with a second instead of the third.
    Sus2,
    /// Open major seventh (root, fifth, octave, tenth, twelfth, two octaves, seventh): `RAW_DS`.
    Open,
    /// Major add nine, wide (root, fifth, tenth, twelfth, two octaves, ninth, third): `RAW_AS`.
    Add9,
}

impl Quality {
    /// All qualities, in menu order.
    pub const ALL: [Quality; 6] = [
        Quality::Maj9,
        Quality::Min9,
        Quality::Dom9,
        Quality::Sus2,
        Quality::Open,
        Quality::Add9,
    ];

    /// Semitones above the root, low to high.
    pub fn intervals(self) -> &'static [u8] {
        match self {
            Quality::Maj9 => &[0, 7, 16, 23, 26, 28, 35],
            Quality::Min9 => &[0, 7, 12, 15, 19, 22, 26],
            Quality::Dom9 => &[0, 7, 14, 21, 26, 28, 34],
            Quality::Sus2 => &[0, 7, 12, 14, 19, 22, 26],
            Quality::Open => &[0, 7, 12, 16, 19, 24, 35],
            Quality::Add9 => &[0, 7, 16, 19, 24, 26, 28],
        }
    }

    /// Suffix of the chord name ("maj9", "m9" …).
    pub fn suffix(self) -> &'static str {
        match self {
            Quality::Maj9 => "maj9",
            Quality::Min9 => "m9",
            Quality::Dom9 => "9",
            Quality::Sus2 => "7sus2",
            Quality::Open => "maj7",
            Quality::Add9 => "add9",
        }
    }
}

/// A chord: root pitch class (0 = C) and colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Chord {
    /// Root pitch class 0 … 11.
    pub root: u8,
    /// Colour.
    pub quality: Quality,
}

/// Note names with sharps.
pub const SHARPS: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];
/// Note names with flats.
pub const FLATS: [&str; 12] = [
    "C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B",
];
/// Key names for the key menu.
pub const NAMES: [&str; 12] = [
    "C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B",
];

/// Whether a key is written with sharps (G, D, A, E, B, F# major and their minors).
pub fn uses_sharps(key: u8, minor: bool) -> bool {
    let major = if minor { (key + 3) % 12 } else { key % 12 };
    matches!(major, 7 | 2 | 9 | 4 | 11 | 6)
}

/// Lowest root of a voicing (A1): roots sit between A1 and G#2, as in the measured shapes.
const LOWEST_ROOT: u8 = 33;

impl Chord {
    /// A chord.
    pub const fn new(root: u8, quality: Quality) -> Self {
        Self { root, quality }
    }

    /// "C#9", "Bmaj9" (with sharps or flats).
    pub fn name(self, sharps: bool) -> String {
        let names = if sharps { &SHARPS } else { &FLATS };
        format!(
            "{}{}",
            names[usize::from(self.root % 12)],
            self.quality.suffix()
        )
    }

    /// The MIDI keys of its Raw voicing (root between A1 and G#2).
    pub fn voicing(self) -> Vec<u8> {
        let root = LOWEST_ROOT + (self.root % 12 + 12 - LOWEST_ROOT % 12) % 12;
        self.quality.intervals().iter().map(|i| root + i).collect()
    }
}

/// The chords that fit a key, with their roman numerals: the key's own first, then the
/// borrowed ones the Raw songs use.
pub fn key_chords(key: u8, minor: bool) -> Vec<(&'static str, Chord)> {
    use Quality::*;
    let degrees: &[(&str, u8, Quality)] = if minor {
        &[
            ("i", 0, Min9),
            ("III", 3, Maj9),
            ("iv", 5, Min9),
            ("v", 7, Min9),
            ("VI", 8, Maj9),
            ("VII", 10, Dom9),
            ("V", 7, Dom9),
            ("isus", 0, Sus2),
            ("II", 2, Dom9),
            ("VI", 8, Open),
        ]
    } else {
        &[
            ("I", 0, Maj9),
            ("ii", 2, Min9),
            ("iii", 4, Min9),
            ("IV", 5, Maj9),
            ("V", 7, Dom9),
            ("vi", 9, Min9),
            ("II", 2, Dom9),
            ("III", 4, Open),
            ("bVI", 8, Maj9),
            ("bVII", 10, Dom9),
            ("iv", 5, Min9),
            ("Vsus", 7, Sus2),
        ]
    };
    degrees
        .iter()
        .map(|&(numeral, step, q)| (numeral, Chord::new((key + step) % 12, q)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_app::templates::{RAW_AS, RAW_B, RAW_CS, RAW_DS};

    #[test]
    fn voicings_match_the_measured_raw_shapes() {
        assert_eq!(Chord::new(11, Quality::Maj9).voicing(), RAW_B);
        assert_eq!(Chord::new(1, Quality::Dom9).voicing(), RAW_CS);
        assert_eq!(Chord::new(3, Quality::Open).voicing(), RAW_DS);
        assert_eq!(Chord::new(10, Quality::Add9).voicing(), RAW_AS);
        // Roots stay between A1 and G#2.
        for root in 0..12 {
            let v = Chord::new(root, Quality::Min9).voicing();
            assert!((33..=44).contains(&v[0]) && v[0] % 12 == root);
        }
    }

    #[test]
    fn names_and_key_chords() {
        assert_eq!(Chord::new(1, Quality::Dom9).name(true), "C#9");
        let sharps = uses_sharps(11, false);
        let b_major = key_chords(11, false);
        assert_eq!(b_major[0].1.name(sharps), "Bmaj9");
        assert_eq!(b_major[2].1.name(sharps), "D#m9");
        assert_eq!(b_major[4].1.name(sharps), "F#9");
        assert!(!uses_sharps(5, false) && uses_sharps(4, true) && !uses_sharps(2, true));
        assert_eq!(key_chords(10, false)[3].1.name(false), "Ebmaj9");
    }
}
