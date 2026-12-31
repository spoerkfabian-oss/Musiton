//! MidiTrack: clip notes and live MIDI become sample-accurate events for the instrument.

use std::sync::{Arc, Mutex};

use musiton_core::bend::{BendPoint, NoteBend, Vibrato};
use musiton_core::{MeterSegment, TempoMap, Tick, PPQ};
use musiton_engine::node::{AudioIo, AudioNode, Event, EventKind, ProcessContext};
use musiton_engine::nodes::{MidiNote, MidiTrack, RecMidi, MIDI_TRACK_LIVE};

/// Records every event it receives as (absolute sample, kind).
/// Logs the events it gets, except the all-notes-off every new track starts with (checked
/// in `a_new_track_first_switches_every_note_off`).
struct Spy(Arc<Mutex<Vec<(u64, EventKind)>>>, bool);

impl AudioNode for Spy {
    fn num_inputs(&self) -> usize {
        0
    }
    fn num_outputs(&self) -> usize {
        2
    }
    fn prepare(&mut self, _: f32, _: usize) {}
    fn process(&mut self, ctx: &ProcessContext, _io: &mut AudioIo, events: &[Event]) {
        let mut log = self.0.lock().unwrap();
        for e in events {
            if !std::mem::replace(&mut self.1, true) && e.kind == EventKind::AllNotesOff {
                continue;
            }
            log.push((ctx.sample_pos + u64::from(e.offset), e.kind));
        }
    }
    fn reset(&mut self) {}
}

fn note(start: i64, len: i64, key: u8) -> MidiNote {
    MidiNote {
        start: Tick(start),
        end: Tick(start + len),
        key,
        vel: 0.8,
        ch: 0,
        bend: Default::default(),
        skip: 0,
        shade: Default::default(),
    }
}

struct Run {
    playing: bool,
    pos: u64,
    frames: usize,
    live: Vec<Event>,
    recording: bool,
}

fn run(track: &mut MidiTrack, runs: &[Run], block: usize) {
    let tempo = TempoMap::constant(120.0);
    track.prepare(48_000.0, block);
    let mut outs = vec![vec![0.0; block]; 2];
    for r in runs {
        let mut done = 0;
        while done < r.frames {
            let n = block.min(r.frames - done);
            let live: &[Event] = if done == 0 { &r.live } else { &[] };
            let ctx = ProcessContext {
                sample_rate: 48_000.0,
                frames: n,
                playing: r.playing,
                sample_pos: r.pos + if r.playing { done as u64 } else { 0 },
                tempo: &tempo,
                meter: MeterSegment::default(),
                key: None,
                metronome: None,
                inputs: &[],
                recording: r.recording,
                punch: None,
                live_midi: live,
            };
            track.process(&ctx, &mut AudioIo::new(&[], &mut outs, n), &[]);
            done += n;
        }
    }
}

#[test]
fn clip_notes_hit_exact_samples() {
    let log = Arc::new(Mutex::new(Vec::new()));
    // Beat 2 = sample 24 000, half a beat long; then beat 3.
    let notes = vec![note(PPQ, PPQ / 2, 60), note(2 * PPQ, PPQ, 64)];
    let mut t = MidiTrack::new(notes, Box::new(Spy(log.clone(), false)), None);
    run(
        &mut t,
        &[Run {
            playing: true,
            pos: 0,
            frames: 96_000,
            live: vec![],
            recording: false,
        }],
        333,
    );
    let log = log.lock().unwrap();
    assert_eq!(
        *log,
        vec![
            (
                24_000,
                EventKind::NoteOn {
                    ch: 0,
                    key: 60,
                    vel: 0.8
                }
            ),
            (36_000, EventKind::NoteOff { ch: 0, key: 60 }),
            (
                48_000,
                EventKind::NoteOn {
                    ch: 0,
                    key: 64,
                    vel: 0.8
                }
            ),
            (72_000, EventKind::NoteOff { ch: 0, key: 64 }),
        ]
    );
}

#[test]
fn stop_and_jumps_release_notes_and_live_input_reaches_the_instrument() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut t = MidiTrack::new(
        vec![note(0, 8 * PPQ, 60)],
        Box::new(Spy(log.clone(), false)),
        None,
    );
    t.set_param(MIDI_TRACK_LIVE, 1.0);
    let live = vec![Event {
        offset: 0,
        kind: EventKind::NoteOn {
            ch: 0,
            key: 72,
            vel: 1.0,
        },
    }];
    run(
        &mut t,
        &[
            Run {
                playing: true,
                pos: 0,
                frames: 1024,
                live: vec![],
                recording: false,
            },
            Run {
                playing: false,
                pos: 1024,
                frames: 512,
                live: live.clone(),
                recording: false,
            },
            Run {
                playing: true,
                pos: 50_000,
                frames: 512,
                live: vec![],
                recording: false,
            },
        ],
        256,
    );
    let log = log.lock().unwrap();
    let kinds: Vec<EventKind> = log.iter().map(|e| e.1).collect();
    assert_eq!(
        kinds,
        vec![
            EventKind::NoteOn {
                ch: 0,
                key: 60,
                vel: 0.8
            },
            EventKind::AllNotesOff,
            EventKind::NoteOn {
                ch: 0,
                key: 72,
                vel: 1.0
            },
            // Playing again inside the held note starts it again (chased).
            EventKind::NoteOn {
                ch: 0,
                key: 60,
                vel: 0.8
            },
        ]
    );
    assert_eq!(log.last().map(|e| e.0), Some(50_000), "at the new position");
}

#[test]
fn live_notes_are_recorded_with_their_position() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let (tx, mut rx) = rtrb::RingBuffer::<RecMidi>::new(64);
    let mut t = MidiTrack::new(vec![], Box::new(Spy(log, false)), Some(tx));
    t.set_param(MIDI_TRACK_LIVE, 1.0);
    let on = Event {
        offset: 0,
        kind: EventKind::NoteOn {
            ch: 0,
            key: 50,
            vel: 0.5,
        },
    };
    let off = Event {
        offset: 0,
        kind: EventKind::NoteOff { ch: 0, key: 50 },
    };
    run(
        &mut t,
        &[
            Run {
                playing: true,
                pos: 1000,
                frames: 256,
                live: vec![on],
                recording: true,
            },
            Run {
                playing: true,
                pos: 1256,
                frames: 256,
                live: vec![off],
                recording: true,
            },
            Run {
                playing: true,
                pos: 1512,
                frames: 256,
                live: vec![on],
                recording: false,
            },
        ],
        256,
    );
    let got: Vec<RecMidi> = std::iter::from_fn(|| rx.pop().ok()).collect();
    let recorded: Vec<bool> = got.iter().map(|e| e.recorded).collect();
    assert_eq!(recorded, [true, true, false]);
    let clock: Vec<u64> = got.iter().map(|e| e.clock).collect();
    assert_eq!(clock, [0, 256, 512]);
    assert_eq!((got[0].pos, got[0].kind), (1000, on.kind));
    assert_eq!((got[1].pos, got[1].kind), (1256, off.kind));
}

#[test]
fn new_notes_replace_old_ones_without_resetting_and_release_held_notes() {
    use musiton_engine::nodes::MidiNotes;
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut t = MidiTrack::new(
        vec![note(0, 4 * PPQ, 60)],
        Box::new(Spy(log.clone(), false)),
        None,
    );
    run(
        &mut t,
        &[Run {
            playing: true,
            pos: 0,
            frames: 512,
            live: vec![],
            recording: false,
        }],
        256,
    );
    // Note 60 is sounding; replace the notes with one at beat 2.
    let old = t
        .receive(Box::new(MidiNotes::new(
            vec![note(PPQ, PPQ, 67)],
            Vec::new(),
        )))
        .unwrap();
    assert!(old.downcast::<MidiNotes>().is_ok());
    run(
        &mut t,
        &[Run {
            playing: true,
            pos: 512,
            frames: 30_000,
            live: vec![],
            recording: false,
        }],
        256,
    );
    let kinds: Vec<EventKind> = log.lock().unwrap().iter().map(|e| e.1).collect();
    assert_eq!(
        kinds,
        vec![
            EventKind::NoteOn {
                ch: 0,
                key: 60,
                vel: 0.8
            },
            EventKind::NoteOff { ch: 0, key: 60 },
            EventKind::NoteOn {
                ch: 0,
                key: 67,
                vel: 0.8
            },
        ]
    );
    // Unknown data is handed back untouched.
    assert!(t.receive(Box::new(5u32)).is_some());
}

#[test]
fn controller_changes_play_sample_accurately_and_are_chased_after_a_jump() {
    use musiton_engine::nodes::MidiCc;
    let cc = |tick: i64, cc: u8, val: f32| MidiCc {
        tick: Tick(tick),
        cc,
        val,
        ch: 0,
    };
    let log = Arc::new(Mutex::new(Vec::new()));
    // 120 BPM: one beat = 24 000 samples. Mod wheel at beat 1 and 2, sustain at beat 3.
    let mut t = MidiTrack::new(vec![], Box::new(Spy(log.clone(), false)), None).with_ccs(vec![
        cc(2 * PPQ, 1, 0.9),
        cc(PPQ, 1, 0.4),
        cc(3 * PPQ, 64, 1.0),
    ]);
    let play = |pos: u64, frames: usize| Run {
        playing: true,
        pos,
        frames,
        live: vec![],
        recording: false,
    };
    let ccs = |log: &Arc<Mutex<Vec<(u64, EventKind)>>>| -> Vec<(u64, u8, f32)> {
        log.lock()
            .unwrap()
            .drain(..)
            .filter_map(|(at, k)| match k {
                EventKind::Cc { cc, val, .. } => Some((at, cc, val)),
                _ => None,
            })
            .collect()
    };
    // From the start: each change arrives on its exact sample, in time order.
    run(&mut t, &[play(0, 60_000)], 256);
    assert_eq!(ccs(&log), [(24_000, 1, 0.4), (48_000, 1, 0.9)]);

    // Jump into the middle of beat 1: the mod wheel is chased to 0.4 at once.
    run(&mut t, &[play(30_000, 256)], 256);
    assert_eq!(ccs(&log), [(30_000, 1, 0.4)]);

    // Jump past everything: both controllers get their last values.
    run(&mut t, &[play(100_000, 256)], 256);
    assert_eq!(ccs(&log), [(100_000, 1, 0.9), (100_000, 64, 1.0)]);

    // Jump back to the start: controllers the clips moved return to their defaults
    // (otherwise the pedal would stay down), then play normally.
    run(&mut t, &[play(0, 256)], 256);
    assert_eq!(ccs(&log), [(0, 1, 0.0), (0, 64, 0.0)]);
}

#[test]
fn late_in_a_long_song_only_the_notes_around_the_block_play() {
    // 4000 short notes (one per beat) and one note held from beat 10 to beat 3000.
    let mut notes: Vec<MidiNote> = (0..4000).map(|b| note(b * PPQ, PPQ / 4, 60)).collect();
    notes.push(note(10 * PPQ, 2990 * PPQ, 48));
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut t = MidiTrack::new(notes, Box::new(Spy(log.clone(), false)), None);
    // Start at beat 2000 (sample 24 000 000 at 120 BPM) and play one beat.
    let start = 2000 * 24_000;
    run(
        &mut t,
        &[Run {
            playing: true,
            pos: start,
            frames: 24_000,
            live: vec![],
            recording: false,
        }],
        256,
    );
    let ons: Vec<(u64, u8)> = log
        .lock()
        .unwrap()
        .iter()
        .filter_map(|(at, k)| match k {
            EventKind::NoteOn { key, .. } => Some((*at, *key)),
            _ => None,
        })
        .collect();
    // The held note is picked up at the start, then the note of beat 2000 plays.
    assert!(ons.contains(&(start, 48)), "{ons:?}");
    assert!(ons.contains(&(start, 60)), "{ons:?}");
    assert_eq!(ons.len(), 2, "{ons:?}");
}

#[test]
fn a_new_track_first_switches_every_note_off() {
    // A rebuild hands a plugin instrument to the new track with notes still sounding.
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut t = MidiTrack::new(Vec::new(), Box::new(Spy(log.clone(), true)), None);
    run(
        &mut t,
        &[Run {
            playing: false,
            pos: 0,
            frames: 512,
            live: vec![],
            recording: false,
        }],
        256,
    );
    assert_eq!(*log.lock().unwrap(), vec![(0, EventKind::AllNotesOff)]);
}

#[test]
fn notes_with_a_chance_are_left_out_in_some_rounds_and_never_hang() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut maybe = note(0, PPQ / 2, 60);
    maybe.skip = 75;
    // Two notes of one key: the end of a note left out must not cut the other.
    let notes = vec![maybe, note(PPQ / 4, PPQ / 2, 60)];
    let round = || Run {
        playing: true,
        pos: 0,
        frames: 24_000,
        live: vec![],
        recording: false,
    };
    let stopped = || Run {
        playing: false,
        ..round()
    };
    let mut rounds = Vec::new();
    let mut t = MidiTrack::new(notes, Box::new(Spy(log.clone(), false)), None);
    for k in 0..401 {
        if k == 400 {
            run(&mut t, &[stopped()], 256);
        }
        log.lock().unwrap().clear();
        run(&mut t, &[round()], 256);
        let count = |on: bool| {
            let log = log.lock().unwrap();
            let is = |e: &&(u64, EventKind)| match e.1 {
                EventKind::NoteOn { .. } => on,
                EventKind::NoteOff { .. } => !on,
                _ => false,
            };
            log.iter().filter(is).count()
        };
        assert_eq!(count(true), count(false), "round {k}");
        rounds.push(count(true) == 2);
    }
    let played = rounds[..400].iter().filter(|p| **p).count();
    assert!((70..130).contains(&played), "{played} of 400");
    // From the start again: the same notes as the first time.
    assert_eq!(rounds[400], rounds[0]);
}

#[test]
fn pan_and_filter_of_a_note_follow_its_start() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut n = note(PPQ, PPQ, 60);
    n.shade = musiton_core::shade::NoteShade { pan: -40, tone: 7 };
    let mut t = MidiTrack::new(
        vec![note(0, PPQ, 62), n],
        Box::new(Spy(log.clone(), false)),
        None,
    );
    let play = Run {
        playing: true,
        pos: 0,
        frames: 30_000,
        live: vec![],
        recording: false,
    };
    run(&mut t, &[play], 256);
    let log = log.lock().unwrap();
    let at = log
        .iter()
        .position(|e| matches!(e.1, EventKind::Shade { .. }))
        .unwrap();
    let (ch, key, shade) = (0, 60, n.shade);
    assert_eq!(log[at], (24_000, EventKind::Shade { ch, key, shade }));
    assert!(matches!(
        log[at - 1],
        (24_000, EventKind::NoteOn { key: 60, .. })
    ));
    let shades = log
        .iter()
        .filter(|e| matches!(e.1, EventKind::Shade { .. }));
    assert_eq!(shades.count(), 1);
}

/// Plays one note of a beat (24 000 samples) from `start` on, in blocks of `block`.
fn bent(bend: NoteBend, start: u64, block: usize) -> Vec<(u64, EventKind)> {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut bent = note(0, PPQ, 60);
    bent.bend = bend;
    let mut t = MidiTrack::new(vec![bent], Box::new(Spy(log.clone(), false)), None);
    let play = Run {
        playing: true,
        pos: start,
        frames: 30_000,
        live: vec![],
        recording: false,
    };
    run(&mut t, &[play], block);
    let log = log.lock().unwrap();
    log.clone()
}

/// Down a tone at the start, on the key from the middle on, with vibrato in the last quarter.
fn slide() -> NoteBend {
    let mut bend = NoteBend::new(&[
        BendPoint { at: 0, cents: -200 },
        BendPoint { at: 500, cents: 0 },
    ]);
    bend.vibrato = Vibrato {
        cents: 50,
        rate: 50,
        from: 750,
    };
    bend
}

fn tunes(log: &[(u64, EventKind)]) -> Vec<(u64, f32)> {
    let tune = |&(at, kind): &(u64, EventKind)| match kind {
        EventKind::Tune {
            ch: 0,
            key: 60,
            semis,
        } => Some((at, semis)),
        _ => None,
    };
    log.iter().filter_map(tune).collect()
}

#[test]
fn a_bent_note_sends_its_pitch_every_64_samples_at_any_block_size() {
    let log = bent(slide(), 0, 256);
    assert!(matches!(log[0], (0, EventKind::NoteOn { key: 60, .. })));
    assert_eq!(
        log[1],
        (
            0,
            EventKind::Tune {
                ch: 0,
                key: 60,
                semis: -2.0
            }
        )
    );
    let end = log
        .iter()
        .position(|e| matches!(e.1, EventKind::NoteOff { .. }));
    assert_eq!(end, Some(log.len() - 1), "nothing after the note's end");
    let tunes = tunes(&log);
    assert!(tunes.iter().all(|t| t.0 % 64 == 0), "{tunes:?}");
    let at = |wanted: u64| {
        let last = tunes.iter().rev().find(|t| t.0 <= wanted);
        last.expect("no pitch yet").1
    };
    // Up without a step back, then on the key, then the vibrato.
    let rising: Vec<f32> = tunes.iter().filter(|t| t.0 < 12_000).map(|t| t.1).collect();
    assert!(rising.windows(2).all(|w| w[0] <= w[1]), "{rising:?}");
    assert!((-1.7..-0.3).contains(&at(6_000)), "{}", at(6_000));
    assert!(at(15_000).abs() < 1e-3, "{}", at(15_000));
    let wobble = tunes.iter().filter(|t| t.0 > 18_000).map(|t| t.1);
    let (lo, hi) = wobble.fold((0.0_f32, 0.0_f32), |(l, h), s| (l.min(s), h.max(s)));
    assert!(hi > 0.15 && hi <= 0.51 && lo >= -0.51, "{lo} … {hi}");
    for block in [1, 64, 333, 1_024] {
        assert_eq!(log, bent(slide(), 0, block), "at block {block}");
    }
}

#[test]
fn playing_from_the_middle_of_a_bent_note_starts_at_its_pitch_there() {
    let whole = tunes(&bent(slide(), 0, 256));
    let from = 6_016;
    let log = bent(slide(), from, 256);
    assert!(matches!(log[0], (6_016, EventKind::NoteOn { key: 60, .. })));
    let rest: Vec<(u64, f32)> = whole.into_iter().filter(|t| t.0 >= from).collect();
    assert_eq!(tunes(&log), rest);
}

#[test]
fn a_plain_note_sends_no_pitch() {
    assert_eq!(bent(NoteBend::default(), 0, 256).len(), 2);
}
