//! Processor time for the sound on Linux: the sound threads go before other programs, and
//! the computer stays on its "Performance" power mode while a song plays. Both ask the
//! services of the desktop (rtkit and power-profiles-daemon) through their command line
//! tools; without them everything works as before.
//!
//! On Windows the audio driver's thread has the highest priority already, and the power
//! mode is the user's own setting.

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Names of the threads that make the sound: the driver callbacks and the helpers of the
/// engine that plays live (not those of an export).
const SOUND_THREADS: [&str; 2] = ["cpal_", "musiton-live"];
/// How far they go before others (as "nice" level; rtkit allows down to −15).
const NICE: &str = "-11";
/// Full power stays on this long after the song stopped.
const LINGER: Duration = Duration::from_secs(10);

/// The ids of the threads of `process` (a folder in `/proc`) that make the sound.
fn sound_threads(process: &Path) -> Vec<u64> {
    let tasks = std::fs::read_dir(process.join("task"));
    let mut ids: Vec<u64> = tasks
        .into_iter()
        .flatten()
        .flatten()
        .filter(|t| {
            let name = std::fs::read_to_string(t.path().join("comm")).unwrap_or_default();
            SOUND_THREADS.iter().any(|s| name.starts_with(s))
        })
        .filter_map(|t| t.file_name().to_str()?.parse().ok())
        .collect();
    ids.sort_unstable();
    ids
}

/// Asks rtkit to let the sound threads go before other programs, on a thread of its own.
/// Call it after the sound output and input have started.
pub fn raise_sound_threads() {
    if !cfg!(target_os = "linux") {
        return;
    }
    std::thread::spawn(|| {
        // The driver starts its thread a little later.
        std::thread::sleep(Duration::from_millis(500));
        let process = std::process::id().to_string();
        for thread in sound_threads(Path::new("/proc/self")) {
            let done = Command::new("busctl")
                .args(["call", "--system", "org.freedesktop.RealtimeKit1"])
                .args([
                    "/org/freedesktop/RealtimeKit1",
                    "org.freedesktop.RealtimeKit1",
                ])
                .args(["MakeThreadHighPriorityWithPID", "tti", &process])
                .arg(thread.to_string())
                .args(["--", NICE])
                .stdin(Stdio::null())
                .output();
            match done {
                Ok(o) if o.status.success() => {}
                Ok(o) => {
                    let why = String::from_utf8_lossy(&o.stderr);
                    tracing::info!("no priority for sound thread {thread}: {}", why.trim());
                }
                Err(e) => {
                    tracing::info!("no priority for the sound threads: {e}");
                    return;
                }
            }
        }
    });
}

/// Keeps the computer on full power while a song plays.
#[derive(Default)]
pub struct FullPower {
    /// Holds the power mode while it runs.
    holder: Option<Child>,
    last_played: Option<Instant>,
    /// The computer cannot do it: not tried again.
    missing: bool,
}

impl FullPower {
    /// Whether this system can be asked for it.
    pub fn available(&self) -> bool {
        cfg!(target_os = "linux") && !self.missing
    }

    /// Whether it is on at the moment.
    pub fn held(&self) -> bool {
        self.holder.is_some()
    }

    /// Call often: `on` = the user wants it, `playing` = the song plays or records.
    pub fn update(&mut self, on: bool, playing: bool) {
        if playing {
            self.last_played = Some(Instant::now());
        }
        let wanted = on && self.last_played.is_some_and(|t| t.elapsed() < LINGER);
        if let Some(holder) = &mut self.holder {
            if !matches!(holder.try_wait(), Ok(None)) {
                // It ended by itself: refused, or the service went away.
                self.missing = true;
                if let Some(holder) = self.holder.take() {
                    std::thread::spawn(move || match holder.wait_with_output() {
                        Ok(o) => {
                            let why = String::from_utf8_lossy(&o.stderr);
                            tracing::warn!("no full power ({}): {}", o.status, why.trim());
                        }
                        Err(e) => tracing::warn!("no full power: {e}"),
                    });
                }
            } else if !wanted {
                self.release();
            }
        } else if wanted && self.available() {
            // `cat` ends when Musiton does, however that happens: its input closes then.
            let started = Command::new("powerprofilesctl")
                .args(["launch", "--profile", "performance", "--appid", "Musiton"])
                .args(["--reason", "Playing a song", "cat"])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn();
            match started {
                Ok(child) => self.holder = Some(child),
                Err(e) => {
                    tracing::warn!("no full power while playing: {e}");
                    self.missing = true;
                }
            }
        }
    }

    /// Back to the user's own power mode.
    fn release(&mut self) {
        let Some(mut holder) = self.holder.take() else {
            return;
        };
        drop(holder.stdin.take());
        std::thread::spawn(move || holder.wait());
    }
}

impl Drop for FullPower {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn only_the_sound_threads_are_found() {
        let (stop, wait) = std::sync::mpsc::channel::<()>();
        let wait = std::sync::Arc::new(std::sync::Mutex::new(wait));
        let start = |name: &str| {
            let wait = wait.clone();
            std::thread::Builder::new()
                .name(name.into())
                .spawn(move || {
                    let _ = wait.lock().map(|w| w.recv());
                })
                .unwrap()
        };
        let before = sound_threads(Path::new("/proc/self")).len();
        let threads = ["cpal_alsa_out", "musiton-live-7", "musiton-dsp-7"].map(start);
        let begun = Instant::now();
        while sound_threads(Path::new("/proc/self")).len() < before + 2 {
            assert!(begun.elapsed() < Duration::from_secs(10));
        }
        assert_eq!(sound_threads(Path::new("/proc/self")).len(), before + 2);
        drop(stop);
        for t in threads {
            t.join().unwrap();
        }
        assert!(sound_threads(Path::new("/no/such/process")).is_empty());
    }

    #[test]
    fn full_power_is_held_only_while_wanted() {
        let mut p = FullPower::default();
        p.update(true, false);
        assert!(p.holder.is_none(), "nothing plays");
        p.update(false, true);
        assert!(p.holder.is_none(), "switched off");
        // A stand-in for the tool: it runs until its input closes.
        let cat = Command::new("cat").stdin(Stdio::piped()).spawn().unwrap();
        p.holder = Some(cat);
        p.update(true, false);
        assert!(p.holder.is_some(), "still on right after the song");
        p.last_played = Instant::now().checked_sub(LINGER * 2);
        p.update(true, false);
        assert!(p.holder.is_none() && p.available());
        // One that ends at once is not started again and again.
        let mut gone = Command::new("true").stdin(Stdio::piped()).spawn().unwrap();
        gone.wait().unwrap();
        p.holder = Some(gone);
        p.update(true, true);
        assert!(p.holder.is_none() && !p.available());
        p.update(true, true);
        assert!(p.holder.is_none());
    }
}
