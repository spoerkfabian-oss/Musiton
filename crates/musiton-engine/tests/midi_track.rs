//! MidiTrack: clip notes and live MIDI become sample-accurate events for the instrument.

use std::sync::{Arc, Mutex};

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
                metronome: false,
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
    assert_eq!(got.len(), 2);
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
