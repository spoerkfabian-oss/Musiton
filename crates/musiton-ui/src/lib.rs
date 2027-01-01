//! egui widgets for Musiton. This crate never talks to the audio engine: widgets return
//! [`UiAction`]s that the app applies (edits go through the undo stack).

pub mod accompany_view;
pub mod analyzer_view;
pub mod arrange;
pub mod audio_view;
pub mod chord_lane;
pub mod clip_view;
mod color_fx_picture;
mod compare;
pub mod device_panel;
pub mod device_picture;
pub mod drum_rack;
mod effect_menu;
pub mod generate_panel;
pub mod gm;
pub mod icons;
pub mod key_edit;
pub mod keymap;
pub mod layers;
pub mod load_view;
pub mod look;
pub mod midi_picture;
pub mod mixer;
pub mod pads;
mod parallel_view;
pub mod part_lane;
pub mod piano_roll;
pub mod prefs;
pub mod score_view;
pub mod shortcuts;
mod space_fx_picture;
pub mod step_seq;
pub(crate) mod tempo_fx_picture;
pub mod time_steps;
pub mod view;
pub mod window_bar;

use musiton_core::Tick;
use musiton_project::Edit;

/// What a device does on a track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceRole {
    /// Plays notes (the first device of an instrument track).
    Instrument,
    /// Changes the notes before the instrument (instrument tracks only).
    MidiEffect,
    /// Processes audio (the effect chain).
    Effect,
}

/// Drag payload: an instrument, MIDI effect or effect (with a preset's settings) from the
/// browser.
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceDrop {
    /// The device; its id is replaced when it is added.
    pub slot: musiton_project::DeviceSlot,
    /// What it is.
    pub role: DeviceRole,
    /// Name for a new track made for it.
    pub name: String,
    /// For a plugin: the name of the preset it starts with.
    pub plugin_preset: Option<&'static str>,
}

/// What plays the slices of a clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SliceTo {
    /// A drum rack: every slice has its own pad with level, pan, tune and decay.
    DrumRack,
    /// One sampler: every slice has its own key.
    Sampler,
}

/// Something a widget asks the app to do.
#[derive(Debug)]
pub enum UiAction {
    /// Apply an undoable edit; `merge` joins it with the previous edit of the same value.
    Edit {
        /// The edit.
        edit: Edit,
        /// Merge with the previous edit (continuous drag).
        merge: bool,
    },
    /// Move the playhead.
    Locate(Tick),
    /// Give the song other keys; the app asks whether its notes move along.
    ChangeKeys(musiton_core::scale::SongKeys),
    /// Play (or stop) a note on the live-MIDI track to hear it.
    PreviewNote {
        /// Start (true) or stop.
        on: bool,
        /// Key 0..127.
        key: u8,
    },
    /// Replace a track's device chain; the app allocates ids for new devices.
    NewDevice {
        /// Which track.
        track: musiton_core::ids::TrackId,
        /// The new chain.
        devices: Vec<musiton_project::DeviceSlot>,
    },
    /// Replace a track's MIDI effects; the app allocates ids for new ones.
    NewMidiEffects {
        /// Which track.
        track: musiton_core::ids::TrackId,
        /// The new MIDI effects, in order.
        devices: Vec<musiton_project::DeviceSlot>,
    },
    /// Move an effect (or a MIDI effect) to the end of another track's chain (or MIDI
    /// effects).
    MoveDevice {
        /// Track it comes from.
        from: musiton_core::ids::TrackId,
        /// The effect.
        device: musiton_core::ids::DeviceId,
        /// Track it goes to.
        to: musiton_core::ids::TrackId,
    },
    /// Ask the user for a sample file and put it into the track's sampler.
    LoadSample {
        /// Which track.
        track: musiton_core::ids::TrackId,
        /// Pad key in drum mode; `None` = the melodic sample.
        key: Option<u8>,
    },
    /// Ask the user for a recording of a room and give it to the convolution reverb.
    LoadRoom {
        /// Which track.
        track: musiton_core::ids::TrackId,
        /// The effect.
        device: musiton_core::ids::DeviceId,
    },
    /// Link the next MIDI controller knob that moves to this parameter.
    MidiLearn {
        /// The track.
        track: musiton_core::ids::TrackId,
        /// The device.
        device: musiton_core::ids::DeviceId,
        /// The parameter.
        param: u64,
    },
    /// Load a General MIDI sound (from the GM sound set, or the SoundFont the track's
    /// sample instrument already plays).
    LoadGm {
        /// The track.
        track: musiton_core::ids::TrackId,
        /// Bank (128 = drum kits).
        bank: u16,
        /// Program 0 … 127.
        program: u16,
    },
    /// Ask the user for an SFZ file or SoundFont and put it into the track's sample
    /// instrument.
    LoadSfz {
        /// Which track.
        track: musiton_core::ids::TrackId,
    },
    /// Move a parameter of a plugin device (normalized value).
    PluginParam {
        /// The device.
        device: musiton_core::ids::DeviceId,
        /// The plugin's parameter id.
        param: u32,
        /// New value 0..1.
        value: f64,
    },
    /// Open the plugin's own editor window.
    OpenPluginEditor(musiton_core::ids::DeviceId),
    /// Load a plugin device again after it failed.
    RestartPlugin(musiton_core::ids::DeviceId),
    /// Switch running a plugin device in its own process on or off.
    SetPluginSandbox {
        /// The device.
        device: musiton_core::ids::DeviceId,
        /// Whether to use the sandbox.
        on: bool,
    },
    /// Save the current settings as a user preset.
    SavePreset {
        /// Device type.
        type_id: String,
        /// Preset name.
        name: String,
        /// Parameter values.
        params: Vec<(u64, f32)>,
    },
    /// Play an audio clip backwards: the app writes a reversed copy of its file.
    ReverseClip {
        /// Track of the clip.
        track: musiton_core::ids::TrackId,
        /// The clip.
        clip: musiton_core::ids::ClipId,
    },
    /// Write the melody of an audio clip as notes onto a new instrument track.
    MelodyToNotes {
        /// Track of the clip.
        track: musiton_core::ids::TrackId,
        /// The clip.
        clip: musiton_core::ids::ClipId,
        /// With its slides and vibrato.
        bends: bool,
    },
    /// Cut an audio clip at its hits onto a new track that plays it as before.
    SliceClip {
        /// Track of the clip.
        track: musiton_core::ids::TrackId,
        /// The clip.
        clip: musiton_core::ids::ClipId,
        /// What plays the slices.
        to: SliceTo,
    },
    /// Mix audio clips of one track into one new file and one clip in their place.
    ConsolidateAudio {
        /// The track.
        track: musiton_core::ids::TrackId,
        /// Its clips to mix.
        clips: Vec<musiton_core::ids::ClipId>,
    },
    /// Open a MIDI clip in the piano roll.
    OpenEditor {
        /// Track of the clip.
        track: musiton_core::ids::TrackId,
        /// The clip.
        clip: musiton_core::ids::ClipId,
        /// Show the piano roll over the full height (a double-click on the clip).
        full: bool,
    },
    /// Put an instrument, MIDI effect or effect from the browser on a track: an instrument
    /// replaces the track's instrument, a MIDI effect goes to the end of its MIDI effects
    /// (instrument tracks only), an effect to the end of its chain. `None` (or a track that
    /// cannot take it) makes a new track for it.
    DropDevice {
        /// Target track.
        track: Option<musiton_core::ids::TrackId>,
        /// The device.
        drop: DeviceDrop,
    },
    /// Add a copy of a track (devices, clips and automation) right after it.
    DuplicateTrack(musiton_core::ids::TrackId),
    /// Render a track and let it play the rendering.
    Freeze(musiton_core::ids::TrackId),
    /// Let a frozen track play its instrument and effects again.
    Unfreeze(musiton_core::ids::TrackId),
    /// Render a track to a new audio track.
    Bounce(musiton_core::ids::TrackId),
    /// Import audio files as clips.
    Import {
        /// Files to import.
        files: Vec<std::path::PathBuf>,
        /// Track to put them on; `None` = new track(s).
        track: Option<musiton_core::ids::TrackId>,
        /// Start position.
        at: Tick,
    },
}

/// Consumes a copy request (Ctrl+C) and returns whether there was one. The system turns
/// Ctrl+C into a copy event instead of a key press.
pub fn take_copy(ui: &egui::Ui) -> bool {
    take_event(ui, |e| matches!(e, egui::Event::Copy))
}

/// Consumes a cut request (Ctrl+X) and returns whether there was one.
pub fn take_cut(ui: &egui::Ui) -> bool {
    take_event(ui, |e| matches!(e, egui::Event::Cut))
}

/// Consumes a paste request (Ctrl+V) and returns whether there was one. The system only
/// reports it while its clipboard holds something, so copying also puts a short text there
/// (see [`mark_clipboard`]).
pub fn take_paste(ui: &egui::Ui) -> bool {
    take_event(ui, |e| {
        matches!(e, egui::Event::Paste(_) | egui::Event::PasteImage(_))
    })
}

/// Puts a note on the system clipboard so that Ctrl+V is reported later.
pub fn mark_clipboard(ctx: &egui::Context, what: &str) {
    ctx.copy_text(format!("Musiton {what}"));
}

fn take_event(ui: &egui::Ui, wanted: impl Fn(&egui::Event) -> bool) -> bool {
    // The shortcuts window waits for a key and answers itself.
    if keymap::choosing(ui.ctx()) {
        return false;
    }
    ui.input_mut(|i| {
        let before = i.events.len();
        i.events.retain(|e| !wanted(e));
        i.events.len() != before
    })
}

/// `true` while a text field (or a number field in typing mode) has keyboard focus,
/// so single-key shortcuts must be ignored.
pub fn text_input_focused(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.focused())
        .is_some_and(|id| egui::TextEdit::load_state(ctx, id).is_some())
}

/// Fill of a switched-on mute button.
pub const MUTE_COLOR: egui::Color32 = egui::Color32::from_rgb(230, 126, 34);
/// Fill of a switched-on solo button.
pub const SOLO_COLOR: egui::Color32 = egui::Color32::from_rgb(241, 196, 15);

/// A small on/off button that is filled with `on_color` while on (mute, solo).
pub fn toggle_chip(
    ui: &mut egui::Ui,
    on: bool,
    text: &str,
    on_color: egui::Color32,
) -> egui::Response {
    let text = egui::RichText::new(text).font(look::title_font(11.0));
    let button = if on {
        egui::Button::new(text.color(egui::Color32::BLACK)).fill(on_color)
    } else {
        egui::Button::new(text)
    };
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = egui::vec2(4.0, 1.0);
        ui.spacing_mut().interact_size.y = 19.0;
        ui.add(button.min_size(egui::vec2(21.0, 19.0)))
    })
    .inner
}
