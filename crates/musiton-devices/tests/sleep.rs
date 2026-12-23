//! Silent tracks sleep (big songs have many): waking up must sound like never having slept,
//! and every built-in instrument has to be able to sleep.

mod common;

use musiton_core::ids::ParamId;
use musiton_core::{MeterSegment, TempoMap};
use musiton_engine::node::{AudioIo, AudioNode, Event, EventKind, ProcessContext};

const FRAMES: usize = 256;

/// Runs block `k` of `node` with input `x`; returns the left output.
fn run(node: &mut dyn AudioNode, k: u64, x: f32, events: &[Event], skip: bool) -> Vec<f32> {
    let tempo = TempoMap::constant(120.0);
    let ctx = ProcessContext {
        sample_rate: 48_000.0,
        frames: FRAMES,
        playing: true,
        sample_pos: k * FRAMES as u64,
        tempo: &tempo,
        meter: MeterSegment::default(),
        key: None,
        metronome: false,
        inputs: &[],
        recording: false,
        punch: None,
        live_midi: &[],
    };
    let sine = |i: usize| x * ((k as usize * FRAMES + i) as f32 * 0.05).sin();
    let ins = vec![(0..FRAMES).map(sine).collect::<Vec<f32>>(); node.num_inputs()];
    let mut outs = vec![vec![0.0; FRAMES]; node.num_outputs()];
    if skip {
        node.skip(&ctx);
    } else {
        node.process(&ctx, &mut AudioIo::new(&ins, &mut outs, FRAMES), events);
    }
    outs.swap_remove(0)
}

fn worst(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max)
}

fn note(on: bool) -> Event {
    let (ch, key) = (0, 57);
    let kind = if on {
        EventKind::NoteOn { ch, key, vel: 0.8 }
    } else {
        EventKind::NoteOff { ch, key }
    };
    Event { offset: 0, kind }
}

#[test]
fn a_note_after_a_sleep_sounds_as_if_the_instrument_had_run_all_along() {
    let mut failed = Vec::new();
    for ty in &musiton_devices::INSTRUMENTS {
        let make = || {
            let mut n = musiton_devices::create_instrument(ty.type_id, &[], &[]);
            n.prepare(48_000.0, FRAMES);
            n
        };
        let (mut awake, mut slept) = (make(), make());
        let mut idle_at = None;
        for k in 0..6_000 {
            let events = match k {
                0 => vec![note(true)],
                20 => vec![note(false)],
                _ => Vec::new(),
            };
            let a = run(awake.as_mut(), k, 0.0, &events, false);
            run(slept.as_mut(), k, 0.0, &events, false);
            if k > 20 && awake.is_idle() && a.iter().all(|x| x.abs() < 1e-6) {
                idle_at = Some(k + 1);
                break;
            }
        }
        let from = idle_at.unwrap_or_else(|| panic!("{} never gets idle", ty.type_id));
        for k in from..from + 100 {
            run(awake.as_mut(), k, 0.0, &[], false);
            run(slept.as_mut(), k, 0.0, &[], true);
        }
        let mut diff = 0.0_f32;
        for k in from + 100..from + 110 {
            let events = if k == from + 100 {
                vec![note(true)]
            } else {
                Vec::new()
            };
            let a = run(awake.as_mut(), k, 0.0, &events, false);
            let b = run(slept.as_mut(), k, 0.0, &events, false);
            diff = diff.max(worst(&a, &b));
        }
        println!("{:12} {diff:.5}", ty.type_id);
        // Breath and bow noise, and drift, are random anyway.
        if diff >= 0.05 {
            failed.push((ty.type_id, diff));
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

#[test]
fn an_effect_wakes_up_where_its_movement_would_be() {
    for id in ["chorus", "flanger", "phaser", "autofilter", "tremolo"] {
        let make = || {
            let mut n = musiton_devices::create_effect(id, &[]).0;
            n.set_param(ParamId(0), 1.3);
            n.prepare(48_000.0, FRAMES);
            assert!(n.sleeps_in_silence(), "{id}");
            n
        };
        let (mut awake, mut slept) = (make(), make());
        for k in 0..400 {
            run(awake.as_mut(), k, 0.0, &[], false);
            run(slept.as_mut(), k, 0.0, &[], k >= 200);
        }
        let mut diff = 0.0_f32;
        for k in 400..500 {
            let a = run(awake.as_mut(), k, 0.5, &[], false);
            let b = run(slept.as_mut(), k, 0.5, &[], false);
            diff = diff.max(worst(&a, &b));
        }
        println!("{id:12} {diff:.5}");
        assert!(diff < 0.02, "{id}: differs by {diff}");
    }
}
