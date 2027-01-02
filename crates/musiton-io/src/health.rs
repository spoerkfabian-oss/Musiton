//! Whether an audio stream still plays, judged from its callbacks and the driver's errors.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// How long a stream may stay silent after an error before it counts as failed. Drivers also
/// report hiccups they recover from (PulseAudio does so when the computer is busy).
const RECOVERY_TIME: Duration = Duration::from_millis(500);

/// Shared by the audio thread, which writes it, and the app, which asks it. Only atomics: no
/// call locks or allocates.
#[derive(Debug)]
pub(crate) struct Health {
    created: Instant,
    /// Times the device asked for audio.
    callbacks: AtomicU64,
    /// When the driver reported the error no callback has followed yet: milliseconds since
    /// `created` plus one, 0 = none.
    error_at: AtomicU64,
    /// The engine panicked; the stream only plays silence.
    broken: AtomicBool,
}

impl Health {
    pub(crate) fn new() -> Self {
        Self {
            created: Instant::now(),
            callbacks: AtomicU64::new(0),
            error_at: AtomicU64::new(0),
            broken: AtomicBool::new(false),
        }
    }

    /// The device asked for audio: an error before this is over.
    pub(crate) fn callback(&self) {
        self.callbacks.fetch_add(1, Ordering::Relaxed);
        self.error_at.store(0, Ordering::Relaxed);
    }

    /// The driver reported an error. Further ones do not extend the time to recover.
    pub(crate) fn error(&self) {
        self.error_after(self.created.elapsed());
    }

    /// The stream will not play again.
    pub(crate) fn set_broken(&self) {
        self.broken.store(true, Ordering::Relaxed);
    }

    pub(crate) fn callbacks(&self) -> u64 {
        self.callbacks.load(Ordering::Relaxed)
    }

    pub(crate) fn has_failed(&self) -> bool {
        self.failed_after(self.created.elapsed())
    }

    fn error_after(&self, age: Duration) {
        let at = age.as_millis() as u64 + 1;
        // Fails when an earlier error is still open, whose time then stays.
        let _ = self
            .error_at
            .compare_exchange(0, at, Ordering::Relaxed, Ordering::Relaxed);
    }

    fn failed_after(&self, age: Duration) -> bool {
        let error = self.error_at.load(Ordering::Relaxed);
        self.broken.load(Ordering::Relaxed)
            || (error != 0
                && (age.as_millis() as u64 + 1).saturating_sub(error)
                    >= RECOVERY_TIME.as_millis() as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn ms(t: u64) -> Duration {
        Duration::from_millis(t)
    }

    #[test]
    fn an_error_the_stream_recovers_from_is_no_failure() {
        let h = Health::new();
        assert!(!h.failed_after(ms(10_000)), "nothing happened yet");
        h.error_after(ms(1_000));
        assert!(!h.failed_after(ms(1_020)), "still time to recover");
        h.callback();
        assert!(!h.failed_after(ms(60_000)), "it plays again");
        assert_eq!(h.callbacks(), 1);
    }

    #[test]
    fn silence_after_an_error_is_a_failure() {
        let h = Health::new();
        h.callback();
        h.error_after(ms(1_000));
        h.error_after(ms(1_400));
        assert!(!h.failed_after(ms(1_499)));
        assert!(h.failed_after(ms(1_500)), "counted from the first error");
    }

    #[test]
    fn a_broken_engine_stays_failed() {
        let h = Health::new();
        h.set_broken();
        h.callback();
        assert!(h.failed_after(ms(0)));
    }
}
