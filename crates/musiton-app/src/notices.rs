//! Notice cards: short messages in the lower right corner, with an optional button,
//! instead of a dialog to click away. Information fades after a few seconds; errors stay
//! until closed.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use eframe::egui;
use musiton_core::ids::{AssetId, ClipId, DeviceId};

/// How long an information card stays.
const SHOWN: Duration = Duration::from_secs(7);
/// The same with a button: time to decide.
const SHOWN_WITH_BUTTON: Duration = Duration::from_secs(20);
/// Most cards on screen; older ones make room.
const MAX_CARDS: usize = 4;

/// What a card's button does.
#[derive(Debug, Clone, PartialEq)]
pub enum NoticeAction {
    /// Show this file (or folder) in the system's file manager.
    ShowInFolder(PathBuf),
    /// Make clips follow the song tempo.
    WarpClips {
        /// The song the clips are in (`Document::serial`).
        song: u64,
        /// The clips with the tempo of their files.
        clips: Vec<(ClipId, f64)>,
    },
    /// Put these received sounds onto new tracks.
    PlaceSounds(Vec<PathBuf>),
    /// Set the root key of a sampler.
    SetRootKey {
        /// The song the sampler is in (`Document::serial`).
        song: u64,
        /// The sampler.
        device: DeviceId,
        /// The sample it must still have.
        asset: AssetId,
        /// The MIDI key.
        key: u8,
    },
}

/// One card.
#[derive(Debug, Clone)]
struct Card {
    text: String,
    error: bool,
    button: Option<(String, NoticeAction)>,
    since: Instant,
}

impl Card {
    /// How long it stays, `times` the usual time.
    fn shown(&self, times: f32) -> Duration {
        let usual = match self.button {
            Some(_) => SHOWN_WITH_BUTTON,
            None => SHOWN,
        };
        usual.mul_f32(if times.is_finite() {
            times.clamp(0.5, 10.0)
        } else {
            1.0
        })
    }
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

    /// Offers to make an imported loop follow the song tempo. Several loops dropped at once
    /// share one card.
    pub fn offer_warp(&mut self, song: u64, clip: ClipId, bpm: f64, text: String) {
        let open = self.cards.iter_mut().find_map(|c| match &mut c.button {
            Some((label, NoticeAction::WarpClips { song: s, clips })) if *s == song => {
                Some((&mut c.text, &mut c.since, label, clips))
            }
            _ => None,
        });
        if let Some((shown, since, label, clips)) = open {
            clips.push((clip, bpm));
            *shown = format!("{} loops have another tempo than the song.", clips.len());
            *label = "Warp all to tempo".into();
            *since = Instant::now();
            return;
        }
        let clips = vec![(clip, bpm)];
        self.info(
            text,
            Some(("Warp to tempo", NoticeAction::WarpClips { song, clips })),
        );
    }

    /// Offers to place a sound another app sent. Several share one card.
    pub fn offer_received(&mut self, file: PathBuf) {
        let open = self.cards.iter_mut().find_map(|c| match &mut c.button {
            Some((label, NoticeAction::PlaceSounds(files))) => {
                Some((&mut c.text, &mut c.since, label, files))
            }
            _ => None,
        });
        if let Some((shown, since, label, files)) = open {
            files.push(file);
            *shown = format!("{} sounds received.", files.len());
            *label = "Put on new tracks".into();
            *since = Instant::now();
            return;
        }
        let name = file.file_stem().unwrap_or_default().to_string_lossy();
        self.info(
            format!("Received: {name}"),
            Some(("Put on a new track", NoticeAction::PlaceSounds(vec![file]))),
        );
    }

    /// Shows an error card that stays until closed.
    pub fn error(&mut self, text: impl Into<String>) {
        self.push(text.into(), true, None);
    }

    fn push(&mut self, text: String, error: bool, button: Option<(&str, NoticeAction)>) {
        if self.cards.len() >= MAX_CARDS {
            // Errors are to be read: they go last.
            let oldest = self.cards.iter().position(|c| !c.error).unwrap_or(0);
            self.cards.remove(oldest);
        }
        self.cards.push(Card {
            text,
            error,
            button: button.map(|(l, a)| (l.to_owned(), a)),
            since: Instant::now(),
        });
    }

    /// Draws the cards, which stay `times` the usual time; returns the action of a clicked
    /// button.
    pub fn show(&mut self, ctx: &egui::Context, times: f32) -> Option<NoticeAction> {
        let now = Instant::now();
        self.cards
            .retain(|c| c.error || now.duration_since(c.since) < c.shown(times));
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
    if cfg!(target_os = "windows") {
        if path.is_file() {
            let select = format!("/select,{}", path.display());
            return start(Command::new("explorer").arg(select));
        }
    } else if cfg!(target_os = "macos") {
        if path.is_file() {
            return start(Command::new("open").arg("-R").arg(path));
        }
    } else if path.is_file() {
        return open_file(path.parent().unwrap_or(path));
    }
    open_file(path)
}

/// Opens `path` with the program the system has for it.
pub fn open_file(path: &Path) -> std::io::Result<()> {
    let opener = if cfg!(target_os = "windows") {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    start(Command::new(opener).arg(path))
}

fn start(command: &mut Command) -> std::io::Result<()> {
    command.spawn().map(|_| ())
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
        for i in 6..12 {
            n.info(format!("card {i}"), None);
        }
        assert!(n.cards.iter().any(|c| c.error), "an unread error made room");
    }

    #[test]
    fn loops_dropped_together_share_a_card() {
        let mut n = Notices::default();
        for i in 0..6 {
            n.offer_warp(1, ClipId(i), 140.0, format!("loop {i}"));
        }
        n.offer_warp(2, ClipId(9), 90.0, "another song".into());
        assert_eq!(n.cards.len(), 2);
        let Some((_, NoticeAction::WarpClips { song, clips })) = &n.cards[0].button else {
            panic!("no offer");
        };
        assert_eq!((*song, clips.len()), (1, 6));
    }
}
