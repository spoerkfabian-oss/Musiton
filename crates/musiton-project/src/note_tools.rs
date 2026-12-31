//! The piano roll's drawing and shaping tools as pure functions: strokes over the grid
//! (paint and line), cutting notes into a rhythm, and stretching phrases.

use std::collections::BTreeMap;

use musiton_core::Tick;

use crate::lyrics::Syllable;
use crate::note_edit::MIN_NOTE;
use crate::Note;

/// Rhythms for [`chop`]: (name, lengths in grid steps, repeated).
pub const RHYTHMS: [(&str, &[i64]); 5] = [
    ("Even", &[1]),
    ("3+3+2", &[3, 3, 2]),
    ("2+1+1", &[2, 1, 1]),
    ("1+1+2", &[1, 1, 2]),
    ("3+1", &[3, 1]),
];

/// The grid a stroke is drawn on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cells {
    /// Where a cell starts (ticks in the clip); the others follow in both directions.
    pub origin: i64,
    /// Length of a cell.
    pub step: i64,
    /// Length of the clip: no cell starts outside it.
    pub clip_len: i64,
}

impl Cells {
    fn index(&self, tick: f64) -> i64 {
        ((tick - self.origin as f64) / self.step.max(1) as f64).floor() as i64
    }
}

/// Adds the straight stroke from one point (tick, key) to another to `stroke` (start of a
/// cell → key): every cell it passes gets the key it passes there, in place of an earlier
/// one, however fast the mouse was.
pub fn stroke_cells(
    stroke: &mut BTreeMap<i64, i32>,
    from: (f64, i32),
    to: (f64, i32),
    cells: Cells,
) {
    let step = cells.step.max(1);
    // Nothing of a stroke that goes on far outside the clip is worth walking through.
    let last = cells.index((cells.clip_len - 1) as f64);
    let first = cells.index(0.0);
    let (a, b) = (cells.index(from.0), cells.index(to.0));
    let (low, high) = (a.min(b).max(first), a.max(b).min(last));
    for i in low..=high {
        let key = if a == b {
            to.1
        } else {
            let way = (i - a) as f64 / (b - a) as f64;
            (f64::from(from.1) + f64::from(to.1 - from.1) * way).round() as i32
        };
        let start = cells.origin + i * step;
        if (0..cells.clip_len).contains(&start) {
            stroke.insert(start, key);
        }
    }
}

/// The times at which one key sounds, for quick questions.
#[derive(Default)]
struct Sounding {
    /// (Start, latest end of this and all earlier ones), by start.
    old: Vec<(i64, i64)>,
    new: Vec<(i64, i64)>,
}

impl Sounding {
    fn sort(&mut self) {
        self.old.sort_unstable();
        let mut latest = i64::MIN;
        for (_, end) in &mut self.old {
            latest = latest.max(*end);
            *end = latest;
        }
    }

    fn during(&self, start: i64, end: i64) -> bool {
        let before = self.old.partition_point(|(s, _)| *s < end);
        let old = before.checked_sub(1).and_then(|i| self.old.get(i));
        old.is_some_and(|(_, e)| *e > start) || self.new.iter().any(|(s, e)| *s < end && *e > start)
    }
}

/// Appends those of `new` that start inside the clip, cut at its end, unless the same key
/// sounds there already; returns their indices.
pub fn add_free(notes: &mut Vec<Note>, new: &[Note], clip_len: i64) -> Vec<usize> {
    let mut keys: Vec<Sounding> = (0..=u8::MAX).map(|_| Sounding::default()).collect();
    for n in notes.iter() {
        if let Some(k) = keys.get_mut(usize::from(n.pitch)) {
            k.old.push((n.start.0, n.start.0 + n.length.0));
        }
    }
    keys.iter_mut().for_each(Sounding::sort);
    let base = notes.len();
    for n in new {
        let start = n.start.0;
        let Some(key) = keys.get_mut(usize::from(n.pitch)) else {
            continue;
        };
        if !(0..clip_len).contains(&start) {
            continue;
        }
        let end = (start + n.length.0).min(clip_len).max(start + 1);
        if !key.during(start, end) {
            key.new.push((start, end));
            notes.push(Note {
                length: Tick(end - start),
                ..*n
            });
        }
    }
    (base..notes.len()).collect()
}

/// Cuts each selected note into pieces of `step` times the numbers in `rhythm`, from its
/// start on; the last piece ends where the note did. Returns the notes and the indices of
/// the selected ones and their pieces.
pub fn chop(notes: &[Note], idx: &[usize], step: i64, rhythm: &[i64]) -> (Vec<Note>, Vec<usize>) {
    let step = step.max(MIN_NOTE);
    let keep = notes.iter().enumerate().filter(|(i, _)| !idx.contains(i));
    let mut out: Vec<Note> = keep.map(|(_, n)| *n).collect();
    let base = out.len();
    for n in idx.iter().filter_map(|&i| notes.get(i)) {
        let end = n.start.0 + n.length.0;
        let mut at = n.start.0;
        let share = |t: i64| (t - n.start.0) as f32 / n.length.0.max(1) as f32;
        for part in rhythm.iter().cycle() {
            let mut next = at + part.max(&1) * step;
            // No crumb shorter than a note can be.
            if next > end - MIN_NOTE {
                next = end;
            }
            out.push(Note {
                start: Tick(at),
                length: Tick(next - at),
                // Sung once, not on every piece.
                lyric: if at == n.start.0 {
                    n.lyric
                } else {
                    Syllable::NONE
                },
                bend: n.bend.part(share(at), share(next)),
                ..*n
            });
            at = next;
            if at >= end {
                break;
            }
        }
    }
    let len = out.len();
    (out, (base..len).collect())
}

/// Stretches the selected notes from the start of the first one on, so that what was `old`
/// ticks long is `new` ticks long. Starts and ends move alike: notes that touch still do.
pub fn stretched(orig: &[Note], idx: &[usize], old: i64, new: i64) -> Vec<Note> {
    let mut out = orig.to_vec();
    let starts = idx.iter().filter_map(|&i| orig.get(i)).map(|n| n.start.0);
    let Some(first) = starts.min().filter(|_| old > 0 && new > 0) else {
        return out;
    };
    let at = |tick: i64| first + ((tick - first) as f64 * new as f64 / old as f64).round() as i64;
    for &i in idx {
        if let Some(n) = out.get_mut(i) {
            let (start, end) = (at(n.start.0), at(n.start.0 + n.length.0));
            n.start = Tick(start);
            n.length = Tick((end - start).max(MIN_NOTE));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(start: i64, len: i64, pitch: u8) -> Note {
        Note {
            pitch,
            velocity: 90,
            start: Tick(start),
            length: Tick(len),
            channel: 2,
            lyric: Default::default(),
            bend: Default::default(),
            skip: 0,
            shade: Default::default(),
        }
    }

    fn spans(notes: &[Note]) -> Vec<(i64, i64)> {
        notes.iter().map(|n| (n.start.0, n.length.0)).collect()
    }

    const GRID: Cells = Cells {
        origin: 0,
        step: 240,
        clip_len: 1_920,
    };

    fn stroke(from: (f64, i32), to: (f64, i32), cells: Cells) -> Vec<(i64, i32)> {
        let mut out = BTreeMap::new();
        stroke_cells(&mut out, from, to, cells);
        out.into_iter().collect()
    }

    #[test]
    fn a_fast_stroke_leaves_no_cell_out_in_either_direction() {
        let up = [(0, 60), (240, 61), (480, 62), (720, 63)];
        assert_eq!(stroke((10.0, 60), (730.0, 63), GRID), up);
        assert_eq!(stroke((730.0, 63), (10.0, 60), GRID), up);
        // Straight up: one note, where the mouse is.
        assert_eq!(stroke((10.0, 60), (100.0, 72), GRID), [(0, 72)]);
        // The clip ends after eight cells; far outside nothing happens.
        assert_eq!(stroke((1_700.0, 60), (9e9, 60), GRID), [(1_680, 60)]);
        assert!(stroke((1e9, 60), (2e9, 60), GRID).is_empty());
        // Triplets, and a grid that starts at the stroke.
        let triplets = Cells { step: 160, ..GRID };
        let starts: Vec<i64> = stroke((0.0, 60), (479.0, 60), triplets)
            .iter()
            .map(|c| c.0)
            .collect();
        assert_eq!(starts, [0, 160, 320]);
        let free = Cells {
            origin: 100,
            step: 500,
            clip_len: 1_300,
        };
        let starts: Vec<i64> = stroke((100.0, 60), (5_000.0, 60), free)
            .iter()
            .map(|c| c.0)
            .collect();
        assert_eq!(starts, [100, 600, 1_100]);
    }

    #[test]
    fn going_back_over_a_stroke_rewrites_it() {
        let mut out = BTreeMap::new();
        stroke_cells(&mut out, (0.0, 60), (500.0, 60), GRID);
        stroke_cells(&mut out, (500.0, 60), (250.0, 65), GRID);
        assert_eq!(
            out.into_iter().collect::<Vec<_>>(),
            [(0, 60), (240, 65), (480, 60)]
        );
    }

    #[test]
    fn new_notes_lie_beside_old_ones_but_not_on_the_same_key() {
        let mut notes = vec![n(0, 480, 60)];
        let new = [
            n(240, 240, 60),
            n(240, 240, 64),
            n(480, 240, 60),
            n(1_800, 240, 60),
            n(1_920, 240, 60),
        ];
        let added = add_free(&mut notes, &new, 1_920);
        assert_eq!(added, [1, 2, 3]);
        assert_eq!(spans(&notes[1..]), [(240, 240), (480, 240), (1_800, 120)]);
    }

    #[test]
    fn a_long_note_under_short_ones_still_takes_its_key() {
        // The long one starts first and ends last.
        let mut notes = vec![n(960, 10, 60), n(0, 1_900, 60), n(480, 10, 60)];
        assert!(add_free(&mut notes, &[n(1_200, 240, 60)], 1_920).is_empty());
        // New notes do not lie on each other either.
        let new = [n(0, 240, 61), n(120, 240, 61), n(240, 240, 61)];
        assert_eq!(add_free(&mut notes, &new, 1_920), [3, 4]);
    }

    #[test]
    fn notes_are_cut_into_a_rhythm_and_keep_their_end() {
        let notes = [n(100, 960, 60), n(0, 960, 64), n(480, 100, 67)];
        let (out, new) = chop(&notes, &[0, 2], 240, RHYTHMS[0].1);
        // The note that is not selected stays; the short one stays whole.
        assert_eq!(out[0], notes[1]);
        let even = [(100, 240), (340, 240), (580, 240), (820, 240), (480, 100)];
        assert_eq!(spans(&out[1..]), even);
        assert_eq!(new, [1, 2, 3, 4, 5]);
        assert!(out[1..5]
            .iter()
            .all(|x| (x.pitch, x.velocity, x.channel) == (60, 90, 2)));
        let cut = |len, rhythm: usize, step| {
            spans(&chop(&[n(0, len, 60)], &[0], step, RHYTHMS[rhythm].1).0)
        };
        assert_eq!(cut(1_920, 1, 240), [(0, 720), (720, 720), (1_440, 480)]);
        assert_eq!(cut(960, 2, 240), [(0, 480), (480, 240), (720, 240)]);
        assert_eq!(cut(960, 3, 240), [(0, 240), (240, 240), (480, 480)]);
        assert_eq!(cut(960, 4, 240), [(0, 720), (720, 240)]);
        // Triplets, and a remainder too short for a note of its own.
        assert_eq!(cut(480, 0, 160), [(0, 160), (160, 160), (320, 160)]);
        assert_eq!(cut(485, 0, 240), [(0, 240), (240, 245)]);
    }

    #[test]
    fn a_phrase_is_stretched_as_a_whole() {
        let notes = [n(240, 240, 60), n(480, 480, 62), n(5_000, 100, 64)];
        let sel = [0, 1];
        let triplets = stretched(&notes, &sel, 3, 2);
        assert_eq!(spans(&triplets), [(240, 160), (400, 320), (5_000, 100)]);
        let twice = stretched(&notes, &sel, 1, 2);
        assert_eq!(spans(&twice), [(240, 480), (720, 960), (5_000, 100)]);
        assert_eq!(stretched(&twice, &sel, 2, 1), notes);
        // Never shorter than a note can be, and nonsense changes nothing.
        assert!(stretched(&notes, &sel, 1_000, 1)
            .iter()
            .all(|x| x.length.0 >= MIN_NOTE));
        assert_eq!(stretched(&notes, &sel, 0, 5), notes);
        // Notes that touch still touch after an odd stretch.
        let odd = stretched(&notes, &sel, 7, 5);
        assert_eq!(odd[0].start.0 + odd[0].length.0, odd[1].start.0);
    }
}
