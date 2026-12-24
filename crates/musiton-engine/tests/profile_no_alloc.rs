//! Profiling a running engine (cargo feature `musiton-core/profiling`): no allocation while
//! it renders, and every node shows up in the trace under its type's name.

use musiton_core::profile::{self, ProfileTarget};
use musiton_engine::graph::GraphBuilder;
use musiton_engine::node::{AudioIo, AudioNode, Event, ProcessContext};
use musiton_engine::rt::{no_alloc, AllocDisabler};
use musiton_engine::{create, deliver, EngineCommand};

#[global_allocator]
static ALLOC: AllocDisabler = AllocDisabler;

struct Hum;

impl AudioNode for Hum {
    fn num_inputs(&self) -> usize {
        0
    }
    fn num_outputs(&self) -> usize {
        1
    }
    fn prepare(&mut self, _sample_rate: f32, _max_block: usize) {}
    fn process(&mut self, _ctx: &ProcessContext, io: &mut AudioIo, _events: &[Event]) {
        io.output(0).fill(0.25);
    }
    fn reset(&mut self) {}
}

#[test]
fn a_profiled_engine_does_not_allocate() {
    if !profile::BUILT_IN {
        return;
    }
    let dir = std::env::temp_dir().join(format!("musiton-engine-{}", std::process::id()));
    let path = dir.join("engine.trace");
    // Like in the app: the audio callback is there before the recording starts.
    let mut guest = profile::Guest::new("Audio");
    no_alloc(|| drop(guest.enter()));
    profile::start(ProfileTarget::File(path.clone())).unwrap();

    let (mut handle, mut engine) = create(48_000.0, 256);
    let mut graph = GraphBuilder::new();
    let node = graph.add(Box::new(Hum));
    graph.set_output(node);
    let graph = graph.build(48_000.0, 256).unwrap();
    handle.send(EngineCommand::SwapGraph(Box::new(graph)));
    deliver(&mut handle, &mut engine);
    let mut out = vec![0.0; 512];
    no_alloc(|| {
        for _ in 0..200 {
            let _watched = guest.enter();
            engine.process(&mut out, 2);
        }
    });
    profile::finish().unwrap().unwrap();

    let trace = trace_core::load_file(&path).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let audio = trace.threads.iter().find(|t| t.name == "Audio").unwrap();
    let zones = |name: &str| {
        let named = |z: &&_| zone_name(&trace, z) == name;
        audio.zones.iter().filter(named).count()
    };
    assert_eq!(zones("Engine"), 200);
    assert!(zones("Hum") >= 200, "{}", zones("Hum"));
}

fn zone_name<'a>(trace: &'a trace_core::Trace, zone: &trace_core::Zone) -> &'a str {
    &trace.name(zone.name).text
}
