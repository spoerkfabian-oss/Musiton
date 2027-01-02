//! Running a plugin in a separate process (the sandbox), so a crash inside the plugin
//! cannot take Musiton down.
//!
//! The child is Musiton itself started as `musiton --plugin-host …`. Audio and events go
//! through a shared memory file; control (parameters, state, editor) through the child's
//! stdin/stdout as length-prefixed JSON messages.
//!
//! The audio thread never waits for the child: each block it hands over its input and
//! takes the result of the previous block, so a sandboxed plugin adds exactly one block
//! (`max_block` frames) of latency, which delay compensation then evens out. If the child
//! is late or gone, the plugin's output is silent for that block.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use musiton_core::shade::NoteShade;
use musiton_core::{MeterSegment, TempoMap, TimeSig};
use musiton_engine::node::{AudioIo, AudioNode, Event, EventKind, ProcessContext};
use serde::{Deserialize, Serialize};

use crate::plugin::{Controller, Edit, ParamChange, Plugin, PluginParam, Processor};
use crate::{PluginError, PluginFormat};

/// Command-line switch that turns the executable into a sandbox host.
pub const HOST_ARG: &str = "--plugin-host";

/// Events per block that fit into the shared memory.
const MAX_EVENTS: usize = 2048;
/// Places among them only note-offs may take, so notes that started can always end.
const NOTE_OFF_RESERVE: usize = 256;
/// Audio channels exchanged per direction (main + sidechain in, stereo out).
const IN_CHANNELS: usize = 4;
const OUT_CHANNELS: usize = 2;
const MAGIC: u64 = 0x4D55_5349_544F_4E31; // "MUSITON1"
/// How long the UI waits for an answer from the child.
const REPLY_TIMEOUT: Duration = Duration::from_secs(10);
/// How often the UI refreshes the parameter values shown for a sandboxed plugin.
const VALUE_REFRESH: Duration = Duration::from_millis(250);

/// One event in the shared memory.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct WireEvent {
    offset: u32,
    /// 0 note on, 1 note off, 2 controller, 3 all notes off, 4 parameter,
    /// 5 pitch of a note ([`TUNE`]), 6 its pan and filter ([`SHADE`], `value` = pan * 256 +
    /// tone).
    kind: u32,
    a: u32,
    b: u32,
    value: f64,
}

/// The start of the shared memory; the audio buffers follow it.
#[repr(C)]
struct Header {
    magic: u64,
    max_block: u64,
    /// Parent: number of the block now in the buffers.
    request: AtomicU64,
    /// Child: number of the last block it finished.
    done: AtomicU64,
    frames: u64,
    playing: u64,
    sample_pos: u64,
    tick: f64,
    bpm: f64,
    sig_num: u64,
    sig_den: u64,
    /// Tick and bar index where the current time signature began.
    sig_tick: i64,
    sig_bar: i64,
    n_events: u64,
    events: [WireEvent; MAX_EVENTS],
}

/// Byte offset of the audio buffers.
fn audio_offset() -> usize {
    std::mem::size_of::<Header>().div_ceil(64) * 64
}

fn shm_size(max_block: usize) -> usize {
    let channel = max_block.saturating_mul(std::mem::size_of::<f32>());
    audio_offset().saturating_add(channel.saturating_mul(IN_CHANNELS + OUT_CHANNELS))
}

/// A mapped shared memory file.
struct Shm {
    map: memmap2::MmapMut,
    max_block: usize,
    path: Option<PathBuf>,
}

// SAFETY: the mapping is plain memory; the protocol (request/done counters) decides which
// side writes which part when.
unsafe impl Send for Shm {}

impl Shm {
    fn create(path: &Path, max_block: usize) -> std::io::Result<Self> {
        // A new file only (never one someone placed there, nor a link to another file:
        // the temp folder is shared on Linux), readable by this user only.
        let mut options = std::fs::OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let file = options.open(path)?;
        file.set_len(shm_size(max_block) as u64)?;
        // SAFETY: the file is ours and stays the right size while mapped.
        let map = unsafe { memmap2::MmapOptions::new().map_mut(&file)? };
        let mut shm = Self {
            map,
            max_block,
            path: Some(path.to_owned()),
        };
        let h = shm.header_mut();
        h.magic = MAGIC;
        h.max_block = max_block as u64;
        Ok(shm)
    }

    fn open(path: &Path) -> std::io::Result<Self> {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)?;
        // SAFETY: the parent created the file with the full size before starting us.
        let map = unsafe { memmap2::MmapOptions::new().map_mut(&file)? };
        if map.len() < std::mem::size_of::<Header>() {
            return Err(std::io::Error::other("shared memory too small"));
        }
        let mut shm = Self {
            map,
            max_block: 0,
            path: None,
        };
        if shm.header().magic != MAGIC {
            return Err(std::io::Error::other("not a Musiton sandbox file"));
        }
        shm.max_block = shm.header().max_block as usize;
        if shm.map.len() < shm_size(shm.max_block) {
            return Err(std::io::Error::other("shared memory too small"));
        }
        Ok(shm)
    }

    fn header(&self) -> &Header {
        // SAFETY: the mapping is page-aligned and at least a `Header` long (checked).
        unsafe { &*(self.map.as_ptr() as *const Header) }
    }

    fn header_mut(&mut self) -> &mut Header {
        // SAFETY: as above; `&mut self` gives exclusive access on this side.
        unsafe { &mut *(self.map.as_mut_ptr() as *mut Header) }
    }

    /// Channel `ch` of the input (`out == false`) or output buffers.
    fn channel(&mut self, out: bool, ch: usize) -> &mut [f32] {
        let n = self.max_block;
        let index = if out { IN_CHANNELS + ch } else { ch };
        let start = audio_offset() + index * n * std::mem::size_of::<f32>();
        // SAFETY: inside the mapping (size checked), aligned to 4 bytes.
        unsafe { std::slice::from_raw_parts_mut(self.map.as_mut_ptr().add(start) as *mut f32, n) }
    }
}

impl Drop for Shm {
    fn drop(&mut self) {
        if let Some(p) = &self.path {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// A message with its number: a reply carries the number of the request it answers
/// (0 = not a reply), so a late reply is never taken for the answer to a later request.
#[derive(Serialize, Deserialize)]
struct Numbered<T> {
    seq: u64,
    #[serde(flatten)]
    body: T,
}

/// A control message to the child.
#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Request {
    Values,
    SetParam { id: u32, value: f64 },
    FromText { id: u32, text: String },
    State,
    SetState { hex: String },
    OpenEditor { title: String },
    Quit,
}

/// A message from the child: a reply, or something that happened.
#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Message {
    Ready {
        inputs: usize,
        latency: u32,
        params: Vec<WireParam>,
        has_editor: bool,
    },
    Failed {
        error: String,
    },
    Values {
        values: Vec<(u32, f64, String)>,
    },
    FromText {
        value: Option<f64>,
    },
    State {
        hex: String,
    },
    Done {
        ok: bool,
        error: Option<String>,
    },
    /// The editor did not open because there is none.
    NoEditor {
        error: String,
    },
    Edit {
        id: u32,
        value: f64,
    },
    Restart {
        latency: u32,
    },
}

#[derive(Serialize, Deserialize)]
struct WireParam {
    id: u32,
    name: String,
    unit: String,
    default: f64,
    steps: i32,
    automatable: bool,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

/// Marks the start of a message. Plugins may print their own text to the same output
/// (stdout); the reader skips everything until this marker.
const FRAME_MARK: [u8; 4] = *b"MsTn";
/// Largest message accepted (a plugin's saved state can be a few megabytes).
const MAX_MESSAGE: usize = 256 << 20;

fn send<T: Serialize>(out: &mut impl Write, msg: &T) -> std::io::Result<()> {
    let body = serde_json::to_vec(msg).map_err(std::io::Error::other)?;
    if body.len() > MAX_MESSAGE {
        return Err(std::io::Error::other("the message is too large"));
    }
    // One write, so text a plugin prints at the same time cannot land inside it.
    let mut frame = Vec::with_capacity(body.len() + 8);
    frame.extend_from_slice(&FRAME_MARK);
    frame.extend_from_slice(&(body.len() as u32).to_le_bytes());
    frame.extend_from_slice(&body);
    out.write_all(&frame)?;
    out.flush()
}

/// The next message; skips foreign text and broken frames. `None` at the end of input.
fn receive<T: for<'de> Deserialize<'de>>(input: &mut impl Read) -> Option<T> {
    loop {
        let mut window = [0u8; 4];
        input.read_exact(&mut window).ok()?;
        while window != FRAME_MARK {
            let mut byte = [0u8; 1];
            input.read_exact(&mut byte).ok()?;
            window.rotate_left(1);
            window[3] = byte[0];
        }
        let mut len = [0u8; 4];
        input.read_exact(&mut len).ok()?;
        let len = u32::from_le_bytes(len) as usize;
        if len > MAX_MESSAGE {
            continue;
        }
        let mut body = vec![0u8; len];
        input.read_exact(&mut body).ok()?;
        if let Ok(msg) = serde_json::from_slice(&body) {
            return Some(msg);
        }
    }
}

/// Starts plugin `id` of the file at `path` in a sandbox process (`exe`).
pub(crate) fn load(
    exe: &Path,
    format: PluginFormat,
    path: &Path,
    id: &str,
    sample_rate: f64,
    max_block: usize,
) -> Result<Plugin, PluginError> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let failed = |e: String| PluginError::Failed(format!("sandbox: {e}"));
    // A file left behind by a crashed run with the same process id is skipped, not reused.
    let mut tries = 0;
    let (shm_path, shm) = loop {
        let path = std::env::temp_dir().join(format!(
            "musiton-sandbox-{}-{}.shm",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match Shm::create(&path, max_block) {
            Ok(shm) => break (path, shm),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && tries < 100 => tries += 1,
            Err(e) => return Err(failed(e.to_string())),
        }
    };
    let mut cmd = Command::new(exe);
    cmd.arg(HOST_ARG)
        .arg(&shm_path)
        .arg(format.name())
        .arg(path)
        .arg(id)
        .arg(sample_rate.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().map_err(|e| failed(e.to_string()))?;
    let stdin = child.stdin.take().ok_or_else(|| failed("no pipe".into()))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| failed("no pipe".into()))?;
    // A reader thread sorts the child's messages: replies and events.
    let (reply_tx, reply_rx) = mpsc::channel();
    let events = Arc::new(Mutex::new(Vec::new()));
    let arriving = events.clone();
    std::thread::Builder::new()
        .name("sandbox-reader".into())
        .spawn(move || {
            while let Some(msg) = receive::<Numbered<Message>>(&mut stdout) {
                let to_events = matches!(msg.body, Message::Edit { .. } | Message::Restart { .. });
                if to_events {
                    if let Ok(mut events) = arriving.lock() {
                        push_event(&mut events, msg.body);
                    }
                } else if reply_tx.send(msg).is_err() {
                    break;
                }
            }
        })
        .map_err(|e| failed(e.to_string()))?;
    let first = reply_rx
        .recv_timeout(Duration::from_secs(30))
        .map(|n| n.body);
    let (inputs, latency, params, has_editor) = match first {
        Ok(Message::Ready {
            inputs,
            latency,
            params,
            has_editor,
        }) => (inputs, latency, params, has_editor),
        Ok(Message::Failed { error }) => {
            let _ = child.wait();
            return Err(PluginError::Failed(error));
        }
        _ => {
            let why = match child.try_wait() {
                Ok(Some(status)) => {
                    format!("the plugin process ended before it was ready ({status})")
                }
                _ => "the plugin process did not get ready within 30 s".to_owned(),
            };
            let _ = child.kill();
            let _ = child.wait();
            return Err(failed(why));
        }
    };
    let params: Vec<PluginParam> = params
        .into_iter()
        .map(|p| PluginParam {
            id: p.id,
            name: p.name,
            unit: p.unit,
            default: p.default,
            steps: p.steps,
            automatable: p.automatable,
        })
        .collect();
    let processor = SandboxProcessor::new(shm, max_block, sample_rate);
    let controller = SandboxController {
        child: RefCell::new(child),
        stdin: RefCell::new(stdin),
        replies: reply_rx,
        events,
        params,
        values: RefCell::new(HashMap::new()),
        refreshed: RefCell::new(Instant::now() - VALUE_REFRESH),
        next_seq: std::cell::Cell::new(1),
        pending_values: std::cell::Cell::new(None),
        latency: std::cell::Cell::new(latency.saturating_add(max_block as u32)),
        block: max_block as u32,
        has_editor: std::cell::Cell::new(has_editor),
    };
    Ok(Plugin::new(
        format,
        Box::new(processor),
        Box::new(controller),
        (inputs, OUT_CHANNELS),
    ))
}

/// Most messages kept for the window while it does not ask (e.g. minimized).
const MAX_WAITING: usize = 8192;

/// Adds a message of the child for the window. A moving knob sends many; only its newest
/// value counts, and only the newest latency.
fn push_event(events: &mut Vec<Message>, msg: Message) {
    let same = match &msg {
        Message::Restart { .. } => events
            .iter_mut()
            .rfind(|m| matches!(m, Message::Restart { .. })),
        Message::Edit { id, .. } => events
            .last_mut()
            .filter(|m| matches!(m, Message::Edit { id: last, .. } if last == id)),
        _ => None,
    };
    if let Some(same) = same {
        *same = msg;
    } else if events.len() < MAX_WAITING || matches!(msg, Message::Restart { .. }) {
        events.push(msg);
    }
}

/// The audio-thread half: hands blocks to the child, one block behind.
struct SandboxProcessor {
    shm: Shm,
    /// Output waiting to be played: `max_block` frames behind the input.
    fifo: [Vec<f32>; OUT_CHANNELS],
    /// Fill level and read position of the FIFO.
    len: usize,
    head: usize,
    /// Number of the block handed over last, if its result is still expected.
    awaiting: Option<u64>,
    prev_frames: usize,
    /// Events of blocks the child could not take yet.
    pending: Vec<WireEvent>,
    sample_rate: f64,
}

impl SandboxProcessor {
    fn new(shm: Shm, max_block: usize, sample_rate: f64) -> Self {
        let cap = 4 * max_block;
        let mut fifo = [vec![0.0; cap], vec![0.0; cap]];
        for f in &mut fifo {
            f.shrink_to_fit();
        }
        Self {
            shm,
            fifo,
            // Starts with one block of silence: that is the sandbox's latency.
            len: max_block,
            head: 0,
            awaiting: None,
            prev_frames: 0,
            pending: Vec::with_capacity(MAX_EVENTS),
            sample_rate,
        }
    }

    fn push_fifo(&mut self, frames: usize, from_child: bool) {
        let cap = self.fifo[0].len();
        for i in 0..frames {
            if self.len >= cap {
                break;
            }
            let at = (self.head + self.len) % cap;
            for ch in 0..OUT_CHANNELS {
                let v = if from_child {
                    self.shm.channel(true, ch).get(i).copied().unwrap_or(0.0)
                } else {
                    0.0
                };
                if let Some(s) = self.fifo[ch].get_mut(at) {
                    *s = v;
                }
            }
            self.len += 1;
        }
    }

    fn stash(&mut self, e: WireEvent) {
        stash(&mut self.pending, e);
    }
}

/// Kind of a [`WireEvent`] that moves the pitch of a sounding note.
const TUNE: u32 = 5;
/// Kind of a [`WireEvent`] with the pan and filter of a sounding note.
const SHADE: u32 = 6;

/// Pan and filter in the one value of a [`WireEvent`].
fn pack_shade(shade: NoteShade) -> f64 {
    f64::from(i32::from(shade.pan) * 256 + i32::from(shade.tone))
}

fn unpack_shade(value: f64) -> NoteShade {
    let both = value as i32;
    let pan = both.saturating_add(128).div_euclid(256);
    let shade = NoteShade {
        pan: pan as i8,
        tone: (both.saturating_sub(pan.saturating_mul(256))) as i8,
    };
    shade.clamped()
}

/// Controller number of the sustain pedal.
const PEDAL: u32 = 64;

/// Whether `e` ends notes: a note-off, "all notes off" or the sustain pedal going up.
fn ends_notes(e: &WireEvent) -> bool {
    matches!(e.kind, 1 | 3) || (e.kind == 2 && e.b == PEDAL && e.value < 0.5)
}

/// Keeps `e` for the child. When a late child lets the list fill up, new notes and values
/// are dropped first (a value replaces the last one of its knob); if even a note-off does
/// not fit, all pedals go up and all notes are ended instead.
fn stash(pending: &mut Vec<WireEvent>, e: WireEvent) {
    let room = match e.kind {
        _ if ends_notes(&e) => 0,
        TUNE | SHADE => 2 * NOTE_OFF_RESERVE,
        _ => NOTE_OFF_RESERVE,
    };
    if pending.len() + room < MAX_EVENTS {
        pending.push(e);
    } else if ends_notes(&e) {
        // Values never use the reserve, so what follows fits.
        pending.retain(|p| p.kind == 4);
        for ch in 0..16 {
            pending.push(WireEvent {
                kind: 2,
                a: ch,
                b: PEDAL,
                ..WireEvent::default()
            });
        }
        pending.push(WireEvent {
            kind: 3,
            ..WireEvent::default()
        });
    } else if e.kind == 4 {
        let last = pending.iter_mut().rev().find(|p| p.kind == 4 && p.a == e.a);
        if let Some(last) = last {
            last.value = e.value;
        }
    }
}

impl Processor for SandboxProcessor {
    fn process(
        &mut self,
        ctx: &ProcessContext,
        io: &mut AudioIo,
        events: &[Event],
        params: &[ParamChange],
    ) {
        let frames = ctx.frames.min(self.shm.max_block);
        let ready = {
            let h = self.shm.header();
            h.done.load(Ordering::Acquire) == h.request.load(Ordering::Relaxed)
        };
        // 1. The previous block's result (or silence if the child was late).
        let got = ready && self.awaiting.is_some();
        self.push_fifo(self.prev_frames, got);
        self.awaiting = None;

        // 2. This block's input and events. Events held back from earlier blocks happen at
        // the start of this one (their old offsets would put them after newer events).
        for e in &mut self.pending {
            e.offset = 0;
        }
        for &(id, offset, value) in params {
            self.stash(WireEvent {
                offset: offset.max(0) as u32,
                kind: 4,
                a: id,
                b: 0,
                value,
            });
        }
        for e in events {
            let (kind, a, b, value) = match e.kind {
                EventKind::NoteOn { ch, key, vel } => {
                    (0, u32::from(ch), u32::from(key), f64::from(vel))
                }
                EventKind::NoteOff { ch, key } => (1, u32::from(ch), u32::from(key), 0.0),
                EventKind::Cc { ch, cc, val } => (2, u32::from(ch), u32::from(cc), f64::from(val)),
                EventKind::AllNotesOff => (3, 0, 0, 0.0),
                EventKind::Tune { ch, key, semis } => {
                    (TUNE, u32::from(ch), u32::from(key), f64::from(semis))
                }
                EventKind::Shade { ch, key, shade } => {
                    (SHADE, u32::from(ch), u32::from(key), pack_shade(shade))
                }
                EventKind::Param { .. } => continue,
            };
            self.stash(WireEvent {
                offset: e.offset,
                kind,
                a,
                b,
                value,
            });
        }
        if ready {
            for ch in 0..IN_CHANNELS {
                let src = io.input(ch);
                let dst = self.shm.channel(false, ch);
                for (i, d) in dst.iter_mut().take(frames).enumerate() {
                    *d = src.get(i).copied().unwrap_or(0.0);
                }
            }
            let tick = ctx
                .tempo
                .sample_to_tick(ctx.sample_pos as f64, self.sample_rate);
            let n = self.pending.len().min(MAX_EVENTS);
            let h = self.shm.header_mut();
            for (dst, src) in h.events.iter_mut().zip(&self.pending) {
                *dst = *src;
                dst.offset = dst.offset.min(frames.saturating_sub(1) as u32);
            }
            h.n_events = n as u64;
            h.frames = frames as u64;
            h.playing = u64::from(ctx.playing);
            h.sample_pos = ctx.sample_pos;
            h.tick = tick;
            h.bpm = ctx.tempo.bpm_at(tick);
            h.sig_num = u64::from(ctx.meter.sig.num);
            h.sig_den = u64::from(ctx.meter.sig.den);
            h.sig_tick = ctx.meter.tick;
            h.sig_bar = ctx.meter.bar;
            let next = h.request.load(Ordering::Relaxed) + 1;
            h.request.store(next, Ordering::Release);
            self.awaiting = Some(next);
            self.pending.clear();
        }
        self.prev_frames = frames;

        // 3. Play from the FIFO.
        let cap = self.fifo[0].len();
        for i in 0..frames {
            for ch in 0..io.num_outputs().min(OUT_CHANNELS) {
                let v = if self.len > 0 {
                    self.fifo[ch].get(self.head).copied().unwrap_or(0.0)
                } else {
                    0.0
                };
                if let Some(o) = io.output(ch).get_mut(i) {
                    *o = v;
                }
            }
            if self.len > 0 {
                self.head = (self.head + 1) % cap;
                self.len -= 1;
            }
        }
    }

    fn reset(&mut self) {
        self.stash(WireEvent {
            kind: 3,
            ..WireEvent::default()
        });
    }

    fn into_any(self: Box<Self>) -> Box<dyn std::any::Any> {
        self
    }
}

/// The UI-thread half: talks to the child.
struct SandboxController {
    child: RefCell<Child>,
    stdin: RefCell<ChildStdin>,
    replies: mpsc::Receiver<Numbered<Message>>,
    events: Arc<Mutex<Vec<Message>>>,
    params: Vec<PluginParam>,
    /// Latest values and texts from the child.
    values: RefCell<HashMap<u32, (f64, String)>>,
    refreshed: RefCell<Instant>,
    /// Number for the next request.
    next_seq: std::cell::Cell<u64>,
    /// The values request on its way (number, when it was sent).
    pending_values: std::cell::Cell<Option<(u64, Instant)>>,
    latency: std::cell::Cell<u32>,
    block: u32,
    has_editor: std::cell::Cell<bool>,
}

impl SandboxController {
    /// Sends `req` without waiting; returns its number (`None` if the child is gone).
    fn tell(&self, req: Request) -> Option<u64> {
        let seq = self.next_seq.get();
        self.next_seq.set(seq + 1);
        send(&mut *self.stdin.borrow_mut(), &Numbered { seq, body: req })
            .ok()
            .map(|()| seq)
    }

    /// Sends `req` and waits for its own reply (late replies to earlier requests are put
    /// aside, never taken for this one).
    fn ask(&self, req: Request) -> Result<Message, PluginError> {
        let Some(seq) = self.tell(req) else {
            return Err(PluginError::Failed(self.failure()));
        };
        let deadline = Instant::now() + REPLY_TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.replies.recv_timeout(left) {
                Ok(n) if n.seq == seq => return Ok(n.body),
                Ok(other) => self.absorb(other),
                Err(_) => return Err(PluginError::Failed(self.failure())),
            }
        }
    }

    /// A reply nobody waits for: the answer to the values request on its way, or stale.
    fn absorb(&self, n: Numbered<Message>) {
        if let (Some((seq, _)), Message::Values { values }) = (self.pending_values.get(), n.body) {
            if seq == n.seq {
                self.pending_values.set(None);
                *self.values.borrow_mut() =
                    values.into_iter().map(|(id, v, t)| (id, (v, t))).collect();
            }
        }
    }

    fn failure(&self) -> String {
        match self.child.borrow_mut().try_wait() {
            Ok(Some(status)) => format!("the plugin process ended ({status})"),
            _ => "the plugin process does not answer".into(),
        }
    }

    /// Picks up new parameter values without waiting: the answer to the last request is
    /// taken when it has arrived, and a new request goes out at most every
    /// `VALUE_REFRESH` (a hung plugin never freezes the window).
    fn refresh(&self) {
        while let Ok(n) = self.replies.try_recv() {
            self.absorb(n);
        }
        if self.refreshed.borrow().elapsed() < VALUE_REFRESH {
            return;
        }
        if self
            .pending_values
            .get()
            .is_some_and(|(_, sent)| sent.elapsed() < REPLY_TIMEOUT)
        {
            return;
        }
        *self.refreshed.borrow_mut() = Instant::now();
        self.pending_values
            .set(self.tell(Request::Values).map(|seq| (seq, Instant::now())));
    }
}

impl Controller for SandboxController {
    fn params(&self) -> &[PluginParam] {
        &self.params
    }

    fn param_value(&self, id: u32) -> f64 {
        self.values.borrow().get(&id).map_or(0.0, |(v, _)| *v)
    }

    fn set_param(&self, id: u32, value: f64) {
        self.tell(Request::SetParam { id, value });
        if let Some(entry) = self.values.borrow_mut().get_mut(&id) {
            entry.0 = value;
        }
    }

    fn param_text(&self, id: u32, value: f64) -> String {
        self.values
            .borrow()
            .get(&id)
            .filter(|(v, _)| (*v - value).abs() < 1e-9)
            .map_or_else(|| format!("{value:.2}"), |(_, t)| t.clone())
    }

    fn param_from_text(&self, id: u32, text: &str) -> Option<f64> {
        let text = text.to_owned();
        match self.ask(Request::FromText { id, text }) {
            Ok(Message::FromText { value }) => value,
            _ => None,
        }
    }

    fn take_edits(&self) -> Vec<Edit> {
        let mut out = Vec::new();
        let events = self.events.lock().map(|mut e| std::mem::take(&mut *e));
        for msg in events.unwrap_or_default() {
            match msg {
                Message::Edit { id, value } => {
                    if let Some(entry) = self.values.borrow_mut().get_mut(&id) {
                        entry.0 = value;
                    }
                    out.push(Edit::Perform(id, value));
                }
                Message::Restart { latency } => {
                    self.latency.set(latency.saturating_add(self.block));
                    out.push(Edit::Restart);
                }
                _ => {}
            }
        }
        self.refresh();
        out
    }

    fn state(&self) -> Result<Vec<u8>, PluginError> {
        match self.ask(Request::State)? {
            Message::State { hex } => unhex(&hex)
                .ok_or_else(|| PluginError::Failed("bad state from the plugin process".into())),
            Message::Done { error, .. } => Err(PluginError::Failed(error.unwrap_or_default())),
            _ => Err(PluginError::Failed(
                "unexpected answer from the plugin process".into(),
            )),
        }
    }

    fn set_state(&self, state: &[u8]) -> Result<(), PluginError> {
        match self.ask(Request::SetState { hex: hex(state) })? {
            Message::Done { ok: true, .. } => Ok(()),
            Message::Done { error, .. } => Err(PluginError::Failed(error.unwrap_or_default())),
            _ => Err(PluginError::Failed(
                "unexpected answer from the plugin process".into(),
            )),
        }
    }

    fn latency(&self) -> u32 {
        self.latency.get()
    }

    fn shutdown(&self, processor: Box<dyn std::any::Any>) {
        self.tell(Request::Quit);
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut child = self.child.borrow_mut();
        while Instant::now() < deadline {
            if matches!(child.try_wait(), Ok(Some(_))) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        if !matches!(child.try_wait(), Ok(Some(_))) {
            let _ = child.kill();
            let _ = child.wait();
        }
        // Unmaps and deletes the shared memory file.
        drop(processor);
    }

    fn has_editor(&self) -> bool {
        self.has_editor.get()
    }

    fn external_editor(&self, title: &str) -> Option<Result<(), PluginError>> {
        Some(
            match self.ask(Request::OpenEditor {
                title: title.to_owned(),
            }) {
                Ok(Message::Done { ok: true, .. }) => Ok(()),
                Ok(Message::NoEditor { error }) => {
                    self.has_editor.set(false);
                    Err(PluginError::Failed(error))
                }
                Ok(Message::Done { error, .. }) => {
                    Err(PluginError::Failed(error.unwrap_or_default()))
                }
                Ok(_) => Err(PluginError::Failed(
                    "unexpected answer from the plugin process".into(),
                )),
                Err(e) => Err(e),
            },
        )
    }

    fn attach_editor(
        &self,
        _parent: crate::window::Handle,
    ) -> Result<((i32, i32), bool), PluginError> {
        Err(PluginError::Failed(
            "the editor runs in the plugin process".into(),
        ))
    }

    fn detach_editor(&self) {}

    fn editor_size_request(&self) -> Option<(i32, i32)> {
        None
    }

    fn editor_resized(&self, _width: i32, _height: i32) {}

    fn kill_process(&self) {
        let mut child = self.child.borrow_mut();
        let _ = child.kill();
        let _ = child.wait();
    }

    fn failure_text(&self) -> Option<String> {
        // Check first; the borrow must end before `failure` borrows again.
        let ended = matches!(self.child.borrow_mut().try_wait(), Ok(Some(_)));
        ended.then(|| self.failure())
    }
}

/// Sandbox host mode: `args` are what follows `--plugin-host` on the command line.
/// Loads the plugin, then serves the parent until it says goodbye. Returns the exit code.
pub fn run_host(args: &[String]) -> i32 {
    let mut out = std::io::stdout().lock();
    let fail = |out: &mut std::io::StdoutLock, e: String| {
        let _ = send(
            out,
            &Numbered {
                seq: 0,
                body: Message::Failed { error: e },
            },
        );
        3
    };
    let [shm_path, format, path, id, rate, ..] = args else {
        return fail(&mut out, "bad arguments".into());
    };
    let format = match format.as_str() {
        "VST3" => PluginFormat::Vst3,
        "CLAP" => PluginFormat::Clap,
        other => return fail(&mut out, format!("unknown format {other}")),
    };
    let rate: f64 = rate.parse().unwrap_or(48_000.0);
    let shm = match Shm::open(Path::new(shm_path)) {
        Ok(s) => s,
        Err(e) => return fail(&mut out, e.to_string()),
    };
    let max_block = shm.max_block;
    let mut plugin = match Plugin::load(format, Path::new(path), id, rate, max_block) {
        Ok(p) => p,
        Err(e) => return fail(&mut out, e.to_string()),
    };
    let params: Vec<WireParam> = plugin
        .params()
        .iter()
        .map(|p| WireParam {
            id: p.id,
            name: p.name.clone(),
            unit: p.unit.clone(),
            default: p.default,
            steps: p.steps,
            automatable: p.automatable,
        })
        .collect();
    let mut node = plugin.node();
    let inputs = node.num_inputs();
    let ready = Message::Ready {
        inputs,
        latency: plugin.latency(),
        params,
        has_editor: plugin.has_editor(),
    };
    if send(
        &mut out,
        &Numbered {
            seq: 0,
            body: ready,
        },
    )
    .is_err()
    {
        return 4;
    }

    // The audio thread of the sandbox. Without it the plugin would stay silent for ever, so
    // this process ends then, which Musiton notices and shows.
    let quit = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let audio = {
        let quit = quit.clone();
        std::thread::Builder::new()
            .name("sandbox-audio".into())
            .spawn(move || serve_audio(shm, node.as_mut(), rate, &quit))
    };
    let Ok(audio) = audio else {
        return 5;
    };

    // Control: requests arrive on a reader thread; this (main) thread owns the plugin's
    // controller and editor.
    let (tx, rx) = mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("sandbox-control".into())
        .spawn(move || {
            let mut stdin = std::io::stdin().lock();
            while let Some(req) = receive::<Numbered<Request>>(&mut stdin) {
                if tx.send(req).is_err() {
                    break;
                }
            }
        });
    loop {
        if audio.is_finished() {
            return 5;
        }
        match rx.recv_timeout(Duration::from_millis(10)) {
            Ok(Numbered {
                body: Request::Quit,
                ..
            })
            | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Ok(Numbered { seq, body }) => {
                if let Some(reply) = answer(&mut plugin, body) {
                    if send(&mut out, &Numbered { seq, body: reply }).is_err() {
                        break;
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        for e in plugin.take_edits() {
            let msg = match e {
                Edit::Perform(id, value) => Message::Edit { id, value },
                Edit::Restart => Message::Restart {
                    latency: plugin.latency(),
                },
                Edit::Begin(_) | Edit::End(_) => continue,
            };
            let _ = send(&mut out, &Numbered { seq: 0, body: msg });
        }
        plugin.poll_editor();
        // Windows has no other message loop in this process; Linux plugins also need theirs.
        #[cfg(not(target_os = "linux"))]
        crate::window::pump_messages();
        crate::pump();
    }
    quit.store(true, Ordering::Relaxed);
    let _ = audio.join();
    0
}

fn answer(plugin: &mut Plugin, req: Request) -> Option<Message> {
    let done = |r: Result<(), PluginError>| Message::Done {
        ok: r.is_ok(),
        error: r.err().map(|e| e.to_string()),
    };
    Some(match req {
        Request::Values => Message::Values {
            values: plugin
                .params()
                .iter()
                .map(|p| {
                    let v = plugin.param_value(p.id);
                    (p.id, v, plugin.param_text(p.id, v))
                })
                .collect(),
        },
        Request::SetParam { id, value } => {
            plugin.set_param(id, value);
            plugin.queue_param(id, value);
            return None;
        }
        Request::FromText { id, text } => Message::FromText {
            value: plugin.param_from_text(id, &text),
        },
        Request::State => match plugin.state() {
            Ok(s) => Message::State { hex: hex(&s) },
            Err(e) => done(Err(e)),
        },
        Request::SetState { hex } => done(match unhex(&hex) {
            Some(bytes) => plugin.set_state(&bytes),
            None => Err(PluginError::Failed("bad state".into())),
        }),
        Request::OpenEditor { title } => match plugin.open_editor(&title) {
            Err(e) if !plugin.has_editor() => Message::NoEditor {
                error: e.to_string(),
            },
            result => done(result),
        },
        Request::Quit => return None,
    })
}

/// The sandbox's audio loop: waits for blocks from the parent and processes them.
fn serve_audio(
    mut shm: Shm,
    node: &mut dyn AudioNode,
    rate: f64,
    quit: &std::sync::atomic::AtomicBool,
) {
    let max = shm.max_block;
    let mut ins = vec![vec![0.0f32; max]; node.num_inputs()];
    let mut outs = vec![vec![0.0f32; max]; node.num_outputs()];
    let mut events: Vec<Event> = Vec::with_capacity(MAX_EVENTS);
    let mut tempo = TempoMap::constant(120.0);
    let mut last = shm.header().done.load(Ordering::Acquire);
    let mut idle = Instant::now();
    while !quit.load(Ordering::Relaxed) {
        let request = shm.header().request.load(Ordering::Acquire);
        if request == last {
            // Short spins first (low latency), then let the CPU rest.
            if idle.elapsed() < Duration::from_millis(2) {
                std::hint::spin_loop();
            } else if idle.elapsed() < Duration::from_millis(50) {
                std::thread::yield_now();
            } else {
                std::thread::sleep(Duration::from_millis(1));
            }
            continue;
        }
        idle = Instant::now();
        let h = shm.header();
        let frames = (h.frames as usize).min(max);
        if (h.bpm - tempo.bpm_at(0.0)).abs() > 1e-9 && h.bpm > 0.0 {
            tempo = TempoMap::constant(h.bpm);
        }
        // Under the constant tempo, this sample position falls on the parent's tick.
        let sample_pos = tempo.tick_to_sample(h.tick, rate).max(0.0) as u64;
        let meter = MeterSegment {
            tick: h.sig_tick,
            bar: h.sig_bar,
            sig: TimeSig::new(h.sig_num.clamp(1, 32) as u8, h.sig_den.clamp(1, 32) as u8),
        };
        let playing = h.playing != 0;
        events.clear();
        for w in h.events.iter().take((h.n_events as usize).min(MAX_EVENTS)) {
            let kind = match w.kind {
                0 => EventKind::NoteOn {
                    ch: w.a as u8,
                    key: w.b as u8,
                    vel: w.value as f32,
                },
                1 => EventKind::NoteOff {
                    ch: w.a as u8,
                    key: w.b as u8,
                },
                2 => EventKind::Cc {
                    ch: w.a as u8,
                    cc: w.b as u8,
                    val: w.value as f32,
                },
                3 => EventKind::AllNotesOff,
                4 => EventKind::Param {
                    id: musiton_core::ids::ParamId(u64::from(w.a)),
                    val: w.value as f32,
                },
                SHADE => EventKind::Shade {
                    ch: w.a as u8,
                    key: w.b as u8,
                    shade: unpack_shade(w.value),
                },
                TUNE => EventKind::Tune {
                    ch: w.a as u8,
                    key: w.b as u8,
                    semis: w.value as f32,
                },
                _ => continue,
            };
            events.push(Event {
                offset: w.offset,
                kind,
            });
        }
        for (ch, buf) in ins.iter_mut().enumerate() {
            let src = shm.channel(false, ch.min(IN_CHANNELS - 1));
            buf[..frames].copy_from_slice(&src[..frames]);
        }
        let ctx = ProcessContext {
            sample_rate: rate as f32,
            frames,
            playing,
            sample_pos,
            tempo: &tempo,
            meter,
            key: None,
            metronome: None,
            inputs: &[],
            recording: false,
            punch: None,
            live_midi: &[],
        };
        node.process(&ctx, &mut AudioIo::new(&ins, &mut outs, frames), &events);
        for (ch, buf) in outs.iter().enumerate().take(OUT_CHANNELS) {
            shm.channel(true, ch)[..frames].copy_from_slice(&buf[..frames]);
        }
        last = request;
        shm.header().done.store(request, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_for_a_window_that_does_not_ask_stay_few() {
        let mut events = Vec::new();
        for i in 0..200_000_u32 {
            let value = f64::from(i);
            push_event(&mut events, Message::Edit { id: 1, value });
        }
        assert!(matches!(events[..], [Message::Edit { id: 1, value }] if value == 199_999.0));
        for id in 0..20_000 {
            push_event(&mut events, Message::Edit { id, value: 0.0 });
            push_event(&mut events, Message::Restart { latency: id });
        }
        assert!(events.len() <= MAX_WAITING + 1);
        let latest = |m: &&Message| matches!(m, Message::Restart { latency: 19_999 });
        assert_eq!(events.iter().filter(latest).count(), 1);
    }

    #[test]
    fn text_a_plugin_prints_does_not_break_the_messages() {
        let mut buf = b"JUCE v8.0.4\nsome plugin log\n".to_vec();
        send(&mut buf, &Request::Values).unwrap();
        // A frame with an absurd length, then a broken one, then a good one.
        buf.extend_from_slice(&FRAME_MARK);
        buf.extend_from_slice(&u32::MAX.to_le_bytes());
        buf.extend_from_slice(&FRAME_MARK);
        buf.extend_from_slice(&3u32.to_le_bytes());
        buf.extend_from_slice(b"{{{");
        buf.extend_from_slice(b"more noise");
        send(&mut buf, &Request::Values).unwrap();
        let mut input = buf.as_slice();
        assert!(matches!(receive(&mut input), Some(Request::Values)));
        assert!(matches!(receive(&mut input), Some(Request::Values)));
        assert!(receive::<Request>(&mut input).is_none());
    }

    #[test]
    fn messages_and_bytes_survive_the_pipe() {
        let mut buf = Vec::new();
        send(
            &mut buf,
            &Request::SetState {
                hex: hex(&[0, 1, 254, 255]),
            },
        )
        .unwrap();
        let back: Request = receive(&mut buf.as_slice()).unwrap();
        let Request::SetState { hex } = back else {
            panic!("wrong message");
        };
        assert_eq!(unhex(&hex), Some(vec![0, 1, 254, 255]));
        assert_eq!(unhex("zz"), None);
    }

    #[test]
    fn numbered_messages_keep_their_number() {
        let mut buf = Vec::new();
        send(
            &mut buf,
            &Numbered {
                seq: 7,
                body: Message::Values {
                    values: vec![(1, 0.5, "50 %".into())],
                },
            },
        )
        .unwrap();
        send(
            &mut buf,
            &Numbered {
                seq: 8,
                body: Request::SetParam { id: 3, value: 0.25 },
            },
        )
        .unwrap();
        let mut input = buf.as_slice();
        let a: Numbered<Message> = receive(&mut input).unwrap();
        assert_eq!(a.seq, 7);
        assert!(matches!(a.body, Message::Values { ref values } if values.len() == 1));
        let b: Numbered<Request> = receive(&mut input).unwrap();
        assert_eq!(b.seq, 8);
        assert!(matches!(b.body, Request::SetParam { id: 3, .. }));
    }

    #[test]
    fn a_full_event_list_never_leaves_a_note_hanging() {
        let event = |kind, b| WireEvent {
            kind,
            b,
            ..WireEvent::default()
        };
        let mut pending = Vec::with_capacity(MAX_EVENTS);
        stash(&mut pending, event(4, 1));
        for key in 0..2 * MAX_EVENTS as u32 {
            stash(&mut pending, event(0, key));
        }
        assert_eq!(pending.len(), MAX_EVENTS - NOTE_OFF_RESERVE);
        let knob = WireEvent {
            value: 0.7,
            ..event(4, 1)
        };
        stash(&mut pending, knob);
        assert_eq!(pending[0].value, 0.7, "a knob arrives where it was left");
        stash(&mut pending, event(2, PEDAL));
        for key in 1..NOTE_OFF_RESERVE as u32 {
            stash(&mut pending, event(1, key));
        }
        assert_eq!(pending.len(), MAX_EVENTS, "note-offs use the reserve");
        stash(&mut pending, event(1, 7));
        let kinds: Vec<_> = pending.iter().map(|e| e.kind).collect();
        assert_eq!((kinds[0], kinds.len()), (4, 18), "the knob value stays");
        assert!(kinds[1..17].iter().all(|k| *k == 2), "every pedal goes up");
        assert_eq!(kinds[17], 3, "every note is ended");
        assert_eq!(pending.capacity(), MAX_EVENTS);
    }

    #[test]
    fn pan_and_filter_of_a_note_arrive_as_sent() {
        for pan in -100..=100 {
            for tone in -100..=100 {
                let shade = NoteShade { pan, tone };
                assert_eq!(unpack_shade(pack_shade(shade)), shade);
            }
        }
        for odd in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            unpack_shade(odd);
        }
    }

    #[test]
    fn many_pitch_changes_leave_room_for_notes() {
        let event = |kind| WireEvent {
            kind,
            ..WireEvent::default()
        };
        let mut pending = Vec::with_capacity(MAX_EVENTS);
        for _ in 0..2 * MAX_EVENTS {
            stash(&mut pending, event(TUNE));
        }
        let full = pending.len();
        stash(&mut pending, event(0));
        assert_eq!(pending.len(), full + 1, "a new note still fits");
        assert_eq!(pending.last().map(|e| e.kind), Some(0));
    }
}
