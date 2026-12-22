//! How a sound sounds, as numbers: the closer two sounds, the smaller their [`distance`].

use super::onset::Onsets;
use super::pitch::Note;
use crate::fft::Spectrum;

/// Bands of the spectrum in the features.
const BANDS: usize = 12;
/// Number of features.
pub const COUNT: usize = 8 + 2 * BANDS;
/// Only the start of a sound counts (seconds).
const LENGTH_SECS: f32 = 2.0;

/// The features of a sound, scaled so that a difference of 1 is clearly heard.
pub type Features = [f32; COUNT];

/// Weights: length, attack, decay, brightness, noisiness, punch, pitched, pitch; then the
/// bands of the first 60 ms and of the whole sound.
const WEIGHTS: [f32; 8] = [1.0, 1.2, 1.2, 1.5, 1.5, 0.6, 1.0, 0.5];
const START_BANDS: f32 = 0.25;
const ALL_BANDS: f32 = 0.45;

/// Measures the mono signal `x`.
pub fn measure(x: &[f32], sample_rate: f32, onsets: &Onsets, note: Option<Note>) -> Features {
    let mut out = [0.0; COUNT];
    let peak = x.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
    if peak < 1e-4 {
        return out;
    }
    // Silence before the sound does not matter.
    let first = x.iter().position(|v| v.abs() > 0.02 * peak).unwrap_or(0);
    let last = (LENGTH_SECS * sample_rate) as usize;
    let x = &x[first..x.len().min(first + last)];
    let step = ((0.003 * sample_rate) as usize).max(1);
    let level: Vec<f32> = x
        .chunks(step)
        .map(|c| c.iter().fold(0.0_f32, |m, v| m.max(v.abs())))
        .collect();
    let top = level.iter().fold(0.0_f32, |m, v| m.max(*v)).max(1e-9);
    let secs = |steps: usize| steps as f32 * step as f32 / sample_rate;
    let attack = level.iter().position(|v| *v > 0.8 * top).unwrap_or(0);
    // From the loudest moment: how long until −20 dB for good, and until −40 dB.
    let until = |x: f32| level.iter().rposition(|v| *v > x * top).unwrap_or(0) + 1;
    let decay = until(0.1).saturating_sub(attack);
    let log = |secs: f32| (secs + 0.005).log2();
    out[0] = log(secs(until(0.01))) * 0.6;
    out[1] = log(secs(attack)) * 0.5;
    out[2] = log(secs(decay)) * 0.6;

    let mut spectrum = Spectrum::new((2_048.0 * sample_rate / 48_000.0) as usize);
    let block = spectrum.block();
    let bin = sample_rate / block as f32;
    let mut power = vec![0.0_f32; block / 2];
    let mut start_bands = [0.0; BANDS];
    for (i, at) in (0..x.len()).step_by(block / 2).enumerate() {
        let m = spectrum.magnitudes(&x[at..(at + block).min(x.len())]);
        for (p, m) in power.iter_mut().zip(m) {
            *p += m * m;
        }
        if i == 1 || (i == 0 && x.len() <= block / 2) {
            start_bands = bands(&power, bin);
        }
    }
    let total: f32 = power.iter().sum::<f32>().max(1e-12);
    // Middle of the spectrum in octaves, and how flat it is.
    let brightness = power
        .iter()
        .enumerate()
        .skip(1)
        .map(|(i, p)| p * (i as f32 * bin).log2())
        .sum::<f32>()
        / total;
    let heard: Vec<f32> = power
        .iter()
        .enumerate()
        .filter(|(i, _)| (100.0..12_000.0).contains(&(*i as f32 * bin)))
        .map(|(_, p)| p / total + 1e-9)
        .collect();
    let n = heard.len().max(1) as f32;
    let flat = (heard.iter().map(|p| p.ln()).sum::<f32>() / n).exp()
        / (heard.iter().sum::<f32>() / n).max(1e-12);
    let rms = (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt();
    out[3] = brightness * 0.6;
    out[4] = flat.sqrt() * 4.0;
    out[5] = (peak / rms.max(1e-9)).log2() * 0.7;
    out[6] = f32::from(u8::from(note.is_some()));
    out[7] = note.map_or(0.0, |n| f32::from(n.key) / 12.0);
    let all = bands(&power, bin);
    out[8..8 + BANDS].copy_from_slice(&start_bands);
    out[8 + BANDS..].copy_from_slice(&all);
    // Loops: many hits instead of one.
    if onsets.times.len() >= 4 {
        out[5] += 0.5 * (onsets.times.len() as f32).log2();
    }
    out
}

/// Share of `power` in bands from 40 Hz to 16 kHz, in steps of 10 dB (−50 dB = none).
fn bands(power: &[f32], bin: f32) -> [f32; BANDS] {
    let mut sums = [0.0_f32; BANDS];
    for (i, p) in power.iter().enumerate().skip(1) {
        let at = (i as f32 * bin / 40.0).ln() / 400.0_f32.ln() * BANDS as f32;
        let band = at.clamp(0.0, BANDS as f32 - 1.0) as usize;
        sums[band] += p;
    }
    let total: f32 = sums.iter().sum::<f32>().max(1e-12);
    sums.map(|s| (s / total + 1e-5).log10())
}

/// How different two sounds are (0 = the same).
pub fn distance(a: &Features, b: &Features) -> f32 {
    let weight = |i: usize| match i {
        0..=7 => WEIGHTS[i],
        _ if i < 8 + BANDS => START_BANDS,
        _ => ALL_BANDS,
    };
    // The pitch only counts when both have one.
    let pitched = a[6] > 0.5 && b[6] > 0.5;
    a.iter()
        .zip(b)
        .enumerate()
        .filter(|(i, _)| *i != 7 || pitched)
        .map(|(i, (a, b))| weight(i) * (a - b) * (a - b))
        .sum::<f32>()
        .sqrt()
}

#[cfg(test)]
mod tests {
    use super::super::{pitch, sounds::*};
    use super::*;

    fn of(x: &[f32]) -> Features {
        measure(x, SR, &Onsets::find(x, SR), pitch::detect(x, SR))
    }

    #[test]
    fn the_same_kind_of_sound_is_nearer_than_another_kind() {
        let family = [
            ("kick", vec![kick(20_000), kick(14_000), kick(9_600)]),
            (
                "snare",
                vec![snare(1, 9_000), snare(8, 9_000), snare(3, 12_000)],
            ),
            (
                "hat",
                vec![
                    hat(1, 60.0, 6_000),
                    hat(5, 75.0, 6_000),
                    hat(9, 50.0, 8_000),
                ],
            ),
            (
                "bass",
                vec![tone(29.0, 1.0), tone(31.0, 1.0), tone(28.0, 0.8)],
            ),
            (
                "lead",
                vec![tone(72.0, 0.6), tone(74.0, 0.6), tone(69.0, 0.5)],
            ),
        ];
        let all: Vec<(&str, Features)> = family
            .iter()
            .flat_map(|(name, v)| v.iter().map(|x| (*name, of(x))))
            .collect();
        for (i, (name, f)) in all.iter().enumerate() {
            let mut near: Vec<(f32, &str)> = all
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .map(|(_, (n, g))| (distance(f, g), *n))
                .collect();
            near.sort_by(|a, b| a.0.total_cmp(&b.0));
            assert_eq!([near[0].1, near[1].1], [*name; 2], "{near:?}");
        }
    }

    #[test]
    fn loudness_and_silence_before_do_not_matter() {
        let x = snare(4, 9_000);
        let quiet: Vec<f32> = x.iter().map(|v| v * 0.1).collect();
        assert!(distance(&of(&x), &of(&quiet)) < 0.05);
        let mut late = vec![0.0; 5_000];
        late.extend(&x);
        assert!(distance(&of(&x), &of(&late)) < 0.3);
        assert_eq!(distance(&of(&x), &of(&x)), 0.0);
        assert!(of(&[]).iter().all(|v| *v == 0.0));
    }
}
