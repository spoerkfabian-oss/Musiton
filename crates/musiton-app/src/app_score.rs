//! Sheet music: the "Score" tab, printing and saving it.

use super::*;
use musiton_app::{musicxml, score_pdf};
use musiton_core::ids::TrackId;
use musiton_project::score::{Score, ScoreOptions};
use musiton_ui::score_view::{ScoreAction, ScoreInput};

impl App {
    /// The "Score" tab.
    pub(crate) fn score_panel(&mut self, ui: &mut egui::Ui) -> Vec<UiAction> {
        let (playhead, playing) = self.playhead();
        if playing {
            ui.ctx().request_repaint_after(Duration::from_millis(30));
        }
        let track = self
            .arrange
            .selected
            .or_else(|| self.piano_roll.clip.map(|(t, _)| t));
        let input = ScoreInput {
            track,
            song: self.doc.serial,
            revision: self.doc.revision,
            playhead,
            playing,
        };
        let mut out = Vec::new();
        for action in self.score.ui(ui, &self.doc.project, &input) {
            let done = match (action, track) {
                (ScoreAction::Locate(tick), _) => {
                    out.push(UiAction::Locate(tick));
                    Ok(())
                }
                (ScoreAction::Print, Some(t)) => self.print_score(t),
                (ScoreAction::SavePdf, Some(t)) => self.save_score(t, "PDF", "pdf"),
                (ScoreAction::SaveMusicXml, Some(t)) => self.save_score(t, "MusicXML", "musicxml"),
                (_, None) => Ok(()),
            };
            if let Err(e) = done {
                self.error = Some(e);
            }
        }
        out
    }

    /// Opens the score in the system's program for PDF files.
    fn print_score(&self, track: TrackId) -> Result<(), String> {
        let options = self.score.options(track);
        // An open viewer may still hold the file of the last time.
        let mut result = Err(String::new());
        for i in 1..=20 {
            let path = std::env::temp_dir().join(format!("Musiton-score-{i}.pdf"));
            // The temp folder is shared: always a new file, never one someone placed there.
            let _ = std::fs::remove_file(&path);
            result = std::fs::File::create_new(&path)
                .map_err(|e| format!("Could not write {}: {e}", path.display()))
                .and_then(|_| {
                    write_score(&self.doc.project, track, &self.doc.name(), &options, &path)
                });
            if result.is_ok() {
                return notices::open_file(&path)
                    .map_err(|e| format!("No program for PDF files could be started: {e}"));
            }
        }
        result
    }

    fn save_score(&mut self, track: TrackId, kind: &str, ending: &str) -> Result<(), String> {
        let part = self.doc.project.track(track).map_or("", |t| &t.name);
        let name = format!("{} - {part}.{ending}", self.doc.name());
        let name = name.replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "_");
        let path = rfd::FileDialog::new()
            .set_title("Save sheet music")
            .add_filter(kind, &[ending])
            .set_file_name(name)
            .save_file();
        let Some(mut path) = path else { return Ok(()) };
        if path.extension().is_none() {
            path.set_extension(ending);
        }
        let options = self.score.options(track);
        write_score(&self.doc.project, track, &self.doc.name(), &options, &path)?;
        self.set_status(format!("Saved {}", path.display()));
        Ok(())
    }

    /// [`remote::Command::ExportScore`].
    pub(crate) fn remote_score(
        &self,
        track: &ai::TrackRef,
        path: &Path,
        options: &ScoreOptions,
        overwrite: bool,
    ) -> Result<(), String> {
        let track = ai::find_track(&self.doc.project, track)?;
        if !path.is_absolute() {
            return Err("the path must be absolute".into());
        }
        if path.exists() && !overwrite {
            return Err(format!(
                "{} already exists; pass overwrite: true to replace it",
                path.display()
            ));
        }
        write_score(&self.doc.project, track, &self.doc.name(), options, path)
    }
}

/// Writes the notes of `track` as `.pdf`, `.musicxml` or `.xml`.
fn write_score(
    project: &musiton_project::Project,
    track: TrackId,
    title: &str,
    options: &ScoreOptions,
    path: &Path,
) -> Result<(), String> {
    let ending = path.extension().unwrap_or_default().to_ascii_lowercase();
    let score =
        Score::of(project, track, options).ok_or("The track has no notes to write as a score.")?;
    let bytes = match ending.to_str() {
        Some("pdf") => score_pdf::pdf(&score, title).map_err(|e| e.to_string())?,
        Some("musicxml" | "xml") => musicxml::musicxml(&score, title).into_bytes(),
        _ => return Err("the path must end in .pdf or .musicxml".into()),
    };
    std::fs::write(path, bytes).map_err(|e| format!("Could not write {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ending_says_what_is_written() {
        let p = (musiton_app::templates::TEMPLATES[2].build)();
        let track = p.tracks.iter().find(|t| t.is_drums()).unwrap().id;
        let dir = std::env::temp_dir().join(format!("musiton-score-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let options = ScoreOptions::default();
        for (name, start) in [
            ("a.PDF", "%PDF"),
            ("a.musicxml", "<?xml"),
            ("a.xml", "<?xml"),
        ] {
            let path = dir.join(name);
            write_score(&p, track, "Song", &options, &path).unwrap();
            assert!(std::fs::read(&path).unwrap().starts_with(start.as_bytes()));
        }
        assert!(write_score(&p, track, "Song", &options, &dir.join("a.txt")).is_err());
        let master = write_score(&p, TrackId(u64::MAX), "Song", &options, &dir.join("b.pdf"));
        assert!(master.is_err() && !dir.join("b.pdf").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
