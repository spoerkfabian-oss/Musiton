//! The engine: UI-side handle and audio-side processor.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use musiton_core::scale::{Scale, SongKeys};
use musiton_core::{Meter, SamplePos, TempoMap, Tick};
use musiton_dsp::osc::SineOsc;
use musiton_dsp::smooth::LinearRamp;

use crate::automation::AUTOMATION_BLOCK;

use crate::command::{EngineCommand, Garbage, InputSource};
use crate::graph::CompiledGraph;
use crate::live_midi::LiveMidi;
use crate::node::{EventKind, ProcessContext};
use crate::queue::{CommandQueue, Fenced};
use crate::EngineShared;

/// FNV-1a constants for the fingerprint of automation values.
const FINGERPRINT_SEED: u64 = 0xcbf2_9ce4_8422_2325;
const FINGERPRINT_PRIME: u64 = 0x0100_0000_01b3;

/// Test tone frequency in Hz.
pub const TEST_TONE_HZ: f64 = 440.0;
/// Test tone peak level (linear, 0.25 ≈ −12 dBFS).
pub const TEST_TONE_LEVEL: f32 = 0.25;
/// Fade time when the test tone is switched on/off.
const TONE_FADE_MS: f32 = 10.0;
/// Cross-fade time when a new graph replaces the running one.
const GRAPH_FADE_MS: f32 = 10.0;
/// Capacity of the audio → GC ring.
const GARBAGE_CAPACITY: usize = 4096;
/// Most commands handled per block and lane (keeps the callback time bounded).
const MAX_COMMANDS_PER_BLOCK: usize = 256;
/// Most input channels the engine reads.
pub const MAX_INPUT_CHANNELS: usize = 16;
/// Input frames allowed to queue up before old ones are skipped (keeps latency bounded).
const MAX_INPUT_BACKLOG: usize = 2048;
/// Level on input 1 that counts as "the measurement click arrived".
const PROBE_THRESHOLD: f32 = 0.1;
/// A running count-in (all in samples).
#[derive(Debug, Clone, Copy)]
struct CountIn {
    left: u64,
    elapsed: u64,
    beat: u64,
    per_bar: u64,
}

/// How often the GC thread wakes up.
const GC_INTERVAL: Duration = Duration::from_millis(20);

/// Creates a connected handle/engine pair and starts the GC thread.
///
/// `max_block` is the largest number of frames processed at once; longer device buffers
/// are split. Graphs sent to this engine must be built with the same `max_block`.
pub fn create(sample_rate: f32, max_block: usize) -> (EngineHandle, Engine) {
    let (urgent_tx, urgent_rx) = rtrb::RingBuffer::<Fenced>::new(crate::queue::URGENT_CAPACITY);
    let (bulk_tx, bulk_rx) = rtrb::RingBuffer::<Fenced>::new(crate::queue::BULK_CAPACITY);
    let (trash_tx, trash_rx) = rtrb::RingBuffer::<Garbage>::new(GARBAGE_CAPACITY);
    let trash = spawn_gc(trash_rx);
    let shared = EngineShared::new();
    let max_block = max_block.max(1);
    let handle = EngineHandle {
        queue: CommandQueue::new(urgent_tx, bulk_tx),
        trash,
        shared: shared.clone(),
        sample_rate,
        max_block,
    };
    let engine = Engine {
        urgent: urgent_rx,
        bulk: bulk_rx,
        graphs_applied: 0,
        trash: trash_tx,
        shared,
        sample_rate,
        max_block,
        playing: false,
        pos: 0,
        loop_range: None,
        tempo: Box::new(TempoMap::default()),
        meter: Box::new(Meter::default()),
        keys: Box::default(),
        metronome: false,
        prefs: crate::EnginePrefs::default(),
        graph: None,
        old_graph: None,
        fade_len: ((GRAPH_FADE_MS * 0.001 * sample_rate) as usize).max(1),
        fade_pos: 0,
        tone: SineOsc::new(TEST_TONE_HZ, f64::from(sample_rate)),
        tone_gain: LinearRamp::with_time(0.0, TONE_FADE_MS, sample_rate),
        input: None,
        input_buf: vec![vec![0.0; max_block]; MAX_INPUT_CHANNELS],
        recording: false,
        punch: None,
        input_started: false,
        probe: None,
        midi_in: None,
        automation: None,
        auto_sent: None,
        segment_free: 0,
        free_frames: 0,
        live: LiveMidi::new(),
        count_in: None,
        count_click: {
            let mut m = crate::nodes::Metronome::new();
            crate::node::AudioNode::prepare(&mut m, sample_rate, max_block);
            m
        },
        audition: None,
        workers: crate::parallel::Workers::for_this_computer(),
    };
    (handle, engine)
}

/// Starts the thread that frees what the audio thread is done with. Gives the ring back if
/// the system refuses the thread: the [`EngineHandle`] then empties it.
fn spawn_gc(trash: rtrb::Consumer<Garbage>) -> Option<rtrb::Consumer<Garbage>> {
    let slot = Arc::new(Mutex::new(Some(trash)));
    let take = |slot: &Mutex<Option<_>>| slot.lock().ok().and_then(|mut s| s.take());
    let for_thread = slot.clone();
    let spawned = std::thread::Builder::new()
        .name("musiton-gc".into())
        .spawn(move || {
            let Some(mut trash) = take(&for_thread) else {
                return;
            };
            loop {
                empty(&mut trash);
                if trash.is_abandoned() {
                    break;
                }
                std::thread::sleep(GC_INTERVAL);
            }
        });
    match spawned {
        Ok(_) => None,
        Err(e) => {
            tracing::error!("could not start GC thread: {e}");
            take(&slot)
        }
    }
}

fn empty(trash: &mut rtrb::Consumer<Garbage>) {
    while let Ok(garbage) = trash.pop() {
        drop(garbage);
    }
}

/// UI-thread side: sends commands, reads status.
pub struct EngineHandle {
    queue: CommandQueue,
    /// What the audio thread is done with, if there is no thread to free it.
    trash: Option<rtrb::Consumer<Garbage>>,
    shared: Arc<EngineShared>,
    sample_rate: f32,
    max_block: usize,
}

impl EngineHandle {
    /// Sends a command. It is never lost: what does not fit into the engine's queue now
    /// waits on this side and goes with [`Self::flush`]; a waiting value for the same
    /// target (knob, node, tempo …) is replaced by the newer one.
    pub fn send(&mut self, cmd: EngineCommand) {
        self.queue.send(cmd);
    }

    /// Sends waiting commands as far as the engine's queue has room. Call it regularly
    /// (the app does every frame).
    pub fn flush(&mut self) {
        self.queue.flush();
        if let Some(trash) = &mut self.trash {
            empty(trash);
        }
    }

    /// Commands not yet taken by the engine: (waiting on this side, in the engine's
    /// queue). Waiting commands that stay for long mean the engine cannot keep up.
    pub fn backlog(&self) -> (usize, usize) {
        (self.queue.waiting(), self.queue.in_lanes())
    }

    /// Status shared with the audio thread.
    pub fn shared(&self) -> &Arc<EngineShared> {
        &self.shared
    }

    /// Sample rate the engine runs at.
    pub fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    /// Block size graphs for this engine must be built with.
    pub fn max_block(&self) -> usize {
        self.max_block
    }
}

/// Audio-thread side. Everything reachable from [`Engine::process`] is allocation-free.
pub struct Engine {
    /// Transport and live commands (taken first).
    urgent: rtrb::Consumer<Fenced>,
    /// Graphs, parameters and other data.
    bulk: rtrb::Consumer<Fenced>,
    /// Graphs switched to so far (fenced commands wait for theirs).
    graphs_applied: u64,
    trash: rtrb::Producer<Garbage>,
    shared: Arc<EngineShared>,
    sample_rate: f32,
    max_block: usize,
    playing: bool,
    pos: u64,
    loop_range: Option<(Tick, Tick)>,
    tempo: Box<TempoMap>,
    meter: Box<Meter>,
    /// The song's key and its changes.
    keys: Box<SongKeys>,
    metronome: bool,
    prefs: crate::EnginePrefs,
    graph: Option<Box<CompiledGraph>>,
    old_graph: Option<Box<CompiledGraph>>,
    fade_len: usize,
    fade_pos: usize,
    tone: SineOsc,
    tone_gain: LinearRamp,
    input: Option<Box<InputSource>>,
    /// Planar input of the current segment.
    input_buf: Vec<Vec<f32>>,
    recording: bool,
    punch: Option<(Tick, Tick)>,
    /// The current input has delivered samples at least once.
    input_started: bool,
    /// Frames since the latency-measurement click was played.
    probe: Option<u64>,
    midi_in: Option<Box<rtrb::Consumer<[u8; 3]>>>,
    automation: Option<Box<crate::automation::Automation>>,
    /// Fingerprint of the automation values last given to the graph (`None`: give them
    /// again at the next step, e.g. after a new graph or a parameter set by hand).
    auto_sent: Option<u64>,
    /// `free_frames` at the start of the segment being rendered (free-running LFOs while
    /// stopped are evaluated from it; `render_part` advances `free_frames` piece by piece).
    segment_free: u64,
    /// Frames rendered since start, for free-running LFOs while the transport stands.
    free_frames: u64,
    /// Live MIDI for the next segment (cleared after it was handed to the graph).
    live: LiveMidi,
    /// Running count-in.
    count_in: Option<CountIn>,
    /// The count-in's clicks.
    count_click: crate::nodes::Metronome,
    /// Threads that run independent nodes (track chains) on other cores.
    workers: crate::parallel::Workers,
    /// Sound being previewed and the next frame of it to play.
    audition: Option<(Box<crate::command::Audition>, usize)>,
}

impl Engine {
    /// Status shared with the UI thread.
    pub fn shared(&self) -> &Arc<EngineShared> {
        &self.shared
    }

    /// Lets the worker threads help only when a song is too much for one core: for live
    /// playback, where waiting for an interrupted worker would be heard.
    pub fn help_on_demand(&mut self) {
        self.workers.on_demand();
        self.shared.set_helpers(self.workers.spent());
    }

    /// Fills `out` (interleaved, `channels` per frame) with the next audio.
    /// Graph channel 0 goes to device channel 0, channel 1 to channel 1 (mono graphs are
    /// duplicated); further device channels are silent. Any length is accepted.
    pub fn process(&mut self, out: &mut [f32], channels: usize) {
        if channels == 0 {
            return;
        }
        musiton_core::zone!("Engine");
        self.workers.block_starts();
        self.drain_commands();
        self.read_midi();
        self.live.fill_block();
        let frames = out.len() / channels;
        self.skip_input_backlog(frames);
        let (body, tail) = out.split_at_mut(frames * channels);
        tail.fill(0.0);
        let mut done = 0;
        while done < frames {
            let mut n = (frames - done).min(self.max_block);
            if let Some(c) = &self.count_in {
                // The count-in ends exactly at a segment boundary, where play starts.
                n = n.min(c.left as usize).max(1);
            }
            let loop_samples = self.loop_samples();
            if let Some((_, end)) = loop_samples {
                n = n.min((end - self.pos) as usize);
            }
            if let Some(change) = self.next_key_change().filter(|_| self.playing) {
                n = n.min((change - self.pos) as usize);
            }
            let Some(seg) = body.get_mut(done * channels..(done + n) * channels) else {
                break;
            };
            self.render_segment(seg, channels, n);
            // A count-in that ends here starts playing with the next segment.
            let playing = self.playing;
            self.mix_count_in(seg, channels, n);
            if playing {
                self.pos += n as u64;
                if let Some((start, end)) = loop_samples {
                    if self.pos >= end {
                        self.pos = start;
                    }
                }
            }
            done += n;
        }
        self.shared.publish_transport(self.playing, self.pos);
        self.shared.publish_recording(self.recording);
        self.shared.publish_count_in(self.count_in.map_or(0, |c| {
            u32::try_from(c.left.div_ceil(c.beat.max(1))).unwrap_or(u32::MAX)
        }));
        self.workers.block_ends(frames as f32 / self.sample_rate);
    }

    /// Adds the count-in clicks to a segment and starts playing when it is over.
    fn mix_count_in(&mut self, out: &mut [f32], channels: usize, frames: usize) {
        let Some(c) = &mut self.count_in else {
            return;
        };
        for (i, frame) in out.chunks_exact_mut(channels).take(frames).enumerate() {
            let t = c.elapsed + i as u64;
            if t.is_multiple_of(c.beat) {
                let first = (t / c.beat).is_multiple_of(c.per_bar);
                self.count_click.trigger(&self.prefs.click, first, false);
            }
            let s = self.count_click.next_sample();
            for x in frame.iter_mut() {
                *x += s;
            }
        }
        c.elapsed += frames as u64;
        c.left = c.left.saturating_sub(frames as u64);
        if c.left == 0 {
            self.count_in = None;
            self.playing = true;
        }
    }

    /// Moves raw MIDI from the input ring into `live`.
    fn read_midi(&mut self) {
        let mut pending = [None; 32];
        let mut n = 0;
        if let Some(rx) = self.midi_in.as_mut() {
            while n < pending.len() && self.live.has_room() {
                let Ok(bytes) = rx.pop() else {
                    break;
                };
                if let Some(slot) = pending.get_mut(n) {
                    *slot = Some(bytes);
                }
                n += 1;
            }
        }
        for bytes in pending.into_iter().flatten() {
            if let Some(mut kind) = EventKind::from_midi(bytes) {
                if let EventKind::NoteOn { vel, .. } = &mut kind {
                    *vel = self.prefs.touch.apply(*vel);
                }
                if let EventKind::Cc { ch, cc, val } = kind {
                    self.shared.set_last_cc(ch, cc, (val * 127.0).round() as u8);
                }
                self.live.push(kind);
            }
        }
    }

    /// Drops queued input beyond `frames + MAX_INPUT_BACKLOG` so input latency stays low.
    fn skip_input_backlog(&mut self, frames: usize) {
        let Some(input) = self.input.as_mut() else {
            return;
        };
        let ch = input.channels.max(1);
        let keep = (frames + MAX_INPUT_BACKLOG) * ch;
        let excess = input.samples.slots().saturating_sub(keep);
        let excess = excess - excess % ch;
        if excess > 0 {
            if let Ok(chunk) = input.samples.read_chunk(excess) {
                chunk.commit_all();
            }
        }
    }

    /// Reads `frames` input frames into `input_buf` (silence where the ring runs dry).
    fn read_input(&mut self, frames: usize) -> usize {
        let Some(input) = self.input.as_mut() else {
            return 0;
        };
        let ch = input.channels.clamp(1, MAX_INPUT_CHANNELS);
        let avail = (input.samples.slots() / input.channels.max(1)).min(frames);
        // Count input gaps only once the device has delivered data (not while it starts).
        if avail > 0 {
            self.input_started = true;
        }
        if avail < frames && self.input_started {
            self.shared.add_xrun();
        }
        if let Ok(chunk) = input.samples.read_chunk(avail * input.channels.max(1)) {
            let (a, b) = chunk.as_slices();
            for (k, s) in a.iter().chain(b).enumerate() {
                let (frame, c) = (k / input.channels.max(1), k % input.channels.max(1));
                if let Some(x) = self.input_buf.get_mut(c).and_then(|v| v.get_mut(frame)) {
                    *x = *s;
                }
            }
            chunk.commit_all();
        }
        for buf in self.input_buf.iter_mut().take(ch) {
            if let Some(rest) = buf.get_mut(avail..frames) {
                rest.fill(0.0);
            }
        }
        ch
    }

    /// Loop range in samples if the loop is active for the current position.
    fn loop_samples(&self) -> Option<(u64, u64)> {
        let (a, b) = self.loop_range?;
        if !self.playing {
            return None;
        }
        let sr = f64::from(self.sample_rate);
        let start = self.tempo.tick_to_sample(a.0 as f64, sr).round().max(0.0) as u64;
        let end = self.tempo.tick_to_sample(b.0 as f64, sr).round().max(0.0) as u64;
        (end > start && self.pos < end).then_some((start, end))
    }

    fn drain_commands(&mut self) {
        self.apply_commands(MAX_COMMANDS_PER_BLOCK);
    }

    /// Applies up to `max` queued commands of each lane: urgent first, then bulk, then
    /// urgent commands that were waiting for a graph from the bulk lane.
    fn apply_commands(&mut self, max: usize) {
        let urgent = self.apply_urgent(max);
        for _ in 0..max {
            // A new graph waits until the last change has faded in: starting the fade again
            // in the middle would be heard as a click.
            if self.old_graph.is_some() && self.next_is_graph() {
                break;
            }
            let Ok(f) = self.bulk.pop() else {
                break;
            };
            if matches!(f.cmd, EngineCommand::SwapGraph(_)) {
                self.graphs_applied = self.graphs_applied.max(f.graph);
            }
            self.apply(f.cmd);
        }
        self.apply_urgent(max.saturating_sub(urgent));
    }

    /// Whether the next command of the bulk lane brings a new graph.
    fn next_is_graph(&mut self) -> bool {
        let next = self.bulk.peek();
        next.is_ok_and(|f| matches!(f.cmd, EngineCommand::SwapGraph(_)))
    }

    /// Applies urgent commands until one waits for a graph the engine does not run yet.
    /// A held start (Play, count-in, record-on) is dropped when a Stop follows it in the
    /// lane (the user stopped before it could start), and a held live-input switch whose graph has already been
    /// replaced is dropped (its node number belongs to the old graph).
    fn apply_urgent(&mut self, max: usize) -> usize {
        let mut n = 0;
        while n < max {
            // The only parameter in this lane is the live-input switch (`queue::lane`).
            let (graph, live_switch) = match self.urgent.peek() {
                Ok(f) => (f.graph, matches!(f.cmd, EngineCommand::SetParam { .. })),
                Err(_) => break,
            };
            let held = graph > self.graphs_applied;
            // Only a start (Play, count-in, record-on) can be cancelled by a Stop behind it;
            // a held live-input switch stays held until its graph runs.
            if held && (live_switch || !self.stop_follows()) {
                break;
            }
            let Ok(f) = self.urgent.pop() else {
                break;
            };
            let stale = live_switch && graph != 0 && graph < self.graphs_applied;
            if !held && !stale {
                self.apply(f.cmd);
            }
            n += 1;
        }
        n
    }

    /// Whether a Stop waits in the urgent lane behind its first command.
    fn stop_follows(&mut self) -> bool {
        let Ok(chunk) = self.urgent.read_chunk(self.urgent.slots()) else {
            return false;
        };
        let (a, b) = chunk.as_slices();
        a.iter()
            .chain(b)
            .skip(1)
            .any(|f| matches!(f.cmd, EngineCommand::Stop))
    }

    /// Applies one command.
    fn apply(&mut self, cmd: EngineCommand) {
        match cmd {
            EngineCommand::Play => {
                self.count_in = None;
                self.playing = true;
            }
            EngineCommand::Stop => {
                self.count_in = None;
                self.playing = false;
            }
            EngineCommand::Locate(SamplePos(p)) => {
                self.count_in = None;
                self.pos = p;
            }
            EngineCommand::CountIn {
                beats,
                beat_samples,
                beats_per_bar,
            } => {
                self.playing = false;
                self.count_in = (beats > 0 && beat_samples > 0).then_some(CountIn {
                    left: u64::from(beats) * beat_samples,
                    elapsed: 0,
                    beat: beat_samples,
                    per_bar: u64::from(beats_per_bar.max(1)),
                });
            }
            EngineCommand::SetLoop(range) => self.loop_range = range,
            EngineCommand::SetTempoMap(new) => {
                let sr = f64::from(self.sample_rate);
                let tick = self.tempo.sample_to_tick(self.pos as f64, sr);
                self.pos = new.tick_to_sample(tick, sr).round().max(0.0) as u64;
                let old = std::mem::replace(&mut self.tempo, new);
                self.retire(old);
            }
            EngineCommand::SetMeter(new) => {
                let old = std::mem::replace(&mut self.meter, new);
                self.retire(old);
            }
            EngineCommand::SetKeys(new) => {
                let old = std::mem::replace(&mut self.keys, new);
                self.retire(old);
            }
            EngineCommand::SetInput(new) => {
                self.input_started = false;
                if let Some(old) = std::mem::replace(&mut self.input, new) {
                    self.retire(old);
                }
            }
            EngineCommand::SetRecording(on) => self.recording = on,
            EngineCommand::SetAutomation(new) => {
                self.auto_sent = None;
                if let Some(old) = std::mem::replace(&mut self.automation, new) {
                    self.retire(old);
                }
            }
            EngineCommand::SetMidiInput(new) => {
                if let Some(old) = std::mem::replace(&mut self.midi_in, new) {
                    self.retire(old);
                }
            }
            EngineCommand::PreviewNote { on, key, vel } => {
                let key = key.min(127);
                self.live.push(if on {
                    EventKind::NoteOn { ch: 0, key, vel }
                } else {
                    EventKind::NoteOff { ch: 0, key }
                });
            }
            EngineCommand::Audition(new) => {
                if let Some((old, _)) = std::mem::replace(&mut self.audition, new.map(|a| (a, 0))) {
                    self.retire(old);
                }
            }
            EngineCommand::SetPunch(range) => self.punch = range,
            EngineCommand::SetMetronome(on) => self.metronome = on,
            EngineCommand::SetPrefs(prefs) => self.prefs = prefs,
            EngineCommand::SwapGraph(new) => {
                if let Some(stale) = self.old_graph.take() {
                    self.retire(stale);
                }
                self.old_graph = self.graph.replace(new);
                self.fade_pos = 0;
                self.auto_sent = None;
            }
            EngineCommand::NodeData { node, data } => {
                let rest = match self.graph.as_mut() {
                    Some(g) => g.send_data(node, data),
                    None => Some(data),
                };
                if let Some(old) = rest {
                    if let Err(rtrb::PushError::Full(g)) = self.trash.push(old) {
                        std::mem::forget(g);
                    }
                }
            }
            EngineCommand::SetParam { node, id, val } => {
                if let Some(g) = self.graph.as_mut() {
                    g.set_param(node, id, val);
                }
                // An automated parameter gets its lane's value back at the next step.
                self.auto_sent = None;
            }
        }
    }

    /// Hands an object to the GC thread. If its queue is full the object is leaked
    /// rather than freed here (freeing on the audio thread is not allowed).
    fn retire<T: std::any::Any + Send>(&mut self, obj: Box<T>) {
        if let Err(rtrb::PushError::Full(g)) = self.trash.push(obj) {
            std::mem::forget(g);
        }
    }

    /// Renders a segment. With automation the values are taken at every step of
    /// [`AUTOMATION_BLOCK`] song samples (aligned to the song position, so renders don't
    /// depend on the device buffer size), but the graph is only split where a value
    /// changes: steps with the same values run as one piece.
    fn render_segment(&mut self, out: &mut [f32], channels: usize, frames: usize) {
        let has_automation = self.automation.as_ref().is_some_and(|a| !a.is_empty());
        if !has_automation {
            self.render_part(out, channels, frames, self.pos);
            return;
        }
        self.segment_free = self.free_frames;
        let mut done = 0;
        while done < frames {
            let pos = self.pos_at(done);
            if let Some(fp) = self.automation_step(done, true) {
                self.auto_sent = Some(fp);
            }
            // Extend the piece over the following steps whose values did not change.
            let mut end = done + (AUTOMATION_BLOCK - pos % AUTOMATION_BLOCK) as usize;
            while end < frames && self.automation_step(end, false).is_none() {
                end += AUTOMATION_BLOCK as usize;
            }
            let end = end.min(frames);
            let Some(part) = out.get_mut(done * channels..end * channels) else {
                break;
            };
            self.render_part(part, channels, end - done, pos);
            done = end;
        }
    }

    /// How many key marks start at or before sample `pos`, by the same rounding as notes.
    fn keys_until(&self, pos: u64) -> usize {
        self.keys
            .marks()
            .partition_point(|m| self.key_sample(m.tick) <= pos)
    }

    fn key_sample(&self, tick: Tick) -> u64 {
        let sr = f64::from(self.sample_rate);
        let sample = self.tempo.tick_to_sample(tick.0 as f64, sr);
        sample.round().max(0.0) as u64
    }

    /// The song's key at sample `pos`.
    fn key_at(&self, pos: u64) -> Option<Scale> {
        let i = self.keys_until(pos).checked_sub(1)?;
        self.keys.marks().get(i)?.scale()
    }

    /// The first sample after the playhead where the key changes.
    fn next_key_change(&self) -> Option<u64> {
        let next = self.keys.marks().get(self.keys_until(self.pos))?;
        Some(self.key_sample(next.tick))
    }

    /// Song position `offset` frames into the segment (it stands still while stopped).
    fn pos_at(&self, offset: usize) -> u64 {
        if self.playing {
            self.pos + offset as u64
        } else {
            self.pos
        }
    }

    /// The automation values of the step that holds the frame `offset` frames into the
    /// segment, evaluated at the step's start. Returns their fingerprint when they differ
    /// from the values last given to the graph (`None` when they are the same); with
    /// `send` the new values are given to the graph.
    fn automation_step(&mut self, offset: usize, send: bool) -> Option<u64> {
        let pos = self.pos_at(offset);
        let pos = pos - pos % AUTOMATION_BLOCK;
        let (Some(auto), Some(graph)) = (self.automation.as_ref(), self.graph.as_mut()) else {
            return None;
        };
        let sr = f64::from(self.sample_rate);
        let t = crate::automation::ModTime {
            tick: self.tempo.sample_to_tick(pos as f64, sr),
            pos,
            seconds: if self.playing {
                pos as f64 / sr
            } else {
                self.segment_free.wrapping_add(offset as u64) as f64 / sr
            },
            playing: self.playing,
            tempo: &self.tempo,
            sample_rate: sr,
        };
        let mut fp = FINGERPRINT_SEED;
        auto.apply(&t, |node, param, v| {
            for word in [u64::from(node.0), param.0, u64::from(v.to_bits())] {
                fp = (fp ^ word).wrapping_mul(FINGERPRINT_PRIME);
            }
        });
        if self.auto_sent == Some(fp) {
            return None;
        }
        if send {
            auto.apply(&t, |node, param, v| graph.set_param(node, param, v));
        }
        Some(fp)
    }

    fn render_part(&mut self, out: &mut [f32], channels: usize, frames: usize, pos: u64) {
        self.free_frames = self.free_frames.wrapping_add(frames as u64);
        let in_ch = self.read_input(frames);
        let sr = f64::from(self.sample_rate);
        let punch = self.punch.map(|(a, b)| {
            let at = |t: Tick| self.tempo.tick_to_sample(t.0 as f64, sr).round().max(0.0) as u64;
            (at(a), at(b))
        });
        let ctx = ProcessContext {
            sample_rate: self.sample_rate,
            frames,
            playing: self.playing,
            sample_pos: pos,
            tempo: &self.tempo,
            meter: self.meter.segment(Tick(
                self.tempo.sample_to_tick(pos as f64, sr).floor() as i64
            )),
            key: self.key_at(pos),
            metronome: self.metronome.then_some(self.prefs.click),
            inputs: self.input_buf.get(..in_ch).unwrap_or(&[]),
            recording: self.recording && self.playing,
            punch,
            live_midi: self.live.block(),
        };
        out.fill(0.0);
        let fade_start = self.fade_pos;
        let fade_len = self.fade_len;
        let fade_in = |i: usize| ((fade_start + i) as f32 / fade_len as f32).min(1.0);
        if let Some(g) = self.graph.as_mut() {
            g.process(&ctx, Some(&mut self.workers));
            mix_graph(g, out, channels, frames, fade_in);
        }
        if let Some(old) = self.old_graph.as_mut() {
            old.process(&ctx, Some(&mut self.workers));
            mix_graph(old, out, channels, frames, |i| 1.0 - fade_in(i));
        }
        if self.fade_pos < self.fade_len {
            self.fade_pos = (self.fade_pos + frames).min(self.fade_len);
            if self.fade_pos == self.fade_len {
                if let Some(done) = self.old_graph.take() {
                    self.retire(done);
                }
            }
        }
        self.live.clear_block();
        self.mix_test_tone(out, channels);
        self.mix_audition(out, channels);
        self.run_probe(out, channels, frames, in_ch > 0);
    }

    /// Latency measurement: plays a short click, then counts frames until input 1 hears it.
    fn run_probe(&mut self, out: &mut [f32], channels: usize, frames: usize, has_input: bool) {
        if self.shared.take_probe_request() {
            self.probe = Some(0);
            for frame in out.chunks_exact_mut(channels).take(4) {
                frame.fill(0.5);
            }
        }
        let Some(start) = self.probe else {
            return;
        };
        let input = self
            .input_buf
            .first()
            .map_or(&[][..], |b| b.get(..frames).unwrap_or(&[]));
        if has_input {
            if let Some(i) = input.iter().position(|s| s.abs() > PROBE_THRESHOLD) {
                self.shared.set_probe_result((start + i as u64) as i64);
                self.probe = None;
                return;
            }
        }
        let elapsed = start + frames as u64;
        if elapsed > self.sample_rate as u64 {
            self.shared.set_probe_result(crate::PROBE_TIMEOUT);
            self.probe = None;
        } else {
            self.probe = Some(elapsed);
        }
    }

    /// Adds the previewed sound (left to channel 0, right to 1; a mono device gets both).
    fn mix_audition(&mut self, out: &mut [f32], channels: usize) {
        let Some((a, pos)) = self.audition.as_mut() else {
            return;
        };
        let gain = self.prefs.audition;
        for frame in out.chunks_exact_mut(channels) {
            let Some([l, r]) = a.frames.get(*pos).copied() else {
                break;
            };
            *pos += 1;
            match frame {
                [mono] => *mono += (l + r) * 0.5 * gain,
                [left, right, ..] => {
                    *left += l * gain;
                    *right += r * gain;
                }
                [] => {}
            }
        }
        if *pos >= a.frames.len() {
            if let Some((done, _)) = self.audition.take() {
                self.retire(done);
            }
        }
    }

    fn mix_test_tone(&mut self, out: &mut [f32], channels: usize) {
        let target = if self.shared.test_tone() {
            TEST_TONE_LEVEL
        } else {
            0.0
        };
        self.tone_gain.set_target(target);
        if !self.tone_gain.is_ramping() && self.tone_gain.target() == 0.0 {
            self.tone.reset();
            return;
        }
        for frame in out.chunks_exact_mut(channels) {
            let s = self.tone.next_sample() * self.tone_gain.next_value();
            for x in frame {
                *x += s;
            }
        }
    }
}

/// Adds the graph's stereo (or mono) output, scaled by `gain(frame)`, to `out`.
fn mix_graph(
    g: &CompiledGraph,
    out: &mut [f32],
    channels: usize,
    frames: usize,
    gain: impl Fn(usize) -> f32,
) {
    let left = g.output(0, frames);
    let right = if g.num_outputs() > 1 {
        g.output(1, frames)
    } else {
        left
    };
    for (i, frame) in out.chunks_exact_mut(channels).enumerate() {
        let k = gain(i);
        let l = left.get(i).copied().unwrap_or(0.0) * k;
        let r = right.get(i).copied().unwrap_or(0.0) * k;
        match frame {
            [mono] => *mono += 0.5 * (l + r),
            [a, b, ..] => {
                *a += l;
                *b += r;
            }
            [] => {}
        }
    }
}

/// Hands every command `handle` still holds to `engine` (offline use: export, tests),
/// without rendering.
pub fn deliver(handle: &mut EngineHandle, engine: &mut Engine) {
    loop {
        handle.flush();
        engine.apply_commands(usize::MAX);
        if handle.backlog() == (0, 0) {
            break;
        }
    }
}

/// Renders `frames` frames offline in callbacks of `callback_frames` frames.
/// Used by tests and export; runs exactly the same code as the device callback.
pub fn render_offline(
    engine: &mut Engine,
    frames: usize,
    channels: usize,
    callback_frames: usize,
) -> Vec<f32> {
    // Offline there is no deadline: everything sent so far takes effect before the first
    // sample (the device callback spreads a long queue over several blocks).
    engine.apply_commands(usize::MAX);
    let mut out = vec![0.0; frames * channels];
    for buf in out.chunks_mut(callback_frames.max(1) * channels.max(1)) {
        engine.process(buf, channels);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_gc_thread_the_handle_frees_what_the_engine_is_done_with() {
        let (mut handle, _engine) = create(48_000.0, 256);
        let (mut tx, rx) = rtrb::RingBuffer::<Garbage>::new(4);
        handle.trash = Some(rx);
        let used = Arc::new(());
        tx.push(Box::new(used.clone())).unwrap();
        assert_eq!(Arc::strong_count(&used), 2);
        handle.flush();
        assert_eq!(Arc::strong_count(&used), 1);
    }
}
