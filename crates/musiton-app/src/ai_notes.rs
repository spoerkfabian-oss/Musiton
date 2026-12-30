//! The assistant's note tools: chopping, stretching and grooving the notes of a clip.

use musiton_core::ids::ClipId;
use musiton_core::PPQ;
use musiton_project::groove::{Amount, Groove, READY};
use musiton_project::note_tools::{chop, stretched, RHYTHMS};
use musiton_project::{Clip, Edit, MidiClip, Project};
use serde_json::{json, Value};

use crate::ai::{find_track, TrackRef};

/// Which notes: those that start in a beat range of a clip.
pub struct Part {
    /// The track.
    pub track: TrackRef,
    /// Clip id.
    pub clip: u64,
    /// Range start in beats from the clip start (default 0).
    pub from_beat: Option<f64>,
    /// Range end in beats (default the clip end).
    pub to_beat: Option<f64>,
}

/// Runs `change` on the clip and its notes in `part`; it returns the new notes.
fn change_notes(
    p: &Project,
    part: &Part,
    change: impl Fn(&MidiClip, &[usize]) -> Result<Vec<musiton_project::Note>, String>,
) -> Result<(Edit, Value), String> {
    let track = find_track(p, &part.track)?;
    let t = p.track(track).ok_or("no track")?;
    let id = ClipId(part.clip);
    let Some(Clip::Midi(old)) = t.clips.iter().find(|c| c.id() == id) else {
        return Err(format!("{} has no MIDI clip {}", t.name, part.clip));
    };
    let beats = |b: f64| (b * PPQ as f64).round() as i64;
    let from = part.from_beat.map_or(0, beats);
    let to = part.to_beat.map_or(old.length.0, beats);
    let inside = |n: &musiton_project::Note| (from..to).contains(&n.start.0);
    let idx: Vec<usize> = (0..old.notes.len())
        .filter(|&i| old.notes.get(i).is_some_and(inside))
        .collect();
    if idx.is_empty() {
        return Err("no notes start in that range".into());
    }
    let mut clip = old.clone();
    clip.notes = change(old, &idx)?;
    if clip.notes == old.notes {
        return Err("that changes nothing".into());
    }
    let count = clip.notes.len();
    Ok((
        Edit::ReplaceClip {
            track,
            clip: Clip::Midi(clip),
        },
        json!({"notes": count, "changed": idx.len()}),
    ))
}

/// Cuts notes into a rhythm of `step`s ("1/16" by default).
pub fn chop_edit(
    p: &Project,
    part: &Part,
    step: Option<&str>,
    rhythm: Option<&str>,
) -> Result<(Edit, Value), String> {
    let step = crate::ai_generate::length_of(step.unwrap_or("1/16"))?;
    let name = rhythm.unwrap_or("Even");
    let (_, parts) = RHYTHMS
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .ok_or_else(|| {
            let all: Vec<&str> = RHYTHMS.iter().map(|r| r.0).collect();
            format!("unknown rhythm {name:?}; use one of {}", all.join(", "))
        })?;
    change_notes(p, part, |clip, idx| {
        let (notes, _) = chop(&clip.notes, idx, step, parts);
        if notes.len() == clip.notes.len() {
            return Err("nothing to cut: the notes are not longer than the first piece".into());
        }
        Ok(notes)
    })
}

/// Gives notes a ready groove or that of the clip `from`.
pub fn groove_edit(
    p: &Project,
    part: &Part,
    name: Option<&str>,
    from: Option<u64>,
    amount: Amount,
) -> Result<(Edit, Value), String> {
    let bar_of = |clip: &MidiClip| p.meter().sig_at(clip.start).ticks_per_bar();
    let groove = match (name, from) {
        (Some(name), None) => {
            let ready = READY.iter().find(|r| r.0.eq_ignore_ascii_case(name));
            ready.map(Groove::from).ok_or_else(|| {
                let all: Vec<&str> = READY.iter().map(|r| r.0).collect();
                format!("unknown groove {name:?}; use one of {}", all.join(", "))
            })?
        }
        (None, Some(id)) => {
            let mut clips = p.tracks.iter().flat_map(|t| &t.clips);
            let Some(Clip::Midi(source)) = clips.find(|c| c.id() == ClipId(id)) else {
                return Err(format!("there is no MIDI clip {id}"));
            };
            Groove::of(
                &source.notes,
                source.length.0,
                bar_of(source),
                String::new(),
            )
            .ok_or_else(|| format!("clip {id} has no notes"))?
        }
        _ => return Err("give either groove or from_clip".into()),
    };
    change_notes(p, part, |clip, idx| {
        Ok(groove.apply(&clip.notes, idx, bar_of(clip), amount))
    })
}

/// Makes a phrase `factor` times as long, from its first note on.
pub fn stretch_edit(p: &Project, part: &Part, factor: f64) -> Result<(Edit, Value), String> {
    if !(0.05..=20.0).contains(&factor) {
        return Err("factor must be between 0.05 and 20".into());
    }
    // Exact for halves, thirds and the like.
    let (old, new) = (6_000, (factor * 6_000.0).round() as i64);
    change_notes(p, part, |clip, idx| {
        let notes = stretched(&clip.notes, idx, old, new);
        let late = idx.iter().filter_map(|&i| notes.get(i));
        let late = late.filter(|n| n.start.0 >= clip.length.0).count();
        if late > 0 {
            return Err(format!(
                "{late} notes would start after the end of the clip; make the clip longer first"
            ));
        }
        Ok(notes)
    })
}
