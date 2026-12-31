//! Insert or duplicate a stretch of time: everything from a point on moves right.

use crate::{AutoPoint, Clip, Project};
use musiton_core::ids::ClipId;
use musiton_core::scale::{KeyMark, SongKeys};
use musiton_core::{MeterChange, TempoMap, TempoPoint, Tick};

use crate::clip_edit;

/// `project` with `len` ticks of silence inserted at `at`: clips that span `at` are split,
/// and clips, automation, markers, tempo and meter changes, chords, keys, loop and punch after
/// it move right. `rate`: see [`clip_edit::RateOf`]. Meter changes move only when `len` is a whole number of bars there.
pub fn insert_time(project: &Project, at: Tick, len: i64, rate: clip_edit::RateOf) -> Project {
    let mut p = project.clone();
    if len <= 0 {
        return p;
    }
    let shift = |t: Tick| if t >= at { Tick(t.0 + len) } else { t };
    let tempo = p.tempo.clone();
    for ti in 0..p.tracks.len() {
        let clips = std::mem::take(&mut p.tracks[ti].clips);
        let mut out = Vec::with_capacity(clips.len() + 1);
        for c in clips {
            if c.end() <= at {
                out.push(c);
            } else if c.start() >= at {
                out.push(moved(&c, len));
            } else {
                let id = ClipId(p.alloc_id());
                let sr = clip_edit::clip_rate(&c, rate);
                match clip_edit::split(&c, at, id, &tempo, sr) {
                    Some((l, r)) => {
                        out.push(l);
                        out.push(moved(&r, len));
                    }
                    // Too close to an edge to split: the clip goes with the side it
                    // mostly lies on.
                    None if at.0 - c.start().0 < c.end().0 - at.0 => out.push(moved(&c, len)),
                    None => out.push(c),
                }
            }
        }
        let t = &mut p.tracks[ti];
        t.clips = out;
        for lane in &mut t.automation {
            let held = lane.value_at(at.0 as f64);
            let mut points: Vec<AutoPoint> = Vec::with_capacity(lane.points.len() + 2);
            let spans = lane.points.first().is_some_and(|f| f.tick < at)
                && lane.points.last().is_some_and(|l| l.tick >= at);
            for pt in &lane.points {
                points.push(AutoPoint {
                    tick: shift(pt.tick),
                    ..*pt
                });
            }
            // The value at `at` holds over the inserted time.
            if let (true, Some(v)) = (spans, held) {
                for tick in [at, Tick(at.0 + len)] {
                    if !points.iter().any(|q| q.tick == tick) {
                        points.push(AutoPoint {
                            tick,
                            value: v,
                            curve: 0.0,
                        });
                    }
                }
                points.sort_by_key(|q| q.tick);
            }
            lane.points = points;
        }
    }
    for m in &mut p.markers {
        m.tick = shift(m.tick);
    }
    for c in &mut p.chords {
        c.tick = shift(c.tick);
    }
    // The first key stays at the start.
    let keys = p.keys.marks().iter().map(|m| KeyMark {
        tick: if m.tick.0 > 0 { shift(m.tick) } else { m.tick },
        ..*m
    });
    p.keys = keys.collect::<Vec<_>>().into();
    let points = tempo
        .points()
        .iter()
        .map(|pt| {
            let mut q = *pt;
            if q.tick.0 > 0 {
                q.tick = shift(q.tick);
            }
            q
        })
        .collect();
    p.tempo = TempoMap::from_points(points);
    let meter = project.meter();
    let bar_len = meter.bar_len_at(at);
    if bar_len > 0 && len % bar_len == 0 {
        let bars = len / bar_len;
        p.meter_changes = p
            .meter_changes
            .iter()
            .map(|m| MeterChange {
                bar: if meter.bar_tick(m.bar) >= at {
                    m.bar + bars
                } else {
                    m.bar
                },
                ..*m
            })
            .collect();
    }
    let range = |r: Option<(Tick, Tick)>| {
        r.map(|(a, b)| {
            if a >= at {
                (Tick(a.0 + len), Tick(b.0 + len))
            } else if b > at {
                (a, Tick(b.0 + len))
            } else {
                (a, b)
            }
        })
    };
    p.loop_range = range(p.loop_range);
    p.punch_range = range(p.punch_range);
    p
}

/// Marks that only repeat the key before them left out.
fn without_repeats(marks: Vec<KeyMark>) -> SongKeys {
    let sorted = SongKeys::from(marks);
    let mut marks: Vec<KeyMark> = sorted.into();
    marks.dedup_by_key(|m| (m.root, m.scale));
    marks.into()
}

/// `project` with the time `from` … `to` played twice: time is inserted at `to` and the
/// clips, automation, chords, keys and tempo changes of the range are copied into it.
pub fn duplicate_time(project: &Project, from: Tick, to: Tick, rate: clip_edit::RateOf) -> Project {
    let len = to.0 - from.0;
    if len <= 0 {
        return project.clone();
    }
    let mut p = insert_time(project, to, len, rate);
    let tempo = &project.tempo;
    let mut links = crate::links::FreshLinks::default();
    for (ti, src) in project.tracks.iter().enumerate() {
        for c in &src.clips {
            if c.end() <= from || c.start() >= to {
                continue;
            }
            let sr = clip_edit::clip_rate(c, rate);
            let mut part = c.clone();
            if part.start() < from {
                let id = ClipId(p.alloc_id());
                if let Some((_, r)) = clip_edit::split(&part, from, id, tempo, sr) {
                    part = r;
                }
            }
            if part.end() > to {
                let id = ClipId(p.alloc_id());
                if let Some((l, _)) = clip_edit::split(&part, to, id, tempo, sr) {
                    part = l;
                }
            }
            let link = links.of(&mut p, part.link());
            part.set_id(ClipId(p.alloc_id()));
            part.set_link(link);
            if let Some(t) = p.tracks.get_mut(ti) {
                t.clips.push(moved(&part, len));
            }
        }
        for (li, lane) in src.automation.iter().enumerate() {
            let Some(dst) = p.tracks.get_mut(ti).and_then(|t| t.automation.get_mut(li)) else {
                continue;
            };
            let mut copy: Vec<AutoPoint> = lane
                .points
                .iter()
                .filter(|q| q.tick >= from && q.tick < to)
                .map(|q| AutoPoint {
                    tick: Tick(q.tick.0 + len),
                    ..*q
                })
                .collect();
            if let Some(v) = lane.value_at(from.0 as f64) {
                if !copy.iter().any(|q| q.tick == to) {
                    copy.push(AutoPoint {
                        tick: to,
                        value: v,
                        curve: 0.0,
                    });
                }
            }
            let gap = |t: Tick| t >= to && t < Tick(to.0 + len);
            dst.points.retain(|q| !gap(q.tick));
            dst.points.extend(copy);
            dst.points.sort_by_key(|q| q.tick);
        }
    }
    let mut chords: Vec<_> = project
        .chords
        .iter()
        .filter(|c| c.tick >= from && c.tick < to)
        .map(|c| {
            let mut c = c.clone();
            c.tick = Tick(c.tick.0 + len);
            c
        })
        .collect();
    if let Some(c) = crate::chord_at(&project.chords, from) {
        if !chords.iter().any(|x| x.tick == to) {
            let mut c = c.clone();
            c.tick = to;
            chords.push(c);
        }
    }
    p.chords
        .retain(|c| c.tick < to || c.tick >= Tick(to.0 + len));
    p.chords.extend(chords);
    p.chords.sort_by_key(|c| c.tick);
    let mut keys = p.keys.marks().to_vec();
    let start = project.keys.mark_at(from).map(|m| (to, *m));
    let copied = project.keys.marks().iter();
    let copied = copied.filter(|m| m.tick > from && m.tick < to);
    let copied = copied.map(|m| (Tick(m.tick.0 + len), *m));
    // What came after the range goes on with its own key again.
    let after = project.keys.mark_at(to).map(|m| (Tick(to.0 + len), *m));
    let all = start.into_iter().chain(copied).chain(after);
    keys.extend(all.map(|(tick, m)| KeyMark { tick, ..m }));
    p.keys = without_repeats(keys);
    let mut points = p.tempo.points().to_vec();
    points.extend(
        tempo
            .points()
            .iter()
            .filter(|q| q.tick > from && q.tick < to)
            .map(|q| {
                let mut q = *q;
                q.tick = Tick(q.tick.0 + len);
                q
            }),
    );
    // The copy starts at the tempo of `from`, and the song goes on at the tempo of `to`.
    if tempo.points().iter().any(|q| q.tick > from && q.tick < to) {
        points.push(TempoPoint::step(to, tempo.bpm_at(from.0 as f64)));
        points.push(TempoPoint::step(
            Tick(to.0 + len),
            tempo.bpm_at(to.0 as f64),
        ));
    }
    points.sort_by_key(|q| q.tick);
    points.dedup_by_key(|q| q.tick);
    p.tempo = TempoMap::from_points(points);
    p
}

/// `clip` moved `delta` ticks later.
fn moved(clip: &Clip, delta: i64) -> Clip {
    let mut c = clip.clone();
    c.set_start(Tick(c.start().0 + delta));
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AudioClip, MidiClip, Note, Track, TrackKind};
    use musiton_core::ids::{AssetId, TrackId};
    use musiton_core::PPQ;

    fn project() -> Project {
        let mut p = Project::default();
        p.tracks.push(Track {
            id: TrackId(1),
            kind: TrackKind::Instrument,
            clips: vec![Clip::Midi(MidiClip {
                id: ClipId(2),
                start: Tick(0),
                length: Tick(8 * PPQ),
                notes: (0..8)
                    .map(|i| Note {
                        pitch: 60 + i as u8,
                        velocity: 100,
                        start: Tick(i * PPQ),
                        length: Tick(PPQ),
                        channel: 0,
                        lyric: Default::default(),
                        bend: Default::default(),
                        skip: 0,
                        shade: Default::default(),
                    })
                    .collect(),
                cc: Vec::new(),
                link: None,
                accompany: None,
            })],
            ..Track::default()
        });
        p.tracks.push(Track {
            id: TrackId(3),
            kind: TrackKind::Audio,
            clips: vec![Clip::Audio(AudioClip {
                id: ClipId(4),
                asset: AssetId(5),
                start: Tick(8 * PPQ),
                length: Tick(4 * PPQ),
                ..AudioClip::default()
            })],
            ..Track::default()
        });
        p.next_id = 10;
        p
    }

    #[test]
    fn inserting_time_splits_and_moves_clips() {
        let p = insert_time(&project(), Tick(4 * PPQ), 4 * PPQ, &|_| 48_000.0);
        let midi: Vec<(i64, i64)> = p.tracks[0]
            .clips
            .iter()
            .map(|c| (c.start().0 / PPQ, c.end().0 / PPQ))
            .collect();
        assert_eq!(midi, [(0, 4), (8, 12)]);
        assert_eq!(p.tracks[1].clips[0].start(), Tick(12 * PPQ));
    }

    #[test]
    fn duplicating_a_range_copies_its_content() {
        let p = duplicate_time(&project(), Tick(2 * PPQ), Tick(4 * PPQ), &|_| 48_000.0);
        let mut clips: Vec<(i64, i64)> = p.tracks[0]
            .clips
            .iter()
            .map(|c| (c.start().0 / PPQ, c.end().0 / PPQ))
            .collect();
        clips.sort_unstable();
        assert_eq!(clips, [(0, 4), (4, 6), (6, 10)]);
        let copy = p.tracks[0]
            .clips
            .iter()
            .find(|c| c.start() == Tick(4 * PPQ));
        let Some(Clip::Midi(m)) = copy else {
            panic!("no copy");
        };
        let pitches: Vec<u8> = m.notes.iter().map(|n| n.pitch).collect();
        assert_eq!(pitches, [62, 63]);
        assert_eq!(p.tracks[1].clips[0].start(), Tick(10 * PPQ));
    }

    #[test]
    fn inserting_just_after_a_clip_start_moves_the_whole_clip() {
        let p = insert_time(&project(), Tick(10), 4 * PPQ, &|_| 48_000.0);
        assert_eq!(p.tracks[0].clips.len(), 1);
        assert_eq!(p.tracks[0].clips[0].start(), Tick(4 * PPQ));
    }

    #[test]
    fn keys_move_and_repeat_with_their_time() {
        let mark = |beat: i64, root| KeyMark {
            tick: Tick(beat * PPQ),
            root,
            scale: 0,
        };
        let mut p = project();
        p.keys = vec![mark(0, 0), mark(4, 2), mark(8, 4)].into();
        let marks = |p: &Project| -> Vec<(i64, u8)> {
            let marks = p.keys.marks().iter();
            marks.map(|m| (m.tick.0 / PPQ, m.root)).collect()
        };
        let q = insert_time(&p, Tick(0), 4 * PPQ, &|_| 48_000.0);
        assert_eq!(marks(&q), [(0, 0), (8, 2), (12, 4)]);
        let q = duplicate_time(&p, Tick(2 * PPQ), Tick(8 * PPQ), &|_| 48_000.0);
        assert_eq!(marks(&q), [(0, 0), (4, 2), (8, 0), (10, 2), (14, 4)]);
        // The key after the range is that of its end, not that of the copy.
        let q = duplicate_time(&p, Tick(4 * PPQ), Tick(6 * PPQ), &|_| 48_000.0);
        assert_eq!(marks(&q), [(0, 0), (4, 2), (10, 4)]);
    }

    #[test]
    fn a_split_recording_of_another_rate_goes_on_where_it_was() {
        use crate::{AudioClip, Track, TrackKind};
        let mut p = Project::default();
        p.tracks.push(Track {
            kind: TrackKind::Audio,
            clips: vec![Clip::Audio(AudioClip {
                length: Tick(8 * PPQ),
                ..AudioClip::default()
            })],
            ..Track::default()
        });
        // One second in, at 120 BPM.
        let q = insert_time(&p, Tick(2 * PPQ), 4 * PPQ, &|_| 44_100.0);
        let Some(Clip::Audio(right)) = q.tracks[0].clips.last() else {
            panic!("no clip");
        };
        assert_eq!(right.source_offset.0, 44_100);
    }
}
