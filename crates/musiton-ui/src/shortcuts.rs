//! Keyboard shortcut reference.

use egui::Ui;

/// All keyboard shortcuts: (keys, action).
pub const SHORTCUTS: &[(&str, &str)] = &[
    ("Ctrl+K", "Command search (every command and setting)"),
    ("Space", "Play / stop"),
    ("Home", "Return to start"),
    ("L", "Loop on/off"),
    ("R", "Record on armed tracks"),
    ("T", "Tap tempo (tap the beat a few times)"),
    ("A", "Automation view on/off"),
    ("Click (automation view)", "Add automation point"),
    ("Right-click point", "Delete automation point"),
    (
        "Alt+drag (automation view)",
        "Bend the curve between two points",
    ),
    ("Ctrl+N", "New project"),
    ("Ctrl+O", "Open project"),
    ("Ctrl+S", "Save"),
    ("Ctrl+Shift+S", "Save as"),
    ("Ctrl+Z", "Undo"),
    ("Ctrl+Y / Ctrl+Shift+Z", "Redo"),
    ("Ctrl+T", "Add audio track"),
    ("Ctrl+Shift+T", "Add instrument track"),
    ("Delete", "Delete selected clips (or the selected track)"),
    ("Ctrl+D", "Duplicate selected clips"),
    (
        "Ctrl+C / Ctrl+X / Ctrl+V",
        "Copy / cut / paste clips (pasted at the playhead, onto the selected track)",
    ),
    ("Ctrl+Shift+D", "Duplicate the selected track"),
    ("Ctrl+L", "Loop the selected clips"),
    (
        "Ctrl+Shift+L",
        "Duplicate selected clips as linked copies: a change to one changes all",
    ),
    ("Alt+drag clip", "Make a linked copy"),
    ("Ctrl+Shift+V", "Paste clips as linked copies"),
    ("Ctrl+U", "Unlink selected clips"),
    ("Z", "Zoom to the selected clips (or the whole song)"),
    ("Left / Right", "Move selected clips by one grid step"),
    ("Alt+drag clip's right edge", "Repeat the clip"),
    ("S", "Split selected clips at the playhead"),
    ("Shift/Ctrl+click", "Add a clip to the selection"),
    (
        "Drag on empty lane space",
        "Select clips in a rectangle (Shift/Ctrl: add)",
    ),
    ("Drag clip", "Move (also to another track of the same kind)"),
    ("Drag clip edge", "Trim"),
    ("Drag white handle", "Fade in / fade out"),
    ("Right-click clip", "Clip gain"),
    ("F2", "Rename selected track"),
    ("Ctrl+mouse wheel", "Zoom timeline"),
    ("Shift+mouse wheel", "Scroll timeline sideways"),
    ("Mouse wheel", "Scroll tracks"),
    ("Click on ruler", "Move playhead"),
    ("Tempo lane: click", "Add a tempo change"),
    (
        "Tempo lane: drag point",
        "Move a tempo change (time and BPM)",
    ),
    (
        "Tempo lane: double-click point",
        "Ramp to the next tempo on/off",
    ),
    ("Tempo lane: right-click point", "Delete a tempo change"),
    ("Piano roll: Ctrl+A", "Select all notes"),
    ("Piano roll: Delete", "Delete selected notes"),
    ("Piano roll: Ctrl+D", "Duplicate selected notes"),
    (
        "Piano roll: Ctrl+C / Ctrl+X / Ctrl+V",
        "Copy / cut / paste notes (pasted at the mouse)",
    ),
    ("Piano roll: Alt+drag note", "Copy the selected notes"),
    (
        "Piano roll: Left / Right",
        "Move selected notes by a grid step (Shift: a bar)",
    ),
    (
        "Piano roll: Shift/Ctrl+drag on empty space",
        "Select notes in a rectangle (also in the drawing tools)",
    ),
    ("Piano roll: Q", "Quantize notes to the grid"),
    (
        "Piano roll: Up / Down",
        "Transpose selected notes by a semitone",
    ),
    (
        "Piano roll: Shift+Up / Shift+Down",
        "Transpose selected notes by an octave",
    ),
    ("Piano roll: click (Draw tool)", "Add a note"),
    (
        "Piano roll: D / P / N / E",
        "Tool: Draw, Paint, Line, Select",
    ),
    (
        "Piano roll: C",
        "Chop the selected notes (or all) into the last rhythm",
    ),
    (
        "Piano roll: Alt+drag note end",
        "Stretch the selected notes as one phrase",
    ),
    ("Piano roll: right-click note", "Delete note"),
    ("Takes row: drag", "Use this take for the range (comping)"),
    ("Takes row: click a piece", "Use this take for that piece"),
    ("Steps: click / drag", "Turn steps on or off"),
    ("Steps: Shift+click", "Accent a step (velocity 127)"),
    (
        "Piano roll lane: drag",
        "Draw controller values (Lane = a controller)",
    ),
    ("Piano roll lane: right-drag", "Erase controller values"),
];

/// Draws the shortcut table.
pub fn shortcuts_table(ui: &mut Ui) {
    egui::Grid::new("shortcuts")
        .num_columns(2)
        .striped(true)
        .spacing([24.0, 4.0])
        .show(ui, |ui| {
            for (keys, action) in SHORTCUTS {
                ui.monospace(*keys);
                ui.label(*action);
                ui.end_row();
            }
        });
}
