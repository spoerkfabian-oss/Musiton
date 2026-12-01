//! Multi-core processing: worker threads that help the audio thread run the nodes of one
//! graph level (nodes that do not depend on each other, e.g. all track chains) at once.
//!
//! The audio thread publishes a job (a function over item indices `0..count`), takes
//! items itself like every worker, and spins until all items are done. Nothing here
//! allocates, locks or makes a system call on the audio thread; if the workers are
//! asleep the audio thread simply does all items itself.
//!
//! This is the only module of the crate allowed to use `unsafe` (owner decision
//! 2026-12-01): the job is a reference to a closure on the audio thread's stack, handed
//! to the workers as a raw pointer; it stays valid because the audio thread does not
//! return before every claimed item has finished.
#![allow(unsafe_code)]

use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Bits of [`Pool::claim`] that hold the next item index (the rest is the job number).
const INDEX_BITS: u32 = 24;
const INDEX_MASK: u64 = (1 << INDEX_BITS) - 1;
/// Most items of one job.
pub const MAX_ITEMS: usize = INDEX_MASK as usize;
/// Workers keep spinning this long after their last item (the rest of a block's levels
/// follow within it), then sleep in steps of [`IDLE_SLEEP`] until the next block; a
/// sleeping worker joins a level late, the audio thread never waits for it.
const HOT: Duration = Duration::from_millis(2);
const IDLE_SLEEP: Duration = Duration::from_micros(500);

/// A job as the workers see it: `count` items, each run by `run(i)`.
struct Job<'a> {
    run: &'a (dyn Fn(usize) + Sync),
}

/// State shared by the audio thread and the workers.
struct Pool {
    /// `job number << INDEX_BITS | next item`; workers claim items by compare-exchange.
    claim: AtomicU64,
    /// `job number << INDEX_BITS | item count` of the current job. Job number and count
    /// live in one word so a worker never pairs the count of a new job with the claim word
    /// of the previous one.
    limit: AtomicU64,
    /// Items finished.
    done: AtomicUsize,
    /// The current [`Job`] (valid while items of it are unclaimed or running).
    job: AtomicPtr<()>,
    quit: AtomicBool,
}

impl Pool {
    /// Claims and runs one item of the current job. `false` when there is none left.
    /// Workers (`contain_panics`) catch a panicking item so the job still completes; on the
    /// audio thread the panic goes up through [`Workers::run`], whose guard ends the job.
    fn work(&self, contain_panics: bool) -> bool {
        let c = self.claim.load(Ordering::Acquire);
        let limit = self.limit.load(Ordering::Acquire);
        if c >> INDEX_BITS != limit >> INDEX_BITS || c & INDEX_MASK >= limit & INDEX_MASK {
            // Nothing left, or a new job is being published: look again later.
            return false;
        }
        let index = (c & INDEX_MASK) as usize;
        if self
            .claim
            .compare_exchange_weak(c, c + 1, Ordering::AcqRel, Ordering::Relaxed)
            .is_err()
        {
            // Someone else took it (or a new job started): look again.
            return true;
        }
        let job = self.job.load(Ordering::Acquire).cast::<Job>();
        // SAFETY: the claim succeeded for an index below the count of the same job number,
        // so that job is still running: the publisher stores `job` and `limit` before the
        // claim word (release / acquire), never reuses a job number, and waits in
        // `Workers::run` until `done` reaches `count`, which needs this item, so the
        // `Job` and the closure it points to are alive until `done` is incremented below.
        let job = unsafe { &*job };
        if contain_panics {
            // A panicking node outputs whatever it left in its buffers.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crate::rt::no_alloc(|| (job.run)(index));
            }));
        } else {
            (job.run)(index);
        }
        self.done.fetch_add(1, Ordering::Release);
        true
    }
}

/// Worker threads for one engine. Only one thread (the engine's) may call [`Self::run`].
pub struct Workers {
    pool: Arc<Pool>,
    jobs: u64,
    threads: Vec<JoinHandle<()>>,
}

impl Workers {
    /// Starts `threads` workers (0 = everything runs on the calling thread).
    pub fn new(threads: usize) -> Self {
        let pool = Arc::new(Pool {
            claim: AtomicU64::new(0),
            limit: AtomicU64::new(0),
            done: AtomicUsize::new(0),
            job: AtomicPtr::new(std::ptr::null_mut()),
            quit: AtomicBool::new(false),
        });
        let threads = (0..threads)
            .filter_map(|i| {
                let pool = pool.clone();
                std::thread::Builder::new()
                    .name(format!("musiton-dsp-{i}"))
                    .spawn(move || worker(&pool))
                    .ok()
            })
            .collect();
        Self {
            pool,
            jobs: 0,
            threads,
        }
    }

    /// Workers for this computer: one per logical core beyond the audio thread, at most
    /// three (`MUSITON_THREADS` = total threads overrides it; 1 = no workers).
    pub fn for_this_computer() -> Self {
        let total = std::env::var("MUSITON_THREADS")
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or_else(|| {
                std::thread::available_parallelism()
                    .map_or(1, usize::from)
                    .min(4)
            });
        Self::new(total.saturating_sub(1))
    }

    /// Number of worker threads.
    pub fn threads(&self) -> usize {
        self.threads.len()
    }

    /// Runs `f(0) … f(count - 1)`, spread over the workers and the calling thread, and
    /// returns when all are done. Real-time safe.
    pub fn run(&mut self, count: usize, f: &(dyn Fn(usize) + Sync)) {
        if self.threads.is_empty() || !(2..=MAX_ITEMS).contains(&count) {
            (0..count).for_each(f);
            return;
        }
        let job = Job { run: f };
        let p = &*self.pool;
        self.jobs = self.jobs.wrapping_add(1);
        let number = (self.jobs << INDEX_BITS) & !INDEX_MASK;
        p.done.store(0, Ordering::Relaxed);
        p.job.store(
            std::ptr::from_ref(&job).cast_mut().cast(),
            Ordering::Relaxed,
        );
        p.limit.store(number | count as u64, Ordering::Relaxed);
        p.claim.store(number, Ordering::Release);
        let _guard = EndOnPanic {
            pool: p,
            number,
            count,
        };
        while p.work(false) {}
        while p.done.load(Ordering::Acquire) < count {
            std::hint::spin_loop();
        }
        // No item is left: workers will not touch `job` again.
        p.job.store(std::ptr::null_mut(), Ordering::Relaxed);
    }

    /// Runs `f(&mut a[i], &mut b[i])` for every `i` (up to the shorter length), spread over
    /// the workers and the calling thread. Real-time safe.
    pub fn for_each_pair<A: Send, B: Send>(
        &mut self,
        a: &mut [A],
        b: &mut [B],
        f: &(dyn Fn(&mut A, &mut B) + Sync),
    ) {
        let n = a.len().min(b.len());
        let pa = Shared(a.as_mut_ptr());
        let pb = Shared(b.as_mut_ptr());
        self.run(n, &|i| {
            if i < n {
                // SAFETY: `i < n` stays inside both slices, which are borrowed mutably for
                // the whole call; `run` hands out every index exactly once (claimed by
                // compare-exchange) and returns only after all of them finished, so each
                // element is accessed by one thread at a time and only during this call.
                // `A`, `B: Send` make it fine to touch them from a worker thread.
                let (x, y) = unsafe { (&mut *pa.get().add(i), &mut *pb.get().add(i)) };
                f(x, y);
            }
        });
    }
}

/// A pointer that may be shared with the workers (see the SAFETY note in
/// [`Workers::for_each_pair`]).
struct Shared<T>(*mut T);

impl<T> Shared<T> {
    fn get(&self) -> *mut T {
        self.0
    }
}

// SAFETY: only used by `for_each_pair`, which gives each element to exactly one thread.
unsafe impl<T: Send> Sync for Shared<T> {}

/// Ends a job whose item panicked on the publishing thread: no further items are handed
/// out, and the unwinding waits until the items already running on workers are done, so
/// none of them outlives the job's closure and borrows.
struct EndOnPanic<'a> {
    pool: &'a Pool,
    number: u64,
    count: usize,
}

impl Drop for EndOnPanic<'_> {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            return;
        }
        let p = self.pool;
        let old = p
            .claim
            .swap(self.number | self.count as u64, Ordering::AcqRel);
        let claimed = ((old & INDEX_MASK) as usize).min(self.count);
        // The panicking item ran here and is never counted as done.
        while p.done.load(Ordering::Acquire) + 1 < claimed {
            std::hint::spin_loop();
        }
        p.job.store(std::ptr::null_mut(), Ordering::Relaxed);
    }
}

impl Drop for Workers {
    fn drop(&mut self) {
        // The workers end by themselves (within one idle sleep); not joining them keeps
        // this free of waiting, as the engine may be dropped on the audio thread.
        self.pool.quit.store(true, Ordering::Release);
        self.threads.clear();
    }
}

fn worker(pool: &Pool) {
    let mut last = Instant::now().checked_sub(HOT).unwrap_or_else(Instant::now);
    while !pool.quit.load(Ordering::Acquire) {
        if pool.work(true) {
            last = Instant::now();
            continue;
        }
        if last.elapsed() < HOT {
            for _ in 0..64 {
                std::hint::spin_loop();
            }
            std::thread::yield_now();
        } else {
            std::thread::sleep(IDLE_SLEEP);
            // A job may have started while asleep: spin for it from now on.
            let (c, limit) = (
                pool.claim.load(Ordering::Acquire),
                pool.limit.load(Ordering::Acquire),
            );
            if c >> INDEX_BITS == limit >> INDEX_BITS && c & INDEX_MASK < limit & INDEX_MASK {
                last = Instant::now();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    #[test]
    fn every_item_runs_exactly_once() {
        let mut w = Workers::new(3);
        for count in [0, 1, 2, 7, 100, 1000] {
            let hits: Vec<AtomicU32> = (0..count).map(|_| AtomicU32::new(0)).collect();
            for _ in 0..50 {
                w.run(count, &|i| {
                    hits[i].fetch_add(1, Ordering::Relaxed);
                });
            }
            assert!(
                hits.iter().all(|h| h.load(Ordering::Relaxed) == 50),
                "{count}"
            );
        }
    }

    #[test]
    fn back_to_back_small_jobs_never_mix_up() {
        // Jobs follow each other without a pause, with changing counts: a worker must
        // never take an item of a job that has already ended or not yet started.
        let mut w = Workers::new(3);
        let hits: Vec<AtomicU32> = (0..5).map(|_| AtomicU32::new(0)).collect();
        let mut expected = [0u32; 5];
        for k in 0..30_000usize {
            let count = 2 + k % 4;
            w.run(count, &|i| {
                hits[i].fetch_add(1, Ordering::Relaxed);
            });
            for e in expected.iter_mut().take(count) {
                *e += 1;
            }
        }
        let got: Vec<u32> = hits.iter().map(|h| h.load(Ordering::Relaxed)).collect();
        assert_eq!(got, expected);
    }

    #[test]
    fn a_panicking_item_ends_the_job_cleanly() {
        let mut w = Workers::new(3);
        let ran = AtomicUsize::new(0);
        for round in 0..200 {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                w.run(16, &|i| {
                    ran.fetch_add(1, Ordering::Relaxed);
                    assert!(i != round % 16, "test panic");
                });
            }));
            // Either this thread hit the panicking item (the panic arrives here) or a
            // worker did (it is contained there and the job ends normally).
            let _ = r;
        }
        // The pool still works afterwards.
        let hits: Vec<AtomicU32> = (0..10).map(|_| AtomicU32::new(0)).collect();
        w.run(10, &|i| {
            hits[i].fetch_add(1, Ordering::Relaxed);
        });
        assert!(hits.iter().all(|h| h.load(Ordering::Relaxed) == 1));
        assert!(ran.load(Ordering::Relaxed) > 0);
    }

    #[test]
    fn workers_really_help() {
        let mut w = Workers::new(3);
        let threads: Vec<AtomicU64> = (0..64).map(|_| AtomicU64::new(0)).collect();
        let main = std::thread::current().id();
        let others = AtomicUsize::new(0);
        for _ in 0..200 {
            w.run(64, &|i| {
                // Some work so the workers get a chance.
                let mut x = 0u64;
                for k in 0..20_000u64 {
                    x = x.wrapping_mul(31).wrapping_add(k);
                }
                threads[i].fetch_add(x & 1, Ordering::Relaxed);
                if std::thread::current().id() != main {
                    others.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
        assert!(others.load(Ordering::Relaxed) > 0);
    }
}
