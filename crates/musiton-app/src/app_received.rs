//! Sounds other apps sent: they appear in the browser, and a card offers to place them.

use super::*;

/// Starts to watch the folder the other apps send to.
pub(crate) fn inbox(ctx: &egui::Context) -> Option<received::Inbox> {
    let own = received::own_dir(&Settings::data_dir()?);
    let ctx = ctx.clone();
    let wake = move || ctx.request_repaint();
    received::Inbox::watch(received::shared_dir()?, own, wake)
        .inspect_err(|e| tracing::warn!("cannot watch for received sounds: {e}"))
        .ok()
}

impl App {
    /// Shows what came since the last call. Nothing is played or placed by itself.
    pub(crate) fn take_received(&mut self) {
        let found = self.inbox.as_ref().map(received::Inbox::take);
        for r in found.unwrap_or_default() {
            match r {
                received::Received::Sound(file) => {
                    self.browser.show_received(&mut self.samples);
                    self.win.notices.offer_received(file);
                }
                received::Received::Unreadable(file) => {
                    let name = file.file_name().unwrap_or_default().to_string_lossy();
                    let text = format!("Another app sent a file Musiton cannot read: {name}");
                    self.win.notices.error(text);
                }
            }
        }
    }

    /// Puts received sounds onto new tracks at the playhead.
    pub(crate) fn place_received(&mut self, files: Vec<PathBuf>) {
        let at = self.import_place();
        self.import(files, None, at);
    }

    /// Where a sound added without the mouse goes: the playhead, on the grid.
    pub(crate) fn import_place(&self) -> musiton_core::Tick {
        let at = self.playhead().0.unwrap_or(0.0);
        self.arrange.snap.floor(at, &self.doc.project.meter())
    }
}
