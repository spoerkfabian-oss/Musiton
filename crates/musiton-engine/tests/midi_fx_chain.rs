//! The MIDI-effect stage of a MidiTrack: block-size independence, the empty chain, bypass,
//! stop and loop jumps never leave a note sounding, and no allocation on the audio thread.

use std::sync::{Arc, Mutex};

use musiton_core::ids::ParamId;
use musiton_core::{MeterSegment, TempoMap, Tick, PPQ};
use musiton_engine::midi_fx::{
    midi_fx_param, steps_in_block, Clock, EventBuf, MidiEffect, NoteLedger, PendingQueue,
    MIDI_FX_BYPASS,
};
use musiton_engine::node::{AudioIo, AudioNode, Event, EventKind, ParamInfo, ProcessContext};
use musiton_engine::nodes::{MidiNote, MidiTrack, MIDI_TRACK_LIVE};
use musiton_engine::rt::{no_alloc, AllocDisabler};

#[global_allocator]
static ALLOC: AllocDisabler = AllocDisabler;

type Log = Arc<Mutex<Vec<(u64, EventKind)>>>;

/// Records every event it receives as (absolute sample, kind).
struct Spy(Log);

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
            log.push((ctx.sample_pos + u64::from(e.offset), e.kind));
        }
    }
    fn reset(&mut self) {}
}

/// An instrument that ignores everything (for the allocation test).
struct Null;

impl AudioNode for Null {
    fn num_inputs(&self) -> usize {
        0
    }
    fn num_outputs(&self) -> usize {
        2
    }
    fn prepare(&mut self, _: f32, _: usize) {}
    fn process(&mut self, _: &ProcessContext, _: &mut AudioIo, _: &[Event]) {}
    fn reset(&mut self) {}
}

const NONE: u8 = 255;
const SWALLOW: u8 = 254;

/// Moves every note up by parameter 0 semitones and remembers where each key went.
struct Transpose {
    shift: i32,
    map: [[u8; 128]; 16],
    ledger: NoteLedger,
}

impl Transpose {
    fn new(shift: i32) -> Self {
        Self {
            shift,
            map: [[NONE; 128]; 16],
            ledger: NoteLedger::default(),
        }
    }
}

impl MidiEffect for Transpose {
    fn params(&self) -> &[ParamInfo] {
        &[]
    }
    fn set_param(&mut self, _: ParamId, value: f32) {
        self.shift = value as i32;
    }
    fn prepare(&mut self, _: f32) {}
    fn process(&mut self, _: &ProcessContext, _: Clock, input: &[Event], out: &mut EventBuf) {
        for e in input {
            match e.kind {
                EventKind::NoteOn { ch, key, vel } => {
                    let k = (i32::from(key) + self.shift).clamp(0, 127) as u8;
                    let on = EventKind::NoteOn { ch, key: k, vel };
                    if self.ledger.emit(out, e.offset, on) {
                        self.map[usize::from(ch)][usize::from(key)] = k;
                    }
                }
                EventKind::NoteOff { ch, key } => {
                    let slot = &mut self.map[usize::from(ch)][usize::from(key)];
                    match std::mem::replace(slot, NONE) {
                        NONE => {
                            out.push(*e);
                        }
                        SWALLOW => {}
                        k => {
                            self.ledger
                                .emit(out, e.offset, EventKind::NoteOff { ch, key: k });
                        }
                    }
                }
                EventKind::AllNotesOff => {
                    self.forget();
                    out.push(*e);
                }
                _ => {
                    out.push(*e);
                }
            }
        }
    }
    fn stop_output(&mut self, out: &mut EventBuf, offset: u32) {
        self.ledger.release_all(out, offset);
        for k in self.map.iter_mut().flatten().filter(|k| **k != NONE) {
            *k = SWALLOW;
        }
    }
    fn forget(&mut self) {
        self.map = [[NONE; 128]; 16];
        self.ledger.clear();
    }
}

/// While any key is held, plays the last held key on every sixteenth for half a sixteenth.
#[derive(Default)]
struct Trigger {
    held: u32,
    key: u8,
    queue: PendingQueue<64>,
    ledger: NoteLedger,
}

impl Trigger {
    fn drain(&mut self, until: u64, base: u64, out: &mut EventBuf) {
        while let Some((p, kind)) = self.queue.pop_due(until) {
            self.ledger.emit(out, p.saturating_sub(base) as u32, kind);
        }
    }
}

impl MidiEffect for Trigger {
    fn params(&self) -> &[ParamInfo] {
        &[]
    }
    fn set_param(&mut self, _: ParamId, _: f32) {}
    fn prepare(&mut self, _: f32) {}
    fn process(&mut self, ctx: &ProcessContext, clock: Clock, input: &[Event], out: &mut EventBuf) {
        let mut steps = steps_in_block(ctx, clock, 240.0, 0.0).peekable();
        let mut inputs = input.iter().peekable();
        loop {
            // Input events go before a step at the same sample.
            let step = steps.peek().map(|s| s.0);
            let next_input = inputs.peek().map(|e| e.offset);
            match (next_input, step) {
                (Some(i), s) if s.is_none_or(|s| i <= s) => {
                    let e = *inputs.next().unwrap();
                    self.drain(clock.pos + u64::from(e.offset) + 1, clock.pos, out);
                    match e.kind {
                        EventKind::NoteOn { key, .. } => {
                            self.held += 1;
                            self.key = key;
                        }
                        EventKind::NoteOff { .. } => self.held = self.held.saturating_sub(1),
                        EventKind::AllNotesOff => {
                            self.forget();
                            out.push(e);
                        }
                        _ => {
                            out.push(e);
                        }
                    }
                }
                (_, Some(s)) => {
                    steps.next();
                    let at = clock.pos + u64::from(s);
                    self.drain(at + 1, clock.pos, out);
                    if self.held > 0 {
                        let on = EventKind::NoteOn {
                            ch: 0,
                            key: self.key,
                            vel: 1.0,
                        };
                        if self.ledger.emit(out, s, on) {
                            let off = EventKind::NoteOff {
                                ch: 0,
                                key: self.key,
                            };
                            self.queue.push(at + 3_000, off);
                        }
                    }
                }
                _ => break,
            }
        }
        self.drain(clock.pos + ctx.frames as u64, clock.pos, out);
    }
    fn stop_output(&mut self, out: &mut EventBuf, offset: u32) {
        self.ledger.release_all(out, offset);
        self.queue.clear();
    }
    fn forget(&mut self) {
        self.held = 0;
        self.queue.clear();
        self.ledger.clear();
    }
}

fn note(start: i64, len: i64, key: u8) -> MidiNote {
    MidiNote {
        bend: Default::default(),
        skip: 0,
        shade: Default::default(),
        start: Tick(start),
        end: Tick(start + len),
        key,
        vel: 0.8,
        ch: 0,
    }
}

/// One stretch of blocks: playing from `pos` (or stopped), with live MIDI at its start
/// and parameter changes before it.
#[derive(Clone, Default)]
struct Run {
    playing: bool,
    pos: u64,
    frames: usize,
    live: Vec<Event>,
    params: Vec<(ParamId, f32)>,
}

fn run(track: &mut MidiTrack, runs: &[Run], block: usize) {
    let tempo = TempoMap::constant(120.0);
    track.prepare(48_000.0, block);
    let mut outs = vec![vec![0.0; block]; 2];
    for r in runs {
        for &(id, v) in &r.params {
            track.set_param(id, v);
        }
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
                recording: false,
                punch: None,
                live_midi: live,
            };
            track.process(&ctx, &mut AudioIo::new(&[], &mut outs, n), &[]);
            done += n;
        }
    }
}

/// Notes still sounding at the instrument after `log` (an all-notes-off ends all; a
/// note-off ends every voice on its key, as the built-in instruments do).
fn sounding(log: &[(u64, EventKind)]) -> Vec<u8> {
    let mut on = [0u32; 128];
    for (_, kind) in log {
        match *kind {
            EventKind::NoteOn { key, .. } => on[usize::from(key)] += 1,
            EventKind::NoteOff { key, .. } => on[usize::from(key)] = 0,
            EventKind::AllNotesOff => on = [0; 128],
            _ => {}
        }
    }
    (0..128u8).filter(|k| on[usize::from(*k)] > 0).collect()
}

fn play(pos: u64, frames: usize) -> Run {
    Run {
        playing: true,
        pos,
        frames,
        ..Run::default()
    }
}

fn chain() -> Vec<(Box<dyn MidiEffect>, bool)> {
    vec![
        (Box::new(Trigger::default()), false),
        (Box::new(Transpose::new(12)), false),
    ]
}

fn clip() -> Vec<MidiNote> {
    vec![
        note(0, PPQ, 60),
        note(PPQ / 3, PPQ, 64),
        note(2 * PPQ, PPQ / 2, 67),
    ]
}

#[test]
fn effects_give_the_same_events_at_any_block_size() {
    let render = |block: usize| {
        let log = Log::default();
        let mut t = MidiTrack::new(clip(), Box::new(Spy(log.clone())), None).with_midi_fx(chain());
        run(&mut t, &[play(0, 4 * 24_000)], block);
        let log = log.lock().unwrap().clone();
        log
    };
    let a = render(256);
    // Six sixteenths while 60 or 64 is held, two while 67 is.
    let ons: Vec<(u64, EventKind)> = a
        .iter()
        .copied()
        .filter(|e| matches!(e.1, EventKind::NoteOn { .. }))
        .collect();
    assert_eq!(ons.len(), 8, "{a:?}");
    assert_eq!(
        ons[0],
        (
            0,
            EventKind::NoteOn {
                ch: 0,
                key: 72,
                vel: 1.0
            }
        )
    );
    assert_eq!(ons[2].0, 12_000, "third sixteenth");
    assert_eq!(a, render(61));
    assert_eq!(a, render(1));
    assert!(sounding(&a).is_empty());
}

#[test]
fn an_empty_chain_plays_exactly_as_without_effects() {
    let render = |fx: bool| {
        let log = Log::default();
        let mut t = MidiTrack::new(clip(), Box::new(Spy(log.clone())), None);
        if fx {
            t = t.with_midi_fx(Vec::new());
        }
        run(&mut t, &[play(0, 30_000), play(10_000, 50_000)], 256);
        let log = log.lock().unwrap().clone();
        log
    };
    assert_eq!(render(false), render(true));
}

#[test]
fn bypass_stop_and_jumps_leave_no_note_sounding() {
    let log = Log::default();
    let mut t = MidiTrack::new(vec![note(0, 2 * PPQ, 60)], Box::new(Spy(log.clone())), None)
        .with_midi_fx(vec![(Box::new(Transpose::new(12)), false)]);
    let bypass = midi_fx_param(0, MIDI_FX_BYPASS);
    let with = |r: Run, params: Vec<(ParamId, f32)>| Run { params, ..r };
    run(
        &mut t,
        &[
            play(0, 10_000),
            // Bypass on in the middle of the note: its transposed note ends at once.
            with(play(10_000, 10_000), vec![(bypass, 1.0)]),
            // Bypass off again: the note that started bypassed still ends.
            with(play(20_000, 40_000), vec![(bypass, 0.0)]),
        ],
        256,
    );
    {
        let log = log.lock().unwrap();
        // A new track first switches every note off (index 0).
        assert_eq!(
            log.get(2),
            Some(&(10_000, EventKind::NoteOff { ch: 0, key: 72 })),
            "{log:?}"
        );
        assert!(sounding(&log).is_empty(), "{log:?}");
    }
    log.lock().unwrap().clear();
    // A knob change while the note sounds: the old key still ends.
    run(
        &mut t,
        &[
            play(0, 10_000),
            with(play(10_000, 40_000), vec![(midi_fx_param(0, 0), 5.0)]),
        ],
        256,
    );
    assert!(sounding(&log.lock().unwrap()).is_empty());

    // Trigger notes in flight when the transport stops or loops back.
    let log = Log::default();
    let mut t = MidiTrack::new(vec![note(0, 8 * PPQ, 60)], Box::new(Spy(log.clone())), None)
        .with_midi_fx(chain());
    run(
        &mut t,
        &[
            play(0, 7_000),
            play(0, 7_000), // loop jump
            Run {
                frames: 20_000,
                ..Run::default()
            }, // stopped
        ],
        64,
    );
    let log = log.lock().unwrap();
    assert!(sounding(&log).is_empty(), "{log:?}");
    let last_on = log
        .iter()
        .rposition(|e| matches!(e.1, EventKind::NoteOn { .. }));
    let last_all_off = log.iter().rposition(|e| e.1 == EventKind::AllNotesOff);
    assert!(last_on < last_all_off, "nothing starts after the stop");
}

#[test]
fn live_keys_while_stopped_run_on_the_free_clock() {
    let log = Log::default();
    let mut t = MidiTrack::new(Vec::new(), Box::new(Spy(log.clone())), None)
        .with_midi_fx(vec![(Box::new(Trigger::default()), false)]);
    t.set_param(MIDI_TRACK_LIVE, 1.0);
    let key = |kind| Event { offset: 0, kind };
    run(
        &mut t,
        &[
            Run {
                frames: 10_000,
                ..Run::default()
            },
            Run {
                frames: 14_000,
                live: vec![key(EventKind::NoteOn {
                    ch: 0,
                    key: 50,
                    vel: 1.0,
                })],
                ..Run::default()
            },
            Run {
                frames: 10_000,
                live: vec![key(EventKind::NoteOff { ch: 0, key: 50 })],
                ..Run::default()
            },
        ],
        100,
    );
    let log = log.lock().unwrap();
    // Free clock 10 000 .. 24 000: sixteenths at 12 000, 18 000; stopped, so the song
    // position stays 0 and the events are at their offsets.
    let ons = log
        .iter()
        .filter(|e| matches!(e.1, EventKind::NoteOn { key: 50, .. }))
        .count();
    assert_eq!(ons, 2, "{log:?}");
    assert!(sounding(&log).is_empty());
}

#[test]
fn the_chain_does_not_allocate() {
    let mut t = MidiTrack::new(clip(), Box::new(Null), None).with_midi_fx(chain());
    let tempo = TempoMap::constant(120.0);
    t.prepare(48_000.0, 256);
    let mut outs = vec![vec![0.0; 256]; 2];
    no_alloc(|| {
        for i in 0..400u64 {
            let ctx = ProcessContext {
                sample_rate: 48_000.0,
                frames: 256,
                playing: i < 300,
                sample_pos: if i == 200 { 0 } else { i * 256 },
                tempo: &tempo,
                meter: MeterSegment::default(),
                key: None,
                metronome: None,
                inputs: &[],
                recording: false,
                punch: None,
                live_midi: &[],
            };
            if i == 100 {
                t.set_param(midi_fx_param(1, MIDI_FX_BYPASS), 1.0);
            }
            t.process(&ctx, &mut AudioIo::new(&[], &mut outs, 256), &[]);
        }
    });
}
