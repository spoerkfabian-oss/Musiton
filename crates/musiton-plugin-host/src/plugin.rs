//! A loaded plugin, independent of its format: the UI-side handle ([`Plugin`]) and the
//! engine node that processes it ([`PluginNode`]).
//!
//! One plugin instance outlives graph rebuilds: every rebuild gets a new, light
//! [`PluginNode`] for the same instance. Of the nodes of one instance only the newest
//! processes (it claims the instance on its first block), so during the short cross-fade
//! between two graphs the instance is never processed twice per block.

use std::cell::UnsafeCell;
use std::collections::VecDeque;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

use musiton_core::ids::ParamId;
use musiton_engine::node::{AudioIo, AudioNode, Event, EventKind, ProcessContext};

pub use crate::vst3_host::Edit;
use crate::{PluginError, PluginFormat};

/// One parameter of a plugin. Values are normalized (0..1).
#[derive(Debug, Clone, PartialEq)]
pub struct PluginParam {
    /// The plugin's id for it.
    pub id: u32,
    /// Display name.
    pub name: String,
    /// Unit ("dB", "%", …).
    pub unit: String,
    /// Default value (normalized).
    pub default: f64,
    /// Number of steps for stepped parameters (0 = continuous).
    pub steps: i32,
    /// Whether it may be automated.
    pub automatable: bool,
}

/// A parameter change for one block: (plugin id, frame offset, normalized value).
pub(crate) type ParamChange = (u32, i32, f64);

/// The audio-thread half of a plugin.
pub(crate) trait Processor: Send {
    /// Renders one block. `params` are changes to apply in this block.
    fn process(
        &mut self,
        ctx: &ProcessContext,
        io: &mut AudioIo,
        events: &[Event],
        params: &[ParamChange],
    );
    /// Stops every sounding note.
    fn reset(&mut self);
    /// For handing the processor back to its controller at shutdown.
    fn into_any(self: Box<Self>) -> Box<dyn std::any::Any>;
}

/// The UI-thread half of a plugin.
pub(crate) trait Controller {
    fn params(&self) -> &[PluginParam];
    fn param_value(&self, id: u32) -> f64;
    fn set_param(&self, id: u32, value: f64);
    fn param_text(&self, id: u32, value: f64) -> String;
    /// The normalized value `text` means for parameter `id`, if the plugin understands it.
    fn param_from_text(&self, id: u32, text: &str) -> Option<f64>;
    fn take_edits(&self) -> Vec<Edit>;
    fn state(&self) -> Result<Vec<u8>, PluginError>;
    fn set_state(&self, state: &[u8]) -> Result<(), PluginError>;
    fn latency(&self) -> u32;
    /// Shuts the plugin down; `processor` is the processing half (UI thread).
    fn shutdown(&self, processor: Box<dyn std::any::Any>);
    /// Whether the plugin has its own editor for this system's windows.
    fn has_editor(&self) -> bool;
    /// Puts the editor into the native window `parent`; returns its size and whether it
    /// can be resized.
    fn attach_editor(
        &self,
        parent: crate::window::Handle,
    ) -> Result<((i32, i32), bool), PluginError>;
    /// Takes the editor out of its window.
    fn detach_editor(&self);
    /// A size the editor asked for since the last call.
    fn editor_size_request(&self) -> Option<(i32, i32)>;
    /// The user resized the editor's window to this inner size.
    fn editor_resized(&self, width: i32, height: i32);
    /// Called every frame: serves what the plugin registered with the host (CLAP timers
    /// and file descriptors).
    fn idle(&self) {}
    /// Whether the plugin waits for calls from [`Controller::idle`].
    fn wants_idle(&self) -> bool {
        false
    }
    /// For plugins whose editor lives elsewhere (the sandbox): opens it there.
    fn external_editor(&self, _title: &str) -> Option<Result<(), PluginError>> {
        None
    }
    /// Why the plugin stopped working, if it did (e.g. its sandbox process ended).
    fn failure_text(&self) -> Option<String> {
        None
    }
    /// Ends the plugin's own process abruptly, as a crash would (sandbox only; tests).
    fn kill_process(&self) {}
}

/// What the plugin's nodes share.
struct Shared {
    processor: UnsafeCell<Option<Box<dyn Processor>>>,
    /// Ticket of the node that processes now.
    owner: AtomicU64,
    next_ticket: AtomicU64,
    /// Edits made in the plugin's own editor, on their way to the processor.
    edits: UnsafeCell<rtrb::Consumer<(u32, f64)>>,
    latency: AtomicU32,
    /// Set while a node is inside `process` (guards against two threads at once).
    busy: AtomicBool,
    /// The processing panicked; `busy` stays set, so nothing enters it again.
    broken: AtomicBool,
    inputs: usize,
    outputs: usize,
}

/// Holds [`Shared::busy`] while a node is inside the plugin.
struct Busy<'a>(&'a Shared);

impl<'a> Busy<'a> {
    /// `None` while another thread is inside. Never waits.
    fn enter(shared: &'a Shared) -> Option<Self> {
        shared
            .busy
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .ok()
            .map(|_| Self(shared))
    }
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            // What a panic left behind is not used again; the plugin can be restarted.
            self.0.broken.store(true, Ordering::Release);
        } else {
            self.0.busy.store(false, Ordering::Release);
        }
    }
}

/// Longest delay a plugin may report, in frames (20 s at 48 kHz): a nonsense value would
/// make the delay compensation ask for gigabytes.
const MAX_LATENCY: u32 = 960_000;

// SAFETY: the processor and the edit consumer are only touched inside `process`/`reset` of
// a node that owns the instance and holds the `busy` flag, so never by two threads at
// once. The UI side never touches them.
unsafe impl Sync for Shared {}
// SAFETY: as above; the processor itself is `Send`.
unsafe impl Send for Shared {}

/// A loaded plugin (UI thread). Create engine nodes for it with [`Plugin::node`].
///
/// Drop it on the UI thread after every node of it is gone (plugins expect to be shut
/// down on the thread that created them).
pub struct Plugin {
    // Both are dropped by hand in `Drop`, under the lifecycle lock.
    shared: ManuallyDrop<Arc<Shared>>,
    controller: ManuallyDrop<Box<dyn Controller>>,
    edits_tx: rtrb::Producer<(u32, f64)>,
    /// Edits that did not fit into `edits_tx` yet.
    edits_waiting: VecDeque<(u32, f64)>,
    format: PluginFormat,
    /// The open editor window.
    editor: Option<crate::window::Window>,
}

impl Plugin {
    pub(crate) fn new(
        format: PluginFormat,
        processor: Box<dyn Processor>,
        controller: Box<dyn Controller>,
        (inputs, outputs): (usize, usize),
    ) -> Self {
        let (tx, rx) = rtrb::RingBuffer::new(1024);
        let latency = controller.latency().min(MAX_LATENCY);
        Self {
            shared: ManuallyDrop::new(Arc::new(Shared {
                processor: UnsafeCell::new(Some(processor)),
                owner: AtomicU64::new(0),
                next_ticket: AtomicU64::new(1),
                edits: UnsafeCell::new(rx),
                latency: AtomicU32::new(latency),
                busy: AtomicBool::new(false),
                broken: AtomicBool::new(false),
                inputs,
                outputs,
            })),
            controller: ManuallyDrop::new(controller),
            edits_tx: tx,
            edits_waiting: VecDeque::new(),
            format,
            editor: None,
        }
    }

    /// Loads plugin `id` from the file at `path` for `sample_rate` and blocks of at most
    /// `max_block` frames.
    pub fn load(
        format: PluginFormat,
        path: &std::path::Path,
        id: &str,
        sample_rate: f64,
        max_block: usize,
    ) -> Result<Self, PluginError> {
        let _one_at_a_time = crate::lifecycle_lock();
        match format {
            PluginFormat::Vst3 => crate::vst3_plugin::load(path, id, sample_rate, max_block),
            PluginFormat::Clap => crate::clap::instantiate(path, id, sample_rate, max_block),
        }
    }

    /// Its format.
    pub fn format(&self) -> PluginFormat {
        self.format
    }

    /// A new engine node playing this instance (it takes over from older nodes).
    pub fn node(&self) -> Box<dyn AudioNode> {
        self.source().node()
    }

    /// Makes engine nodes of this instance on any thread (e.g. for an export).
    pub fn source(&self) -> NodeSource {
        NodeSource(Arc::clone(&self.shared))
    }

    /// Whether engine nodes of it still exist (in a graph or waiting to be freed).
    pub fn in_use(&self) -> bool {
        Arc::strong_count(&self.shared) > 1
    }

    /// Its parameters.
    pub fn params(&self) -> &[PluginParam] {
        self.controller.params()
    }

    /// Current value of parameter `id` (normalized).
    pub fn param_value(&self, id: u32) -> f64 {
        self.controller.param_value(id)
    }

    /// Shows a new value in the plugin's controller (the engine gets it separately).
    pub fn set_param(&self, id: u32, value: f64) {
        self.controller.set_param(id, value);
    }

    /// The plugin's text for a value of parameter `id` ("-6.0 dB").
    pub fn param_text(&self, id: u32, value: f64) -> String {
        self.controller.param_text(id, value)
    }

    /// The normalized value `text` ("-6 dB", "Saw") means for parameter `id`, if the plugin
    /// understands it.
    pub fn param_from_text(&self, id: u32, text: &str) -> Option<f64> {
        self.controller
            .param_from_text(id, text)
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.0))
    }

    /// Edits made in the plugin's own editor since the last call. Parameter changes are
    /// also passed on to the audio processing.
    pub fn take_edits(&mut self) -> Vec<Edit> {
        let edits = self.controller.take_edits();
        for e in &edits {
            match e {
                Edit::Perform(id, v) => {
                    self.queue_param(*id, *v);
                }
                Edit::Restart => {
                    self.shared.latency.store(
                        self.controller.latency().min(MAX_LATENCY),
                        Ordering::Relaxed,
                    );
                }
                Edit::Begin(_) | Edit::End(_) => {}
            }
        }
        self.send_waiting();
        edits
    }

    /// The plugin's complete state (to save with the project).
    pub fn state(&self) -> Result<Vec<u8>, PluginError> {
        self.controller.state()
    }

    /// Restores a state from [`Plugin::state`].
    pub fn set_state(&self, state: &[u8]) -> Result<(), PluginError> {
        self.controller.set_state(state)
    }

    /// Whether the plugin's own editor can be shown (Windows, and Linux with X11 or
    /// XWayland).
    pub fn has_editor(&self) -> bool {
        crate::window::supported() && self.controller.has_editor()
    }

    /// Whether its editor window is open.
    pub fn editor_open(&self) -> bool {
        self.editor.is_some()
    }

    /// Opens the plugin's own editor in a window titled `title` (or brings it to the
    /// front). UI thread only.
    pub fn open_editor(&mut self, title: &str) -> Result<(), PluginError> {
        if let Some(result) = self.controller.external_editor(title) {
            return result;
        }
        if let Some(w) = &self.editor {
            w.show();
            return Ok(());
        }
        if !self.has_editor() {
            return Err(PluginError::Failed("this plugin has no editor here".into()));
        }
        let mut window = crate::window::Window::new(title, 640, 480, true)
            .ok_or_else(|| PluginError::Failed("the editor window could not be created".into()))?;
        let ((w, h), resizable) = self.controller.attach_editor(window.handle())?;
        // Recreate fixed-size editors without a sizing border where that is needed.
        let window = if resizable || window.make_fixed() {
            window
        } else {
            // The plugin leaves the window before it is destroyed (end of this block).
            let _old = window;
            self.controller.detach_editor();
            let fixed = crate::window::Window::new(title, w, h, false).ok_or_else(|| {
                PluginError::Failed("the editor window could not be created".into())
            })?;
            self.controller.attach_editor(fixed.handle())?;
            fixed
        };
        window.set_client_size(w, h);
        window.show();
        self.editor = Some(window);
        Ok(())
    }

    /// How soon [`Plugin::poll_editor`] and [`crate::pump`] should be called again: often
    /// while the editor is open, now and then for timers in the background. `None`: with
    /// the next frame, whenever that is (Windows calls plugins through the app's own event
    /// loop).
    pub fn next_poll(&self) -> Option<std::time::Duration> {
        if cfg!(windows) {
            None
        } else if self.editor.is_some() {
            Some(std::time::Duration::from_millis(16))
        } else if self.controller.wants_idle() {
            Some(std::time::Duration::from_millis(100))
        } else {
            None
        }
    }

    /// Closes the editor window, if open.
    pub fn close_editor(&mut self) {
        // The plugin leaves the window before it is destroyed (end of this block).
        if let Some(_window) = self.editor.take() {
            self.controller.detach_editor();
        }
    }

    /// Keeps the editor window in step with the plugin: closes it when the user closed
    /// it, and passes size changes both ways. Call once per frame (UI thread).
    pub fn poll_editor(&mut self) {
        self.controller.idle();
        let Some(w) = &self.editor else {
            return;
        };
        if w.closed() {
            self.close_editor();
            return;
        }
        if let Some((width, height)) = self.controller.editor_size_request() {
            w.set_client_size(width, height);
            // Our own resize shows up as a user resize; it is already applied.
            let _ = w.take_resized();
        } else if let Some((width, height)) = w.take_resized() {
            self.controller.editor_resized(width, height);
        }
    }

    /// Loads plugin `id` like [`Plugin::load`], but in a separate process started from
    /// the executable `exe` (which must handle [`crate::HOST_ARG`]).
    pub fn load_sandboxed(
        exe: &std::path::Path,
        format: PluginFormat,
        path: &std::path::Path,
        id: &str,
        sample_rate: f64,
        max_block: usize,
    ) -> Result<Self, PluginError> {
        crate::sandbox::load(exe, format, path, id, sample_rate, max_block)
    }

    /// Why the plugin stopped working, if it did (e.g. a sandboxed plugin that crashed).
    pub fn failure(&self) -> Option<String> {
        if self.shared.broken.load(Ordering::Acquire) {
            return Some("it failed while playing".into());
        }
        self.controller.failure_text()
    }

    /// Kills a sandboxed plugin's process the way a crash would. For tests.
    #[doc(hidden)]
    pub fn simulate_crash(&self) {
        self.controller.kill_process();
    }

    /// Hands a parameter value to the processing directly (like an edit in the
    /// plugin's own editor).
    pub fn queue_param(&mut self, id: u32, value: f64) {
        // Only the newest value of a parameter has to get there.
        self.edits_waiting.retain(|e| e.0 != id);
        self.edits_waiting.push_back((id, value));
        self.send_waiting();
    }

    /// Hands waiting edits to the processing while it has room.
    fn send_waiting(&mut self) {
        while !self.edits_tx.is_full() {
            let Some(edit) = self.edits_waiting.pop_front() else {
                return;
            };
            let _ = self.edits_tx.push(edit);
        }
    }

    /// Sets parameters of a plugin that no engine node uses (see [`Plugin::in_use`]): the
    /// processing takes them over at once, so [`Plugin::state`] has them. While a node uses
    /// the plugin, only its controller learns about them.
    pub fn set_params_idle(&mut self, values: &[(u32, f64)]) {
        for &(id, value) in values {
            self.set_param(id, value);
        }
        if self.in_use() {
            return;
        }
        let mut node = self.source().node();
        for chunk in values.chunks(MAX_PARAM_CHANGES) {
            for &(id, value) in chunk {
                self.queue_param(id, value);
            }
            silent_block(node.as_mut());
        }
    }

    /// Processing delay in frames.
    pub fn latency(&self) -> u32 {
        self.shared.latency.load(Ordering::Relaxed)
    }
}

/// Runs `node` over a short stretch of silence, with the transport stopped.
fn silent_block(node: &mut dyn AudioNode) {
    one_block(node, &[]);
}

/// Runs one short block with `events` and silent inputs; gives what came out.
fn one_block(node: &mut dyn AudioNode, events: &[Event]) -> Vec<Vec<f32>> {
    const FRAMES: usize = 16;
    let tempo = musiton_core::TempoMap::constant(120.0);
    let ctx = ProcessContext {
        sample_rate: 48_000.0,
        frames: FRAMES,
        playing: false,
        sample_pos: 0,
        tempo: &tempo,
        meter: musiton_core::MeterSegment::default(),
        key: None,
        metronome: None,
        inputs: &[],
        recording: false,
        live_midi: &[],
        punch: None,
    };
    let ins = vec![vec![0.0; FRAMES]; node.num_inputs()];
    let mut outs = vec![vec![0.0; FRAMES]; node.num_outputs()];
    node.process(&ctx, &mut AudioIo::new(&ins, &mut outs, FRAMES), events);
    outs
}

impl Drop for Plugin {
    fn drop(&mut self) {
        self.close_editor();
        // Engine nodes may still hold the processing half (a graph on its way to the GC
        // thread): wait a little for them, so the plugin is shut down here, on this
        // thread, and not by whichever thread drops the last node (VST3 requires its
        // terminate / unload on the thread that created it).
        for _ in 0..50 {
            if Arc::get_mut(&mut self.shared).is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let _one_at_a_time = crate::lifecycle_lock();
        // With no node left, the processing half comes back for an orderly shutdown.
        if let Some(shared) = Arc::get_mut(&mut self.shared) {
            if let Some(p) = shared.processor.get_mut().take() {
                self.controller.shutdown(p.into_any());
            }
        }
        if Arc::strong_count(&self.shared) > 1 {
            // A node still has it: memory that stays taken is better than a plugin that is
            // shut down on the wrong thread and takes Musiton with it. (Both fields are
            // `ManuallyDrop`, so they simply stay.)
            return;
        }
        // SAFETY: both fields are dropped exactly once, here, and never used afterwards.
        unsafe {
            ManuallyDrop::drop(&mut self.shared);
            ManuallyDrop::drop(&mut self.controller);
        }
    }
}

/// Creates engine nodes for a plugin instance; can be sent to other threads.
#[derive(Clone)]
pub struct NodeSource(Arc<Shared>);

impl NodeSource {
    /// A node that takes over the instance from older nodes.
    pub fn node(&self) -> Box<dyn AudioNode> {
        Box::new(PluginNode {
            shared: self.0.clone(),
            ticket: self.0.next_ticket.fetch_add(1, Ordering::Relaxed),
            pending: Vec::with_capacity(MAX_PARAM_CHANGES),
            changes: Vec::with_capacity(MAX_PARAM_CHANGES),
        })
    }
}

/// Parameter changes a node can take per block.
const MAX_PARAM_CHANGES: usize = 512;

/// Adds `change`; in a full list it replaces an earlier one of the same parameter.
fn push_change(list: &mut Vec<ParamChange>, change: ParamChange) {
    if list.len() < MAX_PARAM_CHANGES {
        list.push(change);
    } else if let Some(old) = list.iter_mut().rev().find(|c| c.0 == change.0) {
        *old = change;
    }
}

/// Engine node of a [`Plugin`].
pub struct PluginNode {
    shared: Arc<Shared>,
    ticket: u64,
    /// Changes from `set_param` waiting for the next block.
    pending: Vec<ParamChange>,
    /// The changes of the current block.
    changes: Vec<ParamChange>,
}

impl PluginNode {
    fn silence(io: &mut AudioIo) {
        for ch in io.outputs() {
            ch.fill(0.0);
        }
    }
}

/// Largest sample taken from a plugin (+60 dB); more only comes from a broken one.
const LOUDEST: f32 = 1_000.0;

impl AudioNode for PluginNode {
    fn num_inputs(&self) -> usize {
        self.shared.inputs
    }

    fn num_outputs(&self) -> usize {
        self.shared.outputs
    }

    fn prepare(&mut self, _sample_rate: f32, _max_block: usize) {}

    fn process(&mut self, ctx: &ProcessContext, io: &mut AudioIo, events: &[Event]) {
        // The newest node owns the instance; older ones (still cross-fading) go silent.
        let owner = self.shared.owner.load(Ordering::Acquire);
        if owner > self.ticket {
            Self::silence(io);
            return;
        }
        if owner < self.ticket {
            self.shared.owner.store(self.ticket, Ordering::Release);
        }
        // Only one thread may be inside the plugin at a time; never wait for it.
        let Some(_busy) = Busy::enter(&self.shared) else {
            Self::silence(io);
            return;
        };
        self.changes.clear();
        self.changes.append(&mut self.pending);
        // SAFETY: only the owning node touches the consumer, on the audio thread.
        let edits = unsafe { &mut *self.shared.edits.get() };
        // What does not fit waits for the next block.
        while self.changes.len() < MAX_PARAM_CHANGES {
            let Ok((id, v)) = edits.pop() else {
                break;
            };
            self.changes.push((id, 0, v));
        }
        for e in events {
            if let EventKind::Param { id, val } = e.kind {
                let change = (id.0 as u32, e.offset as i32, f64::from(val));
                push_change(&mut self.changes, change);
            }
        }
        // SAFETY: see `Shared`: only the owning node, only on the audio thread.
        match unsafe { &mut *self.shared.processor.get() } {
            Some(processor) => processor.process(ctx, io, events, &self.changes),
            None => Self::silence(io),
        }
        // A value that is no number would stay in every reverb and filter after this.
        for s in io.outputs().flatten() {
            *s = if s.is_finite() {
                s.clamp(-LOUDEST, LOUDEST)
            } else {
                0.0
            };
        }
    }

    fn reset(&mut self) {
        let owner = self.shared.owner.load(Ordering::Acquire) == self.ticket;
        if !owner {
            return;
        }
        let Some(_busy) = Busy::enter(&self.shared) else {
            return;
        };
        // SAFETY: as in `process`: owner and holder of the busy flag.
        if let Some(p) = unsafe { &mut *self.shared.processor.get() } {
            p.reset();
        }
    }

    fn latency(&self) -> u32 {
        self.shared.latency.load(Ordering::Relaxed)
    }

    fn set_param(&mut self, id: ParamId, value: f32) {
        push_change(&mut self.pending, (id.0 as u32, 0, f64::from(value)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// The fake panics when this parameter changes.
    const BREAKS: u32 = u32::MAX;
    /// It sends this value as sound when this parameter changes.
    const SOUND: u32 = u32::MAX - 1;

    /// Notes the changes it gets.
    struct Fake(Arc<Mutex<Vec<(u32, f64)>>>);

    impl Processor for Fake {
        fn process(
            &mut self,
            _ctx: &ProcessContext,
            io: &mut AudioIo,
            _events: &[Event],
            params: &[ParamChange],
        ) {
            assert!(params.iter().all(|p| p.0 != BREAKS), "a broken plugin");
            if let Some(p) = params.iter().find(|p| p.0 == SOUND) {
                io.outputs().for_each(|ch| ch.fill(p.2 as f32));
                return;
            }
            self.0
                .lock()
                .unwrap()
                .extend(params.iter().map(|p| (p.0, p.2)));
        }
        fn reset(&mut self) {}
        fn into_any(self: Box<Self>) -> Box<dyn std::any::Any> {
            self
        }
    }

    /// Notes its shutdown.
    struct Host(Arc<AtomicU32>);

    impl Controller for Host {
        fn params(&self) -> &[PluginParam] {
            &[]
        }
        fn param_value(&self, _id: u32) -> f64 {
            0.0
        }
        fn set_param(&self, _id: u32, _value: f64) {}
        fn param_text(&self, _id: u32, _value: f64) -> String {
            String::new()
        }
        fn param_from_text(&self, _id: u32, _text: &str) -> Option<f64> {
            None
        }
        fn take_edits(&self) -> Vec<Edit> {
            Vec::new()
        }
        fn state(&self) -> Result<Vec<u8>, PluginError> {
            Ok(Vec::new())
        }
        fn set_state(&self, _state: &[u8]) -> Result<(), PluginError> {
            Ok(())
        }
        fn latency(&self) -> u32 {
            u32::MAX
        }
        fn shutdown(&self, _processor: Box<dyn std::any::Any>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
        fn has_editor(&self) -> bool {
            false
        }
        fn attach_editor(
            &self,
            _parent: crate::window::Handle,
        ) -> Result<((i32, i32), bool), PluginError> {
            Err(PluginError::Failed("none".into()))
        }
        fn detach_editor(&self) {}
        fn editor_size_request(&self) -> Option<(i32, i32)> {
            None
        }
        fn editor_resized(&self, _width: i32, _height: i32) {}
    }

    type Heard = Arc<Mutex<Vec<(u32, f64)>>>;

    fn plugin() -> (Plugin, Heard, Arc<AtomicU32>) {
        let (heard, ended) = (Heard::default(), Arc::new(AtomicU32::new(0)));
        let plugin = Plugin::new(
            PluginFormat::Clap,
            Box::new(Fake(heard.clone())),
            Box::new(Host(ended.clone())),
            (0, 2),
        );
        (plugin, heard, ended)
    }

    #[test]
    fn many_edits_at_once_all_arrive() {
        let (mut plugin, heard, _) = plugin();
        let mut node = plugin.node();
        for id in 0..3000_u32 {
            plugin.queue_param(id, 0.25);
        }
        // Turned again before it was sent: the newest value counts.
        plugin.queue_param(2999, 0.75);
        for _ in 0..8 {
            silent_block(node.as_mut());
            plugin.take_edits();
        }
        let heard = heard.lock().unwrap();
        assert_eq!(heard.len(), 3000);
        assert!(heard.iter().enumerate().all(|(i, h)| h.0 == i as u32));
        assert_eq!(heard.last(), Some(&(2999, 0.75)));
    }

    #[test]
    fn sound_that_is_no_number_does_not_get_out_of_a_plugin() {
        let (plugin, ..) = plugin();
        let mut node = plugin.node();
        let mut heard = |value: f64| {
            let events = [Event {
                offset: 0,
                kind: EventKind::Param {
                    id: ParamId(u64::from(SOUND)),
                    val: value as f32,
                },
            }];
            one_block(node.as_mut(), &events)[1][7]
        };
        assert_eq!(heard(0.25), 0.25);
        assert_eq!(heard(f64::NAN), 0.0);
        assert_eq!(heard(f64::INFINITY), 0.0);
        assert_eq!(heard(1e30), LOUDEST);
    }

    #[test]
    fn a_full_list_keeps_the_newest_value() {
        let mut list: Vec<ParamChange> = Vec::with_capacity(MAX_PARAM_CHANGES);
        for id in 0..MAX_PARAM_CHANGES as u32 + 1 {
            push_change(&mut list, (id, 0, 0.0));
        }
        push_change(&mut list, (7, 0, 1.0));
        assert_eq!(list.len(), MAX_PARAM_CHANGES);
        assert_eq!(list[7], (7, 0, 1.0));
    }

    #[test]
    fn a_panic_is_reported_and_the_plugin_stays_silent() {
        let (mut plugin, heard, ended) = plugin();
        assert_eq!(plugin.latency(), MAX_LATENCY);
        let mut node = plugin.node();
        assert!(plugin.failure().is_none());
        plugin.queue_param(BREAKS, 0.0);
        let run = std::panic::AssertUnwindSafe(|| silent_block(node.as_mut()));
        assert!(std::panic::catch_unwind(run).is_err());
        assert!(plugin.failure().is_some());
        plugin.queue_param(1, 0.0);
        silent_block(node.as_mut());
        assert!(heard.lock().unwrap().is_empty());
        drop(node);
        drop(plugin);
        assert_eq!(ended.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn a_plugin_in_use_is_not_shut_down_by_the_last_node() {
        let (plugin, heard, ended) = plugin();
        let node = plugin.node();
        drop(plugin);
        std::thread::spawn(move || drop(node)).join().unwrap();
        assert_eq!(ended.load(Ordering::Relaxed), 0);
        // The processing half still exists: no other thread has dropped it.
        assert_eq!(Arc::strong_count(&heard), 2);
    }
}
