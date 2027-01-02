//! Crash detection. Every running Musiton holds an exclusively locked file in
//! `<data dir>/sessions/`. The operating system releases the lock when the process ends,
//! however it ends; a session file that can be locked at start-up therefore belongs to a
//! session that did not close properly, and its autosave can be recovered. Files of other
//! Musiton windows that are still running stay locked and are left alone.
//!
//! The name of the session file is also the name of the folder for the autosave of an
//! unsaved song, so several windows with unsaved songs never share one.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

/// What a line of a session file records; the last complete line counts.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct SessionInfo {
    /// The project that was open (`None` = an unsaved song).
    project: Option<PathBuf>,
}

/// A recovery the user can accept. Until it is settled the session file stays (and stays
/// locked, so no other window offers the same one): a recovery without an answer is offered
/// again at the next start.
#[derive(Debug)]
pub struct Recovery {
    /// The autosave file to load.
    pub autosave: PathBuf,
    /// The project it belongs to.
    pub project: Option<PathBuf>,
    lock: File,
    lock_path: PathBuf,
    /// The folder of that session's unsaved song.
    own_dir: Option<PathBuf>,
}

impl Recovery {
    /// Thrown away by the user, or safe in this window's own backup: it is not offered
    /// again, and the folder of an unsaved song is deleted.
    pub fn settle(self) {
        drop(self.lock);
        let _ = std::fs::remove_file(self.lock_path);
        if let Some(dir) = self.own_dir {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

fn sessions_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("sessions")
}

/// A name no other session has or had.
pub fn new_id() -> String {
    let now = UNIX_EPOCH.elapsed().unwrap_or_default().as_nanos();
    format!("s{now}-{}", std::process::id())
}

/// Folder for the autosave of an unsaved song in session `id`.
pub fn unsaved_dir(data_dir: &Path, id: &str) -> PathBuf {
    data_dir.join("autosave").join(id)
}

/// The lock file of this running session.
#[derive(Debug)]
pub struct SessionLock {
    file: File,
    path: PathBuf,
    unsaved_dir: PathBuf,
    project: Option<Option<PathBuf>>,
}

impl SessionLock {
    /// Creates and locks the file of session `id`.
    pub fn acquire(data_dir: &Path, id: &str) -> Option<Self> {
        let dir = sessions_dir(data_dir);
        std::fs::create_dir_all(&dir).ok()?;
        let path = dir.join(format!("{id}.lock"));
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .ok()?;
        file.try_lock().ok()?;
        Some(Self {
            file,
            path,
            unsaved_dir: unsaved_dir(data_dir, id),
            project: None,
        })
    }

    /// Records which project is open (only writes when it changed). Each change is a new
    /// line, so a crash in the middle of writing leaves the one before.
    pub fn set_project(&mut self, project: Option<&Path>) {
        let project = project.map(Path::to_path_buf);
        if self.project.as_ref() == Some(&project) {
            return;
        }
        if let Ok(text) = serde_json::to_string(&SessionInfo {
            project: project.clone(),
        }) {
            if self.file.write_all(format!("\n{text}").as_bytes()).is_ok() {
                self.project = Some(project);
            }
        }
    }

    /// Clean exit: unlocks and deletes the file and the autosave of an unsaved song.
    pub fn release(self) {
        drop(self.file);
        let _ = std::fs::remove_file(self.path);
        let _ = std::fs::remove_dir_all(self.unsaved_dir);
    }
}

/// Collects the sessions that ended without closing properly and returns a recovery for
/// each that left an autosave newer than its project file; the files of the others are
/// deleted. The flag says whether any session ended that way, with or without a recovery.
/// `autosave_for` gives the autosave path of a project, or of an unsaved song in the given
/// folder.
pub fn find_recoveries(
    data_dir: &Path,
    autosave_for: &dyn Fn(Option<&Path>, &Path) -> Option<PathBuf>,
) -> (Vec<Recovery>, bool) {
    let Ok(entries) = std::fs::read_dir(sessions_dir(data_dir)) else {
        return (Vec::new(), false);
    };
    let mut crashed = false;
    let mut out: Vec<Recovery> = Vec::new();
    for path in entries.flatten().map(|e| e.path()) {
        let Some((lock, info)) = take_stale(&path) else {
            continue;
        };
        crashed = true;
        let id = path.file_stem().unwrap_or_default().to_string_lossy();
        // Versions up to build 223 had one folder for all windows (and file names that
        // start with a digit).
        let own_dir = id.starts_with('s').then(|| unsaved_dir(data_dir, &id));
        let shared = data_dir.join("autosave");
        let unsaved = own_dir.as_deref().unwrap_or(&shared);
        let autosave = autosave_for(info.project.as_deref(), unsaved)
            .filter(|a| is_newer(a, info.project.as_deref()))
            .filter(|a| out.iter().all(|r| r.autosave != *a));
        match autosave {
            Some(autosave) => out.push(Recovery {
                autosave,
                project: info.project,
                lock,
                lock_path: path,
                own_dir,
            }),
            None => {
                drop(lock);
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    (out, crashed)
}

/// Is there an autosave, and is it newer than the saved project?
fn is_newer(autosave: &Path, project: Option<&Path>) -> bool {
    let time = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    time(autosave).is_some_and(|a| project.and_then(time).is_none_or(|p| p < a))
}

/// Locks and reads a session file whose owner is gone (`None` if it is still running).
fn take_stale(path: &Path) -> Option<(File, SessionInfo)> {
    if path.extension().and_then(|e| e.to_str()) != Some("lock") {
        return None;
    }
    let mut file = OpenOptions::new().read(true).write(true).open(path).ok()?;
    file.try_lock().ok()?;
    let mut text = Vec::new();
    let _ = file.read_to_end(&mut text);
    let text = String::from_utf8_lossy(&text);
    let info = text
        .lines()
        .rev()
        .find_map(|l| serde_json::from_str(l).ok());
    Some((file, info.unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("musiton-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Autosave of a project next to it, of an unsaved song in its folder.
    fn finder(project: Option<&Path>, unsaved: &Path) -> Option<PathBuf> {
        Some(project.map_or(unsaved.join("Untitled"), |p| p.with_extension("auto")))
    }

    /// A session that crashes (the OS drops the lock) with `text` as its unsaved song.
    fn crash(dir: &Path, project: Option<&Path>, text: &str) -> PathBuf {
        let id = new_id();
        let mut lock = SessionLock::acquire(dir, &id).unwrap();
        lock.set_project(project);
        let unsaved = unsaved_dir(dir, &id);
        std::fs::create_dir_all(&unsaved).unwrap();
        std::fs::write(unsaved.join("Untitled"), text).unwrap();
        unsaved
    }

    #[test]
    fn crashed_sessions_are_recovered_running_ones_are_not() {
        let dir = folder("session");
        // A running session (another window) is not offered, a clean exit leaves nothing.
        let id = new_id();
        let mut running = SessionLock::acquire(&dir, &id).unwrap();
        running.set_project(None);
        let own = unsaved_dir(&dir, &id);
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(own.join("Untitled"), "a").unwrap();
        let (r, crashed) = find_recoveries(&dir, &finder);
        assert!(r.is_empty() && !crashed);
        running.release();
        assert!(!own.exists());
        let (r, crashed) = find_recoveries(&dir, &finder);
        assert!(r.is_empty() && !crashed);

        // A project saved after the autosave needs no recovery.
        let project = dir.join("song.musiton");
        std::fs::write(dir.join("song.auto"), "old").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&project, "new").unwrap();
        crash(&dir, Some(&project), "");
        let (r, crashed) = find_recoveries(&dir, &finder);
        assert!(r.is_empty() && crashed);
        assert!(!find_recoveries(&dir, &finder).1, "told once only");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_windows_with_unsaved_songs_are_both_recovered() {
        let dir = folder("session-two");
        crash(&dir, None, "first");
        crash(&dir, None, "second");
        let (mut r, _) = find_recoveries(&dir, &finder);
        let mut songs: Vec<_> = r
            .iter()
            .map(|r| std::fs::read_to_string(&r.autosave).unwrap())
            .collect();
        songs.sort();
        assert_eq!(songs, ["first", "second"]);
        // Another window starting now does not offer them too.
        assert!(find_recoveries(&dir, &finder).0.is_empty());
        // One is settled; the other, without an answer, comes again at the next start.
        let first = r.remove(0);
        let settled = first.autosave.clone();
        first.settle();
        assert!(!settled.exists());
        let open = r.remove(0).autosave;
        let (r, _) = find_recoveries(&dir, &finder);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].autosave, open);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_half_written_line_leaves_the_project_before() {
        let dir = folder("session-torn");
        let project = dir.join("song.musiton");
        std::fs::write(dir.join("song.auto"), "x").unwrap();
        let id = new_id();
        let mut lock = SessionLock::acquire(&dir, &id).unwrap();
        lock.set_project(Some(&project));
        lock.file.write_all(b"\n{\"project\":\"/so").unwrap();
        drop(lock);
        let (r, _) = find_recoveries(&dir, &finder);
        assert_eq!(r[0].project, Some(project));
        drop(r);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_crash_of_an_older_version_is_recovered() {
        let dir = folder("session-old");
        std::fs::create_dir_all(sessions_dir(&dir)).unwrap();
        std::fs::create_dir_all(dir.join("autosave")).unwrap();
        std::fs::write(sessions_dir(&dir).join("123-0.lock"), r#"{"project":null}"#).unwrap();
        std::fs::write(dir.join("autosave/Untitled"), "x").unwrap();
        let (r, _) = find_recoveries(&dir, &finder);
        assert_eq!(r.len(), 1);
        drop(r);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
