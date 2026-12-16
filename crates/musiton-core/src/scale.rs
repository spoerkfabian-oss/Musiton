//! Musical scales: which keys are in the scale, snapping into it, and chords built from its
//! steps. Used by the piano roll and the MIDI effects (nothing here allocates except
//! [`Scale::chord`]).

/// A scale's steps in semitones above its root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScaleKind {
    /// Display name.
    pub name: &'static str,
    /// Semitones above the root, ascending, starting with 0.
    pub steps: &'static [u8],
}

/// The scales offered. Their index is stored in songs (MIDI effect parameters): only ever
/// append new scales at the end.
pub const SCALES: [ScaleKind; 10] = [
    ScaleKind {
        name: "Major",
        steps: &[0, 2, 4, 5, 7, 9, 11],
    },
    ScaleKind {
        name: "Minor",
        steps: &[0, 2, 3, 5, 7, 8, 10],
    },
    ScaleKind {
        name: "Harmonic minor",
        steps: &[0, 2, 3, 5, 7, 8, 11],
    },
    ScaleKind {
        name: "Dorian",
        steps: &[0, 2, 3, 5, 7, 9, 10],
    },
    ScaleKind {
        name: "Phrygian",
        steps: &[0, 1, 3, 5, 7, 8, 10],
    },
    ScaleKind {
        name: "Lydian",
        steps: &[0, 2, 4, 6, 7, 9, 11],
    },
    ScaleKind {
        name: "Mixolydian",
        steps: &[0, 2, 4, 5, 7, 9, 10],
    },
    ScaleKind {
        name: "Major pentatonic",
        steps: &[0, 2, 4, 7, 9],
    },
    ScaleKind {
        name: "Minor pentatonic",
        steps: &[0, 3, 5, 7, 10],
    },
    ScaleKind {
        name: "Blues",
        steps: &[0, 3, 5, 6, 7, 10],
    },
];

/// Note names of the 12 pitch classes (0 = C), also the root choice.
pub const KEY_NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

/// Where [`Scale::snap`] moves a note that is not in the scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Snap {
    /// The nearest scale note (the lower one on a tie).
    Nearest,
    /// The scale note below.
    Down,
    /// The scale note above.
    Up,
}

/// A scale on a root key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scale {
    /// Root pitch class 0..11 (0 = C).
    pub root: u8,
    /// Which scale.
    pub kind: ScaleKind,
}

impl Scale {
    /// The pitch class of `pitch` relative to the root.
    fn degree_class(&self, pitch: u8) -> u8 {
        (pitch % 12 + 12 - self.root % 12) % 12
    }

    /// Whether `pitch` is in the scale.
    pub fn contains(&self, pitch: u8) -> bool {
        self.kind.steps.contains(&self.degree_class(pitch))
    }

    /// Whether `pitch` is the scale's root.
    pub fn is_root(&self, pitch: u8) -> bool {
        self.degree_class(pitch) == 0
    }

    /// The nearest scale note at or below `pitch`.
    pub fn snap_down(&self, pitch: u8) -> u8 {
        (0..12)
            .map(|d| pitch.saturating_sub(d))
            .find(|&p| self.contains(p))
            .unwrap_or(pitch)
    }

    /// `pitch` moved into the scale by `rule` (unchanged when it is in the scale already;
    /// stays within 0..=127).
    pub fn snap(&self, pitch: u8, rule: Snap) -> u8 {
        let down = self.snap_down(pitch);
        let up = (0..12)
            .map(|d| pitch.saturating_add(d).min(127))
            .find(|&p| self.contains(p))
            .unwrap_or(pitch);
        match rule {
            Snap::Down => down,
            Snap::Up => up,
            Snap::Nearest if !self.contains(down) => up,
            Snap::Nearest if !self.contains(up) => down,
            Snap::Nearest if up - pitch < pitch - down => up,
            Snap::Nearest => down,
        }
    }

    /// Writes a chord of up to `size` notes (at most 6) stacked in thirds of the scale
    /// (every other step) on `pitch` (snapped down into the scale first) into `out`, and
    /// returns how many it wrote. Notes above 127 are left out.
    pub fn chord_into(&self, pitch: u8, size: usize, out: &mut [u8; 6]) -> usize {
        let base = self.snap_down(pitch);
        let steps = self.kind.steps;
        let n = steps.len();
        let Some(start) = steps.iter().position(|&s| s == self.degree_class(base)) else {
            out[0] = base;
            return 1;
        };
        let octave_of_base = i32::from(base) - i32::from(self.degree_class(base));
        let mut count = 0;
        for k in 0..size.min(out.len()) {
            let idx = start + 2 * k;
            let step = steps.get(idx % n).copied().map_or(0, i32::from) + 12 * (idx / n) as i32;
            if let Some(p) = u8::try_from(octave_of_base + step)
                .ok()
                .filter(|p| *p <= 127)
            {
                if let Some(slot) = out.get_mut(count) {
                    *slot = p;
                    count += 1;
                }
            }
        }
        count
    }

    /// [`Scale::chord_into`] as a `Vec` (for the UI).
    pub fn chord(&self, pitch: u8, size: usize) -> Vec<u8> {
        let mut notes = [0; 6];
        let n = self.chord_into(pitch, size, &mut notes);
        notes.get(..n).unwrap_or_default().to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scale(root: u8, name: &str) -> Scale {
        let kind = SCALES.iter().copied().find(|k| k.name == name).unwrap();
        Scale { root, kind }
    }

    #[test]
    fn membership_and_snapping() {
        let b_major = scale(11, "Major");
        assert!(b_major.contains(71)); // B4
        assert!(b_major.contains(66)); // F#4
        assert!(!b_major.contains(65)); // F4
        assert!(b_major.is_root(59));
        assert_eq!(b_major.snap_down(65), 64); // F -> E
    }

    #[test]
    fn chords_stack_thirds_of_the_scale() {
        let c_major = scale(0, "Major");
        assert_eq!(c_major.chord(60, 3), vec![60, 64, 67]); // C E G
        assert_eq!(c_major.chord(62, 4), vec![62, 65, 69, 72]); // Dm7
        assert_eq!(c_major.chord(71, 3), vec![71, 74, 77]); // B dim
        let a_minor = scale(9, "Minor");
        assert_eq!(a_minor.chord(57, 5), vec![57, 60, 64, 67, 71]); // Am9
                                                                    // A note outside the scale starts from the scale note below it.
        assert_eq!(c_major.chord(61, 3), vec![60, 64, 67]);
        assert_eq!(c_major.chord(127, 3), vec![127]);
    }

    #[test]
    fn snapping_rules() {
        let c_major = scale(0, "Major");
        assert_eq!(c_major.snap(60, Snap::Nearest), 60);
        assert_eq!(c_major.snap(61, Snap::Nearest), 60); // tie C / D: down
        assert_eq!(c_major.snap(61, Snap::Up), 62);
        assert_eq!(c_major.snap(66, Snap::Down), 65);
        assert_eq!(c_major.snap(66, Snap::Up), 67);
        let blues = scale(0, "Minor pentatonic");
        assert_eq!(blues.snap(61, Snap::Nearest), 60);
        assert_eq!(blues.snap(62, Snap::Nearest), 63); // D: Eb is one away, C two
        assert_eq!(c_major.snap(127, Snap::Up), 127);
    }

    #[test]
    fn chord_into_writes_without_allocating() {
        let mut out = [0; 6];
        let c_major = scale(0, "Major");
        assert_eq!(c_major.chord_into(60, 3, &mut out), 3);
        assert_eq!(out[..3], [60, 64, 67]);
        assert_eq!(c_major.chord_into(60, 9, &mut out), 6);
    }
}
