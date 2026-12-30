//! All six MIDI effects in one MidiTrack chain run without allocating on the audio thread
//! (debug builds abort on an allocation inside `no_alloc`) and end every note.

use std::sync::{Arc, Mutex};

use musiton_core::bend::Shape;
use musiton_core::{MeterSegment, TempoMap, Tick, PPQ};
use musiton_devices::{create_midi_effect, MIDI_EFFECTS};
use musiton_engine::midi_fx::{midi_fx_param, MIDI_FX_BYPASS};
use musiton_engine::node::{AudioIo, AudioNode, Event, EventKind, ProcessContext};
use musiton_engine::nodes::{MidiNote, MidiTrack, MIDI_TRACK_LIVE};
use musiton_engine::rt::{no_alloc, AllocDisabler};

#[global_allocator]
static ALLOC: AllocDisabler = AllocDisabler;

/// Counts the notes sounding at the instrument per key, and in slot 128 all note-ons.
struct Counter(Arc<Mutex<[u32; 129]>>);

impl AudioNode for Counter {
    fn num_inputs(&self) -> usize {
        0
    }
    fn num_outputs(&self) -> usize {
        2
    }
    fn prepare(&mut self, _: f32, _: usize) {}
    fn process(&mut self, _: &ProcessContext, _: &mut AudioIo, events: &[Event]) {
        let Ok(mut on) = self.0.try_lock() else {
            return;
        };
        for e in events {
            match e.kind {
                EventKind::NoteOn { key, .. } => {
                    on[usize::from(key)] += 1;
                    on[128] += 1;
                }
                EventKind::NoteOff { key, .. } => on[usize::from(key)] = 0,
                EventKind::AllNotesOff => on[..128].fill(0),
                _ => {}
            }
        }
    }
    fn reset(&mut self) {}
}

#[test]
fn a_full_chain_does_not_allocate_and_ends_every_note() {
    let notes: Vec<MidiNote> = [60u8, 64, 67, 72]
        .iter()
        .enumerate()
        .map(|(i, &key)| MidiNote {
            bend: Shape::WideVibrato.on(Default::default(), 2.0),
            start: Tick(i as i64 * PPQ / 3),
            end: Tick(4 * PPQ),
            key,
            vel: 0.8,
            ch: 0,
            skip: 0,
            shade: Default::default(),
        })
        .collect();
    let chain = MIDI_EFFECTS
        .iter()
        .map(|t| {
            let preset = t.presets.last().map_or(&[][..], |p| p.1);
            (create_midi_effect(t.type_id, preset).unwrap(), false)
        })
        .collect();
    let sounding = Arc::new(Mutex::new([0u32; 129]));
    let mut track =
        MidiTrack::new(notes, Box::new(Counter(sounding.clone())), None).with_midi_fx(chain);
    track.set_param(MIDI_TRACK_LIVE, 1.0);
    let tempo = TempoMap::constant(128.0);
    track.prepare(48_000.0, 256);
    let mut outs = vec![vec![0.0; 256]; 2];
    let live_on = [Event {
        offset: 0,
        kind: EventKind::NoteOn {
            ch: 0,
            key: 50,
            vel: 1.0,
        },
    }];
    let live_off = [Event {
        offset: 0,
        kind: EventKind::NoteOff { ch: 0, key: 50 },
    }];
    no_alloc(|| {
        for i in 0..900u64 {
            // Play, loop back once, stop (live key held), play again.
            let playing = !(500..650).contains(&i);
            let pos = match i {
                0..=199 => i * 256,
                _ => (i - 200) * 256,
            };
            let live: &[Event] = match i {
                520 => &live_on,
                600 => &live_off,
                _ => &[],
            };
            if i == 300 {
                track.set_param(midi_fx_param(0, MIDI_FX_BYPASS), 1.0);
            }
            if i == 350 {
                track.set_param(midi_fx_param(0, MIDI_FX_BYPASS), 0.0);
                track.set_param(midi_fx_param(1, 0), 1.0);
            }
            let ctx = ProcessContext {
                sample_rate: 48_000.0,
                frames: 256,
                playing,
                sample_pos: pos,
                tempo: &tempo,
                meter: MeterSegment::default(),
                key: None,
                metronome: None,
                inputs: &[],
                recording: false,
                punch: None,
                live_midi: live,
            };
            track.process(&ctx, &mut AudioIo::new(&[], &mut outs, 256), &[]);
        }
    });
    let left: Vec<usize> = (0..128)
        .filter(|&k| sounding.lock().unwrap()[k] > 0)
        .collect();
    assert!(left.is_empty(), "still sounding: {left:?}");
    assert!(sounding.lock().unwrap()[128] > 20, "the chain played");
}
