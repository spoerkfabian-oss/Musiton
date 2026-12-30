//! Pure note operations used by the piano roll.

use crate::Note;
use musiton_core::{Meter, Tick};

use crate::snap::Snap;

/// Shortest note the editor creates or resizes to.
pub const MIN_NOTE: i64 = 10;

/// Moves note starts towards the grid by `strength` (0 = unchanged, 1 = fully on grid).
pub fn quantize(notes: &mut [Note], idx: &[usize], snap: Snap, meter: &Meter, strength: f32) {
    let strength = f64::from(strength.clamp(0.0, 1.0));
    for &i in idx {
        if let Some(n) = notes.get_mut(i) {
            let target = snap.round(n.start.0 as f64, meter).0 as f64;
            let s = n.start.0 as f64;
            n.start = Tick((s + (target - s) * strength).round() as i64);
        }
    }
}

/// Transposes notes by `semitones` (clamped to 0..=127).
pub fn transpose(notes: &mut [Note], idx: &[usize], semitones: i32) {
    for &i in idx {
        if let Some(n) = notes.get_mut(i) {
            n.pitch = (i32::from(n.pitch) + semitones).clamp(0, 127) as u8;
        }
    }
}

/// Appends copies of the selected notes right after the selection; returns their indices.
pub fn duplicate(notes: &mut Vec<Note>, idx: &[usize]) -> Vec<usize> {
    let sel: Vec<Note> = idx.iter().filter_map(|&i| notes.get(i).copied()).collect();
    let (Some(first), Some(last)) = (
        sel.iter().map(|n| n.start.0).min(),
        sel.iter().map(|n| n.start.0 + n.length.0).max(),
    ) else {
        return Vec::new();
    };
    let span = last - first;
    let base = notes.len();
    notes.extend(sel.into_iter().map(|mut n| {
        n.start = Tick(n.start.0 + span);
        n
    }));
    (base..notes.len()).collect()
}

/// Order in which [`arpeggiate`] plays a chord's notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArpOrder {
    /// Lowest to highest, again and again.
    Up,
    /// Highest to lowest.
    Down,
    /// Up, then down without repeating the ends.
    UpDown,
}

/// Selected notes grouped by start tick (each group is a chord), lowest pitch first.
fn chords(notes: &[Note], idx: &[usize]) -> Vec<Vec<Note>> {
    let mut sel: Vec<Note> = idx.iter().filter_map(|&i| notes.get(i).copied()).collect();
    sel.sort_by_key(|n| (n.start.0, n.pitch));
    let mut out: Vec<Vec<Note>> = Vec::new();
    for n in sel {
        match out.last_mut() {
            Some(group) if group.first().is_some_and(|g| g.start == n.start) => group.push(n),
            _ => out.push(vec![n]),
        }
    }
    out
}

/// Notes left after removing the selection, plus the selection's chords.
fn split(notes: &[Note], idx: &[usize]) -> (Vec<Note>, Vec<Vec<Note>>) {
    let keep = notes
        .iter()
        .enumerate()
        .filter(|(i, _)| !idx.contains(i))
        .map(|(_, n)| *n)
        .collect();
    (keep, chords(notes, idx))
}

/// Turns each selected chord into a run of `step`-long notes through its pitches, as long
/// as the chord's longest note. Returns the new notes and the indices of the run's notes.
pub fn arpeggiate(
    notes: &[Note],
    idx: &[usize],
    step: i64,
    order: ArpOrder,
) -> (Vec<Note>, Vec<usize>) {
    let step = step.max(MIN_NOTE);
    let (mut out, groups) = split(notes, idx);
    let base = out.len();
    for chord in groups {
        let mut pitches: Vec<&Note> = chord.iter().collect();
        if order == ArpOrder::Down {
            pitches.reverse();
        }
        if order == ArpOrder::UpDown && pitches.len() > 2 {
            let back: Vec<&Note> = pitches[1..pitches.len() - 1]
                .iter()
                .rev()
                .copied()
                .collect();
            pitches.extend(back);
        }
        let (Some(first), Some(len)) = (chord.first(), chord.iter().map(|n| n.length.0).max())
        else {
            continue;
        };
        let start = first.start.0;
        // The chord's syllable is sung once, on the first note of the run.
        let sung = chord.iter().rev().map(|n| n.lyric).find(|l| !l.is_empty());
        let mut t = start;
        let mut k = 0;
        while t < start + len {
            if let Some(n) = pitches.get(k % pitches.len()) {
                out.push(Note {
                    start: Tick(t),
                    length: Tick(step.min(start + len - t).max(MIN_NOTE)),
                    lyric: sung.filter(|_| t == start).unwrap_or_default(),
                    bend: Default::default(),
                    ..**n
                });
            }
            t += step;
            k += 1;
        }
    }
    let len = out.len();
    (out, (base..len).collect())
}

/// Spreads each selected chord like a strum: every note starts `gap` ticks after the one
/// below it (from the lowest up) and keeps its end. Returns the notes and the new indices
/// of the strummed ones.
pub fn strum(notes: &[Note], idx: &[usize], gap: i64) -> (Vec<Note>, Vec<usize>) {
    let (mut out, groups) = split(notes, idx);
    let base = out.len();
    for chord in groups {
        for (k, n) in chord.iter().enumerate() {
            let shift = (gap * k as i64).min((n.length.0 - MIN_NOTE).max(0));
            out.push(Note {
                start: Tick(n.start.0 + shift),
                length: Tick(n.length.0 - shift),
                ..*n
            });
        }
    }
    let len = out.len();
    (out, (base..len).collect())
}

/// Appends `copied` so that the earliest of them starts at `at`; returns their indices.
pub fn paste(notes: &mut Vec<Note>, copied: &[Note], at: i64) -> Vec<usize> {
    let Some(first) = copied.iter().map(|n| n.start.0).min() else {
        return Vec::new();
    };
    let base = notes.len();
    notes.extend(copied.iter().map(|n| Note {
        start: Tick(n.start.0 - first + at.max(0)),
        ..*n
    }));
    (base..notes.len()).collect()
}

/// Moves notes by `dt` ticks (the first selected note's start snaps to the grid) and
/// `dp` semitones.
pub fn moved(
    orig: &[Note],
    idx: &[usize],
    dt: f64,
    dp: i32,
    snap: Snap,
    meter: &Meter,
) -> Vec<Note> {
    let mut out = orig.to_vec();
    let anchor = idx
        .iter()
        .filter_map(|&i| orig.get(i))
        .map(|n| n.start.0)
        .min()
        .unwrap_or(0);
    let shift = snap.round(anchor as f64 + dt, meter).0.max(0) - anchor;
    for &i in idx {
        if let Some(n) = out.get_mut(i) {
            n.start = Tick(n.start.0 + shift);
            n.pitch = (i32::from(n.pitch) + dp).clamp(0, 127) as u8;
        }
    }
    out
}

/// Changes note lengths by `dt` ticks; the end of the grabbed note snaps to the grid.
pub fn resized(
    orig: &[Note],
    idx: &[usize],
    grabbed: usize,
    dt: f64,
    snap: Snap,
    meter: &Meter,
) -> Vec<Note> {
    let mut out = orig.to_vec();
    let Some(g) = orig.get(grabbed) else {
        return out;
    };
    let end = g.start.0 + g.length.0;
    let change = snap.round(end as f64 + dt, meter).0 - end;
    for &i in idx {
        if let Some(n) = out.get_mut(i) {
            n.length = Tick((n.length.0 + change).max(MIN_NOTE));
        }
    }
    out
}

/// Indices of notes overlapping the tick range `t0..t1` and pitch range `p0..=p1`.
pub fn in_rect(notes: &[Note], t0: i64, t1: i64, p0: u8, p1: u8) -> Vec<usize> {
    notes
        .iter()
        .enumerate()
        .filter(|(_, n)| {
            n.start.0 < t1 && n.start.0 + n.length.0 > t0 && (p0..=p1).contains(&n.pitch)
        })
        .map(|(i, _)| i)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(start: i64, len: i64, pitch: u8) -> Note {
        Note {
            pitch,
            velocity: 100,
            start: Tick(start),
            length: Tick(len),
            channel: 0,
            lyric: Default::default(),
            bend: Default::default(),
            skip: 0,
            shade: Default::default(),
        }
    }

    const Q: Snap = Snap::Note {
        n: 4,
        triplet: false,
    };

    #[test]
    fn arpeggio_runs_through_the_chord() {
        let notes = vec![
            n(0, 960, 67),
            n(0, 960, 60),
            n(0, 960, 64),
            n(2000, 100, 40),
        ];
        let (out, idx) = arpeggiate(&notes, &[0, 1, 2], 240, ArpOrder::Up);
        assert_eq!(out[0], n(2000, 100, 40));
        let run: Vec<u8> = idx.iter().map(|&i| out[i].pitch).collect();
        assert_eq!(run, vec![60, 64, 67, 60]);
        assert_eq!(out[idx[3]], n(720, 240, 60));
        let (out, idx) = arpeggiate(&notes, &[0, 1, 2], 240, ArpOrder::UpDown);
        let run: Vec<u8> = idx.iter().map(|&i| out[i].pitch).collect();
        assert_eq!(run, vec![60, 64, 67, 64]);
        let (out, idx) = arpeggiate(&notes, &[0, 1, 2], 240, ArpOrder::Down);
        assert_eq!(out[idx[0]].pitch, 67);
    }

    #[test]
    fn strum_delays_each_higher_note_and_keeps_the_end() {
        let notes = vec![n(0, 960, 67), n(0, 960, 60), n(0, 960, 64)];
        let (out, idx) = strum(&notes, &[0, 1, 2], 30);
        assert_eq!(idx, vec![0, 1, 2]);
        assert_eq!(out, vec![n(0, 960, 60), n(30, 930, 64), n(60, 900, 67)]);
    }

    #[test]
    fn paste_puts_the_first_note_at_the_position() {
        let mut notes = vec![n(0, 240, 60)];
        let copied = [n(960, 240, 64), n(1200, 480, 67)];
        let idx = paste(&mut notes, &copied, 3840);
        assert_eq!(idx, vec![1, 2]);
        assert_eq!(notes[1], n(3840, 240, 64));
        assert_eq!(notes[2], n(4080, 480, 67));
        assert!(paste(&mut notes, &[], 0).is_empty());
    }

    #[test]
    fn quantize_with_strength() {
        let s = &Meter::default();
        let mut v = vec![n(1000, 100, 60), n(1900, 100, 62)];
        quantize(&mut v, &[0, 1], Q, s, 1.0);
        assert_eq!((v[0].start, v[1].start), (Tick(960), Tick(1920)));
        let mut v = vec![n(1000, 100, 60)];
        quantize(&mut v, &[0], Q, s, 0.5);
        assert_eq!(v[0].start, Tick(980));
    }

    #[test]
    fn transpose_clamps() {
        let mut v = vec![n(0, 1, 120), n(0, 1, 3)];
        transpose(&mut v, &[0, 1], 12);
        assert_eq!((v[0].pitch, v[1].pitch), (127, 15));
        transpose(&mut v, &[1], -40);
        assert_eq!(v[1].pitch, 0);
    }

    #[test]
    fn duplicate_places_copy_after_selection() {
        let mut v = vec![n(0, 480, 60), n(480, 480, 62), n(5000, 10, 70)];
        let new = duplicate(&mut v, &[0, 1]);
        assert_eq!(new, vec![3, 4]);
        assert_eq!((v[3].start, v[4].start), (Tick(960), Tick(1440)));
    }

    #[test]
    fn move_and_resize_snap() {
        let s = &Meter::default();
        let v = vec![n(960, 480, 60), n(1440, 480, 64)];
        let m = moved(&v, &[0, 1], 500.0, 2, Q, s);
        assert_eq!(
            (m[0].start, m[1].start, m[0].pitch),
            (Tick(1920), Tick(2400), 62)
        );
        let r = resized(&v, &[0, 1], 0, 300.0, Q, s);
        assert_eq!((r[0].length, r[1].length), (Tick(960), Tick(960)));
        let r = resized(&v, &[0], 0, -5000.0, Snap::Off, s);
        assert_eq!(r[0].length, Tick(MIN_NOTE));
    }

    #[test]
    fn rectangle_selection() {
        let v = vec![n(0, 100, 60), n(200, 100, 62), n(200, 100, 80)];
        assert_eq!(in_rect(&v, 50, 250, 55, 65), vec![0, 1]);
    }
}
