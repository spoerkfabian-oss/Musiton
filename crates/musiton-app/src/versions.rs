//! Song versions: named snapshots of a song in `<project folder>/versions/`, listed and
//! restored from File → Versions…. A version is a copy of the song file only; the audio
//! files in `audio/` are shared (they are never changed after import).

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use eframe::egui;
use musiton_project::{Project, ProjectError, EXTENSION};

/// A saved version.
#[derive(Debug, Clone, PartialEq)]
pub struct Version {
    /// Its number (1 = the first one saved).
    pub number: u32,
    /// The name given when saving.
    pub name: String,
    /// The file.
    pub path: PathBuf,
    /// When it was saved.
    pub saved: Option<SystemTime>,
}

/// The versions folder of the song saved at `song`.
pub fn dir(song: &Path) -> Option<PathBuf> {
    Some(song.parent()?.join("versions"))
}

/// The versions of the song saved at `song`, newest first.
pub fn list(song: &Path) -> Vec<Version> {
    let Some(dir) = dir(song) else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<Version> = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if path.extension()? != EXTENSION {
                return None;
            }
            let stem = path.file_stem()?.to_string_lossy().into_owned();
            let (number, name) = stem.split_once(' ')?;
            Some(Version {
                number: number.parse().ok()?,
                name: name.to_owned(),
                saved: e.metadata().and_then(|m| m.modified()).ok(),
                path,
            })
        })
        .collect();
    out.sort_by_key(|v| std::cmp::Reverse(v.number));
    out
}

/// Saves `project` as a new version named `name` of the song saved at `song`.
pub fn save(project: &Project, song: &Path, name: &str) -> Result<PathBuf, ProjectError> {
    let dir = dir(song)
        .ok_or_else(|| ProjectError::Io(std::io::Error::other("the song has no folder yet")))?;
    std::fs::create_dir_all(&dir)?;
    let number = list(song).first().map_or(1, |v| v.number + 1);
    let clean: String = name
        .trim()
        .chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) { '-' } else { c })
        .collect();
    let clean = if clean.is_empty() {
        "Version".to_owned()
    } else {
        clean
    };
    let path = dir.join(format!("{number:03} {clean}.{EXTENSION}"));
    musiton_project::write_file(project, &path)?;
    Ok(path)
}

/// "5 minutes ago" for a time in the past.
pub fn ago(t: SystemTime, now: SystemTime) -> String {
    let secs = now.duration_since(t).map_or(0, |d| d.as_secs());
    let (n, unit) = match secs {
        0..=59 => return "just now".to_owned(),
        60..=3_599 => (secs / 60, "minute"),
        3_600..=86_399 => (secs / 3_600, "hour"),
        _ => (secs / 86_400, "day"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

/// What the dialog asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum VersionAction {
    /// Save the current song as a version with this name.
    Save(String),
    /// Replace the song with this version (undoable).
    Restore(PathBuf),
}

/// The Versions window.
#[derive(Debug, Default)]
pub struct VersionsDialog {
    /// Whether the window is shown.
    pub open: bool,
    name: String,
}

impl VersionsDialog {
    /// Shows the window for the song saved at `song` (`None` = not saved yet).
    pub fn show(&mut self, ctx: &egui::Context, song: Option<&Path>) -> Option<VersionAction> {
        if !self.open {
            return None;
        }
        let mut action = None;
        let mut open = true;
        egui::Window::new("Song versions")
            .open(&mut open)
            .default_size([380.0, 320.0])
            .show(ctx, |ui| {
                let Some(song) = song else {
                    ui.label("Save the song first: versions are kept next to the song file.");
                    return;
                };
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.name)
                            .hint_text("Name, e.g. Before mixing")
                            .desired_width(220.0),
                    );
                    if ui
                        .button("Save version")
                        .on_hover_text("Keeps the song as it is now; you can go back to it later")
                        .clicked()
                    {
                        action = Some(VersionAction::Save(std::mem::take(&mut self.name)));
                    }
                });
                ui.separator();
                let versions = list(song);
                if versions.is_empty() {
                    ui.weak("No versions yet.");
                }
                let now = SystemTime::now();
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for v in versions {
                        ui.horizontal(|ui| {
                            if ui
                                .button("Restore")
                                .on_hover_text(
                                    "Replace the song with this version (Undo brings it back)",
                                )
                                .clicked()
                            {
                                action = Some(VersionAction::Restore(v.path.clone()));
                            }
                            ui.label(format!("{}. {}", v.number, v.name));
                            if let Some(t) = v.saved {
                                ui.weak(ago(t, now));
                            }
                        });
                    }
                });
            });
        self.open = open;
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn versions_are_numbered_and_listed_newest_first() {
        let dir = std::env::temp_dir().join(format!("musiton-versions-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let song = dir.join(format!("Song.{EXTENSION}"));
        let mut p = Project::default();
        save(&p, &song, "First idea").unwrap();
        p.tempo = musiton_core::TempoMap::constant(90.0);
        save(&p, &song, "Slower: 90/BPM").unwrap();
        let v = list(&song);
        assert_eq!(
            v.iter()
                .map(|v| (v.number, v.name.as_str()))
                .collect::<Vec<_>>(),
            [(2, "Slower- 90-BPM"), (1, "First idea")]
        );
        let back = musiton_project::load(&v[0].path).unwrap();
        assert_eq!(back.tempo.bpm_at(0.0), 90.0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn ages_read_naturally() {
        let now = SystemTime::now();
        assert_eq!(ago(now, now), "just now");
        assert_eq!(ago(now - Duration::from_secs(60), now), "1 minute ago");
        assert_eq!(ago(now - Duration::from_secs(7_300), now), "2 hours ago");
        assert_eq!(
            ago(now - Duration::from_secs(3 * 86_400), now),
            "3 days ago"
        );
    }
}
