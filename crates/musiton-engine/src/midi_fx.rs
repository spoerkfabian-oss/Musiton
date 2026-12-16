//! MIDI effects: they change the notes of an instrument track before its instrument plays
//! them (arpeggiator, chord, scale, …). They run inside [`crate::nodes::MidiTrack`] on the
//! audio thread, so they must not allocate, lock or panic.

use musiton_core::ids::ParamId;

use crate::node::{Event, ParamInfo, ProcessContext};

/// Number of events an [`EventBuf`] holds.
pub const EVENT_BUF_CAPACITY: usize = 1024;

/// Parameter id of the bypass switch inside every MIDI-effect slot (1 = bypassed).
pub const MIDI_FX_BYPASS: u64 = 1000;

/// The [`ParamId`] a [`crate::nodes::MidiTrack`] uses for parameter `id` of the MIDI effect
/// in chain slot `slot` (above every `u32`, so it never meets a plugin's own ids).
pub fn midi_fx_param(slot: usize, id: u64) -> ParamId {
    ParamId((1 << 40) + slot as u64 * 1024 + id)
}

/// Where a MIDI effect is in time for the current block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clock {
    /// Position of the block's first frame in samples: the song position while the
    /// transport runs, otherwise the chain's own free-running counter.
    pub pos: u64,
    /// Whether `pos` is the song position (transport running).
    pub synced: bool,
}

/// A fixed-capacity list of events, allocated off the audio thread.
#[derive(Debug, Clone)]
pub struct EventBuf {
    events: Vec<Event>,
}

impl Default for EventBuf {
    fn default() -> Self {
        Self {
            events: Vec::with_capacity(EVENT_BUF_CAPACITY),
        }
    }
}

impl EventBuf {
    /// Adds `e`; returns `false` (and drops it) when the buffer is full.
    pub fn push(&mut self, e: Event) -> bool {
        if self.events.len() < EVENT_BUF_CAPACITY {
            self.events.push(e);
            true
        } else {
            false
        }
    }

    /// Room left before the buffer is full.
    pub fn free(&self) -> usize {
        EVENT_BUF_CAPACITY - self.events.len()
    }

    /// Removes every event (keeps the memory).
    pub fn clear(&mut self) {
        self.events.clear();
    }

    /// The events, in the order they were pushed.
    pub fn as_slice(&self) -> &[Event] {
        &self.events
    }

    /// Sorts the events by offset, keeping the order of events at the same offset
    /// (no allocation: insertion sort, the lists are short and nearly sorted).
    pub fn sort(&mut self) {
        for i in 1..self.events.len() {
            let mut j = i;
            while j > 0 && self.events[j - 1].offset > self.events[j].offset {
                self.events.swap(j - 1, j);
                j -= 1;
            }
        }
    }
}

/// A MIDI effect: turns the events of one block into new events (audio thread).
pub trait MidiEffect: Send {
    /// Parameters this effect exposes (ids are their index).
    fn params(&self) -> &[ParamInfo];
    /// Sets a parameter (plain value, as in [`ParamInfo`]).
    fn set_param(&mut self, id: ParamId, value: f32);
    /// Called before use, off the audio thread. Allocate here.
    fn prepare(&mut self, sample_rate: f32);
    /// Processes one block: reads `input` (sorted by offset) and writes the result into
    /// `out` (empty when called). Events for later blocks wait inside the effect.
    fn process(&mut self, ctx: &ProcessContext, clock: Clock, input: &[Event], out: &mut EventBuf);
    /// Ends everything this effect is holding: note-offs at `offset` for every note it
    /// started, and drops what it had queued for later.
    fn stop_output(&mut self, out: &mut EventBuf, offset: u32);
    /// Forgets every held and queued note without sending anything (after all notes
    /// were switched off anyway).
    fn forget(&mut self);
}
