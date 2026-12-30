//! Pan and filter of a single note.

use serde::{Deserialize, Serialize};

/// Where a note sits and how dark or thin it is, on top of what its instrument does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NoteShade {
    /// -100 (left) to 100 (right).
    pub pan: i8,
    /// -100 (only the lows are left) to 100 (only the highs); 0 = no filter.
    pub tone: i8,
}

impl NoteShade {
    /// Whether the note sounds as its instrument plays it.
    pub fn is_plain(&self) -> bool {
        *self == Self::default()
    }

    /// Both values within their range.
    pub fn clamped(self) -> Self {
        Self {
            pan: self.pan.clamp(-100, 100),
            tone: self.tone.clamp(-100, 100),
        }
    }
}
