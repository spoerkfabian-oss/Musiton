//! "Send to Musiton": other apps put finished WAV files into a shared folder. A thread looks
//! there once a second and moves them into Musiton's own folder for received sounds. The
//! contract with the senders stands in `ARCHITECTURE.md`.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

/// Time between two looks into the folder.
const EVERY: Duration = Duration::from_secs(1);
/// A file is reported as unreadable when this many looks in a row failed (a virus scanner may
/// hold it for a moment).
const TRIES: u32 = 4;

/// What was found in the shared folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Received {
    /// A sound, now in Musiton's folder.
    Sound(PathBuf),
    /// A file Musiton cannot read; it stays where it is. Told once.
    Unreadable(PathBuf),
}

/// The folder the other apps send to (it exists once one of them did).
pub fn shared_dir() -> Option<PathBuf> {
    let base = directories::BaseDirs::new()?;
    let suite = if cfg!(windows) {
        "CreativeSuite/ToMusiton"
    } else {
        "creative-suite/to-musiton"
    };
    Some(base.data_local_dir().join(suite))
}

/// Musiton's folder for received sounds.
pub fn own_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("Received")
}

/// Watches the shared folder until it is dropped.
pub struct Inbox {
    found: mpsc::Receiver<Received>,
    /// The thread ends when this is gone.
    _stop: mpsc::Sender<()>,
}

impl Inbox {
    /// Starts to move sounds from `from` to `to`; `wake` is called after each find.
    pub fn watch(from: PathBuf, to: PathBuf, wake: impl Fn() + Send + 'static) -> io::Result<Self> {
        let (tx, found) = mpsc::channel();
        let (stop, stopped) = mpsc::channel::<()>();
        std::thread::Builder::new()
            .name("musiton-received".into())
            .spawn(move || {
                let mut tries = HashMap::new();
                loop {
                    for r in look(&from, &to, &mut tries) {
                        if tx.send(r).is_err() {
                            return;
                        }
                        wake();
                    }
                    if stopped.recv_timeout(EVERY) != Err(mpsc::RecvTimeoutError::Timeout) {
                        return;
                    }
                }
            })?;
        Ok(Self { found, _stop: stop })
    }

    /// What was found since the last call.
    pub fn take(&self) -> Vec<Received> {
        self.found.try_iter().collect()
    }
}

/// One look into `from`. `tries` counts the failed looks of each file.
fn look(from: &Path, to: &Path, tries: &mut HashMap<PathBuf, u32>) -> Vec<Received> {
    // Usually nothing was ever sent and there is no folder.
    let mut files: Vec<PathBuf> = std::fs::read_dir(from)
        .into_iter()
        .flatten()
        .flatten()
        // `file_type` does not follow links.
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .filter(|p| {
            let ext = p.extension().and_then(|e| e.to_str());
            ext.is_some_and(|e| e.eq_ignore_ascii_case("wav"))
        })
        .collect();
    files.sort();
    // A file that is gone may come back repaired under the same name.
    tries.retain(|f, _| files.contains(f));
    let mut out = Vec::new();
    for file in files {
        let failed = tries.get(&file).copied().unwrap_or(0);
        if failed >= TRIES {
            continue;
        }
        match take_in(&file, to) {
            Ok(sound) => {
                tries.remove(&file);
                out.push(Received::Sound(sound));
            }
            Err(e) => {
                tries.insert(file.clone(), failed + 1);
                // Another Musiton window may have been faster.
                if failed + 1 == TRIES && file.exists() {
                    tracing::warn!("cannot take in {}: {e}", file.display());
                    out.push(Received::Unreadable(file));
                }
            }
        }
    }
    out
}

/// Moves `file` into `to` under a free name, if it is a sound.
fn take_in(file: &Path, to: &Path) -> anyhow::Result<PathBuf> {
    let (start, _) = musiton_io::file::decode_start(file, 0.1)?;
    anyhow::ensure!(start.frames() > 0, "no sound in it");
    std::fs::create_dir_all(to)?;
    let stem = file
        .file_stem()
        .map_or("Sound".into(), |s| s.to_string_lossy());
    let free = |n: u32| match n {
        1 => to.join(format!("{stem}.wav")),
        n => to.join(format!("{stem} {n}.wav")),
    };
    let target = (1..).map(free).find(|p| !p.exists());
    let target = target.ok_or_else(|| anyhow::anyhow!("no free name"))?;
    if std::fs::rename(file, &target).is_err() {
        // On another drive: copy, and show it only when it is complete.
        let part = target.with_extension("wav.part");
        let copied = std::fs::copy(file, &part)
            .and_then(|_| std::fs::rename(&part, &target))
            .and_then(|()| std::fs::remove_file(file));
        if let Err(e) = copied {
            let _ = std::fs::remove_file(&part);
            // Not in both folders, or it would come again with every look.
            if file.exists() {
                let _ = std::fs::remove_file(&target);
            }
            return Err(e.into());
        }
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_core::audio::AudioData;

    struct Dirs(PathBuf);

    impl Dirs {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("musiton-{name}-{}", std::process::id()));
            std::fs::create_dir_all(dir.join("shared")).unwrap();
            Self(dir)
        }
        fn shared(&self, name: &str) -> PathBuf {
            self.0.join("shared").join(name)
        }
        fn own(&self) -> PathBuf {
            self.0.join("own")
        }
    }

    impl Drop for Dirs {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write(path: &Path, value: f32) {
        let audio = AudioData {
            sample_rate: 48_000,
            channels: vec![vec![value; 4_800]],
        };
        musiton_io::file::write_wav(&audio, path).unwrap();
    }

    #[test]
    fn complete_sounds_are_moved_and_never_overwrite_one() {
        let d = Dirs::new("received");
        let mut tries = HashMap::new();
        let mut look = || look(&d.0.join("shared"), &d.own(), &mut tries);
        assert!(look().is_empty());
        write(&d.shared("Soundify - Rain.wav"), 0.1);
        std::fs::write(d.shared("Soundify - Wind.wav.part"), b"RIFF").unwrap();
        std::fs::create_dir(d.shared("folder.wav")).unwrap();
        let first = d.own().join("Soundify - Rain.wav");
        assert_eq!(look(), [Received::Sound(first.clone())]);
        assert!(!d.shared("Soundify - Rain.wav").exists());
        assert!(d.shared("Soundify - Wind.wav.part").exists());
        assert!(look().is_empty());

        write(&d.shared("Soundify - Rain.wav"), 0.5);
        let second = d.own().join("Soundify - Rain 2.wav");
        assert_eq!(look(), [Received::Sound(second)]);
        let old = musiton_io::file::decode_file(&first).unwrap();
        assert!((old.channels[0][0] - 0.1).abs() < 1e-3);
    }

    #[test]
    fn what_is_no_sound_stays_and_is_told_once() {
        let d = Dirs::new("unreadable");
        let mut tries = HashMap::new();
        let mut look = || look(&d.0.join("shared"), &d.own(), &mut tries);
        let bad = d.shared("x.wav");
        std::fs::write(&bad, b"no sound").unwrap();
        let told: Vec<Received> = (0..10).flat_map(|_| look()).collect();
        assert_eq!(told, [Received::Unreadable(bad.clone())]);
        assert!(bad.exists());
        // Sent again after it was removed.
        std::fs::remove_file(&bad).unwrap();
        look();
        write(&bad, 0.1);
        assert_eq!(look(), [Received::Sound(d.own().join("x.wav"))]);
    }

    #[cfg(unix)]
    #[test]
    fn links_are_left_alone() {
        let d = Dirs::new("links");
        let real = d.0.join("real.wav");
        write(&real, 0.1);
        std::os::unix::fs::symlink(&real, d.shared("link.wav")).unwrap();
        assert!(look(&d.0.join("shared"), &d.own(), &mut HashMap::new()).is_empty());
        assert!(real.exists());
    }

    #[test]
    fn the_thread_finds_what_came_before_it_started() {
        let d = Dirs::new("inbox");
        write(&d.shared("a.wav"), 0.1);
        let (tx, rx) = mpsc::channel();
        let wake = move || tx.send(()).unwrap_or(());
        let inbox = Inbox::watch(d.0.join("shared"), d.own(), wake).unwrap();
        rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(inbox.take(), [Received::Sound(d.own().join("a.wav"))]);
    }
}
