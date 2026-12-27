//! The UI side of the command queue: two lanes into the audio thread and a waiting room
//! in front of them, so no command is lost while the engine runs.
//!
//! - **Urgent lane**: transport, tempo and meter (positions depend on them), recording
//!   setup, live notes and the live-input switches of MIDI tracks, auditions. The engine
//!   takes these first, so Play never waits behind thousands of knob values.
//! - **Bulk lane**: graphs, parameter values, node data, automation.
//! - **Graph fence**: every graph gets a number. Play, count-in, record-on and the
//!   live-input switches carry the number of the last graph sent before them; the engine
//!   holds them (and the urgent commands after them) until it runs that graph or a newer
//!   one, so a recording never starts in a graph without its recorders. A Stop behind a
//!   held command cancels it.
//! - **Waiting room** (UI thread only): what does not fit into a lane waits here, in
//!   order, and is sent on the next [`CommandQueue::flush`] (the app calls it every frame
//!   and repaints while something waits). While a command waits, a newer one for the same
//!   target replaces it in place (the last knob value wins). A new graph replaces a
//!   waiting graph together with the parameters, notes and automation waiting for it (it
//!   is built with the current values), so the room stays small even when the audio
//!   device stops taking blocks; auditions replace each other too.

use std::any::TypeId;
use std::collections::{HashMap, VecDeque};

use musiton_core::ids::ParamId;

use crate::command::EngineCommand;
use crate::graph::NodeIdx;
use crate::nodes::{MIDI_TRACK_CAPTURE, MIDI_TRACK_LIVE};

/// Capacity of the urgent lane.
pub(crate) const URGENT_CAPACITY: usize = 1024;
/// Capacity of the bulk lane.
pub(crate) const BULK_CAPACITY: usize = 8192;
/// Most urgent commands kept waiting; beyond it the oldest preview note-ons are dropped
/// (only when the engine has stopped taking commands for a long time).
const MAX_URGENT_WAITING: usize = 4096;

/// A command in a lane with its graph number: for a graph swap, the number of that graph;
/// for a fenced command, the graph the engine must run before applying it; otherwise 0.
pub(crate) struct Fenced {
    pub(crate) graph: u64,
    pub(crate) cmd: EngineCommand,
}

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
    /// A node can take several kinds of data: one entry per kind.
    Data(NodeIdx, TypeId),
    Tempo,
    Meter,
    Keys,
    Automation,
    Audition,
}

impl EngineCommand {
    pub(crate) fn lane(&self) -> Lane {
        match self {
            EngineCommand::Play
            | EngineCommand::Stop
            | EngineCommand::CountIn { .. }
            | EngineCommand::Locate(_)
            | EngineCommand::SetLoop(_)
            | EngineCommand::SetTempoMap(_)
            | EngineCommand::SetMeter(_)
            | EngineCommand::SetKeys(_)
            | EngineCommand::SetMetronome(_)
            | EngineCommand::SetPrefs(_)
            | EngineCommand::SetInput(_)
            | EngineCommand::SetRecording(_)
            | EngineCommand::SetPunch(_)
            | EngineCommand::SetMidiInput(_)
            | EngineCommand::PreviewNote { .. }
            | EngineCommand::Audition(_) => Lane::Urgent,
            EngineCommand::SetParam { id, .. } if is_live_switch(*id) => Lane::Urgent,
            EngineCommand::SetAutomation(_)
            | EngineCommand::SwapGraph(_)
            | EngineCommand::NodeData { .. }
            | EngineCommand::SetParam { .. } => Lane::Bulk,
        }
    }

    /// Must not overtake a graph sent before it.
    fn waits_for_graph(&self) -> bool {
        match self {
            EngineCommand::Play
            | EngineCommand::CountIn { .. }
            | EngineCommand::SetRecording(true) => true,
            EngineCommand::SetParam { id, .. } => is_live_switch(*id),
            _ => false,
        }
    }

    /// Bound to the node numbers of one graph.
    fn node_bound(&self) -> bool {
        matches!(
            self,
            EngineCommand::SetParam { .. }
                | EngineCommand::NodeData { .. }
                | EngineCommand::SetAutomation(_)
        )
    }

    fn target(&self) -> Option<Target> {
        match self {
            EngineCommand::SetParam { node, id, .. } => Some(Target::Param(*node, *id)),
            EngineCommand::NodeData { node, data } => Some(Target::Data(*node, (**data).type_id())),
            EngineCommand::SetTempoMap(_) => Some(Target::Tempo),
            EngineCommand::SetMeter(_) => Some(Target::Meter),
            EngineCommand::SetKeys(_) => Some(Target::Keys),
            EngineCommand::SetAutomation(_) => Some(Target::Automation),
            EngineCommand::Audition(_) => Some(Target::Audition),
            _ => None,
        }
    }
}

/// The live-input switches of a MIDI track: they decide where live notes (urgent) go.
fn is_live_switch(id: ParamId) -> bool {
    id == MIDI_TRACK_LIVE || id == MIDI_TRACK_CAPTURE
}

/// Commands waiting for room in one lane, in order, with replace-in-place by target.
#[derive(Default)]
struct Waiting {
    items: VecDeque<Fenced>,
    /// Sequence number of `items[0]`.
    front: u64,
    /// Sequence number of the waiting command for each target.
    by_target: HashMap<Target, u64>,
}

impl Waiting {
    fn push(&mut self, f: Fenced) {
        match f.cmd {
            EngineCommand::SwapGraph(_) => {
                // The new graph is built with the current values: a waiting graph and
                // everything waiting for it (or for the running one) is out of date.
                self.retain(|x| {
                    !matches!(x.cmd, EngineCommand::SwapGraph(_)) && !x.cmd.node_bound()
                });
            }
            EngineCommand::Locate(_) => {
                // A later tempo must not move ahead of this position.
                self.by_target
                    .retain(|t, _| !matches!(t, Target::Tempo | Target::Meter));
            }
            _ => {}
        }
        let target = f.cmd.target();
        if let Some(seq) = target.and_then(|t| self.by_target.get(&t).copied()) {
            if let Some(slot) = seq
                .checked_sub(self.front)
                .and_then(|i| self.items.get_mut(i as usize))
                .filter(|slot| slot.graph == f.graph)
            {
                *slot = f;
                return;
            }
        }
        let seq = self.front + self.items.len() as u64;
        if let Some(t) = target {
            self.by_target.insert(t, seq);
        }
        self.items.push_back(f);
    }

    /// Keeps only the waiting commands for which `keep` is true (renumbers them).
    fn retain(&mut self, mut keep: impl FnMut(&Fenced) -> bool) {
        self.items.retain(|x| keep(x));
        self.by_target.clear();
        for (i, x) in self.items.iter().enumerate() {
            if let Some(t) = x.cmd.target() {
                self.by_target.insert(t, self.front + i as u64);
            }
        }
    }

    /// Moves waiting commands into `lane` until it is full.
    fn flush(&mut self, lane: &mut rtrb::Producer<Fenced>) {
        while let Some(f) = self.items.pop_front() {
            let target = f.cmd.target();
            match lane.push(f) {
                Ok(()) => {
                    if let Some(t) = target {
                        if self.by_target.get(&t) == Some(&self.front) {
                            self.by_target.remove(&t);
                        }
                    }
                    self.front += 1;
                }
                Err(rtrb::PushError::Full(f)) => {
                    self.items.push_front(f);
                    break;
                }
            }
        }
    }
}

/// The UI side of both lanes.
pub(crate) struct CommandQueue {
    urgent: rtrb::Producer<Fenced>,
    bulk: rtrb::Producer<Fenced>,
    wait_urgent: Waiting,
    wait_bulk: Waiting,
    /// Number of the last graph sent.
    graphs_sent: u64,
}

impl CommandQueue {
    pub(crate) fn new(urgent: rtrb::Producer<Fenced>, bulk: rtrb::Producer<Fenced>) -> Self {
        Self {
            urgent,
            bulk,
            wait_urgent: Waiting::default(),
            wait_bulk: Waiting::default(),
            graphs_sent: 0,
        }
    }

    /// Queues `cmd` and sends what fits.
    pub(crate) fn send(&mut self, cmd: EngineCommand) {
        let graph = if matches!(cmd, EngineCommand::SwapGraph(_)) {
            self.graphs_sent += 1;
            self.graphs_sent
        } else if cmd.waits_for_graph() {
            self.graphs_sent
        } else {
            0
        };
        let f = Fenced { graph, cmd };
        match f.cmd.lane() {
            Lane::Urgent => {
                self.wait_urgent.push(f);
                if self.wait_urgent.items.len() > MAX_URGENT_WAITING {
                    let mut extra = self.wait_urgent.items.len() - MAX_URGENT_WAITING;
                    self.wait_urgent.retain(|x| {
                        let drop = extra > 0
                            && matches!(x.cmd, EngineCommand::PreviewNote { on: true, .. });
                        // `retain` visits in order: this drops the oldest note-ons (never a
                        // note-off, which could leave a note hanging).
                        extra -= usize::from(drop);
                        !drop
                    });
                }
            }
            Lane::Bulk => self.wait_bulk.push(f),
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
        let used = |p: &rtrb::Producer<Fenced>| p.buffer().capacity() - p.slots();
        used(&self.urgent) + used(&self.bulk)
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

    fn plain(cmd: EngineCommand) -> Fenced {
        Fenced { graph: 0, cmd }
    }

    fn values(w: &Waiting) -> Vec<(u32, f32)> {
        w.items
            .iter()
            .filter_map(|f| match f.cmd {
                EngineCommand::SetParam { node, val, .. } => Some((node.0, val)),
                _ => None,
            })
            .collect()
    }

    fn empty_graph() -> crate::graph::CompiledGraph {
        let mut b = crate::graph::GraphBuilder::new();
        let n = b.add(Box::new(crate::nodes::Mix::new(2)));
        b.set_output(n);
        b.build(48_000.0, 64).unwrap()
    }

    #[test]
    fn the_last_value_wins() {
        let mut w = Waiting::default();
        w.push(plain(param(1, 7, 0.1)));
        w.push(plain(param(2, 7, 0.2)));
        w.push(plain(param(1, 7, 0.3)));
        assert_eq!(values(&w), [(1, 0.3), (2, 0.2)]);
    }

    #[test]
    fn a_new_graph_replaces_the_waiting_graph_and_what_waits_for_it() {
        // A one-slot lane that nobody empties: everything after the first stays waiting.
        let (tx, _rx) = rtrb::RingBuffer::new(1);
        let (utx, _urx) = rtrb::RingBuffer::new(4);
        let mut q = CommandQueue::new(utx, tx);
        q.send(param(9, 9, 0.0));
        q.send(EngineCommand::SwapGraph(Box::new(empty_graph())));
        q.send(param(1, 7, 0.1));
        q.send(EngineCommand::SetAutomation(None));
        q.send(EngineCommand::SwapGraph(Box::new(empty_graph())));
        q.send(param(1, 7, 0.4));
        let graphs: Vec<u64> = q
            .wait_bulk
            .items
            .iter()
            .filter(|f| matches!(f.cmd, EngineCommand::SwapGraph(_)))
            .map(|f| f.graph)
            .collect();
        assert_eq!(graphs, [2]);
        assert_eq!(values(&q.wait_bulk), [(1, 0.4)]);
        assert_eq!(q.waiting(), 2);
    }

    #[test]
    fn a_tempo_never_moves_ahead_of_a_waiting_locate() {
        let mut w = Waiting::default();
        w.push(plain(EngineCommand::SetTempoMap(Box::default())));
        w.push(plain(EngineCommand::Locate(musiton_core::SamplePos(5))));
        w.push(plain(EngineCommand::SetTempoMap(Box::default())));
        let kinds: Vec<bool> = w
            .items
            .iter()
            .map(|f| matches!(f.cmd, EngineCommand::Locate(_)))
            .collect();
        assert_eq!(kinds, [false, true, false]);
    }

    #[test]
    fn nothing_is_lost_when_the_lane_is_full_and_order_is_kept() {
        let (tx, mut rx) = rtrb::RingBuffer::new(4);
        let (utx, _urx) = rtrb::RingBuffer::new(4);
        let mut q = CommandQueue::new(utx, tx);
        for i in 0..10 {
            q.send(param(i, 1, i as f32));
        }
        assert_eq!((q.waiting(), q.in_lanes()), (6, 4));
        let mut got = Vec::new();
        while q.waiting() > 0 || !rx.is_empty() {
            while let Ok(Fenced {
                cmd: EngineCommand::SetParam { node, .. },
                ..
            }) = rx.pop()
            {
                got.push(node.0);
            }
            q.flush();
        }
        assert_eq!(got, (0..10).collect::<Vec<_>>());
    }

    #[test]
    fn fenced_commands_carry_the_number_of_the_last_graph_sent() {
        let (tx, mut rx) = rtrb::RingBuffer::new(16);
        let (utx, mut urx) = rtrb::RingBuffer::new(16);
        let mut q = CommandQueue::new(utx, tx);
        q.send(EngineCommand::Play);
        q.send(EngineCommand::SwapGraph(Box::new(empty_graph())));
        q.send(EngineCommand::SetRecording(true));
        q.send(EngineCommand::Stop);
        q.send(param(3, MIDI_TRACK_LIVE.0, 1.0));
        let urgent: Vec<u64> = std::iter::from_fn(|| urx.pop().ok())
            .map(|f| f.graph)
            .collect();
        assert_eq!(urgent, [0, 1, 0, 1]);
        assert_eq!(rx.pop().map(|f| f.graph).ok(), Some(1));
    }

    #[test]
    fn lanes() {
        assert_eq!(
            EngineCommand::SetTempoMap(Box::default()).lane(),
            Lane::Urgent
        );
        assert_eq!(EngineCommand::Play.lane(), Lane::Urgent);
        assert_eq!(EngineCommand::SetRecording(true).lane(), Lane::Urgent);
        assert_eq!(param(0, MIDI_TRACK_LIVE.0, 1.0).lane(), Lane::Urgent);
        assert_eq!(param(0, 0, 0.0).lane(), Lane::Bulk);
    }
}
