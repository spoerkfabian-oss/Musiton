//! "Capture": what was played on the MIDI keyboard without recording becomes a clip.

use std::collections::{HashMap, VecDeque};

use musiton_core::ids::TrackId;
use musiton_core::{TempoMap, Tick};
use musiton_engine::node::EventKind;
use musiton_engine::nodes::RecMidi;
use musiton_project::{Edit, Project};

use crate::midi_record;

/// Loudness of notes clicked with the mouse. No keyboard sends it (they have 127 steps), so
/// these notes are told apart and not captured.
pub const CLICKED: f32 = 0.8;
/// Events kept; older ones are forgotten.
const MAX_EVENTS: usize = 20_000;
/// A silence this long (seconds) while the song stands still ends a phrase.
const PAUSE: f64 = 10.0;
/// Samples a loop jump may be off.
const SLACK: u64 = 64;

/// What was played lately.
#[derive(Debug, Default)]
pub struct Capture {
    events: VecDeque<(TrackId, RecMidi)>,
    /// Note-ons in `events`.
    notes: usize,
}

/// Where a captured phrase goes.
#[derive(Debug, Clone, Copy)]
pub struct Place {
    /// The song position (samples).
    pub playhead: u64,
    /// Samples per second.
    pub sample_rate: f64,
    /// How much later than the song the keys are heard (samples).
    pub latency: i64,
}

/// A phrase as a clip.
#[derive(Debug)]
pub struct Captured {
    /// Adds the clip (and sets the tempo of an empty song).
    pub edit: Edit,
    /// The track it is for.
    pub track: TrackId,
    /// How many notes it has.
    pub notes: usize,
    /// The tempo that was heard, if the song takes it over.
    pub bpm: Option<f64>,
}

impl Capture {
    /// Remembers what came from the keyboard on `track`.
    pub fn push(&mut self, track: TrackId, event: RecMidi) {
        if matches!(event.kind, EventKind::NoteOn { vel, .. } if vel == CLICKED) {
            return;
        }
        if self.events.len() >= MAX_EVENTS {
            let old = self.events.pop_front();
            self.notes -= usize::from(old.is_some_and(|e| is_on(&e.1)));
        }
        self.notes += usize::from(is_on(&event));
        self.events.push_back((track, event));
    }

    /// Whether any note was played.
    pub fn has_notes(&self) -> bool {
        self.notes > 0
    }

    /// Forgets everything.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Makes the last phrase a clip. Played along with the song it lies where it was
    /// played (of a loop: the last round); played into the silence it begins at the bar of
    /// the playhead, or behind the track's clips if there is no room. An empty song takes
    /// over its tempo.
    pub fn take(&self, project: &mut Project, place: &Place) -> Option<Captured> {
        let (track, last) = *self
            .events
            .iter()
            .rfind(|(t, e)| is_on(e) && project.track(*t).is_some())?;
        let of_track = |(t, e): &(TrackId, RecMidi)| (*t == track).then_some(*e);
        let events: Vec<RecMidi> = self.events.iter().filter_map(of_track).collect();
        let sr = place.sample_rate;
        let lap = project.loop_range.filter(|_| project.loop_enabled);
        let lap = lap.map(|(a, b)| {
            let at = |t: Tick| project.tempo.tick_to_sample(t.0 as f64, sr).round() as u64;
            (at(a), at(b))
        });
        let phrase = phrase(&events, &last, sr, lap);
        if last.playing {
            let events = in_song(phrase, lap);
            return clip(project, track, &events, place.latency, sr, None);
        }
        let first = phrase.iter().find(|e| is_on(e))?.clock;
        let empty = project.tracks.iter().all(|t| t.clips.is_empty());
        let bpm = if empty {
            let onsets = phrase.iter().filter(|e| is_on(e));
            let secs: Vec<f64> = onsets.map(|e| (e.clock - first) as f64 / sr).collect();
            tempo_of(&secs)
        } else {
            None
        };
        let tempo = bpm.map_or_else(|| project.tempo.clone(), TempoMap::constant);
        let meter = project.meter();
        let now = tempo.sample_to_tick(place.playhead as f64, sr).round() as i64;
        let mut start = meter.bar_start(Tick(now));
        let sample = |t: Tick| tempo.tick_to_sample(t.0 as f64, sr).round() as u64;
        let end_of = |start: Tick| {
            let end = sample(start) + phrase.last().map_or(0, |e| e.clock.saturating_sub(first));
            tempo.sample_to_tick(end as f64, sr) as i64
        };
        let clips = &project.track(track)?.clips;
        let taken = clips
            .iter()
            .any(|c| c.start().0 < end_of(start) && c.end() > start);
        if taken {
            let end = clips.iter().map(|c| c.end()).max()?;
            start = meter.bar_ceil(end);
        }
        let events = from(phrase, first, sample(start));
        clip(project, track, &events, 0, sr, bpm)
    }
}

fn is_on(e: &RecMidi) -> bool {
    matches!(e.kind, EventKind::NoteOn { .. })
}

/// The events that belong together with `last`: up to a pause, or since playing began.
/// `lap`: the loop the song runs in (samples).
fn phrase<'a>(
    events: &'a [RecMidi],
    last: &RecMidi,
    sample_rate: f64,
    lap: Option<(u64, u64)>,
) -> &'a [RecMidi] {
    let end = events.iter().rposition(|e| e == last).unwrap_or(0);
    let pause = (PAUSE * sample_rate) as u64;
    let joined = |a: &RecMidi, b: &RecMidi| {
        // The clock starts again when the song is rebuilt.
        let Some(passed) = b.clock.checked_sub(a.clock) else {
            return false;
        };
        if a.playing != b.playing {
            return false;
        }
        if a.playing {
            let Some(back) = (a.pos + passed + SLACK).checked_sub(b.pos) else {
                return false;
            };
            // On, or whole rounds back.
            let round = lap.map_or(0, |(a, b)| b.saturating_sub(a));
            return back <= 2 * SLACK || (round > 0 && back % round <= 2 * SLACK);
        }
        passed <= pause || !is_on(b)
    };
    let mut start = end;
    while start > 0 {
        let (Some(a), Some(b)) = (events.get(start - 1), events.get(start)) else {
            break;
        };
        if !joined(a, b) {
            break;
        }
        start -= 1;
    }
    // Keys that were let go after the last note.
    let mut stop = end + 1;
    while let (Some(a), Some(b)) = (events.get(stop - 1), events.get(stop)) {
        if !joined(a, b) {
            break;
        }
        stop += 1;
    }
    events.get(start..stop).unwrap_or_default()
}

/// Notes of `events` as pairs of on and off, with lengths that were really played: on, off
/// (time after the on).
fn pairs(events: &[RecMidi]) -> Vec<(RecMidi, RecMidi, u64)> {
    let mut open: HashMap<(u8, u8), RecMidi> = HashMap::new();
    let mut out = Vec::new();
    let now = events.last().map_or(0, |e| e.clock);
    for e in events {
        match e.kind {
            EventKind::NoteOn { ch, key, .. } => {
                open.insert((ch, key), *e);
            }
            EventKind::NoteOff { ch, key } => {
                if let Some(on) = open.remove(&(ch, key)) {
                    out.push((on, *e, e.clock - on.clock));
                }
            }
            _ => {}
        }
    }
    // Keys still down.
    for ((ch, key), on) in open {
        let off = RecMidi {
            kind: EventKind::NoteOff { ch, key },
            ..on
        };
        out.push((on, off, now.saturating_sub(on.clock).max(1)));
    }
    out.sort_by_key(|n| n.0.clock);
    out
}

fn controllers(events: &[RecMidi]) -> impl Iterator<Item = &RecMidi> {
    let is_cc = |e: &&RecMidi| matches!(e.kind, EventKind::Cc { .. });
    events.iter().filter(is_cc)
}

/// The events at their places in the song. If a loop went round, only its last round.
fn in_song(events: &[RecMidi], lap: Option<(u64, u64)>) -> Vec<RecMidi> {
    let looped = events.windows(2).any(|w| w[1].pos < w[0].pos);
    let lap = lap.filter(|_| looped);
    let last = events.iter().rfind(|e| is_on(e)).map_or(0, |e| e.clock);
    let since = lap.map_or(0, |(a, b)| (last + 1).saturating_sub(b.saturating_sub(a)));
    let recent = |e: &&RecMidi| e.clock >= since;
    let mut out: Vec<RecMidi> = controllers(events).filter(recent).copied().collect();
    for (on, off, len) in pairs(events) {
        if !recent(&&on) {
            continue;
        }
        let mut end = on.pos + len;
        if let Some((_, b)) = lap.filter(|l| on.pos < l.1) {
            end = end.min(b.max(on.pos + 1));
        }
        out.extend([on, RecMidi { pos: end, ..off }]);
    }
    out
}

/// The events moved so that the moment `first` lies at song position `start`.
fn from(events: &[RecMidi], first: u64, start: u64) -> Vec<RecMidi> {
    let at = |e: &RecMidi| RecMidi {
        // A pedal pressed before the first note counts from the start.
        pos: start + e.clock.saturating_sub(first),
        ..*e
    };
    let mut out: Vec<RecMidi> = controllers(events).map(at).collect();
    for (on, off, len) in pairs(events) {
        let on = at(&on);
        let pos = on.pos + len;
        out.extend([on, RecMidi { pos, ..off }]);
    }
    out
}

fn clip(
    project: &mut Project,
    track: TrackId,
    events: &[RecMidi],
    latency: i64,
    sample_rate: f64,
    bpm: Option<f64>,
) -> Option<Captured> {
    let notes = events.iter().filter(|e| is_on(e)).count();
    let stop = events.iter().map(|e| e.pos).max()?;
    // The clip is cut into bars with the tempo it brings along.
    let old = bpm.map(|b| std::mem::replace(&mut project.tempo, TempoMap::constant(b)));
    let edit = midi_record::to_edit(project, track, events, latency, stop, sample_rate, true);
    if let Some(old) = old {
        project.tempo = old;
    }
    let mut edits = vec![edit?];
    if let Some(b) = bpm {
        edits.insert(0, Edit::SetTempo(TempoMap::constant(b)));
    }
    Some(Captured {
        edit: Edit::Batch(edits),
        track,
        notes,
        bpm,
    })
}

/// The tempo (70 to 160 BPM) that notes struck at `onsets` (seconds, rising) keep; `None`
/// when they keep none.
fn tempo_of(onsets: &[f64]) -> Option<f64> {
    let mut struck: Vec<f64> = Vec::new();
    for &t in onsets {
        // The keys of a chord are one stroke.
        if struck.last().is_none_or(|l| t - l > 0.04) {
            struck.push(t);
        }
    }
    let length = struck.last()? - struck.first()?;
    if struck.len() < 6 || length < 2.0 {
        return None;
    }
    // How well the strokes meet a grid of `per_beat` steps (1 = always).
    let meets = |bpm: f64, per_beat: f64| {
        let turn = std::f64::consts::TAU * bpm / 60.0 * per_beat;
        let sum = struck.iter().fold((0.0, 0.0), |(x, y), t| {
            (x + (t * turn).cos(), y + (t * turn).sin())
        });
        f64::hypot(sum.0, sum.1) / struck.len() as f64
    };
    let tempos = (700..=1600).map(|b| f64::from(b) / 10.0);
    let rated = tempos.map(|bpm| {
        let fine = meets(bpm, 4.0);
        // Strokes on the beats count more, and middle tempos are more likely.
        let usual = (-0.5 * ((bpm / 115.0).log2() / 0.6).powi(2)).exp();
        let rating = (0.5 * meets(bpm, 1.0) + 0.3 * meets(bpm, 2.0) + 0.2 * fine) * usual;
        (bpm, fine, rating)
    });
    let best = rated.max_by(|a, b| a.2.total_cmp(&b.2))?;
    (best.1 > 0.6).then_some(best.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_project::{Clip, MidiClip, Track, TrackKind, UndoStack};

    const SR: f64 = 48_000.0;
    const T: TrackId = TrackId(1);

    fn song() -> Project {
        let mut p = Project {
            next_id: 10,
            ..Project::default()
        };
        p.tracks.push(Track {
            id: T,
            kind: TrackKind::Instrument,
            ..Track::default()
        });
        p
    }

    /// Plays (seconds, length, key); song position `pos` of the clock's zero while playing.
    fn play(c: &mut Capture, notes: &[(f64, f64, u8)], pos: Option<&dyn Fn(u64) -> u64>) {
        let mut events = Vec::new();
        for &(at, len, key) in notes {
            let (ch, vel) = (0, 0.5);
            events.push((at, EventKind::NoteOn { ch, key, vel }));
            events.push((at + len, EventKind::NoteOff { ch, key }));
        }
        events.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (at, kind) in events {
            let clock = (at * SR).round() as u64;
            let event = RecMidi {
                pos: pos.map_or(0, |f| f(clock)),
                clock,
                playing: pos.is_some(),
                recorded: false,
                kind,
            };
            c.push(T, event);
        }
    }

    fn place(playhead: u64) -> Place {
        Place {
            playhead,
            sample_rate: SR,
            latency: 0,
        }
    }

    /// Captures and returns the last clip's start and its notes (start, length, key).
    fn take(c: &Capture, p: &mut Project, at: u64) -> (i64, Vec<(i64, i64, u8)>) {
        let got = c.take(p, &place(at)).unwrap();
        UndoStack::new().perform(p, got.edit, false).unwrap();
        let Some(Clip::Midi(m)) = p.tracks[0].clips.last() else {
            panic!("no clip");
        };
        let notes = m.notes.iter();
        let notes = notes.map(|n| (n.start.0, n.length.0, n.pitch)).collect();
        (m.start.0, notes)
    }

    #[test]
    fn what_was_played_with_the_song_lies_where_it_was_played() {
        let mut c = Capture::default();
        // The song began at 4 s of the clock at bar 2 (120 BPM: a beat is 0.5 s).
        let pos = |clock: u64| clock - 192_000 + 96_000;
        play(&mut c, &[(1.0, 0.2, 50)], None);
        play(&mut c, &[(4.5, 0.5, 60), (5.0, 0.25, 64)], Some(&pos));
        let (start, notes) = take(&c, &mut song(), 0);
        assert_eq!(start, 3840);
        assert_eq!(notes, [(960, 960, 60), (1920, 480, 64)]);
    }

    #[test]
    fn of_a_loop_the_last_round_is_kept() {
        let mut p = song();
        p.loop_range = Some((Tick(0), Tick(3840)));
        p.loop_enabled = true;
        let mut c = Capture::default();
        let pos = |clock: u64| clock % 96_000;
        let round = [(0.0, 0.5, 60), (1.5, 1.0, 62)];
        let later = |by: f64| round.map(|(t, l, k)| (t + by, l, k + by as u8));
        for by in [0.0, 2.0, 4.0] {
            play(&mut c, &later(by), Some(&pos));
        }
        let (start, notes) = take(&c, &mut p, 0);
        assert_eq!(start, 0);
        // The long note ends with the loop.
        assert_eq!(notes, [(0, 960, 64), (2880, 960, 66)]);
    }

    #[test]
    fn playing_again_from_the_start_begins_a_new_phrase() {
        let mut c = Capture::default();
        play(&mut c, &[(1.0, 0.5, 60)], Some(&|clock| clock));
        play(&mut c, &[(5.0, 0.5, 62)], Some(&|clock| clock - 192_000));
        let (start, notes) = take(&c, &mut song(), 0);
        assert_eq!((start, notes), (0, vec![(1920, 960, 62)]));
    }

    #[test]
    fn a_phrase_into_the_silence_starts_at_the_bar_and_brings_its_tempo() {
        let mut p = song();
        let mut c = Capture::default();
        play(&mut c, &[(0.0, 0.2, 40)], None);
        // 90 BPM in eighths and quarters, a little loose.
        let beats = [0.0, 1.0, 1.5, 2.0, 3.0, 4.0, 5.0, 5.5, 6.0, 7.0, 8.0];
        let loose = [
            0.0, 0.01, -0.012, 0.008, -0.01, 0.0, 0.012, 0.0, -0.008, 0.01, 0.0,
        ];
        let notes: Vec<_> = beats
            .iter()
            .zip(loose)
            .map(|(b, l)| (20.0 + b * 60.0 / 90.0 + l, 0.3, 60))
            .collect();
        play(&mut c, &notes, None);
        let (start, got) = take(&c, &mut p, 0);
        let bpm = p.tempo.bpm_at(0.0);
        assert!((bpm - 90.0).abs() < 1.0, "{bpm}");
        assert_eq!((start, got.len()), (0, 11));
        for (n, b) in got.iter().zip(beats) {
            assert!((n.0 as f64 - b * 960.0).abs() < 60.0, "{n:?} at {b}");
        }
    }

    #[test]
    fn a_song_with_clips_keeps_its_tempo_and_its_clips() {
        let mut p = song();
        p.tracks[0].clips.push(Clip::Midi(MidiClip {
            id: musiton_core::ids::ClipId(2),
            start: Tick(0),
            length: Tick(3000),
            notes: Vec::new(),
            cc: Vec::new(),
            link: None,
            accompany: None,
        }));
        let mut c = Capture::default();
        let notes: Vec<_> = (0..8).map(|i| (f64::from(i) * 0.4, 0.2, 60)).collect();
        play(&mut c, &notes, None);
        let (start, got) = take(&c, &mut p, 0);
        assert_eq!((start, got[1].0), (3840, 768));
        assert_eq!(p.tempo.bpm_at(0.0), 120.0);
        // Far from the clip there is room at the playhead.
        assert_eq!(take(&c, &mut p, 10 * 96_000 + 500).0, 10 * 3840);
    }

    #[test]
    fn clicked_notes_and_lost_tracks_give_nothing() {
        let mut c = Capture::default();
        let kind = EventKind::NoteOn {
            ch: 0,
            key: 60,
            vel: CLICKED,
        };
        let event = RecMidi {
            pos: 0,
            clock: 0,
            playing: false,
            recorded: false,
            kind,
        };
        c.push(T, event);
        assert!(!c.has_notes() && c.take(&mut song(), &place(0)).is_none());
        play(&mut c, &[(0.0, 0.2, 60)], None);
        assert!(c.has_notes());
        assert!(c.take(&mut Project::default(), &place(0)).is_none());
        for i in 0..MAX_EVENTS {
            play(&mut c, &[(i as f64, 0.2, 60)], None);
        }
        assert_eq!((c.events.len(), c.notes), (MAX_EVENTS, MAX_EVENTS / 2));
    }

    #[test]
    fn free_playing_has_no_tempo() {
        let onsets = [
            0.0, 0.83, 1.21, 2.5, 2.94, 3.71, 4.02, 5.33, 6.1, 6.47, 7.9, 8.21,
        ];
        assert_eq!(tempo_of(&onsets), None);
        assert_eq!(tempo_of(&[0.0, 0.5, 1.0]), None);
    }
}
