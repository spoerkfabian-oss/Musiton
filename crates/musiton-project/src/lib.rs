//! Musiton project model (the UI-side source of truth), persistence and undo/redo.

mod chords;
mod edit;
mod file;
mod model;
mod pads;

pub use chords::{chord_at, key_name, ChordMark, NOTE_NAMES, SHAPES};
pub use edit::{Edit, EditError, UndoStack};
pub use file::{
    load, migrate, project_dir_for, save, write_atomic, write_file, ProjectError, CURRENT_VERSION,
    EXTENSION,
};
pub use model::{
    Asset, AudioClip, AutoMode, AutoPoint, AutomationLane, CcEvent, ChannelStrip, Clip, DeviceKind,
    DeviceSlot, InputRoute, Marker, MidiClip, MidiMap, ModKind, ModTarget, Modulator, MonitorMode,
    Note, OutputRoute, ParamTarget, Project, RecordSetup, SampleZone, SendRoute, Track, TrackKind,
    Video, Warp, PAN_PARAM, VOLUME_PARAM,
};
pub use pads::{Pad, PAD_COUNT};
