//! Keeping the running engine graph, parameters and automation in step with the song.

use super::*;

/// A graph that could not be built is tried again after this time.
const BUILD_AGAIN: std::time::Duration = std::time::Duration::from_secs(2);

impl App {
    /// Recording runs or takes are still being written or retried: no song switch now.
    pub(crate) fn takes_busy(&self) -> bool {
        let recording = self
            .output
            .as_ref()
            .is_some_and(|(_, e)| e.shared().recording());
        recording || self.rec.retry.is_some() || !self.rec.writers.iter().all(|w| w.settled())
    }

    /// Why the song cannot move to another folder now: files for its folder are on the way.
    pub(crate) fn files_on_the_way(&self) -> Option<&'static str> {
        if self.takes_busy() {
            Some("Stop recording first: the takes are still being written")
        } else if self.freeze.is_some() {
            Some("Wait until the track has been rendered, then save under another name")
        } else if self.jobs.importer.running() > 0 || self.win.relink.busy() {
            Some("Wait until the import has finished, then save under another name")
        } else {
            None
        }
    }

    /// Rebuilds the engine graph when the project structure or the loaded audio changed,
    /// and sends changed mixer values as parameter commands.
    pub(crate) fn update_graph(&mut self) {
        let live = self.live_midi_track();
        let pad_notes = self
            .pads
            .notes(&self.doc.project, self.playhead().0.unwrap_or(0.0));
        let Some((_, engine)) = &mut self.output else {
            // Without an audio device the song can still be edited and exported.
            self.plugins.set.sync(&self.doc.project);
            return;
        };
        // Commands that did not fit into the engine's queue last frame go now.
        engine.flush();
        // Plugin instances follow the engine's rate and the song's plugin devices.
        let reloaded = self.plugins.set.configure(
            &self.doc.project,
            f64::from(engine.sample_rate()),
            engine.max_block(),
        );
        let added = self.plugins.set.sync(&self.doc.project);
        if reloaded | added | self.plugins.set.latency_changed() {
            self.graph.structure = None;
            self.graph.revision = None;
        }
        let failed = self.graph.failed.as_ref();
        if failed.is_some_and(|(at, _)| at.elapsed() > BUILD_AGAIN) {
            self.graph.structure = None;
            self.graph.revision = None;
        }
        if self.graph.revision != Some(self.doc.revision)
            || self.graph.asset_gen != self.assets.generation
        {
            self.graph.revision = Some(self.doc.revision);
            let input_channels = self
                .audio_io
                .input
                .as_ref()
                .map_or(0, |i| usize::from(i.channels));
            let structure = engine_graph::structure(&self.doc.project, input_channels);
            if self.graph.structure.as_ref() != Some(&structure)
                || self.graph.asset_gen != self.assets.generation
            {
                self.graph.asset_gen = self.assets.generation;
                self.graph.structure = Some(structure);
                let failed = self.graph.failed.take();
                match engine_graph::build(
                    &self.doc.project,
                    &self.assets,
                    &self.plugins.set.nodes(),
                    engine.sample_rate(),
                    engine.max_block(),
                    input_channels,
                ) {
                    Ok(built) => {
                        if !built.record_taps.is_empty() {
                            match self.doc.dir() {
                                Some(dir) => {
                                    let sr = engine.sample_rate() as u32;
                                    let jobs = built
                                        .record_taps
                                        .into_iter()
                                        .map(|tap| {
                                            let name = self
                                                .doc
                                                .project
                                                .track(tap.track)
                                                .map_or("Recording".to_owned(), |t| t.name.clone());
                                            musiton_io::recording::RecordJob {
                                                key: tap.track.0,
                                                rx: tap.rx,
                                                dir: dir.join("audio"),
                                                name,
                                                channels: tap.channels,
                                                sample_rate: sr,
                                            }
                                        })
                                        .collect();
                                    self.rec
                                        .writers
                                        .push(musiton_io::recording::DiskWriter::spawn(jobs));
                                }
                                None => {
                                    self.status = Some((
                                        "Save the project before recording (audio goes into its folder)."
                                            .into(),
                                        std::time::Instant::now(),
                                    ));
                                }
                            }
                        }
                        self.graph.record_dropped = built.record_dropped;
                        engine.send(musiton_engine::EngineCommand::SwapGraph(Box::new(
                            built.graph,
                        )));
                        // The new graph's MIDI tracks start with live input off: record the
                        // values as built (no live track), so the live switch is sent below.
                        self.graph.sent = built.info.params(&self.doc.project, None);
                        self.graph.params_from = None;
                        self.graph.sent_notes = engine_graph::all_notes(&self.doc.project);
                        self.graph.sent_pad_notes = pads::PadNotes::default();
                        self.graph.sent_automation = None;
                        self.graph.midi_taps = built.midi_taps;
                        self.midi.capture.restart();
                        self.graph.info = built.info;
                    }
                    Err(e) => {
                        let (now, why) = (std::time::Instant::now(), e.to_string());
                        // Said once, not at every new try.
                        if failed.is_none_or(|(_, before)| before != why) {
                            tracing::error!("building the engine graph failed: {why}");
                            let text = format!("The last change cannot be heard yet: {why}");
                            self.status = Some((text, now));
                        }
                        self.graph.failed = Some((now, why));
                    }
                }
            }
        }
        if self.graph.notes_rev != Some(self.doc.revision) || self.graph.sent_pad_notes != pad_notes
        {
            self.graph.notes_rev = Some(self.doc.revision);
            for (track, mut notes) in engine_graph::all_notes(&self.doc.project) {
                if let Some(extra) = pad_notes.notes.get(&track) {
                    notes.notes.retain(|n| !pad_notes.covered(track, n.start.0));
                    notes.notes.extend(extra.iter().copied());
                    notes.prepare();
                }
                if self.graph.sent_notes.get(&track) == Some(&notes) {
                    continue;
                }
                if let Some(node) = self.graph.info.midi_node(track) {
                    self.graph.sent_notes.insert(track, notes.clone());
                    engine.send(musiton_engine::EngineCommand::NodeData {
                        node,
                        data: Box::new(notes),
                    });
                }
            }
        }
        self.graph.sent_pad_notes = pad_notes;
        // The values only change with the song and the live track.
        let from = (self.doc.revision, live);
        if self.graph.params_from == Some(from) {
            return;
        }
        self.graph.params_from = Some(from);
        let params = self.graph.info.params(&self.doc.project, live);
        for (key, value) in params {
            if self.graph.sent.get(&key) != Some(&value) {
                let cmd = musiton_engine::EngineCommand::SetParam {
                    node: key.0,
                    id: key.1,
                    val: value,
                };
                engine.send(cmd);
                self.graph.sent.insert(key, value);
            }
        }
    }

    /// Sends the automation for the running graph when it changed.
    pub(crate) fn sync_automation(&mut self) {
        let Some((_, engine)) = &mut self.output else {
            return;
        };
        let active = self.auto_rec.active();
        let from = (self.doc.revision, active);
        if self.graph.sent_automation.is_some()
            && self.graph.automation_from.as_ref() == Some(&from)
        {
            return;
        }
        let auto = self.graph.info.automation(&self.doc.project, &from.1);
        self.graph.automation_from = Some(from);
        if self.graph.sent_automation.as_ref() != Some(&auto) {
            self.graph.sent_automation = Some(auto.clone());
            let set = (!auto.is_empty()).then(|| Box::new(auto));
            engine.send(musiton_engine::EngineCommand::SetAutomation(set));
        }
    }

    /// Current normalized value of an automation target (its static setting).
    pub(crate) fn target_value(
        &self,
        track: musiton_core::ids::TrackId,
        target: musiton_project::ParamTarget,
    ) -> f32 {
        self.doc.project.track(track).map_or(0.0, |t| {
            engine_graph::static_value(t, target, &self.plugins.set.params())
        })
    }

    /// While playing, a control move on a lane in Write/Touch/Latch mode is recorded
    /// (and played directly) instead of changing the static setting. Returns `true` if
    /// the edit was taken.
    pub(crate) fn record_automation(&mut self, edit: &musiton_project::Edit) -> bool {
        use musiton_project::{Edit, ParamTarget};
        let Some((_, engine)) = &self.output else {
            return false;
        };
        if !engine.shared().playing() {
            return false;
        }
        let p = &self.doc.project;
        let mut moves: Vec<(musiton_core::ids::TrackId, ParamTarget, f32)> = Vec::new();
        match edit {
            Edit::SetDeviceParam {
                track,
                device,
                param,
                value,
            } => {
                let target = ParamTarget::Device {
                    device: *device,
                    param: *param,
                };
                if let Some((_, _, info, _)) = self.graph.info.resolve(p, *track, target) {
                    moves.push((
                        *track,
                        target,
                        info.to_normalized(value.unwrap_or(info.default)),
                    ));
                }
            }
            Edit::SetStrip {
                track: Some(track),
                strip,
            } => {
                if let Some(t) = p.track(*track) {
                    if strip.gain_db != t.strip.gain_db {
                        moves.push((
                            *track,
                            ParamTarget::Volume,
                            engine_graph::VOLUME_PARAM.to_normalized(strip.gain_db),
                        ));
                    }
                    if strip.pan != t.strip.pan {
                        moves.push((
                            *track,
                            ParamTarget::Pan,
                            engine_graph::PAN_PARAM.to_normalized(strip.pan),
                        ));
                    }
                }
            }
            _ => {}
        }
        let sr = f64::from(engine.sample_rate());
        let tick = musiton_core::Tick(
            p.tempo
                .sample_to_tick(engine.shared().playhead() as f64, sr)
                .round() as i64,
        );
        let (moves, free): (Vec<_>, Vec<_>) = moves.into_iter().partition(|(t, target, _)| {
            auto_record::AutoRecorder::recording_mode(p, *t, *target).is_some()
        });
        // Moves on lanes that do not record are kept for "Capture automation".
        for (track, target, value) in free {
            self.capture.touch(track, target, value, tick);
        }
        if moves.is_empty() {
            return false;
        }
        for (track, target, value) in moves {
            self.auto_rec
                .touch(&self.doc.project, track, target, value, tick);
            if let Some((node, id, info, db_to_gain)) =
                self.graph.info.resolve(&self.doc.project, track, target)
            {
                let plain = info.from_normalized(value);
                let val = if db_to_gain {
                    musiton_core::units::db_to_gain(plain)
                } else {
                    plain
                };
                if let Some((_, e)) = &mut self.output {
                    e.send(musiton_engine::EngineCommand::SetParam { node, id, val });
                }
                self.graph.sent.remove(&(node, id));
                self.graph.params_from = None;
            }
        }
        self.sync_automation();
        true
    }

    /// Starts Write lanes when playback starts, finishes takes on release/stop.
    pub(crate) fn update_automation_recording(&mut self, ctx: &egui::Context) {
        let (playing, tick) = match &self.output {
            Some((_, e)) => {
                let sr = f64::from(e.sample_rate());
                let t = self
                    .doc
                    .project
                    .tempo
                    .sample_to_tick(e.shared().playhead() as f64, sr);
                (e.shared().playing(), musiton_core::Tick(t.round() as i64))
            }
            None => (false, musiton_core::Tick(0)),
        };
        let edits = if playing && !self.was_playing {
            self.capture.start_pass();
            let mut rec = std::mem::take(&mut self.auto_rec);
            let current = |t, x| self.target_value(t, x);
            rec.start_write_lanes(&self.doc.project, &current, tick);
            self.auto_rec = rec;
            Vec::new()
        } else if playing {
            let down = ctx.input(|i| i.pointer.primary_down());
            self.auto_rec.frame(&self.doc.project, tick, down)
        } else if self.was_playing {
            self.auto_rec.stop(&self.doc.project)
        } else {
            Vec::new()
        };
        self.was_playing = playing;
        for e in edits {
            if let Err(e) = self.doc.perform(e, false) {
                self.set_status(format!("Recording automation failed: {e}"));
            }
        }
        self.sync_automation();
    }
}

/// Audio and MIDI takes being recorded or finished.
#[derive(Default)]
pub(crate) struct Recording {
    pub(crate) writers: Vec<musiton_io::recording::DiskWriter>,
    /// "Retry": the takes being finished are thrown away, then recording starts again
    /// at this song position (samples).
    pub(crate) retry: Option<u64>,
    /// Live MIDI recorded per track, waiting for recording to end.
    pub(crate) midi:
        std::collections::HashMap<musiton_core::ids::TrackId, Vec<musiton_engine::nodes::RecMidi>>,
}
