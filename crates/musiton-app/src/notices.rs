//! Notice cards: short messages in the lower right corner, with an optional button,
//! instead of a dialog to click away. Information fades after a few seconds; errors stay
//! until closed.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui;

/// How long an information card stays.
const SHOWN: Duration = Duration::from_secs(7);
/// Most cards on screen; older ones make room.
const MAX_CARDS: usize = 4;

/// What a card's button does.
#[derive(Debug, Clone, PartialEq)]
pub enum NoticeAction {
    /// Show this file (or folder) in the system's file manager.
    ShowInFolder(PathBuf),
}

/// One card.
#[derive(Debug, Clone)]
struct Card {
    text: String,
    error: bool,
    button: Option<(String, NoticeAction)>,
    since: Instant,
}

/// The cards on screen.
#[derive(Default)]
pub struct Notices {
    cards: Vec<Card>,
}

impl Notices {
    /// Shows an information card that fades by itself.
    pub fn info(&mut self, text: impl Into<String>, button: Option<(&str, NoticeAction)>) {
        self.push(text.into(), false, button);
    }

    /// Shows an error card that stays until closed.
    pub fn error(&mut self, text: impl Into<String>) {
        self.push(text.into(), true, None);
    }

    fn push(&mut self, text: String, error: bool, button: Option<(&str, NoticeAction)>) {
        if self.cards.len() >= MAX_CARDS {
            self.cards.remove(0);
        }
        self.cards.push(Card {
            text,
            error,
            button: button.map(|(l, a)| (l.to_owned(), a)),
            since: Instant::now(),
        });
    }

    /// Draws the cards; returns the action of a clicked button.
    pub fn show(&mut self, ctx: &egui::Context) -> Option<NoticeAction> {
        let now = Instant::now();
        self.cards
            .retain(|c| c.error || now.duration_since(c.since) < SHOWN);
        if self.cards.is_empty() {
            return None;
        }
        ctx.request_repaint_after(Duration::from_millis(250));
        let mut action = None;
        let mut close = None;
        egui::Area::new(egui::Id::unique("notices"))
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-12.0, -36.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                for (i, card) in self.cards.iter().enumerate().rev() {
                    let frame = egui::Frame::popup(ui.style()).inner_margin(10.0);
                    frame.show(ui, |ui| {
                        ui.set_max_width(320.0);
                        ui.horizontal(|ui| {
                            if card.error {
                                ui.colored_label(ui.visuals().error_fg_color, &card.text);
                            } else {
                                ui.label(&card.text);
                            }
                            if ui.small_button("×").on_hover_text("Close").clicked() {
                                close = Some(i);
                            }
                        });
                        if let Some((label, a)) = &card.button {
                            if ui.button(label).clicked() {
                                action = Some(a.clone());
                                close = Some(i);
                            }
                        }
                    });
                    ui.add_space(6.0);
                }
            });
        if let Some(i) = close {
            self.cards.remove(i);
        }
        action
    }
}

/// Shows `path` in the system's file manager (the file selected where the system can).
pub fn show_in_folder(path: &Path) -> std::io::Result<()> {
    let mut cmd;
    if cfg!(target_os = "windows") {
        cmd = std::process::Command::new("explorer");
        if path.is_file() {
            cmd.arg(format!("/select,{}", path.display()));
        } else {
            cmd.arg(path);
        }
    } else if cfg!(target_os = "macos") {
        cmd = std::process::Command::new("open");
        if path.is_file() {
            cmd.arg("-R");
        }
        cmd.arg(path);
    } else {
        cmd = std::process::Command::new("xdg-open");
        cmd.arg(if path.is_file() {
            path.parent().unwrap_or(path)
        } else {
            path
        });
    }
    cmd.spawn().map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_cards_make_room() {
        let mut n = Notices::default();
        for i in 0..6 {
            n.info(format!("card {i}"), None);
        }
        n.error("broken");
        assert_eq!(n.cards.len(), MAX_CARDS);
        assert_eq!(n.cards.last().map(|c| c.error), Some(true));
        assert_eq!(n.cards.first().map(|c| c.text.as_str()), Some("card 3"));
    }
}
