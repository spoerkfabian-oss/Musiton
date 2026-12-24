//! Headless tests of the keyboard shortcuts and their window.

use egui::{Context, Event, Key, Modifiers, Pos2, RawInput, Rect};
use musiton_ui::keymap::{self, Chord, Command, KeySet, KeySettings};
use musiton_ui::shortcuts::ShortcutEditor;

fn key(text: &str) -> Event {
    let chord = Chord::parse(text).unwrap();
    Event::Key {
        key: chord.key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers {
            alt: chord.alt,
            ctrl: chord.ctrl,
            shift: chord.shift,
            mac_cmd: false,
            command: chord.ctrl,
        },
    }
}

/// One frame with `events` in a window of 700 × 2400 points.
fn frame<R>(ctx: &Context, events: Vec<Event>, mut f: impl FnMut(&mut egui::Ui) -> R) -> R {
    let mut result = None;
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(700.0, 2400.0))),
        events,
        ..RawInput::default()
    };
    let mut out = ctx.run_ui(input, |ui| {
        egui::CentralPanel::default_margins().show(ui, |ui| result = Some(f(ui)));
    });
    out.textures_delta.clear();
    result.unwrap()
}

#[test]
fn keys_are_exact_and_follow_the_chosen_set() {
    let ctx = Context::default();
    let check = |k: &str, c| frame(&ctx, vec![key(k)], |ui| keymap::pressed(ui.ctx(), c));
    assert!(check("Ctrl+S", Command::Save));
    assert!(!check("Ctrl+Shift+S", Command::Save));
    assert!(check("Ctrl+Shift+Z", Command::Redo) && check("Ctrl+Y", Command::Redo));
    assert!(check("L", Command::Loop) && !check("R", Command::Loop));

    let mut keys = KeySettings {
        set: KeySet::Reaper,
        ..Default::default()
    };
    keys.assign(Command::Play, Chord::parse("F5"));
    keymap::install(&ctx, &keys);
    let check = |k: &str, c| frame(&ctx, vec![key(k)], |ui| keymap::pressed(ui.ctx(), c));
    assert!(check("R", Command::Loop) && !check("L", Command::Loop));
    assert!(check("Ctrl+R", Command::Record) && !check("R", Command::Record));
    assert!(check("F5", Command::Play) && !check("Space", Command::Play));
    assert_eq!(keymap::text(&ctx, Command::Record), "Ctrl+R");
}

#[test]
fn a_command_from_the_search_runs_once_and_does_not_wait_forever() {
    let ctx = Context::default();
    let split = |ctx: &Context| frame(ctx, vec![], |ui| keymap::pressed(ui.ctx(), Command::Split));
    frame(&ctx, vec![], |ui| keymap::run(ui.ctx(), Command::Split));
    assert!(split(&ctx));
    assert!(!split(&ctx));
    frame(&ctx, vec![], |ui| keymap::run(ui.ctx(), Command::Split));
    for _ in 0..3 {
        frame(&ctx, vec![], |_| ());
    }
    assert!(!split(&ctx));
}

#[test]
fn plain_keys_rest_while_text_is_typed() {
    let ctx = Context::default();
    let mut name = String::new();
    let mut typed = |events| {
        frame(&ctx, events, |ui| {
            let hit = [Command::Loop, Command::Save].map(|c| keymap::pressed(ui.ctx(), c));
            ui.text_edit_singleline(&mut name).request_focus();
            hit
        })
    };
    typed(vec![]);
    typed(vec![]);
    assert_eq!(typed(vec![key("L")]), [false, false]);
    assert_eq!(typed(vec![key("Ctrl+S")]), [false, true]);
    // The transport never starts from a text field, whatever its key.
    let mut keys = KeySettings::default();
    keys.assign(Command::Loop, Chord::parse("Ctrl+R"));
    keymap::install(&ctx, &keys);
    assert_eq!(typed(vec![key("Ctrl+R")]), [false, false]);
}

/// The piano roll's own window counts its frames from zero.
#[test]
fn a_window_opened_later_has_working_keys() {
    let mut w = Window {
        ctx: Context::default(),
        editor: ShortcutEditor::default(),
        keys: KeySettings::default(),
    };
    for _ in 0..50 {
        w.frame(vec![]);
    }
    w.click("Space", 0);
    w.frame(vec![key("Escape")]);
    w.frame(vec![]);
    w.frame(vec![]);
    let id = egui::ViewportId::from_hash_of("roll");
    let info = |id| (id, egui::ViewportInfo::default());
    let input = RawInput {
        viewport_id: id,
        viewports: [info(egui::ViewportId::ROOT), info(id)]
            .into_iter()
            .collect(),
        events: vec![key("Space")],
        ..RawInput::default()
    };
    let mut played = false;
    let mut out = w.ctx.run_ui(input, |ui| {
        played |= keymap::pressed(ui.ctx(), Command::Play);
    });
    out.textures_delta.clear();
    assert!(played);
}

/// The shortcuts window without an app around it.
struct Window {
    ctx: Context,
    editor: ShortcutEditor,
    keys: KeySettings,
}

impl Window {
    fn frame(&mut self, events: Vec<Event>) -> bool {
        let (editor, keys) = (&mut self.editor, &mut self.keys);
        // Like in the app: the commands are asked for before the window is drawn.
        frame(&self.ctx, events, |ui| {
            let played = keymap::pressed(ui.ctx(), Command::Play) || musiton_ui::take_copy(ui);
            editor.ui(ui, keys);
            played
        })
    }

    /// Clicks on the text `name` in the window; `nth` when it is there more than once.
    fn click(&mut self, name: &str, nth: usize) {
        let pos = self.find(name, nth);
        let button = |pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![Event::PointerMoved(pos), button(true)]);
        self.frame(vec![button(false)]);
        self.frame(vec![]);
    }

    fn find(&mut self, name: &str, nth: usize) -> Pos2 {
        let hits = self.texts();
        let mut hits = hits.iter().filter(|(t, _)| t == name).map(|(_, p)| *p);
        hits.nth(nth).unwrap_or_else(|| panic!("no text {name:?}"))
    }

    fn texts(&mut self) -> Vec<(String, Pos2)> {
        let (editor, keys) = (&mut self.editor, &mut self.keys);
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(700.0, 2400.0))),
            ..RawInput::default()
        };
        let mut out = self.ctx.run_ui(input, |ui| {
            egui::CentralPanel::default_margins().show(ui, |ui| editor.ui(ui, keys));
        });
        out.textures_delta.clear();
        let shapes = out.shapes.iter();
        shapes
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some((
                    t.galley.job.text.clone(),
                    t.pos + t.galley.rect.center().to_vec2(),
                )),
                _ => None,
            })
            .collect()
    }

    fn shows(&mut self, part: &str) -> bool {
        self.texts().iter().any(|(t, _)| t.contains(part))
    }
}

#[test]
fn the_window_changes_a_key_and_asks_before_taking_one() {
    let mut w = Window {
        ctx: Context::default(),
        editor: ShortcutEditor::default(),
        keys: KeySettings::default(),
    };
    w.frame(vec![]);
    // Choosing: the key press goes to the window, not to the command.
    w.click("Space", 0);
    assert!(w.shows("Press the new key"));
    assert!(!w.frame(vec![key("Space")]), "Space must not play now");
    assert!(!w.keys.any_changed(), "the same key again changes nothing");
    w.frame(vec![]);
    w.frame(vec![]);

    w.click("Space", 0);
    w.frame(vec![key("F5")]);
    assert_eq!(w.keys.chords(Command::Play), [Chord::parse("F5").unwrap()]);
    assert!(w.shows("F5") && !w.shows("Press the new key"));

    // A key in use is only taken after a click.
    w.click("F5", 0);
    w.frame(vec![key("L")]);
    assert!(w.shows("L is already used: Loop on/off."));
    assert_eq!(w.keys.chords(Command::Loop).len(), 1);
    w.click("Use L here instead", 0);
    assert_eq!(w.keys.chords(Command::Loop), []);
    assert_eq!(w.keys.chords(Command::Play), [Chord::parse("L").unwrap()]);

    // Fixed keys are refused, Esc leaves everything as it is.
    w.click("L", 0);
    w.frame(vec![Event::Copy]);
    assert!(w.shows("always copy, cut and paste"));
    w.frame(vec![key("Escape")]);
    assert!(!w.shows("No key"));
    assert_eq!(w.keys.chords(Command::Play), [Chord::parse("L").unwrap()]);

    w.click("Reaper", 0);
    assert_eq!(
        w.keys.chords(Command::Play),
        [Chord::new(Key::Space, Modifiers::NONE)]
    );
    w.click("Musiton", 0);
    w.click("Restore the set", 0);
    assert_eq!(w.keys, KeySettings::default());
}
