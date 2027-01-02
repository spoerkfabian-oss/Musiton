//! Timers and file descriptors CLAP plugins register with the host on Linux, where they
//! have no event loop of their own (UI thread).

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use clack_extensions::posix_fd::{FdFlags, HostPosixFdImpl, PluginPosixFd};
use clack_extensions::timer::{HostTimerImpl, PluginTimer, TimerId};
use clack_host::prelude::*;

use crate::clap::ClapHost;

/// What one plugin asked to be called back for.
#[derive(Default)]
pub(crate) struct Callbacks {
    timers: RefCell<Vec<Timer>>,
    next_timer: Cell<u32>,
    fds: RefCell<Vec<(i32, FdFlags)>>,
}

struct Timer {
    id: TimerId,
    interval: Duration,
    next: Instant,
}

impl MainThreadHandler<'_> for Callbacks {}

impl HostTimerImpl for Callbacks {
    fn register_timer(&self, period_ms: u32) -> Result<TimerId, HostError> {
        if self.timers.borrow().len() >= crate::MAX_REGISTERED {
            return Err(HostError::Message("too many timers"));
        }
        let id = TimerId(self.next_timer.get());
        self.next_timer.set(id.0.wrapping_add(1));
        let interval = Duration::from_millis(u64::from(period_ms.max(5)));
        self.timers.borrow_mut().push(Timer {
            id,
            interval,
            next: Instant::now() + interval,
        });
        Ok(id)
    }

    fn unregister_timer(&self, timer_id: TimerId) -> Result<(), HostError> {
        let mut timers = self.timers.borrow_mut();
        let before = timers.len();
        timers.retain(|t| t.id != timer_id);
        if timers.len() == before {
            return Err(HostError::Message("unknown timer"));
        }
        Ok(())
    }
}

impl HostPosixFdImpl for Callbacks {
    fn register_fd(&self, fd: i32, flags: FdFlags) -> Result<(), HostError> {
        let mut fds = self.fds.borrow_mut();
        // Registered again, it is still one descriptor with one call.
        if let Some(e) = fds.iter_mut().find(|e| e.0 == fd) {
            e.1 = flags;
        } else if fds.len() < crate::MAX_REGISTERED {
            fds.push((fd, flags));
        } else {
            return Err(HostError::Message("too many file descriptors"));
        }
        Ok(())
    }

    fn modify_fd(&self, fd: i32, flags: FdFlags) -> Result<(), HostError> {
        match self.fds.borrow_mut().iter_mut().find(|e| e.0 == fd) {
            Some(e) => e.1 = flags,
            None => return Err(HostError::Message("unknown file descriptor")),
        }
        Ok(())
    }

    fn unregister_fd(&self, fd: i32) -> Result<(), HostError> {
        self.fds.borrow_mut().retain(|e| e.0 != fd);
        Ok(())
    }
}

impl Callbacks {
    /// Whether the plugin waits for any call.
    pub(crate) fn in_use(&self) -> bool {
        !self.timers.borrow().is_empty() || !self.fds.borrow().is_empty()
    }

    /// The timers that are due now (each is due again after its interval).
    fn due(&self) -> Vec<TimerId> {
        let now = Instant::now();
        self.timers
            .borrow_mut()
            .iter_mut()
            .filter(|t| t.next <= now)
            .map(|t| {
                t.next = now + t.interval;
                t.id
            })
            .collect()
    }

    /// The registered descriptors with something to read. (Writing is not watched: no
    /// plugin window needs it.)
    fn ready(&self) -> Vec<i32> {
        self.fds
            .borrow()
            .iter()
            .filter(|(fd, flags)| flags.contains(FdFlags::READ) && crate::run_loop::readable(*fd))
            .map(|(fd, _)| *fd)
            .collect()
    }
}

/// Calls the plugin for every timer that is due and every descriptor that is ready.
pub(crate) fn serve(instance: &mut PluginInstance<ClapHost>) {
    // Before each call: an earlier one may have ended the registration.
    if let Some(ext) = instance.plugin_handle().get_extension::<PluginTimer>() {
        for id in instance.access_handler(Callbacks::due) {
            if instance.access_handler(|c| c.timers.borrow().iter().any(|t| t.id == id)) {
                ext.on_timer(&instance.plugin_handle(), id);
            }
        }
    }
    if let Some(ext) = instance.plugin_handle().get_extension::<PluginPosixFd>() {
        for fd in instance.access_handler(Callbacks::ready) {
            if instance.access_handler(|c| c.fds.borrow().iter().any(|e| e.0 == fd)) {
                ext.on_fd(&instance.plugin_handle(), fd, FdFlags::READ);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_descriptor_counts_once_and_registrations_end_somewhere() {
        let c = Callbacks::default();
        c.register_fd(0, FdFlags::WRITE).unwrap();
        c.register_fd(0, FdFlags::READ).unwrap();
        assert_eq!(c.fds.borrow().len(), 1);
        assert!(c.fds.borrow()[0].1.contains(FdFlags::READ));
        let timers = (0..5000).filter(|_| c.register_timer(1000).is_ok());
        assert_eq!(timers.count(), crate::MAX_REGISTERED);
        assert!((1..5000).any(|fd| c.register_fd(fd, FdFlags::READ).is_err()));
    }

    #[test]
    fn timers_come_due_again_and_end() {
        let c = Callbacks::default();
        assert!(!c.in_use());
        let id = c.register_timer(1).unwrap();
        assert!(c.in_use() && c.due().is_empty());
        std::thread::sleep(Duration::from_millis(12));
        assert_eq!(c.due(), [id]);
        assert!(c.due().is_empty(), "due again only after its interval");
        c.unregister_timer(id).unwrap();
        assert!(c.unregister_timer(id).is_err());
        assert!(!c.in_use());
    }
}
