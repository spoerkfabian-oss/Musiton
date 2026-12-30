//! MIDI effects: they change the notes of an instrument track before its instrument plays
//! them (arpeggiator, chord, scale, …). They run inside [`crate::nodes::MidiTrack`] on the
//! audio thread, so they must not allocate, lock or panic.
//!
//! Helpers for effects live here too: [`EventBuf`] (the block's events), [`PendingQueue`]
//! (events for later blocks), [`NoteLedger`] (which notes are sounding) and [`StepGrid`]
//! (tempo-synced steps that do not depend on the block size).

use musiton_core::ids::ParamId;
use musiton_core::{TempoMap, PPQ};

use crate::node::{Event, EventKind, ParamInfo, ProcessContext};

/// Number of events an [`EventBuf`] holds.
pub const EVENT_BUF_CAPACITY: usize = 1024;

/// Slots of an [`EventBuf`] kept free for note-offs: note-ons are refused once fewer are
/// left, so the notes that started can always end.
pub const NOTE_OFF_RESERVE: usize = 256;

/// Parameter id of the bypass switch inside every MIDI-effect slot (1 = bypassed).
pub const MIDI_FX_BYPASS: u64 = 1000;

/// The [`ParamId`] a [`crate::nodes::MidiTrack`] uses for parameter `id` of the MIDI effect
/// in chain slot `slot` (above every `u32`, so it never meets a plugin's own ids).
pub fn midi_fx_param(slot: usize, id: u64) -> ParamId {
    ParamId(MIDI_FX_PARAM_BASE + slot as u64 * MIDI_FX_PARAM_STRIDE + id)
}

/// First parameter id of the MIDI-effect slots (see [`midi_fx_param`]).
pub(crate) const MIDI_FX_PARAM_BASE: u64 = 1 << 40;
/// Parameter ids per MIDI-effect slot (see [`midi_fx_param`]).
pub(crate) const MIDI_FX_PARAM_STRIDE: u64 = 1024;

/// Where a MIDI effect is in time for the current block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clock {
    /// Position of the block's first frame in samples: the song position while the
    /// transport runs, otherwise the chain's own free-running counter.
    pub pos: u64,
    /// Whether `pos` is the song position (transport running).
    pub synced: bool,
}

/// Slots that must stay free after `kind`: note-ons leave room for their
/// note-offs, pitch changes for both, everything else may use the last slot.
fn room_for(kind: &EventKind, reserve: usize) -> usize {
    match kind {
        EventKind::NoteOn { .. } => reserve,
        EventKind::Tune { .. } | EventKind::Shade { .. } => 2 * reserve,
        _ => 0,
    }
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
    /// Adds `e`; returns `false` (and drops it) when the buffer is full. Note-ons are
    /// refused once only [`NOTE_OFF_RESERVE`] slots are left, pitch changes earlier.
    pub fn push(&mut self, e: Event) -> bool {
        if self.free() > room_for(&e.kind, NOTE_OFF_RESERVE) {
            self.events.push(e);
            true
        } else {
            false
        }
    }

    /// [`EventBuf::push`] of `kind` at `offset`.
    pub fn push_at(&mut self, offset: u32, kind: EventKind) -> bool {
        self.push(Event { offset, kind })
    }

    /// Room left before the buffer is full.
    pub fn free(&self) -> usize {
        EVENT_BUF_CAPACITY.saturating_sub(self.events.len())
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

/// Events waiting for a later sample position (absolute clock positions), at most `N`.
/// Lives inside the effect, so it never allocates.
#[derive(Debug, Clone)]
pub struct PendingQueue<const N: usize> {
    items: [(u64, EventKind); N],
    len: usize,
}

impl<const N: usize> Default for PendingQueue<N> {
    fn default() -> Self {
        Self {
            items: [(0, EventKind::AllNotesOff); N],
            len: 0,
        }
    }
}

impl<const N: usize> PendingQueue<N> {
    /// Number of queued events.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether nothing is queued.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Drops everything queued.
    pub fn clear(&mut self) {
        self.len = 0;
    }

    /// Queues `kind` for clock position `pos`. Returns `false` when it does not fit:
    /// note-ons are refused once a quarter of the queue is left (room for their
    /// note-offs), everything else only when the queue is full. A caller whose note-off
    /// did not fit sends it at once.
    pub fn push(&mut self, pos: u64, kind: EventKind) -> bool {
        if N - self.len <= room_for(&kind, N / 4) {
            return false;
        }
        match self.items.get_mut(self.len) {
            Some(slot) => {
                *slot = (pos, kind);
                self.len += 1;
                true
            }
            None => false,
        }
    }

    /// Position of the earliest queued event.
    pub fn next_pos(&self) -> Option<u64> {
        self.queued().iter().map(|(p, _)| *p).min()
    }

    /// Removes and returns the earliest event before `until` (of several at the same
    /// position, the one queued first).
    pub fn pop_due(&mut self, until: u64) -> Option<(u64, EventKind)> {
        let mut best: Option<(usize, u64)> = None;
        for (i, (p, _)) in self.queued().iter().enumerate() {
            if *p < until && best.is_none_or(|(_, b)| *p < b) {
                best = Some((i, *p));
            }
        }
        let (i, _) = best?;
        let item = self.items.get(i).copied()?;
        self.remove_at(i);
        Some(item)
    }

    /// Removes every queued event `f` returns `true` for; returns how many.
    pub fn remove_where(&mut self, mut f: impl FnMut(u64, &EventKind) -> bool) -> usize {
        let mut kept = 0;
        for i in 0..self.len {
            let Some(item) = self.items.get(i).copied() else {
                break;
            };
            if !f(item.0, &item.1) {
                if let Some(slot) = self.items.get_mut(kept) {
                    *slot = item;
                }
                kept += 1;
            }
        }
        let removed = self.len - kept;
        self.len = kept;
        removed
    }

    fn queued(&self) -> &[(u64, EventKind)] {
        self.items.get(..self.len).unwrap_or(&[])
    }

    fn remove_at(&mut self, i: usize) {
        if i < self.len {
            if let Some(tail) = self.items.get_mut(i..self.len) {
                tail.rotate_left(1);
            }
            self.len -= 1;
        }
    }
}

/// Counts the sounding notes per (channel, key).
///
/// At the end of a MIDI-effect chain it holds a note-off back until the last overlapping
/// note on that key ends; inside an effect it remembers what the effect started, so the
/// effect can end it ([`NoteLedger::release_all`]).
#[derive(Debug, Clone)]
pub struct NoteLedger {
    counts: [[u8; 128]; 16],
    total: u32,
}

impl Default for NoteLedger {
    fn default() -> Self {
        Self {
            counts: [[0; 128]; 16],
            total: 0,
        }
    }
}

impl NoteLedger {
    /// Notes this event starts or ends are counted. Returns whether the event should be
    /// passed on: a note-off only when it ends the last note on its key (or when the key
    /// was not sounding at all).
    pub fn track(&mut self, kind: &EventKind) -> bool {
        match *kind {
            EventKind::NoteOn { ch, key, .. } => {
                if let Some(c) = self.count_mut(ch, key) {
                    if *c < u8::MAX {
                        *c += 1;
                        self.total += 1;
                    }
                }
                true
            }
            EventKind::NoteOff { ch, key } => match self.count_mut(ch, key) {
                Some(c) if *c > 0 => {
                    *c -= 1;
                    let last = *c == 0;
                    self.total = self.total.saturating_sub(1);
                    last
                }
                _ => true,
            },
            EventKind::AllNotesOff => {
                self.clear();
                true
            }
            _ => true,
        }
    }

    /// Pushes `kind` at `offset` into `out` and counts it if it fit. Returns whether it fit.
    pub fn emit(&mut self, out: &mut EventBuf, offset: u32, kind: EventKind) -> bool {
        let fit = out.push_at(offset, kind);
        if fit {
            self.track(&kind);
        }
        fit
    }

    /// Note-offs at `offset` for every counted note (one per count), then forgets them. If
    /// they do not all fit, everything on the track is ended instead: no note may hang.
    pub fn release_all(&mut self, out: &mut EventBuf, offset: u32) {
        if self.total as usize > out.free() {
            if !out.push_at(offset, EventKind::AllNotesOff) {
                return;
            }
        } else if self.total > 0 {
            for (ch, keys) in self.counts.iter().enumerate() {
                for (key, &n) in keys.iter().enumerate() {
                    for _ in 0..n {
                        out.push_at(
                            offset,
                            EventKind::NoteOff {
                                ch: ch as u8,
                                key: key as u8,
                            },
                        );
                    }
                }
            }
        }
        self.clear();
    }

    /// Forgets every note.
    pub fn clear(&mut self) {
        if self.total > 0 {
            self.counts = [[0; 128]; 16];
        }
        self.total = 0;
    }

    /// How often `key` on `ch` is sounding.
    pub fn count(&self, ch: u8, key: u8) -> u8 {
        self.counts
            .get(usize::from(ch))
            .and_then(|k| k.get(usize::from(key)))
            .copied()
            .unwrap_or(0)
    }

    /// Whether no note is sounding.
    pub fn is_silent(&self) -> bool {
        self.total == 0
    }

    fn count_mut(&mut self, ch: u8, key: u8) -> Option<&mut u8> {
        self.counts
            .get_mut(usize::from(ch))
            .and_then(|k| k.get_mut(usize::from(key)))
    }
}

/// Mixes two numbers into a well-spread hash (SplitMix64); for repeatable "random"
/// choices that depend only on positions and settings.
pub fn hash(a: u64, b: u64) -> u64 {
    let mut z = a ^ b.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Samples per tick at the tempo where the block starts (for the free clock).
fn samples_per_tick(ctx: &ProcessContext) -> f64 {
    let sr = f64::from(ctx.sample_rate);
    let tick = ctx.tempo.sample_to_tick(ctx.sample_pos as f64, sr);
    let bpm = ctx.tempo.bpm_at(tick).max(1.0);
    60.0 / (bpm * PPQ as f64) * sr
}

/// The clock position `ticks` after `pos`: along the tempo map while synced, at the
/// current tempo otherwise. Always later than `pos` for positive `ticks`.
pub fn ticks_after(ctx: &ProcessContext, clock: Clock, pos: u64, ticks: f64) -> u64 {
    let end = if clock.synced {
        let sr = f64::from(ctx.sample_rate);
        let t = ctx.tempo.sample_to_tick(pos as f64, sr);
        ctx.tempo.tick_to_sample(t + ticks, sr).round().max(0.0) as u64
    } else {
        pos + (ticks * samples_per_tick(ctx)).round().max(0.0) as u64
    };
    if ticks > 0.0 {
        end.max(pos + 1)
    } else {
        end
    }
}

/// A grid of musical steps (e.g. sixteenths) in clock positions.
///
/// While synced, step `k` is at tick `k · step_ticks` of the song (so steps do not depend
/// on where blocks start); on the free clock, step `base` is at `origin` and the steps
/// follow at the current tempo. Odd steps are delayed by the swing.
#[derive(Debug, Clone, Copy)]
pub struct StepGrid<'a> {
    tempo: &'a TempoMap,
    sample_rate: f64,
    synced: bool,
    step_ticks: f64,
    swing: f64,
    step_samples: f64,
    origin: u64,
    base: u64,
}

impl<'a> StepGrid<'a> {
    /// Steps of `step_ticks` ticks for this block; `swing` 0..1 delays odd steps by up to
    /// two thirds of a step (0.5 = triplet shuffle). The free grid starts at 0.
    pub fn new(ctx: &ProcessContext<'a>, clock: Clock, step_ticks: f64, swing: f32) -> Self {
        let step_ticks = step_ticks.max(1.0);
        Self {
            tempo: ctx.tempo,
            sample_rate: f64::from(ctx.sample_rate),
            synced: clock.synced,
            step_ticks,
            swing: f64::from(swing.clamp(0.0, 1.0)),
            step_samples: (step_ticks * samples_per_tick(ctx)).max(1.0),
            origin: 0,
            base: 0,
        }
    }

    /// Free clock: step `base` (unswung) is at `origin`.
    pub fn anchor(&mut self, origin: u64, base: u64) {
        self.origin = origin;
        self.base = base;
    }

    /// Length of a step in samples at the current tempo.
    pub fn step_samples(&self) -> f64 {
        self.step_samples
    }

    /// Whether the steps follow the song (transport running).
    pub fn synced(&self) -> bool {
        self.synced
    }

    /// How far step `k` is delayed by the swing, in steps.
    pub fn swing_of(&self, k: u64) -> f64 {
        if k % 2 == 1 {
            self.swing * 2.0 / 3.0
        } else {
            0.0
        }
    }

    /// Clock position of the (fractional, unswung) step `steps`.
    pub fn pos_at(&self, steps: f64) -> u64 {
        if self.synced {
            self.tempo
                .tick_to_sample(steps * self.step_ticks, self.sample_rate)
                .round()
                .max(0.0) as u64
        } else {
            let rel = (steps - self.base as f64).max(0.0);
            self.origin + (rel * self.step_samples).round() as u64
        }
    }

    /// Clock position of step `k` (with swing).
    pub fn step_pos(&self, k: u64) -> u64 {
        self.pos_at(k as f64 + self.swing_of(k))
    }

    /// The first step at or after clock position `pos`.
    pub fn first_step_at_or_after(&self, pos: u64) -> u64 {
        let approx = if self.synced {
            let tick = self.tempo.sample_to_tick(pos as f64, self.sample_rate);
            (tick / self.step_ticks).floor().max(0.0) as u64
        } else {
            let rel = pos.saturating_sub(self.origin) as f64 / self.step_samples;
            self.base + rel.floor().max(0.0) as u64
        };
        let mut k = approx
            .saturating_sub(1)
            .max(if self.synced { 0 } else { self.base });
        while self.step_pos(k) < pos {
            k += 1;
        }
        k
    }

    /// The steps at clock positions `from..to`: (position, step index).
    pub fn steps(&self, from: u64, to: u64) -> impl Iterator<Item = (u64, u64)> + 'a {
        let grid = *self;
        let mut k = grid.first_step_at_or_after(from);
        std::iter::from_fn(move || {
            let p = grid.step_pos(k);
            (p < to).then(|| {
                k += 1;
                (p, k - 1)
            })
        })
    }
}

/// The steps of `step_ticks` (with `swing`, see [`StepGrid::new`]) inside this block, as
/// (frame offset, step index). Uses absolute positions only, so the steps are the same
/// whatever the block size.
pub fn steps_in_block<'a>(
    ctx: &ProcessContext<'a>,
    clock: Clock,
    step_ticks: f64,
    swing: f32,
) -> impl Iterator<Item = (u32, u64)> + 'a {
    let grid = StepGrid::new(ctx, clock, step_ticks, swing);
    grid.steps(clock.pos, clock.pos + ctx.frames as u64)
        .map(move |(p, k)| ((p - clock.pos) as u32, k))
}

/// A MIDI effect: turns the events of one block into new events (audio thread).
///
/// Rules every effect keeps:
/// - Events it does not change (controllers, pitch bend) pass through.
/// - [`EventKind::AllNotesOff`] passes through, and the effect forgets what it held.
/// - Every note it starts ends: it remembers what it sent for each held input note, so a
///   knob turned while a key is down still ends exactly the notes that key started.
pub trait MidiEffect: Send {
    /// Parameters this effect exposes (ids are their index).
    fn params(&self) -> &[ParamInfo];
    /// Sets a parameter (plain value, as in [`ParamInfo`]).
    fn set_param(&mut self, id: ParamId, value: f32);
    /// Called before use, off the audio thread. Allocate here.
    fn prepare(&mut self, sample_rate: f32);
    /// Processes one block: reads `input` (sorted by offset) and appends the result to
    /// `out` (it may already hold note-offs at offset 0). Events for later blocks wait
    /// inside the effect.
    fn process(&mut self, ctx: &ProcessContext, clock: Clock, input: &[Event], out: &mut EventBuf);
    /// Ends everything this effect is holding: note-offs at `offset` for every note it
    /// started, and drops what it had queued for later. Note-offs of input notes that
    /// arrive afterwards for those notes are swallowed.
    fn stop_output(&mut self, out: &mut EventBuf, offset: u32);
    /// Forgets every held and queued note without sending anything (after all notes
    /// were switched off anyway).
    fn forget(&mut self);
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_core::MeterSegment;

    fn ctx(tempo: &TempoMap, pos: u64, frames: usize, playing: bool) -> ProcessContext<'_> {
        ProcessContext {
            sample_rate: 48_000.0,
            frames,
            playing,
            sample_pos: pos,
            tempo,
            meter: MeterSegment::default(),
            key: None,
            metronome: None,
            inputs: &[],
            recording: false,
            punch: None,
            live_midi: &[],
        }
    }

    #[test]
    fn note_ons_leave_room_for_note_offs() {
        let mut buf = EventBuf::default();
        let on = EventKind::NoteOn {
            ch: 0,
            key: 60,
            vel: 1.0,
        };
        let ons = (0..EVENT_BUF_CAPACITY)
            .filter(|_| buf.push_at(0, on))
            .count();
        assert_eq!(ons, EVENT_BUF_CAPACITY - NOTE_OFF_RESERVE);
        let off = EventKind::NoteOff { ch: 0, key: 60 };
        let offs = (0..EVENT_BUF_CAPACITY)
            .filter(|_| buf.push_at(0, off))
            .count();
        assert_eq!(offs, NOTE_OFF_RESERVE);
    }

    #[test]
    fn queue_pops_in_time_order_and_keeps_order_at_the_same_position() {
        let mut q = PendingQueue::<8>::default();
        let off = |key| EventKind::NoteOff { ch: 0, key };
        assert!(q.push(30, off(1)));
        assert!(q.push(10, off(2)));
        assert!(q.push(10, off(3)));
        assert!(q.push(50, off(4)));
        assert_eq!(q.next_pos(), Some(10));
        assert_eq!(q.pop_due(40), Some((10, off(2))));
        assert_eq!(q.pop_due(40), Some((10, off(3))));
        assert_eq!(q.pop_due(40), Some((30, off(1))));
        assert_eq!(q.pop_due(40), None);
        assert_eq!(q.remove_where(|_, k| *k == off(4)), 1);
        assert!(q.is_empty());
        let on = EventKind::NoteOn {
            ch: 0,
            key: 1,
            vel: 1.0,
        };
        let ons = (0..8).filter(|_| q.push(0, on)).count();
        assert_eq!(ons, 6, "two slots stay free for note-offs");
        assert!(q.push(0, off(1)) && q.push(0, off(1)) && !q.push(0, off(1)));
    }

    #[test]
    fn ledger_passes_the_last_note_off_of_overlapping_notes() {
        let mut l = NoteLedger::default();
        let on = EventKind::NoteOn {
            ch: 1,
            key: 60,
            vel: 1.0,
        };
        let off = EventKind::NoteOff { ch: 1, key: 60 };
        assert!(l.track(&on) && l.track(&on));
        assert!(!l.track(&off), "the first note-off is held back");
        assert!(l.track(&off));
        assert!(l.track(&off), "unknown note-offs pass");
        assert!(l.is_silent());
        l.track(&on);
        l.track(&on);
        let mut out = EventBuf::default();
        l.release_all(&mut out, 5);
        assert_eq!(
            out.as_slice(),
            &[Event {
                offset: 5,
                kind: off
            }; 2]
        );
        assert!(l.is_silent() && l.count(1, 60) == 0);
    }

    #[test]
    fn steps_do_not_depend_on_the_block_size() {
        let tempo = TempoMap::constant(120.0);
        let collect = |block: usize, swing: f32| {
            let mut got = Vec::new();
            let mut pos = 0;
            while pos < 96_000 {
                let n = block.min(96_000 - pos as usize);
                let c = ctx(&tempo, pos, n, true);
                let clock = Clock { pos, synced: true };
                got.extend(
                    steps_in_block(&c, clock, 240.0, swing).map(|(o, k)| (pos + u64::from(o), k)),
                );
                pos += n as u64;
            }
            got
        };
        let a = collect(256, 0.0);
        assert_eq!(a.len(), 16, "sixteenths over two seconds at 120 bpm");
        assert_eq!(a[1], (6_000, 1));
        assert_eq!(a, collect(61, 0.0));
        assert_eq!(a, collect(1, 0.0));
        let swung = collect(61, 0.5);
        assert_eq!(swung[1], (8_000, 1), "half swing = triplet shuffle");
        assert_eq!(swung, collect(256, 0.5));
    }

    #[test]
    fn free_grid_starts_at_its_origin() {
        let tempo = TempoMap::constant(120.0);
        let c = ctx(&tempo, 0, 256, false);
        let mut g = StepGrid::new(
            &c,
            Clock {
                pos: 0,
                synced: false,
            },
            240.0,
            0.0,
        );
        g.anchor(1_000, 0);
        assert_eq!(g.step_pos(0), 1_000);
        assert_eq!(g.step_pos(2), 13_000);
        assert_eq!(g.first_step_at_or_after(1_001), 1);
        assert_eq!(
            ticks_after(
                &c,
                Clock {
                    pos: 0,
                    synced: false
                },
                500,
                960.0
            ),
            24_500
        );
    }

    #[test]
    fn hash_spreads() {
        assert_ne!(hash(1, 2), hash(2, 1));
        assert_eq!(hash(7, 9), hash(7, 9));
    }

    #[test]
    fn release_all_ends_every_note_even_without_room() {
        let mut l = NoteLedger::default();
        for i in 0..1100_u32 {
            let (ch, key) = ((i / 128) as u8, (i % 128) as u8);
            l.track(&EventKind::NoteOn { ch, key, vel: 1.0 });
        }
        let mut out = EventBuf::default();
        l.release_all(&mut out, 3);
        assert!(l.is_silent());
        assert_eq!(out.as_slice().len(), 1);
        assert_eq!(out.as_slice()[0].kind, EventKind::AllNotesOff);
    }
}
