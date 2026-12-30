//! Grooves: where the notes of a beat really lie beside the grid, and how loud they are.

use std::collections::HashMap;

use musiton_core::{Tick, PPQ};
use serde::{Deserialize, Serialize};

use crate::note_edit::MIN_NOTE;
use crate::Note;

const SIXTEENTH: i64 = PPQ / 4;
const EIGHTH: i64 = PPQ / 2;
/// Longest groove taken from a clip, in steps.
const MAX_STEPS: usize = 512;

/// One step of a groove.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Step {
    /// How much later than the grid (ticks; negative = earlier).
    pub late: i64,
    /// Loudness against the others (1 = the average).
    pub level: f32,
}

/// A groove: steps that repeat.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Groove {
    /// Its name.
    pub name: String,
    /// Length of a step (ticks).
    pub step: i64,
    /// The steps, repeated from the start of the clip on.
    pub steps: Vec<Step>,
}

/// A ready groove: name, what it is like, step length, (late, level) of the steps.
pub type Ready = (&'static str, &'static str, i64, &'static [(i64, f32)]);

/// The ready grooves. None of them plays early, so the step grid shows every note in its
/// own step.
pub const READY: [Ready; 12] = [
    (
        "Accents",
        "On the grid, but the beats louder than what lies between them",
        SIXTEENTH,
        &[(0, 1.2), (0, 0.8), (0, 1.0), (0, 0.8)],
    ),
    (
        "Swing 1/16 light",
        "54 %: hardly noticed, takes the stiffness out of hi-hats",
        SIXTEENTH,
        &[(0, 1.05), (19, 0.95)],
    ),
    (
        "Swing 1/16",
        "58 %: house, garage, R&B",
        SIXTEENTH,
        &[(0, 1.08), (38, 0.92)],
    ),
    (
        "Swing 1/16 strong",
        "62 %: hip-hop with a clear bounce",
        SIXTEENTH,
        &[(0, 1.1), (58, 0.9)],
    ),
    (
        "Shuffle 1/16",
        "66 %: every second sixteenth on the triplet",
        SIXTEENTH,
        &[(0, 1.12), (80, 0.88)],
    ),
    (
        "Swing 1/8",
        "58 %: rock and pop that lean back a little",
        EIGHTH,
        &[(0, 1.08), (77, 0.92)],
    ),
    (
        "Shuffle 1/8",
        "66 %: blues, jazz, triplet feel",
        EIGHTH,
        &[(0, 1.12), (160, 0.88)],
    ),
    (
        "Boom bap",
        "Swung sixteenths, the snare on 2 and 4 a little late",
        SIXTEENTH,
        &[
            (0, 1.15),
            (46, 0.8),
            (8, 0.95),
            (46, 0.85),
            (14, 1.15),
            (46, 0.8),
            (8, 0.95),
            (46, 0.85),
        ],
    ),
    (
        "Laid back",
        "Everything but the 1 drags: neo soul, lo-fi",
        SIXTEENTH,
        &[
            (0, 1.12),
            (34, 0.82),
            (22, 0.96),
            (40, 0.84),
            (26, 1.1),
            (38, 0.82),
            (24, 0.96),
            (44, 0.88),
        ],
    ),
    (
        "Drunk",
        "Uneven on purpose, never the same twice in a bar",
        SIXTEENTH,
        &[
            (0, 1.15),
            (52, 0.78),
            (12, 1.0),
            (30, 0.85),
            (30, 1.1),
            (62, 0.8),
            (0, 0.92),
            (44, 0.9),
            (10, 1.1),
            (40, 0.76),
            (28, 1.02),
            (56, 0.84),
            (22, 1.12),
            (34, 0.82),
            (16, 0.9),
            (66, 0.94),
        ],
    ),
    (
        "House hats",
        "The off-beat loudest, light swing",
        SIXTEENTH,
        &[(0, 0.95), (24, 0.8), (0, 1.25), (24, 0.85)],
    ),
    (
        "Samba",
        "The last sixteenth of the beat as strong as the first",
        SIXTEENTH,
        &[(12, 1.1), (22, 0.84), (10, 0.9), (0, 1.16)],
    ),
];

/// How strongly a groove is applied, both from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Amount {
    /// Of its timing.
    pub timing: f32,
    /// Of its loudness.
    pub velocity: f32,
}

impl Default for Amount {
    fn default() -> Self {
        Self {
            timing: 1.0,
            velocity: 1.0,
        }
    }
}

impl From<&Ready> for Groove {
    fn from((name, _, step, steps): &Ready) -> Self {
        let step_of = |&(late, level): &(i64, f32)| Step { late, level };
        Self {
            name: (*name).to_owned(),
            step: *step,
            steps: steps.iter().map(step_of).collect(),
        }
    }
}

impl Groove {
    /// The groove of the `notes` of a clip `length` ticks long; `bar`: ticks per bar. `None`
    /// without notes. Steps no note plays get the average of the same place in the other beats.
    pub fn of(notes: &[Note], length: i64, bar: i64, name: String) -> Option<Self> {
        let notes: Vec<&Note> = notes
            .iter()
            .filter(|n| (0..length).contains(&n.start.0))
            .collect();
        // The coarsest grid that keeps all notes apart: an eighth shuffle is one of eighths.
        let grids = [EIGHTH, SIXTEENTH, SIXTEENTH / 2];
        let step = grids.into_iter().find(|&s| fits(&notes, s));
        let step = step.unwrap_or(SIXTEENTH);
        let per_bar = (bar / step).max(1) as usize;
        let steps = (length.max(1) as u64).div_ceil(step as u64) as usize;
        let steps = steps.next_multiple_of(per_bar) as i64;
        // An early first beat at the clip's end belongs to its start.
        let step_of = |n: &Note| {
            let k = nearest(n.start.0, step);
            (k % steps, n.start.0 - k * step)
        };
        let last = notes.iter().map(|n| step_of(n).0).max()?;
        let count = (last as usize + 1).next_multiple_of(per_bar).min(MAX_STEPS);
        // Sum of lateness, sum of velocity, notes.
        let mut sums = vec![(0i64, 0.0f32, 0u16); count];
        for n in &notes {
            let (k, late) = step_of(n);
            if let Some(s) = sums.get_mut(k as usize) {
                *s = (s.0 + late, s.1 + f32::from(n.velocity), s.2 + 1);
            }
        }
        let played = || sums.iter().filter(|s| s.2 > 0);
        let average = |(late, vel, n): (i64, f32, u16)| {
            let n = f32::from(n.max(1));
            (late as f32 / n, vel / n)
        };
        let mean = played().map(|s| average(*s).1).sum::<f32>() / played().count().max(1) as f32;
        let mean = mean.max(1.0);
        let per_beat = (PPQ / step).max(1) as usize;
        let steps = sums.iter().enumerate().map(|(i, s)| {
            if s.2 > 0 {
                let (late, vel) = average(*s);
                return Step {
                    late: late.round() as i64,
                    level: vel / mean,
                };
            }
            let same = sums.iter().skip(i % per_beat).step_by(per_beat);
            let same: Vec<(f32, f32)> = same.filter(|s| s.2 > 0).map(|s| average(*s)).collect();
            if same.is_empty() {
                return Step {
                    late: 0,
                    level: 1.0,
                };
            }
            let n = same.len() as f32;
            Step {
                late: (same.iter().map(|s| s.0).sum::<f32>() / n).round() as i64,
                level: same.iter().map(|s| s.1).sum::<f32>() / n / mean,
            }
        });
        let steps = steps.collect();
        Some(Self { name, step, steps })
    }

    /// Step `k` counted from the clip's start. A groove shorter than a bar starts again
    /// with every bar.
    fn at(&self, k: i64, bar: i64) -> Step {
        let len = self.steps.len().max(1) as i64;
        let per_bar = (bar / self.step.max(1)).max(1);
        let turn = (len as u64).next_multiple_of(per_bar as u64) as i64;
        let i = k.rem_euclid(turn) % len;
        let on_grid = Step {
            late: 0,
            level: 1.0,
        };
        self.steps.get(i as usize).copied().unwrap_or(on_grid)
    }

    /// Gives the notes `idx` of a clip this groove. Every note goes to the nearest step;
    /// notes of one pitch closer together than the steps (rolls, triplets) keep their
    /// distances and only sway with the groove. The loudness of each pitch stays the same on
    /// average. Notes that touch the next one still do.
    pub fn apply(&self, notes: &[Note], idx: &[usize], bar: i64, amount: Amount) -> Vec<Note> {
        let step = self.step.max(1);
        let timing = f64::from(amount.timing.clamp(0.0, 1.0));
        let force = amount.velocity.clamp(0.0, 1.0);
        let chosen: Vec<(usize, Note)> = idx
            .iter()
            .filter_map(|&i| Some((i, *notes.get(i)?)))
            .collect();
        // Notes per step and pitch; velocity and level summed per pitch.
        let mut crowd: HashMap<(i64, u8), u32> = HashMap::new();
        let mut loud: HashMap<u8, (f32, f32)> = HashMap::new();
        for (_, n) in &chosen {
            let k = nearest(n.start.0, step);
            *crowd.entry((k, n.pitch)).or_default() += 1;
            let sum = loud.entry(n.pitch).or_default();
            sum.0 += f32::from(n.velocity);
            sum.1 += self.at(k, bar).level;
        }
        let moved = |n: &Note| {
            let s = n.start.0;
            let k = nearest(s, step);
            let target = if crowd.get(&(k, n.pitch)).is_some_and(|c| *c > 1) {
                let before = s.div_euclid(step);
                let part = s.rem_euclid(step) as f64 / step as f64;
                let (a, b) = (self.at(before, bar).late, self.at(before + 1, bar).late);
                s as f64 + a as f64 * (1.0 - part) + b as f64 * part
            } else {
                (k * step + self.at(k, bar).late) as f64
            };
            ((s as f64 + (target - s as f64) * timing).round() as i64).max(0)
        };
        let mut starts: HashMap<i64, i64> = HashMap::new();
        for (_, n) in &chosen {
            let to = moved(n);
            let first = starts.entry(n.start.0).or_insert(to);
            *first = to.min(*first);
        }
        let mut out = notes.to_vec();
        for (i, n) in &chosen {
            let start = moved(n);
            let end = n.start.0 + n.length.0;
            let end = starts.get(&end).copied().unwrap_or(start + n.length.0);
            let (vel, level) = loud.get(&n.pitch).copied().unwrap_or((1.0, 1.0));
            let wanted = vel / level.max(0.01) * self.at(nearest(n.start.0, step), bar).level;
            let old = f32::from(n.velocity);
            if let Some(o) = out.get_mut(*i) {
                o.start = Tick(start);
                o.length = Tick((end - start).max(MIN_NOTE.min(n.length.0)));
                o.velocity = (old + (wanted - old) * force).round().clamp(1.0, 127.0) as u8;
            }
        }
        keep_apart(notes, &mut out);
        out
    }
}

/// The step nearest to `tick`.
fn nearest(tick: i64, step: i64) -> i64 {
    (tick + step / 2).div_euclid(step)
}

/// Whether every note lies clearly at one step of `step` ticks and no step has notes that
/// are struck one after the other.
fn fits(notes: &[&Note], step: i64) -> bool {
    let mut first: HashMap<i64, i64> = HashMap::new();
    notes.iter().all(|n| {
        let k = nearest(n.start.0, step);
        let start = *first.entry(k).or_insert(n.start.0);
        (n.start.0 - k * step).abs() * 5 <= step * 2 && (n.start.0 - start).abs() <= PPQ / 24
    })
}

/// Ends notes of `new` where the next one of the same pitch begins, if they did not overlap
/// in `old`.
fn keep_apart(old: &[Note], new: &mut [Note]) {
    let mut order: Vec<usize> = (0..old.len().min(new.len())).collect();
    order.sort_by_key(|&i| old.get(i).map(|n| (n.channel, n.pitch, n.start)));
    for w in order.windows(2) {
        let &[a, b] = w else { continue };
        let (Some(x), Some(y), Some(next)) = (old.get(a), old.get(b), new.get(b).copied()) else {
            continue;
        };
        let same = (x.channel, x.pitch) == (y.channel, y.pitch);
        if !same || x.start.0 + x.length.0 > y.start.0 {
            continue;
        }
        if let Some(n) = new.get_mut(a) {
            let room = next.start.0 - n.start.0;
            if room > 0 {
                n.length = Tick(n.length.0.min(room));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAR: i64 = 4 * PPQ;

    fn note(start: i64, length: i64, pitch: u8, velocity: u8) -> Note {
        Note {
            pitch,
            velocity,
            start: Tick(start),
            length: Tick(length),
            channel: 0,
            lyric: Default::default(),
            bend: Default::default(),
            skip: 0,
            shade: Default::default(),
        }
    }

    fn ready(name: &str) -> Groove {
        READY.iter().find(|r| r.0 == name).unwrap().into()
    }

    fn all(g: &Groove, notes: &[Note], amount: Amount) -> Vec<Note> {
        let idx: Vec<usize> = (0..notes.len()).collect();
        g.apply(notes, &idx, BAR, amount)
    }

    fn starts(notes: &[Note]) -> Vec<i64> {
        notes.iter().map(|n| n.start.0).collect()
    }

    #[test]
    fn a_shuffle_delays_every_second_step_and_notes_still_touch() {
        let hats: Vec<Note> = (0..8).map(|i| note(i * 240, 240, 42, 100)).collect();
        let g = ready("Shuffle 1/16");
        let got = all(&g, &hats, Amount::default());
        assert_eq!(starts(&got), [0, 320, 480, 800, 960, 1280, 1440, 1760]);
        assert!(got
            .windows(2)
            .all(|w| w[0].start.0 + w[0].length.0 == w[1].start.0));
        assert_eq!((got[0].velocity, got[1].velocity), (112, 88));
        // Once more changes nothing.
        assert_eq!(all(&g, &got, Amount::default()), got);
        let half = Amount {
            timing: 0.5,
            velocity: 0.0,
        };
        let got = all(&g, &hats, half);
        assert_eq!((got[1].start.0, got[1].velocity), (280, 100));
    }

    #[test]
    fn rolls_stay_rolls_and_other_notes_are_left_alone() {
        let g = ready("Shuffle 1/16");
        let roll: Vec<Note> = (0..8).map(|i| note(i * 120, 120, 42, 100)).collect();
        let got = starts(&all(&g, &roll, Amount::default()));
        assert!(got.windows(2).all(|w| w[1] - w[0] >= 60), "{got:?}");
        assert_eq!((got[0], got[4]), (0, 480));
        let two = [note(240, 100, 42, 100), note(240, 100, 38, 100)];
        let got = g.apply(&two, &[1], BAR, Amount::default());
        assert_eq!(starts(&got), [240, 320]);
        assert_eq!(got[0], two[0]);
    }

    #[test]
    fn loud_and_soft_drums_keep_their_levels_on_average() {
        let mut beat: Vec<Note> = (0..16).map(|i| note(i * 240, 60, 42, 50)).collect();
        beat.push(note(0, 60, 36, 120));
        let got = all(&ready("House hats"), &beat, Amount::default());
        let hats: u32 = got[..16].iter().map(|n| u32::from(n.velocity)).sum();
        assert!((790..=810).contains(&hats), "{hats}");
        assert!(got[2].velocity > got[0].velocity);
        assert_eq!(got[16].velocity, 120);
    }

    #[test]
    fn a_clips_groove_makes_straight_notes_play_like_the_clip() {
        // Eighths with a shuffle, accents on the beats; the 4 is not played.
        let played: Vec<Note> = [0, 640, 960, 1600, 1920, 2560]
            .iter()
            .enumerate()
            .map(|(i, &t)| note(t, 100, 42, if i % 2 == 0 { 110 } else { 70 }))
            .collect();
        let g = Groove::of(&played, BAR, BAR, "Mine".into()).unwrap();
        assert_eq!((g.step, g.steps.len()), (480, 8));
        let straight: Vec<Note> = (0..16).map(|i| note(i * 480, 100, 60, 90)).collect();
        let got = all(&g, &straight, Amount::default());
        let bar = [0, 640, 960, 1600, 1920, 2560, 2880, 3520];
        assert_eq!(starts(&got[..8]), bar);
        assert_eq!(starts(&got[8..]), bar.map(|t| t + BAR));
        assert_eq!((got[0].velocity, got[1].velocity), (110, 70));
        assert!(Groove::of(&[], BAR, BAR, String::new()).is_none());
        // A first beat played early, at the end of the clip.
        let early = [note(960, 60, 42, 100), note(BAR - 40, 60, 42, 100)];
        let g = Groove::of(&early, BAR, BAR, String::new()).unwrap();
        assert_eq!((g.steps.len(), g.steps[0].late), (8, -40));
        // Sixteenths need the finer grid.
        let fine = [note(0, 60, 42, 100), note(255, 60, 42, 100)];
        assert_eq!(
            Groove::of(&fine, BAR, BAR, String::new()).unwrap().step,
            240
        );
    }

    #[test]
    fn short_grooves_begin_again_with_the_bar_and_broken_ones_do_nothing() {
        // 5/8: ten sixteenths, the groove has eight steps.
        let g = ready("Boom bap");
        let n = [note(2400 + 240, 60, 42, 100)];
        let amount = Amount::default();
        assert_eq!(starts(&g.apply(&n, &[0], 2400, amount)), [2400 + 286]);
        let broken = Groove {
            name: String::new(),
            step: 0,
            steps: Vec::new(),
        };
        assert_eq!(broken.apply(&n, &[0, 7], BAR, amount), n);
        for r in &READY {
            assert!(r.3.iter().all(|s| (0..r.2 / 2).contains(&s.0)), "{}", r.0);
        }
    }
}
