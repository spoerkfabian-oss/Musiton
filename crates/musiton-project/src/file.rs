//! Project files: `MySong/MySong.musiton` (RON text) plus `audio/`, `peaks/`, `plugins/`
//! and `autosave/` folders next to it.

use std::path::{Path, PathBuf};

use crate::Project;

/// File format version written by this build.
pub const CURRENT_VERSION: u32 = 1;
/// Project file extension (without dot).
pub const EXTENSION: &str = "musiton";
/// Sub-folders created next to the project file.
const SUBFOLDERS: [&str; 4] = ["audio", "peaks", "plugins", "autosave"];

/// Largest project file that is read (big songs have a few megabytes; audio is not inside).
const MAX_FILE: u64 = 512 * 1024 * 1024;

/// Errors when loading or saving a project.
#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    /// File system error.
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// The file is not a valid project.
    #[error("the project file is damaged: {0}")]
    Parse(String),
    /// Written by a newer Musiton.
    #[error("this project was made with a newer Musiton (format {0}); please update")]
    TooNew(u32),
    /// Larger than any song.
    #[error("the file is too large for a song")]
    TooLarge,
}

/// Where Save As should put a project the user called `chosen` (e.g. `C:\Music\MySong.musiton`):
/// a folder named after the song is created unless the chosen folder already has that name.
pub fn project_dir_for(chosen: &Path) -> PathBuf {
    let stem = chosen
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Untitled".to_owned());
    let parent = chosen.parent().unwrap_or(Path::new("."));
    let file = format!("{stem}.{EXTENSION}");
    if parent
        .file_name()
        .is_some_and(|n| n.to_string_lossy() == stem)
    {
        parent.join(file)
    } else {
        parent.join(&stem).join(file)
    }
}

/// Saves `project` to `path` and creates the project sub-folders next to it.
pub fn save(project: &Project, path: &Path) -> Result<(), ProjectError> {
    let dir = path.parent().unwrap_or(Path::new("."));
    for sub in SUBFOLDERS {
        std::fs::create_dir_all(dir.join(sub))?;
    }
    write_file(project, path)
}

/// Removes temp files of [`write_atomic`] for `path` that a crash or power cut left behind:
/// older than a day, so never one another Musiton is writing right now.
fn remove_leftovers(path: &Path) {
    const OLD: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return;
    };
    let prefix = format!("{}.", name.to_string_lossy());
    let is_temp = |file: &str| {
        let id = file
            .strip_prefix(&prefix)
            .and_then(|f| f.strip_suffix(".tmp"));
        let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        id.and_then(|id| id.split_once('-'))
            .is_some_and(|(process, n)| number(process) && number(n))
    };
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if !is_temp(&entry.file_name().to_string_lossy()) {
            continue;
        }
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|age| age > OLD));
        if old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Writes only the project file, atomically (temp file + rename). Used for autosave.
pub fn write_file(project: &Project, path: &Path) -> Result<(), ProjectError> {
    let text = ron::ser::to_string_pretty(project, ron::ser::PrettyConfig::default())
        .map_err(|e| ProjectError::Parse(e.to_string()))?;
    write_atomic(path, text.as_bytes())?;
    Ok(())
}

/// Writes `bytes` to `path` so that a crash or power cut leaves either the old or the new
/// file, never a half-written one: a temp file next to it, flushed to disk, then renamed.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    // A name of its own for every write: two at once (autosave, a second Musiton) must not
    // write into the same temp file.
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    let (process, n) = (std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    name.push(format!(".{process}-{n}.tmp"));
    let tmp = path.with_file_name(name);
    // Left over from an earlier run with the same number; never written through a link.
    let _ = std::fs::remove_file(&tmp);
    let written = std::fs::File::create_new(&tmp)
        .and_then(|mut f| {
            f.write_all(bytes)?;
            f.sync_all()
        })
        .and_then(|()| std::fs::rename(&tmp, path));
    // The new name itself must survive a power cut, too (Windows writes it on its own).
    #[cfg(unix)]
    if let Some(Ok(dir)) = path.parent().map(std::fs::File::open) {
        let _ = dir.sync_all();
    }
    match written {
        Ok(()) => remove_leftovers(path),
        Err(_) => {
            let _ = std::fs::remove_file(&tmp);
        }
    }
    written
}

/// Reads a project, upgrading older formats via [`migrate`]. Damage that can be repaired is.
pub fn load(path: &Path) -> Result<Project, ProjectError> {
    load_repaired(path).map(|(project, _)| project)
}

/// Like [`load`], and says what had to be repaired: a line for each kind of damage.
pub fn load_repaired(path: &Path) -> Result<(Project, Vec<String>), ProjectError> {
    if std::fs::metadata(path)?.len() > MAX_FILE {
        return Err(ProjectError::TooLarge);
    }
    let text = musiton_core::files::read_text(path, MAX_FILE)?;
    let header: Header = ron::from_str(&text).map_err(|e| ProjectError::Parse(e.to_string()))?;
    if header.version > CURRENT_VERSION {
        return Err(ProjectError::TooNew(header.version));
    }
    let text = migrate(text, header.version)?;
    let mut project: Project =
        ron::from_str(&text).map_err(|e| ProjectError::Parse(e.to_string()))?;
    project.version = CURRENT_VERSION;
    let repaired = crate::repair::repair(&mut project);
    crate::links::repair(&mut project);
    Ok((project, repaired))
}

/// Just the version field of a project file (other fields are ignored).
#[derive(serde::Deserialize)]
#[serde(rename = "Project")]
struct Header {
    #[serde(default = "first_version")]
    version: u32,
}

fn first_version() -> u32 {
    1
}

/// Upgrades the text of a project written with format `from` to [`CURRENT_VERSION`].
/// Each format change adds one step here that converts version N to N + 1
/// (typically: parse into the old structs, convert, write again). There is no step yet:
/// version 1 is the first format.
pub fn migrate(text: String, from: u32) -> Result<String, ProjectError> {
    let mut version = from.max(1);
    while version < CURRENT_VERSION {
        version += 1;
    }
    Ok(text)
}
