//! Where hits and notes start.

use crate::fft::Spectrum;

/// Values per second of the onset strength.
pub const RATE: f32 = 200.0;
/// Block length of the spectra (samples at 48 kHz: 21 ms).
const BLOCK: usize = 1_024;
/// Frequency bands compared from block to block.
const BANDS: usize = 32;

/// The onsets of a sound.
#[derive(Debug, Clone, Default)]
pub struct Onsets {
    /// How strongly something starts, [`RATE`] values per second (0 = nothing).
    pub strength: Vec<f32>,
    /// Start times in seconds of the clear onsets.
    pub times: Vec<f32>,
}

impl Onsets {
    /// Finds the onsets of the mono signal `x`.
    pub fn find(x: &[f32], sample_rate: f32) -> Self {
        let peak = x.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
        if peak < 1e-4 {
            return Self::default();
        }
        let block = (BLOCK as f32 * sample_rate / 48_000.0) as usize;
        let mut spectrum = Spectrum::new(block);
        let edges = band_edges(spectrum.block(), sample_rate);
        let frames = (x.len() as f32 / sample_rate * RATE).ceil() as usize;
        // The last levels of each band: a low note swings within its period (up to 25 ms),
        // which is no new onset.
        let mut last = [[0.0_f32; 5]; BANDS];
        let mut raw = Vec::with_capacity(frames);
        for i in 0..frames {
            // The block ends a little after the moment it stands for.
            let end = ((i as f32 + 1.0) / RATE * sample_rate) as usize;
            let start = end.saturating_sub(spectrum.block() / 2);
            let part = x.get(start..(start + spectrum.block()).min(x.len()));
            let m = spectrum.magnitudes(part.unwrap_or(&[]));
            let mut flux = 0.0;
            for (b, last) in last.iter_mut().enumerate() {
                let band = m.get(edges[b]..edges[b + 1]).unwrap_or(&[]);
                let level = band.iter().sum::<f32>() / band.len().max(1) as f32;
                // Compressed like the ear does it, relative to the loudest sample.
                let level = (1.0 + 2_000.0 * level / peak).ln();
                flux += (level - last.iter().fold(0.0, |m, v| v.max(m))).max(0.0);
                last.rotate_right(1);
                last[0] = level;
            }
            raw.push(flux / BANDS as f32);
        }
        let strength = above_average(&raw);
        let times = peaks(&strength);
        Self { strength, times }
    }
}

/// Bin numbers of `BANDS` bands from 40 Hz to 16 kHz, each at least one bin wide.
fn band_edges(block: usize, sample_rate: f32) -> [usize; BANDS + 1] {
    let mut edges = [0; BANDS + 1];
    let mut last = 0;
    for (b, e) in edges.iter_mut().enumerate() {
        let hz = 40.0 * 400.0_f32.powf(b as f32 / BANDS as f32);
        let bin = (hz / sample_rate * block as f32) as usize;
        *e = bin.max(last + 1).min(block / 2);
        last = *e;
    }
    edges
}

/// What sticks out of the average of the half second around it.
fn above_average(raw: &[f32]) -> Vec<f32> {
    let reach = (RATE * 0.25) as usize;
    let mut sums = Vec::with_capacity(raw.len() + 1);
    let mut sum = 0.0_f64;
    sums.push(sum);
    for v in raw {
        sum += f64::from(*v);
        sums.push(sum);
    }
    raw.iter()
        .enumerate()
        .map(|(i, v)| {
            let (a, b) = (i.saturating_sub(reach), (i + reach + 1).min(raw.len()));
            (v - ((sums[b] - sums[a]) / (b - a) as f64) as f32).max(0.0)
        })
        .collect()
}

/// Times (seconds) of the clear peaks, at least 50 ms apart.
fn peaks(strength: &[f32]) -> Vec<f32> {
    let highest = strength.iter().fold(0.0_f32, |m, v| m.max(*v));
    let least = (0.15 * highest).max(0.08);
    let reach = (RATE * 0.05) as usize;
    (0..strength.len())
        .filter(|&i| {
            let v = strength[i];
            let (a, b) = (i.saturating_sub(reach), (i + reach + 1).min(strength.len()));
            v >= least
                && strength[a..i].iter().all(|o| *o < v)
                && strength[i + 1..b].iter().all(|o| *o <= v)
        })
        .map(|i| {
            // Between the steps: the top of a parabola through the three values.
            let at = |j: Option<usize>| j.and_then(|j| strength.get(j)).copied().unwrap_or(0.0);
            let (a, b, c) = (at(i.checked_sub(1)), strength[i], at(Some(i + 1)));
            let shift = 0.5 * (a - c) / (a - 2.0 * b + c).min(-1e-9);
            (i as f32 + shift.clamp(-0.5, 0.5)).max(0.0) / RATE
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::sounds::*;
    use super::*;

    #[test]
    fn every_hit_is_found_once_and_in_time() {
        let mut x = vec![0.0; 96_000];
        let hits = [0.0, 0.31, 0.62, 1.1, 1.45];
        for (i, at) in hits.iter().enumerate() {
            put(
                &mut x,
                *at,
                &snare(i as u32 + 1, 9_000),
                0.3 + 0.1 * i as f32,
            );
        }
        let found = Onsets::find(&x, SR).times;
        assert_eq!(found.len(), hits.len(), "{found:?}");
        for (f, h) in found.iter().zip(hits) {
            assert!((f64::from(*f) - h).abs() < 0.015, "{f} for {h}");
        }
    }

    #[test]
    fn steady_sound_and_silence_have_no_onsets_after_the_start() {
        let x: Vec<f32> = noise(9, 96_000).collect();
        assert!(Onsets::find(&x, SR).times.len() <= 1);
        assert!(Onsets::find(&tone(45.0, 2.0), SR).times.len() <= 2);
        assert!(Onsets::find(&[0.0; 48_000], SR).times.is_empty());
        assert!(Onsets::find(&[], SR).times.is_empty());
    }
}
