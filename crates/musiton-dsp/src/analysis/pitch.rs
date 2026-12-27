//! The note of a one-shot.

/// A note heard in a sound.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Note {
    /// The nearest MIDI key.
    pub key: u8,
    /// How far the sound is above it (−50 … 50 cents).
    pub cents: f32,
}

/// Lowest and highest pitch looked for (Hz).
const RANGE: (f32, f32) = (22.0, 2_100.0);
/// The start is skipped: hits often begin with a click or a fast pitch drop.
const SKIP_SECS: f32 = 0.05;
/// Moments looked at.
const FRAMES: usize = 9;
/// How exactly the wave must repeat to count as a pitch (1 = exactly).
const CLEAR: f32 = 0.9;

/// The note of the mono signal `x`, when it has one: most of the sound must stay on it.
pub fn detect(x: &[f32], sample_rate: f32) -> Option<Note> {
    let block = (0.02 * sample_rate) as usize;
    let levels: Vec<f32> = x
        .chunks(block.max(1))
        .map(|c| (c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).sqrt())
        .collect();
    let loudest = levels.iter().fold(0.0_f32, |m, v| m.max(*v));
    if loudest < 1e-4 {
        return None;
    }
    // From just after the first loud moment until the sound is 30 dB down (or 3 s).
    let first = levels.iter().position(|v| *v > 0.3 * loudest)? * block;
    let start = first + (SKIP_SECS * sample_rate) as usize;
    let end = (levels.iter().rposition(|v| *v > 0.03 * loudest)? + 1) * block;
    let end = end.min(first + (3.0 * sample_rate) as usize).min(x.len());
    let sound = x.get(start..end)?;
    // Two periods must fit twice.
    let longest = ((sample_rate / RANGE.0) as usize).min(sound.len() / 3);
    let shortest = (sample_rate / RANGE.1) as usize;
    if longest < 4 * shortest {
        return None;
    }
    let window = longest + 1;
    let room = sound.len() - (window + longest);
    let mut notes: Vec<f32> = (0..FRAMES)
        .filter_map(|i| {
            let at = room * i / (FRAMES - 1);
            let hz = sample_rate / period(sound.get(at..)?, window, shortest, longest, CLEAR)?;
            Some(69.0 + 12.0 * (hz / 440.0).log2())
        })
        .collect();
    if notes.len() * 10 < FRAMES * 7 {
        return None;
    }
    notes.sort_by(f32::total_cmp);
    let middle = notes[notes.len() / 2];
    let steady = notes.iter().filter(|n| (*n - middle).abs() < 0.35).count();
    if steady * 10 < FRAMES * 7 {
        return None;
    }
    let key = middle.round();
    (0.0..=127.0).contains(&key).then_some(Note {
        key: key as u8,
        cents: (middle - key) * 100.0,
    })
}

/// The sum of the products of `a` and `b`, eight at a time.
fn product(a: &[f32], b: &[f32]) -> f32 {
    let (a8, b8) = (a.chunks_exact(8), b.chunks_exact(8));
    let rest: f32 = a8
        .remainder()
        .iter()
        .zip(b8.remainder())
        .map(|(a, b)| a * b)
        .sum();
    let mut sums = [0.0_f32; 8];
    for (a, b) in a8.zip(b8) {
        for (s, (a, b)) in sums.iter_mut().zip(a.iter().zip(b)) {
            *s += a * b;
        }
    }
    sums.iter().sum::<f32>() + rest
}

/// The period in samples at the start of `x`: the first delay after which the wave is
/// (almost) as much like itself as it ever gets (McLeod's normalised square difference).
/// `None` if it is less alike than `clear` (1 = exactly).
pub(super) fn period(
    x: &[f32],
    window: usize,
    shortest: usize,
    longest: usize,
    clear: f32,
) -> Option<f32> {
    let a = x.get(..window)?;
    let square = |v: &[f32]| v.iter().map(|s| f64::from(s * s)).sum::<f64>();
    let power = square(a);
    let mut moved = square(x.get(1..=window)?);
    let mut alike = Vec::with_capacity(longest + 1);
    alike.push(1.0_f32);
    for lag in 1..=longest {
        let b = x.get(lag..lag + window)?;
        let both = product(a, b);
        let all = power + moved;
        alike.push(if all > 1e-9 {
            (2.0 * f64::from(both) / all) as f32
        } else {
            0.0
        });
        let gone = f64::from(x[lag] * x[lag]);
        let new = x.get(lag + window).map_or(0.0, |v| f64::from(v * v));
        moved += new - gone;
    }
    // Only after the wave has been unlike itself once: before, it is just the same spot.
    let from = alike.iter().position(|v| *v < 0.0)?.max(shortest);
    let tops: Vec<usize> = (from.max(1)..longest)
        .filter(|&i| alike[i] > alike[i - 1] && alike[i] >= alike[i + 1])
        .collect();
    let best = tops.iter().map(|&i| alike[i]).fold(0.0_f32, f32::max);
    if best < clear {
        return None;
    }
    let i = *tops.iter().find(|&&i| alike[i] >= 0.93 * best)?;
    let [a, b, c] = [alike[i - 1], alike[i], alike[i + 1]];
    let shift = 0.5 * (a - c) / (a - 2.0 * b + c).min(-1e-9);
    Some(i as f32 + shift.clamp(-0.5, 0.5))
}

#[cfg(test)]
mod tests {
    use super::super::sounds::*;
    use super::*;
    use std::f32::consts::TAU;

    fn sine(note: f32, seconds: f32) -> Vec<f32> {
        (0..(seconds * SR) as usize)
            .map(|i| 0.5 * (TAU * hz(note) * i as f32 / SR).sin())
            .collect()
    }

    #[test]
    fn tones_give_their_note_without_octave_errors() {
        for note in (18..=96).step_by(3) {
            for (what, x) in [
                ("sine", sine(note as f32, 0.8)),
                ("saw", tone(note as f32, 0.8)),
            ] {
                let n = detect(&x, SR).unwrap_or_else(|| panic!("{what} {note}: none"));
                assert_eq!(n.key, note as u8, "{what} {note}: {n:?}");
                assert!(n.cents.abs() < 8.0, "{what} {note}: {n:?}");
            }
        }
    }

    #[test]
    fn an_808_gives_the_note_it_settles_on_and_its_cents() {
        for note in [24.0, 29.0, 33.0, 41.25] {
            // A pitch drop at the start, then a long, slightly driven tail.
            let mut phase = 0.0;
            let x: Vec<f32> = (0..72_000)
                .map(|i| {
                    let t = i as f32 / SR;
                    phase += hz(note + 24.0 * (-t * 60.0).exp()) / SR;
                    ((TAU * phase).sin() * 1.8 * (-t * 2.0).exp()).tanh() * 0.6
                })
                .collect();
            let n = detect(&x, SR).unwrap_or_else(|| panic!("{note}: none"));
            assert_eq!(f32::from(n.key), note.round());
            assert!(
                (n.cents - (note - note.round()) * 100.0).abs() < 8.0,
                "{n:?}"
            );
        }
    }

    #[test]
    fn kicks_hats_noise_and_short_clicks_have_no_note() {
        let x: Vec<f32> = noise(3, 48_000).collect();
        assert_eq!(detect(&x, SR), None);
        assert_eq!(detect(&hat(3, 20.0, 24_000), SR), None);
        assert_eq!(detect(&snare(3, 24_000), SR), None);
        // A sweep that never settles.
        let mut phase = 0.0;
        let sweep: Vec<f32> = (0..24_000)
            .map(|i| {
                let t = i as f32 / SR;
                phase += 200.0 * (-t * 4.0).exp() / SR;
                (TAU * phase).sin() * (-t * 3.0).exp()
            })
            .collect();
        assert_eq!(detect(&sweep, SR), None);
        assert_eq!(detect(&tone(60.0, 0.03), SR), None);
        assert_eq!(detect(&[], SR), None);
    }
}
