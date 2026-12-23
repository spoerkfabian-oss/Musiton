//! The drum rack plays every pad, chokes and a sample pad without allocating on the audio
//! thread (debug builds abort on an allocation inside `no_alloc`).

use std::sync::Arc;

use musiton_core::audio::AudioData;
use musiton_core::ids::ParamId;
use musiton_core::{MeterSegment, TempoMap};
use musiton_devices::drum_rack::{id, sound, DrumRack, FIRST_KEY, PADS};
use musiton_engine::node::{AudioIo, AudioNode, Event, EventKind, ProcessContext};
use musiton_engine::rt::{no_alloc, AllocDisabler};

#[global_allocator]
static ALLOC: AllocDisabler = AllocDisabler;

#[test]
fn playing_every_pad_does_not_allocate() {
    let audio = Arc::new(AudioData {
        sample_rate: 44_100,
        channels: vec![vec![0.3; 4_000], vec![-0.3; 4_000]],
    });
    let mut rack = DrumRack::new(&[(FIRST_KEY + 3, audio)]);
    rack.set_param(ParamId(id::pad(3, id::SOUND)), f32::from(sound::SAMPLE));
    rack.prepare(48_000.0, 256);
    let tempo = TempoMap::constant(120.0);
    let mut outs = vec![vec![0.0; 256]; 2];
    let events: Vec<Vec<Event>> = (0..PADS as u8)
        .map(|p| {
            vec![
                Event {
                    offset: 7,
                    kind: EventKind::NoteOn {
                        ch: 0,
                        key: FIRST_KEY + p,
                        vel: 0.9,
                    },
                },
                Event {
                    offset: 100,
                    kind: EventKind::Param {
                        id: ParamId(id::pad(usize::from(p), id::TUNE)),
                        val: 3.0,
                    },
                },
            ]
        })
        .collect();
    let mut peak = 0.0_f32;
    no_alloc(|| {
        for i in 0..400 {
            let ev = events.get(i % 40).map_or(&[][..], Vec::as_slice);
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
            rack.process(&ctx, &mut AudioIo::new(&[], &mut outs, 256), ev);
            peak = outs.iter().flatten().fold(peak, |m, s| m.max(s.abs()));
        }
    });
    assert!(peak > 0.05, "the pads played ({peak})");
}
