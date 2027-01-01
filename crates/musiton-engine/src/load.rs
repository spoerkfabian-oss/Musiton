//! What each node of a graph costs. Measured only while somebody looks (the load window):
//! the audio thread adds up times in atomics, the window reads them.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

use crate::graph::NodeIdx;

/// Time spent in every node of one graph since it was built.
#[derive(Debug, Default)]
pub struct NodeLoads {
    on: AtomicBool,
    /// Nanoseconds per node, by [`NodeIdx`].
    nanos: Vec<AtomicU64>,
}

impl NodeLoads {
    pub(crate) fn new(nodes: usize) -> Self {
        Self {
            on: AtomicBool::new(false),
            nanos: (0..nodes).map(|_| AtomicU64::new(0)).collect(),
        }
    }

    /// Switches measuring on or off.
    pub fn measure(&self, on: bool) {
        self.on.store(on, Ordering::Relaxed);
    }

    /// Time spent in `node` so far (nanoseconds).
    pub fn nanos(&self, node: NodeIdx) -> u64 {
        let n = self.nanos.get(node.0 as usize);
        n.map_or(0, |n| n.load(Ordering::Relaxed))
    }

    /// Number of nodes.
    pub fn nodes(&self) -> u32 {
        self.nanos.len() as u32
    }

    /// The start of a measurement, when measuring is on. Real-time safe.
    pub(crate) fn begin(&self) -> Option<Instant> {
        self.on.load(Ordering::Relaxed).then(Instant::now)
    }

    /// Adds the time since `begun` to node `index`. Real-time safe.
    pub(crate) fn end(&self, index: usize, begun: Option<Instant>) {
        if let (Some(t), Some(n)) = (begun, self.nanos.get(index)) {
            let took = u64::try_from(t.elapsed().as_nanos()).unwrap_or(0);
            n.fetch_add(took, Ordering::Relaxed);
        }
    }
}
