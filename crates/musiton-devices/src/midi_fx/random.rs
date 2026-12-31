//! Random: lets notes through by chance and varies their pitch, velocity and timing. The
//! "dice" depend only on the seed, the note and its position, so playback, export and
//! every loop pass give the same result.

use musiton_core::ids::ParamId;
use musiton_core::params::ParamInfo;
use musiton_engine::midi_fx::{hash, Clock, EventBuf, MidiEffect, NoteLedger, PendingQueue};
use musiton_engine::node::{Event, EventKind, ProcessContext};

use super::Values;

/// Parameter ids.
pub mod id {
    /// Chance 0..100 % that a note plays.
    pub const CHANCE: u64 = 0;
    /// Largest pitch change, semitones.
    pub const PITCH: u64 = 1;
    /// Pitch moves in steps of a semitone, a fifth or an octave.
    pub const PITCH_STEP: u64 = 2;
    /// Largest velocity change (MIDI steps).
    pub const VELOCITY: u64 = 3;
    /// Longest delay, ms (the note-off moves by the same time).
    pub const DELAY: u64 = 4;
    /// Seed 0..999: another seed, other dice.
    pub const SEED: u64 = 5;
}

/// Pitch steps.
pub const PITCH_STEPS: &[&str] = &["Semitone", "Fifth", "Octave"];
const STEP_SEMIS: [i32; 3] = [1, 7, 12];

/// Parameters.
pub const PARAMS: [ParamInfo; 6] = [
    ParamInfo::new(id::CHANCE, "Chance", 0.0, 100.0, 100.0).unit("%"),
    ParamInfo::new(id::PITCH, "Pitch range", 0.0, 24.0, 0.0)
        .int()
        .unit("st"),
    ParamInfo::choice(id::PITCH_STEP, "Pitch step", PITCH_STEPS, 0),
    ParamInfo::new(id::VELOCITY, "Velocity range", 0.0, 64.0, 0.0).int(),
    ParamInfo::new(id::DELAY, "Timing delay", 0.0, 50.0, 0.0).unit("ms"),
    ParamInfo::new(id::SEED, "Seed", 0.0, 999.0, 0.0).int(),
];

/// Factory presets.
pub const PRESETS: crate::effects::presets::Presets = &[
    ("Init", &[]),
    // The delay only ever plays later: 8 ms stays tight at 150 BPM (1/16 = 100 ms).
    ("Humanize", &[(id::VELOCITY, 12.0), (id::DELAY, 8.0)]),
    // For drums: the kick stays on the beat.
    ("Velocity only", &[(id::VELOCITY, 20.0)]),
    // For strings and brass: the notes of a chord spread a little.
    ("Loose ensemble", &[(id::VELOCITY, 14.0), (id::DELAY, 25.0)]),
    ("Sparse", &[(id::CHANCE, 60.0)]),
    ("Octave jumps", &[(id::PITCH, 12.0), (id::PITCH_STEP, 2.0)]),
    ("Fifth jumps", &[(id::PITCH, 7.0), (id::PITCH_STEP, 1.0)]),
    // Up to two octaves, in key.
    (
        "Wild",
        &[
            (id::CHANCE, 80.0),
            (id::PITCH, 24.0),
            (id::PITCH_STEP, 2.0),
            (id::VELOCITY, 40.0),
            (id::DELAY, 10.0),
        ],
    ),
];

/// What happened to a held input note.
#[derive(Debug, Clone, Copy, Default)]
struct Held {
    /// 0 = unknown, 1 = played (as `key`, `delay` later), 2 = dropped.
    state: u8,
    key: u8,
    delay: u32,
}

const UNKNOWN: u8 = 0;
const PLAYED: u8 = 1;
const DROPPED: u8 = 2;

/// The random effect.
pub struct Random {
    p: Values<6>,
    notes: Box<[[Held; 128]; 16]>,
    /// Roomy: a delayed bent note keeps its pitch changes here (about 37 at 50 ms).
    queue: PendingQueue<1024>,
    ledger: NoteLedger,
}

impl Default for Random {
    fn default() -> Self {
        Self {
            p: Values::new(&PARAMS),
            notes: Box::new([[Held::default(); 128]; 16]),
            queue: PendingQueue::default(),
            ledger: NoteLedger::default(),
        }
    }
}

/// What the dice say for one note.
struct Roll {
    plays: bool,
    key: u8,
    vel: f32,
    delay: u32,
}

impl Random {
    fn held(&mut self, ch: u8, key: u8) -> Option<&mut Held> {
        self.notes
            .get_mut(usize::from(ch))
            .and_then(|k| k.get_mut(usize::from(key)))
    }

    fn roll(&self, pos: u64, ch: u8, key: u8, vel: f32, sample_rate: f32) -> Roll {
        let seed = self.p.index(id::SEED as usize) as u64;
        let h = hash(hash(seed, pos), u64::from(key) | u64::from(ch) << 8);
        let unit = |shift: u32| ((h >> shift) & 0xFFFF) as f32 / 65_536.0;
        let plays = unit(0) * 100.0 < self.p.get(id::CHANCE as usize);
        let step = STEP_SEMIS
            .get(self.p.index(id::PITCH_STEP as usize))
            .copied()
            .unwrap_or(1);
        let range = self.p.get(id::PITCH as usize).round() as i32 / step;
        let shift = if range > 0 {
            ((h >> 16) % (2 * range as u64 + 1)) as i32 - range
        } else {
            0
        };
        let new_key = (i32::from(key) + shift * step).clamp(0, 127) as u8;
        let vr = self.p.get(id::VELOCITY as usize).round() as i64;
        let dv = if vr > 0 {
            ((h >> 32) % (2 * vr as u64 + 1)) as i64 - vr
        } else {
            0
        };
        let vel = ((vel * 127.0).round() + dv as f32).clamp(1.0, 127.0) / 127.0;
        let ms = self.p.get(id::DELAY as usize);
        let delay = (unit(48) * ms / 1000.0 * sample_rate).round() as u32;
        Roll {
            plays,
            key: new_key,
            vel,
            delay,
        }
    }

    /// The note-off of input note (ch, key) at clock position `at`: ends what it played
    /// (as late as its note-on was delayed). Returns what was known about it.
    fn release(&mut self, ch: u8, key: u8, at: u64, offset: u32, out: &mut EventBuf) -> u8 {
        let h = self.held(ch, key).map(std::mem::take).unwrap_or_default();
        if h.state == PLAYED {
            let off = EventKind::NoteOff { ch, key: h.key };
            if h.delay == 0 {
                self.ledger.emit(out, offset, off);
            } else if !self.queue.push(at + u64::from(h.delay), off) {
                // No room to wait: if its note-on still waits, drop both, else end it now.
                let waiting = self.queue.remove_where(|_, k| {
                    matches!(*k, EventKind::NoteOn { ch: c, key: k, .. } if c == ch && k == h.key)
                });
                if waiting == 0 {
                    self.ledger.emit(out, offset, off);
                }
            }
        }
        h.state
    }

    fn drain(&mut self, until: u64, base: u64, out: &mut EventBuf) {
        while let Some((p, kind)) = self.queue.pop_due(until) {
            self.ledger.emit(out, p.saturating_sub(base) as u32, kind);
        }
    }
}

impl MidiEffect for Random {
    fn params(&self) -> &[ParamInfo] {
        self.p.params()
    }

    fn set_param(&mut self, id: ParamId, value: f32) {
        self.p.set(id, value);
    }

    fn prepare(&mut self, _sample_rate: f32) {}

    fn process(&mut self, ctx: &ProcessContext, clock: Clock, input: &[Event], out: &mut EventBuf) {
        for e in input {
            let at = clock.pos + u64::from(e.offset);
            self.drain(at + 1, clock.pos, out);
            match e.kind {
                EventKind::NoteOn { ch, key, vel } => {
                    // Struck again while it still sounds: end the earlier note first.
                    self.release(ch, key, at, e.offset, out);
                    let r = self.roll(at, ch, key, vel, ctx.sample_rate);
                    let on = EventKind::NoteOn {
                        ch,
                        key: r.key,
                        vel: r.vel,
                    };
                    let played = r.plays
                        && if r.delay == 0 {
                            self.ledger.emit(out, e.offset, on)
                        } else {
                            self.queue.push(at + u64::from(r.delay), on)
                        };
                    if let Some(h) = self.held(ch, key) {
                        *h = Held {
                            state: if played { PLAYED } else { DROPPED },
                            key: r.key,
                            delay: r.delay,
                        };
                    }
                }
                EventKind::NoteOff { ch, key } => {
                    if self.release(ch, key, at, e.offset, out) == UNKNOWN {
                        out.push(*e);
                    }
                }
                EventKind::Tune { ch, key, .. } | EventKind::Shade { ch, key, .. } => {
                    let h = self.held(ch, key).map(|h| *h).unwrap_or_default();
                    let key = h.key;
                    let moved = match e.kind {
                        EventKind::Tune { semis, .. } => EventKind::Tune { ch, key, semis },
                        EventKind::Shade { shade, .. } => EventKind::Shade { ch, key, shade },
                        other => other,
                    };
                    match h.state {
                        PLAYED if h.delay == 0 => {
                            out.push_at(e.offset, moved);
                        }
                        PLAYED => {
                            self.queue.push(at + u64::from(h.delay), moved);
                        }
                        UNKNOWN => {
                            out.push(*e);
                        }
                        _ => {}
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
            if h.state != UNKNOWN {
                h.state = DROPPED;
            }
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
