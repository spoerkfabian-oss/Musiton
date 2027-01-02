//! Note length: makes notes a fixed musical length or time (they can only get shorter, as
//! a key's release is not known in advance), or stretches them (the note-off comes later).

use musiton_core::ids::ParamId;
use musiton_core::params::ParamInfo;
use musiton_engine::midi_fx::{ticks_after, Clock, EventBuf, MidiEffect, NoteLedger, PendingQueue};
use musiton_engine::node::{Event, EventKind, ProcessContext};

use super::Values;

/// Parameter ids.
pub mod id {
    /// Synced, Time or Stretch.
    pub const MODE: u64 = 0;
    /// Musical length (Synced).
    pub const LENGTH: u64 = 1;
    /// Length in milliseconds (Time).
    pub const TIME: u64 = 2;
    /// Stretch 100..800 % of the played length.
    pub const STRETCH: u64 = 3;
}

/// Modes.
pub const MODES: &[&str] = &["Synced", "Time", "Stretch"];
const STRETCH_MODE: usize = 2;
const TIME_MODE: usize = 1;

/// Musical lengths.
pub const LENGTHS: &[&str] = &[
    "1/64", "1/32T", "1/32", "1/16T", "1/16", "1/8T", "1/8", "1/4T", "1/4", "1/2", "1 bar",
    "2 bars", "4 bars",
];
/// [`LENGTHS`] in ticks (a bar is four beats).
const LENGTH_TICKS: [f64; 13] = [
    60.0, 80.0, 120.0, 160.0, 240.0, 320.0, 480.0, 640.0, 960.0, 1920.0, 3840.0, 7680.0, 15360.0,
];

/// Parameters.
pub const PARAMS: [ParamInfo; 4] = [
    ParamInfo::choice(id::MODE, "Mode", MODES, 0),
    ParamInfo::choice(id::LENGTH, "Length", LENGTHS, 4),
    ParamInfo::new(id::TIME, "Time", 10.0, 5000.0, 100.0)
        .log()
        .unit("ms"),
    ParamInfo::new(id::STRETCH, "Stretch", 100.0, 800.0, 200.0).unit("%"),
];

/// Factory presets.
pub const PRESETS: crate::effects::presets::Presets = &[
    ("Init", &[]),
    ("Staccato 1/32", &[(id::MODE, 0.0), (id::LENGTH, 2.0)]),
    ("Stab 1/8", &[(id::MODE, 0.0), (id::LENGTH, 6.0)]),
    ("Spiccato 120 ms", &[(id::MODE, 1.0), (id::TIME, 120.0)]),
    // Notes drawn end to end overlap a little, so mono synths slide.
    ("Legato 120 %", &[(id::MODE, 2.0), (id::STRETCH, 120.0)]),
    ("Stretch 200 %", &[(id::MODE, 2.0), (id::STRETCH, 200.0)]),
];

/// Nothing known about the input note.
const IDLE: u8 = 0;
/// Its output note sounds.
const SOUNDING: u8 = 1;
/// Its output note already ended (length reached): swallow the note-off.
const ENDED: u8 = 2;
/// Its key was released; the stretched note-off is queued.
const RELEASING: u8 = 3;

#[derive(Debug, Clone, Copy, Default)]
struct Held {
    state: u8,
    /// Note-offs still to come for notes on this key that ended because it was struck again.
    drop: u8,
    /// Clock position of the note-on.
    start: u64,
}

/// The note-length effect.
pub struct NoteLength {
    p: Values<4>,
    notes: Box<[[Held; 128]; 16]>,
    queue: PendingQueue<256>,
    ledger: NoteLedger,
}

impl Default for NoteLength {
    fn default() -> Self {
        Self {
            p: Values::new(&PARAMS),
            notes: Box::new([[Held::default(); 128]; 16]),
            queue: PendingQueue::default(),
            ledger: NoteLedger::default(),
        }
    }
}

impl NoteLength {
    fn held(&mut self, ch: u8, key: u8) -> Option<&mut Held> {
        self.notes
            .get_mut(usize::from(ch))
            .and_then(|k| k.get_mut(usize::from(key)))
    }

    /// Sends the queued note-offs due before `until`.
    fn drain(&mut self, until: u64, base: u64, out: &mut EventBuf) {
        while let Some((p, kind)) = self.queue.pop_due(until) {
            if let EventKind::NoteOff { ch, key } = kind {
                if let Some(h) = self.held(ch, key) {
                    h.state = match h.state {
                        SOUNDING => ENDED,
                        RELEASING => IDLE,
                        s => s,
                    };
                }
            }
            self.ledger.emit(out, p.saturating_sub(base) as u32, kind);
        }
    }

    /// Ends the note on (ch, key) now (its queued note-off goes).
    fn end_now(&mut self, ch: u8, key: u8, offset: u32, out: &mut EventBuf) {
        self.queue
            .remove_where(|_, k| *k == EventKind::NoteOff { ch, key });
        self.ledger
            .emit(out, offset, EventKind::NoteOff { ch, key });
    }

    /// Queues the note-off of (ch, key) at `pos`, or sends it now when the queue is full.
    fn end_at(&mut self, ch: u8, key: u8, pos: u64, offset: u32, out: &mut EventBuf) {
        let off = EventKind::NoteOff { ch, key };
        if !self.queue.push(pos, off) {
            self.ledger.emit(out, offset, off);
        }
    }
}

impl MidiEffect for NoteLength {
    fn params(&self) -> &[ParamInfo] {
        self.p.params()
    }

    fn set_param(&mut self, id: ParamId, value: f32) {
        self.p.set(id, value);
    }

    fn prepare(&mut self, _sample_rate: f32) {}

    fn process(&mut self, ctx: &ProcessContext, clock: Clock, input: &[Event], out: &mut EventBuf) {
        let mode = self.p.index(id::MODE as usize);
        for e in input {
            let at = clock.pos + u64::from(e.offset);
            // Note-offs due at this sample go first (a repeated note starts again).
            self.drain(at + 1, clock.pos, out);
            match e.kind {
                EventKind::NoteOn { ch, key, .. } => {
                    let state = self.held(ch, key).map_or(IDLE, |h| h.state);
                    if state == SOUNDING || state == RELEASING {
                        self.end_now(ch, key, e.offset, out);
                    }
                    if let Some(h) = self.held(ch, key) {
                        if state == SOUNDING || state == ENDED {
                            h.drop = h.drop.saturating_add(1);
                        }
                    }
                    if !self.ledger.emit(out, e.offset, e.kind) {
                        if let Some(h) = self.held(ch, key) {
                            h.state = ENDED;
                        }
                        continue;
                    }
                    if let Some(h) = self.held(ch, key) {
                        h.state = SOUNDING;
                        h.start = at;
                    }
                    if mode != STRETCH_MODE {
                        let end = if mode == TIME_MODE {
                            let ms = f64::from(self.p.get(id::TIME as usize));
                            let len = (ms * f64::from(ctx.sample_rate) / 1000.0).round() as u64;
                            at + len.max(1)
                        } else {
                            let len = LENGTH_TICKS
                                .get(self.p.index(id::LENGTH as usize))
                                .copied()
                                .unwrap_or(240.0);
                            ticks_after(ctx, clock, at, len)
                        };
                        self.end_at(ch, key, end, e.offset, out);
                    }
                }
                EventKind::NoteOff { ch, key } => {
                    let Some(h) = self.held(ch, key).map(|h| *h) else {
                        continue;
                    };
                    if h.drop > 0 {
                        if let Some(h) = self.held(ch, key) {
                            h.drop -= 1;
                        }
                        continue;
                    }
                    match h.state {
                        SOUNDING if mode == STRETCH_MODE => {
                            let factor = f64::from(self.p.get(id::STRETCH as usize)) / 100.0;
                            let len = at.saturating_sub(h.start) as f64 * factor;
                            let end = h.start + (len.round() as u64).max(1);
                            self.queue
                                .remove_where(|_, k| *k == EventKind::NoteOff { ch, key });
                            self.end_at(ch, key, end.max(at), e.offset, out);
                            if let Some(h) = self.held(ch, key) {
                                h.state = RELEASING;
                            }
                        }
                        SOUNDING => {
                            self.end_now(ch, key, e.offset, out);
                            if let Some(h) = self.held(ch, key) {
                                h.state = IDLE;
                            }
                        }
                        ENDED => {
                            if let Some(h) = self.held(ch, key) {
                                h.state = IDLE;
                            }
                        }
                        // It started before the effect was on.
                        _ => {
                            out.push(*e);
                        }
                    }
                }
                EventKind::AllNotesOff => {
                    self.forget();
                    out.push(*e);
                }
                _ => {
                    out.push(*e);
                }
            }
        }
        self.drain(clock.pos + ctx.frames as u64, clock.pos, out);
    }

    fn stop_output(&mut self, out: &mut EventBuf, offset: u32) {
        self.ledger.release_all(out, offset);
        self.queue.clear();
        for h in self.notes.iter_mut().flatten() {
            h.state = match h.state {
                SOUNDING | ENDED => ENDED,
                _ => IDLE,
            };
        }
    }

    fn forget(&mut self) {
        self.queue.clear();
        self.ledger.clear();
        for h in self.notes.iter_mut().flatten() {
            *h = Held::default();
        }
    }
}
