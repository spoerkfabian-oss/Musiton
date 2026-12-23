//! The song's key: a small popup to choose it, used by the transport bar and by the flags
//! in the ruler, and the flags themselves.

use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Ui};
use musiton_core::scale::{KeyMark, SongKeys, KEY_NAMES, SCALES};
use musiton_core::Tick;

/// Height of a flag in the ruler.
const FLAG_HEIGHT: f32 = 12.0;

/// The popup being open or not.
#[derive(Debug, Default)]
pub struct KeyPopup {
    editing: Option<Editing>,
}

#[derive(Debug)]
struct Editing {
    mark: KeyMark,
    /// The mark is in the song already.
    exists: bool,
    at: Pos2,
    /// Opened in this frame: the click that opened it does not close it.
    fresh: bool,
}

/// What a button of the popup does.
enum Choice {
    Apply,
    Remove,
    Cancel,
}

impl KeyPopup {
    /// Opens it at screen position `at` for the key mark at `tick`: the one there, or a new
    /// one that starts as the key the song has there.
    pub fn open(&mut self, keys: &SongKeys, tick: Tick, at: Pos2) {
        // The first key of a song always starts it.
        let tick = if keys.is_empty() { Tick(0) } else { tick };
        let here = keys.mark_at(tick).copied();
        self.editing = Some(Editing {
            exists: here.is_some_and(|m| m.tick == tick),
            mark: KeyMark {
                tick,
                ..here.unwrap_or(KeyMark {
                    tick,
                    root: 0,
                    scale: 0,
                })
            },
            at,
            fresh: true,
        });
    }

    /// Draws the popup; returns the song's new keys when the user applied something.
    pub fn show(&mut self, ui: &Ui, keys: &SongKeys) -> Option<SongKeys> {
        let e = self.editing.as_mut()?;
        let mut done = None;
        let area = egui::Area::new(ui.scope_id().with("key_popup"))
            .fixed_pos(e.at + egui::vec2(0.0, 6.0))
            .order(egui::Order::Foreground)
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_max_width(300.0);
                    ui.horizontal_wrapped(|ui| {
                        for (pc, name) in KEY_NAMES.iter().enumerate() {
                            ui.selectable_value(&mut e.mark.root, pc as u8, *name);
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        for (i, kind) in SCALES.iter().enumerate() {
                            ui.selectable_value(&mut e.mark.scale, i as u8, kind.name);
                        }
                    });
                    ui.horizontal(|ui| {
                        if ui.button("OK").clicked() {
                            done = Some(Choice::Apply);
                        }
                        if e.exists {
                            let tip = "Without it the key before goes on";
                            if ui.button("Remove").on_hover_text(tip).clicked() {
                                done = Some(Choice::Remove);
                            }
                        }
                        if ui.button("Cancel").clicked() {
                            done = Some(Choice::Cancel);
                        }
                        ui.strong(e.mark.scale().map_or(String::new(), |s| s.name()));
                    });
                });
            });
        let fresh = std::mem::take(&mut e.fresh);
        let outside = !fresh && area.response.clicked_elsewhere();
        if done.is_none() && (outside || ui.input(|i| i.key_pressed(egui::Key::Escape))) {
            done = Some(Choice::Cancel);
        }
        let choice = done?;
        let mark = self.editing.take()?.mark;
        let new = match choice {
            Choice::Apply => keys.with(mark),
            Choice::Remove => keys.without(mark.tick),
            Choice::Cancel => return None,
        };
        (new != *keys).then_some(new)
    }
}

/// Short name for a flag: "Am", "C", "D Dorian".
pub fn short_name(mark: &KeyMark) -> String {
    let Some(scale) = mark.scale() else {
        return "?".into();
    };
    let root = KEY_NAMES[usize::from(scale.root % 12)];
    match scale.kind.name {
        "Major" => root.to_owned(),
        "Minor" => format!("{root}m"),
        _ => scale.name(),
    }
}

/// Draws the flags of `keys` at the bottom of the ruler `rect` (`x_of` = screen position of a
/// tick, `shift` = room to leave after it); returns the mark that was clicked and where.
pub fn flags(
    ui: &Ui,
    keys: &SongKeys,
    rect: Rect,
    x_of: impl Fn(Tick) -> f32,
    shift: impl Fn(Tick) -> f32,
) -> Option<(Tick, Pos2)> {
    let painter = ui.painter_at(rect);
    let mut clicked = None;
    for m in keys.marks() {
        let x = x_of(m.tick) + shift(m.tick);
        let text = Color32::from_rgb(20, 24, 36);
        let name = painter.layout_no_wrap(short_name(m), FontId::proportional(10.0), text);
        let size = egui::vec2(name.size().x + 6.0, FLAG_HEIGHT);
        let flag = Rect::from_min_size(Pos2::new(x, rect.bottom() - FLAG_HEIGHT), size);
        if !rect.x_range().contains(x) && !rect.x_range().contains(flag.right()) {
            continue;
        }
        let id = ui.scope_id().with(("key_flag", m.tick.0));
        let r = ui.interact(flag.intersect(rect), id, Sense::click());
        let color = if r.hovered() {
            Color32::from_rgb(190, 205, 255)
        } else {
            Color32::from_rgb(150, 170, 240)
        };
        painter.rect_filled(flag, 2.0, color);
        let at = Align2::CENTER_CENTER.align_size_within_rect(name.size(), flag);
        painter.galley(at.min, name, text);
        if r.clicked() {
            clicked = Some((m.tick, flag.left_bottom()));
        }
        r.on_hover_text("The song's key from here on: click to change or remove it");
    }
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_have_short_names() {
        let name = |root, scale| {
            short_name(&KeyMark {
                tick: Tick(0),
                root,
                scale,
            })
        };
        assert_eq!(name(9, 1), "Am");
        assert_eq!(name(6, 0), "F#");
        assert_eq!(name(2, 3), "D Dorian");
        assert_eq!(name(2, 99), "?");
    }

    #[test]
    fn the_first_key_of_a_song_starts_it() {
        let mut popup = KeyPopup::default();
        popup.open(&SongKeys::default(), Tick(7_680), Pos2::ZERO);
        assert_eq!(popup.editing.as_ref().unwrap().mark.tick, Tick(0));
        let keys = SongKeys::from(vec![popup.editing.unwrap().mark]);
        let mut popup = KeyPopup::default();
        popup.open(&keys, Tick(7_680), Pos2::ZERO);
        let e = popup.editing.unwrap();
        assert_eq!((e.mark.tick, e.exists), (Tick(7_680), false));
    }
}
