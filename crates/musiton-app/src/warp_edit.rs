//! The assistant's `warp_clip`: switches warping of an audio clip on or off, sets the file's
//! tempo, places markers and draws hits to the grid.

use musiton_core::Tick;
use musiton_project::snap::Snap;
use musiton_project::{clip_edit, links, AudioClip, Clip, Edit, Project};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::ai::beat_tick;
use crate::App;

/// A moment of the file and its place in the song.
#[derive(Debug, Clone, Deserialize)]
pub struct Place {
    /// Seconds of the file after the clip's start.
    pub secs: f64,
    /// The bar it plays in (1 = song start).
    pub bar: f64,
    /// Beats after the start of the bar.
    #[serde(default)]
    pub beat: f64,
}

/// What to change; nothing = only tell the hits.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct WarpChange {
    /// Warp on or off.
    #[serde(default)]
    pub on: Option<bool>,
    /// The file's tempo.
    #[serde(default)]
    pub bpm: Option<f64>,
    /// Markers in place of the ones there are.
    #[serde(default)]
    pub markers: Option<Vec<Place>>,
    /// Draw the hits to this grid ("1/16").
    #[serde(default)]
    pub quantize: Option<String>,
    /// How far (0..1, default 1).
    #[serde(default)]
    pub strength: Option<f64>,
}

impl WarpChange {
    /// The edits that change clip `a` of `track`, whose hits are `hits` (seconds after its
    /// start), and the clip as it is then.
    fn edits(
        &self,
        p: &Project,
        track: musiton_core::ids::TrackId,
        a: &AudioClip,
        hits: &[f64],
    ) -> Result<(Vec<Edit>, AudioClip), String> {
        let more = self.markers.is_some() || self.quantize.is_some();
        if self.on == Some(false) {
            if more || self.bpm.is_some() {
                return Err(
                    "on false goes alone: without warping there is no tempo and no \
                            marker"
                        .into(),
                );
            }
            let clip = clip_edit::with_warp(a, None, &p.tempo, f64::from(p.sample_rate));
            return Ok((links::warp(p, track, a, None), clip));
        }
        let mut edits = Vec::new();
        let mut clip = a.clone();
        let song = p.tempo.bpm_at(a.start.0 as f64);
        let bpm = self
            .bpm
            .or_else(|| (a.warp.is_none() && (more || self.on == Some(true))).then_some(song));
        if let Some(bpm) = bpm {
            if !(20.0..=999.0).contains(&bpm) {
                return Err("bpm goes from 20 to 999".into());
            }
            edits = links::warp(p, track, a, Some(bpm));
            clip = clip_edit::with_warp(a, Some(bpm), &p.tempo, f64::from(p.sample_rate));
        }
        let meter = p.meter();
        if let (Some(places), Some(w)) = (&self.markers, &mut clip.warp) {
            w.markers.clear();
            for m in places {
                let tick = Tick(beat_tick(&meter, m.bar, m.beat)?.0 - a.start.0);
                let placed = w.put(m.secs, tick);
                if placed != Some(tick) {
                    return Err(format!(
                        "the marker at {} s cannot be at bar {} beat {}: markers must keep \
                         their order and distance, and the clip's start is always held",
                        m.secs, m.bar, m.beat
                    ));
                }
            }
        }
        if let Some(grid) = &self.quantize {
            let snap = Snap::ALL
                .into_iter()
                .find(|s| *s != Snap::Off && s.label().eq_ignore_ascii_case(grid.trim()))
                .ok_or_else(|| format!("no grid {grid:?} (use Bar, 1/4, 1/8, 1/16, 1/8T …)"))?;
            let strength = self.strength.unwrap_or(1.0);
            if !(0.0..=1.0).contains(&strength) {
                return Err("strength goes from 0 to 1".into());
            }
            clip_edit::quantize_hits(&mut clip, hits, snap, strength, &meter);
        }
        if more {
            edits.push(Edit::ReplaceClip {
                track,
                clip: Clip::Audio(clip.clone()),
            });
        }
        Ok((edits, clip))
    }
}

/// The clip's warping and where its hits play.
fn report(p: &Project, a: &AudioClip, hits: &[f64]) -> Value {
    let meter = p.meter();
    let place = |secs: f64, tick: f64| {
        let bar = meter.bar_start(Tick(tick.max(0.0) as i64));
        let beat = (tick - bar.0 as f64) / musiton_core::PPQ as f64;
        json!({"secs": (secs * 1e4).round() / 1e4, "bar": meter.bar_index(bar) + 1,
            "beat": (beat * 1e3).round() / 1e3})
    };
    let start = a.start.0 as f64;
    let hits: Vec<Value> = hits
        .iter()
        .map(|h| (*h, a.tick_at_source_secs(&p.tempo, *h)))
        .filter(|(_, t)| *t >= start && *t < start + a.length.0 as f64)
        .map(|(h, t)| place(h, t))
        .collect();
    let markers = a.warp.iter().flat_map(|w| &w.markers);
    let markers: Vec<Value> = markers
        .map(|m| place(m.secs, start + m.tick.0 as f64))
        .collect();
    json!({"ok": true, "clip": a.id.0, "bpm": a.warp.as_ref().map(|w| w.bpm),
        "markers": markers, "hits": hits})
}

impl App {
    /// Answers `warp_clip`: one undo step, or none when nothing is to be changed.
    pub(crate) fn warp_clip(
        &mut self,
        track: &crate::ai::TrackRef,
        clip: Option<u64>,
        bar: Option<f64>,
        change: &WarpChange,
    ) -> Result<Value, String> {
        let p = &self.doc.project;
        let track = crate::ai::find_track(p, track)?;
        let Clip::Audio(a) = crate::ai::find_clip(p, track, clip, bar)? else {
            return Err("Only audio clips can be warped.".into());
        };
        let audio = self
            .assets
            .original(a.asset)
            .ok_or("The clip's audio is not loaded.")?;
        let offset = a.source_offset.0 as f64 / f64::from(audio.sample_rate.max(1));
        let hits: Vec<f64> = crate::slicing::hits(audio)
            .into_iter()
            .map(|h| h - offset)
            .collect();
        let (edits, clip) = change.edits(p, track, &a, &hits)?;
        if !edits.is_empty() {
            let done = self.doc.perform(Edit::Batch(edits), false);
            done.map_err(|e| format!("Warping failed: {e}"))?;
        }
        Ok(report(&self.doc.project, &clip, &hits))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_core::ids::{ClipId, TrackId};
    use musiton_core::PPQ;

    fn clip() -> AudioClip {
        AudioClip {
            id: ClipId(3),
            start: Tick(4 * PPQ),
            length: Tick(4 * PPQ),
            ..AudioClip::default()
        }
    }

    fn change(json: Value) -> Result<(usize, Value), String> {
        let p = Project::default();
        let c: WarpChange = serde_json::from_value(json).unwrap();
        // 120 BPM: hits near the beats of bar 2.
        let hits = [0.0, 0.53, 0.98, 1.5, 9.0];
        let (edits, a) = c.edits(&p, TrackId(1), &clip(), &hits)?;
        Ok((edits.len(), report(&p, &a, &hits)))
    }

    #[test]
    fn the_assistant_sees_moves_and_quantizes_hits() {
        let (n, r) = change(json!({})).unwrap();
        assert_eq!((n, r["bpm"].clone()), (0, Value::Null));
        // The hit behind the clip's end is left out.
        assert_eq!(r["hits"].as_array().unwrap().len(), 4);
        assert_eq!(r["hits"][1], json!({"secs": 0.53, "bar": 2, "beat": 1.06}));

        let (n, r) = change(json!({"quantize": "1/4"})).unwrap();
        assert_eq!((n, r["bpm"].clone()), (2, json!(120.0)));
        let beats: Vec<f64> = (0..4)
            .map(|i| r["hits"][i]["beat"].as_f64().unwrap())
            .collect();
        assert_eq!(beats, [0.0, 1.0, 2.0, 3.0]);

        let m = json!([{"secs": 0.53, "bar": 2, "beat": 1.25}]);
        let (_, r) = change(json!({"markers": m})).unwrap();
        assert_eq!(r["markers"][0]["beat"], 1.25);
        assert_eq!(r["hits"][1]["beat"], 1.25);

        let m = json!([{"secs": 0.5, "bar": 1}]);
        assert!(change(json!({"markers": m})).unwrap_err().contains("order"));
        assert!(change(json!({"quantize": "1/5"})).is_err());
        assert!(change(json!({"on": false, "bpm": 100})).is_err());
        assert_eq!(change(json!({"on": false})).unwrap().1["bpm"], Value::Null);
    }
}
