//! The UI side of the command queue: two lanes into the audio thread and a waiting room
//! in front of them, so no command is ever lost.
//!
//! - **Urgent lane**: transport, recording setup, live notes, auditions. The engine takes
//!   these first, so Play never waits behind thousands of knob values.
//! - **Bulk lane**: graphs, parameter values, node data, tempo, meter, automation.
//! - **Waiting room** (UI thread only): what does not fit into a lane waits here, in
//!   order, and is sent on the next [`CommandQueue::flush`] (the app calls it every
//!   frame). While a command waits, a newer one for the same target replaces it in place
//!   (the last knob value wins; nothing goes past a graph swap, whose node numbers differ).

use std::collections::{HashMap, VecDeque};

use musiton_core::ids::ParamId;

use crate::command::EngineCommand;
use crate::graph::NodeIdx;

/// Capacity of the urgent lane.
pub(crate) const URGENT_CAPACITY: usize = 1024;
/// Capacity of the bulk lane.
pub(crate) const BULK_CAPACITY: usize = 8192;

/// Which lane a command travels in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lane {
    Urgent,
    Bulk,
}

/// What a waiting command sets: a newer command for the same target replaces it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Target {
    Param(NodeIdx, ParamId),
    Data(NodeIdx),
    Tempo,
    Meter,
    Automation,
}

impl EngineCommand {
    pub(crate) fn lane(&self) -> Lane {
        match self {
            EngineCommand::SetTempoMap(_)
            | EngineCommand::SetMeter(_)
            | EngineCommand::SetAutomation(_)
            | EngineCommand::SwapGraph(_)
            | EngineCommand::NodeData { .. }
            | EngineCommand::SetParam { .. } => Lane::Bulk,
            _ => Lane::Urgent,
        }
    }

    fn target(&self) -> Option<Target> {
        match self {
            EngineCommand::SetParam { node, id, .. } => Some(Target::Param(*node, *id)),
            EngineCommand::NodeData { node, .. } => Some(Target::Data(*node)),
            EngineCommand::SetTempoMap(_) => Some(Target::Tempo),
            EngineCommand::SetMeter(_) => Some(Target::Meter),
            EngineCommand::SetAutomation(_) => Some(Target::Automation),
            _ => None,
        }
    }
}

/// Commands waiting for room in one lane, in order, with replace-in-place by target.
#[derive(Default)]
struct Waiting {
    items: VecDeque<EngineCommand>,
    /// Sequence number of `items[0]`.
    front: u64,
    /// Sequence number of the waiting command for each target.
    by_target: HashMap<Target, u64>,
}

impl Waiting {
    fn push(&mut self, cmd: EngineCommand) {
        if matches!(cmd, EngineCommand::SwapGraph(_)) {
            // Node numbers refer to the new graph from here on.
            self.by_target
                .retain(|t, _| !matches!(t, Target::Param(..) | Target::Data(_)));
        }
        let target = cmd.target();
        if let Some(seq) = target.and_then(|t| self.by_target.get(&t).copied()) {
            if let Some(slot) = seq
                .checked_sub(self.front)
                .and_then(|i| self.items.get_mut(i as usize))
            {
                *slot = cmd;
                return;
            }
        }
        let seq = self.front + self.items.len() as u64;
        if let Some(t) = target {
            self.by_target.insert(t, seq);
        }
        self.items.push_back(cmd);
    }

    /// Moves waiting commands into `lane` until it is full.
    fn flush(&mut self, lane: &mut rtrb::Producer<EngineCommand>) {
        while let Some(cmd) = self.items.pop_front() {
            let target = cmd.target();
            match lane.push(cmd) {
                Ok(()) => {
                    if let Some(t) = target {
                        if self.by_target.get(&t) == Some(&self.front) {
                            self.by_target.remove(&t);
                        }
                    }
                    self.front += 1;
                }
                Err(rtrb::PushError::Full(cmd)) => {
                    self.items.push_front(cmd);
                    break;
                }
            }
        }
    }
}

/// The UI side of both lanes.
pub(crate) struct CommandQueue {
    urgent: rtrb::Producer<EngineCommand>,
    bulk: rtrb::Producer<EngineCommand>,
    wait_urgent: Waiting,
    wait_bulk: Waiting,
}

impl CommandQueue {
    pub(crate) fn new(
        urgent: rtrb::Producer<EngineCommand>,
        bulk: rtrb::Producer<EngineCommand>,
    ) -> Self {
        Self {
            urgent,
            bulk,
            wait_urgent: Waiting::default(),
            wait_bulk: Waiting::default(),
        }
    }

    /// Queues `cmd` (never lost) and sends what fits.
    pub(crate) fn send(&mut self, cmd: EngineCommand) {
        match cmd.lane() {
            Lane::Urgent => self.wait_urgent.push(cmd),
            Lane::Bulk => self.wait_bulk.push(cmd),
        }
        self.flush();
    }

    /// Sends waiting commands as far as the lanes have room.
    pub(crate) fn flush(&mut self) {
        self.wait_urgent.flush(&mut self.urgent);
        self.wait_bulk.flush(&mut self.bulk);
    }

    /// Commands waiting in front of the lanes (not yet handed to the engine).
    pub(crate) fn waiting(&self) -> usize {
        self.wait_urgent.items.len() + self.wait_bulk.items.len()
    }

    /// Commands in the lanes that the engine has not taken yet.
    pub(crate) fn in_lanes(&self) -> usize {
        (URGENT_CAPACITY - self.urgent.slots()) + (BULK_CAPACITY - self.bulk.slots())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn param(node: u32, id: u64, val: f32) -> EngineCommand {
        EngineCommand::SetParam {
            node: NodeIdx(node),
            id: ParamId(id),
            val,
        }
    }

    fn values(w: &Waiting) -> Vec<(u32, f32)> {
        w.items
            .iter()
            .filter_map(|c| match c {
                EngineCommand::SetParam { node, val, .. } => Some((node.0, *val)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_last_value_wins_but_never_across_a_graph_swap() {
        let mut w = Waiting::default();
        w.push(param(1, 7, 0.1));
        w.push(param(2, 7, 0.2));
        w.push(param(1, 7, 0.3));
        assert_eq!(values(&w), [(1, 0.3), (2, 0.2)]);
        w.push(EngineCommand::SwapGraph(Box::new(empty_graph())));
        w.push(param(1, 7, 0.4));
        assert_eq!(values(&w), [(1, 0.3), (2, 0.2), (1, 0.4)]);
    }

    fn empty_graph() -> crate::graph::CompiledGraph {
        let mut b = crate::graph::GraphBuilder::new();
        let n = b.add(Box::new(crate::nodes::Mix::new(2)));
        b.set_output(n);
        b.build(48_000.0, 64).unwrap()
    }

    #[test]
    fn nothing_is_lost_when_the_lane_is_full_and_order_is_kept() {
        let (tx, mut rx) = rtrb::RingBuffer::new(4);
        let (utx, _urx) = rtrb::RingBuffer::new(4);
        let mut q = CommandQueue::new(utx, tx);
        for i in 0..10 {
            q.send(param(i, 1, i as f32));
        }
        assert_eq!(q.waiting(), 6);
        let mut got = Vec::new();
        while q.waiting() > 0 || !rx.is_empty() {
            while let Ok(EngineCommand::SetParam { node, .. }) = rx.pop() {
                got.push(node.0);
            }
            q.flush();
        }
        assert_eq!(got, (0..10).collect::<Vec<_>>());
    }

    #[test]
    fn transport_goes_in_the_urgent_lane() {
        assert_eq!(EngineCommand::Play.lane(), Lane::Urgent);
        assert_eq!(EngineCommand::SetRecording(true).lane(), Lane::Urgent);
        assert_eq!(param(0, 0, 0.0).lane(), Lane::Bulk);
    }
}
