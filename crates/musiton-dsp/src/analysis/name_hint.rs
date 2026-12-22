//! What a file name says about its sound: "Dark_Bell_140bpm_F#min.wav".

use super::Key;

/// What was found in a name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hint {
    /// A tempo that says it is one ("140bpm", "BPM 140").
    pub tempo: Option<f64>,
    /// Other numbers that could be a tempo (60–200).
    pub numbers: Vec<f64>,
    /// A key with its mode ("Fmin", "F#m", "C major").
    pub key: Option<Key>,
}

/// Tempos believed.
const TEMPO: std::ops::RangeInclusive<f64> = 40.0..=260.0;

/// The name without its file type.
fn stem(name: &str) -> &str {
    match name.rsplit_once('.') {
        // "Loop 87.5" has no file type.
        Some((stem, end)) if end.starts_with(char::is_alphabetic) && end.len() <= 5 => stem,
        _ => name,
    }
}

/// The words of a file name in small letters ("Kick_04.wav" → "kick", "04").
pub fn words(name: &str) -> impl Iterator<Item = String> {
    let chars: Vec<char> = stem(name).chars().collect();
    let digit = |i: Option<usize>| {
        i.and_then(|i| chars.get(i))
            .is_some_and(char::is_ascii_digit)
    };
    // "87.5" and "87,5" are one word.
    let text: String = (0..chars.len())
        .map(|i| match chars[i] {
            '.' | ',' if digit(i.checked_sub(1)) && digit(Some(i + 1)) => '.',
            c if c.is_alphanumeric() => c,
            _ => ' ',
        })
        .collect();
    let words: Vec<String> = text
        .split(' ')
        .flat_map(split_digits)
        .map(str::to_lowercase)
        .collect();
    words.into_iter()
}

/// Splits letters from digits ("bpm140" → "bpm", "140").
fn split_digits(word: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut last = None;
    for (i, c) in word.char_indices() {
        let digit = c.is_ascii_digit() || c == '.';
        if last.is_some_and(|l| l != digit) {
            parts.push(&word[start..i]);
            start = i;
        }
        last = Some(digit);
    }
    if start < word.len() {
        parts.push(&word[start..]);
    }
    parts
}

/// Reads tempo and key out of a file name.
pub fn read(name: &str) -> Hint {
    let mut hint = Hint::default();
    let parts: Vec<String> = words(name).collect();
    let number = |i: usize| -> Option<f64> {
        let n: f64 = parts.get(i)?.parse().ok()?;
        TEMPO.contains(&n).then_some(n)
    };
    for (i, w) in parts.iter().enumerate() {
        if w == "bpm" {
            let before = i.checked_sub(1).and_then(number);
            hint.tempo = hint.tempo.or(before).or_else(|| number(i + 1));
        } else if let Some(n) = number(i).filter(|n| (60.0..=200.0).contains(n)) {
            hint.numbers.push(n);
        }
    }
    hint.key = key(stem(name));
    // "Fm" alone is also a kind of synthesis ("DX7 Fm Bass"): only next to a tempo a key.
    let fm = parts.iter().any(|w| w == "fm");
    if fm && hint.tempo.is_none() && hint.numbers.is_empty() {
        hint.key = None;
    }
    hint
}

/// The first key with a mode in `name`.
fn key(name: &str) -> Option<Key> {
    let words: Vec<&str> = name
        .split(|c: char| !(c.is_alphanumeric() || c == '#' || c == '♯' || c == '♭'))
        .filter(|w| !w.is_empty())
        .collect();
    words.iter().enumerate().find_map(|(i, w)| {
        let (root, rest) = root(w)?;
        let mode = if rest.is_empty() {
            // "F min", "F# Major": the mode is the next word.
            words.get(i + 1).filter(|m| m.len() >= 3)?
        } else {
            rest
        };
        let minor = match mode.to_lowercase().as_str() {
            "min" | "minor" => true,
            "maj" | "major" => false,
            // One letter alone is only a key in this spelling: "am" is also a word.
            _ if rest == "m" && w.starts_with(|c: char| c.is_uppercase()) => true,
            _ => return None,
        };
        Some(Key { root, minor })
    })
}

/// The note name at the start of `word` (0 = C) and what follows.
fn root(word: &str) -> Option<(u8, &str)> {
    let mut chars = word.chars();
    let base: i32 = match chars.next()?.to_ascii_uppercase() {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let after = chars.as_str();
    let (shift, rest) = match chars.next() {
        Some('#' | '♯') => (1, chars.as_str()),
        Some('b' | '♭') => (-1, chars.as_str()),
        _ => (0, after),
    };
    Some(((base + shift).rem_euclid(12) as u8, rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(root: u8, minor: bool) -> Option<Key> {
        Some(Key { root, minor })
    }

    #[test]
    fn tempo_and_key_are_read_from_usual_names() {
        let h = read("KSHMR_Dark_Bell_140bpm_Fmin.wav");
        assert_eq!((h.tempo, h.key), (Some(140.0), k(5, true)));
        let h = read("Loop 03 - 128 BPM - F#m.mp3");
        assert_eq!((h.tempo, h.key), (Some(128.0), k(6, true)));
        let h = read("bpm174 Bb Major reese.flac");
        assert_eq!((h.tempo, h.key), (Some(174.0), k(10, false)));
        let h = read("Phonk_130_C#minor.wav");
        assert_eq!(h.tempo, None);
        assert_eq!((h.numbers, h.key), (vec![130.0], k(1, true)));
        assert_eq!(read("Melody Ebmaj 90.wav").key, k(3, false));
        for (name, bpm) in [
            ("Loop 92.50bpm.wav", 92.5),
            ("Loop BPM 87.5.wav", 87.5),
            ("Loop 87,5bpm.wav", 87.5),
            ("Loop 87.5bpm", 87.5),
        ] {
            assert_eq!(read(name).tempo, Some(bpm), "{name}");
        }
        assert_eq!(read("01.Loop 140 Fm.wav").key, k(5, true));
    }

    #[test]
    fn other_names_say_nothing() {
        for name in [
            "808_01.wav",
            "Kick 12.wav",
            "I am here.wav",
            "Bass.wav",
            "Drum Machine.wav",
            "a.wav",
            "Clap E.wav",
            "Big Minor.wav",
            "DX7 Fm Bass.wav",
            "Fm Bell.wav",
            "",
        ] {
            let h = read(name);
            assert_eq!((h.tempo, h.key, h.numbers.len()), (None, None, 0), "{name}");
        }
        // 808 is no tempo; "Kick 120" is only a number.
        assert_eq!(read("Kick 120.wav").numbers, vec![120.0]);
        let w: Vec<_> = words("Open_HiHat04.wav").collect();
        assert_eq!(w, ["open", "hihat", "04"]);
    }
}
