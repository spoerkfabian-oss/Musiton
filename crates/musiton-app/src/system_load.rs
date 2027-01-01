//! What the computer does while the load window is open: how busy each core is, memory, and
//! the graphics card as far as the system tells without special rights. Read once a second on
//! a thread of its own.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use eframe::egui;
use musiton_ui::load_view::Computer;

/// Time between two looks.
const EVERY: Duration = Duration::from_secs(1);
/// A tool that answers later than this is not asked again.
const PATIENCE: Duration = Duration::from_secs(3);

/// Reads the values until it is dropped.
pub struct Watch {
    latest: Arc<Mutex<Computer>>,
    quit: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Watch {
    /// Starts to read; `ctx` is asked to draw whenever there is something new.
    pub fn start(ctx: egui::Context) -> Self {
        let latest = Arc::new(Mutex::new(Computer::default()));
        let quit = Arc::new(AtomicBool::new(false));
        let (to, stop) = (latest.clone(), quit.clone());
        let thread = std::thread::Builder::new()
            .name("load window".into())
            .spawn(move || run(&to, &stop, &ctx));
        Self {
            latest,
            quit,
            thread: thread.ok(),
        }
    }

    /// The last values.
    pub fn latest(&self) -> Computer {
        let latest = self.latest.lock();
        latest.unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // It ends by itself after its current look; nobody waits for a slow `nvidia-smi`.
        self.quit.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            t.thread().unpark();
        }
    }
}

fn run(latest: &Mutex<Computer>, quit: &AtomicBool, ctx: &egui::Context) {
    use sysinfo::{CpuRefreshKind, MemoryRefreshKind, ProcessRefreshKind, ProcessesToUpdate};
    let Ok(mut system) = sysinfo::System::new() else {
        return;
    };
    let me = sysinfo::get_current_pid().ok();
    let mut gpu = Gpu::default();
    let mut before = (None, None);
    while !quit.load(Ordering::Relaxed) {
        system.refresh_cpu_specifics(CpuRefreshKind::nothing().with_usage());
        system.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
        if let Some(me) = me {
            let what = ProcessRefreshKind::nothing().with_memory().with_cpu();
            system.refresh_processes_specifics(ProcessesToUpdate::Some(&[me]), false, what);
        }
        let own = me.and_then(|me| system.process(me));
        let cores: Vec<f32> = system.cpus().iter().map(|c| c.usage() / 100.0).collect();
        let publish = |now: Computer| {
            *latest.lock().unwrap_or_else(PoisonError::into_inner) = now;
            ctx.request_repaint();
        };
        let now = Computer {
            own_cpu: own.map(|p| p.cpu_usage() / 100.0 / cores.len().max(1) as f32),
            cores,
            own_memory: own.map(sysinfo::Process::memory),
            used_memory: system.used_memory(),
            total_memory: system.total_memory(),
            own_gpu: before.0,
            whole_gpu: before.1,
        };
        // The graphics card can keep us waiting; the rest is shown meanwhile.
        publish(now.clone());
        before = gpu.read();
        publish(Computer {
            own_gpu: before.0,
            whole_gpu: before.1,
            ..now
        });
        std::thread::park_timeout(EVERY);
    }
}

/// The graphics card. Linux drivers for Intel and AMD count the time each program uses it;
/// NVIDIA's own tool tells how busy the whole card is, on Linux and Windows.
#[derive(Default)]
struct Gpu {
    /// Time used by Musiton (nanoseconds) at the last look.
    used: Option<(Instant, u64)>,
    /// There is no `nvidia-smi` here: do not start it again.
    no_nvidia: bool,
}

impl Gpu {
    /// Share of the card Musiton uses, and how busy the whole card is.
    fn read(&mut self) -> (Option<f32>, Option<f32>) {
        let now = Instant::now();
        let used = own_gpu_time();
        let own = match (self.used, used) {
            (Some((at, before)), Some(used)) => {
                let wall = now.duration_since(at).as_nanos() as f32;
                Some((used.saturating_sub(before) as f32 / wall.max(1.0)).min(1.0))
            }
            _ => None,
        };
        self.used = used.map(|u| (now, u));
        let whole = amd_busy().or_else(|| self.nvidia_busy());
        (own, whole)
    }

    fn nvidia_busy(&mut self) -> Option<f32> {
        if self.no_nvidia {
            return None;
        }
        let mut tool = std::process::Command::new("nvidia-smi");
        tool.args([
            "--query-gpu=utilization.gpu",
            "--format=csv,noheader,nounits",
        ]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            // No console window.
            tool.creation_flags(0x0800_0000);
        }
        let busy = answer_of(tool, PATIENCE).and_then(|text| percent(&text));
        self.no_nvidia = busy.is_none();
        busy
    }
}

/// What `tool` prints, if it ends well within `patience`; otherwise it is stopped.
fn answer_of(mut tool: std::process::Command, patience: Duration) -> Option<String> {
    use std::process::Stdio;
    let quiet = tool.stdin(Stdio::null()).stderr(Stdio::null());
    let mut child = quiet.stdout(Stdio::piped()).spawn().ok()?;
    let begun = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if begun.elapsed() < patience => {
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let out = child.wait_with_output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    status.success().then_some(text)
}

/// The first line of `text` as a share (0..1).
fn percent(text: &str) -> Option<f32> {
    let n: f32 = text.lines().next()?.trim().parse().ok()?;
    (0.0..=100.0).contains(&n).then_some(n / 100.0)
}

#[cfg(target_os = "linux")]
fn amd_busy() -> Option<f32> {
    let cards = std::fs::read_dir("/sys/class/drm").ok()?;
    let busy = cards.flatten().filter_map(|card| {
        let file = card.path().join("device/gpu_busy_percent");
        percent(&std::fs::read_to_string(file).ok()?)
    });
    busy.reduce(f32::max)
}

#[cfg(not(target_os = "linux"))]
fn amd_busy() -> Option<f32> {
    None
}

/// Time this program has used the 3D part of a graphics card (nanoseconds).
#[cfg(target_os = "linux")]
fn own_gpu_time() -> Option<u64> {
    let files = std::fs::read_dir("/proc/self/fdinfo").ok()?;
    let texts = files.flatten().filter_map(|f| {
        let link = std::path::Path::new("/proc/self/fd").join(f.file_name());
        let card = std::fs::read_link(link).ok()?.starts_with("/dev/dri");
        card.then(|| std::fs::read_to_string(f.path()).ok())?
    });
    render_time(texts)
}

#[cfg(not(target_os = "linux"))]
fn own_gpu_time() -> Option<u64> {
    None
}

/// Adds up `drm-engine-render` (or AMD's `gfx`) of several `fdinfo` texts; the same client can
/// be open several times.
#[cfg(any(target_os = "linux", test))]
fn render_time(texts: impl Iterator<Item = String>) -> Option<u64> {
    let mut clients = std::collections::HashMap::new();
    for text in texts {
        let value = |key: &str| {
            let line = text.lines().find_map(|l| l.strip_prefix(key));
            line.map(|v| v.trim().trim_end_matches(" ns").to_owned())
        };
        let time = value("drm-engine-render:").or_else(|| value("drm-engine-gfx:"));
        if let Some(time) = time.and_then(|t| t.parse::<u64>().ok()) {
            let client = (value("drm-pdev:"), value("drm-client-id:"));
            clients.insert(client, time);
        }
    }
    (!clients.is_empty()).then(|| clients.values().sum())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_time_counts_every_client_once() {
        let info = |client: u32, ns: u64| {
            format!(
                "pos:\t0\ndrm-driver:\ti915\ndrm-pdev:\t0000:00:02.0\n\
                 drm-client-id:\t{client}\ndrm-engine-render:\t{ns} ns\n\
                 drm-engine-copy:\t9 ns\n"
            )
        };
        let all = [info(7, 500), info(7, 500), info(8, 20), "pos:\t0\n".into()];
        assert_eq!(render_time(all.into_iter()), Some(520));
        assert_eq!(render_time(["pos:\t0\n".to_owned()].into_iter()), None);
        assert_eq!(percent("37\n12\n"), Some(0.37));
        assert_eq!(percent("[N/A]\n"), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_tool_that_hangs_is_stopped() {
        let sh = |line: &str| {
            let mut c = std::process::Command::new("sh");
            c.args(["-c", line]);
            c
        };
        let long = Duration::from_secs(10);
        assert_eq!(answer_of(sh("echo 42"), long).as_deref(), Some("42\n"));
        assert_eq!(answer_of(sh("echo 42; exit 1"), long), None);
        let begun = Instant::now();
        assert_eq!(
            answer_of(sh("exec sleep 20"), Duration::from_millis(50)),
            None
        );
        assert!(begun.elapsed() < long);
    }

    #[test]
    fn the_watch_reads_cores_and_memory_and_ends() {
        let watch = Watch::start(egui::Context::default());
        let begun = Instant::now();
        while watch.latest().cores.is_empty() && begun.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let c = watch.latest();
        assert!(!c.cores.is_empty() && c.total_memory > 0);
        assert!(c.own_memory.is_some_and(|m| m > 0 && m < c.total_memory));
    }
}
