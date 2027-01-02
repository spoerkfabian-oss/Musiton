//! Live MIDI on its way from the keyboard to the tracks: nothing that was pressed may sound
//! for ever. Runs on the audio thread: no allocation after [`LiveMidi::new`].

use std::collections::VecDeque;

use crate::midi_fx::NOTE_OFF_RESERVE;
use crate::node::{Event, EventKind};

/// Most events that wait.
const WAITING: usize = 1024;
/// Most events handed out per block.
const PER_BLOCK: usize = 256;

/// The events that wait, and those of the next block.
#[derive(Debug)]
pub(crate) struct LiveMidi {
    waiting: VecDeque<EventKind>,
    block: Vec<Event>,
}

impl LiveMidi {
    pub(crate) fn new() -> Self {
        Self {
            waiting: VecDeque::with_capacity(WAITING),
            block: Vec::with_capacity(PER_BLOCK),
        }
    }

    /// Whether another event of any kind fits. What does not fit stays in the input ring.
    pub(crate) fn has_room(&self) -> bool {
        self.waiting.len() + NOTE_OFF_RESERVE < WAITING
    }

    /// Queues `kind`. When too much waits, note-offs still fit; where even they do not,
    /// every note ends.
    pub(crate) fn push(&mut self, kind: EventKind) {
        let ends = matches!(kind, EventKind::NoteOff { .. } | EventKind::AllNotesOff);
        if self.has_room() || (ends && self.waiting.len() < WAITING) {
            self.waiting.push_back(kind);
        } else if ends {
            self.waiting.clear();
            self.waiting.push_back(EventKind::AllNotesOff);
        }
    }

    /// Hands out the events for the next block. All of them happen at its first sample,
    /// where a track plays note-offs before note-ons; so a note that was pressed and
    /// released since the last block ends one block later, and what follows waits with it.
    pub(crate) fn fill_block(&mut self) {
        while self.block.len() < PER_BLOCK {
            let Some(&kind) = self.waiting.front() else {
                return;
            };
            let too_early = |e: &Event| match (e.kind, kind) {
                (EventKind::NoteOn { ch, key, .. }, EventKind::NoteOff { ch: c, key: k }) => {
                    (ch, key) == (c, k)
                }
                (EventKind::NoteOn { .. }, EventKind::AllNotesOff) => true,
                _ => false,
            };
            if self.block.iter().any(too_early) {
                return;
            }
            self.waiting.pop_front();
            self.block.push(Event { offset: 0, kind });
        }
    }

    /// The events of the next block.
    pub(crate) fn block(&self) -> &[Event] {
        &self.block
    }

    /// The block was played.
    pub(crate) fn clear_block(&mut self) {
        self.block.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(key: u8) -> EventKind {
        EventKind::NoteOn {
            ch: 0,
            key,
            vel: 1.0,
        }
    }

    fn off(key: u8) -> EventKind {
        EventKind::NoteOff { ch: 0, key }
    }

    fn next(live: &mut LiveMidi) -> Vec<EventKind> {
        live.clear_block();
        live.fill_block();
        live.block().iter().map(|e| e.kind).collect()
    }

    #[test]
    fn a_tap_shorter_than_a_block_sounds_and_ends() {
        let mut live = LiveMidi::new();
        for kind in [on(60), on(64), off(60), on(67), EventKind::AllNotesOff] {
            live.push(kind);
        }
        assert_eq!(next(&mut live), [on(60), on(64)]);
        assert_eq!(next(&mut live), [off(60), on(67)]);
        assert_eq!(next(&mut live), [EventKind::AllNotesOff]);
        assert_eq!(next(&mut live), []);
    }

    #[test]
    fn a_flood_never_loses_the_end_of_a_note() {
        let mut live = LiveMidi::new();
        live.push(on(60));
        for i in 0..5000u32 {
            live.push(EventKind::Cc {
                ch: 0,
                cc: 1,
                val: i as f32,
            });
        }
        live.push(off(60));
        let heard: Vec<EventKind> = (0..8).flat_map(|_| next(&mut live)).collect();
        assert!(heard.contains(&on(60)) && heard.contains(&off(60)));
        // More note-offs than fit: everything ends.
        for _ in 0..3000 {
            live.push(off(61));
        }
        let heard: Vec<EventKind> = (0..8).flat_map(|_| next(&mut live)).collect();
        assert!(heard.contains(&EventKind::AllNotesOff));
    }
}
