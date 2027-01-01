//! Watching Musiton with Timesaver (cargo feature `profiling`, part of every release).
//!
//! The macros [`zone!`](crate::zone), [`frame_mark!`](crate::frame_mark) and
//! [`counter!`](crate::counter) and the functions here are the only way Musiton talks to
//! the profiler. Without the feature they expand to nothing and the functions are empty,
//! so such builds pay nothing. Every Musiton crate depends on this one, so turning the
//! feature on here turns it on everywhere.
//!
//! With the feature the macros never allocate, lock, wait or panic, also not on the audio
//! thread. They only record on threads that were registered for the running recording
//! ([`register_this_thread`] / [`sync_thread`]); registering allocates and is done at safe
//! points only (thread start, between two blocks of a helper thread). The audio callback,
//! which must never allocate, uses a [`Guest`]: its buffers are made by other threads.

use std::path::PathBuf;

/// Whether this build can record profiles (feature `profiling`).
pub const BUILT_IN: bool = cfg!(feature = "profiling");

/// Where a recording goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileTarget {
    /// A `.trace` file (replaced if it exists; missing folders are created).
    File(PathBuf),
    /// Timesaver on this computer: its "Live" button, or its measuring in the background,
    /// which is started if it is installed. Nothing is sent while neither is there.
    Live,
}

/// Why a recording could not be started or finished.
#[derive(Debug, thiserror::Error)]
pub enum ProfileError {
    /// This build has no profiler (feature `profiling` is off).
    #[error("this build cannot record profiles (built without the `profiling` feature)")]
    NotBuiltIn,
    /// A recording is already running.
    #[error("a profile recording is already running")]
    AlreadyRunning,
    /// The connection to Timesaver could not be set up, or broke.
    #[error("live profiling: {0}")]
    Live(String),
    /// The file could not be created or written.
    #[error("profile file {path}: {message}")]
    Write {
        /// The trace file.
        path: PathBuf,
        /// What went wrong.
        message: String,
    },
}

/// Turns a full type name such as `musiton_devices::synth::Synth<musiton_dsp::Osc>` into
/// `Synth<Osc>`: every module path is dropped.
#[cfg(any(feature = "profiling", test))]
fn short_type_name(full: &str) -> String {
    let mut out = String::with_capacity(full.len());
    let mut rest = full;
    while !rest.is_empty() {
        let end = rest
            .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == ':'))
            .unwrap_or(rest.len());
        let (path, tail) = rest.split_at(end);
        out.push_str(path.rsplit("::").next().unwrap_or(path));
        let mut chars = tail.chars();
        if let Some(c) = chars.next() {
            out.push(c);
        }
        rest = chars.as_str();
    }
    out
}

#[cfg(feature = "profiling")]
pub use on::*;

#[cfg(not(feature = "profiling"))]
pub use off::*;

/// The real profiler.
#[cfg(feature = "profiling")]
mod on {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex, PoisonError, TryLockError, Weak};

    use trace_client::{ThreadScope, ThreadToken};

    use super::{short_type_name, ProfileError, ProfileTarget};

    /// The running recording and where it goes.
    static SESSION: Mutex<Option<(trace_client::Session, ProfileTarget)>> = Mutex::new(None);
    /// Where a guest finds its token for the next recording.
    type NextToken = Mutex<Option<ThreadToken>>;

    /// The guests that exist. Locked only while `SESSION` is.
    static GUESTS: Mutex<Vec<(&'static str, Weak<NextToken>)>> = Mutex::new(Vec::new());
    /// Counts started recordings; threads compare it with the one they registered for.
    static GENERATION: AtomicU64 = AtomicU64::new(0);

    /// The name of a zone known only while the program runs (e.g. a node type). Made
    /// with [`node_label`], off the audio thread.
    pub type NodeLabel = &'static trace_client::Name;

    /// Ends its zone when dropped (see [`begin_zone`]).
    pub type ZoneGuard = trace_client::ZoneGuard;

    fn failed(target: &ProfileTarget, e: &dyn std::fmt::Display) -> ProfileError {
        match target {
            ProfileTarget::File(path) => ProfileError::Write {
                path: path.clone(),
                message: e.to_string(),
            },
            ProfileTarget::Live => ProfileError::Live(e.to_string()),
        }
    }

    /// Tells Timesaver which program this is. Call it before the first [`start`].
    pub fn set_program(name: &str, build: &str) {
        trace_client::set_program(name, build);
    }

    /// Keeps the last half minute or so of every live recording on disk, for finding out
    /// what led to a crash. It is deleted at a normal end ([`finish`]). Call it once, before
    /// the first [`start`]; from then on live recordings record all the time.
    pub fn remember_crashes() {
        trace_client::enable_crash_memory();
    }

    /// Starts recording. **Not real-time safe.**
    pub fn start(target: ProfileTarget) -> Result<(), ProfileError> {
        let mut session = SESSION.lock().unwrap_or_else(PoisonError::into_inner);
        if session.is_some() {
            return Err(ProfileError::AlreadyRunning);
        }
        let started = match &target {
            ProfileTarget::File(path) => {
                if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
                    std::fs::create_dir_all(dir).map_err(|e| failed(&target, &e))?;
                }
                trace_client::Session::start(path)
            }
            ProfileTarget::Live => trace_client::Session::live(),
        }
        .map_err(|e| failed(&target, &e))?;
        // Every guest finds a buffer for this recording when it looks next.
        let mut guests = GUESTS.lock().unwrap_or_else(PoisonError::into_inner);
        guests.retain(|(name, next)| {
            let next = next.upgrade();
            if let Some(next) = &next {
                let token = started.handle().prepare_thread(name);
                let old = {
                    let mut next = next.lock().unwrap_or_else(PoisonError::into_inner);
                    next.replace(token)
                };
                drop(old);
            }
            next.is_some()
        });
        *session = Some((started, target));
        GENERATION.fetch_add(1, Ordering::Release);
        Ok(())
    }

    /// Stops the running recording and writes the rest of it. Returns where it went; `None`
    /// if nothing was recording. Waits for the profiler's writer thread (up to a second if
    /// Timesaver hangs). **Not real-time safe.**
    pub fn finish() -> Option<Result<ProfileTarget, ProfileError>> {
        let taken = SESSION
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let (session, target) = taken?;
        Some(match session.finish() {
            Ok(()) => Ok(target),
            Err(e) => Err(failed(&target, &e)),
        })
    }

    /// Where the running recording goes, and whether it is being taken: a live one waits
    /// until Timesaver's window is there. **Not real-time safe.**
    pub fn running() -> Option<(ProfileTarget, bool)> {
        let session = SESSION.lock().unwrap_or_else(PoisonError::into_inner);
        let (session, target) = session.as_ref()?;
        Some((target.clone(), session.handle().is_connected()))
    }

    /// Number of the latest started recording (0 = none yet). Real-time safe.
    #[inline]
    pub fn generation() -> u64 {
        GENERATION.load(Ordering::Acquire)
    }

    /// Makes the current thread record into the running recording under `name`.
    /// Returns `false` only if the recording was busy (try again at the next safe point);
    /// without a recording it does nothing and returns `true`. Never blocks, but
    /// **allocates** the thread's buffer: never call it inside `no_alloc`.
    pub fn register_this_thread(name: &str) -> bool {
        let session = match SESSION.try_lock() {
            Ok(s) => s,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
            Err(TryLockError::WouldBlock) => return false,
        };
        if let Some((session, _)) = session.as_ref() {
            session.handle().register_thread(name);
        }
        true
    }

    /// Registers the current thread if a recording started since `seen` (the generation
    /// it last registered for), and updates `seen`. The cheap check for loops: one atomic
    /// load when nothing changed. Same rules as [`register_this_thread`].
    #[inline]
    pub fn sync_thread(seen: &mut u64, name: &str) {
        let now = generation();
        if now != *seen && register_this_thread(name) {
            *seen = now;
        }
    }

    /// Lets a thread record that Musiton does not start itself and that must never
    /// allocate: the audio callback. Made and dropped by other threads.
    #[derive(Debug)]
    pub struct Guest {
        /// The recording the token belongs to.
        seen: u64,
        token: Option<ThreadToken>,
        /// Filled by [`start`]; gets the used token back in exchange.
        next: Arc<NextToken>,
    }

    impl Guest {
        /// A guest that records under `name`, also into recordings that start later.
        /// **Not real-time safe**, and neither is dropping it.
        pub fn new(name: &'static str) -> Self {
            let session = SESSION.lock().unwrap_or_else(PoisonError::into_inner);
            let token = session
                .as_ref()
                .map(|(session, _)| session.handle().prepare_thread(name));
            let next = Arc::new(Mutex::new(None));
            let mut guests = GUESTS.lock().unwrap_or_else(PoisonError::into_inner);
            guests.push((name, Arc::downgrade(&next)));
            Self {
                seen: generation(),
                token,
                next,
            }
        }

        /// The current thread records until the returned scope is dropped. Real-time safe:
        /// never allocates, frees or waits.
        #[inline]
        pub fn enter(&mut self) -> Option<ThreadScope<'_>> {
            let now = generation();
            if now != self.seen {
                // Busy only for a moment while a recording starts: then the next block does it.
                if let Ok(mut next) = self.next.try_lock() {
                    std::mem::swap(&mut self.token, &mut next);
                    self.seen = now;
                }
            }
            self.token.as_mut().map(ThreadToken::enter)
        }
    }

    /// A zone name for a node of type `type_name` (module paths dropped). Each different
    /// name is kept for the rest of the program. **Allocates**: build graphs, not audio.
    pub fn node_label(type_name: &str) -> NodeLabel {
        trace_client::Name::intern(&short_type_name(type_name), None)
    }

    /// Starts a zone named `label` that lasts until the guard is dropped. Real-time safe.
    #[inline]
    pub fn begin_zone(label: NodeLabel) -> ZoneGuard {
        trace_client::begin_zone(label)
    }
}

/// Empty stand-ins when the profiler is not built in.
#[cfg(not(feature = "profiling"))]
mod off {
    use super::{ProfileError, ProfileTarget};

    /// The name of a zone (nothing without the `profiling` feature).
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct NodeLabel;

    /// Ends its zone when dropped (nothing without the `profiling` feature).
    #[derive(Debug)]
    #[must_use = "the zone ends as soon as the guard is dropped"]
    pub struct ZoneGuard;

    /// Stands for the audio callback (nothing without the `profiling` feature).
    #[derive(Debug)]
    pub struct Guest;

    /// The time a thread spends as a [`Guest`] (nothing without the `profiling` feature).
    #[derive(Debug)]
    #[must_use = "the thread records only until the scope is dropped"]
    pub struct GuestScope;

    impl Guest {
        /// Does nothing.
        #[inline(always)]
        pub fn new(_name: &'static str) -> Self {
            Self
        }

        /// Does nothing.
        #[inline(always)]
        pub fn enter(&mut self) -> GuestScope {
            GuestScope
        }
    }

    /// Does nothing.
    #[inline(always)]
    pub fn set_program(_name: &str, _build: &str) {}

    /// Does nothing.
    #[inline(always)]
    pub fn remember_crashes() {}

    /// Always fails: this build has no profiler.
    #[inline(always)]
    pub fn start(_target: ProfileTarget) -> Result<(), ProfileError> {
        Err(ProfileError::NotBuiltIn)
    }

    /// Nothing is ever recording.
    #[inline(always)]
    pub fn finish() -> Option<Result<ProfileTarget, ProfileError>> {
        None
    }

    /// Nothing is ever recording.
    #[inline(always)]
    pub fn running() -> Option<(ProfileTarget, bool)> {
        None
    }

    /// Always 0.
    #[inline(always)]
    pub fn generation() -> u64 {
        0
    }

    /// Does nothing.
    #[inline(always)]
    pub fn register_this_thread(_name: &str) -> bool {
        true
    }

    /// Does nothing.
    #[inline(always)]
    pub fn sync_thread(_seen: &mut u64, _name: &str) {}

    /// Does nothing.
    #[inline(always)]
    pub fn node_label(_type_name: &str) -> NodeLabel {
        NodeLabel
    }

    /// Does nothing.
    #[inline(always)]
    pub fn begin_zone(_label: NodeLabel) -> ZoneGuard {
        ZoneGuard
    }
}

/// The profiler crate, for the macros only.
#[cfg(feature = "profiling")]
#[doc(hidden)]
pub use trace_client as __trace;

/// Measures from here to the end of the surrounding block: `zone!("Engine")`. The name
/// must be a constant. Real-time safe; nothing without the `profiling` feature.
#[cfg(feature = "profiling")]
#[macro_export]
macro_rules! zone {
    ($name:expr $(,)?) => {
        $crate::profile::__trace::zone!($name);
    };
}

/// Measures from here to the end of the surrounding block: `zone!("Engine")`. The name
/// must be a constant. Real-time safe; nothing without the `profiling` feature.
#[cfg(not(feature = "profiling"))]
#[macro_export]
macro_rules! zone {
    ($name:expr $(,)?) => {};
}

/// Marks the end of a frame: `frame_mark!()` (series "Frame") or
/// `frame_mark!("Audio block")`. Real-time safe; nothing without the `profiling` feature.
#[cfg(feature = "profiling")]
#[macro_export]
macro_rules! frame_mark {
    () => {
        $crate::profile::__trace::frame_mark!()
    };
    ($name:expr $(,)?) => {
        $crate::profile::__trace::frame_mark!($name)
    };
}

/// Marks the end of a frame: `frame_mark!()` (series "Frame") or
/// `frame_mark!("Audio block")`. Real-time safe; nothing without the `profiling` feature.
#[cfg(not(feature = "profiling"))]
#[macro_export]
macro_rules! frame_mark {
    () => {};
    ($name:expr $(,)?) => {};
}

/// Records a value (converted to `f64`): `counter!("Audio load %", load)`. Real-time
/// safe; without the `profiling` feature the value is only borrowed, so no "unused"
/// warning appears.
#[cfg(feature = "profiling")]
#[macro_export]
macro_rules! counter {
    ($name:expr, $value:expr $(,)?) => {
        $crate::profile::__trace::counter!($name, f64::from($value))
    };
}

/// Records a value (converted to `f64`): `counter!("Audio load %", load)`. Real-time
/// safe; without the `profiling` feature the value is only borrowed, so no "unused"
/// warning appears.
#[cfg(not(feature = "profiling"))]
#[macro_export]
macro_rules! counter {
    ($name:expr, $value:expr $(,)?) => {{
        let _ = &$value;
    }};
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_paths_are_dropped_from_type_names() {
        assert_eq!(short_type_name("musiton_dsp::synth::Synth"), "Synth");
        assert_eq!(
            short_type_name("a::Wrap<b::c::Inner, d::E>"),
            "Wrap<Inner, E>"
        );
        assert_eq!(short_type_name("Plain"), "Plain");
        assert_eq!(short_type_name("&[a::B]"), "&[B]");
    }

    #[test]
    fn macros_compile_and_use_their_values() {
        let frames: u32 = 256;
        let load = 0.25_f32;
        {
            crate::zone!("Test zone");
            crate::counter!("Frames", frames);
            crate::counter!("Load %", load * 100.0);
            crate::frame_mark!();
            crate::frame_mark!("Test block");
        }
        let _guard = begin_zone(node_label("x::Node"));
    }

    #[cfg(not(feature = "profiling"))]
    #[test]
    fn without_the_feature_nothing_records() {
        const { assert!(!BUILT_IN) };
        assert!(matches!(
            start(ProfileTarget::File("x.trace".into())),
            Err(ProfileError::NotBuiltIn)
        ));
        assert!(finish().is_none());
        assert_eq!(generation(), 0);
        let mut seen = 0;
        sync_thread(&mut seen, "Main");
        assert_eq!(seen, 0);
    }

    /// The only test in this crate that records (the recording is global).
    #[cfg(feature = "profiling")]
    #[test]
    fn a_recording_lands_in_its_file() {
        let path = std::env::temp_dir()
            .join(format!("musiton-core-{}", std::process::id()))
            .join("profile.trace");
        let target = ProfileTarget::File(path.clone());
        start(target.clone()).unwrap();
        assert_eq!(running(), Some((target.clone(), true)));
        assert!(matches!(
            start(ProfileTarget::Live),
            Err(ProfileError::AlreadyRunning)
        ));
        let mut seen = 0;
        sync_thread(&mut seen, "Main");
        assert_eq!(seen, generation());
        let label = node_label("musiton_devices::Synth");
        for _ in 0..3 {
            crate::zone!("Work");
            let _node = begin_zone(label);
            crate::counter!("Frames", 256_u32);
            crate::frame_mark!();
        }
        assert_eq!(finish().unwrap().unwrap(), target);
        assert!(finish().is_none());
        let trace = trace_core::load_file(&path).unwrap();
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
        let names: Vec<&str> = trace
            .threads
            .iter()
            .flat_map(|t| &t.zones)
            .map(|z| trace.name(z.name).text.as_str())
            .collect();
        assert!(names.contains(&"Work"), "{names:?}");
        assert!(names.contains(&"Synth"), "{names:?}");
        assert_eq!(trace.threads.len(), 1);
    }
}
