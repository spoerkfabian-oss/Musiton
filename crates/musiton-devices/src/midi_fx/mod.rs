//! Built-in MIDI effects (they implement `musiton_engine::midi_fx::MidiEffect`): they
//! change the notes of an instrument track before its instrument plays them.
//!
//! Parameter ids are their index; choice lists only ever grow at the end (songs store the
//! index).

pub mod arp;
pub mod chord;
pub mod note_length;
pub mod random;
pub mod scale;
pub mod velocity;

use musiton_core::ids::ParamId;
use musiton_core::params::ParamInfo;
use musiton_core::scale::{Scale, ScaleKind, SCALES};
use musiton_engine::midi_fx::{EventBuf, NoteLedger};
use musiton_engine::node::{Event, EventKind};

/// Names of [`SCALES`], in their order (a choice parameter's options).
pub const SCALE_NAMES: [&str; SCALES.len()] = {
    let mut names = [""; SCALES.len()];
    let mut i = 0;
    while i < SCALES.len() {
        names[i] = SCALES[i].name;
        i += 1;
    }
    names
};

/// Parameter values of an effect, set within their ranges.
#[derive(Debug, Clone)]
pub(crate) struct Values<const N: usize> {
    params: &'static [ParamInfo; N],
    values: [f32; N],
}

impl<const N: usize> Values<N> {
    /// Every parameter at its default.
    pub(crate) fn new(params: &'static [ParamInfo; N]) -> Self {
        let mut values = [0.0; N];
        for (v, p) in values.iter_mut().zip(params.iter()) {
            *v = p.default;
        }
        Self { params, values }
    }

    /// Sets parameter `id` (clamped; ignored when unknown or not a number).
    pub(crate) fn set(&mut self, id: ParamId, value: f32) {
        let i = id.0 as usize;
        if let (Some(v), Some(p)) = (self.values.get_mut(i), self.params.get(i)) {
            if value.is_finite() {
                *v = p.clamp(value);
            }
        }
    }

    /// Value of parameter `i`.
    pub(crate) fn get(&self, i: usize) -> f32 {
        self.values.get(i).copied().unwrap_or(0.0)
    }

    /// Value of parameter `i` as an index or whole number.
    pub(crate) fn index(&self, i: usize) -> usize {
        self.get(i).round().max(0.0) as usize
    }

    /// Value of parameter `i` as a switch.
    pub(crate) fn on(&self, i: usize) -> bool {
        self.get(i) > 0.5
    }

    /// The parameter descriptions.
    pub(crate) fn params(&self) -> &'static [ParamInfo] {
        self.params
    }
}

/// The scale chosen by a key and a scale parameter.
fn scale_of(key: usize, scale: usize) -> Scale {
    let kind: ScaleKind = SCALES.get(scale).copied().unwrap_or(SCALES[0]);
    Scale {
        root: (key % 12) as u8,
        kind,
    }
}

/// The scale of an effect whose own is `key` and `scale`: the song's when it follows it and
/// the song has one.
pub(crate) fn scale_in(ctx_key: Option<Scale>, follow: bool, key: usize, scale: usize) -> Scale {
    ctx_key
        .filter(|_| follow)
        .unwrap_or_else(|| scale_of(key, scale))
}

/// Most notes one input note can turn into (chord: the note and six more).
pub(crate) const MAX_MAPPED: usize = 7;

/// What an effect sent for one held input note.
#[derive(Debug, Clone, Copy, Default)]
struct Mapped {
    /// 0 = nothing known, 1 = sent `keys`, 2 = sent nothing (swallow the note-off).
    state: u8,
    n: u8,
    keys: [u8; MAX_MAPPED],
}

const UNKNOWN: u8 = 0;
const SENT: u8 = 1;
const SWALLOW: u8 = 2;

/// What a [`KeyMap`] knows about an input note when its note-off arrives.
pub(crate) enum Release {
    /// Nothing: pass the note-off on unchanged.
    Unknown,
    /// Nothing was sent for it: drop the note-off.
    Swallow,
    /// These keys were sent: end them.
    Keys([u8; MAX_MAPPED], usize),
}

/// For each held input note (channel, key): which output keys it started. Lets an effect
/// end exactly the notes a key started even when its knobs moved in between.
pub(crate) struct KeyMap {
    notes: Box<[[Mapped; 128]; 16]>,
}

impl Default for KeyMap {
    fn default() -> Self {
        Self {
            notes: Box::new([[Mapped::default(); 128]; 16]),
        }
    }
}

impl KeyMap {
    fn slot(&mut self, ch: u8, key: u8) -> Option<&mut Mapped> {
        self.notes
            .get_mut(usize::from(ch))
            .and_then(|k| k.get_mut(usize::from(key)))
    }

    /// Input note (ch, key) started `keys` (none: it was dropped).
    pub(crate) fn sent(&mut self, ch: u8, key: u8, keys: &[u8]) {
        if let Some(m) = self.slot(ch, key) {
            let n = keys.len().min(MAX_MAPPED);
            m.keys[..n].copy_from_slice(keys.get(..n).unwrap_or_default());
            m.n = n as u8;
            m.state = if n == 0 { SWALLOW } else { SENT };
        }
    }

    /// The note-off of (ch, key) arrived: what it started (forgotten afterwards).
    pub(crate) fn release(&mut self, ch: u8, key: u8) -> Release {
        let Some(m) = self.slot(ch, key) else {
            return Release::Unknown;
        };
        let was = std::mem::take(m);
        match was.state {
            SENT => Release::Keys(was.keys, usize::from(was.n)),
            SWALLOW => Release::Swallow,
            _ => Release::Unknown,
        }
    }

    /// What the held input note (ch, key) started; `None` if the effect does not know it.
    pub(crate) fn sounding(&self, ch: u8, key: u8) -> Option<&[u8]> {
        let m = self.notes.get(usize::from(ch))?.get(usize::from(key))?;
        match m.state {
            SENT => m.keys.get(..usize::from(m.n)),
            SWALLOW => Some(&[]),
            _ => None,
        }
    }

    /// After the effect ended its notes: swallow the note-offs of the held input notes.
    pub(crate) fn swallow_all(&mut self) {
        for m in self.notes.iter_mut().flatten() {
            if m.state != UNKNOWN {
                *m = Mapped {
                    state: SWALLOW,
                    ..Mapped::default()
                };
            }
        }
    }

    /// Forgets every input note.
    pub(crate) fn clear(&mut self) {
        for m in self.notes.iter_mut().flatten() {
            *m = Mapped::default();
        }
    }
}

/// The note-on/off logic shared by the effects that map each input note to a set of output
/// notes when it starts (chord, scale): `map` gives the notes (key, velocity) for a note-on.
pub(crate) fn map_notes(
    input: &[Event],
    out: &mut EventBuf,
    keys: &mut KeyMap,
    ledger: &mut NoteLedger,
    mut map: impl FnMut(u8, f32, &mut [(u8, f32); MAX_MAPPED]) -> usize,
) {
    for e in input {
        match e.kind {
            EventKind::NoteOn { ch, key, vel } => {
                // A key struck again while it still sounds: end what it started first.
                release(e.offset, ch, key, keys, ledger, out, false);
                let mut notes = [(0u8, 0.0f32); MAX_MAPPED];
                let n = map(key, vel, &mut notes).min(MAX_MAPPED);
                let mut sent = [0u8; MAX_MAPPED];
                let mut count = 0;
                for &(k, v) in notes.get(..n).unwrap_or_default() {
                    let on = EventKind::NoteOn { ch, key: k, vel: v };
                    if ledger.emit(out, e.offset, on) {
                        if let Some(s) = sent.get_mut(count) {
                            *s = k;
                            count += 1;
                        }
                    }
                }
                keys.sent(ch, key, sent.get(..count).unwrap_or_default());
            }
            EventKind::NoteOff { ch, key } => {
                release(e.offset, ch, key, keys, ledger, out, true);
            }
            EventKind::Tune { ch, key, .. } | EventKind::Shade { ch, key, .. } => {
                let Some(sent) = keys.sounding(ch, key) else {
                    out.push(*e);
                    continue;
                };
                for &key in sent {
                    let kind = match e.kind {
                        EventKind::Tune { semis, .. } => EventKind::Tune { ch, key, semis },
                        EventKind::Shade { shade, .. } => EventKind::Shade { ch, key, shade },
                        other => other,
                    };
                    out.push_at(e.offset, kind);
                }
            }
            EventKind::AllNotesOff => {
                keys.clear();
                ledger.clear();
                out.push(*e);
            }
            _ => {
                out.push(*e);
            }
        }
    }
}

/// Ends what input note (ch, key) started; an unknown note's note-off passes on when
/// `pass_unknown`.
fn release(
    offset: u32,
    ch: u8,
    key: u8,
    keys: &mut KeyMap,
    ledger: &mut NoteLedger,
    out: &mut EventBuf,
    pass_unknown: bool,
) {
    match keys.release(ch, key) {
        Release::Keys(sent, n) => {
            for &k in sent.get(..n).unwrap_or_default() {
                ledger.emit(out, offset, EventKind::NoteOff { ch, key: k });
            }
        }
        Release::Unknown if pass_unknown => {
            out.push_at(offset, EventKind::NoteOff { ch, key });
        }
        _ => {}
    }
}

/// Velocity 0..1 from a MIDI value 1..127.
pub(crate) fn vel_of(midi: f32) -> f32 {
    (midi / 127.0).clamp(1.0 / 127.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_names_follow_the_scales() {
        for (name, kind) in SCALE_NAMES.iter().zip(SCALES.iter()) {
            assert_eq!(*name, kind.name);
        }
    }
}
