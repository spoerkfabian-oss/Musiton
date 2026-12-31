use super::*;
use crate::{ChordMark, MidiClip, Note, Track, TrackKind};
use musiton_core::ids::ClipId;
use musiton_core::scale::{KeyMark, SongKeys};
use musiton_core::MeterChange;

/// A song with one track of (key, start, length) in ticks.
pub(super) fn song(notes: &[(u8, i64, i64)]) -> Project {
    let notes: Vec<Note> = notes
        .iter()
        .map(|&(pitch, start, length)| Note {
            pitch,
            velocity: 100,
            start: Tick(start),
            length: Tick(length),
            channel: 0,
            lyric: Default::default(),
            bend: Default::default(),
            skip: 0,
            shade: Default::default(),
        })
        .collect();
    let end = notes.iter().map(|n| n.start.0 + n.length.0).max();
    let mut p = Project::default();
    p.tracks.push(Track {
        id: TrackId(1),
        name: "Lead".into(),
        kind: TrackKind::Instrument,
        clips: vec![Clip::Midi(MidiClip {
            id: ClipId(2),
            start: Tick(0),
            length: Tick(end.unwrap_or(1)),
            notes,
            cc: Vec::new(),
            accompany: None,
            link: None,
        })],
        ..Track::default()
    });
    p
}

fn written(p: &Project) -> Score {
    let score = Score::of(p, TrackId(1), &ScoreOptions::default()).unwrap();
    // The leading voice of every staff fills its bar exactly.
    for m in &score.measures {
        for staff in &m.staves {
            let mut at = 0;
            let leading = staff.iter().find(|v| !v.is_empty()).unwrap();
            for e in leading {
                assert_eq!(e.pos, at, "bar {}: {leading:?}", m.number);
                at += e.len;
            }
            assert_eq!(at, m.sig.ticks_per_bar(), "bar {}", m.number);
        }
    }
    score
}

/// The first voice of a bar as text: "q" quarter, "q." dotted, "r" before a rest, "~" tied
/// to the next, "3" triplet.
fn text(score: &Score, bar: usize, staff: usize) -> String {
    let one = |e: &Event| {
        let value = ["w", "h", "q", "e", "s", "t"][usize::from(e.value.power)];
        let rest = if e.is_rest() { "r" } else { "" };
        let dot = if e.value.dots > 0 { "." } else { "" };
        let tie = if e.heads.iter().any(|h| h.tie_to) {
            "~"
        } else {
            ""
        };
        let three = if e.triplet { "3" } else { "" };
        format!("{rest}{value}{dot}{three}{tie}")
    };
    let events = &score.measures[bar].staves[staff][0];
    events.iter().map(one).collect::<Vec<_>>().join(" ")
}

#[test]
fn played_notes_get_clean_values() {
    // Played a little early or late and not quite held.
    let p = song(&[
        (72, 15, 800),
        (74, 950, 410),
        (76, 1452, 400),
        (77, 1910, 1700),
    ]);
    let s = written(&p);
    assert_eq!(text(&s, 0, 0), "q e e h");
    assert_eq!(s.clefs, [Clef::Treble]);
}

#[test]
fn values_show_the_beats() {
    type Notes = [(u8, i64, i64)];
    let cases: [(&Notes, &str); 6] = [
        // Eighth, quarter, eighth stays a syncopation, but not over the middle of the bar.
        (
            &[(72, 0, 480), (72, 480, 960), (72, 1440, 2400)],
            "e q e~ h",
        ),
        (&[(72, 1440, 960)], "rq re e~ e re rq"),
        (
            &[(72, 0, 1440), (74, 1440, 480), (72, 1920, 1920)],
            "q. e h",
        ),
        (&[(72, 960, 1920), (72, 2880, 960)], "rq h q"),
        (&[(72, 0, 720), (72, 720, 240), (72, 960, 2880)], "e. s h."),
        (
            &[(72, 0, 240), (72, 240, 480), (72, 720, 240)],
            "s e s rq rh",
        ),
    ];
    for (notes, want) in cases {
        assert_eq!(text(&written(&song(notes)), 0, 0), want);
    }
}

#[test]
fn triplets_are_heard_per_beat() {
    let p = song(&[
        (72, 0, 320),
        (74, 325, 315),
        (76, 636, 320),
        (77, 960, 480),
        (76, 1440, 480),
        (74, 1920, 640),
        (72, 2560, 320),
        (72, 2880, 960),
    ]);
    let s = written(&p);
    assert_eq!(text(&s, 0, 0), "e3 e3 e3 e e q3 e3 q");
    assert_eq!(triplet_groups(&s.measures[0].staves[0][0]), [0..3, 5..7]);
    assert_eq!(
        beam_groups(&s.measures[0].staves[0][0], TimeSig::default()),
        [0..3, 3..5]
    );
}

#[test]
fn a_note_over_the_bar_line_is_tied_and_empty_bars_rest() {
    let s = written(&song(&[(72, 2880, 1920), (72, 3 * 3840, 3840)]));
    assert_eq!(text(&s, 0, 0), "rh rq q~");
    assert_eq!(text(&s, 1, 0), "q rq rh");
    assert!(s.measures[1].staves[0][0][0].heads[0].tie_from);
    assert!(s.measures[2].is_empty() && s.measures[2].staves[0][0][0].bar_rest);
    assert_eq!(text(&s, 3, 0), "w");
}

#[test]
fn compound_time_counts_in_dotted_quarters() {
    let mut p = song(&[
        (72, 0, 480),
        (74, 480, 480),
        (76, 960, 480),
        (77, 1440, 960),
    ]);
    p.time_sig = TimeSig::new(6, 8);
    let s = written(&p);
    assert_eq!(text(&s, 0, 0), "e e e q re");
    let beams = beam_groups(&s.measures[0].staves[0][0], p.time_sig);
    assert_eq!(beams, [Range { start: 0, end: 3 }]);
}

#[test]
fn odd_meters_and_changes_fill_their_bars() {
    for (num, den) in [
        (5, 4),
        (7, 8),
        (5, 8),
        (3, 8),
        (7, 16),
        (2, 2),
        (12, 8),
        (1, 32),
    ] {
        let notes: Vec<(u8, i64, i64)> = (0..40)
            .map(|i| (60 + (i * 7 % 12) as u8, i * 517, 130 + i * 37 % 900))
            .collect();
        let mut p = song(&notes);
        p.time_sig = TimeSig::new(num, den);
        p.meter_changes = vec![MeterChange {
            bar: 3,
            sig: TimeSig::new(3, 4),
        }];
        for shortest in [8, 16, 32] {
            let options = ScoreOptions {
                shortest,
                ..Default::default()
            };
            assert!(Score::of(&p, TrackId(1), &options).is_some());
        }
        written(&p);
    }
}

#[test]
fn accidentals_follow_the_key_and_the_bar() {
    // F major by its notes: B flat needs no sign, B natural does, and again the flat.
    let mut p = song(&[
        (65, 0, 960),
        (70, 960, 960),
        (71, 1920, 960),
        (70, 2880, 960),
        (70, 3840, 1920),
        (69, 5760, 1920),
    ]);
    p.keys = SongKeys::from(vec![KeyMark {
        tick: Tick(0),
        root: 5,
        scale: 0,
    }]);
    let s = written(&p);
    assert_eq!(s.measures[0].fifths, -1);
    let signs = |bar: usize| -> Vec<Option<i8>> {
        let events = &s.measures[bar].staves[0][0];
        events.iter().map(|e| e.heads[0].accidental).collect()
    };
    assert_eq!(signs(0), [None, None, Some(0), Some(-1)]);
    assert_eq!(signs(1), [None, None]);
}

#[test]
fn keys_and_spellings() {
    let scale = |root, kind| {
        let mark = KeyMark {
            tick: Tick(0),
            root,
            scale: kind,
        };
        fifths(&mark.scale().unwrap())
    };
    let kind = |name: &str| {
        let all = musiton_core::scale::SCALES.iter();
        all.clone()
            .position(|s| s.name.eq_ignore_ascii_case(name))
            .unwrap() as u8
    };
    for (root, want) in [(0, 0), (7, 1), (2, 2), (5, -1), (10, -2), (1, -5)] {
        assert_eq!(scale(root, kind("major")), want, "{root}");
    }
    for (root, want) in [(9, 0), (4, 1), (2, -1), (0, -3), (1, 4)] {
        assert_eq!(scale(root, kind("minor")), want, "{root}");
    }
    assert_eq!(scale(2, kind("dorian")), 0);
    let name = |pc, f| {
        let (letter, alter) = spelled(pc, f);
        letter_name(letter, alter)
    };
    assert_eq!((name(6, 0), name(10, 0)), ("F#".into(), "Bb".into()));
    assert_eq!((name(8, 0), name(3, 0)), ("G#".into(), "Eb".into()));
    assert_eq!((name(1, -4), name(11, -6)), ("Db".into(), "Cb".into()));
    for f in -7..=7 {
        for letter in 0..7 {
            let sharps = (0..7).filter(|l| signature(*l, f) != 0).count();
            assert_eq!(sharps, usize::from(f.unsigned_abs()), "{f} {letter}");
        }
        for pc in 0..12 {
            let (letter, alter) = spelled(pc, f);
            let natural = [0, 2, 4, 5, 7, 9, 11][letter as usize];
            assert_eq!((natural + i32::from(alter)).rem_euclid(12), i32::from(pc));
            assert_eq!(in_key(pc, f), signature(letter, f) == alter, "{f} {pc}");
        }
    }
}

#[test]
fn held_notes_under_a_melody_get_their_own_voice() {
    let s = written(&song(&[
        (60, 0, 3840),
        (72, 0, 960),
        (74, 960, 960),
        (76, 1920, 1920),
    ]));
    assert_eq!(text(&s, 0, 0), "q q h");
    let second = &s.measures[0].staves[0][1];
    assert_eq!((second.len(), second[0].len), (1, 3840));
    // A chord is one event.
    let s = written(&song(&[(60, 0, 960), (64, 0, 960), (67, 4, 950)]));
    assert_eq!(s.measures[0].staves[0][0][0].heads.len(), 3);
}

#[test]
fn staves_fit_the_range() {
    let clefs = |keys: &[u8]| {
        let notes: Vec<_> = (0..).zip(keys).map(|(i, k)| (*k, i * 960, 960)).collect();
        written(&song(&notes)).clefs
    };
    assert_eq!(clefs(&[60, 64, 67]), [Clef::Treble]);
    assert_eq!(clefs(&[45, 50, 43]), [Clef::Bass]);
    assert_eq!(clefs(&[28, 31, 33]), [Clef::BassDown]);
    assert_eq!(clefs(&[84, 88, 91]), [Clef::TrebleUp]);
    assert_eq!(clefs(&[36, 48, 60, 64, 72, 76]), [Clef::Treble, Clef::Bass]);
    let mut p = song(&[(36, 0, 100), (42, 480, 100), (38, 960, 100)]);
    p.tracks[0].name = "Drums".into();
    let s = written(&p);
    assert_eq!(s.clefs, [Clef::Percussion]);
    assert!(s.measures[0].staves[0][0][1].heads[0].cross);
}

#[test]
fn chords_and_lyrics_stand_over_and_under_their_notes() {
    let mut p = song(&[(68, 0, 1920), (70, 1920, 1920)]);
    p.chords = vec![ChordMark::parse(Tick(0), "G#").unwrap()];
    p.keys = SongKeys::from(vec![KeyMark {
        tick: Tick(0),
        root: 8,
        scale: 0,
    }]);
    if let Clip::Midi(m) = &mut p.tracks[0].clips[0] {
        m.notes[0].lyric = crate::lyrics::Syllable::new("Hal-");
    }
    let s = written(&p);
    assert_eq!(s.measures[0].chords, [(0, "Ab".to_owned())]);
    assert_eq!(s.measures[0].staves[0][0][0].lyric, "Hal-");
    let bare = ScoreOptions {
        lyrics: false,
        chords: false,
        ..Default::default()
    };
    let s = Score::of(&p, TrackId(1), &bare).unwrap();
    assert!(s.measures[0].chords.is_empty());
    assert!(s.measures[0].staves[0][0][0].lyric.is_empty());
}

#[test]
fn a_note_rounded_to_the_end_of_the_song_stays() {
    let s = written(&song(&[(72, 0, 960), (74, 3835, 5)]));
    let last = s.measures[0].staves[0][0].last().unwrap();
    assert_eq!((last.pos, last.heads[0].pitch), (3600, 74));
}

#[test]
fn a_tied_note_keeps_its_voice() {
    // The low note begins under the held high one and goes on alone.
    let options = ScoreOptions {
        staves: Staves::Treble,
        ..Default::default()
    };
    let p = song(&[(76, 0, 3840), (60, 1920, 5760)]);
    let s = Score::of(&p, TrackId(1), &options).unwrap();
    let [first, second] = &s.measures[1].staves[0];
    assert!(first.is_empty() && second[0].heads[0].tie_from);
    assert!(s.measures[0].staves[0][1][0].heads[0].tie_to);
}

#[test]
fn drums_hit_together_share_a_stem() {
    let mut p = song(&[(36, 0, 960), (42, 0, 100), (42, 480, 100)]);
    p.tracks[0].name = "Drums".into();
    let s = written(&p);
    let [first, second] = &s.measures[0].staves[0];
    assert_eq!((first[0].heads.len(), second.len()), (2, 0));
    assert_eq!(text(&s, 0, 0), "e e rq rh");
}

#[test]
fn no_notes_no_score() {
    assert!(Score::of(&song(&[]), TrackId(1), &ScoreOptions::default()).is_none());
    assert!(Score::of(&Project::default(), TrackId(1), &ScoreOptions::default()).is_none());
}
