//! Looper pads while the song plays: which pads run, when they start and stop (on the
//! next bar), recording a pad from live MIDI, the notes the running pads add to their
//! tracks, and turning what they played into clips when the transport stops.

use std::collections::HashMap;

use musiton_core::ids::{ClipId, TrackId};
use musiton_core::{Meter, Tick};
use musiton_engine::nodes::{MidiNote, RecMidi};
use musiton_project::{Clip, Edit, Note, Pad, Project};
use musiton_ui::pads::PadState;

/// Loops queued ahead of the playhead.
const LOOPS_AHEAD: i64 = 4;
/// Notes played up to this much before a recording starts still count (1/32 note).
const EARLY: i64 = musiton_core::PPQ / 8;

/// A pad that runs (or waits for its start).
#[derive(Debug, Clone, PartialEq)]
struct Play {
    pad: usize,
    track: TrackId,
    /// Where one of its loops starts (keeps the timing when the song jumps back).
    anchor: i64,
    /// Where it starts sounding.
    start: i64,
    stop: Option<i64>,
}

/// A pad recording live MIDI.
#[derive(Debug, Clone, PartialEq)]
pub struct Capture {
    /// The pad it fills.
    pub pad: usize,
    /// The track whose live input it records.
    pub track: TrackId,
    /// Recording window (ticks).
    pub start: i64,
    /// End of the window.
    pub end: i64,
    /// What was played so far.
    pub events: Vec<RecMidi>,
}

/// What the launcher asks the app to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// Start the transport.
    Play,
    /// Apply this edit (a recorded pad, or what the pads played as clips).
    Edit(Box<Edit>),
}

/// What the running pads play: notes per track, and the ranges where a pad replaces
/// the track's own clips.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PadNotes {
    /// Notes added to each track.
    pub notes: HashMap<TrackId, Vec<MidiNote>>,
    /// Ranges (ticks, end exclusive) where a pad plays instead of the track's clips.
    pub covers: HashMap<TrackId, Vec<(i64, i64)>>,
}

impl PadNotes {
    /// Whether a clip note of `track` starting at `tick` is replaced by a pad.
    pub fn covered(&self, track: TrackId, tick: i64) -> bool {
        self.covers
            .get(&track)
            .is_some_and(|r| r.iter().any(|(a, b)| (*a..*b).contains(&tick)))
    }
}

/// The running state of the pads (not saved with the song).
#[derive(Debug, Default)]
pub struct Launcher {
    plays: Vec<Play>,
    /// Finished runs, oldest first: (pad as it was, anchor, start, end).
    played: Vec<(Pad, i64, i64, i64)>,
    capture: Option<Capture>,
    /// Write what the pads played into the song when the transport stops.
    pub write_to_song: bool,
    /// Bars a pad recording lasts.
    pub record_bars: u32,
    last: Option<f64>,
}

fn bar_floor(tick: f64, meter: &Meter) -> i64 {
    meter.bar_start(Tick(tick.floor() as i64)).0
}

fn bar_ceil(tick: f64, meter: &Meter) -> i64 {
    meter.bar_ceil(Tick(tick.ceil() as i64)).0
}

impl Launcher {
    /// A launcher that writes to the song and records 2 bars.
    pub fn new() -> Self {
        Self {
            write_to_song: true,
            record_bars: 2,
            ..Self::default()
        }
    }

    /// Adds live MIDI from `track`'s tap; returns false when no recording wants it.
    pub fn take_event(&mut self, track: TrackId, ev: RecMidi) -> bool {
        match &mut self.capture {
            Some(c) if c.track == track => {
                c.events.push(ev);
                true
            }
            _ => false,
        }
    }

    /// What each pad shows at song position `now`.
    pub fn states(&self, project: &Project, now: f64) -> Vec<PadState> {
        (0..musiton_project::pads_shown(&project.pads))
            .map(|i| {
                if let Some(c) = self.capture.as_ref().filter(|c| c.pad == i) {
                    let span = (c.end - c.start).max(1) as f64;
                    return if now < c.start as f64 {
                        PadState::Armed
                    } else {
                        PadState::Recording(((now - c.start as f64) / span) as f32)
                    };
                }
                let Some(pad) = project.pads.get(i).and_then(Option::as_ref) else {
                    return PadState::Empty;
                };
                match self.plays.iter().find(|p| p.pad == i) {
                    Some(p) if now < p.start as f64 => PadState::Queued,
                    Some(p) => {
                        let len = pad.length.0.max(1) as f64;
                        let progress = ((now - p.anchor as f64) / len).rem_euclid(1.0) as f32;
                        if p.stop.is_some() {
                            PadState::Stopping(progress)
                        } else {
                            PadState::Playing(progress)
                        }
                    }
                    None => PadState::Idle,
                }
            })
            .collect()
    }

    /// The pad was clicked at song position `now`: a running pad stops at the next bar,
    /// a resting one starts there (stopping the other pad of its track). While the song
    /// is stopped the pad starts at the current bar and the song starts.
    pub fn press(&mut self, project: &Project, i: usize, now: f64, playing: bool) -> Vec<Request> {
        let meter = project.meter();
        if let Some(p) = self.plays.iter_mut().find(|p| p.pad == i) {
            if playing && now >= p.start as f64 {
                p.stop = Some(bar_ceil(now, &meter));
            } else {
                self.plays.retain(|p| p.pad != i);
            }
            return Vec::new();
        }
        let Some(pad) = project.pads.get(i).and_then(Option::as_ref) else {
            return Vec::new();
        };
        let start = if playing {
            bar_ceil(now, &meter)
        } else {
            bar_floor(now, &meter)
        };
        self.launch(i, pad.track, start, start);
        if playing {
            Vec::new()
        } else {
            vec![Request::Play]
        }
    }

    fn launch(&mut self, pad: usize, track: TrackId, anchor: i64, start: i64) {
        // One pad per track: the one already there ends where the new one begins; one
        // that was only waiting is dropped.
        self.plays.retain(|p| p.track != track || p.start < start);
        for p in self.plays.iter_mut().filter(|p| p.track == track) {
            p.stop = Some(p.stop.map_or(start, |s| s.min(start)));
        }
        self.plays.push(Play {
            pad,
            track,
            anchor,
            start,
            stop: None,
        });
    }

    /// Stops every pad at the next bar.
    pub fn stop_all(&mut self, project: &Project, now: f64, playing: bool) {
        if !playing {
            self.plays.clear();
            return;
        }
        let at = bar_ceil(now, &project.meter());
        self.plays.retain(|p| (p.start as f64) <= now);
        for p in &mut self.plays {
            p.stop = Some(p.stop.map_or(at, |s| s.min(at)));
        }
    }

    /// Records live MIDI of `track` into pad `i` for [`Launcher::record_bars`] bars from
    /// the next bar (from the current bar while stopped; the song then starts).
    pub fn record(
        &mut self,
        project: &Project,
        i: usize,
        track: TrackId,
        now: f64,
        playing: bool,
    ) -> Vec<Request> {
        let meter = project.meter();
        let start = if playing {
            bar_ceil(now, &meter)
        } else {
            bar_floor(now, &meter)
        };
        self.plays.retain(|p| p.pad != i);
        self.capture = Some(Capture {
            pad: i,
            track,
            start,
            end: meter
                .bar_tick(meter.bar_index(Tick(start)) + i64::from(self.record_bars.max(1)))
                .0,
            events: Vec::new(),
        });
        if playing {
            Vec::new()
        } else {
            vec![Request::Play]
        }
    }

    /// Stops pad `i` at once (it was emptied).
    pub fn forget(&mut self, i: usize) {
        self.plays.retain(|p| p.pad != i);
    }

    /// Cancels a recording.
    pub fn cancel_record(&mut self) {
        self.capture = None;
    }

    /// Follows the transport, once per frame. `to_tick` turns a tap position (samples)
    /// into a song position.
    pub fn update(
        &mut self,
        project: &Project,
        now: f64,
        playing: bool,
        to_tick: &dyn Fn(u64) -> Tick,
    ) -> Vec<Request> {
        let mut out = Vec::new();
        // `last` is set only while the song plays.
        let last = if playing {
            self.last.replace(now)
        } else {
            self.last.take()
        };
        let meter = project.meter();
        if let Some(c) = self.capture.take() {
            if playing && now >= c.end as f64 {
                // A finished recording becomes the pad and plays on at once.
                if let Some(pad) = pad_from(project, &c, to_tick) {
                    let pads = musiton_project::with_pad(&project.pads, c.pad, Some(pad));
                    out.push(Request::Edit(Box::new(Edit::SetPads(pads))));
                    self.launch(c.pad, c.track, c.end, c.end);
                }
            } else if playing || last.is_none() {
                // Still recording, or waiting for the song to start.
                self.capture = Some(c);
            }
        }
        if !playing {
            if let Some(last) = last {
                // The song stopped: the runs end at the next bar.
                self.finish_all(project, bar_ceil(last, &meter));
                out.extend(self.take_clips(project).map(|e| Request::Edit(Box::new(e))));
            }
            return out;
        }
        // Jumped back (loop or locate): the runs so far end there and go on from the bar
        // of the new position, in time with their loops.
        if let Some(last) = last.filter(|l| now + 1.0 < *l) {
            let restart = bar_floor(now, &meter);
            let running: Vec<Play> = self.plays.clone();
            self.finish_all(project, bar_ceil(last, &meter));
            for p in running.into_iter().filter(|p| p.stop.is_none()) {
                self.launch(p.pad, p.track, p.anchor, restart);
            }
        }
        // Runs that reached their stop are finished.
        let done: Vec<Play> = self
            .plays
            .iter()
            .filter(|p| p.stop.is_some_and(|s| now >= s as f64))
            .cloned()
            .collect();
        for p in done {
            self.finish(project, &p, p.stop.unwrap_or(p.start));
            self.plays.retain(|x| x != &p);
        }
        out
    }

    fn finish(&mut self, project: &Project, p: &Play, end: i64) {
        let end = p.stop.map_or(end, |s| s.min(end));
        if end > p.start {
            if let Some(pad) = project.pads.get(p.pad).and_then(Option::as_ref) {
                self.played.push((pad.clone(), p.anchor, p.start, end));
            }
        }
    }

    fn finish_all(&mut self, project: &Project, end: i64) {
        for p in std::mem::take(&mut self.plays) {
            self.finish(project, &p, end);
        }
    }

    /// The edit that writes what the pads played as clips (one undo step), if the
    /// launcher writes to the song and anything was played. A later run over the same
    /// bars of a track replaces the earlier one there.
    fn take_clips(&mut self, project: &Project) -> Option<Edit> {
        let played = std::mem::take(&mut self.played);
        if !self.write_to_song {
            return None;
        }
        // Per track: (pad, anchor, start, end), later runs cutting earlier ones.
        let mut runs: HashMap<TrackId, Vec<(Pad, i64, i64, i64)>> = HashMap::new();
        for (pad, anchor, start, end) in played {
            let list = runs.entry(pad.track).or_default();
            let mut kept = Vec::new();
            for (q, qa, s, e) in list.drain(..) {
                if s < start {
                    kept.push((q.clone(), qa, s, e.min(start)));
                }
                if e > end {
                    kept.push((q, qa, s.max(end), e));
                }
            }
            kept.push((pad, anchor, start, end));
            *list = kept;
        }
        let mut next = project.next_id;
        let mut edits = Vec::new();
        let mut tracks: Vec<TrackId> = runs.keys().copied().collect();
        tracks.sort();
        for track in tracks {
            if project.track(track).is_none() {
                continue;
            }
            let mut list = runs.remove(&track).unwrap_or_default();
            list.sort_by_key(|r| r.2);
            // The pads played instead of the track's clips: their notes there go.
            if let Some(t) = project.track(track) {
                for c in &t.clips {
                    let Clip::Midi(m) = c else { continue };
                    let mut kept = m.clone();
                    kept.notes.retain(|n| {
                        // (Notes behind the clip's end are not heard here.)
                        let at = m.start.0 + n.start.0;
                        n.start >= m.length || !list.iter().any(|r| (r.2..r.3).contains(&at))
                    });
                    if kept.notes.len() != m.notes.len() {
                        // This place differs from its linked copies now.
                        kept.link = None;
                        edits.push(Edit::ReplaceClip {
                            track,
                            clip: Clip::Midi(kept),
                        });
                    }
                }
            }
            for (pad, anchor, start, end) in list {
                edits.push(Edit::AddClip {
                    track,
                    clip: Some(Clip::Midi(pad.to_clip(ClipId(next), anchor, start, end))),
                });
                next += 1;
            }
        }
        (!edits.is_empty()).then_some(Edit::Batch(edits))
    }

    /// What the running pads play, up to a few loops ahead of `now`; while a pad runs
    /// it replaces its track's clips. With the song's loop on, a pad that runs past the
    /// loop end also plays from the loop start, so it sounds right when the song jumps
    /// back.
    pub fn notes(&self, project: &Project, now: f64) -> PadNotes {
        let mut out = PadNotes::default();
        let looping = project
            .loop_range
            .filter(|(a, b)| project.loop_enabled && b.0 > a.0);
        for p in &self.plays {
            let Some(pad) = project.pads.get(p.pad).and_then(Option::as_ref) else {
                continue;
            };
            let len = pad.length.0.max(1);
            let done = (now as i64 - p.anchor).max(0) / len;
            let ahead = p.anchor + len * (done + LOOPS_AHEAD);
            let end = p.stop.map_or(ahead, |s| s.min(ahead));
            let mut notes = pad.notes_between(p.anchor, p.start, end);
            let covers = out.covers.entry(p.track).or_default();
            covers.push((p.start, p.stop.unwrap_or(i64::MAX)));
            if let Some((ls, le)) = looping {
                if p.start > ls.0 && p.start < le.0 && p.stop.is_none() {
                    notes.extend(pad.notes_between(p.anchor, ls.0, p.start));
                    covers.push((ls.0, p.start));
                }
            }
            out.notes
                .entry(p.track)
                .or_default()
                .extend(notes.into_iter().map(|(s, n)| MidiNote {
                    start: Tick(s),
                    end: Tick(s + n.length.0),
                    key: n.pitch.min(127),
                    vel: f32::from(n.velocity.min(127)) / 127.0,
                    ch: n.channel.min(15),
                    bend: n.bend,
                    skip: n.skip.min(100),
                    shade: n.shade.clamped(),
                }));
        }
        out
    }
}

/// The pad recorded by `c`: notes played in its window (up to a 1/32 early), relative
/// to its start; `None` when nothing was played.
fn pad_from(project: &Project, c: &Capture, to_tick: &dyn Fn(u64) -> Tick) -> Option<Pad> {
    let len = c.end - c.start;
    let notes: Vec<Note> = crate::midi_record::notes_of(&c.events, to_tick, Tick(c.end))
        .into_iter()
        .filter(|n| n.0 .0 >= c.start - EARLY && n.0 .0 < c.end - EARLY)
        .map(|(s, e, pitch, velocity, channel)| {
            let start = (s.0 - c.start).max(0);
            Note {
                pitch,
                velocity,
                start: Tick(start),
                length: Tick((e.0 - s.0).clamp(1, len)),
                channel,
                lyric: Default::default(),
                bend: Default::default(),
                skip: 0,
                shade: Default::default(),
            }
        })
        .collect();
    if notes.is_empty() {
        return None;
    }
    let name = project
        .track(c.track)
        .map_or_else(|| format!("Pad {}", c.pad + 1), |t| t.name.clone());
    Some(Pad {
        name,
        track: c.track,
        length: Tick(len),
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_core::TempoMap;
    use musiton_engine::node::EventKind;
    use musiton_project::{Track, TrackKind};

    const BAR: i64 = musiton_core::PPQ * 4;

    fn project() -> Project {
        let mut p = Project {
            tempo: TempoMap::constant(120.0),
            next_id: 100,
            ..Project::default()
        };
        p.tracks.push(Track {
            id: TrackId(1),
            kind: TrackKind::Instrument,
            name: "Bass".into(),
            ..Track::default()
        });
        let note = |start: i64| Note {
            pitch: 40,
            velocity: 100,
            start: Tick(start),
            length: Tick(240),
            channel: 0,
            lyric: Default::default(),
            bend: Default::default(),
            skip: 0,
            shade: Default::default(),
        };
        p.pads = vec![None; 16];
        p.pads[0] = Some(Pad {
            name: "Groove".into(),
            track: TrackId(1),
            length: Tick(BAR),
            notes: vec![note(0), note(BAR / 2)],
        });
        p.pads[1] = Some(Pad {
            name: "Fill".into(),
            track: TrackId(1),
            length: Tick(BAR),
            notes: vec![note(0)],
        });
        p
    }

    fn ticks(_: u64) -> Tick {
        Tick(0)
    }

    fn starts(l: &Launcher, p: &Project, now: f64) -> Vec<i64> {
        l.notes(p, now)
            .notes
            .get(&TrackId(1))
            .map(|n| n.iter().map(|n| n.start.0).collect())
            .unwrap_or_default()
    }

    #[test]
    fn pads_start_and_stop_on_the_next_bar_and_become_clips() {
        let p = project();
        let mut l = Launcher::new();
        l.update(&p, 100.0, true, &ticks);
        assert!(l.press(&p, 0, 100.0, true).is_empty());
        assert_eq!(l.states(&p, 100.0)[0], PadState::Queued);
        // Starts at bar 2 and is queued a few loops ahead.
        let s = starts(&l, &p, 100.0);
        assert_eq!(&s[..3], &[BAR, BAR + BAR / 2, 2 * BAR]);
        assert_eq!(s.len(), 2 * LOOPS_AHEAD as usize);
        l.update(&p, (BAR + 10) as f64, true, &ticks);
        assert!(matches!(
            l.states(&p, (BAR + 10) as f64)[0],
            PadState::Playing(_)
        ));
        // The other pad of the same track takes over at the next bar.
        l.press(&p, 1, (BAR + 500) as f64, true);
        let s = starts(&l, &p, (BAR + 500) as f64);
        assert_eq!(&s[..3], &[BAR, BAR + BAR / 2, 2 * BAR]);
        assert_eq!(
            s.iter().filter(|&&x| x == 2 * BAR).count(),
            1,
            "no doubled note"
        );
        l.update(&p, (2 * BAR + 10) as f64, true, &ticks);
        assert_eq!(l.states(&p, (2 * BAR + 10) as f64)[0], PadState::Idle);
        // Stopping the song writes both runs as clips, one undo step.
        let out = l.update(&p, (2 * BAR + 700) as f64, false, &ticks);
        let [Request::Edit(edit)] = out.as_slice() else {
            panic!("{out:?}");
        };
        let Edit::Batch(edits) = edit.as_ref() else {
            panic!("{out:?}");
        };
        let clips: Vec<(i64, i64, usize)> = edits
            .iter()
            .filter_map(|e| match e {
                Edit::AddClip {
                    clip: Some(Clip::Midi(m)),
                    ..
                } => Some((m.start.0, m.length.0, m.notes.len())),
                _ => None,
            })
            .collect();
        assert_eq!(clips, vec![(BAR, BAR, 2), (2 * BAR, BAR, 1)]);
        assert_eq!(l.notes(&p, 0.0), PadNotes::default());
    }

    #[test]
    fn pads_keep_playing_when_the_song_loops() {
        let mut p = project();
        p.loop_enabled = true;
        p.loop_range = Some((Tick(0), Tick(4 * BAR)));
        let mut l = Launcher::new();
        l.write_to_song = false;
        l.update(&p, (BAR + 10) as f64, true, &ticks);
        l.press(&p, 1, (BAR + 10) as f64, true);
        // Its notes from the loop start are there before the jump.
        let s = starts(&l, &p, (BAR + 10) as f64);
        assert!(s.contains(&0) && s.contains(&(3 * BAR)));
        l.update(&p, (4 * BAR - 30) as f64, true, &ticks);
        l.update(&p, 20.0, true, &ticks);
        assert!(matches!(l.states(&p, 20.0)[1], PadState::Playing(_)));
        assert_eq!(starts(&l, &p, 20.0)[0], 0);
        // Stopping without "write to song" writes nothing.
        assert!(l.update(&p, 30.0, false, &ticks).is_empty());
    }

    #[test]
    fn a_recording_becomes_the_pad_and_plays_on() {
        let p = project();
        let mut l = Launcher::new();
        l.record_bars = 1;
        l.update(&p, 100.0, true, &ticks);
        assert!(l.record(&p, 2, TrackId(1), 100.0, true).is_empty());
        assert_eq!(l.states(&p, 100.0)[2], PadState::Armed);
        // Tap positions are ticks here; one note slightly early, one in the bar.
        let to_tick = |pos: u64| Tick(pos as i64);
        let on = |pos: i64, key| RecMidi {
            pos: pos as u64,
            clock: pos as u64,
            playing: true,
            recorded: false,
            kind: EventKind::NoteOn {
                ch: 0,
                key,
                vel: 0.8,
            },
        };
        let off = |pos: i64, key| RecMidi {
            pos: pos as u64,
            clock: pos as u64,
            playing: true,
            recorded: false,
            kind: EventKind::NoteOff { ch: 0, key },
        };
        for ev in [on(BAR - 20, 60), off(BAR + 200, 60), on(BAR + 960, 64)] {
            assert!(l.take_event(TrackId(1), ev));
        }
        assert!(!l.take_event(TrackId(7), on(0, 1)));
        l.update(&p, (BAR + 1000) as f64, true, &to_tick);
        assert!(matches!(
            l.states(&p, (BAR + 1000) as f64)[2],
            PadState::Recording(_)
        ));
        let out = l.update(&p, (2 * BAR + 5) as f64, true, &to_tick);
        let [Request::Edit(edit)] = out.as_slice() else {
            panic!("{out:?}");
        };
        let Edit::SetPads(pads) = edit.as_ref() else {
            panic!("{out:?}");
        };
        let pad = pads[2].as_ref().unwrap();
        assert_eq!(pad.length, Tick(BAR));
        let notes: Vec<(i64, i64, u8)> = pad
            .notes
            .iter()
            .map(|n| (n.start.0, n.length.0, n.pitch))
            .collect();
        // The early note moves to the start; the held note closes at the end.
        assert_eq!(notes, vec![(0, 220, 60), (960, BAR - 960, 64)]);
        assert!(l.capture.is_none());
    }

    #[test]
    fn a_running_pad_replaces_the_tracks_clips() {
        let mut p = project();
        let note = |start: i64| Note {
            pitch: 50,
            velocity: 90,
            start: Tick(start),
            length: Tick(100),
            channel: 0,
            lyric: Default::default(),
            bend: Default::default(),
            skip: 0,
            shade: Default::default(),
        };
        p.tracks[0]
            .clips
            .push(Clip::Midi(musiton_project::MidiClip {
                id: ClipId(9),
                start: Tick(0),
                length: Tick(4 * BAR),
                notes: (0..4).map(|b| note(b * BAR + 10)).collect(),
                cc: Vec::new(),
                link: None,
                accompany: None,
            }));
        let mut l = Launcher::new();
        l.update(&p, 10.0, true, &ticks);
        l.press(&p, 1, 10.0, true);
        l.update(&p, (BAR + 20) as f64, true, &ticks);
        let pn = l.notes(&p, (BAR + 20) as f64);
        assert!(!pn.covered(TrackId(1), 10) && pn.covered(TrackId(1), BAR + 10));
        l.press(&p, 1, (BAR + 20) as f64, true);
        let out = l.update(&p, (BAR + 30) as f64, false, &ticks);
        let [Request::Edit(edit)] = out.as_slice() else {
            panic!("{out:?}");
        };
        let Edit::Batch(edits) = edit.as_ref() else {
            panic!("{edit:?}");
        };
        // The clip keeps its notes outside bar 2, where the pad played.
        let Some(Edit::ReplaceClip {
            clip: Clip::Midi(kept),
            ..
        }) = edits.first()
        else {
            panic!("{edits:?}");
        };
        let starts: Vec<i64> = kept.notes.iter().map(|n| n.start.0).collect();
        assert_eq!(starts, vec![10, 2 * BAR + 10, 3 * BAR + 10]);
        assert!(matches!(edits.get(1), Some(Edit::AddClip { .. })));
    }
}
