//! Musiton project model (the UI-side source of truth), persistence and undo/redo.

pub mod accompany;
pub mod cc_edit;
mod chords;
pub mod clip_edit;
pub mod comp;
mod edit;
mod file;
pub mod freeze;
pub mod generate;
pub mod groove;
pub mod keys;
pub mod links;
pub mod lyrics;
mod model;
pub mod note_edit;
pub mod note_tools;
mod pads;
pub mod parallel;
pub mod references;
mod repair;
pub mod score;
pub mod snap;
pub mod time_edit;
mod warp;

pub use chords::{chord_at, key_name, stacked, ChordMark, NOTE_NAMES, SHAPES};
pub use edit::{Edit, EditError, UndoStack};
pub use file::{
    load, load_repaired, migrate, project_dir_for, save, write_atomic, write_file, ProjectError,
    CURRENT_VERSION, EXTENSION,
};
pub use freeze::Frozen;
pub use model::{
    Asset, AudioClip, AutoMode, AutoPoint, AutomationLane, CcEvent, ChannelStrip, Clip, DeviceKind,
    DeviceSlot, InputRoute, Marker, MidiClip, MidiMap, ModKind, ModTarget, Modulator, MonitorMode,
    Note, OutputRoute, ParamTarget, Project, RecordSetup, SampleZone, SendRoute, Track, TrackKind,
    Video, PAN_PARAM, VOLUME_PARAM,
};
pub use pads::{pads_shown, with_pad, Pad, PAD_COLUMNS};
pub use parallel::{ParallelPath, PathRef};
pub use repair::{damage, repair};
pub use warp::{Warp, WarpMarker};
