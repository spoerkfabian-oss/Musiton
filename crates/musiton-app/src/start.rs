//! Start window: recent songs, a new or template song, the demo.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use eframe::egui;

use crate::templates::TEMPLATES;

/// What the user picked in the start window.
pub enum StartAction {
    /// Open this song.
    Open(PathBuf),
    /// Ask for a song file to open.
    Browse,
    /// Start an empty song.
    New,
    /// Start from the template with this index.
    Template(usize),
    /// Open the demo song.
    Demo,
    /// Open the learning book.
    Book,
}

/// The start window shown when Musiton starts without a song.
#[derive(Default)]
pub struct StartWindow {
    /// Whether it is shown.
    pub open: bool,
}

impl StartWindow {
    /// Draws the window. `hide` is the "don't show at start" setting; returns the action
    /// picked (the window then closes) and whether `hide` changed.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        recent: &[PathBuf],
        hide: &mut bool,
    ) -> (Option<StartAction>, bool) {
        if !self.open {
            return (None, false);
        }
        let mut action = None;
        let mut changed = false;
        let mut open = true;
        egui::Window::new("Welcome to Musiton")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_width(560.0);
                ui.columns(2, |cols| {
                    let [left, right] = cols else {
                        return;
                    };
                    left.strong("Recent songs");
                    if recent.is_empty() {
                        left.weak("Songs you open or save appear here.");
                    }
                    for path in recent {
                        if let Some(a) = recent_entry(left, path) {
                            action = Some(a);
                        }
                    }
                    left.add_space(6.0);
                    if left.button("Open another song…").clicked() {
                        action = Some(StartAction::Browse);
                    }
                    right.strong("Start something new");
                    if right.button("Empty song").clicked() {
                        action = Some(StartAction::New);
                    }
                    if right.button("Demo song").clicked() {
                        action = Some(StartAction::Demo);
                    }
                    if right
                        .button("Learning book")
                        .on_hover_text("New to this? Start here (also in the Help menu)")
                        .clicked()
                    {
                        action = Some(StartAction::Book);
                    }
                    right.add_space(6.0);
                    right.weak("From a template:");
                    egui::ScrollArea::vertical()
                        .max_height(300.0)
                        .show(right, |ui| {
                            for group in crate::templates::GROUPS {
                                ui.weak(group);
                                for (i, t) in TEMPLATES.iter().enumerate() {
                                    if t.group == group
                                        && ui.button(t.name).on_hover_text(t.description).clicked()
                                    {
                                        action = Some(StartAction::Template(i));
                                    }
                                }
                            }
                        });
                });
                ui.separator();
                changed = ui.checkbox(hide, "Don't show this at start").changed();
            });
        if action.is_some() || !open {
            self.open = false;
        }
        (action, changed)
    }
}

/// One recent song: its name, folder and age; greyed out when the file is gone.
fn recent_entry(ui: &mut egui::Ui, path: &Path) -> Option<StartAction> {
    let name = path.file_stem().map_or_else(
        || path.display().to_string(),
        |s| s.to_string_lossy().into_owned(),
    );
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    let label = match modified {
        Some(t) => format!("{name}   ·   {}", age(t)),
        None => format!("{name}   ·   missing"),
    };
    let r = ui
        .add_enabled(modified.is_some(), egui::Button::new(label))
        .on_hover_text(path.display().to_string())
        .on_disabled_hover_text(format!("Not found: {}", path.display()));
    r.clicked().then(|| StartAction::Open(path.to_path_buf()))
}

/// "today", "yesterday", "3 days ago" … for a file time.
fn age(t: SystemTime) -> String {
    let days = SystemTime::now()
        .duration_since(t)
        .map_or(0, |d| d.as_secs() / 86_400);
    match days {
        0 => "today".into(),
        1 => "yesterday".into(),
        d if d < 60 => format!("{d} days ago"),
        d => format!("{} months ago", d / 30),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn ages_read_naturally() {
        let now = SystemTime::now();
        assert_eq!(age(now), "today");
        assert_eq!(age(now - Duration::from_secs(86_400 + 60)), "yesterday");
        assert_eq!(
            age(now - Duration::from_secs(5 * 86_400 + 60)),
            "5 days ago"
        );
        assert_eq!(age(now - Duration::from_secs(90 * 86_400)), "3 months ago");
    }
}
