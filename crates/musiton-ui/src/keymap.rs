//! Which key does what: ready-made sets (Musiton, FL Studio, Ableton Live, Reaper) and the
//! user's own changes to them. Views ask [`pressed`] for a [`Command`], never for a key.

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use egui::{Context, Event, Id, Key, Modifiers, ViewportId};
use serde::{Deserialize, Serialize};

/// A ready-made set of shortcuts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum KeySet {
    /// Musiton's own.
    #[default]
    Musiton,
    /// Like FL Studio.
    FlStudio,
    /// Like Ableton Live.
    Live,
    /// Like Reaper.
    Reaper,
}

impl KeySet {
    /// Every set, in menu order.
    pub const ALL: [Self; 4] = [Self::Musiton, Self::FlStudio, Self::Live, Self::Reaper];

    /// Name shown to the user.
    pub fn name(self) -> &'static str {
        match self {
            Self::Musiton => "Musiton",
            Self::FlStudio => "FL Studio",
            Self::Live => "Ableton Live",
            Self::Reaper => "Reaper",
        }
    }
}

/// Where a shortcut works.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// In the whole window.
    Everywhere,
    /// On the tracks and clips.
    Song,
    /// While the mouse is over the piano roll; there it comes before the ones for the song.
    PianoRoll,
}

impl Scope {
    /// Whether the same key in both scopes would do two things at once.
    fn clashes(self, other: Self) -> bool {
        self == other || self == Self::Everywhere || other == Self::Everywhere
    }
}

/// A command that a key can trigger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum Command {
    Search,
    Play,
    ToStart,
    Loop,
    Record,
    Capture,
    TapTempo,
    New,
    Open,
    Save,
    SaveAs,
    Undo,
    Redo,
    Automation,
    AddAudioTrack,
    AddInstrumentTrack,
    DuplicateTrack,
    RenameTrack,
    Delete,
    Duplicate,
    DuplicateLinked,
    PasteLinked,
    Unlink,
    Split,
    Consolidate,
    LoopClips,
    MoveLeft,
    MoveRight,
    ZoomToFit,
    SelectAllNotes,
    DeleteNotes,
    DuplicateNotes,
    NotesLeft,
    NotesRight,
    NotesBarLeft,
    NotesBarRight,
    NotesUp,
    NotesDown,
    NotesOctaveUp,
    NotesOctaveDown,
    Quantize,
    Chop,
    ToolDraw,
    ToolPaint,
    ToolLine,
    ToolSelect,
    ToolPitch,
}

/// What a command is called and its keys in the sets.
pub struct Info {
    /// The command.
    pub command: Command,
    /// Name in the settings file (never changes).
    pub id: &'static str,
    /// Where it works.
    pub scope: Scope,
    /// Name shown to the user.
    pub name: &'static str,
    /// Keys in the order of [`KeySet::ALL`]; several are separated by " / ".
    keys: [&'static str; 4],
}

/// A row whose keys are the same in every set.
const fn same(
    command: Command,
    id: &'static str,
    scope: Scope,
    name: &'static str,
    keys: &'static str,
) -> Info {
    row(command, id, scope, name, [keys; 4])
}

const fn row(
    command: Command,
    id: &'static str,
    scope: Scope,
    name: &'static str,
    keys: [&'static str; 4],
) -> Info {
    Info {
        command,
        id,
        scope,
        name,
        keys,
    }
}

/// Every command with its keys. The other programs' keys are used where they have the same
/// command; the rest keeps Musiton's.
#[rustfmt::skip]
pub const COMMANDS: &[Info] = {
    use Command as C;
    use Scope::{Everywhere as E, PianoRoll as P, Song as S};
    &[
        same(C::Search, "search", E, "Command search (every command and setting)", "Ctrl+K"),
        same(C::Play, "play", E, "Play / pause", "Space"),
        same(C::ToStart, "to_start", E, "Return to start", "Home"),
        row(C::Loop, "loop", E, "Loop on/off", ["L", "L", "L", "R"]),
        row(C::Record, "record", E, "Record on armed tracks", ["R", "R", "F9", "Ctrl+R"]),
        same(C::Capture, "capture", E, "Capture: keep what you just played on the keyboard", "Ctrl+Shift+C"),
        same(C::TapTempo, "tap_tempo", E, "Tap tempo (tap the beat a few times)", "T"),
        same(C::New, "new", E, "New project", "Ctrl+N"),
        same(C::Open, "open", E, "Open project", "Ctrl+O"),
        same(C::Save, "save", E, "Save", "Ctrl+S"),
        row(C::SaveAs, "save_as", E, "Save as", ["Ctrl+Shift+S", "Ctrl+Shift+S", "Ctrl+Shift+S", "Ctrl+Alt+S"]),
        same(C::Undo, "undo", E, "Undo", "Ctrl+Z"),
        same(C::Redo, "redo", E, "Redo", "Ctrl+Y / Ctrl+Shift+Z"),
        row(C::Automation, "automation", S, "Automation view on/off", ["A", "A", "A", "V"]),
        same(C::AddAudioTrack, "add_audio_track", S, "Add audio track", "Ctrl+T"),
        same(C::AddInstrumentTrack, "add_instrument_track", S, "Add instrument track", "Ctrl+Shift+T"),
        same(C::DuplicateTrack, "duplicate_track", S, "Duplicate the selected track", "Ctrl+Shift+D"),
        row(C::RenameTrack, "rename_track", S, "Rename the selected track", ["F2", "F2", "Ctrl+R", "F2"]),
        same(C::Delete, "delete", S, "Delete selected clips (or the selected track)", "Delete"),
        row(C::Duplicate, "duplicate", S, "Duplicate selected clips", ["Ctrl+D", "Ctrl+B", "Ctrl+D", "Ctrl+D"]),
        same(C::DuplicateLinked, "duplicate_linked", S, "Duplicate selected clips as linked copies: a change to one changes all", "Ctrl+Shift+L"),
        same(C::PasteLinked, "paste_linked", S, "Paste clips as linked copies", "Ctrl+Shift+V"),
        same(C::Unlink, "unlink", S, "Unlink selected clips", "Ctrl+U"),
        row(C::Split, "split", S, "Split selected clips at the playhead", ["S", "S", "Ctrl+E", "S"]),
        row(C::Consolidate, "consolidate", S, "Merge selected clips into one", ["Ctrl+J", "Ctrl+J", "Ctrl+J", "Ctrl+Shift+G"]),
        same(C::LoopClips, "loop_clips", S, "Loop the selected clips", "Ctrl+L"),
        same(C::MoveLeft, "move_left", S, "Move selected clips left by a grid step", "Left"),
        same(C::MoveRight, "move_right", S, "Move selected clips right by a grid step", "Right"),
        same(C::ZoomToFit, "zoom_to_fit", S, "Zoom to the selected clips (or the whole song)", "Z"),
        same(C::SelectAllNotes, "select_all_notes", P, "Select all notes", "Ctrl+A"),
        same(C::DeleteNotes, "delete_notes", P, "Delete selected notes", "Delete"),
        row(C::DuplicateNotes, "duplicate_notes", P, "Duplicate selected notes", ["Ctrl+D", "Ctrl+B", "Ctrl+D", "Ctrl+D"]),
        row(C::NotesLeft, "notes_left", P, "Move selected notes left by a grid step", ["Left", "Shift+Left", "Left", "Left"]),
        row(C::NotesRight, "notes_right", P, "Move selected notes right by a grid step", ["Right", "Shift+Right", "Right", "Right"]),
        row(C::NotesBarLeft, "notes_bar_left", P, "Move selected notes left by a bar", ["Shift+Left", "Ctrl+Left", "Shift+Left", "Shift+Left"]),
        row(C::NotesBarRight, "notes_bar_right", P, "Move selected notes right by a bar", ["Shift+Right", "Ctrl+Right", "Shift+Right", "Shift+Right"]),
        row(C::NotesUp, "notes_up", P, "Transpose selected notes up by a semitone", ["Up", "Shift+Up", "Up", "Up"]),
        row(C::NotesDown, "notes_down", P, "Transpose selected notes down by a semitone", ["Down", "Shift+Down", "Down", "Down"]),
        row(C::NotesOctaveUp, "notes_octave_up", P, "Transpose selected notes up by an octave", ["Shift+Up", "Ctrl+Up", "Shift+Up", "Shift+Up"]),
        row(C::NotesOctaveDown, "notes_octave_down", P, "Transpose selected notes down by an octave", ["Shift+Down", "Ctrl+Down", "Shift+Down", "Shift+Down"]),
        row(C::Quantize, "quantize", P, "Quantize notes to the grid", ["Q", "Ctrl+Q", "Ctrl+U", "Q"]),
        row(C::Chop, "chop", P, "Chop the selected notes (or all) into the last rhythm", ["C", "Ctrl+U", "Ctrl+E", "C"]),
        row(C::ToolDraw, "tool_draw", P, "Tool: Draw", ["D", "P", "B", "D"]),
        row(C::ToolPaint, "tool_paint", P, "Tool: Paint", ["P", "B", "P", "P"]),
        same(C::ToolLine, "tool_line", P, "Tool: Line", "N"),
        same(C::ToolSelect, "tool_select", P, "Tool: Select", "E"),
        same(C::ToolPitch, "tool_pitch", P, "Tool: Pitch", "I"),
    ]
};

impl Command {
    /// Its row in [`COMMANDS`].
    pub fn info(self) -> &'static Info {
        COMMANDS
            .iter()
            .find(|i| i.command == self)
            .unwrap_or(&COMMANDS[0])
    }
}

/// A key with the modifiers held. Ctrl is the command key on a Mac.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chord {
    /// Ctrl held.
    pub ctrl: bool,
    /// Shift held.
    pub shift: bool,
    /// Alt held.
    pub alt: bool,
    /// The key.
    pub key: Key,
}

impl Chord {
    /// `key` pressed with `modifiers`.
    pub fn new(key: Key, modifiers: Modifiers) -> Self {
        Self {
            ctrl: modifiers.command || modifiers.ctrl,
            shift: modifiers.shift,
            alt: modifiers.alt,
            key,
        }
    }

    /// Reads "Ctrl+Shift+D".
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts: Vec<&str> = text.trim().split('+').map(str::trim).collect();
        let key = Key::from_name(parts.pop()?)?;
        let mut chord = Self::new(key, Modifiers::NONE);
        for part in parts {
            match part {
                "Ctrl" => chord.ctrl = true,
                "Shift" => chord.shift = true,
                "Alt" => chord.alt = true,
                _ => return None,
            }
        }
        Some(chord)
    }

    /// Why this key cannot be chosen, if so: it has a fixed meaning.
    pub fn reserved(self) -> Option<&'static str> {
        match self.key {
            Key::C | Key::X | Key::V if self.ctrl && !self.shift && !self.alt => {
                Some("Ctrl+C, Ctrl+X and Ctrl+V always copy, cut and paste")
            }
            Key::Copy | Key::Cut | Key::Paste => Some("This key always copies, cuts or pastes"),
            Key::Escape | Key::Enter | Key::Tab => {
                Some("Esc, Enter and Tab are needed for windows and text fields")
            }
            Key::Plus | Key::Equals | Key::Minus | Key::Num0 if self.ctrl => {
                Some("Ctrl with plus, minus or 0 changes the size of the interface")
            }
            _ => None,
        }
    }
}

impl std::fmt::Display for Chord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (held, name) in [
            (self.ctrl, "Ctrl+"),
            (self.shift, "Shift+"),
            (self.alt, "Alt+"),
        ] {
            if held {
                f.write_str(name)?;
            }
        }
        f.write_str(self.key.name())
    }
}

/// Reads "Ctrl+Y / Ctrl+Shift+Z"; unknown keys are left out.
fn parse_all(text: &str) -> Vec<Chord> {
    text.split(" / ").filter_map(Chord::parse).collect()
}

fn text_of(chords: &[Chord]) -> String {
    let names: Vec<String> = chords.iter().map(Chord::to_string).collect();
    names.join(" / ")
}

/// The chosen set and the user's changes, as saved in the settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeySettings {
    /// The set in use.
    pub set: KeySet,
    /// Changed keys of each set: command id → keys (empty = none).
    pub changes: BTreeMap<KeySet, BTreeMap<String, String>>,
}

impl KeySettings {
    /// The keys of `command`.
    pub fn chords(&self, command: Command) -> Vec<Chord> {
        let info = command.info();
        let own = self.changes.get(&self.set).and_then(|c| c.get(info.id));
        parse_all(own.map_or(info.keys[self.set as usize], String::as_str))
    }

    /// Whether the user changed the keys of `command` in this set.
    pub fn is_changed(&self, command: Command) -> bool {
        let own = self.changes.get(&self.set);
        own.is_some_and(|c| c.contains_key(command.info().id))
    }

    /// Whether the user changed anything in this set.
    pub fn any_changed(&self) -> bool {
        self.changes.get(&self.set).is_some_and(|c| !c.is_empty())
    }

    /// Forgets the changes to this set.
    pub fn restore_set(&mut self) {
        self.changes.remove(&self.set);
    }

    /// Commands that would react to `chord` together with `command`.
    pub fn clashes(&self, command: Command, chord: Chord) -> Vec<Command> {
        let scope = command.info().scope;
        COMMANDS
            .iter()
            .filter(|i| i.command != command && i.scope.clashes(scope))
            .filter(|i| self.chords(i.command).contains(&chord))
            .map(|i| i.command)
            .collect()
    }

    /// Makes `chord` the only key of `command` and takes it from commands it would clash
    /// with; `None` leaves the command without a key.
    pub fn assign(&mut self, command: Command, chord: Option<Chord>) {
        if let Some(chord) = chord {
            for other in self.clashes(command, chord) {
                let mut left = self.chords(other);
                left.retain(|c| *c != chord);
                self.put(other, &left);
            }
        }
        self.put(command, chord.as_slice());
    }

    /// Gives `command` the set's keys back, taking them from commands that use them now.
    pub fn restore(&mut self, command: Command) {
        let keys = parse_all(command.info().keys[self.set as usize]);
        for chord in &keys {
            self.assign(command, Some(*chord));
        }
        self.put(command, &keys);
    }

    fn put(&mut self, command: Command, chords: &[Chord]) {
        let info = command.info();
        let own = self.changes.entry(self.set).or_default();
        if parse_all(info.keys[self.set as usize]) == chords {
            own.remove(info.id);
        } else {
            own.insert(info.id.to_owned(), text_of(chords));
        }
    }
}

/// What the window knows about its keys.
#[derive(Clone)]
struct State {
    keys: Arc<Vec<(Command, Chord)>>,
    /// Command started from the command search, and the frame it was asked in.
    asked: Option<(Command, u64)>,
    /// Shortcuts rest before this frame, because a new key is being chosen.
    resting_until: u64,
}

fn bindings(settings: &KeySettings) -> Arc<Vec<(Command, Chord)>> {
    let keys = COMMANDS.iter().map(|i| i.command);
    let keys = keys.flat_map(|c| settings.chords(c).into_iter().map(move |k| (c, k)));
    Arc::new(keys.collect())
}

/// Number of the main window's frame. Every window counts its own, but all share the state.
fn frame(ctx: &Context) -> u64 {
    ctx.cumulative_pass_nr_for(ViewportId::ROOT)
}

fn state(ctx: &Context) -> State {
    static MUSITON: OnceLock<Arc<Vec<(Command, Chord)>>> = OnceLock::new();
    ctx.data(|d| d.get_temp(Id::NULL)).unwrap_or_else(|| State {
        keys: MUSITON
            .get_or_init(|| bindings(&KeySettings::default()))
            .clone(),
        asked: None,
        resting_until: 0,
    })
}

fn set_state(ctx: &Context, state: State) {
    ctx.data_mut(|d| d.insert_temp(Id::NULL, state));
}

/// Makes `settings` the keys of the window.
pub fn install(ctx: &Context, settings: &KeySettings) {
    let state = State {
        keys: bindings(settings),
        ..state(ctx)
    };
    set_state(ctx, state);
}

/// Runs `command` as if its key had been pressed (also when it has none).
pub fn run(ctx: &Context, command: Command) {
    let state = State {
        asked: Some((command, frame(ctx))),
        ..state(ctx)
    };
    set_state(ctx, state);
    ctx.request_repaint();
}

/// Whether a new key is being chosen: every key press belongs to that.
pub fn choosing(ctx: &Context) -> bool {
    frame(ctx) < state(ctx).resting_until
}

/// Keeps shortcuts quiet for this frame and the next.
pub(crate) fn rest(ctx: &Context) {
    let state = State {
        resting_until: frame(ctx) + 2,
        ..state(ctx)
    };
    set_state(ctx, state);
}

/// Whether the user asked for `command`, by key or in the command search. The key press is
/// used up. While a text field has the keyboard, keys without Ctrl and those of the transport
/// do nothing.
pub fn pressed(ctx: &Context, command: Command) -> bool {
    let now = state(ctx);
    let pass = frame(ctx);
    if let Some((asked, at)) = now.asked {
        if asked == command && pass <= at + 1 {
            set_state(ctx, State { asked: None, ..now });
            return true;
        }
    }
    if pass < now.resting_until {
        return false;
    }
    let typing = crate::text_input_focused(ctx);
    let transport = matches!(command, Command::Play | Command::Record | Command::Loop);
    let mut hit = false;
    for (_, chord) in now.keys.iter().filter(|(c, _)| *c == command) {
        if typing && (!chord.ctrl || transport) {
            continue;
        }
        // Exact modifiers, so that Ctrl+S does not react to Ctrl+Shift+S.
        ctx.input_mut(|i| {
            i.events.retain(|e| {
                let ours = matches!(e, Event::Key { key, modifiers, pressed: true, .. }
                    if Chord::new(*key, *modifiers) == *chord);
                hit |= ours;
                !ours
            });
        });
    }
    hit
}

/// The keys of `command` as text, empty if it has none.
pub fn text(ctx: &Context, command: Command) -> String {
    let state = state(ctx);
    let own = state.keys.iter().filter(|(c, _)| *c == command);
    text_of(&own.map(|(_, k)| *k).collect::<Vec<_>>())
}

/// `what` followed by the keys of `command` in brackets.
pub fn hint(ctx: &Context, what: &str, command: Command) -> String {
    match text(ctx, command) {
        keys if keys.is_empty() => what.to_owned(),
        keys => format!("{what} ({keys})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(text: &str) -> Chord {
        Chord::parse(text).unwrap()
    }

    #[test]
    fn every_set_is_complete_and_free_of_clashes() {
        for set in KeySet::ALL {
            let settings = KeySettings {
                set,
                ..Default::default()
            };
            for (n, info) in COMMANDS.iter().enumerate() {
                let keys = info.keys[set as usize];
                let chords = settings.chords(info.command);
                assert_eq!(text_of(&chords), keys, "{} in {}", info.id, set.name());
                for c in chords {
                    let clashes = settings.clashes(info.command, c);
                    assert!(clashes.is_empty(), "{c} in {}: {clashes:?}", set.name());
                    assert_eq!(c.reserved(), None, "{c}");
                }
                let twice = COMMANDS[..n].iter().any(|o| o.id == info.id);
                assert!(!twice, "{} twice", info.id);
            }
        }
    }

    #[test]
    fn a_taken_key_moves_and_can_be_restored() {
        let mut s = KeySettings::default();
        // Redo has two keys and keeps the other one.
        assert_eq!(s.clashes(Command::Play, chord("Ctrl+Y")), [Command::Redo]);
        s.assign(Command::Play, Some(chord("Ctrl+Y")));
        assert_eq!(s.chords(Command::Play), [chord("Ctrl+Y")]);
        assert_eq!(s.chords(Command::Redo), [chord("Ctrl+Shift+Z")]);
        // The same key in the song and in the piano roll is fine.
        assert_eq!(s.clashes(Command::Split, chord("Q")), []);
        s.assign(Command::Record, None);
        assert_eq!(s.chords(Command::Record), []);

        s.restore(Command::Redo);
        assert_eq!(s.chords(Command::Redo).len(), 2);
        assert_eq!(s.chords(Command::Play), []);
        s.restore(Command::Play);
        assert!(!s.is_changed(Command::Play) && s.is_changed(Command::Record));

        // Every set keeps its own changes.
        s.set = KeySet::Reaper;
        assert_eq!(s.chords(Command::Record), [chord("Ctrl+R")]);
        s.set = KeySet::Musiton;
        s.restore_set();
        assert_eq!(s, KeySettings::default());
    }

    #[test]
    fn settings_survive_saving_and_unknown_entries() {
        let mut s = KeySettings {
            set: KeySet::FlStudio,
            ..Default::default()
        };
        s.assign(Command::Loop, Some(chord("Ctrl+Alt+F5")));
        let own = s.changes.get_mut(&KeySet::FlStudio).unwrap();
        own.insert("from_the_future".into(), "Ctrl+Nonsense".into());
        own.insert("play".into(), "Hyper+Space / F1".into());
        let text = serde_json::to_string(&s).unwrap();
        let back: KeySettings = serde_json::from_str(&text).unwrap();
        assert_eq!(back, s);
        assert_eq!(back.chords(Command::Play), [chord("F1")]);
        assert_eq!(back.chords(Command::Loop), [chord("Ctrl+Alt+F5")]);
    }
}
