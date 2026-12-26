//! Freezing and bouncing tracks: a track is rendered in the background, then it plays the
//! rendering (freeze), or the rendering becomes an audio track of its own (bounce).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc};

use musiton_core::ids::{AssetId, ClipId, DeviceId, TrackId};
use musiton_core::Tick;
use musiton_project::freeze::{is_mixer_target, solo_song};
use musiton_project::{Asset, AudioClip, Clip, Edit, Frozen, Project, Track, TrackKind};

use crate::plugin_set::PluginSet;
use serde_json::json;

use super::*;

/// A track being rendered.
pub(crate) struct FreezeJob {
    track: TrackId,
    bounce: bool,
    /// The song as it is rendered.
    song: Project,
    /// Which song that is.
    serial: u64,
    progress: Arc<AtomicU32>,
    cancel: Arc<AtomicBool>,
    rx: mpsc::Receiver<Result<musiton_io::file::Imported, String>>,
    /// Plugin instances of the rendering.
    plugins: Vec<musiton_plugin_host::Plugin>,
    /// The assistant waiting for the end.
    reply: Option<mpsc::Sender<serde_json::Value>>,
}

impl App {
    /// The user's wish to freeze `track`, or to bounce it to a new audio track.
    pub(crate) fn freeze_track(&mut self, track: TrackId, bounce: bool) {
        if self.doc.dir().is_none() {
            self.set_status("Save the song first: the rendered audio goes into its folder.");
            if !self.save_as() {
                return;
            }
        }
        if let Err(e) = self.start_freeze(track, bounce, None) {
            self.set_status(e);
        }
    }

    /// Starts to render `track`; `reply` hears how it ends.
    pub(crate) fn start_freeze(
        &mut self,
        track: TrackId,
        bounce: bool,
        reply: Option<mpsc::Sender<serde_json::Value>>,
    ) -> Result<(), String> {
        if self.freeze.is_some() || self.export.task.is_some() {
            return Err("Another rendering is still running.".into());
        }
        let Some(dir) = self.doc.dir().map(Path::to_path_buf) else {
            return Err("The song must be saved first.".into());
        };
        let song = self.doc.project.clone();
        let fits = |t: &&Track| t.can_freeze() && (bounce || t.frozen.is_none());
        let Some(t) = song.track(track).filter(fits) else {
            return Err(match song.track(track) {
                Some(t) if t.frozen.is_some() => "The track is frozen already.",
                _ => "Only audio and instrument tracks with clips can be frozen.",
            }
            .into());
        };
        let file = format!("{} {}", t.name, if bounce { "bounce" } else { "frozen" });
        let rate = song.sample_rate;
        // Everything must be there: a silent rendering would pass for a good one.
        let needed = solo_song(&song, track).ok_or("The track cannot be rendered.")?;
        if !self.assets.missing_sfz(&needed).is_empty() {
            return Err("An instrument is still loading (or its file is missing).".into());
        }
        let mut files = needed.used_assets().into_iter();
        if files.any(|a| self.assets.original(a).is_none()) {
            return Err("An audio file of the track is missing.".into());
        }
        let set = &mut self.plugins.set;
        let (keep, plugins) = set.for_export(&needed, f64::from(rate), export::BLOCK);
        if !PluginSet::complete(&needed, &plugins) {
            set.retire(keep);
            return Err("A plugin of the track could not be loaded.".into());
        }
        let progress = Arc::new(AtomicU32::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let (p, c) = (progress.clone(), cancel.clone());
        let (assets, copy) = (self.assets.clone(), song.clone());
        std::thread::spawn(move || {
            let report = |x: f32| p.store((x * 1000.0) as u32, Ordering::Relaxed);
            let audio = export::render_track(&copy, &assets, &plugins, track, &report, &c);
            let result = match audio {
                Some(audio) => musiton_io::file::store_audio(audio, &file, &dir, rate)
                    .map_err(|e| e.to_string()),
                None if c.load(Ordering::Relaxed) => Err("cancelled".to_owned()),
                None => Err("the track could not be rendered".to_owned()),
            };
            let _ = tx.send(result);
        });
        self.freeze = Some(FreezeJob {
            track,
            bounce,
            song,
            serial: self.doc.serial,
            progress,
            cancel,
            rx,
            plugins: keep,
            reply,
        });
        Ok(())
    }

    /// Lets `track` play its instrument and effects again.
    pub(crate) fn unfreeze_track(&mut self, track: TrackId) -> Result<(), String> {
        if self.freeze.is_some() {
            return Err("Another rendering is still running.".into());
        }
        let frozen = None;
        let done = self.doc.perform(Edit::SetFrozen { track, frozen }, false);
        done.map_err(|e| format!("Unfreezing failed: {e}"))?;
        self.set_status("Track unfrozen");
        Ok(())
    }

    /// Takes over a finished rendering.
    pub(crate) fn finish_freeze(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.freeze else {
            return;
        };
        ctx.request_repaint_after(Duration::from_millis(50));
        let result = match job.rx.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("the rendering stopped".to_owned()),
        };
        let Some(mut job) = self.freeze.take() else {
            return;
        };
        self.plugins.set.retire(std::mem::take(&mut job.plugins));
        let ended = self.take_over(&job, result);
        if let Some(reply) = &job.reply {
            let _ = reply.send(match &ended {
                Ok(id) => json!({"ok": true, "track": id.0}),
                Err(e) => json!({"ok": false, "error": e}),
            });
        }
        self.set_status(match ended {
            Ok(_) if job.bounce => "Bounced: the original track is muted".to_owned(),
            Ok(_) => "Track frozen".to_owned(),
            Err(e) => e,
        });
    }

    /// Puts a finished rendering into the song. Returns the track that plays it.
    fn take_over(
        &mut self,
        job: &FreezeJob,
        result: Result<musiton_io::file::Imported, String>,
    ) -> Result<TrackId, String> {
        let what = if job.bounce { "Bouncing" } else { "Freezing" };
        let done = result.map_err(|e| format!("{what} the track: {e}"))?;
        // The remote control may have changed the song in the meantime.
        let p = &mut self.doc.project;
        let same = job.serial == self.doc.serial
            && p.track(job.track) == job.song.track(job.track)
            && p.tempo == job.song.tempo;
        if !same {
            return Err(format!("{what} stopped: the track has changed meanwhile."));
        }
        let asset = AssetId(p.alloc_id());
        let length = done.audio.frames() as f64;
        let (edit, plays) = if job.bounce {
            bounce_edit(p, job.track, asset, length).ok_or("the track is gone")?
        } else {
            let (track, frozen) = (job.track, Some(Box::new(Frozen::new(p, asset))));
            (Edit::SetFrozen { track, frozen }, track)
        };
        let mut edits = vec![Edit::AddAsset(Some(Asset {
            id: asset,
            file: done.rel_path,
        }))];
        // A frozen track cannot take a recording.
        let source = p.track(job.track).filter(|_| !job.bounce);
        if let Some(t) = source.filter(|t| t.record.armed) {
            let mut record = t.record;
            record.armed = false;
            edits.push(Edit::SetRecord { id: t.id, record });
        }
        edits.push(edit);
        let edited = self.doc.perform(Edit::Batch(edits), false);
        edited.map_err(|e| format!("{what} failed: {e}"))?;
        if let Some(t) = self.doc.project.track(job.track).filter(|_| !job.bounce) {
            self.plugins.set.close_editors(t);
        }
        self.assets.insert(asset, done.audio);
        Ok(plays)
    }

    /// The progress window.
    pub(crate) fn freeze_ui(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.freeze else {
            return;
        };
        let progress = job.progress.load(Ordering::Relaxed) as f32 / 1000.0;
        let name = job.song.track(job.track).map_or("", |t| t.name.as_str());
        egui::Modal::new(egui::Id::unique("freeze_progress")).show(ctx, |ui| {
            let what = if job.bounce { "Bouncing" } else { "Freezing" };
            ui.heading(format!("{what} {name}…"));
            ui.add(
                egui::ProgressBar::new(progress)
                    .corner_radius(0.0)
                    .show_percentage()
                    .desired_width(300.0),
            );
            if ui.button("Cancel").clicked() {
                job.cancel.store(true, Ordering::Relaxed);
            }
        });
    }

    /// A line above the editors of a frozen track. Returns whether it is frozen.
    pub(crate) fn frozen_bar(
        &self,
        ui: &mut egui::Ui,
        track: Option<TrackId>,
        actions: &mut Vec<UiAction>,
    ) -> bool {
        let p = &self.doc.project;
        let Some(t) = track
            .and_then(|t| p.track(t))
            .filter(|t| t.frozen.is_some())
        else {
            return false;
        };
        ui.horizontal(|ui| {
            ui.label(format!("\"{}\" is frozen: it cannot be changed.", t.name));
            if ui.button("Unfreeze").clicked() {
                actions.push(UiAction::Unfreeze(t.id));
            }
        });
        true
    }

    /// Whether `device` sits on a frozen track; says so.
    pub(crate) fn device_is_frozen(&mut self, device: DeviceId) -> bool {
        let has = |t: &&Track| t.frozen.is_some() && t.devices.iter().any(|d| d.id == device);
        let frozen = self.doc.project.tracks.iter().any(|t| has(&t));
        if frozen {
            self.set_status(format!("{}", musiton_project::EditError::Frozen));
        }
        frozen
    }
}

/// An audio track with the rendering after `track`, which is muted, and its id.
fn bounce_edit(
    p: &mut Project,
    track: TrackId,
    asset: AssetId,
    frames: f64,
) -> Option<(Edit, TrackId)> {
    let index = p.track_index(track)?;
    let (id, clip) = (TrackId(p.alloc_id()), ClipId(p.alloc_id()));
    let end = p.tempo.sample_to_tick(frames, f64::from(p.sample_rate));
    let source = p.track(track)?;
    let mut automation = source.automation.clone();
    automation.retain(|l| is_mixer_target(&l.target));
    let mut modulators = source.modulators.clone();
    for m in &mut modulators {
        m.targets.retain(|t| is_mixer_target(&t.target));
    }
    modulators.retain(|m| !m.targets.is_empty());
    let new = Track {
        id,
        modulators,
        name: format!("{} bounce", source.name),
        kind: TrackKind::Audio,
        color: source.color,
        strip: source.strip.clone(),
        output: source.output,
        parent: source.parent,
        automation,
        clips: vec![Clip::Audio(AudioClip {
            id: clip,
            asset,
            start: Tick(0),
            length: Tick(end.ceil() as i64),
            ..AudioClip::default()
        })],
        ..Track::default()
    };
    let mut muted = source.strip.clone();
    muted.mute = true;
    let edit = Edit::Batch(vec![
        Edit::AddTrack {
            index: index + 1,
            track: Some(new),
        },
        Edit::SetStrip {
            track: Some(track),
            strip: muted,
        },
    ]);
    Some((edit, id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bouncing_adds_an_audio_track_and_mutes_the_source() {
        let mut p = Project::default();
        p.tracks.push(Track {
            id: TrackId(1),
            name: "Bass".into(),
            kind: TrackKind::Instrument,
            ..Track::default()
        });
        p.tracks[0].strip.gain_db = -4.0;
        p.next_id = 10;
        let rate = f64::from(p.sample_rate);
        // Two seconds at 120 BPM are four beats.
        p.tempo = musiton_core::TempoMap::constant(120.0);
        let mut edit = bounce_edit(&mut p, TrackId(1), AssetId(5), 2.0 * rate)
            .unwrap()
            .0;
        edit.apply(&mut p).unwrap();
        assert_eq!(p.tracks.len(), 2);
        assert!(p.tracks[0].strip.mute && !p.tracks[1].strip.mute);
        assert_eq!(p.tracks[1].strip.gain_db, -4.0);
        assert_eq!(p.tracks[1].clips[0].end(), Tick(4 * musiton_core::PPQ));
        edit.revert(&mut p).unwrap();
        assert_eq!(p.tracks.len(), 1);
        assert!(!p.tracks[0].strip.mute);
    }
}
