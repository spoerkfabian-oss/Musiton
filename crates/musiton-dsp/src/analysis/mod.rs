//! What a sample file is: the tempo and key of a loop, the note of a one-shot, and numbers
//! that say how alike two sounds are. Pure functions for worker threads (they allocate).
//! When a result is not clear, there is none: a wrong label is worse than no label.

pub mod features;
pub mod key;
pub mod melody;
pub mod name_hint;
pub mod onset;
pub mod pitch;
pub mod tempo;

pub use features::{distance, Features};
pub use key::Key;
pub use pitch::Note;

/// Where a tempo or key comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// From the sound.
    Heard,
    /// The file name says so.
    Name,
}

/// What [`analyze`] found out about a file.
#[derive(Debug, Clone, PartialEq)]
pub struct Analysis {
    /// A loop or phrase (several hits or notes), not a one-shot.
    pub is_loop: bool,
    /// Tempo in BPM.
    pub tempo: Option<(f64, Source)>,
    /// Key of a loop.
    pub key: Option<(Key, Source)>,
    /// Note of a one-shot.
    pub note: Option<Note>,
    /// For [`distance`].
    pub features: Features,
}

/// Words in a file name of sounds whose pitch is not a note to play them at.
const UNPITCHED: [&str; 14] = [
    "kick", "snare", "clap", "hat", "hats", "hihat", "perc", "cymbal", "crash", "ride", "rim",
    "shaker", "snap", "fx",
];

/// Analyses the mono signal `x`. `whole` = `x` is the complete file (its length then says
/// something about the tempo); `name` is the file name.
pub fn analyze(x: &[f32], sample_rate: f32, whole: bool, name: &str) -> Analysis {
    let hint = name_hint::read(name);
    let onsets = onset::Onsets::find(x, sample_rate);
    let seconds = x.len() as f64 / f64::from(sample_rate);
    let is_loop = onsets.times.len() >= 4 && seconds >= 1.0;
    let tempo = if is_loop || hint.tempo.is_some() {
        tempo::detect(&onsets, whole.then_some(seconds), &hint)
    } else {
        None
    };
    let key = match hint.key {
        Some(k) => Some((k, Source::Name)),
        // A long chord has few onsets, but it is no one-shot either.
        None if is_loop || seconds >= 3.0 => {
            key::detect(x, sample_rate).map(|k| (k, Source::Heard))
        }
        None => None,
    };
    let pitch = pitch::detect(x, sample_rate);
    Analysis {
        is_loop: is_loop || tempo.is_some(),
        tempo,
        key,
        note: pitch.filter(|_| !is_loop && !unpitched(name)),
        features: features::measure(x, sample_rate, &onsets, pitch),
    }
}

/// Only the note of a one-shot (see [`analyze`]).
pub fn note(x: &[f32], sample_rate: f32, name: &str) -> Option<Note> {
    let hits = onset::Onsets::find(x, sample_rate).times.len();
    let seconds = x.len() as f32 / sample_rate;
    let is_loop = hits >= 4 && seconds >= 1.0;
    pitch::detect(x, sample_rate).filter(|_| !is_loop && !unpitched(name))
}

fn unpitched(name: &str) -> bool {
    name_hint::words(name).any(|w| UNPITCHED.contains(&w.as_str()))
}

/// Synthetic sounds for the tests.
#[cfg(test)]
pub(crate) mod sounds {
    use std::f32::consts::TAU;

    pub const SR: f32 = 48_000.0;

    /// Frequency of a MIDI note.
    pub fn hz(note: f32) -> f32 {
        440.0 * ((note - 69.0) / 12.0).exp2()
    }

    pub fn kick(n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| {
                let t = i as f32 / SR;
                let phase = 48.0 * t + 6.0 * (1.0 - (-t * 35.0).exp());
                (TAU * phase).sin() * (-t * 9.0).exp()
            })
            .collect()
    }

    pub fn noise(seed: u32, n: usize) -> impl Iterator<Item = f32> {
        let mut x = seed.max(1);
        (0..n).map(move |_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as f32 / u32::MAX as f32 * 2.0 - 1.0
        })
    }

    /// Bright noise that dies away: `decay` per second.
    pub fn hat(seed: u32, decay: f32, n: usize) -> Vec<f32> {
        let mut last = 0.0;
        noise(seed, n)
            .enumerate()
            .map(|(i, x)| {
                let y = x - last;
                last = x;
                0.5 * y * (-(i as f32) / SR * decay).exp()
            })
            .collect()
    }

    pub fn snare(seed: u32, n: usize) -> Vec<f32> {
        noise(seed, n)
            .enumerate()
            .map(|(i, x)| {
                let t = i as f32 / SR;
                0.6 * x * (-t * 18.0).exp() + 0.5 * (TAU * 190.0 * t).sin() * (-t * 25.0).exp()
            })
            .collect()
    }

    /// Adds `sound` at `at` seconds.
    pub fn put(out: &mut [f32], at: f64, sound: &[f32], gain: f32) {
        let start = (at * f64::from(SR)).round() as usize;
        for (o, s) in out.iter_mut().skip(start).zip(sound) {
            *o += s * gain;
        }
    }

    /// A drum loop of `bars` bars at `bpm`. `style`: 0 = four to the floor, 1 = trap,
    /// 2 = breakbeat; `swing` moves every second sixteenth (0..0.33 of a pair).
    pub fn drums(bpm: f64, bars: usize, style: usize, swing: f64) -> Vec<f32> {
        let beat = 60.0 / bpm;
        let mut out = vec![0.0; (beat * 4.0 * bars as f64 * f64::from(SR)).round() as usize];
        let (k, s, h) = (kick(14_000), snare(7, 9_000), hat(3, 60.0, 4_000));
        for bar in 0..bars {
            for step in 0..16 {
                let late = if step % 2 == 1 { swing * 0.5 } else { 0.0 };
                let at = (bar * 16 + step) as f64 * beat / 4.0 + late * beat / 4.0;
                let (kicks, snares, hats): (&[usize], &[usize], usize) = match style {
                    0 => (&[0, 4, 8, 12], &[4, 12], 2),
                    1 => (&[0, 7, 10], &[8], 1),
                    _ => (&[0, 2, 10], &[4, 7, 12, 15], 2),
                };
                if kicks.contains(&step) {
                    put(&mut out, at, &k, 0.8);
                }
                if snares.contains(&step) {
                    put(&mut out, at, &s, 0.7);
                }
                if step % hats == 0 {
                    put(&mut out, at, &h, if step % 4 == 2 { 0.5 } else { 0.3 });
                }
            }
        }
        out
    }

    /// A saw-like tone with a soft start and end.
    pub fn tone(note: f32, seconds: f32) -> Vec<f32> {
        let f = hz(note);
        let n = (seconds * SR) as usize;
        let harmonics = ((8_000.0 / f) as usize).clamp(1, 24);
        (0..n)
            .map(|i| {
                let t = i as f32 / SR;
                let edge = (t / 0.01).min((seconds - t) / 0.02).clamp(0.0, 1.0);
                let sum: f32 = (1..=harmonics)
                    .map(|k| (TAU * f * k as f32 * t).sin() / k as f32)
                    .sum();
                0.3 * sum * edge
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::sounds::*;
    use super::*;

    #[test]
    fn a_drum_loop_a_bass_note_and_noise() {
        let a = analyze(&drums(140.0, 2, 1, 0.0), SR, true, "loop.wav");
        assert!(a.is_loop && a.note.is_none());
        assert_eq!(a.tempo.map(|t| t.0), Some(140.0));
        let a = analyze(&tone(29.0, 1.0), SR, true, "808.wav");
        assert!(!a.is_loop && a.tempo.is_none() && a.key.is_none());
        assert_eq!(a.note.map(|n| n.key), Some(29));
        // The same sound called a kick shows no note.
        let a = analyze(&tone(29.0, 1.0), SR, true, "Kick 04.wav");
        assert!(a.note.is_none());
        let x: Vec<f32> = noise(5, 96_000).collect();
        let a = analyze(&x, SR, true, "noise.wav");
        assert!(a.tempo.is_none() && a.key.is_none() && a.note.is_none());
        let a = analyze(&[], SR, true, "");
        assert!(!a.is_loop && a.tempo.is_none());
    }
}
