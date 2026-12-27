//! The notes of a sung or played melody (one voice), with their slides and vibrato.

use super::pitch::period;

/// Lowest and highest pitch looked for (Hz).
const RANGE: (f32, f32) = (55.0, 1_600.0);
/// Rate the pitch is looked for at (Hz).
const RATE: f32 = 16_000.0;
/// Time between two looks (seconds).
const HOP: f32 = 0.01;
/// How exactly the wave must repeat to count as a pitch (voices are never exact).
const CLEAR: f32 = 0.8;
/// Quieter than this part of the loudest moment is no note (-40 dB).
const QUIET: f32 = 0.01;
/// Shortest note, and longest hole in one (looks).
const SHORTEST: usize = 8;
const HOLE: usize = 4;
/// Half the time the pitch is averaged over (looks): together one slow turn of a vibrato.
const HALF_TURN: usize = 9;
/// Looks in which the voice must have held a key for a note of its own.
const HELD: usize = 5;
/// Moving farther than this within three looks is a jump, no vibrato (semitones).
const JUMP: f32 = 1.2;
/// Vibrato: least depth (semitones) and its speeds (Hz).
const LEAST_DEPTH: f32 = 0.15;
const SPEEDS: (f32, f32) = (3.5, 9.0);

/// A regular wobble of the pitch.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wobble {
    /// Depth up and down (semitones).
    pub depth: f32,
    /// Speed (Hz).
    pub rate: f32,
    /// Seconds after the start of the note.
    pub from: f32,
}

/// A note of the melody.
#[derive(Debug, Clone, PartialEq)]
pub struct Sung {
    /// Start and end (seconds).
    pub start: f32,
    /// See `start`.
    pub end: f32,
    /// MIDI key.
    pub key: u8,
    /// Loudness compared to the loudest note (0..1).
    pub level: f32,
    /// The way of its pitch: seconds after the start and semitones above the key. Without
    /// the vibrato; the note as a whole is in tune.
    pub curve: Vec<(f32, f32)>,
    /// Its vibrato.
    pub vibrato: Option<Wobble>,
}

/// One look at the sound: loudness and pitch (in MIDI keys).
#[derive(Debug, Clone, Copy, Default)]
struct Look {
    level: f32,
    pitch: Option<f32>,
}

/// The notes of the mono signal `x`, in order; they never overlap. Empty when no single voice
/// is heard (chords, drums, silence).
pub fn detect(x: &[f32], sample_rate: f32) -> Vec<Sung> {
    let mut looks = looks(&thinned(x, sample_rate));
    let loudest = looks.iter().fold(0.0_f32, |m, l| m.max(l.level));
    if loudest < 1e-4 {
        return Vec::new();
    }
    let loud = looks.iter().filter(|l| l.level > 0.1 * loudest).count();
    for l in &mut looks {
        l.pitch = l.pitch.filter(|_| l.level > QUIET * loudest);
    }
    let phrases = phrases(&looks);
    // A voice has a pitch most of the time; chance finds in chords and drums do not.
    let voiced: usize = phrases.iter().map(|p| p.pitch.len()).sum();
    if voiced * 5 < loud * 2 {
        return Vec::new();
    }
    let tuning = tuning(&phrases);
    let mut notes: Vec<Sung> = phrases.iter().flat_map(|p| p.notes(tuning)).collect();
    let most = notes.iter().fold(1e-9_f32, |m, n| m.max(n.level));
    for n in &mut notes {
        n.level /= most;
    }
    notes
}

/// `x` at about [`RATE`] (each sample the mean of those it stands for), and its rate.
fn thinned(x: &[f32], sample_rate: f32) -> (Vec<f32>, f32) {
    let by = (sample_rate / RATE).floor().max(1.0) as usize;
    let mean = |c: &[f32]| c.iter().sum::<f32>() / c.len() as f32;
    (x.chunks(by).map(mean).collect(), sample_rate / by as f32)
}

fn looks((x, rate): &(Vec<f32>, f32)) -> Vec<Look> {
    let longest = (rate / RANGE.0) as usize;
    let shortest = (rate / RANGE.1) as usize;
    let window = longest + longest / 2;
    let count = (x.len() as f32 / (HOP * rate)) as usize;
    let look = |i: usize| {
        // Around the moment, not after it.
        let middle = (i as f32 * HOP * rate) as usize;
        let near = x.get(middle.saturating_sub(window / 3)..).unwrap_or(&[]);
        let near = near.get(..(2 * window / 3).min(near.len())).unwrap_or(&[]);
        let power: f32 = near.iter().map(|v| v * v).sum();
        let from = middle.saturating_sub((window + longest) / 2);
        let hz = x
            .get(from..)
            .and_then(|x| period(x, window, shortest, longest, CLEAR))
            .map(|p| rate / p);
        Look {
            level: (power / near.len().max(1) as f32).sqrt(),
            pitch: hz.map(|hz| 69.0 + 12.0 * (hz / 440.0).log2()),
        }
    };
    (0..count).map(look).collect()
}

/// A stretch without a break.
struct Phrase {
    /// Its first look.
    from: usize,
    level: Vec<f32>,
    /// Pitch without holes and wrong octaves.
    pitch: Vec<f32>,
    /// The same without vibrato.
    calm: Vec<f32>,
}

fn phrases(looks: &[Look]) -> Vec<Phrase> {
    let mut out: Vec<Phrase> = Vec::new();
    let mut i = 0;
    while i < looks.len() {
        if looks[i].pitch.is_none() {
            i += 1;
            continue;
        }
        let from = i;
        let mut pitch: Vec<f32> = Vec::new();
        let mut hole = 0;
        while let Some(l) = looks.get(i).filter(|_| hole <= HOLE) {
            match (l.pitch, pitch.last().copied()) {
                (Some(p), Some(last)) => {
                    // Straight across the hole.
                    for k in 1..=hole {
                        pitch.push(last + (p - last) * k as f32 / (hole + 1) as f32);
                    }
                    pitch.push(p);
                    hole = 0;
                }
                (Some(p), None) => pitch.push(p),
                (None, _) => hole += 1,
            }
            i += 1;
        }
        if pitch.len() < SHORTEST {
            continue;
        }
        right_octaves(&mut pitch);
        right_attack(&mut pitch);
        pitch.reverse();
        right_attack(&mut pitch);
        pitch.reverse();
        let level = looks[from..from + pitch.len()].iter().map(|l| l.level);
        out.push(Phrase {
            from,
            level: level.collect(),
            calm: without_vibrato(&pitch),
            pitch,
        });
    }
    out
}

/// Takes back short jumps by an octave, and single wrong looks.
fn right_octaves(pitch: &mut [f32]) {
    let mut i = 1;
    while i < pitch.len() {
        let before = pitch[i - 1];
        let jump = pitch[i] - before;
        if (jump.abs() - 12.0).abs() < 1.0 {
            let back = pitch[i..].iter().take(SHORTEST + 1);
            let back = back.take_while(|p| (**p - before - jump).abs() < 1.5);
            let n = back.count();
            let returns = pitch.get(i + n).is_none_or(|p| (p - before).abs() < 2.0);
            if n <= SHORTEST && returns {
                for p in &mut pitch[i..i + n] {
                    *p -= 12.0 * jump.signum();
                }
            }
        }
        i += 1;
    }
    let old = pitch.to_vec();
    for (p, w) in pitch.iter_mut().skip(1).zip(old.windows(3)) {
        let mut w = [w[0], w[1], w[2]];
        w.sort_by(f32::total_cmp);
        *p = w[1];
    }
}

/// While a tone starts, its pitch is often misheard: what leaps away within the first moments
/// gets the pitch after the leap. No voice slides that fast.
fn right_attack(pitch: &mut [f32]) {
    let leap = |w: &[f32]| (w[1] - w[0]).abs() > 2.0;
    let start = &pitch[..pitch.len().min(SHORTEST)];
    if let Some(i) = start.windows(2).rposition(leap) {
        let after = pitch[i + 1];
        pitch[..=i].fill(after);
    }
}

/// Every value the mean of those up to `half` away (fewer at the ends, as many on both sides).
fn calmed(x: &[f32], half: usize) -> Vec<f32> {
    averaged(x, |_| half)
}

/// [`calmed`] with a `half` for every place.
fn averaged(x: &[f32], half: impl Fn(usize) -> usize) -> Vec<f32> {
    (0..x.len())
        .map(|i| {
            let h = half(i).min(i).min(x.len() - 1 - i);
            x[i - h..=i + h].iter().sum::<f32>() / (2 * h + 1) as f32
        })
        .collect()
}

/// The mean over a turn of a vibrato, never across a jump to another note: between two notes
/// the pitch moves faster than any vibrato.
fn without_vibrato(pitch: &[f32]) -> Vec<f32> {
    let mut room = vec![HALF_TURN; pitch.len()];
    for (i, w) in pitch.windows(4).enumerate() {
        if (w[3] - w[0]).abs() > JUMP {
            room[i + 1] = 0;
            room[i + 2] = 0;
        }
    }
    // The distance to the next jump on either side.
    for i in 1..room.len() {
        room[i] = room[i].min(room[i - 1] + 1);
    }
    for i in (1..room.len()).rev() {
        room[i - 1] = room[i - 1].min(room[i] + 1);
    }
    averaged(pitch, |i| room[i])
}

/// How far the whole melody lies above the keys (-0.5..0.5 semitones).
fn tuning(phrases: &[Phrase]) -> f32 {
    let (mut x, mut y) = (0.0_f32, 0.0_f32);
    for p in phrases {
        for w in p.calm.windows(2) {
            // Only where the pitch stands.
            if (w[1] - w[0]).abs() < 0.03 {
                let (sin, cos) = (w[0].fract() * std::f32::consts::TAU).sin_cos();
                x += cos;
                y += sin;
            }
        }
    }
    y.atan2(x) / std::f32::consts::TAU
}

fn median(x: &[f32]) -> f32 {
    let mut x = x.to_vec();
    x.sort_by(f32::total_cmp);
    x.get(x.len() / 2).copied().unwrap_or(0.0)
}

impl Phrase {
    fn notes(&self, tuning: f32) -> Vec<Sung> {
        let mut out = Vec::new();
        for (from, to, key) in self.held(tuning) {
            for (from, to) in self.struck(from, to) {
                out.push(self.note(from, to, key));
            }
        }
        out
    }

    /// The held keys: first look, end and key. Keys only passed on a slide are left out, the
    /// slide belongs half to the note before and half to the one after.
    fn held(&self, tuning: f32) -> Vec<(usize, usize, f32)> {
        let mut runs: Vec<(usize, usize, f32)> = Vec::new();
        for (i, p) in self.calm.iter().map(|p| p - tuning).enumerate() {
            match runs.last_mut() {
                // Between two keys the pitch may sway without starting a new note.
                Some(r) if (p - r.2).abs() < 0.65 => r.1 = i + 1,
                _ => runs.push((i, i + 1, p.round())),
            }
        }
        let mut long: Vec<(usize, usize, f32)> = Vec::new();
        // The mean also passes the keys inside a jump or a slide; the voice itself must have
        // stood there, or swayed around the key.
        let step = |x: &[f32], i: usize| match (x.get(i), x.get(i + 1)) {
            (Some(a), Some(b)) => (b - a).abs(),
            _ => 0.0,
        };
        let there = |r: &&(usize, usize, f32)| {
            let held = |i: &usize| {
                let near = (self.pitch[*i] - tuning - r.2).abs() < 0.6;
                near && (step(&self.pitch, *i) < 0.08 || step(&self.calm, *i) < 0.03)
            };
            (r.0..r.1).filter(held).count() >= HELD
        };
        for r in runs.iter().filter(there) {
            match long.last_mut() {
                Some(l) if l.2 == r.2 => l.1 = r.1,
                _ => long.push(*r),
            }
        }
        let all = self.calm.len();
        if long.is_empty() {
            return vec![(0, all, (median(&self.calm) - tuning).round())];
        }
        for i in 1..long.len() {
            let (a, b) = (long[i - 1], long[i]);
            // Where the pitch passes the middle between the two.
            let middle = (a.2 + b.2) / 2.0 + tuning;
            let from = a.0 + SHORTEST / 2;
            let to = (b.0 + SHORTEST / 2).min(b.1);
            let over = |p: &f32| (*p > middle) == (b.2 > a.2);
            let at = self.calm[from..to].iter().rposition(|p| !over(p));
            let at = at.map_or(b.0, |k| from + k + 1).min(b.1 - 1);
            long[i - 1].1 = at;
            long[i].0 = at;
        }
        if let (Some(first), true) = (long.first_mut(), all > 0) {
            first.0 = 0;
        }
        if let Some(last) = long.last_mut() {
            last.1 = all;
        }
        long
    }

    /// The looks `from..to` of one key, cut where it is struck or sung again: the loudness
    /// dips and comes back.
    fn struck(&self, from: usize, to: usize) -> Vec<(usize, usize)> {
        let level = calmed(&self.level, 1);
        let mut out = Vec::new();
        let mut start = from;
        // Loudest moment of the note, and the quietest after it.
        let (mut top, mut low, mut low_at) = (0.0_f32, f32::MAX, from);
        for (i, &v) in level.iter().enumerate().take(to).skip(from) {
            if v > top && low > 0.6 * top {
                (top, low, low_at) = (v, v, i);
            } else if v < low {
                (low, low_at) = (v, i);
            }
            let again = low < 0.6 * top && v > 1.7 * low && v > 0.15 * top;
            if again && low_at >= start + SHORTEST && to >= low_at + SHORTEST {
                out.push((start, low_at));
                start = low_at;
                (top, low, low_at) = (v, v, i);
            }
        }
        out.push((start, to));
        out
    }

    fn note(&self, from: usize, to: usize, key: f32) -> Sung {
        let secs = |i: usize| i as f32 * HOP;
        let vibrato = self.vibrato(from, to);
        let light = calmed(&self.pitch, 2);
        let way = if vibrato.is_some() {
            &self.calm
        } else {
            &light
        };
        let mut way = way[from..to].to_vec();
        if let Some(v) = vibrato {
            // At the ends of a phrase the mean covers no whole turn and would sway, too.
            let edge = HALF_TURN.min(way.len() / 2);
            let last = way.len() - edge;
            if from == 0 && v.from < edge as f32 * HOP {
                let hold = way[edge];
                way[..edge].fill(hold);
            }
            if to == self.calm.len() {
                let hold = way[last - 1];
                way[last..].fill(hold);
            }
        }
        let middle = median(&way);
        let curve = way.iter().enumerate().map(|(i, p)| (secs(i), p - middle));
        Sung {
            start: secs(self.from + from),
            end: secs(self.from + to),
            key: key.clamp(0.0, 127.0) as u8,
            level: self.level[from..to].iter().fold(0.0, |m, v| m.max(*v)),
            curve: curve.collect(),
            vibrato,
        }
    }

    /// The vibrato of the looks `from..to`: at least two even turns.
    fn vibrato(&self, from: usize, to: usize) -> Option<Wobble> {
        let sway: Vec<f32> = (from..to).map(|i| self.pitch[i] - self.calm[i]).collect();
        // Turns: the times it goes up through the middle, and how far it goes in each.
        let ups: Vec<usize> = (1..sway.len())
            .filter(|&i| sway[i - 1] < 0.0 && sway[i] >= 0.0)
            .collect();
        let speeds = SPEEDS.0 * HOP..SPEEDS.1 * HOP;
        let mut best: &[usize] = &[];
        let mut first = 0;
        for i in 0..ups.len() {
            let even = i > 0 && {
                let (a, b) = (ups[i - 1], ups[i]);
                let peak = sway[a..b].iter().fold(0.0_f32, |m, v| m.max(v.abs()));
                peak >= LEAST_DEPTH && speeds.contains(&(1.0 / (b - a) as f32))
            };
            if !even {
                first = i;
            }
            if i - first >= best.len() {
                best = &ups[first..=i];
            }
        }
        let (a, b) = (*best.first()?, *best.last()?);
        // It must go on for a good part of the note.
        if best.len() < 3 || (b - a) * 3 < sway.len() {
            return None;
        }
        let power: f32 = sway[a..b].iter().map(|v| v * v).sum::<f32>() / (b - a) as f32;
        Some(Wobble {
            depth: (2.0 * power).sqrt(),
            rate: (best.len() - 1) as f32 / ((b - a) as f32 * HOP),
            from: a as f32 * HOP,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::sounds::*;
    use super::*;
    use std::f32::consts::TAU;

    /// A voice-like tone whose pitch and loudness follow `f` (seconds → key, level).
    fn voice(seconds: f32, f: impl Fn(f32) -> (f32, f32)) -> Vec<f32> {
        let mut phase = 0.0_f32;
        let breath = noise(5, (seconds * SR) as usize);
        breath
            .enumerate()
            .map(|(i, b)| {
                let (key, level) = f(i as f32 / SR);
                phase = (phase + hz(key) / SR).fract();
                let tone = |k: f32, a: f32| a * (TAU * phase * k).sin();
                let sum = tone(1.0, 0.5) + tone(2.0, 0.6) + tone(3.0, 0.3) + tone(5.0, 0.15);
                level * 0.3 * (sum + 0.05 * b)
            })
            .collect()
    }

    fn keys(notes: &[Sung]) -> Vec<u8> {
        notes.iter().map(|n| n.key).collect()
    }

    #[test]
    fn a_sung_line_gives_its_notes_and_times() {
        // Half a second each, no gaps, 30 cents flat.
        let line = [60.0, 62.0, 64.0, 63.0, 67.0, 55.0];
        let x = voice(3.0, |t| (line[((t * 2.0) as usize).min(5)] - 0.3, 1.0));
        let notes = detect(&x, SR);
        assert_eq!(keys(&notes), [60, 62, 64, 63, 67, 55]);
        for (i, n) in notes.iter().enumerate() {
            assert!((n.start - i as f32 * 0.5).abs() < 0.03, "{i}: {}", n.start);
            assert!(
                (n.end - (i + 1) as f32 * 0.5).abs() < 0.04,
                "{i}: {}",
                n.end
            );
            assert!(n.vibrato.is_none(), "{i}: {:?}", n.vibrato);
            // The middle of the note is in tune.
            let middle = n.curve[n.curve.len() / 2].1;
            assert!(middle.abs() < 0.05, "{i}: {middle}");
        }
    }

    #[test]
    fn quick_lines_with_leaps_keep_every_note() {
        let lines: [(&[f32], f32); 4] = [
            (&[60.0, 64.0, 67.0, 72.0, 67.0, 64.0, 60.0, 64.0], 0.125),
            (&[60.0, 67.0, 60.0, 67.0, 60.0, 67.0, 60.0, 67.0], 0.2),
            (&[60.0, 62.0, 64.0, 65.0, 67.0, 69.0, 71.0, 72.0], 0.125),
            (&[57.0, 60.0, 59.0, 57.0, 64.0, 62.0, 60.0, 62.0], 0.11),
        ];
        for (line, each) in lines {
            let at = |t: f32| line[((t / each).max(0.0) as usize).min(line.len() - 1)];
            // A voice takes about 30 ms from one note to the next.
            let glide = |t: f32| {
                (0..7)
                    .map(|k| at(t + 0.005 * (k as f32 - 3.0)))
                    .sum::<f32>()
            };
            let x = voice(line.len() as f32 * each, |t| (glide(t) / 7.0, 1.0));
            let notes = detect(&x, SR);
            let want: Vec<u8> = line.iter().map(|k| *k as u8).collect();
            assert_eq!(keys(&notes), want, "{each}");
            for (i, n) in notes.iter().enumerate() {
                assert!((n.start - i as f32 * each).abs() < 0.03, "{i}: {}", n.start);
            }
        }
    }

    #[test]
    fn a_wide_vibrato_is_still_one_note() {
        let x = voice(1.5, |t| (57.0 + 0.95 * (TAU * 5.5 * t).sin(), 1.0));
        let notes = detect(&x, SR);
        assert_eq!(keys(&notes), [57]);
        assert!(notes[0].vibrato.is_some());
    }

    #[test]
    fn vibrato_is_one_note_with_its_depth_and_speed() {
        let sway = |t: f32| 0.6 * ((t - 0.4) * 10.0).clamp(0.0, 1.0) * (TAU * 5.5 * t).sin();
        let x = voice(1.5, |t| (57.0 + sway(t), 1.0));
        let notes = detect(&x, SR);
        assert_eq!(keys(&notes), [57]);
        let v = notes[0].vibrato.expect("vibrato");
        assert!((v.rate - 5.5).abs() < 0.3, "{v:?}");
        assert!((v.depth - 0.6).abs() < 0.12, "{v:?}");
        assert!((v.from - 0.4).abs() < 0.15, "{v:?}");
        assert!(notes[0].curve.iter().all(|c| c.1.abs() < 0.25));
    }

    #[test]
    fn a_slide_is_two_notes_that_meet_in_the_middle() {
        // Up a fifth within 0.2 s.
        let x = voice(1.2, |t| {
            (60.0 + 7.0 * ((t - 0.5) * 5.0).clamp(0.0, 1.0), 1.0)
        });
        let notes = detect(&x, SR);
        assert_eq!(keys(&notes), [60, 67]);
        assert!((notes[1].start - 0.6).abs() < 0.03);
        let (a, b) = (&notes[0].curve, &notes[1].curve);
        let (up, down) = (a[a.len() - 1].1, b[0].1);
        assert!((up - 3.5).abs() < 1.0, "{up}");
        assert!((down + 3.5).abs() < 1.0, "{down}");
    }

    #[test]
    fn sliding_into_a_note_makes_no_note_of_its_own() {
        let x = voice(1.0, |t| (57.0 - 3.0 * (-t * 20.0).exp(), 1.0));
        let notes = detect(&x, SR);
        assert_eq!(keys(&notes), [57]);
        assert!(notes[0].curve[2].1 < -1.0);
    }

    #[test]
    fn a_rough_attack_is_not_heard_as_a_slide() {
        // The first 40 ms sound an octave and a half lower.
        let x = voice(1.0, |t| (if t < 0.04 { 52.0 } else { 70.0 }, 1.0));
        let notes = detect(&x, SR);
        assert_eq!(keys(&notes), [70]);
        assert!(notes[0].start < 0.03);
        assert!(notes[0].curve.iter().all(|c| c.1.abs() < 1.0));
    }

    #[test]
    fn the_same_key_struck_again_is_a_new_note() {
        let x = voice(2.0, |t| (69.0, (-(t % 0.5) * 6.0).exp()));
        let notes = detect(&x, SR);
        assert_eq!(keys(&notes), [69; 4]);
        for (i, n) in notes.iter().enumerate() {
            assert!((n.start - i as f32 * 0.5).abs() < 0.04, "{i}: {}", n.start);
        }
    }

    #[test]
    fn pauses_and_loudness_are_kept() {
        let x = voice(2.0, |t| match t {
            t if t < 0.5 => (64.0, 1.0),
            t if t < 1.0 => (64.0, 0.0),
            t if t < 1.5 => (62.0, 0.25),
            _ => (62.0, 0.0),
        });
        let notes = detect(&x, SR);
        assert_eq!(keys(&notes), [64, 62]);
        assert!((notes[0].end - 0.5).abs() < 0.05);
        assert!((notes[1].start - 1.0).abs() < 0.05);
        assert!((notes[1].level - 0.25).abs() < 0.05);
    }

    #[test]
    fn drums_chords_and_silence_have_no_melody() {
        assert!(detect(&[0.0; 48_000], SR).is_empty());
        for n in [0, 1, 400, 1_000, 5_000] {
            assert!(detect(&vec![0.5; n], SR).is_empty(), "{n}");
        }
        let hiss: Vec<f32> = noise(9, 96_000).collect();
        assert!(detect(&hiss, SR).is_empty());
        let beat = detect(&drums(120.0, 2, 0, 0.0), SR);
        assert!(beat.is_empty(), "{:?}", keys(&beat));
        let mut chord = vec![0.0; 96_000];
        for k in [60.0, 63.0, 67.0, 70.0] {
            put(&mut chord, 0.0, &tone(k, 2.0), 0.4);
        }
        let chord = detect(&chord, SR);
        assert!(chord.is_empty(), "{:?}", keys(&chord));
    }
}
