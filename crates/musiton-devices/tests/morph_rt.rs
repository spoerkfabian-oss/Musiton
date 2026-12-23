//! The morph synth turns Morph and layer changes inside blocks into the inner synth's
//! changes without allocating on the audio thread (debug builds abort inside `no_alloc`).

use musiton_core::ids::ParamId;
use musiton_core::{MeterSegment, TempoMap};
use musiton_devices::morph::{id, Morph};
use musiton_devices::wavetable;
use musiton_engine::node::{AudioIo, AudioNode, Event, EventKind, ProcessContext};
use musiton_engine::rt::{no_alloc, AllocDisabler};

#[global_allocator]
static ALLOC: AllocDisabler = AllocDisabler;

#[test]
fn morphing_inside_blocks_does_not_allocate() {
    let mut synth = Morph::default();
    synth.set_param(ParamId(id::b(wavetable::id::TABLE)), 3.0);
    synth.set_param(ParamId(id::b(wavetable::id::CUTOFF)), 400.0);
    synth.prepare(48_000.0, 256);
    let tempo = TempoMap::constant(120.0);
    let mut outs = vec![vec![0.0; 256]; 2];
    let blocks: Vec<Vec<Event>> = (0..40)
        .map(|i| {
            let mut ev = vec![Event {
                offset: 13,
                kind: EventKind::Param {
                    id: ParamId(id::MORPH),
                    val: i as f32 / 39.0,
                },
            }];
            if i % 10 == 0 {
                ev.push(Event {
                    offset: 30,
                    kind: EventKind::NoteOn {
                        ch: 0,
                        key: 48 + i as u8 / 10,
                        vel: 0.9,
                    },
                });
                ev.push(Event {
                    offset: 90,
                    kind: EventKind::Param {
                        id: ParamId(id::a(wavetable::id::POSITION)),
                        val: 0.5,
                    },
                });
            }
            ev
        })
        .collect();
    let mut peak = 0.0_f32;
    no_alloc(|| {
        for i in 0..400 {
            let ev = blocks.get(i % 40).map_or(&[][..], Vec::as_slice);
            let ctx = ProcessContext {
                sample_rate: 48_000.0,
                frames: 256,
                playing: true,
                sample_pos: i as u64 * 256,
                tempo: &tempo,
                meter: MeterSegment::default(),
                key: None,
                metronome: false,
                inputs: &[],
                recording: false,
                punch: None,
                live_midi: &[],
            };
            synth.process(&ctx, &mut AudioIo::new(&[], &mut outs, 256), ev);
            peak = outs.iter().flatten().fold(peak, |m, s| m.max(s.abs()));
        }
    });
    assert!(peak > 0.01 && peak.is_finite(), "it played ({peak})");
}
