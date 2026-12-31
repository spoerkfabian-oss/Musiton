//! Silent tracks sleep (big songs have many): waking up must sound exactly like never having
//! slept, whatever the size of the audio blocks (R-5), and every built-in instrument has to
//! be able to sleep.

mod common;

use common::{run, SR};
use musiton_core::ids::ParamId;
use musiton_core::params::ParamInfo;
use musiton_core::Tick;
use musiton_engine::node::{AudioIo, AudioNode, Event, ProcessContext};
use musiton_engine::nodes::{FxSlot, MidiNote, MidiTrack};

/// Both are silence at −120 dB, so what little a sleeper leaves out stays below twice that.
const TOLERANCE: f32 = 2e-6;
/// Odd sizes, so sleep begins and ends at other moments.
const BLOCKS: [usize; 3] = [256, 61, 333];

/// A node that never sleeps.
struct Awake(Box<dyn AudioNode>);

impl AudioNode for Awake {
    fn num_inputs(&self) -> usize {
        self.0.num_inputs()
    }
    fn num_outputs(&self) -> usize {
        self.0.num_outputs()
    }
    fn prepare(&mut self, sample_rate: f32, max_block: usize) {
        self.0.prepare(sample_rate, max_block);
    }
    fn process(&mut self, ctx: &ProcessContext, io: &mut AudioIo, events: &[Event]) {
        self.0.process(ctx, io, events);
    }
    fn reset(&mut self) {
        self.0.reset();
    }
    fn params(&self) -> &[ParamInfo] {
        self.0.params()
    }
    fn set_param(&mut self, id: ParamId, value: f32) {
        self.0.set_param(id, value);
    }
}

fn worst(a: &[Vec<f32>; 2], b: &[Vec<f32>; 2]) -> f32 {
    let pairs = a.iter().zip(b).flat_map(|(a, b)| a.iter().zip(b));
    pairs.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
}

#[test]
fn instruments_wake_up_as_if_they_had_never_slept() {
    let silence = [vec![0.0; 12 * SR as usize], vec![0.0; 12 * SR as usize]];
    // Two short notes, 11 s apart (120 bpm: 1920 ticks are a second).
    let note = |start| MidiNote {
        bend: Default::default(),
        skip: 0,
        shade: Default::default(),
        start: Tick(start),
        end: Tick(start + 200),
        key: 36,
        vel: 0.8,
        ch: 0,
    };
    let notes = vec![note(0), note(11 * 1920 + 7)];
    let mut failed = Vec::new();
    for ty in &musiton_devices::INSTRUMENTS {
        let make = || musiton_devices::create_instrument(ty.type_id, &[], &[]);
        let render = |instrument: Box<dyn AudioNode>, block| {
            let mut track = MidiTrack::new(notes.clone(), instrument, None);
            run(&mut track, &silence, block, &[], &mut |_, _| {})
        };
        let awake = render(Box::new(Awake(make())), 256);
        for block in BLOCKS {
            let diff = worst(&awake, &render(make(), block));
            if diff > TOLERANCE {
                failed.push(format!("{} at {block} ({diff})", ty.type_id));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

#[test]
fn every_instrument_gets_idle() {
    for ty in &musiton_devices::INSTRUMENTS {
        let mut n = musiton_devices::create_instrument(ty.type_id, &[], &[]);
        let key = 36;
        let on = musiton_engine::node::EventKind::NoteOn {
            ch: 0,
            key,
            vel: 0.8,
        };
        let off = musiton_engine::node::EventKind::NoteOff { ch: 0, key };
        let event = |kind| Event { offset: 0, kind };
        let silence = [vec![0.0; 30 * SR as usize], vec![0.0; 30 * SR as usize]];
        let events = [(0, event(on)), (5_000, event(off))];
        run(n.as_mut(), &silence, 256, &events, &mut |_, _| {});
        assert!(n.is_idle(), "{} never gets idle", ty.type_id);
    }
}

#[test]
fn effects_wake_up_as_if_they_had_never_slept() {
    // A burst, a long pause, a second burst off every block grid.
    let n = 6 * SR as usize;
    let sounds = |i: usize| i < 5_000 || i >= n - 20_003;
    let signal: Vec<f32> = (0..n)
        .map(|i| {
            if sounds(i) {
                0.5 * (i as f32 * 0.05).sin()
            } else {
                0.0
            }
        })
        .collect();
    let input = [signal.clone(), signal];
    let mut failed = Vec::new();
    for ty in &musiton_devices::EFFECTS {
        for (name, preset) in ty.presets {
            let make = || musiton_devices::create_effect(ty.type_id, preset).0;
            if !make().sleeps_in_silence() {
                continue;
            }
            let awake = run(
                &mut FxSlot::new(Box::new(Awake(make())), false),
                &input,
                256,
                &[],
                &mut |_, _| {},
            );
            for block in BLOCKS {
                let mut slot = FxSlot::new(make(), false);
                let slept = run(&mut slot, &input, block, &[], &mut |_, _| {});
                let diff = worst(&awake, &slept);
                if diff > TOLERANCE {
                    failed.push(format!("{} {name} at {block} ({diff})", ty.type_id));
                }
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}
