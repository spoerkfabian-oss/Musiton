//! Graph building and routing.

mod common;

use common::{Const, Gain};
use musiton_core::ids::ParamId;
use musiton_core::TempoMap;
use musiton_engine::graph::{GraphBuilder, GraphError, NodeIdx};
use musiton_engine::node::ProcessContext;

fn ctx(tempo: &TempoMap, frames: usize) -> ProcessContext<'_> {
    ProcessContext {
        sample_rate: 48_000.0,
        frames,
        playing: false,
        sample_pos: 0,
        tempo,
        meter: Default::default(),
        key: None,
        metronome: false,
        inputs: &[],
        recording: false,
        punch: None,
        live_midi: &[],
    }
}

#[test]
fn inputs_are_summed_in_topological_order() {
    let mut b = GraphBuilder::new();
    // Added out of order on purpose: the sink comes first.
    let sink = b.add(Box::new(Gain {
        gain: 0.5,
        channels: 1,
    }));
    let a = b.add(Box::new(Const {
        value: 1.0,
        channels: 1,
    }));
    let c = b.add(Box::new(Const {
        value: 2.0,
        channels: 1,
    }));
    b.connect(a, 0, sink, 0).unwrap();
    b.connect(c, 0, sink, 0).unwrap();
    b.set_output(sink);
    let mut g = b.build(48_000.0, 64).unwrap();
    let tempo = TempoMap::default();
    g.process(&ctx(&tempo, 64), None);
    assert!(g.output(0, 64).iter().all(|&s| s == 1.5));
    assert_eq!(g.output(0, 64).len(), 64);

    g.set_param(sink, ParamId(0), 2.0);
    g.process(&ctx(&tempo, 32), None);
    assert!(g.output(0, 32).iter().all(|&s| s == 6.0));
}

#[test]
fn cycles_are_rejected() {
    let mut b = GraphBuilder::new();
    let x = b.add(Box::new(Gain {
        gain: 1.0,
        channels: 1,
    }));
    let y = b.add(Box::new(Gain {
        gain: 1.0,
        channels: 1,
    }));
    b.connect(x, 0, y, 0).unwrap();
    b.connect(y, 0, x, 0).unwrap();
    b.set_output(y);
    assert_eq!(b.build(48_000.0, 64).err(), Some(GraphError::Cycle));
}

#[test]
fn bad_connections_are_rejected() {
    let mut b = GraphBuilder::new();
    let src = b.add(Box::new(Const {
        value: 1.0,
        channels: 1,
    }));
    let dst = b.add(Box::new(Gain {
        gain: 1.0,
        channels: 2,
    }));
    assert_eq!(
        b.connect(src, 1, dst, 0),
        Err(GraphError::BadChannel(src, 1))
    );
    assert_eq!(
        b.connect(src, 0, dst, 2),
        Err(GraphError::BadChannel(dst, 2))
    );
    assert_eq!(
        b.connect(src, 0, NodeIdx(9), 0),
        Err(GraphError::UnknownNode(NodeIdx(9)))
    );
    assert_eq!(b.build(48_000.0, 64).err(), Some(GraphError::NoOutput));
}

/// A deterministic noise source (depends only on the song position and its seed).
struct Noise(u32);

impl musiton_engine::node::AudioNode for Noise {
    fn num_inputs(&self) -> usize {
        0
    }
    fn num_outputs(&self) -> usize {
        2
    }
    fn prepare(&mut self, _: f32, _: usize) {}
    fn process(
        &mut self,
        ctx: &ProcessContext,
        io: &mut musiton_engine::node::AudioIo,
        _: &[musiton_engine::node::Event],
    ) {
        for ch in 0..2 {
            for (i, s) in io.output(ch).iter_mut().enumerate() {
                let x = (ctx.sample_pos as u32 + i as u32)
                    .wrapping_mul(2_654_435_761)
                    .wrapping_add(self.0.wrapping_mul(97 + ch as u32));
                *s = (x >> 8) as f32 / 16_777_216.0 - 0.5;
            }
        }
    }
    fn reset(&mut self) {}
}

fn many_chains() -> musiton_engine::graph::CompiledGraph {
    let mut b = GraphBuilder::new();
    let master = b.add(Box::new(Gain {
        gain: 0.1,
        channels: 2,
    }));
    for t in 0..80 {
        let mut prev = b.add(Box::new(Noise(t)));
        for k in 0..4 {
            let g = b.add(Box::new(Gain {
                gain: 0.9 + 0.01 * (t + k) as f32,
                channels: 2,
            }));
            for ch in 0..2 {
                b.connect(prev, ch, g, ch).unwrap();
            }
            prev = g;
        }
        for ch in 0..2 {
            b.connect(prev, ch, master, ch).unwrap();
        }
    }
    b.set_output(master);
    b.build(48_000.0, 256).unwrap()
}

#[test]
fn several_cores_give_the_same_samples_as_one() {
    let tempo = TempoMap::constant(120.0);
    let mut one = many_chains();
    let mut many = many_chains();
    let mut workers = musiton_engine::parallel::Workers::new(3);
    for block in 0..200u64 {
        let c = ProcessContext {
            sample_pos: block * 256,
            ..ctx(&tempo, 256)
        };
        one.process(&c, None);
        many.process(&c, Some(&mut workers));
        for ch in 0..2 {
            assert_eq!(one.output(ch, 256), many.output(ch, 256), "block {block}");
        }
    }
    assert!(one.output(0, 256).iter().any(|&s| s != 0.0));
}
