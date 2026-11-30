//! MIDI file import and export, and live MIDI recording.

use super::*;

impl App {
    /// Imports a .mid file: one instrument track with one clip per file track.
    pub(crate) fn import_midi(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Import MIDI file")
            .add_filter("MIDI file", &["mid", "midi"])
            .pick_file()
        else {
            return;
        };
        let (tracks, bpm) = match musiton_io::midi::read_smf(&path) {
            Ok(r) => r,
            Err(e) => {
                self.set_status(format!("MIDI import failed: {e}"));
                return;
            }
        };
        let p = &mut self.doc.project;
        let mut edits = Vec::new();
        // An empty song takes over the file's tempo.
        if let (Some(bpm), true) = (bpm, p.tracks.is_empty()) {
            edits.push(musiton_project::Edit::SetTempo(
                musiton_core::TempoMap::constant(bpm),
            ));
        }
        let bar = p.time_sig.ticks_per_bar();
        let stem = path
            .file_stem()
            .map_or("MIDI".to_owned(), |s| s.to_string_lossy().into_owned());
        let colors = musiton_ui::arrange::TRACK_COLORS;
        for (i, t) in tracks.iter().enumerate() {
            let end = t
                .notes
                .iter()
                .map(|n| n.start + n.length)
                .max()
                .unwrap_or(bar);
            let id = musiton_core::ids::TrackId(p.alloc_id());
            let clip = musiton_project::MidiClip {
                id: musiton_core::ids::ClipId(p.alloc_id()),
                start: musiton_core::Tick(0),
                length: musiton_core::Tick((end + bar - 1) / bar * bar),
                notes: t
                    .notes
                    .iter()
                    .map(|n| musiton_project::Note {
                        pitch: n.key,
                        velocity: n.velocity,
                        start: musiton_core::Tick(n.start),
                        length: musiton_core::Tick(n.length),
                        channel: n.channel,
                    })
                    .collect(),
                cc: t
                    .cc
                    .iter()
                    .map(|c| musiton_project::CcEvent {
                        tick: musiton_core::Tick(c.tick),
                        controller: c.controller,
                        value: c.value,
                        channel: c.channel,
                    })
                    .collect(),
            };
            edits.push(musiton_project::Edit::AddTrack {
                index: p.tracks.len() + i,
                track: Some(musiton_project::Track {
                    id,
                    name: if t.name.is_empty() {
                        format!("{stem} {}", i + 1)
                    } else {
                        t.name.clone()
                    },
                    kind: musiton_project::TrackKind::Instrument,
                    color: colors[(p.tracks.len() + i) % colors.len()],
                    clips: vec![musiton_project::Clip::Midi(clip)],
                    ..musiton_project::Track::default()
                }),
            });
        }
        if tracks.is_empty() {
            self.set_status("The MIDI file contains no notes.");
            return;
        }
        match self.doc.perform(musiton_project::Edit::Batch(edits), false) {
            Ok(()) => self.set_status(format!(
                "Imported {} track(s) from {}",
                tracks.len(),
                path.display()
            )),
            Err(e) => self.set_status(format!("MIDI import failed: {e}")),
        }
    }

    /// Exports every instrument track's MIDI clips to a .mid file.
    pub(crate) fn export_midi(&mut self) {
        let p = &self.doc.project;
        let tracks: Vec<musiton_io::midi::SmfTrack> = p
            .tracks
            .iter()
            .filter(|t| t.kind == musiton_project::TrackKind::Instrument)
            .map(|t| {
                let midi_clips = || {
                    t.clips.iter().filter_map(|c| match c {
                        musiton_project::Clip::Midi(m) => Some(m),
                        musiton_project::Clip::Audio(_) => None,
                    })
                };
                musiton_io::midi::SmfTrack {
                    name: t.name.clone(),
                    cc: midi_clips()
                        .flat_map(|m| {
                            m.cc.iter()
                                .filter(|c| (0..m.length.0).contains(&c.tick.0))
                                .map(|c| musiton_io::midi::SmfCc {
                                    tick: m.start.0 + c.tick.0,
                                    controller: c.controller,
                                    value: c.value,
                                    channel: c.channel,
                                })
                        })
                        .collect(),
                    notes: midi_clips()
                        .flat_map(|m| {
                            m.notes.iter().filter(|n| n.start.0 < m.length.0).map(|n| {
                                musiton_io::midi::SmfNote {
                                    start: m.start.0 + n.start.0,
                                    length: n.length.0.min(m.length.0 - n.start.0),
                                    key: n.pitch,
                                    velocity: n.velocity,
                                    channel: n.channel,
                                }
                            })
                        })
                        .collect(),
                }
            })
            .filter(|t| !t.notes.is_empty())
            .collect();
        if tracks.is_empty() {
            self.set_status("There are no MIDI notes to export.");
            return;
        }
        let Some(path) = rfd::FileDialog::new()
            .set_title("Export MIDI file")
            .add_filter("MIDI file", &["mid"])
            .set_file_name(format!("{}.mid", self.doc.name()))
            .save_file()
        else {
            return;
        };
        match musiton_io::midi::write_smf(&path, p.tempo.bpm_at(0.0), &tracks) {
            Ok(()) => self.set_status(format!("Exported {}", path.display())),
            Err(e) => self.set_status(format!("MIDI export failed: {e}")),
        }
    }

    /// The track that plays live MIDI: the first armed instrument track, else the
    /// selected track if it is an instrument track.
    pub(crate) fn live_midi_track(&self) -> Option<musiton_core::ids::TrackId> {
        let p = &self.doc.project;
        let is_inst = |t: &musiton_project::Track| t.kind == musiton_project::TrackKind::Instrument;
        p.tracks
            .iter()
            .find(|t| is_inst(t) && t.record.armed)
            .or_else(|| {
                self.arrange
                    .selected
                    .and_then(|id| p.track(id))
                    .filter(|t| is_inst(t))
            })
            .map(|t| t.id)
    }

    /// Collects recorded live MIDI; when recording ends, turns it into MIDI clips.
    pub(crate) fn finish_midi_recordings(&mut self) {
        for (track, rx) in &mut self.graph.midi_taps {
            let armed = self
                .doc
                .project
                .track(*track)
                .is_some_and(|t| t.record.armed);
            while let Ok(ev) = rx.pop() {
                // A looper pad recording takes it; otherwise only armed tracks record.
                if !self.pads.take_event(*track, ev) && armed {
                    self.midi_rec.entry(*track).or_default().push(ev);
                }
            }
        }
        let Some((out, engine)) = &self.output else {
            return;
        };
        let shared = engine.shared();
        if (shared.recording() && shared.playing()) || self.midi_rec.is_empty() {
            return;
        }
        let latency = i64::from(out.info().buffer_size.unwrap_or(256));
        let sr = f64::from(engine.sample_rate());
        let stop = shared.playhead();
        let overdub = self.transport.overdub;
        for (track, events) in std::mem::take(&mut self.midi_rec) {
            let p = &mut self.doc.project;
            let Some(edit) = midi_record::to_edit(p, track, &events, latency, stop, sr, overdub)
            else {
                continue;
            };
            if let Err(e) = self.doc.perform(edit, false) {
                self.set_status(format!("Adding the MIDI recording failed: {e}"));
            }
        }
    }
}
