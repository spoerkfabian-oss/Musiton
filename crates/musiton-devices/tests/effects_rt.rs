//! No built-in effect allocates on the audio thread, also while its knobs move, the song
//! stops and the position jumps (debug builds abort inside `no_alloc`).

use musiton_core::{MeterSegment, TempoMap};
use musiton_devices::{create_effect, EFFECTS};
use musiton_engine::node::{AudioIo, ProcessContext};
use musiton_engine::rt::{no_alloc, AllocDisabler};

#[global_allocator]
static ALLOC: AllocDisabler = AllocDisabler;

const BLOCK: usize = 256;

#[test]
fn no_effect_allocates_while_playing() {
    let tempo = TempoMap::constant(140.0);
    let tone: Vec<f32> = (0..BLOCK)
        .map(|i| (i as f32 * 0.0491).sin() * 0.5)
        .collect();
    for t in EFFECTS {
        let (mut fx, _) = create_effect(t.type_id, &[]);
        fx.prepare(48_000.0, BLOCK);
        let ins: Vec<Vec<f32>> = (0..fx.num_inputs()).map(|_| tone.clone()).collect();
        let mut outs = vec![vec![0.0; BLOCK]; fx.num_outputs()];
        let mut pos = 0;
        no_alloc(|| {
            for i in 0..600 {
                // Every knob walks through its range; choices and switches through theirs.
                if let Some(p) = t.params.get(i % t.params.len().max(1)) {
                    let v = p.min + (p.max - p.min) * ((i / 7) % 11) as f32 / 10.0;
                    fx.set_param(p.id, v);
                }
                if i == 400 {
                    pos = 48_000;
                }
                let ctx = ProcessContext {
                    sample_rate: 48_000.0,
                    frames: BLOCK,
                    playing: !(200..230).contains(&i),
                    sample_pos: pos,
                    tempo: &tempo,
                    meter: MeterSegment::default(),
                    key: None,
                    metronome: false,
                    inputs: &[],
                    recording: false,
                    punch: None,
                    live_midi: &[],
                };
                fx.process(&ctx, &mut AudioIo::new(&ins, &mut outs, BLOCK), &[]);
                pos += BLOCK as u64;
            }
        });
        assert!(
            outs.iter().flatten().all(|s| s.is_finite()),
            "{}",
            t.type_id
        );
    }
}
