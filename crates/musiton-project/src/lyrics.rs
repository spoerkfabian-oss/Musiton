//! Lyrics: each note can carry one syllable, so the words follow it wherever it goes.
//!
//! As text, words are separated by spaces and the syllables of a word by hyphens ("Twin-kle
//! lit-tle star"); `_` inside a syllable keeps two words on one note ("oh_yeah"). `_` alone leaves a note without a syllable of its own (the last one is held),
//! and line breaks are kept. Of notes that start together one is sung: the one that has a
//! syllable, else the highest.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use musiton_core::Tick;

use crate::{MidiClip, Note};

/// Most bytes of a syllable (UTF-8).
const MAX_BYTES: usize = 30;

/// Stands for a hyphen that does not separate two notes (a non-breaking hyphen).
const INNER_HYPHEN: &str = "\u{2011}";

/// The piece of the lyrics sung on one note (empty = none). Kept in place, so notes stay
/// plain values that are copied freely.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Syllable {
    bytes: [u8; MAX_BYTES],
    len: u8,
}

impl Syllable {
    /// No syllable.
    pub const NONE: Self = Self {
        bytes: [0; MAX_BYTES],
        len: 0,
    };

    /// `text` as a syllable; what is too long is cut off.
    pub fn new(text: &str) -> Self {
        let mut end = text.len().min(MAX_BYTES);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let mut out = Self::NONE;
        for (to, from) in out.bytes.iter_mut().zip(text[..end].bytes()) {
            *to = from;
        }
        out.len = end as u8;
        out
    }

    /// All of `words` on one note, whatever they contain: spaces become `_` and hyphens
    /// inside a word [`INNER_HYPHEN`], so that the text of the lyrics keeps them together.
    /// Only a hyphen at the end says that the word goes on.
    pub fn one(words: &str) -> Self {
        let joined = words.split_whitespace().collect::<Vec<_>>().join("_");
        let goes_on = joined.ends_with('-');
        let inner = joined.trim_matches('-').replace('-', INNER_HYPHEN);
        match inner.trim_matches('_') {
            "" => Self::NONE,
            _ if goes_on => Self::new(&(inner + "-")),
            _ => Self::new(&inner),
        }
    }

    /// The syllable as written: with a `-` when its word goes on and a line break when its
    /// line ends there.
    pub fn as_str(&self) -> &str {
        let bytes = self.bytes.get(..usize::from(self.len)).unwrap_or_default();
        std::str::from_utf8(bytes).unwrap_or_default()
    }

    /// The syllable with real spaces and hyphens inside.
    fn plain(&self) -> String {
        self.as_str().replace('_', " ").replace(INNER_HYPHEN, "-")
    }

    /// The syllable as shown under its note.
    pub fn shown(&self) -> String {
        self.plain().trim().to_owned()
    }

    /// Whether there is no syllable.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl Default for Syllable {
    fn default() -> Self {
        Self::NONE
    }
}

impl fmt::Debug for Syllable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.as_str().fmt(f)
    }
}

impl Serialize for Syllable {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Syllable {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d).map(|s| Self::new(&s))
    }
}

/// The syllables of `text` in order (empty ones for `_`).
fn split(text: &str) -> Vec<Syllable> {
    let mut out: Vec<Syllable> = Vec::new();
    for (k, line) in text.split('\n').enumerate() {
        // The break belongs to the last syllable before it.
        if let Some(last) = out.iter_mut().rev().find(|s| k > 0 && !s.is_empty()) {
            *last = ended(last);
        }
        let first = out.len();
        for part in line.split_whitespace().flat_map(|w| w.split_inclusive('-')) {
            match (part, out.get(first..).and_then(<[_]>::last)) {
                ("_", _) => out.push(Syllable::NONE),
                // A hyphen on its own belongs to the syllable before it.
                ("-", Some(last)) if !last.is_empty() => {
                    let joined = format!("{}-", last.as_str().trim_end_matches('-'));
                    out.pop();
                    out.push(Syllable::new(&joined));
                }
                ("-", _) => {}
                _ => out.push(Syllable::new(part)),
            }
        }
    }
    out
}

/// `s` with a line break after it.
fn ended(s: &Syllable) -> Syllable {
    let mut text = s.as_str().to_owned();
    while text.len() >= MAX_BYTES {
        text.pop();
    }
    Syllable::new(&(text + "\n"))
}

/// The notes of `clip` that start inside it (others are kept but not heard).
pub fn heard(clip: &MidiClip) -> Vec<usize> {
    let inside = |n: &Note| (0..clip.length.0).contains(&n.start.0);
    let notes = clip.notes.iter().enumerate();
    notes.filter(|(_, n)| inside(n)).map(|(i, _)| i).collect()
}

/// Of the notes `idx`, those that are sung, in order: at each start the one that has a
/// syllable (a voice added above does not take the words), else the highest.
fn sung(notes: &[Note], idx: &[usize]) -> Vec<usize> {
    let mut all: Vec<(usize, &Note)> = idx
        .iter()
        .filter_map(|&i| Some((i, notes.get(i)?)))
        .collect();
    all.sort_by_key(|(_, n)| (n.start, n.lyric.is_empty(), std::cmp::Reverse(n.pitch)));
    all.dedup_by_key(|(_, n)| n.start);
    all.into_iter().map(|(i, _)| i).collect()
}

/// The lyrics of the notes `idx` as text.
pub fn text(notes: &[Note], idx: &[usize]) -> String {
    let mut out = String::new();
    let mut held = 0;
    for n in sung(notes, idx).iter().filter_map(|&i| notes.get(i)) {
        if n.lyric.is_empty() {
            held += 1;
            continue;
        }
        for _ in 0..std::mem::take(&mut held) {
            if out.ends_with('-') {
                out.push(' ');
            }
            out.push_str("_ ");
        }
        let s = n.lyric.as_str();
        out.push_str(s);
        if !s.ends_with(['-', '\n']) {
            out.push(' ');
        }
    }
    out.truncate(out.trim_end_matches(' ').len());
    out
}

/// Writes `text` under the notes `idx`, one syllable each, in place of what they had.
/// Returns how many syllables found no note.
pub fn set(notes: &mut [Note], idx: &[usize], text: &str) -> usize {
    let order = sung(notes, idx);
    for &i in idx {
        if let Some(n) = notes.get_mut(i) {
            n.lyric = Syllable::NONE;
        }
    }
    let syllables = split(text);
    for (&i, s) in order.iter().zip(&syllables) {
        if let Some(n) = notes.get_mut(i) {
            n.lyric = *s;
        }
    }
    syllables.len().saturating_sub(order.len())
}

/// How far (ticks) a syllable of a MIDI file may be from the start of its note.
const NEAR: i64 = 30;

/// Puts the lyric events of a MIDI file (position, text) under the notes. Two ways to write
/// words are common: a hyphen after a syllable whose word goes on, or a space between
/// words; line breaks stand before or after a syllable, or alone.
pub fn from_midi(notes: &mut [Note], events: &[(i64, String)]) {
    let all: Vec<usize> = (0..notes.len()).collect();
    let mut order = sung(notes, &all).into_iter().peekable();
    let spaced = events.iter().any(|(_, t)| t.contains(' '));
    let mut last: Option<usize> = None;
    let end_line = |notes: &mut [Note], at: Option<usize>, breaks: &str| {
        let Some(n) = at.and_then(|i| notes.get_mut(i)) else {
            return;
        };
        let breaks = breaks.replace("\r\n", "\n").replace('\r', "\n");
        for _ in breaks.matches('\n') {
            n.lyric = ended(&n.lyric);
        }
    };
    for (k, (tick, raw)) in events.iter().enumerate() {
        let word = raw.trim();
        let (before, rest) = raw.split_at(raw.len() - raw.trim_start().len());
        end_line(notes, last, before);
        if word.is_empty() {
            continue;
        }
        let start = |i: usize| notes.get(i).map_or(i64::MAX, |n| n.start.0);
        while order.next_if(|&i| start(i) < tick - NEAR).is_some() {}
        let Some(i) = order.next_if(|&i| start(i) <= tick + NEAR) else {
            continue;
        };
        let word_ends = !spaced
            || raw.ends_with(char::is_whitespace)
            || (events.get(k + 1)).is_none_or(|(_, next)| next.starts_with(char::is_whitespace));
        let mut s = Syllable::one(word);
        if !s.is_empty() && !word_ends && !s.as_str().ends_with('-') {
            s = Syllable::new(&format!("{}-", s.as_str()));
        }
        if let Some(n) = notes.get_mut(i) {
            n.lyric = s;
        }
        if !s.is_empty() {
            last = Some(i);
        }
        end_line(
            notes,
            last,
            rest.trim_start_matches(|c: char| !matches!(c, '\r' | '\n')),
        );
    }
}

/// The syllable of `n` as an event of a MIDI file; its clip starts at `at`.
pub fn to_midi(n: &Note, at: Tick) -> Option<(i64, String)> {
    let text = Some(n.lyric.plain()).filter(|t| !t.is_empty())?;
    Some((at.0 + n.start.0, text.replace('\n', "\r")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notes(starts: &[(i64, u8)]) -> Vec<Note> {
        let note = |&(start, pitch): &(i64, u8)| Note {
            pitch,
            velocity: 100,
            start: Tick(start),
            length: Tick(100),
            channel: 0,
            lyric: Syllable::NONE,
            bend: Default::default(),
            skip: 0,
            shade: Default::default(),
        };
        starts.iter().map(note).collect()
    }

    fn shown(notes: &[Note]) -> Vec<String> {
        notes.iter().map(|n| n.lyric.shown()).collect()
    }

    #[test]
    fn words_go_under_the_notes_and_back() {
        let mut n = notes(&[
            (0, 60),
            (100, 60),
            (200, 67),
            (300, 67),
            (400, 69),
            (500, 69),
        ]);
        let all: Vec<usize> = (0..n.len()).collect();
        let song = "Twin-kle _\ntwin- kle star";
        assert_eq!(set(&mut n, &all, song), 0);
        assert_eq!(shown(&n), ["Twin-", "kle", "", "twin-", "kle", "star"]);
        assert_eq!(text(&n, &all), "Twin-kle\n_ twin-kle star");
        assert_eq!(set(&mut n, &all, "a b\n\nc - d\ne f g h"), 2);
        assert_eq!(shown(&n), ["a", "b", "c-", "d", "e", "f"]);
        assert_eq!(text(&n, &all), "a b\n\nc-d\ne f");
        set(&mut n, &all, "");
        assert_eq!(text(&n, &all), "");
    }

    #[test]
    fn a_held_syllable_keeps_its_place_inside_a_word() {
        let mut n = notes(&[(0, 60), (100, 62), (200, 64), (300, 65)]);
        let all = [0, 1, 2, 3];
        set(&mut n, &all, "glo- _ _ ria");
        let back = text(&n, &all);
        assert_eq!(back, "glo- _ _ ria");
        let before = n.clone();
        assert_eq!(set(&mut n, &all, &back), 0);
        assert_eq!(n, before);
    }

    #[test]
    fn chords_are_sung_on_their_highest_note_and_only_chosen_notes_change() {
        let mut n = notes(&[(100, 72), (0, 60), (0, 67), (0, 64)]);
        set(&mut n, &[0, 1, 2, 3], "oh yes");
        assert_eq!(shown(&n), ["yes", "", "oh", ""]);
        set(&mut n, &[0], "no");
        assert_eq!(shown(&n), ["no", "", "oh", ""]);
    }

    #[test]
    fn midi_files_keep_lyrics_and_both_ways_to_write_words_are_read() {
        let mut n = notes(&[(0, 60), (100, 60), (200, 67)]);
        set(&mut n, &[0, 1, 2], "Twin-kle\nstar");
        let events: Vec<_> = n.iter().filter_map(|n| to_midi(n, Tick(0))).collect();
        assert_eq!(events[1], (100, "kle\r".to_owned()));
        let mut back = notes(&[(0, 60), (100, 60), (200, 67)]);
        from_midi(&mut back, &events);
        assert_eq!(back, n);
        let spaced = [(0, "Twin"), (110, "kle "), (150, "lost "), (200, "star")];
        from_midi(&mut back, &spaced.map(|(t, s)| (t, s.to_owned())));
        assert_eq!(shown(&back), ["Twin-", "kle", "star"]);
    }

    #[test]
    fn a_voice_added_above_does_not_take_the_words() {
        let mut n = notes(&[(0, 60), (100, 62)]);
        set(&mut n, &[0, 1], "la li");
        n.push(notes(&[(0, 64)])[0]);
        assert_eq!(text(&n, &[0, 1, 2]), "la li");
        set(&mut n, &[0, 1, 2], "la lo");
        assert_eq!(shown(&n), ["la", "lo", ""]);
    }

    #[test]
    fn a_selected_part_of_a_line_gets_no_line_break() {
        let mut n = notes(&[(0, 60), (100, 62), (200, 64)]);
        set(&mut n, &[0, 1, 2], "a b\nc");
        set(&mut n, &[0], "x");
        assert_eq!(text(&n, &[0, 1, 2]), "x b\nc");
        assert_eq!(text(&n, &[1]), "b\n");
    }

    #[test]
    fn midi_line_breaks_alone_and_several_words_on_a_note() {
        let read = |events: &[(i64, &str)]| {
            let mut n = notes(&[(0, 60), (100, 62), (200, 64)]);
            let events: Vec<_> = events.iter().map(|&(t, s)| (t, s.to_owned())).collect();
            from_midi(&mut n, &events);
            let idx = [0, 1, 2];
            let (now, before) = (text(&n, &idx), n.clone());
            assert_eq!(set(&mut n, &idx, &now), 0);
            assert_eq!(n, before, "{now:?}");
            assert!(n.iter().all(|n| to_midi(n, Tick(0)).is_some()));
            now
        };
        assert_eq!(
            read(&[(0, "la "), (100, "\r"), (100, "li "), (200, "lo")]),
            "la\nli lo"
        );
        assert_eq!(read(&[(0, "la"), (100, "\rli"), (200, " lo")]), "la\nli lo");
        assert_eq!(
            read(&[(0, "New York "), (100, "x-ray "), (200, "a")]),
            "New_York x\u{2011}ray a"
        );
        assert_eq!(Syllable::one("x-ray").shown(), "x-ray");
        assert_eq!(Syllable::one("oh yeah").shown(), "oh yeah");
        assert!(Syllable::one("_").is_empty() && Syllable::one("-").is_empty());
    }

    #[test]
    fn long_syllables_are_cut_between_letters() {
        let s = Syllable::new(&"ü".repeat(20));
        assert_eq!(s.as_str(), "ü".repeat(15));
        assert_eq!(ended(&s).shown(), "ü".repeat(14));
    }

    #[test]
    fn songs_keep_lyrics_and_old_songs_open_without() {
        let mut n = notes(&[(0, 60)]);
        let plain = ron::to_string(&n[0]).unwrap();
        assert!(!plain.contains("lyric"), "{plain}");
        assert_eq!(ron::from_str::<Note>(&plain).unwrap(), n[0]);
        n[0].lyric = Syllable::new("Käse\n");
        let sung = ron::to_string(&n[0]).unwrap();
        assert_eq!(ron::from_str::<Note>(&sung).unwrap(), n[0]);
    }
}
