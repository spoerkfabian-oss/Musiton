//! Musical scales: which keys are in the scale, snapping into it, and chords built from its
//! steps; the key of a song with its changes. Used by the piano roll and the MIDI effects
//! (looking up allocates nothing).

use serde::{Deserialize, Serialize};

use crate::Tick;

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

    /// "A Minor".
    pub fn name(&self) -> String {
        let root = KEY_NAMES.get(usize::from(self.root % 12)).unwrap_or(&"C");
        format!("{root} {}", self.kind.name)
    }

    /// `pitch` of a melody in this key moved to the key `to`, the shorter way up or down:
    /// each step of the scale becomes the same step of the other one (when both have as
    /// many), other notes keep their distance to the root.
    pub fn transpose(&self, pitch: u8, to: &Scale) -> u8 {
        let up = i16::from(to.root % 12) - i16::from(self.root % 12);
        // Half an octave is as far up as down: the way back is the other one.
        let way = if up.abs() == 6 {
            up
        } else {
            (up + 6).rem_euclid(12) - 6
        };
        let class = self.degree_class(pitch);
        let step = self.kind.steps.iter().position(|s| *s == class);
        let bend = match step.and_then(|i| to.kind.steps.get(i)) {
            Some(new) if self.kind.steps.len() == to.kind.steps.len() => {
                i16::from(*new) - i16::from(class)
            }
            _ => 0,
        };
        let moved = i16::from(pitch) + way + bend;
        // At the ends of the keyboard an octave back, not a wrong note.
        let moved = match moved {
            m if m < 0 => m + 12,
            m if m > 127 => m - 12,
            m => m,
        };
        u8::try_from(moved).unwrap_or(pitch)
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

/// From here on the song has this key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyMark {
    /// Where it starts.
    pub tick: Tick,
    /// Root pitch class 0..11 (0 = C).
    pub root: u8,
    /// Index in [`SCALES`].
    pub scale: u8,
}

impl KeyMark {
    /// The scale it stands for (`None` for one this version does not know).
    pub fn scale(&self) -> Option<Scale> {
        let kind = *SCALES.get(usize::from(self.scale))?;
        Some(Scale {
            root: self.root % 12,
            kind,
        })
    }
}

/// The key of a song and its changes: sorted, one per position, the first at the very
/// start. Empty = the song has no key.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Vec<KeyMark>", into = "Vec<KeyMark>")]
pub struct SongKeys(Vec<KeyMark>);

impl From<Vec<KeyMark>> for SongKeys {
    /// Of several marks at one position the last one counts.
    fn from(mut marks: Vec<KeyMark>) -> Self {
        for m in &mut marks {
            m.tick = m.tick.max(Tick(0));
        }
        marks.sort_by_key(|m| m.tick);
        marks.reverse();
        marks.dedup_by_key(|m| m.tick);
        marks.reverse();
        if let Some(first) = marks.first_mut() {
            first.tick = Tick(0);
        }
        Self(marks)
    }
}

impl From<SongKeys> for Vec<KeyMark> {
    fn from(keys: SongKeys) -> Self {
        keys.0
    }
}

impl SongKeys {
    /// All marks in order.
    pub fn marks(&self) -> &[KeyMark] {
        &self.0
    }

    /// Whether the song has no key.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The mark that counts at `tick`.
    pub fn mark_at(&self, tick: Tick) -> Option<&KeyMark> {
        let i = self.0.partition_point(|m| m.tick <= tick);
        // Before the start (a count-in) the first key counts.
        self.0.get(i.saturating_sub(1))
    }

    /// The key at `tick`.
    pub fn at(&self, tick: Tick) -> Option<Scale> {
        self.mark_at(tick).and_then(KeyMark::scale)
    }

    /// Where the key changes next after `tick`.
    pub fn next_after(&self, tick: Tick) -> Option<Tick> {
        let i = self.0.partition_point(|m| m.tick <= tick);
        self.0.get(i.max(1)).map(|m| m.tick)
    }

    /// With `mark` added, or in place of the one at its position.
    pub fn with(&self, mark: KeyMark) -> Self {
        let mut marks = self.0.clone();
        marks.push(mark);
        marks.into()
    }

    /// Without the mark at `tick`. The key before it goes on; without the first one the
    /// next starts the song.
    pub fn without(&self, tick: Tick) -> Self {
        let marks: Vec<_> = self.0.iter().copied().filter(|m| m.tick != tick).collect();
        marks.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scale(root: u8, name: &str) -> Scale {
        let kind = SCALES.iter().copied().find(|k| k.name == name).unwrap();
        Scale { root, kind }
    }

    fn mark(tick: i64, root: u8, scale: u8) -> KeyMark {
        KeyMark {
            tick: Tick(tick),
            root,
            scale,
        }
    }

    #[test]
    fn the_key_of_a_song_changes_at_its_marks() {
        let none = SongKeys::default();
        assert!(none.at(Tick(0)).is_none() && none.next_after(Tick(0)).is_none());
        // Unsorted, not starting at 0, one position twice.
        let keys = SongKeys::from(vec![mark(7_680, 0, 0), mark(960, 2, 1), mark(960, 9, 1)]);
        let name = |t| keys.at(Tick(t)).map(|s| s.name());
        assert_eq!(keys.marks().len(), 2);
        assert_eq!(name(0).as_deref(), Some("A Minor"));
        assert_eq!(name(-5).as_deref(), Some("A Minor"));
        assert_eq!(name(7_679).as_deref(), Some("A Minor"));
        assert_eq!(name(7_680).as_deref(), Some("C Major"));
        assert_eq!(keys.next_after(Tick(-5)), Some(Tick(7_680)));
        assert_eq!(keys.next_after(Tick(0)), Some(Tick(7_680)));
        assert_eq!(keys.next_after(Tick(7_680)), None);
        assert_eq!(keys.with(mark(7_680, 7, 0)).marks().len(), 2);
        assert_eq!(keys.without(Tick(0)).marks(), [mark(0, 0, 0)]);
        // A scale of a newer version is no key, not a crash.
        assert!(SongKeys::from(vec![mark(0, 0, 200)]).at(Tick(0)).is_none());
    }

    #[test]
    fn notes_move_to_the_same_step_of_another_key() {
        let scale = |root, kind| mark(0, root, kind).scale().unwrap();
        let (a_minor, c_major, c_minor) = (scale(9, 1), scale(0, 0), scale(0, 1));
        // A C E in A minor becomes C E G in C major.
        let moved = [57, 60, 64].map(|p| a_minor.transpose(p, &c_major));
        assert_eq!(moved, [60, 64, 67]);
        assert_eq!(
            [60, 64, 67].map(|p| c_major.transpose(p, &a_minor)),
            [57, 60, 64]
        );
        assert_eq!(
            [60, 64, 67].map(|p| c_major.transpose(p, &c_minor)),
            [60, 63, 67]
        );
        // F sharp, not in C major, keeps its distance to the root.
        assert_eq!(c_major.transpose(66, &scale(2, 0)), 68);
        // Fewer steps: only the root moves.
        assert_eq!(c_major.transpose(65, &scale(2, 7)), 67);
        // There and back again is where it was, from every key to every other.
        for (a, b) in (0..12).flat_map(|a| (0..12).map(move |b| (scale(a, 1), scale(b, 1)))) {
            assert_eq!(b.transpose(a.transpose(60, &b), &a), 60, "{a:?} {b:?}");
        }
        for p in 0..=127 {
            for to in 0..12 {
                assert!(c_major.transpose(p, &scale(to, 1)) <= 127);
            }
        }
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
