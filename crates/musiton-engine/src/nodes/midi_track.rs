//! A MIDI track: turns clip notes and live MIDI into events for its instrument.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use musiton_core::bend::NoteBend;
use musiton_core::ids::ParamId;
use musiton_core::shade::NoteShade;
use musiton_core::Tick;

use super::fx_slot::{SILENCE, SLEEP_AFTER_SECS};
use crate::midi_fx::{
    room_for, Clock, EventBuf, MidiEffect, NoteLedger, MIDI_FX_BYPASS, MIDI_FX_PARAM_BASE,
    MIDI_FX_PARAM_STRIDE, NOTE_OFF_RESERVE,
};
use crate::node::{AudioIo, AudioNode, Event, EventKind, ParamInfo, ProcessContext, PITCH_BEND};

/// Parameter: 1 = this track receives live MIDI (keyboard, preview), 0 = not.
pub const MIDI_TRACK_LIVE: ParamId = ParamId(100);
/// Most events passed to the instrument per block.
const MAX_EVENTS: usize = 1024;
/// Samples between two pitch changes of a note that bends (about 1.3 ms). Counted from the
/// start of the song, so the block size does not change the sound.
const TUNE_STEP: u64 = 64;
/// Events pitch changes leave free for notes and controllers.
const TUNE_ROOM: usize = 256;

const PARAMS: [ParamInfo; 1] = [ParamInfo::toggle(MIDI_TRACK_LIVE.0, "Live input", false)];

/// A note on the timeline (absolute ticks, already cut to its clip).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MidiNote {
    /// Start.
    pub start: Tick,
    /// End (exclusive).
    pub end: Tick,
    /// Key 0..127.
    pub key: u8,
    /// Velocity 0..1.
    pub vel: f32,
    /// Channel 0..15.
    pub ch: u8,
    /// How its pitch moves.
    pub bend: NoteBend,
    /// How often it is left out (percent; 0 = always played).
    pub skip: u8,
    /// Its own pan and filter.
    pub shade: NoteShade,
}

impl MidiNote {
    /// Whether it sounds in round `pass` of the song. The same round always has the same
    /// notes: an export sounds like playing from the start.
    pub fn plays(&self, pass: u32) -> bool {
        if self.skip == 0 {
            return true;
        }
        // SplitMix64 of the note's place, its key and the round.
        let place = (self.start.0 as u64) << 11 | u64::from(self.key) << 4 | u64::from(self.ch);
        let mut z = place ^ u64::from(pass).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) % 100 >= u64::from(self.skip)
    }
}

/// A controller change on the timeline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MidiCc {
    /// Position.
    pub tick: Tick,
    /// Controller number 0..127.
    pub cc: u8,
    /// Value 0..1.
    pub val: f32,
    /// Channel 0..15.
    pub ch: u8,
}

/// Controller numbers a clip can use: the 128 MIDI controllers plus aftertouch (128) and
/// pitch bend ([`PITCH_BEND`]).
const CONTROLLERS: usize = PITCH_BEND as usize + 1;

/// Value a controller returns to when a clip that moved it no longer sets it.
fn cc_default(cc: u8) -> f32 {
    match cc {
        7 | 11 => 1.0,          // volume, expression
        10 | PITCH_BEND => 0.5, // pan, pitch bend (centre)
        _ => 0.0,
    }
}

/// A live MIDI event as the track heard it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RecMidi {
    /// Song position (samples).
    pub pos: u64,
    /// Samples since the track's node began; runs on while the song stands still.
    pub clock: u64,
    /// Whether the song was playing.
    pub playing: bool,
    /// Whether it belongs to a recording (recording was on and the track armed).
    pub recorded: bool,
    /// What was played.
    pub kind: EventKind,
}

/// Plays `notes` (sorted by start) and, when live, the incoming MIDI into an instrument.
/// Outputs whatever the instrument outputs (stereo).
pub struct MidiTrack {
    notes: Vec<MidiNote>,
    /// Running maximum of the note ends (see [`MidiNotes::reach`]).
    reach: Vec<Tick>,
    ccs: Vec<MidiCc>,
    /// Controllers that clip playback has set (bit per controller number).
    cc_touched: [u64; 3],
    instrument: Box<dyn AudioNode>,
    events: Vec<Event>,
    live: bool,
    rec: Option<rtrb::Producer<RecMidi>>,
    /// Counts the events that did not fit into `rec`.
    lost: Arc<AtomicU64>,
    /// The track is armed: live MIDI goes to `rec` while recording.
    armed: bool,
    /// Samples processed so far.
    clock: u64,
    /// Position the next block must start at to count as continuous playback.
    expected: Option<u64>,
    /// Jumps (rounds of a loop) since playing began: every round leaves out other notes.
    pass: u32,
    /// First block not processed yet: switch every note off first. A rebuild hands a
    /// plugin instrument over with notes the old track (and its MIDI effects) started.
    fresh: bool,
    /// Notes started by clips that are still sounding: bit `ch` of `sounding[key]`.
    sounding: [u16; 128],
    /// New notes arrived: release what clips are still holding.
    release_clip_notes: bool,
    /// MIDI effects between the notes and the instrument (`None`: no effects, the events
    /// go straight to the instrument).
    midi_fx: Option<Box<MidiFxChain>>,
    rest: Rest,
}

/// Lets an instrument sleep while it has nothing to play (see [`AudioNode::is_idle`]): in
/// big songs most tracks are silent at any moment, and they should cost next to nothing.
#[derive(Default)]
struct Rest {
    /// Samples of silence so far without anything to play.
    quiet: usize,
    /// Silence after which the instrument sleeps.
    after: usize,
    asleep: bool,
}

impl Rest {
    fn run(
        &mut self,
        instrument: &mut dyn AudioNode,
        ctx: &ProcessContext,
        io: &mut AudioIo,
        events: &[Event],
    ) {
        if self.asleep && events.is_empty() {
            for out in io.outputs() {
                out.fill(0.0);
            }
            instrument.skip(ctx);
            return;
        }
        self.asleep = false;
        instrument.process(ctx, io, events);
        let silent = |x: &[f32]| x.iter().all(|v| v.abs() < SILENCE);
        if instrument.is_idle() && (0..io.num_outputs()).all(|ch| silent(io.output(ch))) {
            self.quiet += io.frames();
            self.asleep = self.quiet >= self.after;
        } else {
            self.quiet = 0;
        }
    }
}

/// One MIDI effect of a [`MidiTrack`]'s chain.
struct MidiFxSlot {
    fx: Box<dyn MidiEffect>,
    bypass: bool,
    /// Bypass was switched on: end the effect's notes in the next block.
    stop: bool,
}

/// The MIDI effects of a [`MidiTrack`] and their buffers (allocated when the chain is set).
struct MidiFxChain {
    slots: Vec<MidiFxSlot>,
    /// Input of the current slot, then its output (swapped with `b`).
    a: EventBuf,
    b: EventBuf,
    /// Notes sounding at the instrument: holds back note-offs of overlapping notes.
    ledger: NoteLedger,
    /// Clock while the transport is stopped (counts samples).
    free_pos: u64,
    /// Whether the transport ran in the previous block.
    playing: bool,
}

impl MidiFxChain {
    /// Runs `input` (sorted) through the effects; returns what the instrument gets.
    fn run(&mut self, ctx: &ProcessContext, input: &[Event]) -> &[Event] {
        let clock = if ctx.playing {
            Clock {
                pos: ctx.sample_pos,
                synced: true,
            }
        } else {
            let pos = self.free_pos;
            self.free_pos += ctx.frames as u64;
            Clock { pos, synced: false }
        };
        // Start or stop: every effect ends its notes (the clock changes).
        let restart = ctx.playing != self.playing;
        self.playing = ctx.playing;
        let all_off = input
            .first()
            .is_some_and(|e| matches!(e.kind, EventKind::AllNotesOff));
        self.a.clear();
        for e in input {
            self.a.push(*e);
        }
        for slot in &mut self.slots {
            self.b.clear();
            if std::mem::take(&mut slot.stop) || (restart && !slot.bypass) {
                slot.fx.stop_output(&mut self.b, 0);
            }
            if slot.bypass {
                for e in self.a.as_slice() {
                    self.b.push(*e);
                }
            } else {
                if all_off {
                    slot.fx.forget();
                }
                slot.fx.process(ctx, clock, self.a.as_slice(), &mut self.b);
                self.b.sort();
            }
            std::mem::swap(&mut self.a, &mut self.b);
        }
        self.b.clear();
        for e in self.a.as_slice() {
            if matches!(e.kind, EventKind::NoteOn { .. }) {
                if self.b.push(*e) {
                    self.ledger.track(&e.kind);
                }
            } else if self.ledger.track(&e.kind) {
                self.b.push(*e);
            }
        }
        self.b.as_slice()
    }

    fn set_param(&mut self, id: u64, value: f32) {
        let rel = id - MIDI_FX_PARAM_BASE;
        let index = (rel / MIDI_FX_PARAM_STRIDE) as usize;
        let param = rel % MIDI_FX_PARAM_STRIDE;
        let Some(slot) = self.slots.get_mut(index) else {
            return;
        };
        if param == MIDI_FX_BYPASS {
            let on = value > 0.5;
            if on && !slot.bypass {
                slot.stop = true;
            } else if !on && slot.bypass && !slot.stop {
                // A pending stop (bypass switched on and off before a block ran) still
                // ends the effect's notes in the next block.
                slot.fx.forget();
            }
            slot.bypass = on;
        } else {
            slot.fx.set_param(ParamId(param), value);
        }
    }

    fn forget(&mut self) {
        for slot in &mut self.slots {
            slot.fx.forget();
            slot.stop = false;
        }
        self.ledger.clear();
    }
}

/// New notes and controller changes for a [`MidiTrack`] (sent with
/// `EngineCommand::NodeData`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MidiNotes {
    /// Notes.
    pub notes: Vec<MidiNote>,
    /// Controller changes.
    pub ccs: Vec<MidiCc>,
    /// `reach[i]` = latest end of `notes[..=i]` (filled by [`MidiNotes::prepare`]); lets
    /// playback skip the notes that ended before the current block. Empty = not prepared.
    pub reach: Vec<Tick>,
}

impl MidiNotes {
    /// Notes and controller changes, sorted and prepared for playback.
    pub fn new(notes: Vec<MidiNote>, ccs: Vec<MidiCc>) -> Self {
        let mut m = Self {
            notes,
            ccs,
            reach: Vec::new(),
        };
        m.prepare();
        m
    }

    /// Sorts the notes and controller changes and fills `reach` (call after changing
    /// `notes`; allocates, so not on the audio thread).
    pub fn prepare(&mut self) {
        self.notes.sort_by_key(|n| n.start);
        self.ccs.sort_by_key(|c| c.tick);
        self.reach = reach_of(&self.notes);
    }
}

/// Running maximum of the note ends.
fn reach_of(notes: &[MidiNote]) -> Vec<Tick> {
    let mut max = Tick(i64::MIN);
    notes
        .iter()
        .map(|n| {
            max = max.max(n.end);
            max
        })
        .collect()
}

impl MidiTrack {
    /// Track playing `notes` into `instrument`; live MIDI is sent to `rec` while recording.
    pub fn new(
        mut notes: Vec<MidiNote>,
        instrument: Box<dyn AudioNode>,
        rec: Option<rtrb::Producer<RecMidi>>,
    ) -> Self {
        notes.sort_by_key(|n| n.start);
        Self {
            reach: reach_of(&notes),
            notes,
            ccs: Vec::new(),
            cc_touched: [0; 3],
            instrument,
            events: Vec::new(),
            live: false,
            rec,
            lost: Arc::default(),
            armed: true,
            clock: 0,
            expected: None,
            pass: 0,
            fresh: true,
            sounding: [0; 128],
            release_clip_notes: false,
            midi_fx: None,
            rest: Rest::default(),
        }
    }

    /// Runs the notes through `midi_fx` (in order; `true` = bypassed) before the
    /// instrument plays them. Their parameters are set with
    /// [`crate::midi_fx::midi_fx_param`].
    /// The chain's events are counted at its end, so a note-off is held back while an
    /// overlapping note on the same key still sounds. An empty list plays as without
    /// effects.
    pub fn with_midi_fx(mut self, midi_fx: Vec<(Box<dyn MidiEffect>, bool)>) -> Self {
        self.midi_fx = (!midi_fx.is_empty()).then(|| {
            Box::new(MidiFxChain {
                slots: midi_fx
                    .into_iter()
                    .map(|(fx, bypass)| MidiFxSlot {
                        fx,
                        bypass,
                        stop: false,
                    })
                    .collect(),
                a: EventBuf::default(),
                b: EventBuf::default(),
                ledger: NoteLedger::default(),
                free_pos: 0,
                playing: false,
            })
        });
        self
    }

    /// Whether live MIDI counts as recorded while recording is on (default true).
    pub fn armed(mut self, armed: bool) -> Self {
        self.armed = armed;
        self
    }

    /// Counts live events that could not be recorded in `lost`.
    pub fn count_lost(mut self, lost: Arc<AtomicU64>) -> Self {
        self.lost = lost;
        self
    }

    /// Also plays the controller changes `ccs`.
    pub fn with_ccs(mut self, mut ccs: Vec<MidiCc>) -> Self {
        ccs.sort_by_key(|c| c.tick);
        self.ccs = ccs;
        self
    }

    /// Playback (re)starts at `pos`: sets every controller the clips use to the value it
    /// has there. Controllers the clips moved earlier but do not set before `pos` return
    /// to their default.
    fn chase_controllers(&mut self, pos: u64, at: impl Fn(Tick) -> u64) {
        let mut last = [(f32::NAN, 0u8); CONTROLLERS];
        // Binary search for the changes before `pos` (one tempo conversion per step
        // instead of one per change), then a plain scan without conversions.
        let before = self.ccs.partition_point(|c| at(c.tick) < pos);
        for c in self.ccs.get(..before).unwrap_or(&[]) {
            if let Some(slot) = last.get_mut(usize::from(c.cc)) {
                *slot = (c.val, c.ch);
            }
        }
        for cc in 0..CONTROLLERS as u8 {
            let (val, ch) = last.get(usize::from(cc)).copied().unwrap_or((f32::NAN, 0));
            let touched = self
                .cc_touched
                .get(usize::from(cc / 64))
                .is_some_and(|w| w & (1 << (cc % 64)) != 0);
            if !val.is_nan() {
                self.touch(cc);
                self.push(0, EventKind::Cc { ch, cc, val });
            } else if touched {
                let val = cc_default(cc);
                self.push(0, EventKind::Cc { ch: 0, cc, val });
            }
        }
    }

    fn touch(&mut self, cc: u8) {
        if let Some(w) = self.cc_touched.get_mut(usize::from(cc / 64)) {
            *w |= 1 << (cc % 64);
        }
    }

    fn push(&mut self, offset: usize, kind: EventKind) {
        let free = self.events.capacity() - self.events.len();
        if free > room_for(&kind, NOTE_OFF_RESERVE) {
            self.events.push(Event {
                offset: offset as u32,
                kind,
            });
        }
    }
}

/// Order of events at the same sample.
fn rank(kind: &EventKind) -> u8 {
    match kind {
        EventKind::AllNotesOff => 0,
        EventKind::NoteOff { .. } => 2,
        EventKind::NoteOn { .. } => 3,
        EventKind::Tune { .. } | EventKind::Shade { .. } => 4,
        _ => 1,
    }
}

/// Stable in-place insertion sort by (offset, rank): no allocation, and fast for the
/// nearly sorted lists a block produces.
fn sort_events(events: &mut [Event]) {
    let key = |e: &Event| (e.offset, rank(&e.kind));
    for i in 1..events.len() {
        let mut j = i;
        while j > 0 && key(&events[j - 1]) > key(&events[j]) {
            events.swap(j - 1, j);
            j -= 1;
        }
    }
}

impl AudioNode for MidiTrack {
    fn profile_name(&self) -> &'static str {
        self.instrument.profile_name()
    }

    fn num_inputs(&self) -> usize {
        0
    }

    fn num_outputs(&self) -> usize {
        self.instrument.num_outputs()
    }

    fn prepare(&mut self, sample_rate: f32, max_block: usize) {
        self.events = Vec::with_capacity(MAX_EVENTS);
        if let Some(chain) = self.midi_fx.as_deref_mut() {
            for slot in &mut chain.slots {
                slot.fx.prepare(sample_rate);
            }
        }
        self.instrument.prepare(sample_rate, max_block);
        self.rest = Rest {
            after: (SLEEP_AFTER_SECS * sample_rate) as usize,
            ..Rest::default()
        };
    }

    fn process(&mut self, ctx: &ProcessContext, io: &mut AudioIo, _events: &[Event]) {
        self.events.clear();
        let pos = ctx.sample_pos;
        let n = ctx.frames as u64;
        let continuous = ctx.playing && self.expected == Some(pos);
        if std::mem::take(&mut self.fresh) || (self.expected.is_some() && !continuous) {
            self.push(0, EventKind::AllNotesOff);
            self.sounding = [0; 128];
        }
        if std::mem::take(&mut self.release_clip_notes) {
            for key in 0..128u8 {
                let bits = self.sounding.get(usize::from(key)).copied().unwrap_or(0);
                for ch in 0..16u8 {
                    if bits & (1 << ch) != 0 {
                        self.push(0, EventKind::NoteOff { ch, key });
                    }
                }
            }
            self.sounding = [0; 128];
        }
        if !continuous {
            self.pass = self.expected.map_or(0, |_| self.pass.wrapping_add(1));
        }
        self.expected = ctx.playing.then_some(pos + n);

        if ctx.playing {
            let sr = f64::from(ctx.sample_rate);
            let at = |t: Tick| ctx.tempo.tick_to_sample(t.0 as f64, sr).round() as u64;
            let end_tick = ctx.tempo.sample_to_tick((pos + n) as f64, sr).ceil() as i64 + 1;
            if !continuous {
                self.chase_controllers(pos, at);
            }
            // Ticks before `from_tick` play before this block: skip them.
            let from_tick = ctx.tempo.sample_to_tick(pos as f64, sr).floor() as i64 - 1;
            let first_cc = self.ccs.partition_point(|c| c.tick.0 < from_tick);
            for i in first_cc..self.ccs.len() {
                let Some(c) = self.ccs.get(i).copied() else {
                    break;
                };
                if c.tick.0 > end_tick {
                    break;
                }
                let s = at(c.tick);
                if (pos..pos + n).contains(&s) {
                    self.touch(c.cc);
                    self.push(
                        (s - pos) as usize,
                        EventKind::Cc {
                            ch: c.ch,
                            cc: c.cc,
                            val: c.val,
                        },
                    );
                }
            }
            let first_note = if self.reach.len() == self.notes.len() {
                self.reach.partition_point(|r| r.0 < from_tick)
            } else {
                0
            };
            for i in first_note..self.notes.len() {
                let Some(note) = self.notes.get(i).copied() else {
                    break;
                };
                if note.start.0 > end_tick {
                    break;
                }
                let (s, e) = (at(note.start), at(note.end));
                if e <= s || !note.plays(self.pass) {
                    continue;
                }
                if (pos..pos + n).contains(&e) {
                    if let Some(b) = self.sounding.get_mut(usize::from(note.key)) {
                        *b &= !(1u16 << (note.ch & 15));
                    }
                    self.push(
                        (e - pos) as usize,
                        EventKind::NoteOff {
                            ch: note.ch,
                            key: note.key,
                        },
                    );
                }
                let bit = 1u16 << (note.ch & 15);
                // Started from (or jumped to) the middle of a note: play it from here.
                let chased = !continuous && s < pos && e > pos;
                if chased || (pos..pos + n).contains(&s) {
                    self.push(
                        s.saturating_sub(pos) as usize,
                        EventKind::NoteOn {
                            ch: note.ch,
                            key: note.key,
                            vel: note.vel,
                        },
                    );
                    if !note.shade.is_plain() {
                        self.push(
                            s.saturating_sub(pos) as usize,
                            EventKind::Shade {
                                ch: note.ch,
                                key: note.key,
                                shade: note.shade,
                            },
                        );
                    }
                    if let Some(b) = self.sounding.get_mut(usize::from(note.key)) {
                        *b |= bit;
                    }
                }
            }
            for i in first_note..self.notes.len() {
                let Some(note) = self.notes.get(i).filter(|n| n.start.0 <= end_tick) else {
                    break;
                };
                if note.bend.is_plain() || !note.plays(self.pass) {
                    continue;
                }
                let (note, s, e) = (*note, at(note.start), at(note.end));
                let length = e.saturating_sub(s) as f32 / ctx.sample_rate;
                let mut t = s.max(pos);
                while t < e.min(pos + n) && self.events.len() + TUNE_ROOM < MAX_EVENTS {
                    let secs = (t - s) as f32 / ctx.sample_rate;
                    if t == s || t.is_multiple_of(TUNE_STEP) || (t == pos && !continuous) {
                        self.push(
                            (t - pos) as usize,
                            EventKind::Tune {
                                ch: note.ch,
                                key: note.key,
                                semis: note.bend.semitones(secs, length),
                            },
                        );
                    }
                    t = (t / TUNE_STEP + 1) * TUNE_STEP;
                }
            }
        }

        if self.live {
            for e in ctx.live_midi {
                self.push(e.offset as usize, e.kind);
                if let Some(tx) = self.rec.as_mut() {
                    let event = RecMidi {
                        pos: pos + u64::from(e.offset),
                        clock: self.clock + u64::from(e.offset),
                        playing: ctx.playing,
                        recorded: ctx.recording && self.armed,
                        kind: e.kind,
                    };
                    // The app is busy and the ring nearly full: note-offs still fit.
                    let fits = tx.slots() > room_for(&e.kind, tx.buffer().capacity() / 4);
                    if !fits || tx.push(event).is_err() {
                        self.lost.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        }

        self.clock += n;

        // At the same sample: all-notes-off first, then controllers, offs, ons (a repeated
        // note retriggers, a chased pedal survives a jump); otherwise the order of arrival.
        sort_events(&mut self.events);
        match self.midi_fx.as_deref_mut() {
            None => self
                .rest
                .run(self.instrument.as_mut(), ctx, io, &self.events),
            Some(chain) => {
                let events = chain.run(ctx, &self.events);
                self.rest.run(self.instrument.as_mut(), ctx, io, events);
            }
        }
    }

    fn reset(&mut self) {
        self.expected = None;
        if let Some(chain) = self.midi_fx.as_deref_mut() {
            chain.forget();
        }
        self.instrument.reset();
        self.rest.quiet = 0;
        self.rest.asleep = false;
    }

    fn params(&self) -> &[ParamInfo] {
        &PARAMS
    }

    fn set_param(&mut self, id: ParamId, value: f32) {
        if id == MIDI_TRACK_LIVE {
            self.live = value > 0.5;
        } else if id.0 >= MIDI_FX_PARAM_BASE {
            if let Some(chain) = self.midi_fx.as_deref_mut() {
                chain.set_param(id.0, value);
            }
        } else {
            self.instrument.set_param(id, value);
        }
    }

    fn latency(&self) -> u32 {
        self.instrument.latency()
    }

    fn receive(
        &mut self,
        data: Box<dyn std::any::Any + Send>,
    ) -> Option<Box<dyn std::any::Any + Send>> {
        match data.downcast::<MidiNotes>() {
            Ok(mut new) => {
                if new.reach.len() != new.notes.len() {
                    // Not prepared: sort here (no allocation) and scan from the start.
                    new.notes.sort_unstable_by_key(|n| n.start);
                    new.ccs.sort_unstable_by_key(|c| c.tick);
                    new.reach.clear();
                }
                std::mem::swap(&mut self.notes, &mut new.notes);
                std::mem::swap(&mut self.ccs, &mut new.ccs);
                std::mem::swap(&mut self.reach, &mut new.reach);
                self.release_clip_notes = true;
                // Re-chase the controllers on the next block.
                self.expected = None;
                Some(new)
            }
            Err(other) => self.instrument.receive(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_sample_events_keep_a_fixed_order() {
        let ev = |offset: u32, kind: EventKind| Event { offset, kind };
        // Many controllers so an unstable sort would shuffle them.
        let mut events: Vec<Event> = (0..40u8)
            .map(|cc| {
                ev(
                    0,
                    EventKind::Cc {
                        ch: 0,
                        cc,
                        val: 0.5,
                    },
                )
            })
            .collect();
        events.push(ev(
            0,
            EventKind::NoteOn {
                ch: 0,
                key: 60,
                vel: 1.0,
            },
        ));
        events.push(ev(0, EventKind::NoteOff { ch: 0, key: 60 }));
        events.insert(20, ev(0, EventKind::AllNotesOff));
        sort_events(&mut events);
        assert!(matches!(events[0].kind, EventKind::AllNotesOff));
        let ccs: Vec<u8> = events
            .iter()
            .filter_map(|e| match e.kind {
                EventKind::Cc { cc, .. } => Some(cc),
                _ => None,
            })
            .collect();
        assert_eq!(ccs, (0..40).collect::<Vec<_>>());
        assert!(matches!(events[41].kind, EventKind::NoteOff { .. }));
        assert!(matches!(events[42].kind, EventKind::NoteOn { .. }));
    }
}
