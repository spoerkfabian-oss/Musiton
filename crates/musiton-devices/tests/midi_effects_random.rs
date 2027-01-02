//! Random chains of MIDI effects with random settings that change while notes come in: no
//! panic, and when every key is up and the song stands still nothing keeps sounding.
//! `MUSITON_ROUNDS` sets how long it tries.

use std::sync::{Arc, Mutex};

use musiton_core::{params::ParamInfo, MeterSegment, TempoMap, Tick};
use musiton_devices::{create_midi_effect, MIDI_EFFECTS};
use musiton_engine::midi_fx::{midi_fx_param, MIDI_FX_BYPASS};
use musiton_engine::node::{AudioIo, AudioNode, Event, EventKind, ProcessContext};
use musiton_engine::nodes::{MidiNote, MidiTrack, MIDI_TRACK_LIVE};

const BLOCK: usize = 256;

/// The notes that sound at the instrument, by channel and key.
struct Listener(Arc<Mutex<Vec<(u8, u8)>>>);

impl AudioNode for Listener {
    fn num_inputs(&self) -> usize {
        0
    }
    fn num_outputs(&self) -> usize {
        2
    }
    fn prepare(&mut self, _: f32, _: usize) {}
    fn process(&mut self, _: &ProcessContext, _: &mut AudioIo, events: &[Event]) {
        let mut on = self.0.lock().unwrap();
        for e in events {
            assert!((e.offset as usize) < BLOCK, "event after the block");
            match e.kind {
                EventKind::NoteOn { ch, key, vel } => {
                    assert!(key < 128 && vel.is_finite(), "{:?}", e.kind);
                    on.push((ch, key));
                }
                EventKind::NoteOff { ch, key } => on.retain(|n| *n != (ch, key)),
                EventKind::AllNotesOff => on.clear(),
                _ => {}
            }
        }
    }
    fn reset(&mut self) {}
}

fn dice(state: &mut u64, n: usize) -> usize {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    (*state % n.max(1) as u64) as usize
}

fn round(seed: u64) {
    let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let notes = (0..dice(&mut s, 40)).map(|_| {
        let start = dice(&mut s, 7_680) as i64;
        MidiNote {
            start: Tick(start),
            end: Tick(start + 1 + dice(&mut s, 2_000) as i64),
            key: dice(&mut s, 128) as u8,
            vel: 0.8,
            ch: dice(&mut s, 3) as u8,
            skip: 0,
            bend: Default::default(),
            shade: Default::default(),
        }
    });
    let mut notes: Vec<MidiNote> = notes.collect();
    notes.sort_by_key(|n| n.start.0);
    let types: Vec<_> = (0..1 + dice(&mut s, 4))
        .map(|_| &MIDI_EFFECTS[dice(&mut s, MIDI_EFFECTS.len())])
        .collect();
    let log = format!(
        "seed {seed}: {:?}",
        types.iter().map(|t| t.type_id).collect::<Vec<_>>()
    );
    let chain = types
        .iter()
        .map(|t| (create_midi_effect(t.type_id, &[]).unwrap(), false))
        .collect();
    let sounding = Arc::new(Mutex::new(Vec::new()));
    let instrument = Box::new(Listener(sounding.clone()));
    let mut track = MidiTrack::new(notes, instrument, None).with_midi_fx(chain);
    track.set_param(MIDI_TRACK_LIVE, 1.0);
    track.prepare(48_000.0, BLOCK);
    let tempo = TempoMap::constant(140.0);
    let mut outs = vec![vec![0.0; BLOCK]; 2];
    let mut held: Vec<u8> = Vec::new();
    let (mut pos, mut playing) = (0u64, true);
    for block in 0..2_400 {
        // The last second and more: all keys up, the song stands still.
        let quiet = block >= 1_200;
        let mut live = Vec::new();
        if quiet {
            playing = false;
            for key in held.drain(..) {
                let kind = EventKind::NoteOff { ch: 0, key };
                live.push(Event { offset: 0, kind });
            }
        } else {
            match dice(&mut s, 60) {
                0 => playing = !playing,
                1 => pos = dice(&mut s, 200_000) as u64,
                2..=5 => {
                    let i = dice(&mut s, types.len());
                    let p = &types[i].params[dice(&mut s, types[i].params.len())];
                    let v = p.min + (p.max - p.min) * dice(&mut s, 101) as f32 / 100.0;
                    track.set_param(midi_fx_param(i, p.id.0), v);
                }
                6 => {
                    let i = dice(&mut s, types.len());
                    let on = dice(&mut s, 2) as f32;
                    track.set_param(midi_fx_param(i, MIDI_FX_BYPASS), on);
                }
                7..=12 => {
                    let key = dice(&mut s, 128) as u8;
                    if !held.contains(&key) {
                        held.push(key);
                        let (ch, vel) = (0, 0.7);
                        let kind = EventKind::NoteOn { ch, key, vel };
                        live.push(Event { offset: 3, kind });
                    }
                }
                13..=18 if !held.is_empty() => {
                    let key = held.remove(dice(&mut s, held.len()));
                    let kind = EventKind::NoteOff { ch: 0, key };
                    live.push(Event { offset: 9, kind });
                }
                _ => {}
            }
        }
        if block == 1_200 {
            // A held arpeggio goes on by design, and stretched notes ring for long.
            for (i, t) in types.iter().enumerate() {
                let long = |p: &&ParamInfo| ["Hold", "Stretch"].contains(&p.name);
                for p in t.params.iter().filter(long) {
                    track.set_param(midi_fx_param(i, p.id.0), p.min);
                }
            }
        }
        let ctx = ProcessContext {
            sample_rate: 48_000.0,
            frames: BLOCK,
            playing,
            sample_pos: pos,
            tempo: &tempo,
            meter: MeterSegment::default(),
            key: None,
            metronome: None,
            inputs: &[],
            recording: false,
            punch: None,
            live_midi: &live,
        };
        let mut io = AudioIo::new(&[], &mut outs, BLOCK);
        let run = std::panic::AssertUnwindSafe(|| track.process(&ctx, &mut io, &[]));
        assert!(std::panic::catch_unwind(run).is_ok(), "panic, {log}");
        if playing {
            pos += BLOCK as u64;
        }
    }
    let left = sounding.lock().unwrap();
    assert!(left.is_empty(), "still sounding {left:?}, {log}");
}

#[test]
fn random_chains_end_every_note() {
    let rounds = std::env::var("MUSITON_ROUNDS").ok();
    for seed in 1..=rounds.and_then(|r| r.parse().ok()).unwrap_or(60) {
        round(seed);
    }
}
