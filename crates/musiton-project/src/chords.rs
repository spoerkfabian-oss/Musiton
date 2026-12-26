//! The chord lane: chord symbols on the timeline, and naming chords from keys.

use musiton_core::scale::Scale;
use musiton_core::Tick;
use serde::{Deserialize, Serialize};

/// Pitch-class names (sharps).
pub const NOTE_NAMES: [&str; 12] = musiton_core::scale::KEY_NAMES;

/// "C4"-style name of a MIDI key (C4 = 60).
pub fn key_name(key: u8) -> String {
    format!(
        "{}{}",
        NOTE_NAMES[usize::from(key % 12)],
        i32::from(key / 12) - 1
    )
}

/// Chord shapes recognised and offered: (intervals above the root, suffix).
pub const SHAPES: [(&[u8], &str); 28] = [
    (&[0, 4, 7], ""),
    (&[0, 3, 7], "m"),
    (&[0, 3, 6], "dim"),
    (&[0, 4, 8], "aug"),
    (&[0, 2, 7], "sus2"),
    (&[0, 5, 7], "sus4"),
    (&[0, 4, 7, 10], "7"),
    (&[0, 4, 7, 11], "maj7"),
    (&[0, 3, 7, 10], "m7"),
    (&[0, 3, 6, 10], "m7b5"),
    (&[0, 3, 6, 9], "dim7"),
    (&[0, 2, 4, 7], "add9"),
    (&[0, 2, 4, 7, 10], "9"),
    (&[0, 2, 4, 7, 11], "maj9"),
    (&[0, 2, 3, 7, 10], "m9"),
    (&[0, 4, 7, 9], "6"),
    (&[0, 3, 7, 9], "m6"),
    (&[0, 5, 7, 10], "7sus4"),
    (&[0, 2, 5, 7, 10], "9sus4"),
    (&[0, 2, 4, 7, 9], "6/9"),
    (&[0, 2, 3, 5, 7, 10], "m11"),
    (&[0, 2, 4, 7, 9, 10], "13"),
    (&[0, 4, 6, 7, 11], "maj7#11"),
    (&[0, 2, 4, 6, 7, 11], "maj9#11"),
    (&[0, 2, 3, 7], "m(add9)"),
    (&[0, 3, 7, 11], "m(maj7)"),
    (&[0, 1, 4, 7, 10], "7b9"),
    (&[0, 2, 7, 10], "7sus2"),
];

/// The keys of the chord `shape` (a suffix from [`SHAPES`]) on the key `root`, lowest first:
/// ninths, elevenths and thirteenths lie an octave up. Keys above 127 are left out.
pub fn stacked(root: u8, shape: &str) -> Vec<u8> {
    let intervals = SHAPES.iter().find(|(_, s)| *s == shape).map(|(i, _)| *i);
    let tones = crate::generate::chord_tones(intervals.unwrap_or(&[0]), usize::MAX);
    let mut keys: Vec<u8> = Vec::with_capacity(tones.len());
    for t in tones {
        let mut key = u16::from(root) + u16::from(t % 12);
        while keys.last().is_some_and(|k| u16::from(*k) >= key) {
            key += 12;
        }
        match u8::try_from(key) {
            Ok(k) if k <= 127 => keys.push(k),
            _ => break,
        }
    }
    keys
}

/// A chord symbol on the chord lane; it lasts until the next one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChordMark {
    /// Where it starts.
    pub tick: Tick,
    /// Root pitch class (0 = C).
    pub root: u8,
    /// Suffix from [`SHAPES`] ("" = major, "m7" …).
    pub shape: String,
    /// Bass pitch class when it is not the root ("C/E").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bass: Option<u8>,
}

impl ChordMark {
    /// The chord's name, e.g. "Am7" or "C/E".
    pub fn name(&self) -> String {
        let root = NOTE_NAMES[usize::from(self.root % 12)];
        match self.bass.filter(|b| *b % 12 != self.root % 12) {
            Some(b) => format!("{root}{}/{}", self.shape, NOTE_NAMES[usize::from(b % 12)]),
            None => format!("{root}{}", self.shape),
        }
    }

    /// The chord called `name` ("Am7", "Bb", "C/E"; the opposite of [`ChordMark::name`]).
    pub fn parse(tick: Tick, name: &str) -> Option<Self> {
        let class = |text: &str| -> Option<(u8, usize)> {
            let mut chars = text.chars();
            let natural = match chars.next()?.to_ascii_uppercase() {
                'C' => 0,
                'D' => 2,
                'E' => 4,
                'F' => 5,
                'G' => 7,
                'A' => 9,
                'B' => 11,
                _ => return None,
            };
            Some(match chars.next() {
                Some('#') => ((natural + 1) % 12, 2),
                Some('b') => ((natural + 11) % 12, 2),
                _ => (natural, 1),
            })
        };
        let known = |s: &str| SHAPES.iter().any(|(_, shape)| *shape == s);
        let (root, len) = class(name)?;
        let rest = name.get(len..)?;
        let (shape, bass) = if known(rest) {
            (rest, None)
        } else {
            let (shape, bass) = rest.rsplit_once('/')?;
            let (class, len) = class(bass)?;
            if len != bass.len() {
                return None;
            }
            (shape, Some(class))
        };
        known(shape).then(|| Self {
            tick,
            root,
            shape: shape.to_owned(),
            bass,
        })
    }

    /// The chord its notes become when a song goes from one key to another.
    pub fn transposed(&self, from: &Scale, to: &Scale) -> Self {
        // In the middle of the keyboard: no octave to run out of.
        let moved = |class: u8| from.transpose(60 + class % 12, to) % 12;
        let root = moved(self.root);
        let shape = SHAPES.iter().find(|(_, s)| *s == self.shape).map(|(i, _)| {
            let mut above: Vec<u8> = i
                .iter()
                .map(|i| (moved(self.root + i) + 12 - root) % 12)
                .collect();
            above.sort_unstable();
            above
        });
        let named = SHAPES.iter().find(|(i, _)| Some(*i) == shape.as_deref());
        Self {
            tick: self.tick,
            root,
            // A chord without a name keeps the old one.
            shape: named.map_or_else(|| self.shape.clone(), |(_, s)| (*s).to_owned()),
            bass: self.bass.map(moved),
        }
    }

    /// Its pitch classes without a bass note of its own, root first.
    pub(crate) fn above_bass(&self) -> Vec<u8> {
        let plain = Self {
            bass: None,
            ..self.clone()
        };
        plain.pitch_classes()
    }

    /// Its pitch classes (root first, then the intervals; plus the bass).
    pub fn pitch_classes(&self) -> Vec<u8> {
        let mut out: Vec<u8> = SHAPES
            .iter()
            .find(|(_, s)| *s == self.shape)
            .map_or(&[0, 4, 7][..], |(i, _)| *i)
            .iter()
            .map(|i| (self.root + i) % 12)
            .collect();
        if let Some(b) = self.bass {
            if !out.contains(&(b % 12)) {
                out.push(b % 12);
            }
        }
        out
    }

    /// The chord the keys form (`None` for fewer than three pitch classes or no known
    /// shape). The bass note is tried as root first, so A C E G is Am7, not C6/A.
    pub fn detect(tick: Tick, keys: &[u8]) -> Option<Self> {
        let mut classes: Vec<u8> = keys.iter().map(|k| k % 12).collect();
        classes.sort_unstable();
        classes.dedup();
        if classes.len() < 3 {
            return None;
        }
        let bass = keys.iter().min()? % 12;
        let roots = std::iter::once(bass).chain(classes.iter().copied().filter(|c| *c != bass));
        for root in roots {
            let mut rel: Vec<u8> = classes.iter().map(|c| (c + 12 - root) % 12).collect();
            rel.sort_unstable();
            if let Some((_, suffix)) = SHAPES.iter().find(|(s, _)| *s == rel.as_slice()) {
                return Some(Self {
                    tick,
                    root,
                    shape: (*suffix).to_owned(),
                    bass: (bass != root).then_some(bass),
                });
            }
        }
        None
    }
}

/// The chord sounding at `tick` (the last mark at or before it). `marks` is sorted.
pub fn chord_at(marks: &[ChordMark], tick: Tick) -> Option<&ChordMark> {
    let i = marks.partition_point(|m| m.tick <= tick);
    i.checked_sub(1).and_then(|i| marks.get(i))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chord_names_are_understood() {
        for (_, shape) in SHAPES {
            for bass in [None, Some(4)] {
                let c = ChordMark {
                    tick: Tick(5),
                    root: 10,
                    shape: shape.into(),
                    bass,
                };
                assert_eq!(ChordMark::parse(c.tick, &c.name()), Some(c));
            }
        }
        let root = |name| ChordMark::parse(Tick(0), name).map(|c| c.root);
        assert_eq!(
            (root("Bbm7"), root("Cb"), root("b")),
            (Some(10), Some(11), Some(11))
        );
        for bad in ["", "H", "Cfoo", "C/", "C/Ex"] {
            assert_eq!(root(bad), None, "{bad}");
        }
    }

    #[test]
    fn every_shape_is_stacked_from_its_root_up() {
        assert_eq!(stacked(60, ""), [60, 64, 67]);
        assert_eq!(stacked(60, "9"), [60, 64, 67, 70, 74]);
        assert_eq!(stacked(57, "m7"), [57, 60, 64, 67]);
        assert_eq!(stacked(60, "13"), [60, 64, 67, 70, 74, 81]);
        assert_eq!(stacked(60, "sus2"), [60, 62, 67]);
        assert_eq!(stacked(122, "7"), [122, 126]);
        for (intervals, shape) in SHAPES {
            let keys = stacked(48, shape);
            assert!(keys.windows(2).all(|w| w[0] < w[1]), "{shape}: {keys:?}");
            let mut classes: Vec<u8> = keys.iter().map(|k| k % 12).collect();
            classes.sort_unstable();
            assert_eq!(classes, intervals, "{shape}");
        }
    }

    #[test]
    fn chords_are_named_from_keys() {
        let name = |keys: &[u8]| ChordMark::detect(Tick(0), keys).map(|c| c.name());
        assert_eq!(name(&[57, 60, 64, 67]).as_deref(), Some("Am7"));
        assert_eq!(name(&[52, 60, 67]).as_deref(), Some("C/E"));
        assert_eq!(name(&[60, 64]), None);
        let c = ChordMark::detect(Tick(0), &[62, 65, 69, 72]).unwrap();
        assert_eq!(c.pitch_classes(), vec![2, 5, 9, 0]);
    }

    #[test]
    fn the_chord_at_a_tick_is_the_last_one_before() {
        let mark = |t, root| ChordMark {
            tick: Tick(t),
            root,
            shape: String::new(),
            bass: None,
        };
        let marks = [mark(0, 0), mark(3840, 7)];
        assert_eq!(chord_at(&marks, Tick(100)).map(|c| c.root), Some(0));
        assert_eq!(chord_at(&marks, Tick(3840)).map(|c| c.root), Some(7));
        assert!(chord_at(&marks[1..], Tick(0)).is_none());
    }
}
