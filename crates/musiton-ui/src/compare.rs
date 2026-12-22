//! A/B compare: two settings of one effect to switch between by ear. The second setting
//! lives only in the panel (not in the song); switching is a normal, undoable change.

use egui::Ui;

/// Changed parameters of a device: (id, value).
type Values = Vec<(u64, f32)>;

/// The two settings of one device.
#[derive(Debug, Clone, Default)]
pub struct Compare {
    /// The setting that is not heard now; `None` = not comparing yet.
    other: Option<Values>,
    /// The factory preset last chosen in that setting (index), for its label.
    other_preset: Option<usize>,
    /// The setting heard in the last frame.
    shown: Values,
    /// B is heard.
    on_b: bool,
    /// Count of undo and redo steps at the last look.
    history_moves: u64,
}

impl Compare {
    /// Takes in the device's current values. When an undo or redo turns them into the other
    /// setting, A and B change places. (Turning knobs until both are equal does not.)
    fn follow(&mut self, now: &[(u64, f32)], preset: &mut Option<usize>, history_moves: u64) {
        let undone = self.history_moves != history_moves;
        self.history_moves = history_moves;
        if self.shown == now {
            return;
        }
        if undone && self.other.as_deref() == Some(now) {
            self.other = Some(std::mem::take(&mut self.shown));
            std::mem::swap(&mut self.other_preset, preset);
            self.on_b = !self.on_b;
        }
        self.shown = now.to_vec();
    }

    /// Starts comparing: B begins as a copy of what is heard, which stays as A.
    fn start(&mut self, preset: Option<usize>) {
        self.copy(preset);
        self.on_b = true;
    }

    /// Makes the other setting the same as the one heard now.
    fn copy(&mut self, preset: Option<usize>) {
        self.other = Some(self.shown.clone());
        self.other_preset = preset;
    }

    /// Switches to the other setting and returns its values (`None` when both are equal:
    /// nothing changes in the song).
    fn switch(&mut self, preset: &mut Option<usize>) -> Option<Values> {
        let other = self.other.as_mut()?;
        std::mem::swap(other, &mut self.shown);
        std::mem::swap(&mut self.other_preset, preset);
        self.on_b = !self.on_b;
        (*other != self.shown).then(|| self.shown.clone())
    }

    /// Draws the buttons for a device set to `now`, with the factory preset last chosen for
    /// it (`preset` moves along with A and B) and the song's count of undo and redo steps;
    /// returns new values for it.
    pub fn ui(
        &mut self,
        ui: &mut Ui,
        now: &[(u64, f32)],
        preset: &mut Option<usize>,
        history_moves: u64,
    ) -> Option<Values> {
        self.follow(now, preset, history_moves);
        if self.other.is_none() {
            let start = ui.small_button("A/B").on_hover_text(
                "Compare two settings: A keeps this one, then change the knobs or the preset \
                 as B and switch between them",
            );
            if start.clicked() {
                self.start(*preset);
            }
            return None;
        }
        let mut new = None;
        for (label, b) in [("A", false), ("B", true)] {
            let button = ui
                .selectable_label(self.on_b == b, label)
                .on_hover_text("Hear this setting");
            if button.clicked() && self.on_b != b {
                new = self.switch(preset);
            }
        }
        let (this, that) = if self.on_b { ("B", "A") } else { ("A", "B") };
        if ui
            .small_button("=")
            .on_hover_text(format!("Copy {this} to {that}"))
            .clicked()
        {
            self.copy(*preset);
        }
        new
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_swaps_the_settings_and_keeps_both() {
        let mut c = Compare::default();
        let mut preset = Some(4);
        let a = vec![(0, 0.2)];
        let b = vec![(0, 0.9), (3, 1.0)];
        c.follow(&a, &mut preset, 0);
        assert_eq!(c.switch(&mut preset), None, "not comparing yet");
        c.start(preset);
        assert!(c.on_b);
        // Another preset is chosen while B is heard.
        preset = Some(7);
        c.follow(&b, &mut preset, 0);
        assert_eq!(c.switch(&mut preset), Some(a.clone()));
        assert_eq!(preset, Some(4));
        c.follow(&a, &mut preset, 0);
        assert!(!c.on_b);
        assert_eq!(c.switch(&mut preset), Some(b));
        assert_eq!((c.other, preset), (Some(a), Some(7)));
    }

    #[test]
    fn undoing_a_switch_moves_the_letter_back() {
        let mut c = Compare::default();
        let mut preset = None;
        let (a, b) = (vec![(0, 0.2)], vec![(0, 0.9)]);
        c.follow(&a, &mut preset, 0);
        c.start(preset);
        c.follow(&b, &mut preset, 0);
        c.switch(&mut preset);
        // The change reaches the song one frame later: A and B stay right.
        c.follow(&b, &mut preset, 0);
        c.follow(&a, &mut preset, 0);
        assert!(!c.on_b);
        // Undo brings B's values back.
        c.follow(&b, &mut preset, 1);
        assert!(c.on_b);
        assert_eq!(c.other, Some(a));
    }
    #[test]
    fn turning_b_back_to_the_values_of_a_keeps_both_letters() {
        let mut c = Compare::default();
        let mut preset = Some(1);
        let (a, b) = (vec![(0, 0.2)], vec![(0, 0.9)]);
        c.follow(&a, &mut preset, 3);
        c.start(preset);
        // Next preset, then the previous one again: still B, and A is untouched.
        for (values, at) in [(&b, 2), (&a, 1), (&b, 2)] {
            preset = Some(at);
            c.follow(values, &mut preset, 3);
            assert!(c.on_b);
            assert_eq!((c.other.as_ref(), preset), (Some(&a), Some(at)));
        }
    }

    #[test]
    fn switching_between_equal_settings_changes_nothing_in_the_song() {
        let mut c = Compare::default();
        let mut preset = None;
        c.follow(&[(0, 0.2)], &mut preset, 0);
        c.start(preset);
        assert_eq!(c.switch(&mut preset), None);
        assert!(!c.on_b, "but the letter moves");
    }
}
