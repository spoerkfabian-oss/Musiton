//! Multi-core processing: worker threads that help the audio thread run the nodes of one
//! graph level (nodes that do not depend on each other, e.g. all track chains) at once.
//!
//! The audio thread publishes a job (a function over item indices `0..count`), takes
//! items itself like every worker, and spins until all items are done. Nothing here
//! allocates, locks or makes a system call on the audio thread; if the workers are
//! asleep the audio thread simply does all items itself.
//!
//! Help has a price: when the system interrupts a worker in the middle of an item, the
//! audio thread has to wait for it. In live playback the workers therefore only help songs
//! that are too much for one core ([`Workers::on_demand`], [`Demand`]).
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

use musiton_core::profile;

/// Bits of [`Pool::claim`] that hold the next item index (the rest is the job number).
const INDEX_BITS: u32 = 24;
const INDEX_MASK: u64 = (1 << INDEX_BITS) - 1;
/// Most items of one job.
pub const MAX_ITEMS: usize = INDEX_MASK as usize;
/// Workers keep spinning this long after their last item, and whenever the audio thread
/// works on a block; then they rest (see [`Beat::rest`]). A sleeping worker joins a level
/// late, the audio thread never waits for it.
const HOT: Duration = Duration::from_micros(100);
/// They also stay awake this long after a block: with several blocks in a row (a big
/// device buffer, catching up after a hiccup, a render) the next one follows at once.
const GRACE: Duration = Duration::from_micros(250);
/// Sleep between two looks when nobody knows when the next block comes.
const IDLE_SLEEP: Duration = Duration::from_micros(500);
/// Sleep between two looks while the workers are not needed.
const UNWANTED_SLEEP: Duration = Duration::from_millis(3);
/// Workers wake up this long before the next block is due.
const EARLY: Duration = Duration::from_micros(200);
/// … and wait this long for it when it is late.
const LATE: Duration = Duration::from_millis(1);
/// With more time between blocks there is no beat to follow.
const LONGEST_PERIOD: Duration = Duration::from_millis(100);

/// What the workers know about the audio thread's blocks (times since [`Pool::epoch`]).
#[derive(Debug, Clone, Copy)]
struct Beat {
    /// The audio thread works on a block: more jobs may follow at any moment.
    busy: bool,
    /// When the last block started and ended.
    started: Duration,
    ended: Duration,
    /// Time from one block's start to the next (zero = not known).
    period: Duration,
}

impl Beat {
    /// How long a worker with nothing to do may sleep at the time `now`: until shortly
    /// before the next block is due. `None` = stay awake.
    fn rest(&self, now: Duration) -> Option<Duration> {
        // (A block that never ends has failed: nothing to wait for.)
        if self.busy && now.saturating_sub(self.started) < LONGEST_PERIOD {
            return None;
        }
        if now.saturating_sub(self.ended) < GRACE {
            return None;
        }
        if self.period.is_zero() || self.period > LONGEST_PERIOD {
            return Some(IDLE_SLEEP);
        }
        let due = self.started + self.period;
        if now + EARLY < due {
            return Some(due - EARLY - now);
        }
        // It did not come: the song may have stopped, or the device skipped one.
        (now > due + LATE).then_some(IDLE_SLEEP)
    }
}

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
    /// When the pool was made; the times below count from here (nanoseconds).
    epoch: Instant,
    /// The parts of [`Beat`]. Read one by one: a mixed set costs one wrong sleep at most.
    started: AtomicU64,
    ended: AtomicU64,
    period: AtomicU64,
    busy: AtomicBool,
    /// The workers are needed at all (see [`Demand`]).
    wanted: AtomicBool,
    /// Time spent in items of this block by all threads (nanoseconds).
    work: AtomicU64,
    /// Time each worker has spent in items since it started (nanoseconds).
    spent: Arc<[AtomicU64]>,
}

impl Pool {
    /// Nanoseconds since [`Pool::epoch`].
    fn now(&self) -> u64 {
        u64::try_from(self.epoch.elapsed().as_nanos()).unwrap_or(u64::MAX)
    }

    /// How long a worker with nothing to do may sleep (`None` = stay awake).
    fn rest(&self) -> Option<Duration> {
        if !self.wanted.load(Ordering::Relaxed) {
            return Some(UNWANTED_SLEEP);
        }
        let time = |t: &AtomicU64| Duration::from_nanos(t.load(Ordering::Relaxed));
        let beat = Beat {
            busy: self.busy.load(Ordering::Acquire),
            started: time(&self.started),
            ended: time(&self.ended),
            period: time(&self.period),
        };
        beat.rest(Duration::from_nanos(self.now()))
    }

    /// Claims and runs one item of the current job. `false` when there is none left.
    /// Workers (`worker` is set) catch a panicking item so the job still completes; on the
    /// audio thread the panic goes up through [`Workers::run`], whose guard ends the job.
    fn work(&self, worker: Option<usize>) -> bool {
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
        if let Some(worker) = worker {
            let begun = Instant::now();
            // A panicking node outputs what it wrote before (the rest is silence).
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crate::rt::no_alloc(|| (job.run)(index));
            }));
            if let Some(spent) = self.spent.get(worker) {
                let took = u64::try_from(begun.elapsed().as_nanos()).unwrap_or(0);
                spent.fetch_add(took, Ordering::Relaxed);
            }
        } else {
            (job.run)(index);
        }
        self.done.fetch_add(1, Ordering::Release);
        true
    }
}

/// Decides whether a song needs the workers, from what each block would take on one core.
/// Single slow blocks (the system was busy with something else) do not count.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct Demand {
    helping: bool,
    /// Rises with every block over [`Demand::MUCH`] and falls with the others.
    heavy: u32,
    /// Seconds of blocks one core could do easily (heavier ones count against it).
    easy: f32,
    /// Blocks over [`Demand::MUCH`] since the workers help.
    needed: u32,
    /// The workers were really needed the last time they helped: the song has heavy parts,
    /// so the next one gets help from its second block on.
    known: bool,
}

impl Demand {
    /// Share of a block's time from which on the workers help.
    const MUCH: f32 = 0.5;
    /// Below this one core is enough again …
    const LITTLE: f32 = 0.35;
    /// … when it stays like that for this long (seconds).
    const CALM: f32 = 2.0;
    /// Heavy blocks before the workers help (very heavy ones count twice).
    const BLOCKS: u32 = 4;
    /// Heavy blocks while helping that show a real need, not some hiccups of the system.
    const PROOF: u32 = 100;

    /// Takes in a block that plays for `seconds` and would take one core `alone` seconds;
    /// returns whether the workers should help from the next one on.
    fn after_block(&mut self, alone: f32, seconds: f32) -> bool {
        let share = alone / seconds.max(1e-6);
        if self.helping {
            self.needed = self.needed.saturating_add(u32::from(share > Self::MUCH));
            self.easy = if share < Self::LITTLE {
                self.easy + seconds
            } else {
                (self.easy - 10.0 * seconds).max(0.0)
            };
            if self.easy >= Self::CALM {
                *self = Self {
                    known: self.needed >= Self::PROOF,
                    ..Self::default()
                };
            }
        } else {
            self.heavy = match share {
                s if s > 0.9 => self.heavy + 2,
                s if s > Self::MUCH => self.heavy + 1,
                _ => self.heavy.saturating_sub(1),
            };
            let enough = if self.known { 1 } else { Self::BLOCKS };
            self.helping = self.heavy >= enough;
        }
        self.helping
    }
}

/// Worker threads for one engine. Only one thread (the engine's) may call [`Self::run`].
pub struct Workers {
    pool: Arc<Pool>,
    jobs: u64,
    /// When the last block started (see [`Pool::epoch`]) and the time from the one before.
    last_block: u64,
    last_gap: u64,
    /// Time the jobs of this block took (nanoseconds).
    helped: u64,
    /// Decides when the workers help (`None` = always).
    demand: Option<Demand>,
    threads: Vec<JoinHandle<()>>,
}

impl Workers {
    /// Starts `threads` workers (0 = everything runs on the calling thread).
    pub fn new(threads: usize) -> Self {
        Self::named("musiton-dsp", threads)
    }

    fn named(name: &str, threads: usize) -> Self {
        let pool = Arc::new(Pool {
            claim: AtomicU64::new(0),
            limit: AtomicU64::new(0),
            done: AtomicUsize::new(0),
            job: AtomicPtr::new(std::ptr::null_mut()),
            quit: AtomicBool::new(false),
            epoch: Instant::now(),
            started: AtomicU64::new(0),
            ended: AtomicU64::new(0),
            period: AtomicU64::new(0),
            busy: AtomicBool::new(false),
            wanted: AtomicBool::new(true),
            work: AtomicU64::new(0),
            spent: (0..threads).map(|_| AtomicU64::new(0)).collect(),
        });
        let threads = (0..threads)
            .filter_map(|i| {
                let pool = pool.clone();
                std::thread::Builder::new()
                    .name(format!("{name}-{i}"))
                    .spawn(move || worker(&pool, i))
                    .ok()
            })
            .collect();
        Self {
            pool,
            jobs: 0,
            last_block: 0,
            last_gap: 0,
            helped: 0,
            demand: None,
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

    /// Lets the workers help only when one core is not enough for the song (for live
    /// playback; a render uses them all the time). Starts them anew under a name of their
    /// own, `musiton-live-N`, by which the app finds them to give them priority; not for
    /// the audio thread.
    pub fn on_demand(&mut self) {
        *self = Self::named("musiton-live", self.threads.len());
        self.demand = Some(Demand::default());
        self.pool.wanted.store(false, Ordering::Relaxed);
    }

    /// Whether the workers help at the moment.
    pub fn helping(&self) -> bool {
        !self.threads.is_empty() && self.pool.wanted.load(Ordering::Relaxed)
    }

    /// Tells the workers that the audio thread starts on a block: they learn how often that
    /// happens and are awake in time for the next one. Real-time safe.
    pub fn block_starts(&mut self) {
        if self.threads.is_empty() {
            return;
        }
        let p = &*self.pool;
        let now = p.now();
        // The shorter of the last two gaps: a single pause does not make the workers sleep
        // through the blocks after it.
        let gap = now.saturating_sub(self.last_block);
        p.period.store(gap.min(self.last_gap), Ordering::Relaxed);
        p.started.store(now, Ordering::Relaxed);
        self.last_gap = gap;
        self.last_block = now;
        self.helped = 0;
        p.work.store(0, Ordering::Relaxed);
        p.busy.store(true, Ordering::Release);
    }

    /// The audio thread is done with a block that plays for `seconds`. Real-time safe.
    pub fn block_ends(&mut self, seconds: f32) {
        if self.threads.is_empty() {
            return;
        }
        let p = &*self.pool;
        let now = p.now();
        p.ended.store(now, Ordering::Relaxed);
        p.busy.store(false, Ordering::Release);
        if let Some(demand) = &mut self.demand {
            // What one core alone would have needed: the work of all threads in place of
            // the time the jobs took together.
            let wall = now.saturating_sub(self.last_block);
            let alone = wall.saturating_sub(self.helped) + p.work.load(Ordering::Relaxed);
            let wanted = demand.after_block(alone as f32 * 1e-9, seconds);
            p.wanted.store(wanted, Ordering::Relaxed);
        }
    }

    /// Time each worker has spent working since it started (nanoseconds).
    pub fn spent(&self) -> Arc<[AtomicU64]> {
        self.pool.spent.clone()
    }

    /// Number of worker threads.
    pub fn threads(&self) -> usize {
        self.threads.len()
    }

    /// Runs `f(0) … f(count - 1)`, spread over the workers and the calling thread, and
    /// returns when all are done. Real-time safe.
    pub fn run(&mut self, count: usize, f: &(dyn Fn(usize) + Sync)) {
        if !self.helping() || !(2..=MAX_ITEMS).contains(&count) {
            (0..count).for_each(f);
            return;
        }
        let p = &*self.pool;
        let began = p.now();
        let timed = |i: usize| {
            let t = Instant::now();
            f(i);
            let took = u64::try_from(t.elapsed().as_nanos()).unwrap_or(0);
            p.work.fetch_add(took, Ordering::Relaxed);
        };
        let job = Job { run: &timed };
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
        while p.work(None) {}
        while p.done.load(Ordering::Acquire) < count {
            std::hint::spin_loop();
        }
        // No item is left: workers will not touch `job` again.
        p.job.store(std::ptr::null_mut(), Ordering::Relaxed);
        self.helped += p.now().saturating_sub(began);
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

fn worker(pool: &Pool, number: usize) {
    let thread = std::thread::current();
    let name = thread.name().unwrap_or("musiton-dsp");
    let mut profiled = 0;
    profile::sync_thread(&mut profiled, name);
    let mut last = Instant::now().checked_sub(HOT).unwrap_or_else(Instant::now);
    while !pool.quit.load(Ordering::Acquire) {
        if pool.work(Some(number)) {
            last = Instant::now();
            continue;
        }
        // Between items; an overloaded song never lets a worker rest.
        profile::sync_thread(&mut profiled, name);
        if last.elapsed() < HOT {
            for _ in 0..64 {
                std::hint::spin_loop();
            }
            std::thread::yield_now();
        } else if let Some(rest) = pool.rest() {
            std::thread::sleep(rest);
            // A job may have started while asleep: spin for it from now on.
            let (c, limit) = (
                pool.claim.load(Ordering::Acquire),
                pool.limit.load(Ordering::Acquire),
            );
            if c >> INDEX_BITS == limit >> INDEX_BITS && c & INDEX_MASK < limit & INDEX_MASK {
                last = Instant::now();
            }
        } else {
            std::hint::spin_loop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    #[test]
    fn help_comes_for_heavy_songs_and_not_for_a_single_slow_block() {
        let block = 256.0 / 48_000.0;
        let mut d = Demand::default();
        // A light song with a hiccup of the system now and then.
        for k in 0..2_000 {
            let share = if k % 50 == 0 { 3.0 } else { 0.25 };
            assert!(!d.after_block(share * block, block), "block {k}");
        }
        // A heavy part: help after a few blocks, sooner when it is far too much.
        let until =
            |mut d: Demand, share: f32| (1..100).find(|_| d.after_block(share * block, block));
        assert_eq!(until(Demand::default(), 0.6), Some(4));
        assert_eq!(until(Demand::default(), 1.5), Some(2));
        while !d.after_block(0.6 * block, block) {}
        // It stays while the song is in between, and goes some time after it got light,
        // hiccups or not.
        assert!((0..2_000).all(|_| d.after_block(0.45 * block, block)));
        let mut blocks = 0;
        while d.after_block(if blocks % 50 == 0 { 2.0 } else { 0.2 } * block, block) {
            blocks += 1;
            assert!(blocks < 2_000);
        }
        assert!(f64::from(blocks) * f64::from(block) >= 1.9);
    }

    #[test]
    fn a_song_with_heavy_parts_gets_help_at_once_the_next_time() {
        let block = 256.0 / 48_000.0;
        // Plays a heavy part of `n` blocks and light ones until the help ends.
        let part = |d: &mut Demand, n: usize| {
            (0..n).for_each(|_| {
                d.after_block(1.5 * block, block);
            });
            assert!(d.helping);
            while d.after_block(0.2 * block, block) {}
        };
        let mut d = Demand::default();
        part(&mut d, 300);
        assert!(
            d.after_block(1.5 * block, block),
            "one heavy block is enough"
        );
        while d.after_block(0.2 * block, block) {}
        // That was a hiccup, not a heavy part: careful again.
        assert!(!d.after_block(1.5 * block, block));
        part(&mut d, 5);
        assert!(!d.after_block(1.5 * block, block));
    }

    #[test]
    fn workers_sleep_between_blocks_and_never_through_one() {
        let us = Duration::from_micros;
        let beat = |busy, started, ended, period| Beat {
            busy,
            started: us(started),
            ended: us(ended),
            period: us(period),
        };
        // During a block: awake, however short the blocks are.
        assert_eq!(beat(true, 50_000, 49_000, 700).rest(us(50_600)), None);
        // … unless it never ends.
        assert!(beat(true, 50_000, 49_000, 5_333)
            .rest(us(151_000))
            .is_some());
        // Right after one: another may follow.
        let b = beat(false, 50_000, 51_500, 5_333);
        assert_eq!(b.rest(us(51_600)), None);
        // Then until shortly before the next, and awake when it is due or a little late.
        assert_eq!(b.rest(us(52_000)), Some(us(55_333 - 200 - 52_000)));
        assert_eq!(b.rest(us(55_200)), None);
        assert_eq!(b.rest(us(56_300)), None);
        assert_eq!(b.rest(us(56_400)), Some(IDLE_SLEEP));
        // Without a beat: short sleeps.
        assert_eq!(beat(false, 0, 0, 0).rest(us(900)), Some(IDLE_SLEEP));
        assert_eq!(
            beat(false, 500_000, 501_000, 400_000).rest(us(502_000)),
            Some(IDLE_SLEEP)
        );
    }

    #[test]
    fn a_pause_does_not_change_the_beat() {
        let mut w = Workers::new(1);
        let block = |w: &mut Workers, wait: u64| {
            std::thread::sleep(Duration::from_millis(wait));
            w.block_starts();
            w.block_ends(0.005);
            Duration::from_nanos(w.pool.period.load(Ordering::Relaxed))
        };
        block(&mut w, 1);
        block(&mut w, 1);
        // (The system may make a sleep longer, never shorter.)
        assert!(block(&mut w, 60) < Duration::from_millis(60));
        assert!(block(&mut w, 1) < Duration::from_millis(60));
    }

    #[test]
    fn workers_on_demand_leave_light_blocks_alone_and_help_with_heavy_ones() {
        let caller = std::thread::current().id();
        let mut w = Workers::new(2);
        w.on_demand();
        let block = |w: &mut Workers, micros: u64| {
            let others = AtomicUsize::new(0);
            w.block_starts();
            w.run(8, &|_| {
                if std::thread::current().id() != caller {
                    others.fetch_add(1, Ordering::Relaxed);
                }
                let t = Instant::now();
                while t.elapsed() < Duration::from_micros(micros) {
                    std::hint::spin_loop();
                }
            });
            w.block_ends(0.004);
            others.into_inner()
        };
        for _ in 0..20 {
            assert_eq!(block(&mut w, 10), 0);
        }
        assert!(!w.helping());
        let helped: usize = (0..40).map(|_| block(&mut w, 600)).sum();
        assert!(w.helping() && helped > 0);
    }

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
