//! Melody to notes: what is sung or played in an audio clip becomes a MIDI clip on a new
//! track, with its slides and vibrato as pitch curves.

use musiton_core::bend::{BendPoint, NoteBend, Vibrato, FULL, MAX_POINTS};
use musiton_core::ids::{ClipId, DeviceId, TrackId};
use musiton_core::{TempoMap, Tick};
use musiton_dsp::analysis::melody::{self, Sung};
use musiton_project::{AudioClip, Clip, DeviceSlot, Edit, MidiClip, Note, Track, TrackKind};

use super::clip_tools::render;
use super::*;

/// How far a drawn curve may lie beside the sung one (semitones).
const EXACT: f32 = 0.15;
/// Loudness range that becomes velocity (dB below the loudest note).
const RANGE_DB: f32 = 30.0;

impl App {
    /// Writes the melody of the audio clip `clip` as notes onto a new instrument track under
    /// `track`. `bends`: with its slides and vibrato. Returns the new track and the number of
    /// notes.
    pub(crate) fn melody_to_notes(
        &mut self,
        track: TrackId,
        clip: ClipId,
        bends: bool,
    ) -> Result<(TrackId, usize), String> {
        let p = &self.doc.project;
        let index = p.track_index(track).ok_or("The track is gone.")?;
        let source = p.track(track).ok_or("The track is gone.")?.clone();
        let Some(Clip::Audio(a)) = source.clips.iter().find(|c| c.id() == clip).cloned() else {
            return Err("Only an audio clip has a melody to write down.".into());
        };
        let rate = self
            .output
            .as_ref()
            .map_or(p.sample_rate, |(_, e)| e.sample_rate() as u32);
        let player = engine_graph::player_clip(&a, &p.tempo, &self.assets, rate)
            .ok_or("Wait until the clip is loaded (and warped), then try again.")?;
        let end = Tick(a.start.0 + a.length.0);
        let audio = render(vec![player], &p.tempo, rate, a.start, end);
        let sung = melody::detect(&slicing::mono(&audio), rate as f32);
        let notes = notes(&sung, &a, &p.tempo, bends);
        let count = notes.len();
        if count == 0 {
            return Err(
                "No single melody heard in this clip: it works with one voice or one \
                        instrument that plays one note at a time."
                    .into(),
            );
        }
        let p = &mut self.doc.project;
        let ids = [p.alloc_id(), p.alloc_id(), p.alloc_id()];
        let new = Track {
            id: TrackId(ids[0]),
            name: format!("{} notes", source.name),
            kind: TrackKind::Instrument,
            color: source.color,
            output: source.output,
            parent: source.parent,
            devices: vec![DeviceSlot::builtin(
                DeviceId(ids[1]),
                musiton_devices::POLYSYNTH,
            )],
            clips: vec![Clip::Midi(MidiClip {
                id: ClipId(ids[2]),
                start: a.start,
                length: a.length,
                notes,
                cc: Vec::new(),
                link: None,
                accompany: None,
            })],
            ..Track::default()
        };
        let id = new.id;
        let edit = Edit::AddTrack {
            index: index + 1,
            track: Some(new),
        };
        let done = self.doc.perform(edit, false);
        done.map_err(|e| format!("Writing the notes failed: {e}"))?;
        self.arrange.selected = Some(id);
        self.set_status(format!(
            "Wrote {count} notes onto a new track; choose an instrument for it"
        ));
        Ok((id, count))
    }
}

/// `sung` as notes of a clip in the place of `a`.
fn notes(sung: &[Sung], a: &AudioClip, tempo: &TempoMap, bends: bool) -> Vec<Note> {
    // Any rate serves to count time.
    const SR: f64 = 48_000.0;
    let first = tempo.tick_to_sample(a.start.0 as f64, SR);
    let tick = |secs: f32| {
        let at = tempo.sample_to_tick(first + f64::from(secs) * SR, SR);
        (at.round() as i64 - a.start.0).clamp(0, a.length.0)
    };
    sung.iter()
        .filter_map(|s| {
            let (from, to) = (tick(s.start), tick(s.end));
            let db = 20.0 * s.level.max(1e-6).log10();
            let loud = (1.0 + db / RANGE_DB).clamp(0.0, 1.0);
            (to > from).then(|| Note {
                pitch: s.key,
                velocity: (30.0 + 90.0 * loud).round() as u8,
                start: Tick(from),
                length: Tick(to - from),
                channel: 0,
                skip: 0,
                shade: Default::default(),
                lyric: Default::default(),
                bend: if bends { bend(s) } else { NoteBend::default() },
            })
        })
        .collect()
}

/// The curve and vibrato of a sung note: the fewest points that follow it closely enough.
fn bend(s: &Sung) -> NoteBend {
    let length = (s.end - s.start).max(1e-3);
    let at = |secs: f32| (secs / length * f32::from(FULL)).round() as u16;
    let point = |&(secs, semis): &(f32, f32)| BendPoint {
        at: at(secs),
        cents: (semis * 100.0).round() as i16,
    };
    let still = s.curve.iter().all(|c| c.1.abs() <= EXACT);
    let mut out = NoteBend::default();
    if let (false, Some(first), Some(last)) = (still, s.curve.first(), s.curve.last()) {
        out.set(point(first));
        out.set(point(last));
        while out.points().len() < MAX_POINTS {
            let off = |c: &(f32, f32)| (out.curve(c.0 / length) - c.1).abs();
            let free = |c: &&(f32, f32)| out.points().iter().all(|q| q.at != at(c.0));
            let left = s.curve.iter().filter(free);
            let worst = left.max_by(|a, b| off(a).total_cmp(&off(b)));
            let Some(worst) = worst.filter(|c| off(c) > EXACT) else {
                break;
            };
            let p = point(worst);
            out.set(p);
        }
    }
    if let Some(v) = s.vibrato {
        out.vibrato = Vibrato {
            cents: (v.depth * 100.0).round() as u16,
            rate: (v.rate * 10.0).round() as u16,
            from: at(v.from).min(FULL),
        };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_core::time::TempoPoint;
    use musiton_dsp::analysis::melody::Wobble;

    fn sung(curve: impl Fn(f32) -> f32) -> Sung {
        Sung {
            start: 0.5,
            end: 1.5,
            key: 60,
            level: 1.0,
            curve: (0..100)
                .map(|i| i as f32 / 100.0)
                .map(|t| (t, curve(t)))
                .collect(),
            vibrato: None,
        }
    }

    #[test]
    fn a_curve_follows_the_voice_with_few_points() {
        // Slides up into the note, stays, falls off at the end.
        let way = |t: f32| match t {
            t if t < 0.2 => -3.0 * (1.0 - t / 0.2),
            t if t > 0.8 => -5.0 * (t - 0.8) / 0.2,
            _ => 0.0,
        };
        let b = bend(&sung(way));
        assert!((4..=MAX_POINTS).contains(&b.points().len()), "{b:?}");
        for i in 0..100 {
            let t = i as f32 / 100.0;
            assert!((b.curve(t) - way(t)).abs() < 0.4, "{t}: {b:?}");
        }
        assert!(bend(&sung(|t| 0.1 * t)).is_plain());

        // A note of 30 s: many moments share a position at the scoop, the fall still counts.
        let mut long = sung(|_| 0.0);
        long.end = long.start + 30.0;
        let way = |t: f32| match t {
            t if t < 0.03 => -3.0,
            t if t > 28.0 => 28.0 - t,
            _ => 0.0,
        };
        long.curve = (0..3000)
            .map(|i| i as f32 / 100.0)
            .map(|t| (t, way(t)))
            .collect();
        assert!(bend(&long).curve(27.0 / 30.0).abs() < 0.2);
    }

    #[test]
    fn notes_lie_in_the_song_where_they_are_heard() {
        // The tempo halves one second into the clip.
        let tempo = TempoMap::from_points(vec![
            TempoPoint::step(Tick(0), 120.0),
            TempoPoint::step(Tick(3840 + 1920), 60.0),
        ]);
        let a = AudioClip {
            start: Tick(3840),
            length: Tick(3840),
            ..AudioClip::default()
        };
        let mut quiet = sung(|_| 0.0);
        quiet.level = 0.1;
        quiet.vibrato = Some(Wobble {
            depth: 0.5,
            rate: 5.5,
            from: 0.4,
        });
        let n = notes(&[quiet.clone()], &a, &tempo, true)[0];
        assert_eq!((n.start, n.length), (Tick(960), Tick(960 + 480)));
        assert_eq!(n.velocity, 60);
        let v = n.bend.vibrato;
        assert_eq!((v.cents, v.rate, v.from), (50, 55, 400));
        let plain = notes(&[quiet], &a, &tempo, false)[0];
        assert!(plain.bend.is_plain());
    }
}
