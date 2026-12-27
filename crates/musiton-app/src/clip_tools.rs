//! Clip and time tools: play a clip backwards, consolidate clips (both write a new
//! audio file), replace the song after inserting or duplicating time.

use std::path::Path;

use musiton_core::audio::AudioData;
use musiton_core::ids::{AssetId, ClipId, TrackId};
use musiton_core::{MeterSegment, SamplePos, TempoMap, Tick};
use musiton_engine::node::{AudioIo, AudioNode, ProcessContext};
use musiton_engine::nodes::{ClipPlayer, PlayerClip};
use musiton_project::{Asset, AudioClip, Clip, Edit};

use crate::{engine_graph, App};

/// Block size of the offline mix.
const BLOCK: usize = 1024;

impl App {
    /// Replaces the file of an audio clip by a reversed copy, so the same part of the
    /// audio plays backwards.
    pub(crate) fn reverse_clip(&mut self, track: TrackId, clip: ClipId) {
        let Some(dir) = self.audio_dir() else {
            return;
        };
        let p = &self.doc.project;
        let Some(Clip::Audio(a)) = p
            .track(track)
            .and_then(|t| t.clips.iter().find(|c| c.id() == clip))
            .cloned()
        else {
            return;
        };
        let Some(audio) = self.assets.original(a.asset).cloned() else {
            self.set_status("The clip's audio is not loaded");
            return;
        };
        let stem = p
            .assets
            .iter()
            .find(|x| x.id == a.asset)
            .and_then(|x| {
                Path::new(&x.file)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| "Audio".to_owned());
        let rev = reversed(&audio);
        let name = free_name(&dir, &format!("{stem} reversed"));
        if let Err(e) = musiton_io::file::write_wav(&rev, &dir.join(&name)) {
            self.set_status(format!("Writing the reversed audio failed: {e}"));
            return;
        }
        let sr = f64::from(audio.sample_rate.max(1));
        let end = Tick(a.start.0 + a.length.0);
        let used =
            musiton_project::clip_edit::clip_frames(&a, &p.tempo, a.start, end, sr).max(0) as u64;
        let total = audio.frames() as u64;
        let asset = AssetId(self.doc.project.alloc_id());
        let mut c = a.clone();
        c.asset = asset;
        c.source_offset = SamplePos(total.saturating_sub(a.source_offset.0 + used));
        c.warp = a.warp.as_ref().map(|w| w.reversed(a.length));
        c.fade_in = a.fade_out;
        c.fade_out = a.fade_in;
        self.assets.insert(asset, rev);
        self.perform_clip_tool(
            vec![
                Edit::AddAsset(Some(Asset {
                    id: asset,
                    file: format!("audio/{name}"),
                })),
                Edit::ReplaceClip {
                    track,
                    clip: Clip::Audio(c),
                },
            ],
            "Reversed the clip",
        );
    }

    /// Mixes the (unmuted) audio clips `clips` of `track` into one new file and puts one
    /// clip in their place.
    pub(crate) fn consolidate_audio(&mut self, track: TrackId, clips: &[ClipId]) {
        let Some(t) = self.doc.project.track(track) else {
            return;
        };
        let track_name = t.name.clone();
        let chosen: Vec<AudioClip> = t
            .clips
            .iter()
            .filter_map(|c| match c {
                Clip::Audio(a) if clips.contains(&a.id) && !a.muted => Some(a.clone()),
                _ => None,
            })
            .collect();
        if chosen.len() < 2 {
            return;
        }
        let Some(dir) = self.audio_dir() else {
            return;
        };
        let p = &self.doc.project;
        let rate = self
            .output
            .as_ref()
            .map_or(p.sample_rate, |(_, e)| e.sample_rate() as u32);
        let players: Option<Vec<PlayerClip>> = chosen
            .iter()
            .map(|a| engine_graph::player_clip(a, &p.tempo, &self.assets, rate))
            .collect();
        let Some(players) = players else {
            self.set_status("Wait until all clips are loaded (and warped), then try again");
            return;
        };
        let from = chosen.iter().map(|a| a.start).min().unwrap_or(Tick(0));
        let to = chosen
            .iter()
            .map(|a| Tick(a.start.0 + a.length.0))
            .max()
            .unwrap_or(from);
        let mixed = render(players, &p.tempo, rate, from, to);
        let name = free_name(&dir, &format!("{track_name} consolidated"));
        if let Err(e) = musiton_io::file::write_wav(&mixed, &dir.join(&name)) {
            self.set_status(format!("Writing the consolidated audio failed: {e}"));
            return;
        }
        let removed: Vec<ClipId> = chosen.iter().map(|a| a.id).collect();
        let asset = AssetId(self.doc.project.alloc_id());
        let id = ClipId(self.doc.project.alloc_id());
        self.assets.insert(asset, mixed);
        let mut edits = vec![Edit::AddAsset(Some(Asset {
            id: asset,
            file: format!("audio/{name}"),
        }))];
        edits.extend(removed.into_iter().map(|clip| Edit::RemoveClip {
            track,
            clip,
            removed: None,
        }));
        edits.push(Edit::AddClip {
            track,
            clip: Some(Clip::Audio(AudioClip {
                id,
                asset,
                start: from,
                length: Tick(to.0 - from.0),
                ..AudioClip::default()
            })),
        });
        self.perform_clip_tool(edits, "Consolidated the clips");
    }

    /// Sample rate of the audio file `asset` (that of the song while it is not loaded).
    pub(crate) fn file_rate(&self, asset: AssetId) -> f64 {
        let song = self.doc.project.sample_rate;
        let audio = self.assets.original(asset);
        f64::from(audio.map_or(song, |a| a.sample_rate).max(1))
    }

    /// The song's audio folder (made if needed); `None` with a message for an unsaved song.
    pub(crate) fn audio_dir(&mut self) -> Option<std::path::PathBuf> {
        let Some(dir) = self.doc.dir().map(|d| d.join("audio")) else {
            self.set_status("Save the song first: the new audio file goes into its folder");
            return None;
        };
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.set_status(format!("Cannot create {}: {e}", dir.display()));
            return None;
        }
        Some(dir)
    }

    /// Replaces the song by `p` (one undo step), e.g. after inserting time.
    pub(crate) fn replace_project(&mut self, p: musiton_project::Project, done: &str) {
        self.perform_clip_tool(vec![Edit::ReplaceProject(Box::new(p))], done);
    }

    fn perform_clip_tool(&mut self, edits: Vec<Edit>, done: &str) {
        match self.doc.perform(Edit::Batch(edits), false) {
            Ok(()) => self.set_status(done),
            Err(e) => self.set_status(format!("Edit failed: {e}")),
        }
    }
}

/// `audio` played backwards.
fn reversed(audio: &AudioData) -> AudioData {
    AudioData {
        sample_rate: audio.sample_rate,
        channels: audio
            .channels
            .iter()
            .map(|c| c.iter().rev().copied().collect())
            .collect(),
    }
}

/// `<stem>.wav`, or `<stem> 2.wav`, … if that file exists in `dir`.
pub(crate) fn free_name(dir: &Path, stem: &str) -> String {
    let clean: String = stem
        .chars()
        .map(|c| if r#"\/:*?"<>|"#.contains(c) { '_' } else { c })
        .collect();
    (1..)
        .map(|i| {
            if i == 1 {
                format!("{clean}.wav")
            } else {
                format!("{clean} {i}.wav")
            }
        })
        .find(|n| !dir.join(n).exists())
        .unwrap_or_else(|| format!("{clean}.wav"))
}

/// The clips mixed from `from` to `to` (stereo, at `rate`).
pub(crate) fn render(
    clips: Vec<PlayerClip>,
    tempo: &TempoMap,
    rate: u32,
    from: Tick,
    to: Tick,
) -> AudioData {
    let sr = rate as f32;
    let start = tempo.tick_to_sample(from.0 as f64, f64::from(sr)).round() as u64;
    let end = tempo.tick_to_sample(to.0 as f64, f64::from(sr)).round() as u64;
    let total = end.saturating_sub(start) as usize;
    let mut player = ClipPlayer::new(clips);
    player.prepare(sr, BLOCK);
    let mut l = Vec::with_capacity(total);
    let mut r = Vec::with_capacity(total);
    let mut outs = vec![vec![0.0; BLOCK]; 2];
    let mut done = 0;
    while done < total {
        let n = BLOCK.min(total - done);
        let ctx = ProcessContext {
            sample_rate: sr,
            frames: n,
            playing: true,
            sample_pos: start + done as u64,
            tempo,
            meter: MeterSegment::default(),
            key: None,
            metronome: None,
            inputs: &[],
            recording: false,
            punch: None,
            live_midi: &[],
        };
        let mut io = AudioIo::new(&[], &mut outs, n);
        player.process(&ctx, &mut io, &[]);
        l.extend_from_slice(&outs[0][..n]);
        r.extend_from_slice(&outs[1][..n]);
        done += n;
    }
    AudioData {
        sample_rate: rate,
        channels: vec![l, r],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn reversing_mirrors_every_channel() {
        let a = AudioData {
            sample_rate: 48_000,
            channels: vec![vec![1.0, 2.0, 3.0], vec![4.0, 5.0, 6.0]],
        };
        assert_eq!(reversed(&a).channels, [[3.0, 2.0, 1.0], [6.0, 5.0, 4.0]]);
    }

    #[test]
    fn two_clips_are_mixed_into_one_file() {
        let tempo = TempoMap::constant(120.0);
        let ones = Arc::new(AudioData {
            sample_rate: 48_000,
            channels: vec![vec![1.0; 48_000]],
        });
        let clip = |start: i64| PlayerClip {
            start: Tick(start),
            end: Tick(start + 960),
            source_offset: 0,
            gain: 0.5,
            fade_in: Tick(0),
            fade_out: Tick(0),
            decay: Tick(0),
            sustain: 1.0,
            audio: ones.clone(),
        };
        // Two one-beat clips, the second starts half a beat later: they overlap.
        let out = render(
            vec![clip(0), clip(480)],
            &tempo,
            48_000,
            Tick(0),
            Tick(1440),
        );
        assert_eq!(out.frames(), 36_000);
        assert!((out.channels[0][100] - 0.5).abs() < 1e-6);
        assert!((out.channels[0][20_000] - 1.0).abs() < 1e-6);
        assert!((out.channels[1][30_000] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn free_names_count_up() {
        let dir = std::env::temp_dir().join(format!("musiton-free-name-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(free_name(&dir, "Vox: take"), "Vox_ take.wav");
        std::fs::write(dir.join("Vox_ take.wav"), b"").unwrap();
        assert_eq!(free_name(&dir, "Vox: take"), "Vox_ take 2.wav");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
