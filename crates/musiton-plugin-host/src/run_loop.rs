//! The run loop VST3 plugins need on Linux.
//!
//! On Windows a plugin's window messages and timers are handled by the app's own event
//! loop. Linux has no such shared loop, so a plugin registers its file descriptors (its X11
//! connection, for example) and timers with the host (`IRunLoop`), and the host calls it
//! back. [`poll`] does that; the app calls it every frame, the sandbox in its main loop.
//!
//! Everything here belongs to the UI thread, like the plugins' editors.

use std::cell::{Cell, RefCell};
use std::mem::ManuallyDrop;
use std::time::{Duration, Instant};

use vst3::ComPtr;
use vst3::Steinberg::Linux::{
    IEventHandler, IEventHandlerTrait, ITimerHandler, ITimerHandlerTrait,
};

/// Shortest timer interval served (plugins asking for less get this).
const MIN_INTERVAL: Duration = Duration::from_millis(5);

struct Descriptor {
    owner: u64,
    fd: i32,
    handler: ComPtr<IEventHandler>,
}

struct Timer {
    owner: u64,
    interval: Duration,
    next: Instant,
    handler: ComPtr<ITimerHandler>,
}

thread_local! {
    // Never dropped at thread exit: by then the plugin's library may be unloaded, and
    // releasing an object of it would crash.
    static DESCRIPTORS: ManuallyDrop<RefCell<Vec<Descriptor>>> =
        const { ManuallyDrop::new(RefCell::new(Vec::new())) };
    static TIMERS: ManuallyDrop<RefCell<Vec<Timer>>> =
        const { ManuallyDrop::new(RefCell::new(Vec::new())) };
    static NEXT_OWNER: Cell<u64> = const { Cell::new(1) };
}

/// The registrations made through one host object. They end with it, so a plugin that
/// forgets to unregister is not called after it was unloaded.
pub(crate) struct RunLoop {
    owner: u64,
}

impl Default for RunLoop {
    fn default() -> Self {
        let owner = NEXT_OWNER.get();
        NEXT_OWNER.set(owner + 1);
        Self { owner }
    }
}

impl RunLoop {
    /// Calls `handler` whenever `fd` has something to read. False for a null handler.
    ///
    /// # Safety
    /// `handler` is null or a valid object of the plugin.
    pub(crate) unsafe fn add_descriptor(&self, handler: *mut IEventHandler, fd: i32) -> bool {
        // SAFETY: valid object (see above); this takes a reference of its own.
        let Some(handler) = (unsafe { vst3::ComRef::from_raw(handler) }) else {
            return false;
        };
        let entry = Descriptor {
            owner: self.owner,
            fd,
            handler: handler.to_com_ptr(),
        };
        // Released after the borrow ends, if it is not taken.
        let (added, _unused) = DESCRIPTORS.with(|d| {
            let mut list = d.borrow_mut();
            let same = |e: &Descriptor| e.fd == fd && e.handler.as_ptr() == entry.handler.as_ptr();
            if list.iter().any(same) {
                (true, Some(entry))
            } else if list.iter().filter(|e| e.owner == self.owner).count() < crate::MAX_REGISTERED
            {
                list.push(entry);
                (true, None)
            } else {
                (false, Some(entry))
            }
        });
        added
    }

    /// Ends every registration of `handler`; false when there was none.
    pub(crate) fn remove_descriptor(&self, handler: *mut IEventHandler) -> bool {
        // Released after the borrow ends: the plugin may call back while being released.
        let gone =
            DESCRIPTORS.with(|d| take(&mut d.borrow_mut(), |e| e.handler.as_ptr() == handler));
        !gone.is_empty()
    }

    /// Calls `handler` every `ms` milliseconds. False for a null handler.
    ///
    /// # Safety
    /// `handler` is null or a valid object of the plugin.
    pub(crate) unsafe fn add_timer(&self, handler: *mut ITimerHandler, ms: u64) -> bool {
        // SAFETY: valid object (see above); this takes a reference of its own.
        let Some(handler) = (unsafe { vst3::ComRef::from_raw(handler) }) else {
            return false;
        };
        // A day at most, so the next call time never overflows.
        let interval = Duration::from_millis(ms.min(86_400_000)).max(MIN_INTERVAL);
        let entry = Timer {
            owner: self.owner,
            interval,
            next: Instant::now() + interval,
            handler: handler.to_com_ptr(),
        };
        // Released after the borrow ends, if it is not taken.
        let refused = TIMERS.with(|t| {
            let mut list = t.borrow_mut();
            if list.iter().filter(|e| e.owner == self.owner).count() < crate::MAX_REGISTERED {
                list.push(entry);
                None
            } else {
                Some(entry)
            }
        });
        refused.is_none()
    }

    /// Ends every timer of `handler`; false when there was none.
    pub(crate) fn remove_timer(&self, handler: *mut ITimerHandler) -> bool {
        let gone = TIMERS.with(|t| take(&mut t.borrow_mut(), |e| e.handler.as_ptr() == handler));
        !gone.is_empty()
    }

    /// Ends everything registered through this object.
    pub(crate) fn clear(&self) {
        let fds = DESCRIPTORS.with(|d| take(&mut d.borrow_mut(), |e| e.owner == self.owner));
        let timers = TIMERS.with(|t| take(&mut t.borrow_mut(), |e| e.owner == self.owner));
        drop((fds, timers));
    }
}

impl Drop for RunLoop {
    fn drop(&mut self) {
        self.clear();
    }
}

/// Removes and returns the entries `which` picks.
fn take<T>(list: &mut Vec<T>, which: impl Fn(&T) -> bool) -> Vec<T> {
    list.extract_if(.., |e| which(e)).collect()
}

/// Whether `fd` has something to read (or was closed) right now.
pub(crate) fn readable(fd: i32) -> bool {
    let mut p = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one valid entry; a timeout of 0 returns at once.
    unsafe { libc::poll(&mut p, 1, 0) > 0 && p.revents & libc::POLLNVAL == 0 }
}

/// Calls every plugin whose descriptor is ready or whose timer is due.
pub(crate) fn poll() {
    // The lists are not borrowed while a plugin runs: it may register or unregister.
    let ready: Vec<(i32, ComPtr<IEventHandler>)> = DESCRIPTORS.with(|d| {
        d.borrow()
            .iter()
            .filter(|e| readable(e.fd))
            .map(|e| (e.fd, e.handler.clone()))
            .collect()
    });
    for (fd, handler) in ready {
        let still = DESCRIPTORS.with(|d| {
            d.borrow()
                .iter()
                .any(|e| e.fd == fd && e.handler.as_ptr() == handler.as_ptr())
        });
        if still {
            // SAFETY: a registered handler, called on the UI thread as the SDK asks.
            unsafe { handler.onFDIsSet(fd) };
        }
    }
    let now = Instant::now();
    let due: Vec<ComPtr<ITimerHandler>> = TIMERS.with(|t| {
        t.borrow_mut()
            .iter_mut()
            .filter(|e| e.next <= now)
            .map(|e| {
                e.next = now + e.interval;
                e.handler.clone()
            })
            .collect()
    });
    for handler in due {
        let still = TIMERS.with(|t| {
            t.borrow()
                .iter()
                .any(|e| e.handler.as_ptr() == handler.as_ptr())
        });
        if still {
            // SAFETY: a registered handler, called on the UI thread as the SDK asks.
            unsafe { handler.onTimer() };
        }
    }
}

/// Whether any plugin waits for calls from [`poll`].
pub(crate) fn in_use() -> bool {
    DESCRIPTORS.with(|d| !d.borrow().is_empty()) || TIMERS.with(|t| !t.borrow().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use vst3::{Class, ComWrapper};

    #[derive(Default)]
    struct Handler {
        fds: Cell<u32>,
        ticks: Cell<u32>,
    }
    impl Class for Handler {
        type Interfaces = (IEventHandler, ITimerHandler);
    }
    impl IEventHandlerTrait for Handler {
        unsafe fn onFDIsSet(&self, _fd: i32) {
            self.fds.set(self.fds.get() + 1);
        }
    }
    impl ITimerHandlerTrait for Handler {
        unsafe fn onTimer(&self) {
            self.ticks.set(self.ticks.get() + 1);
        }
    }

    #[test]
    fn a_registration_counts_once_and_there_is_a_limit() {
        let h = ComWrapper::new(Handler::default());
        let event = h.to_com_ptr::<IEventHandler>().unwrap();
        let timer = h.to_com_ptr::<ITimerHandler>().unwrap();
        let run_loop = RunLoop::default();
        let registered = || DESCRIPTORS.with(|d| d.borrow().len());
        // SAFETY: valid handlers of this test.
        unsafe {
            assert!(run_loop.add_descriptor(event.as_ptr(), 0));
            assert!(run_loop.add_descriptor(event.as_ptr(), 0));
            assert_eq!(registered(), 1);
            let timers = (0..5000).filter(|_| run_loop.add_timer(timer.as_ptr(), 60_000));
            assert_eq!(timers.count(), crate::MAX_REGISTERED);
        }
        drop(run_loop);
        assert!(!in_use());
    }

    #[test]
    fn descriptors_and_timers_are_served_until_removed() {
        use std::io::Write;
        use std::os::fd::AsRawFd;
        let (mut a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        let h = ComWrapper::new(Handler::default());
        let event = h.to_com_ptr::<IEventHandler>().unwrap();
        let timer = h.to_com_ptr::<ITimerHandler>().unwrap();
        let run_loop = RunLoop::default();
        // SAFETY: valid handlers of this test.
        unsafe {
            assert!(run_loop.add_descriptor(event.as_ptr(), b.as_raw_fd()));
            assert!(run_loop.add_timer(timer.as_ptr(), 1));
            assert!(!run_loop.add_timer(std::ptr::null_mut(), 1));
        }
        assert!(in_use());
        poll();
        assert_eq!((h.fds.get(), h.ticks.get()), (0, 0), "nothing is due yet");
        a.write_all(b"x").unwrap();
        std::thread::sleep(MIN_INTERVAL * 2);
        poll();
        assert_eq!((h.fds.get(), h.ticks.get()), (1, 1));
        assert!(run_loop.remove_timer(timer.as_ptr()));
        assert!(!run_loop.remove_timer(timer.as_ptr()));
        std::thread::sleep(MIN_INTERVAL * 2);
        poll();
        assert_eq!((h.fds.get(), h.ticks.get()), (2, 1));
        // A handler the plugin forgot goes with the host object.
        drop(run_loop);
        poll();
        assert_eq!(h.fds.get(), 2);
        assert!(!in_use());
    }
}
