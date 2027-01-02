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
        let (tracks, tempo) = match musiton_io::midi::read_smf(&path) {
            Ok(r) => r,
            Err(e) => {
                self.set_status(format!("MIDI import failed: {e}"));
                return;
            }
        };
        let p = &mut self.doc.project;
        let mut edits = Vec::new();
        // An empty song takes over the file's tempo.
        if !tempo.is_empty() && p.tracks.is_empty() {
            let points = tempo
                .iter()
                .map(|&(tick, bpm)| musiton_core::TempoPoint::step(musiton_core::Tick(tick), bpm));
            edits.push(musiton_project::Edit::SetTempo(
                musiton_core::TempoMap::from_points(points.collect()),
            ));
        }
        let bar = p.time_sig.ticks_per_bar();
        let stem = path
            .file_stem()
            .map_or("MIDI".to_owned(), |s| s.to_string_lossy().into_owned());
        for (i, t) in tracks.iter().enumerate() {
            // The clip covers the notes and the controller changes (whole bars).
            let end = t
                .notes
                .iter()
                .map(|n| n.start + n.length)
                .chain(t.cc.iter().map(|c| c.tick + 1))
                .max()
                .unwrap_or(bar);
            let name = if t.name.is_empty() {
                format!("{stem} {}", i + 1)
            } else {
                t.name.clone()
            };
            let n = p.tracks.len() + i;
            let track =
                musiton_ui::arrange::new_track(p, name, musiton_project::TrackKind::Instrument, n);
            let mut clip = musiton_project::MidiClip {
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
                        lyric: Default::default(),
                        bend: Default::default(),
                        skip: 0,
                        shade: Default::default(),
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
                link: None,
                accompany: None,
            };
            musiton_project::lyrics::from_midi(&mut clip.notes, &t.lyrics);
            edits.push(musiton_project::Edit::AddTrack {
                index: n,
                track: Some(musiton_project::Track {
                    clips: vec![musiton_project::Clip::Midi(clip)],
                    ..track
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
    /// File → Import DAWproject…: converts the file into a new song folder next to it (in
    /// the background) and then opens it.
    pub(crate) fn import_dawproject(&mut self) {
        let types = [musiton_app::dawproject::EXTENSION];
        self.import_song("DAWproject", "", &types, musiton_app::dawproject::import);
    }

    /// File → Import LMMS song….
    pub(crate) fn import_lmms(&mut self) {
        let types = musiton_app::lmms::EXTENSIONS;
        let hint = "What is missing or sounds different is listed under Edit → Song notes.";
        self.import_song("LMMS song", hint, &types, musiton_app::lmms::import);
    }

    /// Asks for a song of another program (`what`) and turns it into a new song beside it, in
    /// the background. `hint` is shown when it is done.
    fn import_song(
        &mut self,
        what: &'static str,
        hint: &'static str,
        extensions: &[&str],
        import: fn(&Path, &Path, u32) -> Result<musiton_project::Project, String>,
    ) {
        let Some(src) = rfd::FileDialog::new()
            .add_filter(what, extensions)
            .pick_file()
        else {
            return;
        };
        let stem = src
            .file_stem()
            .map_or("Imported".to_owned(), |s| s.to_string_lossy().into_owned());
        let parent = src.parent().map(Path::to_path_buf).unwrap_or_default();
        let mut dir = parent.join(&stem);
        let mut n = 2;
        while dir.exists() {
            dir = parent.join(format!("{stem} ({n})"));
            n += 1;
        }
        let rate = self.doc.project.sample_rate;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let result = import(&src, &dir, rate).and_then(|p| {
                let song = dir.join(format!("{stem}.{}", musiton_project::EXTENSION));
                musiton_project::save(&p, &song).map_err(|e| e.to_string())?;
                Ok((song, hint))
            });
            let _ = tx.send(result.map_err(|e| format!("The {what} could not be imported:\n{e}")));
        });
        self.jobs.song_import = Some(rx);
        self.set_status(format!("Importing the {what}…"));
    }

    /// Opens an imported song once it is ready.
    pub(crate) fn update_song_import(&mut self) {
        // The finished song waits until a recording in this one has ended.
        if self.takes_busy() {
            return;
        }
        let Some(rx) = &self.jobs.song_import else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok((song, hint))) => {
                self.jobs.song_import = None;
                if !hint.is_empty() {
                    self.win.notices.info(hint, None);
                }
                self.request(Pending::Open(Some(song)));
            }
            Ok(Err(e)) => {
                self.jobs.song_import = None;
                self.error = Some(e);
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.jobs.song_import = None;
                self.error = Some("The song could not be imported.".to_owned());
            }
        }
    }

    /// File → Export DAWproject….
    pub(crate) fn export_dawproject(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("DAWproject", &[musiton_app::dawproject::EXTENSION])
            .set_file_name(format!(
                "{}.{}",
                self.doc.name(),
                musiton_app::dawproject::EXTENSION
            ))
            .save_file()
        else {
            return;
        };
        match musiton_app::dawproject::export(
            &self.doc.project,
            self.doc.dir(),
            &self.doc.name(),
            &path,
        ) {
            Ok(()) => self.set_status(format!("Exported {}", path.display())),
            Err(e) => self.error = Some(format!("DAWproject export failed:\n{e}")),
        }
    }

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
                    lyrics: midi_clips()
                        .flat_map(|m| {
                            let heard = m.notes.iter().filter(|n| n.start.0 < m.length.0);
                            heard.filter_map(|n| musiton_project::lyrics::to_midi(n, m.start))
                        })
                        .collect(),
                }
            })
            .filter(|t| !t.notes.is_empty() || !t.cc.is_empty())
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
        match musiton_io::midi::write_smf(&path, &p.tempo, &tracks) {
            Ok(()) => self.set_status(format!("Exported {}", path.display())),
            Err(e) => self.set_status(format!("MIDI export failed: {e}")),
        }
    }

    /// The connected controller's knob numbers: learned ones, else its profile.
    pub(crate) fn controller_knobs(&self) -> Option<[u8; 8]> {
        self.settings.ui.controller_knobs.or_else(|| {
            let name = &self.midi.port.as_ref()?.name;
            controller::profile_for(name).map(|(_, k)| k)
        })
    }

    /// Control changes from the MIDI input: link a knob that waits for one, learn the
    /// controller's knobs, or move the linked knobs.
    pub(crate) fn midi_controls(&mut self) {
        let Some(midi) = &mut self.midi.port else {
            return;
        };
        let controls = midi.controls();
        if controls.is_empty() {
            return;
        }
        let knobs = self.controller_knobs();
        let mut actions = Vec::new();
        for (_, cc, val) in controls {
            if let Some((track, device, param)) = self.midi.learn.take() {
                let maps = controller::link(
                    &self.doc.project.midi_maps,
                    musiton_project::MidiMap {
                        cc,
                        track,
                        device,
                        param,
                    },
                );
                actions.push(UiAction::Edit {
                    edit: musiton_project::Edit::SetMidiMaps(maps),
                    merge: false,
                });
                self.set_status(format!("Linked to MIDI controller CC {cc}"));
                continue;
            }
            if let Some(i) = self.midi.knob_learn {
                let mut learned = self.settings.ui.controller_knobs.unwrap_or([0; 8]);
                // A knob sends many values while it turns: only a new number counts.
                if i == 0 || learned.get(i - 1) != Some(&cc) {
                    if let Some(k) = learned.get_mut(i) {
                        *k = cc;
                    }
                    self.settings.ui.controller_knobs = Some(learned);
                    self.midi.knob_learn = (i + 1 < 8).then_some(i + 1);
                    self.save_settings();
                }
                continue;
            }
            let selected = self.arrange.selected;
            for edit in controller::edits(&self.doc.project, cc, val, knobs.as_ref(), selected) {
                actions.push(UiAction::Edit { edit, merge: true });
            }
        }
        self.apply_actions(actions);
    }

    /// Options → MIDI controller…: the controller's knobs and learning them.
    pub(crate) fn controller_window(&mut self, ctx: &egui::Context) {
        if !self.win.controller {
            return;
        }
        let mut open = true;
        let port = self.midi.port.as_ref().map(|m| m.name.clone());
        let knobs = self.controller_knobs();
        egui::Window::new("MIDI controller")
            .open(&mut open)
            .default_width(380.0)
            .show(ctx, |ui| {
                let Some(port) = port else {
                    ui.label("No MIDI input. Choose one in Options → Audio settings.");
                    return;
                };
                ui.label(format!("Input: {port}"));
                let profile = controller::profile_for(&port);
                match (self.settings.ui.controller_knobs, profile) {
                    (Some(_), _) => ui.label("Knobs: learned"),
                    (None, Some((name, _))) => ui.label(format!("Knobs: profile {name}")),
                    (None, None) => ui.label("Knobs: unknown controller – learn them below"),
                };
                if let Some(k) = knobs {
                    ui.weak(format!(
                        "Knobs 1–8 send CC {}. They move the first eight knobs of the \
                         selected track's instrument (or first device).",
                        k.map(|c| c.to_string()).join(", ")
                    ));
                }
                ui.weak(
                    "Any knob can also be linked to any controller: right-click it → \
                     Link to MIDI controller.",
                );
                ui.horizontal(|ui| {
                    match self.midi.knob_learn {
                        Some(i) => {
                            ui.label(format!("Turn knob {} …", i + 1));
                            if ui.button("Stop").clicked() {
                                self.midi.knob_learn = None;
                            }
                        }
                        None => {
                            if ui
                                .button("Learn knobs")
                                .on_hover_text("Turn knobs 1 to 8 one after the other")
                                .clicked()
                            {
                                self.midi.knob_learn = Some(0);
                            }
                        }
                    }
                    if self.settings.ui.controller_knobs.is_some()
                        && ui.button("Forget learned knobs").clicked()
                    {
                        self.settings.ui.controller_knobs = None;
                        self.midi.knob_learn = None;
                        self.save_settings();
                    }
                });
            });
        self.win.controller = open;
        if !open {
            self.midi.knob_learn = None;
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
        if self.midi.capture_song != self.doc.serial {
            self.midi.capture_song = self.doc.serial;
            self.midi.capture.clear();
            self.rec.midi.clear();
        }
        for (track, rx) in &mut self.graph.midi_taps {
            let armed = self
                .doc
                .project
                .track(*track)
                .is_some_and(|t| t.record.armed);
            while let Ok(ev) = rx.pop() {
                // A looper pad recording takes it; otherwise only armed tracks record.
                if self.pads.take_event(*track, ev) {
                    continue;
                }
                if ev.recorded && armed {
                    self.rec.midi.entry(*track).or_default().push(ev);
                } else {
                    self.midi.capture.push(*track, ev);
                    self.midi.played_at = Some(std::time::Instant::now());
                }
            }
        }
        let Some((out, engine)) = &self.output else {
            return;
        };
        let shared = engine.shared();
        if (shared.recording() && shared.playing()) || self.rec.midi.is_empty() {
            return;
        }
        if self.rec.retry.is_some() {
            // "Retry": this take is thrown away.
            self.rec.midi.clear();
            return;
        }
        let latency = i64::from(out.info().buffer_size.unwrap_or(256));
        let sr = f64::from(engine.sample_rate());
        let stop = shared.playhead();
        let overdub = self.transport.overdub;
        for (track, events) in std::mem::take(&mut self.rec.midi) {
            let take = |p: &mut musiton_project::Project, track| {
                midi_record::to_edit(p, track, &events, latency, stop, sr, overdub)
            };
            let p = &mut self.doc.project;
            let edit = if p.track(track).is_some_and(|t| t.frozen.is_none()) {
                take(p, track)
            } else {
                midi_record::on_new_track(p, take)
            };
            let Some(edit) = edit else {
                continue;
            };
            if let Err(e) = self.doc.perform(edit, false) {
                self.set_status(format!("Adding the MIDI recording failed: {e}"));
            }
        }
    }
}

impl App {
    /// "Capture": what was just played becomes a clip, and the editor shows it.
    pub(crate) fn capture_played(&mut self) {
        let Some((out, engine)) = &self.output else {
            return;
        };
        let rate = f64::from(engine.sample_rate());
        let waited = self
            .midi
            .played_at
            .map_or(0.0, |t| t.elapsed().as_secs_f64());
        let place = musiton_app::capture::Place {
            waited: (waited * rate) as u64,
            playhead: engine.shared().playhead(),
            sample_rate: rate,
            latency: i64::from(out.info().buffer_size.unwrap_or(256)),
        };
        let Some(got) = self.midi.capture.take(&mut self.doc.project, &place) else {
            self.set_status("Nothing was played on the MIDI keyboard yet.");
            return;
        };
        if let Err(e) = self.doc.perform(got.edit, false) {
            self.set_status(format!("Capture failed: {e}"));
            return;
        }
        self.midi.capture.clear();
        let track = self.doc.project.track(got.track);
        // The newest clip has the highest number.
        let clip = track.and_then(|t| t.clips.iter().map(|c| c.id()).max_by_key(|id| id.0));
        if let Some(clip) = clip {
            let (track, full) = (got.track, false);
            self.apply_actions(vec![UiAction::OpenEditor { track, clip, full }]);
        }
        let tempo = got.bpm.map_or(String::new(), |b| format!(" at {b} BPM"));
        self.set_status(format!("Captured {} notes{tempo}", got.notes));
    }
}

/// MIDI input and controller learning.
#[derive(Default)]
pub(crate) struct MidiState {
    /// What was played without recording, and the song it was played to.
    pub(crate) capture: musiton_app::capture::Capture,
    capture_song: u64,
    /// When something was played last.
    played_at: Option<std::time::Instant>,
    pub(crate) port: Option<musiton_io::midi::MidiInputStream>,
    pub(crate) error: Option<String>,
    /// The knob waiting for a MIDI controller ("Link to MIDI controller").
    pub(crate) learn: Option<(musiton_core::ids::TrackId, musiton_core::ids::DeviceId, u64)>,
    /// Learning the controller's knobs 1 … 8 (Options → MIDI controller): next index.
    pub(crate) knob_learn: Option<usize>,
}
