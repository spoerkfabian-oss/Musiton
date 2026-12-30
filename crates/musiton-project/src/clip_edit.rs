//! Pure clip transformations used by the timeline (move, trim, fades, split).

use crate::{AudioClip, CcEvent, Clip, MidiClip, Warp};
use musiton_core::{Meter, SamplePos, TempoMap, Tick};

use crate::snap::Snap;

/// Shortest clip the user can trim to.
pub const MIN_CLIP_TICKS: i64 = 30;

/// Timeline position `frames` audio frames after `from`.
pub fn tick_after_frames(tempo: &TempoMap, from: Tick, frames: f64, sample_rate: f64) -> Tick {
    let secs = tempo.tick_to_seconds(from.0 as f64) + frames / sample_rate.max(1.0);
    Tick(tempo.seconds_to_tick(secs).round() as i64)
}

/// File frames that clip `a` plays between timeline positions `from` and `to` (follows
/// the file's tempo for warped clips).
pub fn clip_frames(a: &AudioClip, tempo: &TempoMap, from: Tick, to: Tick, sample_rate: f64) -> i64 {
    ((a.source_secs(tempo, to.0 as f64) - a.source_secs(tempo, from.0 as f64)) * sample_rate)
        .round() as i64
}

/// Timeline position at which clip `a` has played `frames` more file frames than at `from`.
pub fn clip_tick_after(
    a: &AudioClip,
    tempo: &TempoMap,
    from: Tick,
    frames: f64,
    sample_rate: f64,
) -> Tick {
    let secs = a.source_secs(tempo, from.0 as f64) + frames / sample_rate.max(1.0);
    Tick(a.tick_at_source_secs(tempo, secs).round() as i64)
}

/// Clip moved by `delta` ticks with its start snapped to the grid (never before 0).
pub fn moved(clip: &Clip, delta: f64, snap: Snap, meter: &Meter) -> Clip {
    let mut c = clip.clone();
    let start = snap.round(clip.start().0 as f64 + delta, meter).0.max(0);
    c.set_start(Tick(start));
    c
}

/// Tells the sample rate of an audio file of the song. `source_offset` counts its frames, and
/// a recording has the rate of the device, not always that of the song.
pub type RateOf<'a> = &'a dyn Fn(musiton_core::ids::AssetId) -> f64;

/// The rate of the file `clip` plays (any for a MIDI clip).
pub fn clip_rate(clip: &Clip, rate: RateOf) -> f64 {
    match clip {
        Clip::Audio(a) => rate(a.asset),
        Clip::Midi(_) => 48_000.0,
    }
}

/// Prepares the markers of `a` for a start at `start`, `frames` later in the file.
fn warp_from(a: &mut AudioClip, start: Tick, frames: i64, sample_rate: f64) {
    if let Some(w) = &mut a.warp {
        let secs = frames as f64 / sample_rate.max(1.0);
        *w = w.from_later_start(start.0 - a.start.0, secs);
    }
}

/// Clip with its left edge moved by `delta` (audio: the file offset moves along, so the
/// audio stays in place on the timeline). Its content starts elsewhere now, so it is no
/// longer linked to other clips.
pub fn trimmed_start(
    clip: &Clip,
    delta: f64,
    snap: Snap,
    meter: &Meter,
    tempo: &TempoMap,
    sample_rate: f64,
) -> Clip {
    let end = clip.end().0;
    if end - MIN_CLIP_TICKS < 0 {
        // Too short (or too early) to trim from the left.
        return clip.clone();
    }
    let mut start = snap.round(clip.start().0 as f64 + delta, meter).0;
    start = start.clamp(0, end - MIN_CLIP_TICKS);
    let mut c = clip.clone();
    match &mut c {
        Clip::Audio(a) => {
            // Can't start before the beginning of the file.
            let earliest =
                clip_tick_after(a, tempo, a.start, -(a.source_offset.0 as f64), sample_rate);
            start = start.max(earliest.0);
            let shift = clip_frames(a, tempo, a.start, Tick(start), sample_rate);
            warp_from(a, Tick(start), shift, sample_rate);
            a.source_offset = SamplePos((a.source_offset.0 as i64 + shift).max(0) as u64);
            a.start = Tick(start);
            a.length = Tick(end - start);
            a.fade_in = Tick(a.fade_in.0.min(a.length.0));
            a.fade_out = Tick(a.fade_out.0.min(a.length.0 - a.fade_in.0));
        }
        Clip::Midi(m) => {
            let shift = start - m.start.0;
            for n in &mut m.notes {
                n.start = Tick(n.start.0 - shift);
            }
            m.notes.retain(|n| n.start.0 >= 0);
            if shift >= 0 {
                m.cc = split_cc(&m.cc, shift).1;
            } else {
                for e in &mut m.cc {
                    e.tick = Tick(e.tick.0 - shift);
                }
            }
            m.start = Tick(start);
            m.length = Tick(end - start);
        }
    }
    if c.start() != clip.start() {
        c.set_link(None);
    }
    c
}

/// Clip with its right edge moved by `delta`; audio clips can't extend past the file end
/// (`file_frames`).
pub fn trimmed_end(
    clip: &Clip,
    delta: f64,
    snap: Snap,
    meter: &Meter,
    tempo: &TempoMap,
    sample_rate: f64,
    file_frames: Option<usize>,
) -> Clip {
    let start = clip.start().0;
    let mut end = snap.round(clip.end().0 as f64 + delta, meter).0;
    end = end.max(start + MIN_CLIP_TICKS);
    let mut c = clip.clone();
    match &mut c {
        Clip::Audio(a) => {
            if let Some(frames) = file_frames {
                let left = frames as f64 - a.source_offset.0 as f64;
                end = end.min(clip_tick_after(a, tempo, a.start, left, sample_rate).0);
            }
            a.length = Tick((end - start).max(1));
            a.fade_out = Tick(a.fade_out.0.min(a.length.0));
            a.fade_in = Tick(a.fade_in.0.min(a.length.0 - a.fade_out.0));
        }
        Clip::Midi(m) => m.length = Tick(end - start),
    }
    c
}

/// Copies of `clip` laid end to end after it up to `until`, the last one shortened (Alt+drag
/// of a clip's right edge). The copies keep the clip's id; the caller gives them new ones.
pub fn repeats(clip: &Clip, until: Tick, tempo: &TempoMap, sample_rate: f64) -> Vec<Clip> {
    let len = clip.length().0.max(MIN_CLIP_TICKS);
    let mut out = Vec::new();
    let mut at = clip.end().0;
    while at + MIN_CLIP_TICKS <= until.0 && out.len() < MAX_REPEATS {
        let mut c = clip.clone();
        c.set_start(Tick(at));
        let room = until.0 - at;
        if room < len {
            c = trimmed_end(
                &c,
                (room - len) as f64,
                Snap::Off,
                &Meter::default(),
                tempo,
                sample_rate,
                None,
            );
        }
        out.push(c);
        at += len;
    }
    out
}

/// Most copies one Alt+drag makes (a guard against a slip of the mouse, far beyond a song).
const MAX_REPEATS: usize = 4096;

/// Audio clip with the fade-in ending at timeline position `at` (clamped).
pub fn with_fade_in(clip: &Clip, at: f64) -> Clip {
    let mut c = clip.clone();
    if let Clip::Audio(a) = &mut c {
        let max = a.length.0 - a.fade_out.0;
        a.fade_in = Tick((at.round() as i64 - a.start.0).clamp(0, max.max(0)));
    }
    c
}

/// Audio clip with the fade-out starting at timeline position `at` (clamped).
pub fn with_fade_out(clip: &Clip, at: f64) -> Clip {
    let mut c = clip.clone();
    if let Clip::Audio(a) = &mut c {
        let end = a.start.0 + a.length.0;
        let max = a.length.0 - a.fade_in.0;
        a.fade_out = Tick((end - at.round() as i64).clamp(0, max.max(0)));
    }
    c
}

/// Splits `clip` at `at` into (left, right). `right` gets `right_id`. Both are independent
/// of the clips `clip` was linked to.
/// `None` if `at` is not inside the clip (with room for both halves).
pub fn split(
    clip: &Clip,
    at: Tick,
    right_id: musiton_core::ids::ClipId,
    tempo: &TempoMap,
    sample_rate: f64,
) -> Option<(Clip, Clip)> {
    let (start, end) = (clip.start().0, clip.end().0);
    if at.0 < start + MIN_CLIP_TICKS || at.0 > end - MIN_CLIP_TICKS {
        return None;
    }
    let mut left = clip.clone();
    left.set_link(None);
    let mut right = left.clone();
    right.set_id(right_id);
    match (&mut left, &mut right) {
        (Clip::Audio(l), Clip::Audio(r)) => {
            l.length = Tick(at.0 - start);
            l.fade_out = Tick(0);
            l.fade_in = Tick(l.fade_in.0.min(l.length.0));
            let shift = clip_frames(l, tempo, Tick(start), at, sample_rate);
            r.source_offset = SamplePos((l.source_offset.0 as i64 + shift).max(0) as u64);
            warp_from(r, at, shift, sample_rate);
            r.start = at;
            r.length = Tick(end - at.0);
            r.fade_in = Tick(0);
            r.fade_out = Tick(r.fade_out.0.min(r.length.0));
        }
        (Clip::Midi(l), Clip::Midi(r)) => {
            let cut = at.0 - start;
            l.length = Tick(cut);
            l.notes.retain(|n| n.start.0 < cut);
            for n in &mut l.notes {
                n.cut(Tick(cut - n.start.0));
            }
            r.start = at;
            r.length = Tick(end - at.0);
            r.notes.retain(|n| n.start.0 >= cut);
            for n in &mut r.notes {
                n.start = Tick(n.start.0 - cut);
            }
            let (before, after) = split_cc(&l.cc, cut);
            l.cc = before;
            r.cc = after;
        }
        _ => return None,
    }
    Some((left, right))
}

/// The file tempo to warp a loop of `file` BPM with in a song of `song` BPM: doubled or halved
/// when the loop would otherwise be stretched to more than one and a half times or less than
/// two thirds of its length (half and double tempo cannot be told apart by ear).
pub fn loop_tempo(file: f64, song: f64) -> f64 {
    if (1.0 / 1.5..=1.5).contains(&(file / song)) {
        return file;
    }
    let far = |b: f64| (b / song).ln().abs();
    [0.25, 0.5, 1.0, 2.0, 4.0]
        .map(|k| file * k)
        .into_iter()
        .min_by(|a, b| far(*a).total_cmp(&far(*b)))
        .unwrap_or(file)
}

/// `a` with warp switched on at file tempo `bpm` (or off with `None`), keeping the audio
/// it covers: at the song tempo at the clip switching on changes nothing audible, and
/// another file tempo scales the clip's length so it still ends at the same audio.
pub fn with_warp(a: &AudioClip, bpm: Option<f64>, tempo: &TempoMap, sample_rate: f64) -> AudioClip {
    let mut c = a.clone();
    let end = Tick(a.start.0 + a.length.0);
    let frames = clip_frames(a, tempo, a.start, end, sample_rate) as f64;
    c.warp = bpm.map(|bpm| {
        let bpm = bpm.clamp(20.0, 999.0);
        a.warp
            .as_ref()
            .map_or_else(|| Warp::new(bpm), |w| w.with_bpm(bpm))
    });
    let new_end = clip_tick_after(&c, tempo, a.start, frames, sample_rate);
    c.length = Tick((new_end.0 - a.start.0).max(1));
    c.fade_in = c.fade_in.min(c.length);
    c.fade_out = c.fade_out.min(Tick(c.length.0 - c.fade_in.0));
    c
}

/// `a` warped: as it is, or switched on at the song's tempo, which changes nothing audible.
pub fn warping(a: &AudioClip, tempo: &TempoMap, sample_rate: f64) -> AudioClip {
    if a.warp.is_some() {
        return a.clone();
    }
    with_warp(a, Some(tempo.bpm_at(a.start.0 as f64)), tempo, sample_rate)
}

/// Draws the hits of the warped clip `a` (seconds after its start, in order) to the grid
/// `snap`, `strength` (0..1) of the way.
pub fn quantize_hits(a: &mut AudioClip, hits: &[f64], snap: Snap, strength: f64, meter: &Meter) {
    let (start, length) = (a.start.0 as f64, a.length.0 as f64);
    let Some(w) = &mut a.warp else {
        return;
    };
    let inside = |h: &f64| (0.0..length).contains(&w.tick_at(*h));
    let hits: Vec<f64> = hits.iter().copied().filter(inside).collect();
    w.quantize(&hits, strength, |t| {
        snap.round(start + t, meter).0 as f64 - start
    });
}

/// Controller changes of a clip cut at `cut` (clip ticks): those before it, and those
/// from it on moved to start at 0, led by the last value each controller had before the
/// cut (so a held sustain pedal or mod wheel carries over).
fn split_cc(cc: &[CcEvent], cut: i64) -> (Vec<CcEvent>, Vec<CcEvent>) {
    let before: Vec<CcEvent> = cc.iter().filter(|e| e.tick.0 < cut).copied().collect();
    let mut after: Vec<CcEvent> = Vec::new();
    for e in &before {
        let key = (e.controller, e.channel);
        after.retain(|x| (x.controller, x.channel) != key);
        after.push(CcEvent {
            tick: Tick(0),
            ..*e
        });
    }
    // A change exactly at the cut replaces the carried value.
    after.retain(|x| {
        !cc.iter()
            .any(|e| e.tick.0 == cut && (e.controller, e.channel) == (x.controller, x.channel))
    });
    after.extend(cc.iter().filter(|e| e.tick.0 >= cut).map(|e| CcEvent {
        tick: Tick(e.tick.0 - cut),
        ..*e
    }));
    after.sort_by_key(|e| e.tick);
    (before, after)
}

/// One MIDI clip made of `clips` (of one track), from the first start to the last end,
/// with the notes and controller changes that play inside their own clip. `None` for
/// fewer than two clips.
pub fn consolidate_midi(clips: &[&MidiClip], id: musiton_core::ids::ClipId) -> Option<MidiClip> {
    if clips.len() < 2 {
        return None;
    }
    let start = clips.iter().map(|c| c.start.0).min()?;
    let end = clips.iter().map(|c| c.start.0 + c.length.0).max()?;
    let mut out = MidiClip {
        id,
        start: Tick(start),
        length: Tick(end - start),
        notes: Vec::new(),
        cc: Vec::new(),
        link: None,
        accompany: None,
    };
    for c in clips {
        let shift = c.start.0 - start;
        let len = c.length.0;
        out.notes
            .extend(c.notes.iter().filter(|n| n.start.0 < len).map(|n| {
                let mut n = *n;
                n.cut(Tick(len - n.start.0));
                n.start = Tick(n.start.0 + shift);
                n
            }));
        out.cc
            .extend(c.cc.iter().filter(|e| e.tick.0 < len).map(|e| {
                let mut e = *e;
                e.tick = Tick(e.tick.0 + shift);
                e
            }));
    }
    out.notes.sort_by_key(|n| (n.start, n.pitch));
    out.cc.sort_by_key(|e| e.tick);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AudioClip;
    use musiton_core::ids::{AssetId, ClipId};
    use musiton_core::PPQ;

    const SR: f64 = 48_000.0;

    fn audio(start: i64, len: i64, offset: u64) -> Clip {
        Clip::Audio(AudioClip {
            id: ClipId(1),
            asset: AssetId(1),
            start: Tick(start),
            length: Tick(len),
            source_offset: SamplePos(offset),
            ..AudioClip::default()
        })
    }

    fn a(c: &Clip) -> &AudioClip {
        match c {
            Clip::Audio(a) => a,
            Clip::Midi(_) => panic!("not audio"),
        }
    }

    #[test]
    fn a_loop_is_never_stretched_to_half_speed() {
        assert_eq!(loop_tempo(70.0, 150.0), 140.0);
        assert_eq!(loop_tempo(174.0, 90.0), 87.0);
        assert_eq!(loop_tempo(160.0, 112.0), 160.0);
        // An 85 BPM loop heard as 170 in a song of 85.
        assert_eq!(loop_tempo(170.0, 85.0), 85.0);
    }

    #[test]
    fn repeats_fill_the_dragged_length() {
        let tempo = TempoMap::constant(120.0);
        let c = audio(PPQ * 4, PPQ * 4, 100);
        // Two and a half more lengths: two whole copies and a half one.
        let r = repeats(&c, Tick(PPQ * 18), &tempo, SR);
        assert_eq!(r.len(), 3);
        assert_eq!(r[0].start(), Tick(PPQ * 8));
        assert_eq!(r[1].start(), Tick(PPQ * 12));
        assert_eq!(r[2].start(), Tick(PPQ * 16));
        assert_eq!(r[2].length(), Tick(PPQ * 2));
        assert!(r.iter().all(|x| a(x).source_offset == SamplePos(100)));
        assert!(repeats(&c, Tick(PPQ * 8), &tempo, SR).is_empty());
    }

    #[test]
    fn move_snaps_start() {
        let c = audio(3840, 960, 0);
        let s = &Meter::default();
        assert_eq!(moved(&c, 1000.0, Snap::Bar, s).start(), Tick(3840));
        assert_eq!(moved(&c, 2500.0, Snap::Bar, s).start(), Tick(7680));
        assert_eq!(moved(&c, -9999.0, Snap::Off, s).start(), Tick(0));
    }

    #[test]
    fn trim_start_keeps_audio_in_place() {
        let tempo = TempoMap::constant(120.0);
        let c = audio(PPQ * 4, PPQ * 4, 0);
        // Moving the left edge one beat right skips one beat (24 000 frames) of audio.
        let t = trimmed_start(&c, PPQ as f64, Snap::Off, &Meter::default(), &tempo, SR);
        assert_eq!(a(&t).start, Tick(PPQ * 5));
        assert_eq!(a(&t).length, Tick(PPQ * 3));
        assert_eq!(a(&t).source_offset, SamplePos(24_000));
        // Can't extend before the file start.
        let t = trimmed_start(&c, -(PPQ as f64), Snap::Off, &Meter::default(), &tempo, SR);
        assert_eq!(a(&t).start, Tick(PPQ * 4));
        assert_eq!(a(&t).source_offset, SamplePos(0));
    }

    #[test]
    fn trim_end_stops_at_file_end() {
        let tempo = TempoMap::constant(120.0);
        let c = audio(0, PPQ, 0);
        let t = trimmed_end(
            &c,
            100.0 * PPQ as f64,
            Snap::Off,
            &Meter::default(),
            &tempo,
            SR,
            Some(48_000),
        );
        assert_eq!(a(&t).length, Tick(2 * PPQ));
        let t = trimmed_end(
            &c,
            -10.0 * PPQ as f64,
            Snap::Off,
            &Meter::default(),
            &tempo,
            SR,
            None,
        );
        assert_eq!(a(&t).length, Tick(MIN_CLIP_TICKS));
    }

    #[test]
    fn fades_are_clamped() {
        let c = audio(1000, 2000, 0);
        assert_eq!(a(&with_fade_in(&c, 1500.0)).fade_in, Tick(500));
        assert_eq!(a(&with_fade_in(&c, 99_999.0)).fade_in, Tick(2000));
        let both = with_fade_out(&with_fade_in(&c, 2500.0), 2000.0);
        assert_eq!(a(&both).fade_out, Tick(500));
        assert_eq!(a(&with_fade_out(&c, 0.0)).fade_out, Tick(2000));
    }

    #[test]
    fn split_audio_continues_seamlessly() {
        let tempo = TempoMap::constant(120.0);
        let c = audio(0, 4 * PPQ, 1000);
        let (l, r) = split(&c, Tick(PPQ), ClipId(2), &tempo, SR).unwrap();
        assert_eq!(a(&l).length, Tick(PPQ));
        assert_eq!(a(&r).start, Tick(PPQ));
        assert_eq!(a(&r).length, Tick(3 * PPQ));
        assert_eq!(a(&r).source_offset, SamplePos(1000 + 24_000));
        assert_eq!(r.id(), ClipId(2));
        assert!(split(&c, Tick(5 * PPQ), ClipId(3), &tempo, SR).is_none());
    }

    #[test]
    fn warping_keeps_the_audio_and_a_file_tempo_sets_the_length() {
        // 8 beats of a 100 BPM file last 4.8 s: 9.6 beats of a 120 BPM song.
        let tempo = TempoMap::constant(120.0);
        let c = a(&audio(0, 96 * PPQ / 10, 0)).clone();
        let on = with_warp(&c, Some(120.0), &tempo, SR);
        assert_eq!(on.length, c.length);
        let at_100 = with_warp(&on, Some(100.0), &tempo, SR);
        assert_eq!(at_100.length, Tick(8 * PPQ));
        let off = with_warp(&at_100, None, &tempo, SR);
        assert_eq!((off.warp, off.length), (None, c.length));
    }

    #[test]
    fn consolidated_midi_keeps_the_notes_that_play() {
        let note = |start: i64, len: i64, pitch: u8| crate::Note {
            pitch,
            velocity: 100,
            start: Tick(start),
            length: Tick(len),
            channel: 0,
            lyric: Default::default(),
            bend: Default::default(),
            skip: 0,
            shade: Default::default(),
        };
        let a = MidiClip {
            id: ClipId(1),
            start: Tick(PPQ),
            length: Tick(PPQ),
            notes: vec![note(0, 2 * PPQ, 60), note(PPQ, 10, 61)],
            cc: Vec::new(),
            link: None,
            accompany: None,
        };
        let b = MidiClip {
            id: ClipId(2),
            start: Tick(4 * PPQ),
            length: Tick(PPQ),
            notes: vec![note(0, 10, 62)],
            cc: Vec::new(),
            link: None,
            accompany: None,
        };
        assert!(consolidate_midi(&[&a], ClipId(3)).is_none());
        let c = consolidate_midi(&[&b, &a], ClipId(3)).unwrap();
        assert_eq!((c.start, c.length), (Tick(PPQ), Tick(4 * PPQ)));
        let notes: Vec<(i64, i64, u8)> = c
            .notes
            .iter()
            .map(|n| (n.start.0, n.length.0, n.pitch))
            .collect();
        // The note past the end of its clip is gone, the long one is cut at the clip end.
        assert_eq!(notes, [(0, PPQ, 60), (3 * PPQ, 10, 62)]);
    }

    fn pedal(tick: i64, value: u8) -> CcEvent {
        CcEvent {
            tick: Tick(tick),
            controller: 64,
            value,
            channel: 0,
        }
    }

    fn midi_with_pedal() -> Clip {
        Clip::Midi(MidiClip {
            id: ClipId(1),
            start: Tick(0),
            length: Tick(3840),
            notes: Vec::new(),
            cc: vec![pedal(0, 127), pedal(3000, 0)],
            link: None,
            accompany: None,
        })
    }

    #[test]
    fn splitting_a_midi_clip_splits_its_controller_changes() {
        let tempo = TempoMap::constant(120.0);
        let (l, r) = split(&midi_with_pedal(), Tick(1920), ClipId(2), &tempo, 48_000.0).unwrap();
        let (Clip::Midi(l), Clip::Midi(r)) = (l, r) else {
            panic!("midi");
        };
        assert_eq!(l.cc, [pedal(0, 127)]);
        // The pedal is still down at the cut and comes up 1080 ticks into the right half.
        assert_eq!(r.cc, [pedal(0, 127), pedal(1080, 0)]);
    }

    #[test]
    fn trimming_a_midi_clip_keeps_controllers_in_time() {
        let tempo = TempoMap::constant(120.0);
        let meter = Meter::constant(musiton_core::TimeSig::new(4, 4));
        let c = trimmed_start(
            &midi_with_pedal(),
            960.0,
            Snap::Off,
            &meter,
            &tempo,
            48_000.0,
        );
        let Clip::Midi(m) = c else {
            panic!("midi");
        };
        assert_eq!(m.start, Tick(960));
        assert_eq!(m.cc, [pedal(0, 127), pedal(2040, 0)]);
    }

    #[test]
    fn a_tiny_clip_at_the_song_start_can_be_trimmed_without_a_crash() {
        let tempo = TempoMap::constant(120.0);
        let meter = Meter::constant(musiton_core::TimeSig::new(4, 4));
        let tiny = Clip::Midi(MidiClip {
            id: ClipId(1),
            start: Tick(0),
            length: Tick(10),
            notes: Vec::new(),
            cc: Vec::new(),
            link: None,
            accompany: None,
        });
        let c = trimmed_start(&tiny, 5.0, Snap::Off, &meter, &tempo, 48_000.0);
        assert_eq!(c, tiny);
    }
}
