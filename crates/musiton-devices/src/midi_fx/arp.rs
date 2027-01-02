//! Arpeggiator: plays the held notes one after another in steps locked to the song tempo.
//!
//! While the transport runs the steps sit on the song's grid (a key pressed between two
//! steps waits for the next one); while it is stopped the first key starts the steps at
//! once and they follow at the current tempo.

use musiton_core::ids::ParamId;
use musiton_core::params::ParamInfo;
use musiton_engine::midi_fx::{
    hash, Clock, EventBuf, MidiEffect, NoteLedger, PendingQueue, StepGrid,
};
use musiton_engine::node::{Event, EventKind, ProcessContext};

use super::{vel_of, Values};

/// Parameter ids.
pub mod id {
    /// Order of the notes (see `MODES`).
    pub const MODE: u64 = 0;
    /// Step length (see `RATES`).
    pub const RATE: u64 = 1;
    /// Octaves 1..4 the pattern climbs through.
    pub const OCTAVES: u64 = 2;
    /// Note length, % of a step (100 % and more: the notes overlap, legato).
    pub const GATE: u64 = 3;
    /// Swing 0..100 %: every second step later (50 % = triplet shuffle).
    pub const SWING: u64 = 4;
    /// Velocity as played or fixed.
    pub const VELOCITY_MODE: u64 = 5;
    /// The fixed velocity 1..127.
    pub const VELOCITY: u64 = 6;
    /// Keep playing after the keys are released (until new keys are pressed).
    pub const HOLD: u64 = 7;
}

/// Orders.
pub const MODES: &[&str] = &[
    "Up",
    "Down",
    "Up-down",
    "Down-up",
    "Random",
    "As played",
    "Chord",
];
const RANDOM: usize = 4;
const AS_PLAYED: usize = 5;
const CHORD: usize = 6;

/// Step lengths.
pub const RATES: &[&str] = &[
    "1/4", "1/4T", "1/8", "1/8T", "1/16", "1/16T", "1/32", "1/32T",
];
/// [`RATES`] in ticks.
const RATE_TICKS: [f64; 8] = [960.0, 640.0, 480.0, 320.0, 240.0, 160.0, 120.0, 80.0];

/// Velocity modes.
pub const VELOCITY_MODES: &[&str] = &["As played", "Fixed"];

/// Parameters.
pub const PARAMS: [ParamInfo; 8] = [
    ParamInfo::choice(id::MODE, "Mode", MODES, 0),
    ParamInfo::choice(id::RATE, "Rate", RATES, 4),
    ParamInfo::new(id::OCTAVES, "Octaves", 1.0, 4.0, 1.0).int(),
    ParamInfo::new(id::GATE, "Gate", 5.0, 200.0, 50.0).unit("%"),
    ParamInfo::new(id::SWING, "Swing", 0.0, 100.0, 0.0).unit("%"),
    ParamInfo::choice(id::VELOCITY_MODE, "Velocity", VELOCITY_MODES, 0),
    ParamInfo::new(id::VELOCITY, "Fixed velocity", 1.0, 127.0, 100.0).int(),
    ParamInfo::toggle(id::HOLD, "Hold", false),
];

/// Factory presets.
pub const PRESETS: crate::effects::presets::Presets = &[
    ("Init", &[]),
    (
        "Trance 1/16 2 oct",
        &[(id::RATE, 4.0), (id::OCTAVES, 2.0), (id::GATE, 80.0)],
    ),
    // One held key: low, high, low, high.
    (
        "Octave bass 1/8",
        &[(id::RATE, 2.0), (id::OCTAVES, 2.0), (id::GATE, 50.0)],
    ),
    (
        "Ostinato 1/8",
        &[(id::MODE, 5.0), (id::RATE, 2.0), (id::GATE, 55.0)],
    ),
    (
        "Down 1/8T",
        &[(id::MODE, 1.0), (id::RATE, 3.0), (id::GATE, 70.0)],
    ),
    (
        "Random 1/32",
        &[
            (id::MODE, 4.0),
            (id::RATE, 6.0),
            (id::OCTAVES, 2.0),
            (id::GATE, 80.0),
        ],
    ),
    // 30 % puts the offbeat at 60 % of the pair (50 % would be a full triplet shuffle).
    (
        "Swing up-down",
        &[(id::MODE, 2.0), (id::RATE, 4.0), (id::SWING, 30.0)],
    ),
    (
        "Chord stabs 1/8",
        &[(id::MODE, 6.0), (id::RATE, 2.0), (id::GATE, 30.0)],
    ),
    // Over 100 %: the notes overlap, so mono synths slide.
    (
        "Legato as played",
        &[(id::MODE, 5.0), (id::RATE, 4.0), (id::GATE, 110.0)],
    ),
    // Hold a hat or snare key.
    (
        "Hat roll 1/32",
        &[(id::MODE, 6.0), (id::RATE, 6.0), (id::GATE, 50.0)],
    ),
];

/// Most notes the arpeggiator holds.
pub const MAX_HELD: usize = 32;

#[derive(Debug, Clone, Copy, Default)]
struct Held {
    ch: u8,
    key: u8,
    vel: f32,
    /// The key is still pressed (with Hold, released keys stay in the list).
    down: bool,
}

/// The arpeggiator.
pub struct Arp {
    p: Values<8>,
    /// Held notes in the order they were pressed.
    held: [Held; MAX_HELD],
    n: usize,
    /// Steps played since the pattern started.
    idx: u64,
    /// The next step to play (`None`: the pattern is not running).
    next_k: Option<u64>,
    /// Free clock: step `base` (unswung) is at `origin`.
    origin: u64,
    base: u64,
    /// Step length used in the last block (ticks, samples on the free clock).
    step_ticks: f64,
    step_samples: f64,
    queue: PendingQueue<256>,
    ledger: NoteLedger,
}

impl Default for Arp {
    fn default() -> Self {
        Self {
            p: Values::new(&PARAMS),
            held: [Held::default(); MAX_HELD],
            n: 0,
            idx: 0,
            next_k: None,
            origin: 0,
            base: 0,
            step_ticks: 0.0,
            step_samples: 0.0,
            queue: PendingQueue::default(),
            ledger: NoteLedger::default(),
        }
    }
}

impl Arp {
    fn notes(&self) -> &[Held] {
        self.held.get(..self.n).unwrap_or_default()
    }

    /// Starts the pattern at clock position `at`.
    fn start(&mut self, grid: &mut StepGrid, at: u64) {
        self.idx = 0;
        if grid.synced() {
            self.next_k = Some(grid.first_step_at_or_after(at));
        } else {
            self.origin = at;
            self.base = 0;
            grid.anchor(at, 0);
            self.next_k = Some(0);
        }
    }

    /// Plays the steps and sends the queued note-offs before clock position `limit`.
    fn advance(&mut self, grid: &StepGrid, limit: u64, block: u64, out: &mut EventBuf) {
        loop {
            let step = match self.next_k {
                Some(k) if self.n > 0 => Some((k, grid.step_pos(k))),
                _ => None,
            };
            if let Some(q) = self.queue.next_pos() {
                if q < limit && step.is_none_or(|(_, s)| q <= s) {
                    if let Some((p, kind)) = self.queue.pop_due(q + 1) {
                        self.ledger.emit(out, p.saturating_sub(block) as u32, kind);
                    }
                    continue;
                }
            }
            match step {
                Some((_, s)) if s < limit && s < block => {
                    // Missed (the tempo changed under it): go on from the next step.
                    self.next_k = Some(grid.first_step_at_or_after(block));
                }
                Some((k, s)) if s < limit => {
                    self.fire(grid, k, s, (s - block) as u32, out);
                    self.next_k = Some(k + 1);
                }
                _ => break,
            }
        }
    }

    /// Plays step `k` at clock position `pos` (`offset` in the block).
    fn fire(&mut self, grid: &StepGrid, k: u64, pos: u64, offset: u32, out: &mut EventBuf) {
        let notes = self.notes();
        let n = notes.len();
        let mut buf = [Held::default(); MAX_HELD];
        let Some(sorted) = buf.get_mut(..n) else {
            return;
        };
        sorted.copy_from_slice(notes);
        sorted.sort_unstable_by_key(|h| (h.key, h.ch));
        if n == 0 {
            return;
        }
        let octaves = self.p.index(id::OCTAVES as usize).clamp(1, 4) as u64;
        let gate = f64::from(self.p.get(id::GATE as usize)) / 100.0;
        let end = grid.pos_at(k as f64 + grid.swing_of(k) + gate).max(pos + 1);
        let fixed = (self.p.index(id::VELOCITY_MODE as usize) == 1)
            .then(|| vel_of(self.p.get(id::VELOCITY as usize)));
        let mode = self.p.index(id::MODE as usize);
        let idx = self.idx;
        self.idx += 1;
        if mode == CHORD {
            let o = (idx % octaves) as u8;
            for h in sorted.iter() {
                self.play(*h, h.key.saturating_add(12 * o), fixed, offset, end, out);
            }
            return;
        }
        let m = n as u64 * octaves;
        let up_down = |i: u64| {
            if m < 2 {
                0
            } else {
                let c = i % (2 * m - 2);
                if c < m {
                    c
                } else {
                    2 * m - 2 - c
                }
            }
        };
        let j = match mode {
            0 => idx % m,
            1 => m - 1 - idx % m,
            2 => up_down(idx),
            3 => m - 1 - up_down(idx),
            RANDOM => hash(k, n as u64) % m,
            _ => idx % m,
        };
        let list: &[Held] = if mode == AS_PLAYED {
            self.notes()
        } else {
            sorted
        };
        let Some(h) = list.get((j % n as u64) as usize).copied() else {
            return;
        };
        let key = h.key.saturating_add(12 * (j / n as u64) as u8);
        self.play(h, key, fixed, offset, end, out);
    }

    /// Starts `key` (from held note `h`) now and queues its end at `end`.
    fn play(
        &mut self,
        h: Held,
        key: u8,
        fixed: Option<f32>,
        offset: u32,
        end: u64,
        out: &mut EventBuf,
    ) {
        if key > 127 || self.queue.len() >= 255 {
            return;
        }
        let on = EventKind::NoteOn {
            ch: h.ch,
            key,
            vel: fixed.unwrap_or(h.vel),
        };
        if self.ledger.emit(out, offset, on) {
            self.queue.push(end, EventKind::NoteOff { ch: h.ch, key });
        }
    }

    /// Note-on / note-off of an input note at clock position `at`. Returns `false` for
    /// the note-off of a key it does not hold.
    fn key(&mut self, kind: EventKind, at: u64, grid: &mut StepGrid) -> bool {
        let hold = self.p.on(id::HOLD as usize);
        match kind {
            EventKind::NoteOn { ch, key, vel } => {
                if hold && !self.notes().iter().any(|h| h.down) {
                    // New keys after a held pattern replace it.
                    self.n = 0;
                }
                let was_empty = self.n == 0;
                let n = self.n;
                if let Some(h) = self
                    .held
                    .get_mut(..n)
                    .unwrap_or_default()
                    .iter_mut()
                    .find(|h| h.ch == ch && h.key == key)
                {
                    h.vel = vel;
                    h.down = true;
                } else if let Some(slot) = self.held.get_mut(n) {
                    *slot = Held {
                        ch,
                        key,
                        vel,
                        down: true,
                    };
                    self.n += 1;
                }
                if was_empty && self.n > 0 {
                    self.start(grid, at);
                }
            }
            EventKind::NoteOff { ch, key } => {
                // A key it holds on to after its release got its note-off already: another
                // one belongs to a note from before the effect was on.
                let its = |h: &Held| h.down && h.ch == ch && h.key == key;
                let Some(i) = self.notes().iter().position(its) else {
                    return false;
                };
                if hold {
                    if let Some(h) = self.held.get_mut(i) {
                        h.down = false;
                    }
                } else {
                    self.remove(i);
                }
            }
            _ => {}
        }
        true
    }

    fn remove(&mut self, i: usize) {
        if i < self.n {
            if let Some(tail) = self.held.get_mut(i..self.n) {
                tail.rotate_left(1);
            }
            self.n -= 1;
        }
        if self.n == 0 {
            self.next_k = None;
            self.idx = 0;
        }
    }
}

impl MidiEffect for Arp {
    fn params(&self) -> &[ParamInfo] {
        self.p.params()
    }

    fn set_param(&mut self, id: ParamId, value: f32) {
        self.p.set(id, value);
        if id.0 == id::HOLD && !self.p.on(id::HOLD as usize) {
            // Hold off: the released keys stop.
            let mut i = 0;
            while i < self.n {
                if self.held.get(i).is_some_and(|h| h.down) {
                    i += 1;
                } else {
                    self.remove(i);
                }
            }
        }
    }

    fn prepare(&mut self, _sample_rate: f32) {}

    fn process(&mut self, ctx: &ProcessContext, clock: Clock, input: &[Event], out: &mut EventBuf) {
        let rate = RATE_TICKS
            .get(self.p.index(id::RATE as usize))
            .copied()
            .unwrap_or(240.0);
        let swing = self.p.get(id::SWING as usize) / 100.0;
        let mut grid = StepGrid::new(ctx, clock, rate, swing);
        // A new step length: the synced pattern goes on at the next step of the new grid;
        // the free one keeps its next step where it was and continues at the new length.
        if let Some(k) = self.next_k {
            if clock.synced && rate != self.step_ticks {
                self.next_k = Some(grid.first_step_at_or_after(clock.pos));
            } else if !clock.synced && grid.step_samples() != self.step_samples {
                let rel = k.saturating_sub(self.base) as f64 * self.step_samples;
                self.origin += rel.round() as u64;
                self.base = k;
            }
        }
        self.step_ticks = rate;
        self.step_samples = grid.step_samples();
        grid.anchor(self.origin, self.base);
        if self.n > 0 && self.next_k.is_none() {
            self.start(&mut grid, clock.pos);
        }
        for e in input {
            let at = clock.pos + u64::from(e.offset);
            // Input first, then a step at the same sample (a whole chord is in it).
            self.advance(&grid, at, clock.pos, out);
            match e.kind {
                EventKind::NoteOn { .. } | EventKind::NoteOff { .. } => {
                    if !self.key(e.kind, at, &mut grid) {
                        // Not one of its notes (e.g. started while bypassed): pass it on.
                        out.push(*e);
                    }
                }
                EventKind::Tune { ch, key, .. } | EventKind::Shade { ch, key, .. } => {
                    // The steps it makes of its own notes are plain.
                    if !self.notes().iter().any(|h| h.ch == ch && h.key == key) {
                        out.push(*e);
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
        self.advance(&grid, clock.pos + ctx.frames as u64, clock.pos, out);
    }

    fn stop_output(&mut self, out: &mut EventBuf, offset: u32) {
        self.ledger.release_all(out, offset);
        self.queue.clear();
        self.next_k = None;
    }

    fn forget(&mut self) {
        self.n = 0;
        self.idx = 0;
        self.next_k = None;
        self.queue.clear();
        self.ledger.clear();
    }
}
