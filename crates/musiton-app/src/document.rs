//! The open project: file path, undo history, dirty state, autosave.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use musiton_project::{Edit, EditError, Project, ProjectError, UndoStack, EXTENSION};

/// A project plus everything needed to edit and save it.
pub struct Document {
    /// The song.
    pub project: Project,
    /// Where it is saved; `None` until the first "Save As".
    pub path: Option<PathBuf>,
    undo: UndoStack,
    /// Changes that are not undoable (loop on/off, metronome) since the last save.
    settings_dirty: bool,
    last_autosave: Instant,
    autosaved: Option<Project>,
    /// Bumped on every project change (triggers engine graph rebuilds).
    pub revision: u64,
    /// Counts undo, redo and jumps in the history.
    pub history_moves: u64,
    /// What had to be repaired in the file when it was opened.
    pub repaired: Vec<String>,
    /// Tells this document from every other one opened since the program started.
    pub serial: u64,
}

/// Number of documents made so far.
static DOCUMENTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl Default for Document {
    fn default() -> Self {
        Self::new(Project::default(), None)
    }
}

impl Document {
    fn new(project: Project, path: Option<PathBuf>) -> Self {
        Self {
            autosaved: Some(project.clone()),
            project,
            path,
            undo: UndoStack::new(),
            settings_dirty: false,
            last_autosave: Instant::now(),
            revision: 0,
            history_moves: 0,
            repaired: Vec::new(),
            serial: DOCUMENTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        }
    }

    /// An unsaved song that starts as `project` (a template); it counts as unchanged
    /// until edited.
    pub fn untitled(project: Project) -> Self {
        Self::new(project, None)
    }

    /// An empty document that pretends to be saved at `path` (for path calculations).
    pub fn with_path(path: Option<PathBuf>) -> Self {
        Self::new(Project::default(), path)
    }

    /// Opens a project file. A repaired one counts as changed, and the file as it was is
    /// kept beside it.
    pub fn open(path: &Path) -> Result<Self, ProjectError> {
        let (project, mut repaired) = musiton_project::load_repaired(path)?;
        let mut doc = Self::new(project, Some(path.to_path_buf()));
        if !repaired.is_empty() {
            if let Err(e) = keep_copy(path) {
                repaired.push(format!("No copy of the old file could be made ({e})"));
            }
            doc.settings_dirty = true;
        }
        doc.repaired = repaired;
        Ok(doc)
    }

    /// Loads an autosave as the (unsaved) state of `project`.
    pub fn recover(autosave: &Path, project: Option<PathBuf>) -> Result<Self, ProjectError> {
        let mut doc = Self::new(musiton_project::load(autosave)?, project);
        doc.settings_dirty = true;
        Ok(doc)
    }

    /// Writes the current state to its autosave file right away (emergency save).
    pub fn save_emergency(&mut self, unsaved_dir: Option<&Path>) -> Option<PathBuf> {
        let path = self.autosave_path(unsaved_dir)?;
        std::fs::create_dir_all(path.parent()?).ok()?;
        musiton_project::write_file(&self.project, &path).ok()?;
        Some(path)
    }

    /// Song name for the title bar.
    pub fn name(&self) -> String {
        self.path
            .as_deref()
            .and_then(Path::file_stem)
            .map_or("Untitled".to_owned(), |s| s.to_string_lossy().into_owned())
    }

    /// `true` if there are unsaved changes.
    pub fn is_dirty(&self) -> bool {
        self.undo.is_dirty() || self.settings_dirty
    }

    /// Records a non-undoable change.
    pub fn settings_changed(&mut self) {
        self.settings_dirty = true;
    }

    /// Applies an undoable edit.
    pub fn perform(&mut self, edit: Edit, merge: bool) -> Result<(), EditError> {
        self.undo.perform(&mut self.project, edit, merge)?;
        self.revision += 1;
        Ok(())
    }

    /// The project folder (where `audio/` lives), once saved.
    pub fn dir(&self) -> Option<&Path> {
        self.path.as_deref().and_then(Path::parent)
    }

    /// Undo; returns the label of what was undone.
    pub fn undo(&mut self) -> Result<Option<&'static str>, EditError> {
        self.revision += 1;
        self.history_moves += 1;
        self.undo.undo(&mut self.project)
    }

    /// Redo; returns the label of what was redone.
    pub fn redo(&mut self) -> Result<Option<&'static str>, EditError> {
        self.revision += 1;
        self.history_moves += 1;
        self.undo.redo(&mut self.project)
    }

    /// Labels of the undo history: done steps (oldest first), then redoable ones.
    pub fn history(&self) -> (Vec<&'static str>, Vec<&'static str>) {
        self.undo.history()
    }

    /// Undoes or redoes until `steps` edits of the history are applied.
    pub fn jump_to(&mut self, steps: usize) -> Result<(), EditError> {
        self.revision += 1;
        self.history_moves += 1;
        self.undo.jump_to(&mut self.project, steps)
    }

    /// Label for the Undo menu entry.
    pub fn undo_label(&self) -> Option<&'static str> {
        self.undo.undo_label()
    }

    /// Label for the Redo menu entry.
    pub fn redo_label(&self) -> Option<&'static str> {
        self.undo.redo_label()
    }

    /// Saves to `path` (which becomes the document's path).
    pub fn save_to(&mut self, path: &Path) -> Result<(), ProjectError> {
        musiton_project::save(&self.project, path)?;
        self.path = Some(path.to_path_buf());
        self.undo.mark_saved();
        self.settings_dirty = false;
        Ok(())
    }

    /// Where the autosave copy goes: `<project folder>/autosave/<name>.musiton`, or for an
    /// untitled song this window's own folder `unsaved_dir`.
    pub fn autosave_path(&self, unsaved_dir: Option<&Path>) -> Option<PathBuf> {
        let file = format!("{}.{EXTENSION}", self.name());
        match &self.path {
            Some(p) => Some(p.parent()?.join("autosave").join(file)),
            None => Some(unsaved_dir?.join(file)),
        }
    }

    /// Writes the autosave copy if the interval passed and something changed.
    /// Returns the path written to.
    pub fn autosave_if_due(
        &mut self,
        unsaved_dir: Option<&Path>,
        interval: Duration,
    ) -> Option<Result<PathBuf, ProjectError>> {
        if interval.is_zero() || self.last_autosave.elapsed() < interval {
            return None;
        }
        self.last_autosave = Instant::now();
        if self.autosaved.as_ref() == Some(&self.project) {
            return None;
        }
        let path = self.autosave_path(unsaved_dir)?;
        let result = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .map_err(ProjectError::from)
            .and_then(|()| musiton_project::write_file(&self.project, &path));
        if result.is_ok() {
            self.autosaved = Some(self.project.clone());
        } else {
            // A full disk or a folder that is away for a moment: try again soon.
            let early = interval.saturating_sub(AUTOSAVE_AGAIN);
            self.last_autosave = Instant::now()
                .checked_sub(early)
                .unwrap_or(self.last_autosave);
        }
        Some(result.map(|()| path))
    }
}

/// A failed autosave is tried again after this time.
const AUTOSAVE_AGAIN: Duration = Duration::from_secs(30);

/// Copies the damaged song file `path` to `<name> (before repair).musiton`, unless a copy of
/// the same content is there already.
fn keep_copy(path: &Path) -> std::io::Result<()> {
    let old = std::fs::read(path)?;
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    for n in 1.. {
        let number = if n == 1 {
            String::new()
        } else {
            format!(" {n}")
        };
        let copy = path.with_file_name(format!("{stem} (before repair{number}).{EXTENSION}"));
        match std::fs::read(&copy) {
            Ok(there) if there == old => break,
            Ok(_) => {}
            Err(_) => return musiton_project::write_atomic(&copy, &old),
        }
    }
    Ok(())
}

/// Whether two files hold the same bytes.
fn same_file_content(a: &Path, b: &Path) -> std::io::Result<bool> {
    use std::io::{BufRead, BufReader};
    let (a, b) = (std::fs::File::open(a)?, std::fs::File::open(b)?);
    if a.metadata()?.len() != b.metadata()?.len() {
        return Ok(false);
    }
    let (mut a, mut b) = (BufReader::new(a), BufReader::new(b));
    loop {
        let (x, y) = (a.fill_buf()?, b.fill_buf()?);
        let n = x.len().min(y.len());
        if n == 0 {
            return Ok(x.len() == y.len());
        }
        if x[..n] != y[..n] {
            return Ok(false);
        }
        a.consume(n);
        b.consume(n);
    }
}

/// Copies the audio files the song uses from `old` to `new` after "Save as" into another
/// folder (SFZ instruments are referenced by absolute paths and stay where they are).
/// Files already there stay; paths outside the song folder are left alone.
pub fn copy_song_files(
    project: &musiton_project::Project,
    old: &Path,
    new: &Path,
) -> Result<(), String> {
    if old == new {
        return Ok(());
    }
    let mut errors = Vec::new();
    let mut copy = |rel: &str| {
        if !musiton_app::assets::inside_song(rel) {
            return;
        }
        let (from, to) = (old.join(rel), new.join(rel));
        if !from.exists() {
            return;
        }
        if to.exists() {
            if same_file_content(&from, &to).unwrap_or(false) {
                return;
            }
            errors.push(format!("{rel}: another file has this name there"));
            return;
        }
        // Under another name first, so that a copy cut short never counts as the file.
        let part = to.with_extension("part");
        let result = to
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::copy(&from, &part))
            .and_then(|_| std::fs::rename(&part, &to));
        if result.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        if let Err(e) = result {
            errors.push(format!("{rel}: {e}"));
        }
    };
    for a in &project.assets {
        copy(&a.file);
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_core::TempoMap;

    #[test]
    fn save_clears_dirty_and_sets_name() {
        let dir = std::env::temp_dir().join(format!("musiton-doc-{}", std::process::id()));
        let path = dir.join("Song").join("Song.musiton");
        let mut doc = Document::default();
        assert_eq!(doc.name(), "Untitled");
        doc.perform(Edit::SetTempo(TempoMap::constant(90.0)), false)
            .unwrap();
        doc.settings_changed();
        assert!(doc.is_dirty());
        doc.save_to(&path).unwrap();
        assert!(!doc.is_dirty());
        assert_eq!(doc.name(), "Song");
        assert_eq!(
            doc.autosave_path(None),
            Some(dir.join("Song").join("autosave").join("Song.musiton"))
        );
        let reopened = Document::open(&path).unwrap();
        assert_eq!(reopened.project, doc.project);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_song_is_repaired_and_the_old_file_kept() {
        let dir = std::env::temp_dir().join(format!("musiton-repair-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Song.musiton");
        let damaged = "(version: 1, next_id: 1, tracks: [(id: 5, name: \"A\"), (id: 5)])";
        std::fs::write(&path, damaged).unwrap();
        // Opened twice without saving: one copy.
        for _ in 0..2 {
            let doc = Document::open(&path).unwrap();
            assert!(doc.is_dirty() && !doc.repaired.is_empty());
            assert_ne!(doc.project.tracks[0].id, doc.project.tracks[1].id);
        }
        let copy = dir.join("Song (before repair).musiton");
        assert_eq!(std::fs::read_to_string(copy).unwrap(), damaged);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        let mut doc = Document::open(&path).unwrap();
        doc.save_to(&path).unwrap();
        let doc = Document::open(&path).unwrap();
        assert!(!doc.is_dirty() && doc.repaired.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_autosave_is_tried_again_soon() {
        let dir = std::env::temp_dir().join(format!("musiton-again-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // A file where the folder should be.
        let blocked = dir.join("blocked");
        std::fs::write(&blocked, b"x").unwrap();
        let mut doc = Document::default();
        doc.perform(Edit::SetTempo(TempoMap::constant(90.0)), false)
            .unwrap();
        let soon = Duration::from_millis(1);
        std::thread::sleep(soon * 5);
        assert!(doc.autosave_if_due(Some(&blocked), soon).unwrap().is_err());
        std::thread::sleep(soon * 5);
        assert!(doc.autosave_if_due(Some(&dir), soon).unwrap().is_ok());
        let revision = doc.revision;
        let nothing = Edit::RemoveMarker {
            id: musiton_core::ids::MarkerId(99),
            removed: None,
        };
        assert!(doc.perform(nothing, false).is_err());
        assert_eq!(doc.revision, revision);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn untitled_autosaves_to_the_windows_own_folder() {
        let doc = Document::default();
        assert_eq!(
            doc.autosave_path(Some(Path::new("/data/autosave/s1"))),
            Some(PathBuf::from("/data/autosave/s1/Untitled.musiton"))
        );
        assert_eq!(doc.autosave_path(None), None);
    }
}

#[cfg(test)]
mod copy_tests {
    use super::*;
    use musiton_core::ids::AssetId;

    #[test]
    fn save_as_takes_the_audio_along_and_stays_inside_the_song() {
        let base = std::env::temp_dir().join(format!("musiton-copy-{}", std::process::id()));
        let (old, new) = (base.join("A"), base.join("B"));
        std::fs::create_dir_all(old.join("audio")).unwrap();
        std::fs::write(old.join("audio/kick.wav"), b"RIFF").unwrap();
        std::fs::write(base.join("secret.txt"), b"x").unwrap();
        let mut p = musiton_project::Project::default();
        for (i, f) in ["audio/kick.wav", "../secret.txt", "/etc/passwd"]
            .iter()
            .enumerate()
        {
            p.assets.push(musiton_project::Asset {
                id: AssetId(i as u64),
                file: (*f).to_owned(),
            });
        }
        copy_song_files(&p, &old, &new).unwrap();
        // The same again is fine, another file of that name is not overwritten.
        copy_song_files(&p, &old, &new).unwrap();
        std::fs::write(new.join("audio/kick.wav"), b"riff").unwrap();
        let told = copy_song_files(&p, &old, &new).unwrap_err();
        assert!(told.contains("kick.wav"), "{told}");
        assert!(new.join("audio/kick.wav").exists());
        assert!(!new.join("secret.txt").exists());
        use musiton_app::assets::inside_song;
        assert!(inside_song("audio/a.wav"));
        assert!(!inside_song("../a.wav") && !inside_song("/a.wav") && !inside_song(""));
        let _ = std::fs::remove_dir_all(&base);
    }
}
