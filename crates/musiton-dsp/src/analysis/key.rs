//! The key of a loop.

use crate::fft::Spectrum;

/// A major or minor key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    /// Root pitch class (0 = C).
    pub root: u8,
    /// Minor instead of major.
    pub minor: bool,
}

impl Key {
    /// The other key with the same notes (A minor ↔ C major).
    pub fn relative(self) -> Self {
        Self {
            root: (self.root + if self.minor { 3 } else { 9 }) % 12,
            minor: !self.minor,
        }
    }
}

/// Block length at 48 kHz (0.34 s: tells semitones apart from about 100 Hz on).
const BLOCK: usize = 16_384;
/// Range of the notes looked at (Hz).
const RANGE: (f32, f32) = (80.0, 2_000.0);
/// Least share of the sound that must be in clear notes (drum loops stay below 0.04).
const MIN_TONAL: f32 = 0.05;
/// How well the notes must fit the best key, and how much worse the next one must be.
const FIT: f32 = 0.77;
const MARGIN: f32 = 0.05;
/// When a key fits this much better than its relative, the bass is not asked.
const TWIN_MARGIN: f32 = 0.35;

/// How much each step of a key is heard in music, from its root (Krumhansl and Kessler's
/// listening tests).
const MAJOR: [f32; 12] = [
    6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
];
const MINOR: [f32; 12] = [
    6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
];

/// The key of the mono signal `x`, when it is clear.
pub fn detect(x: &[f32], sample_rate: f32) -> Option<Key> {
    let notes = Notes::hear(x, sample_rate);
    let chroma = notes.chroma();
    // Drums and noise have hardly any notes, a tuned drum has one.
    let strongest = chroma.iter().fold(0.0_f32, |m, v| m.max(*v));
    let used = chroma.iter().filter(|v| **v > 0.25 * strongest).count();
    if notes.tonal < MIN_TONAL || used < 4 {
        return None;
    }
    let mut fits: Vec<(f32, Key)> = [(false, &MAJOR), (true, &MINOR)]
        .iter()
        .flat_map(|(minor, profile)| {
            (0..12_u8).map(move |root| {
                let key = Key {
                    root,
                    minor: *minor,
                };
                (alike(&chroma, profile, usize::from(root)), key)
            })
        })
        .collect();
    fits.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (best, mut key) = *fits.first()?;
    // A minor key and its relative major have the same notes. Which one it is, the ear
    // takes from the bass note a loop starts on.
    let relative = key.relative();
    let twin = fits
        .iter()
        .find(|(_, k)| *k == relative)
        .map_or(0.0, |f| f.0);
    let next = fits[1..].iter().find(|(_, k)| *k != relative)?.0;
    if best < FIT || best - next < MARGIN {
        return None;
    }
    if best - twin < TWIN_MARGIN {
        key = [key, relative]
            .into_iter()
            .find(|k| Some(k.root) == notes.first_bass)?;
    }
    Some(key)
}

/// Correlation of the notes heard with a key profile moved to `root`.
fn alike(chroma: &[f32; 12], profile: &[f32; 12], root: usize) -> f32 {
    let mean = |v: &[f32; 12]| v.iter().sum::<f32>() / 12.0;
    let (mc, mp) = (mean(chroma), mean(profile));
    let (mut both, mut cc, mut pp) = (0.0, 0.0, 0.0);
    for (i, p) in profile.iter().enumerate() {
        let (c, p) = (chroma[(i + root) % 12] - mc, p - mp);
        both += c * p;
        cc += c * c;
        pp += p * p;
    }
    if cc <= 1e-12 {
        0.0
    } else {
        both / (cc * pp).sqrt()
    }
}

/// The partials heard in a sound.
struct Notes {
    /// (MIDI note with fraction, strength).
    partials: Vec<(f32, f32)>,
    /// Pitch class of the lowest clear note at the start.
    first_bass: Option<u8>,
    /// Share of the sound (80 Hz – 2 kHz) that is in clear partials.
    tonal: f32,
}

impl Notes {
    fn hear(x: &[f32], sample_rate: f32) -> Self {
        let mut spectrum = Spectrum::new((BLOCK as f32 * sample_rate / 48_000.0) as usize);
        let block = spectrum.block();
        let bin = sample_rate / block as f32;
        let (from, to) = ((RANGE.0 / bin) as usize, (RANGE.1 / bin) as usize);
        let mut partials = Vec::new();
        let (mut clear, mut all) = (0.0_f32, 0.0_f32);
        let mut start = 0;
        while start + block / 2 <= x.len() {
            let m = spectrum.magnitudes(&x[start..(start + block).min(x.len())]);
            let loudest = m.iter().fold(0.0_f32, |a, b| a.max(*b));
            let mut heard: Vec<(f32, f32)> = Vec::new();
            for i in from.max(3)..to.min(m.len().saturating_sub(3)) {
                all += m[i] * m[i];
                let around = [i - 3, i - 2, i + 2, i + 3].map(|j| m[j]);
                let peak = m[i] > m[i - 1]
                    && m[i] >= m[i + 1]
                    && m[i] > 0.02 * loudest
                    && around.iter().all(|a| m[i] > 2.5 * a);
                if !peak {
                    continue;
                }
                clear += [i - 1, i, i + 1].iter().map(|j| m[*j] * m[*j]).sum::<f32>();
                // Between the bins: the top of a parabola through the three (in dB).
                let [a, b, c] = [m[i - 1], m[i], m[i + 1]].map(|v| v.max(1e-9).ln());
                let shift = 0.5 * (a - c) / (a - 2.0 * b + c).min(-1e-9);
                let hz = (i as f32 + shift.clamp(-0.5, 0.5)) * bin;
                heard.push((hz, m[i]));
            }
            for (hz, level) in &heard {
                // Overtones are not notes that are played: high ones count less, and those
                // that make another note than their fundamental (its 3rd, 5th …) least.
                let overtone = heard.iter().any(|(low, strong)| {
                    let times = hz / low;
                    strong > level
                        && [3.0, 5.0, 6.0, 7.0, 9.0, 10.0]
                            .iter()
                            .any(|k| (times / k - 1.0_f32).abs() < 0.01)
                });
                let weight = (level / loudest).sqrt()
                    * (300.0 / hz).min(1.0)
                    * if overtone { 0.25 } else { 1.0 };
                partials.push((69.0 + 12.0 * (hz / 440.0).log2(), weight));
            }
            start += block / 2;
        }
        Self {
            first_bass: first_bass(x, sample_rate),
            partials,
            tonal: if all > 0.0 { clear / all } else { 0.0 },
        }
    }

    /// Strength of the 12 pitch classes, corrected for a tuning other than 440 Hz.
    fn chroma(&self) -> [f32; 12] {
        let (mut s, mut c) = (0.0, 0.0);
        for (note, w) in &self.partials {
            let turn = std::f32::consts::TAU * note.fract();
            s += w * turn.sin();
            c += w * turn.cos();
        }
        let tuning = s.atan2(c) / std::f32::consts::TAU;
        let mut chroma = [0.0; 12];
        for (note, w) in &self.partials {
            let class = (note - tuning).round().rem_euclid(12.0) as usize;
            chroma[class.min(11)] += w;
        }
        // One loud note (often the bass) must not hide the others.
        chroma.map(f32::sqrt)
    }
}

/// Pitch class of the lowest note in the first second that is about as strong as the rest.
fn first_bass(x: &[f32], sample_rate: f32) -> Option<u8> {
    let peak = x.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
    let first = x.iter().position(|v| v.abs() > 0.05 * peak)?;
    let mut spectrum = Spectrum::new((2.0 * BLOCK as f32 * sample_rate / 48_000.0) as usize);
    let bin = sample_rate / spectrum.block() as f32;
    let m = spectrum.magnitudes(&x[first..x.len().min(first + spectrum.block())]);
    let loudest = m.iter().fold(0.0_f32, |a, b| a.max(*b));
    let from = (30.0 / bin) as usize;
    let i = (from.max(1)..m.len() - 1)
        .find(|&i| m[i] > 0.25 * loudest && m[i] > m[i - 1] && m[i] >= m[i + 1])?;
    let note = 69.0 + 12.0 * (i as f32 * bin / 440.0).log2();
    Some(note.round().rem_euclid(12.0) as u8 % 12)
}

#[cfg(test)]
mod tests {
    use super::super::sounds::*;
    use super::*;

    /// Four chords of the key, two seconds each, as triads over their bass note.
    fn progression(key: Key, degrees: [usize; 4], detune: f32) -> Vec<f32> {
        let steps: [i32; 7] = if key.minor {
            [0, 2, 3, 5, 7, 8, 10]
        } else {
            [0, 2, 4, 5, 7, 9, 11]
        };
        let mut out = vec![0.0; 4 * 72_000];
        for (i, d) in degrees.iter().enumerate() {
            let pitch = |k: usize| steps[(d + k) % 7] + 12 * ((d + k) / 7) as i32;
            for (note, gain) in [
                (36 + pitch(0), 0.6),
                (60 + pitch(0), 0.4),
                (60 + pitch(2), 0.4),
                (60 + pitch(4), 0.4),
            ] {
                let t = tone((note + i32::from(key.root)) as f32 + detune, 1.5);
                put(&mut out, i as f64 * 1.5, &t, gain);
            }
        }
        out
    }

    #[test]
    fn chord_loops_give_their_key() {
        let (mut right, mut none, mut wrong) = (0, Vec::new(), Vec::new());
        for root in 0..12 {
            for (minor, degrees) in [
                (true, [0, 5, 2, 6]),
                (true, [0, 3, 4, 0]),
                (false, [0, 4, 5, 3]),
                (false, [0, 3, 4, 0]),
            ] {
                let key = Key { root, minor };
                let x = progression(key, degrees, 0.0);
                match detect(&x, SR) {
                    Some(k) if k == key => right += 1,
                    Some(k) => wrong.push((key, degrees, k)),
                    None => none.push((key, degrees)),
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
        assert!(right >= 44, "{right} right, {none:?} not recognised");
    }

    #[test]
    fn another_tuning_does_not_move_the_key() {
        let key = Key {
            root: 5,
            minor: true,
        };
        let x = progression(key, [0, 3, 4, 0], 0.3);
        assert_eq!(detect(&x, SR), Some(key));
    }

    #[test]
    fn a_few_notes_that_fit_no_key_well_have_none() {
        for notes in [[40, 47, 45, 51], [40, 47, 44, 50], [48, 55, 57, 63]] {
            let mut x = vec![0.0; 200_000];
            for n in notes {
                put(&mut x, 0.0, &tone(n as f32, 4.0), 0.4);
            }
            assert_eq!(detect(&x, SR), None, "{notes:?}");
        }
    }

    #[test]
    fn drums_noise_and_silence_have_no_key() {
        assert_eq!(detect(&drums(140.0, 4, 1, 0.0), SR), None);
        assert_eq!(detect(&drums(128.0, 4, 0, 0.0), SR), None);
        let x: Vec<f32> = noise(3, 200_000).collect();
        assert_eq!(detect(&x, SR), None);
        assert_eq!(detect(&[0.0; 100_000], SR), None);
        assert_eq!(detect(&[], SR), None);
    }
}
