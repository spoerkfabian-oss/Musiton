//! Building (UI thread) and running (audio thread) a graph of [`AudioNode`]s.

use std::sync::Arc;

use musiton_core::ids::ParamId;
use musiton_core::profile;

use crate::load::NodeLoads;
use crate::node::{AudioIo, AudioNode, Event, ProcessContext};
use crate::parallel::Workers;

/// Index of a node as returned by [`GraphBuilder::add`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeIdx(pub u32);

/// Errors when building a graph.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GraphError {
    /// A connection refers to a node that doesn't exist.
    #[error("unknown node {0:?}")]
    UnknownNode(NodeIdx),
    /// A connection refers to a channel the node doesn't have.
    #[error("node {0:?} has no channel {1}")]
    BadChannel(NodeIdx, usize),
    /// The connections form a feedback loop.
    #[error("routing contains a feedback loop")]
    Cycle,
    /// No output node set, or it has no output channels.
    #[error("graph has no output")]
    NoOutput,
}

#[derive(Debug, Clone, Copy)]
struct Edge {
    src: usize,
    src_ch: usize,
    dst: usize,
    dst_ch: usize,
}

/// Collects nodes and connections, then compiles them into a [`CompiledGraph`].
#[derive(Default)]
pub struct GraphBuilder {
    nodes: Vec<Box<dyn AudioNode>>,
    edges: Vec<Edge>,
    output: Option<NodeIdx>,
}

impl GraphBuilder {
    /// Empty builder.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a node.
    pub fn add(&mut self, node: Box<dyn AudioNode>) -> NodeIdx {
        self.nodes.push(node);
        NodeIdx(self.nodes.len() as u32 - 1)
    }

    /// Number of nodes so far: the index the next one gets.
    pub fn len(&self) -> u32 {
        self.nodes.len() as u32
    }

    /// No node yet.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Feeds output channel `src_ch` of `src` into input `dst_ch` of `dst` (summed).
    pub fn connect(
        &mut self,
        src: NodeIdx,
        src_ch: usize,
        dst: NodeIdx,
        dst_ch: usize,
    ) -> Result<(), GraphError> {
        let s = self.node(src)?;
        if src_ch >= s.num_outputs() {
            return Err(GraphError::BadChannel(src, src_ch));
        }
        let d = self.node(dst)?;
        if dst_ch >= d.num_inputs() {
            return Err(GraphError::BadChannel(dst, dst_ch));
        }
        self.edges.push(Edge {
            src: src.0 as usize,
            src_ch,
            dst: dst.0 as usize,
            dst_ch,
        });
        Ok(())
    }

    /// The node whose outputs (channel 0 = left, 1 = right) go to the device.
    pub fn set_output(&mut self, node: NodeIdx) {
        self.output = Some(node);
    }

    fn node(&self, idx: NodeIdx) -> Result<&dyn AudioNode, GraphError> {
        self.nodes
            .get(idx.0 as usize)
            .map(|n| n.as_ref())
            .ok_or(GraphError::UnknownNode(idx))
    }

    /// Sorts the nodes topologically, prepares them and allocates all buffers.
    pub fn build(self, sample_rate: f32, max_block: usize) -> Result<CompiledGraph, GraphError> {
        let out_idx = self.output.ok_or(GraphError::NoOutput)?;
        if self.node(out_idx)?.num_outputs() == 0 {
            return Err(GraphError::NoOutput);
        }
        let n = self.nodes.len();
        // Edges by source and by destination: big songs have thousands.
        let mut from: Vec<Vec<&Edge>> = vec![Vec::new(); n];
        let mut into: Vec<Vec<&Edge>> = vec![Vec::new(); n];
        for e in &self.edges {
            from[e.src].push(e);
            into[e.dst].push(e);
        }
        let mut indegree: Vec<usize> = into.iter().map(Vec::len).collect();
        let mut ready: Vec<usize> = (0..n).filter(|&i| indegree[i] == 0).rev().collect();
        let mut order = Vec::with_capacity(n);
        while let Some(i) = ready.pop() {
            order.push(i);
            for e in &from[i] {
                indegree[e.dst] -= 1;
                if indegree[e.dst] == 0 {
                    ready.push(e.dst);
                }
            }
        }
        if order.len() != n {
            return Err(GraphError::Cycle);
        }
        // Level = longest path from a source: nodes of one level do not depend on each
        // other and may run at the same time.
        let mut level = vec![0usize; n];
        for &i in &order {
            for e in &from[i] {
                level[e.dst] = level[e.dst].max(level[i] + 1);
            }
        }
        order.sort_by_key(|&i| level[i]);
        let mut levels: Vec<(usize, usize)> = Vec::new();
        for (slot, &i) in order.iter().enumerate() {
            match levels.last_mut() {
                Some(last) if level[order[last.0]] == level[i] => last.1 = slot + 1,
                _ => levels.push((slot, slot + 1)),
            }
        }
        let mut slot_of = vec![0usize; n];
        for (slot, &node) in order.iter().enumerate() {
            slot_of[node] = slot;
        }

        let max_block = max_block.max(1);
        let mut nodes: Vec<Option<Box<dyn AudioNode>>> = self.nodes.into_iter().map(Some).collect();
        let mut slots = Vec::with_capacity(n);
        let mut outs = Vec::with_capacity(n);
        for &node_i in &order {
            let Some(mut node) = nodes[node_i].take() else {
                continue;
            };
            node.prepare(sample_rate, max_block);
            let feeds = into[node_i]
                .iter()
                .map(|e| Feed {
                    src: slot_of[e.src],
                    src_ch: e.src_ch,
                    dst_ch: e.dst_ch,
                })
                .collect();
            outs.push(vec![vec![0.0; max_block]; node.num_outputs()]);
            slots.push(Slot {
                index: node_i,
                label: profile::node_label(node.profile_name()),
                inputs: vec![vec![0.0; max_block]; node.num_inputs()],
                node,
                feeds,
            });
        }
        let output = slot_of[out_idx.0 as usize];
        Ok(CompiledGraph {
            slots,
            outs,
            levels,
            slot_of,
            output,
            max_block,
            loads: Arc::new(NodeLoads::new(n)),
        })
    }
}

struct Feed {
    src: usize,
    src_ch: usize,
    dst_ch: usize,
}

/// A node with its input buffers (its output buffers are in [`CompiledGraph::outs`], so
/// the outputs of finished levels can be read while the next level runs).
struct Slot {
    node: Box<dyn AudioNode>,
    /// Its [`NodeIdx`].
    index: usize,
    /// Name of the node's zone in profiles.
    label: profile::NodeLabel,
    inputs: Vec<Vec<f32>>,
    feeds: Vec<Feed>,
}

impl Slot {
    /// Sums the feeds from `done` (outputs of earlier slots) into the inputs and runs the
    /// node into `outputs`.
    fn run(
        &mut self,
        outputs: &mut [Vec<f32>],
        done: &[Vec<Vec<f32>>],
        ctx: &ProcessContext,
        frames: usize,
        loads: &NodeLoads,
    ) {
        let begun = loads.begin();
        let _zone = profile::begin_zone(self.label);
        for buf in &mut self.inputs {
            if let Some(b) = buf.get_mut(..frames) {
                b.fill(0.0);
            }
        }
        for f in &self.feeds {
            let src = done
                .get(f.src)
                .and_then(|o| o.get(f.src_ch))
                .and_then(|b| b.get(..frames));
            let dst = self
                .inputs
                .get_mut(f.dst_ch)
                .and_then(|b| b.get_mut(..frames));
            if let (Some(src), Some(dst)) = (src, dst) {
                for (d, s) in dst.iter_mut().zip(src) {
                    *d += *s;
                }
            }
        }
        // A node that panics must not leave the last block's sound behind.
        for buf in outputs.iter_mut() {
            if let Some(b) = buf.get_mut(..frames) {
                b.fill(0.0);
            }
        }
        let events: &[Event] = &[];
        let mut io = AudioIo::new(&self.inputs, outputs, frames);
        self.node.process(ctx, &mut io, events);
        loads.end(self.index, begun);
    }
}

/// A ready-to-run graph. Built off the audio thread, then sent to the engine.
pub struct CompiledGraph {
    /// Nodes in run order (grouped by level).
    slots: Vec<Slot>,
    /// Output buffers per slot.
    outs: Vec<Vec<Vec<f32>>>,
    /// Slot ranges of the levels, in run order.
    levels: Vec<(usize, usize)>,
    slot_of: Vec<usize>,
    output: usize,
    max_block: usize,
    loads: Arc<NodeLoads>,
}

impl CompiledGraph {
    /// What each node costs, for the thread that shows it.
    pub fn loads(&self) -> Arc<NodeLoads> {
        self.loads.clone()
    }

    /// Largest block this graph can process.
    pub fn max_block(&self) -> usize {
        self.max_block
    }

    /// Runs all nodes for `ctx.frames` frames (must be ≤ [`Self::max_block`]). With
    /// `workers`, the nodes of each level run on several cores; the result is the same,
    /// sample for sample.
    pub fn process(&mut self, ctx: &ProcessContext, workers: Option<&mut Workers>) {
        let frames = ctx.frames.min(self.max_block);
        let mut workers = workers.filter(|w| w.threads() > 0);
        let loads = &*self.loads;
        for &(start, end) in &self.levels {
            let (Some(slots), Some((done, rest))) = (
                self.slots.get_mut(start..end),
                (start <= self.outs.len()).then(|| self.outs.split_at_mut(start)),
            ) else {
                break;
            };
            let Some(outs) = rest.get_mut(..end - start) else {
                break;
            };
            let done: &[Vec<Vec<f32>>] = done;
            match workers.as_deref_mut() {
                Some(w) if slots.len() > 1 => {
                    w.for_each_pair(slots, outs, &|slot, out| {
                        slot.run(out, done, ctx, frames, loads)
                    });
                }
                _ => {
                    for (slot, out) in slots.iter_mut().zip(outs.iter_mut()) {
                        slot.run(out, done, ctx, frames, loads);
                    }
                }
            }
        }
    }

    /// Output channel `ch` of the output node after [`Self::process`] (empty if missing).
    pub fn output(&self, ch: usize, frames: usize) -> &[f32] {
        self.outs
            .get(self.output)
            .and_then(|o| o.get(ch))
            .and_then(|b| b.get(..frames))
            .unwrap_or(&[])
    }

    /// Number of output channels of the output node.
    pub fn num_outputs(&self) -> usize {
        self.outs.get(self.output).map_or(0, Vec::len)
    }

    /// Sets a parameter on a node.
    pub fn set_param(&mut self, node: NodeIdx, id: ParamId, value: f32) {
        let slot = self.slot_of.get(node.0 as usize).copied();
        if let Some(s) = slot.and_then(|i| self.slots.get_mut(i)) {
            s.node.set_param(id, value);
        }
    }

    /// Gives `data` to a node; returns whatever must be freed (old data, or `data` itself
    /// if the node did not take it).
    pub fn send_data(
        &mut self,
        node: NodeIdx,
        data: Box<dyn std::any::Any + Send>,
    ) -> Option<Box<dyn std::any::Any + Send>> {
        let slot = self.slot_of.get(node.0 as usize).copied();
        match slot.and_then(|i| self.slots.get_mut(i)) {
            Some(s) => s.node.receive(data),
            None => Some(data),
        }
    }

    /// Resets all nodes.
    pub fn reset(&mut self) {
        for s in &mut self.slots {
            s.node.reset();
        }
    }
}
