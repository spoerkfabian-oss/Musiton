//! Looper pads: short MIDI loops, each for one track, that a person starts and stops
//! live. What the pads play can become clips in the song.

use musiton_core::ids::{ClipId, TrackId};
use musiton_core::Tick;
use serde::{Deserialize, Serialize};

use crate::model::{MidiClip, Note};

/// Pads per row.
pub const PAD_COLUMNS: usize = 4;
/// Pads an empty song shows.
const FEWEST: usize = 16;

/// How many pads to show for `pads`: whole rows, and always an empty one below the last
/// pad in use, so there is room for as many as wanted.
pub fn pads_shown(pads: &[Option<Pad>]) -> usize {
    let used = pads.iter().rposition(Option::is_some).map_or(0, |i| i + 1);
    ((used.div_ceil(PAD_COLUMNS) + 1) * PAD_COLUMNS).max(FEWEST)
}

/// `pads` with pad `i` replaced (longer if needed).
pub fn with_pad(pads: &[Option<Pad>], i: usize, pad: Option<Pad>) -> Vec<Option<Pad>> {
    let mut out = pads.to_vec();
    out.resize(out.len().max(i + 1), None);
    out[i] = pad;
    out
}

/// One pad: a loop of notes for a track.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pad {
    /// Name shown on the pad.
    pub name: String,
    /// The instrument track it plays.
    pub track: TrackId,
    /// Loop length.
    pub length: Tick,
    /// Notes (start relative to the loop start).
    pub notes: Vec<Note>,
}

impl Pad {
    /// The notes of the loop repeated from `anchor` (where a loop starts), those that
    /// start in `from..end` (absolute ticks): each with its absolute start, cut at `end`.
    pub fn notes_between(&self, anchor: i64, from: i64, end: i64) -> Vec<(i64, Note)> {
        let len = self.length.0.max(1);
        let mut out = Vec::new();
        let mut at = anchor + (from - anchor).div_euclid(len) * len;
        while at < end {
            for n in self.notes.iter().filter(|n| n.start.0 < len) {
                let s = at + n.start.0;
                if s < from || s >= end {
                    continue;
                }
                let mut n = *n;
                n.cut(Tick((end - s).max(1)));
                n.length = n.length.max(Tick(1));
                out.push((s, n));
            }
            at += len;
        }
        out.sort_by_key(|(s, n)| (*s, n.pitch));
        out
    }

    /// A clip with what the pad played from `from` to `end`, its loops starting at
    /// `anchor`.
    pub fn to_clip(&self, id: ClipId, anchor: i64, from: i64, end: i64) -> MidiClip {
        MidiClip {
            id,
            start: Tick(from),
            length: Tick(end - from),
            notes: self
                .notes_between(anchor, from, end)
                .into_iter()
                .map(|(s, mut n)| {
                    n.start = Tick(s - from);
                    n
                })
                .collect(),
            cc: Vec::new(),
            link: None,
            accompany: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(start: i64, length: i64) -> Note {
        Note {
            pitch: 60,
            velocity: 100,
            start: Tick(start),
            length: Tick(length),
            channel: 0,
            lyric: Default::default(),
            bend: Default::default(),
            skip: 0,
            shade: Default::default(),
        }
    }

    #[test]
    fn there_is_always_an_empty_row_of_pads() {
        assert_eq!(pads_shown(&[]), 16);
        let pad = Pad {
            name: "A".into(),
            track: TrackId(1),
            length: Tick(960),
            notes: Vec::new(),
        };
        let pads = with_pad(&[], 12, Some(pad.clone()));
        assert_eq!((pads.len(), pads_shown(&pads)), (13, 20));
        let pads = with_pad(&pads, 17, Some(pad));
        assert_eq!((pads.len(), pads_shown(&pads)), (18, 24));
        // Emptying the last one takes its row away again.
        assert_eq!(pads_shown(&with_pad(&pads, 17, None)), 20);
    }

    #[test]
    fn a_stopped_pad_cuts_the_curve_of_a_note() {
        use musiton_core::bend::Shape;
        let mut falling = note(0, 960);
        falling.bend = Shape::Fall.on(falling.bend, 2.0);
        assert!(falling.bend.curve(1.0) < -1.0);
        let pad = Pad {
            name: "A".into(),
            track: TrackId(1),
            length: Tick(960),
            notes: vec![falling],
        };
        let cut = pad.notes_between(0, 0, 240)[0].1;
        assert_eq!(cut.length, Tick(240));
        assert_eq!(cut.bend.curve(1.0), 0.0, "stopped before it falls");
    }

    #[test]
    fn a_loop_repeats_and_is_cut_at_the_end() {
        let pad = Pad {
            name: "A".into(),
            track: TrackId(1),
            length: Tick(960),
            notes: vec![note(0, 480), note(720, 480)],
        };
        let notes = pad.notes_between(1920, 1920, 1920 + 960 + 700);
        let starts: Vec<i64> = notes.iter().map(|(s, _)| *s).collect();
        assert_eq!(starts, vec![1920, 2640, 2880]);
        // The note at 720 rings past the loop into the next one, as in the loop itself.
        assert_eq!(notes[1].1.length, Tick(480));
        let clip = pad.to_clip(ClipId(5), 1920, 1920, 1920 + 960 + 240);
        assert_eq!(clip.length, Tick(1200));
        assert_eq!(clip.notes.len(), 3);
        assert_eq!(clip.notes[2].start, Tick(960));
        assert_eq!(clip.notes[2].length, Tick(240), "cut at the clip end");
        // Starting mid-loop keeps the loop's timing: from 2400 the next note is at 2640.
        let late = pad.notes_between(1920, 2400, 2880);
        assert_eq!(late.iter().map(|(s, _)| *s).collect::<Vec<_>>(), vec![2640]);
        let earlier = pad.notes_between(1920, 0, 960);
        assert_eq!(
            earlier.iter().map(|(s, _)| *s).collect::<Vec<_>>(),
            vec![0, 720]
        );
    }
}
