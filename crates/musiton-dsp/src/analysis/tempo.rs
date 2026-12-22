//! The tempo of a loop.

use super::name_hint::Hint;
use super::onset::{Onsets, RATE};
use super::Source;

/// Tempos looked for (BPM).
const RANGE: (f64, f64) = (60.0, 200.0);
/// Of a tempo and its half and double, the one from here up to twice this is shown.
const FOLD: f64 = 90.0;
/// Lengths (beats) a loop usually has: 1 to 32 bars of 4/4.
const LENGTHS: [f64; 6] = [4.0, 8.0, 16.0, 32.0, 64.0, 128.0];
/// How regular the hits must be (1 = every beat exactly the same).
const CLEAR: f32 = 0.25;
/// The same without a loop length that fits.
const VERY_CLEAR: f32 = 0.5;

/// The tempo of the sound with these onsets. `seconds` = length of the complete file.
/// Needs two witnesses that agree (the rhythm, the length of the file, a number in its
/// name), an explicit "bpm" in the name, or a very regular rhythm.
pub fn detect(onsets: &Onsets, seconds: Option<f64>, hint: &Hint) -> Option<(f64, Source)> {
    if let Some(bpm) = hint.tempo {
        return Some((bpm, Source::Name));
    }
    let lengths: Vec<f64> = seconds
        .into_iter()
        .flat_map(|s| LENGTHS.map(|beats| 60.0 * beats / s))
        .filter(|bpm| (RANGE.0 * 0.99..=RANGE.1 * 1.01).contains(bpm))
        .collect();
    let by_rhythm =
        Rhythm::of(&onsets.strength).and_then(|r| r.tempo(&onsets.times, &lengths, &hint.numbers));
    if by_rhythm.is_some() {
        return by_rhythm;
    }
    // Short loops do not repeat: do their hits sit on the sixteenths of whole bars?
    let mut slowest_first = lengths;
    slowest_first.sort_by(f64::total_cmp);
    slowest_first
        .into_iter()
        .find(|bpm| on_grid(&onsets.times, 15.0 / bpm))
        .map(|bpm| (exact(&onsets.times, bpm, bpm), Source::Heard))
}

/// Whether the hits (seconds) are on a grid of `step` seconds. By chance every third hit
/// is, so it takes at least six of them.
fn on_grid(times: &[f32], step: f64) -> bool {
    let first = f64::from(times.first().copied().unwrap_or(0.0));
    let on = |t: &f32| {
        let at = (f64::from(*t) - first) / step;
        (at - at.round()).abs() * step < 0.016
    };
    let hits = times.iter().filter(|t| on(t)).count();
    times.len() >= 6 && hits * 100 >= times.len() * 95
}

/// The tempo measured from the distances of the hits, near `bpm`, and how exact it is
/// (relative): the best line through the hits on their sixteenths.
fn measure(times: &[f32], bpm: f64) -> Option<(f64, f64)> {
    let step = 15.0 / bpm;
    let mut hits: Vec<(f64, f64)> = Vec::new();
    // Hits are found a few milliseconds early, except one at the very start of the file.
    let times: Vec<f64> = times.iter().map(|t| f64::from(*t)).collect();
    let times = times.strip_prefix(&[0.0]).unwrap_or(&times);
    for &t in times {
        // Counted from the hit before, so that a small error does not add up.
        let (k, last) = hits.last().copied().unwrap_or((0.0, t));
        let steps = (t - last) / step;
        if (steps - steps.round()).abs() < 0.2 {
            hits.push((k + steps.round(), t));
        }
    }
    if hits.len() < 5 || hits.len() * 4 < times.len() * 3 {
        return None;
    }
    let n = hits.len() as f64;
    let mk = hits.iter().map(|h| h.0).sum::<f64>() / n;
    let mt = hits.iter().map(|h| h.1).sum::<f64>() / n;
    let kk: f64 = hits.iter().map(|h| (h.0 - mk).powi(2)).sum();
    if kk <= 0.0 {
        return None;
    }
    let step = hits.iter().map(|h| (h.0 - mk) * (h.1 - mt)).sum::<f64>() / kk;
    let off = |h: &(f64, f64)| (h.1 - mt - (h.0 - mk) * step).powi(2);
    let off: f64 = hits.iter().map(off).sum();
    // No onset is found more exactly than 2 ms.
    let spread = (off / (n - 2.0)).sqrt().max(0.002);
    Some((15.0 / step, spread / kk.sqrt() / step))
}

/// The exact tempo, in the usual range, of a loop of about `bpm` whose length says `length`:
/// files are often a little longer or shorter than their loop, then the distances of the
/// hits decide.
fn exact(times: &[f32], bpm: f64, length: f64) -> f64 {
    // Rounded as it is shown: half of 137.5 is no half number any more.
    let octave = fold(length) / length;
    let measured = measure(times, bpm).map(|(heard, error)| (heard * octave, error));
    let length = length * octave;
    let by_length = whole(length, bpm * octave);
    let half = (length * 2.0).round() / 2.0;
    let cut = (length / half - 1.0).abs() < 1e-4;
    let Some((heard, error)) = measured else {
        return if cut { half } else { by_length };
    };
    let off = |b: f64| (heard / b - 1.0).abs();
    // A file cut exactly is only wrong when the hits clearly say so.
    if cut && off(half) < (3.0 * error).max(0.01) {
        return half;
    }
    // Too far off is no measurement of this tempo.
    if error > 0.004 || off(length) > 0.03 {
        return by_length;
    }
    let clear = (2.0 * error).max(0.003);
    if by_length.fract() == 0.0 && off(by_length) < clear {
        return by_length;
    }
    // Half numbers only when the measurement can tell them from whole ones.
    let near = if 2.0 * error * heard < 0.25 {
        (heard * 2.0).round() / 2.0
    } else {
        heard.round()
    };
    if off(near) < clear {
        near
    } else if off(length) < (3.0 * error).max(0.002) {
        by_length
    } else {
        (heard * 100.0).round() / 100.0
    }
}

/// `bpm` doubled or halved into the usual range.
fn fold(mut bpm: f64) -> f64 {
    while bpm < FOLD {
        bpm *= 2.0;
    }
    while bpm >= 2.0 * FOLD {
        bpm /= 2.0;
    }
    bpm
}

/// The tempo of a loop whose length says `bpm`, when its rhythm says `heard`. Files are
/// often a little longer than their loop (then `bpm` is too low), and loops are made at
/// whole tempos: takes the whole number both allow.
fn whole(bpm: f64, heard: f64) -> f64 {
    let whole = heard.round();
    let longer = whole / bpm - 1.0;
    if (heard / whole - 1.0).abs() < 0.004 && (-0.003..0.012).contains(&longer) {
        whole
    } else if (bpm / bpm.round() - 1.0).abs() < 0.0015 {
        // A few milliseconds more or less are no tempo of their own.
        bpm.round()
    } else {
        (bpm * 100.0).round() / 100.0
    }
}

/// How alike the onsets are to themselves some time later.
struct Rhythm {
    /// By delay (in steps of the onset strength); 1 = the same.
    alike: Vec<f32>,
    seconds: f32,
}

impl Rhythm {
    /// The tempo when the rhythm is clear and the length of the file, a number in its name
    /// or a long regular rhythm confirm it.
    fn tempo(&self, times: &[f32], lengths: &[f64], numbers: &[f64]) -> Option<(f64, Source)> {
        let (best, score) = self.best()?;
        // A number in the name that the length or the rhythm agrees with.
        for &n in numbers {
            let near = |bpm: f64, by: f64| (n / bpm - 1.0).abs() < by;
            let length = lengths.iter().any(|l| near(*l, 0.012));
            let heard = [0.5, 1.0, 2.0].iter().any(|k| near(best * k, 0.012));
            if (length && self.score(n) > 0.5 * score) || (heard && score > CLEAR) {
                return Some((n, Source::Name));
            }
        }
        if score < CLEAR {
            return None;
        }
        // The length that makes a whole number of bars at the tempo heard is the exact one.
        let fitting = lengths
            .iter()
            .copied()
            .filter(|l| {
                [0.5, 1.0, 2.0]
                    .iter()
                    .any(|k| (l / (best * k) - 1.0).abs() < 0.015)
            })
            .max_by(|a, b| self.score(*a).total_cmp(&self.score(*b)));
        let long = self.seconds > 8.0;
        let bpm = match fitting {
            Some(l) => {
                // The octave of the rhythm that belongs to the length.
                let heard = [0.5, 1.0, 2.0].map(|k| best * k);
                let near = |a: &f64, b: &f64| (a / l - 1.0).abs().total_cmp(&(b / l - 1.0).abs());
                exact(times, heard.into_iter().min_by(near).unwrap_or(l), l)
            }
            None if long && score > VERY_CLEAR => whole(best, best),
            None => return None,
        };
        Some((fold(bpm), Source::Heard))
    }

    fn of(strength: &[f32]) -> Option<Self> {
        let n = strength.len();
        // Up to 16 beats at the slowest tempo, and at most three quarters of the sound.
        let longest = ((16.0 * 60.0 / RANGE.0) as f32 * RATE) as usize;
        let longest = longest.min(n * 3 / 4);
        if longest < (60.0 / RANGE.1 * f64::from(RATE)) as usize * 2 {
            return None;
        }
        // A little blur: played hits are never exactly on the grid.
        let soft: Vec<f32> = (0..n)
            .map(|i| {
                let at = |k: isize| {
                    let j = i as isize + k;
                    usize::try_from(j).ok().and_then(|j| strength.get(j))
                };
                [(-2, 0.1), (-1, 0.24), (0, 0.32), (1, 0.24), (2, 0.1)]
                    .iter()
                    .map(|(k, w)| at(*k).copied().unwrap_or(0.0) * w)
                    .sum()
            })
            .collect();
        let mean = soft.iter().sum::<f32>() / n as f32;
        let x: Vec<f32> = soft.iter().map(|v| v - mean).collect();
        let power = x.iter().map(|v| v * v).sum::<f32>() / n as f32;
        if power <= 1e-9 {
            return None;
        }
        let alike = (0..=longest)
            .map(|lag| {
                let sum: f32 = x.iter().zip(&x[lag..]).map(|(a, b)| a * b).sum();
                sum / (n - lag) as f32 / power
            })
            .collect();
        Some(Self {
            alike,
            seconds: n as f32 / RATE,
        })
    }

    /// How well the sound repeats at `bpm`: after 1, 2, 4, 8 and 16 beats, as far as the
    /// sound is long enough.
    fn score(&self, bpm: f64) -> f32 {
        let beat = 60.0 / bpm * f64::from(RATE);
        let (mut sum, mut weights) = (0.0, 0.0);
        for (beats, weight) in [(1.0, 1.0), (2.0, 1.0), (4.0, 1.2), (8.0, 1.0), (16.0, 0.8)] {
            let lag = beat * beats;
            let i = lag as usize;
            let (Some(a), Some(b)) = (self.alike.get(i), self.alike.get(i + 1)) else {
                break;
            };
            sum += weight * (a + (b - a) * lag.fract() as f32);
            weights += weight;
        }
        if weights > 1.5 {
            sum / weights
        } else {
            0.0
        }
    }

    /// The tempo with the best score.
    fn best(&self) -> Option<(f64, f32)> {
        let steps = ((RANGE.1 / RANGE.0).ln() / 0.001) as usize;
        (0..=steps)
            .map(|i| RANGE.0 * (i as f64 * 0.001).exp())
            .map(|bpm| (bpm, self.score(bpm)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .filter(|(_, s)| *s > 0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{name_hint, sounds::*};
    use super::*;

    fn tempo_of(x: &[f32], whole: bool, name: &str) -> Option<f64> {
        let seconds = x.len() as f64 / f64::from(SR);
        let hint = name_hint::read(name);
        detect(&Onsets::find(x, SR), whole.then_some(seconds), &hint).map(|t| t.0)
    }

    #[test]
    fn drum_loops_give_their_tempo() {
        let (mut good, mut wrong, mut none, mut all) = (0, Vec::new(), Vec::new(), 0);
        for bpm in [
            70.0, 87.0, 95.0, 110.0, 124.0, 128.0, 137.5, 140.0, 150.0, 160.0, 175.0,
        ] {
            for style in 0..3 {
                for (bars, swing, padding) in [
                    (1, 0.0, 0),
                    (2, 0.0, 0),
                    (2, 0.25, 0),
                    (4, 0.0, 1_700),
                    (8, 0.15, 2_400),
                ] {
                    let mut x = drums(bpm, bars, style, swing);
                    let len = x.len();
                    x.resize(len + padding, 0.0);
                    all += 1;
                    match tempo_of(&x, true, "loop.wav") {
                        Some(t)
                            if [0.5, 1.0, 2.0]
                                .iter()
                                .any(|k| (t / (bpm * k) - 1.0).abs() < 0.005) =>
                        {
                            good += 1;
                        }
                        Some(t) => wrong.push((bpm, style, bars, swing, t)),
                        None => none.push((bpm, style, bars, swing)),
                    }
                }
            }
        }
        // Half and double the tempo count as right: both can be meant.
        assert!(good * 100 >= 95 * all, "{good} of {all}; none for {none:?}");
        assert!(wrong.len() * 50 <= all, "{wrong:?}");
    }

    #[test]
    fn the_name_helps_but_a_bare_number_needs_a_witness() {
        let x = drums(140.0, 2, 1, 0.0);
        assert_eq!(tempo_of(&x, true, "Dark 140 Fmin.wav"), Some(140.0));
        // Half the tempo is what the maker calls it.
        assert_eq!(tempo_of(&x, true, "Dark 70.wav"), Some(70.0));
        assert_eq!(tempo_of(&x, true, "Loop 173.wav"), Some(140.0));
        let pad = tone(50.0, 3.0);
        assert_eq!(tempo_of(&pad, true, "Pad 120.wav"), None);
        assert_eq!(tempo_of(&pad, true, "Pad 120bpm.wav"), Some(120.0));
    }

    #[test]
    fn a_song_part_that_is_not_cut_to_bars_needs_a_clear_rhythm() {
        let x = drums(128.0, 8, 0, 0.0);
        let part = &x[10_000..x.len() - 17_000];
        assert_eq!(tempo_of(part, true, "a.wav"), Some(128.0));
        assert_eq!(tempo_of(part, false, "a.wav"), Some(128.0));
    }

    #[test]
    fn a_file_a_little_longer_or_shorter_than_its_loop_gives_the_tempo_of_the_hits() {
        let (mut exact, mut all) = (0, 0);
        for bpm in [96.0, 123.0, 140.0, 174.0] {
            for style in 0..3 {
                let x = drums(bpm, 1, style, 0.0);
                for length in [0.988, 0.994, 1.007, 1.013] {
                    let mut x = x.clone();
                    x.resize((x.len() as f64 * length) as usize, 0.0);
                    let Some(t) = tempo_of(&x, true, "a.wav") else {
                        continue;
                    };
                    let off = [0.5, 1.0, 2.0].map(|k| (t / (bpm * k) - 1.0).abs());
                    let off = off.into_iter().fold(1.0, f64::min);
                    assert!(off < 0.015, "{bpm} style {style} length {length}: {t}");
                    all += 1;
                    exact += usize::from(off < 0.004);
                }
            }
        }
        // Single bars have few hits: not every one can be measured.
        assert!(all >= 30 && exact * 100 >= 80 * all, "{exact} of {all}");
    }

    #[test]
    fn exactly_cut_loops_keep_half_tempos_and_padding_does_not_move_whole_ones() {
        for bpm in [97.5, 137.5, 172.5] {
            for style in 0..3 {
                for bars in [2, 4] {
                    let x = drums(bpm, bars, style, 0.0);
                    assert_eq!(tempo_of(&x, true, "a.wav"), Some(bpm), "{style} {bars}");
                }
            }
        }
        for (bpm, style, swing, more) in [
            (150.0, 0, 0.1, 480),
            (140.0, 0, 0.3, 480),
            (150.0, 2, 0.15, 60),
            (174.0, 2, 0.15, 60),
        ] {
            let mut x = drums(bpm, 1, style, swing);
            x.resize(x.len() + more, 0.0);
            assert_eq!(tempo_of(&x, true, "a.wav"), Some(bpm), "{style} {swing}");
        }
    }

    #[test]
    fn irregular_hits_have_no_tempo() {
        let mut x = vec![0.0; 240_000];
        for (i, at) in [0.0, 0.43, 0.71, 1.52, 1.9, 2.75, 3.01, 3.87, 4.4]
            .iter()
            .enumerate()
        {
            put(&mut x, *at, &snare(i as u32 + 1, 9_000), 0.7);
        }
        assert_eq!(tempo_of(&x, true, "a.wav"), None);
    }
}
