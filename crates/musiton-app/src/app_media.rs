//! Loading samples, SFZ instruments, audio files and video into the song, and finishing background imports.

use super::*;

impl App {
    /// Asks for an audio file and puts it into the track's sampler (pad `key` in drum mode).
    pub(crate) fn load_sample(&mut self, track: musiton_core::ids::TrackId, key: Option<u8>) {
        if self.doc.dir().is_none() {
            self.set_status("Save the project first: samples are copied into its folder.");
            if !self.save_as() {
                return;
            }
        }
        let Some(dir) = self.doc.dir().map(Path::to_path_buf) else {
            return;
        };
        let Some(src) = rfd::FileDialog::new()
            .set_title("Load sample")
            .add_filter("Audio", &musiton_io::file::AUDIO_EXTENSIONS)
            .pick_file()
        else {
            return;
        };
        self.load_sample_file(track, key, &src, &dir);
    }

    /// Starts copying `src` into the project folder `dir`, to make it the sample of the
    /// track's sampler (pad `key` in drum mode) or of drum rack pad `key`.
    pub(crate) fn load_sample_file(
        &mut self,
        track: musiton_core::ids::TrackId,
        key: Option<u8>,
        src: &Path,
        dir: &Path,
    ) {
        self.read_in_background(src, dir, ImportTarget::Sampler { track, key });
    }

    /// Reads `src` in the background; [`Self::finish_imports`] goes on.
    fn read_in_background(&mut self, src: &Path, dir: &Path, target: ImportTarget) {
        self.set_status(format!("Loading {}…", src.display()));
        let rate = self.doc.project.sample_rate;
        let (src, dir) = (src.to_path_buf(), dir.to_path_buf());
        self.jobs.importer.start(src, dir, rate, target);
    }

    /// Makes `imported`, read from `src`, the sample of the track's sampler (pad `key` in
    /// drum mode) or of drum rack pad `key`; another instrument is replaced by a sampler.
    fn sample_arrived(
        &mut self,
        track: musiton_core::ids::TrackId,
        key: Option<u8>,
        src: &Path,
        imported: musiton_io::file::Imported,
        note: Option<musiton_dsp::analysis::Note>,
    ) {
        let Some(t) = self.doc.project.track(track) else {
            self.set_status("The track for the sample is gone.");
            return;
        };
        // A sample dropped on a drum rack goes onto its first pad that is off, else onto
        // the pad selected in the device panel.
        let rack = t
            .devices
            .first()
            .filter(|d| d.type_id() == musiton_devices::DRUM_RACK);
        let key = match (rack, key) {
            (Some(d), None) => rack_free_pad(d).or_else(|| {
                let pad = self.device_panel.selected_pad(d.id).unwrap_or(0);
                Some(musiton_devices::drum_rack::FIRST_KEY.saturating_add(pad))
            }),
            _ => key,
        };
        let p = &mut self.doc.project;
        let Some(t) = p.track(track) else {
            return;
        };
        let mut devices = t.devices.clone();
        let has_notes = t
            .clips
            .iter()
            .any(|c| matches!(c, musiton_project::Clip::Midi(m) if !m.notes.is_empty()));
        let new_id = musiton_core::ids::DeviceId(p.alloc_id());
        let asset = musiton_core::ids::AssetId(p.alloc_id());
        place_sample(&mut devices, key, asset, new_id);
        let root = tune_sampler(&mut devices, note, has_notes);
        let sampler = devices.first().map(|d| d.id);
        let edits = vec![
            musiton_project::Edit::AddAsset(Some(musiton_project::Asset {
                id: asset,
                file: imported.rel_path.clone(),
            })),
            musiton_project::Edit::SetDevices { track, devices },
        ];
        self.assets.insert(asset, imported.audio);
        match self.doc.perform(musiton_project::Edit::Batch(edits), false) {
            Ok(()) => match (root, note, sampler) {
                (RootKey::Set, Some(n), _) => self.set_status(format!(
                    "Loaded {}: root key {}",
                    src.display(),
                    musiton_app::sample_index::note_text(n)
                )),
                (RootKey::Offer, Some(n), Some(device)) => {
                    self.set_status(format!("Loaded {}", src.display()));
                    let name = musiton_project::key_name(n.key);
                    self.win.notices.info(
                        format!(
                            "The sample's note is {}. With this root key the track's notes sound \
                             at their own pitch.",
                            musiton_app::sample_index::note_text(n)
                        ),
                        Some((
                            &format!("Set root key {name}"),
                            notices::NoticeAction::SetRootKey {
                                song: self.doc.serial,
                                device,
                                asset,
                                key: n.key,
                            },
                        )),
                    );
                }
                _ => self.set_status(format!("Loaded {}", src.display())),
            },
            Err(e) => self.set_status(format!("Loading the sample failed: {e}")),
        }
    }

    /// Asks for a recording of a room and gives it to the convolution reverb `device`.
    pub(crate) fn load_room(
        &mut self,
        track: musiton_core::ids::TrackId,
        device: musiton_core::ids::DeviceId,
    ) {
        if self.doc.dir().is_none() {
            self.set_status("Save the project first: recordings are copied into its folder.");
            if !self.save_as() {
                return;
            }
        }
        let Some(dir) = self.doc.dir().map(Path::to_path_buf) else {
            return;
        };
        let Some(src) = rfd::FileDialog::new()
            .set_title("Load a recording of a room")
            .add_filter("Audio", &musiton_io::file::AUDIO_EXTENSIONS)
            .pick_file()
        else {
            return;
        };
        self.read_in_background(&src, &dir, ImportTarget::Room { track, device });
    }

    /// Gives the recording `imported`, read from `src`, to the convolution reverb `device`.
    fn room_arrived(
        &mut self,
        track: musiton_core::ids::TrackId,
        device: musiton_core::ids::DeviceId,
        src: &Path,
        imported: musiton_io::file::Imported,
    ) {
        let p = &mut self.doc.project;
        let asset = musiton_core::ids::AssetId(p.alloc_id());
        let mut devices = p.track(track).map_or(Vec::new(), |t| t.devices.clone());
        let slot = devices.iter_mut().find(|d| d.id == device);
        let Some(musiton_project::DeviceKind::Builtin { samples, .. }) = slot.map(|d| &mut d.kind)
        else {
            self.set_status("The reverb for the recording is gone.");
            return;
        };
        *samples = vec![musiton_project::SampleZone::new(60, asset)];
        let edits = vec![
            musiton_project::Edit::AddAsset(Some(musiton_project::Asset {
                id: asset,
                file: imported.rel_path.clone(),
            })),
            musiton_project::Edit::SetDevices { track, devices },
        ];
        self.assets.insert(asset, imported.audio);
        let done = self.doc.perform(musiton_project::Edit::Batch(edits), false);
        self.set_status(match done {
            Ok(()) => format!("Loaded {}", src.display()),
            Err(e) => format!("Loading the recording failed: {e}"),
        });
    }

    /// Starts MusiRaw (installed next to Musiton).
    pub(crate) fn open_musiraw(&mut self) {
        let exe = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .map(|d| d.join(format!("musiraw{}", std::env::consts::EXE_SUFFIX)));
        match exe.filter(|e| e.exists()) {
            Some(exe) => {
                if let Err(e) = std::process::Command::new(exe).spawn() {
                    self.set_status(format!("Could not start MusiRaw: {e}"));
                }
            }
            None => self
                .set_status("MusiRaw is not installed next to Musiton (update Musiton to get it)."),
        }
    }

    /// Asks for an SFZ file, loads it and makes it the track's instrument.
    pub(crate) fn load_sfz(&mut self, track: musiton_core::ids::TrackId) {
        let mut dialog = rfd::FileDialog::new()
            .set_title("Load SFZ instrument or SoundFont")
            .add_filter("SFZ instrument or SoundFont", &["sfz", "sf2"]);
        if let Some(lib) = Settings::data_dir()
            .map(|d| d.join("Library"))
            .filter(|d| d.is_dir())
        {
            dialog = dialog.set_directory(lib);
        }
        let Some(path) = dialog.pick_file() else {
            return;
        };
        if path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("sf2"))
        {
            // A SoundFont starts with its first program; "GM sound" picks others.
            let preset = assets::sf2_path(&path, 0, 0);
            self.load_sfz_file(track, Path::new(&preset));
        } else {
            self.load_sfz_file(track, &path);
        }
    }

    /// Makes the track play General MIDI sound `bank`:`program`: from the SoundFont its
    /// sample instrument already plays, else from the GM sound set (which the sound
    /// library downloads).
    pub(crate) fn load_gm(&mut self, track: musiton_core::ids::TrackId, bank: u16, program: u16) {
        let current = self
            .doc
            .project
            .track(track)
            .and_then(|t| t.devices.first())
            .and_then(|d| d.sfz())
            .and_then(assets::parse_sf2_path)
            .map(|(file, _, _)| file);
        let file = current.or_else(|| Settings::data_dir().and_then(|d| library::gm_soundfont(&d)));
        let Some(file) = file else {
            self.set_status(
                "Download the GM sound set first (Options → Sound library → GeneralUser GS).",
            );
            self.win.library.open = true;
            return;
        };
        let preset = assets::sf2_path(&file, bank, program);
        self.load_sfz_file(track, Path::new(&preset));
    }

    /// Makes the track's instrument the sample instrument playing the SFZ file `path`.
    pub(crate) fn load_sfz_file(&mut self, track: musiton_core::ids::TrackId, path: &Path) {
        let path_str = path.to_string_lossy().into_owned();
        // The track gets the instrument now; it plays once the samples are read.
        if self.assets.sfz(&path_str).is_none() {
            self.jobs.sfz_problems.remove(&path_str);
            self.jobs.declined_sfz.remove(&path_str);
            self.jobs.sfz_loader.start(path_str.clone(), false);
        }
        let p = &mut self.doc.project;
        let Some(t) = p.track(track) else {
            return;
        };
        let mut devices = t.devices.clone();
        let keep = devices
            .first()
            .filter(|d| d.type_id() == musiton_devices::SFZ)
            .cloned();
        let mut d = keep.unwrap_or_else(|| {
            musiton_project::DeviceSlot::builtin(
                musiton_core::ids::DeviceId(p.alloc_id()),
                musiton_devices::SFZ,
            )
        });
        if let musiton_project::DeviceKind::Builtin { sfz, .. } = &mut d.kind {
            *sfz = Some(path_str);
        }
        match devices.first_mut() {
            Some(x) => *x = d,
            None => devices.push(d),
        }
        match self
            .doc
            .perform(musiton_project::Edit::SetDevices { track, devices }, false)
        {
            Ok(()) if self.jobs.sfz_loader.busy() => {
                self.set_status(format!("Loading {}…", path.display()));
            }
            Ok(()) => self.set_status(format!("Loaded {}", path.display())),
            Err(e) => self.set_status(format!("Loading the instrument failed: {e}")),
        }
    }

    /// Loads the audio files of the current project and resets clip selection.
    pub(crate) fn load_assets(&mut self) {
        // A new song: its plugins load from the states saved next to it.
        self.plugins
            .set
            .reset(self.doc.path.as_deref().and_then(plugin_set::states_dir));
        self.arrange.selected_clips.clear();
        self.arrange.selected = None;
        // Work still running for the song before must not land in this one.
        if self.jobs.importer.running() > 0 || self.win.relink.busy() {
            let text = "The song before was still importing files. Import them there again.";
            self.win.notices.info(text, None);
        }
        self.jobs.for_new_song();
        self.win.relink = relink::RelinkDialog::default();
        self.win.relink.missing = self.assets.load_project(&self.doc.project, self.doc.dir());
        self.load_missing_sfz();
    }

    /// Loads audio files the song uses that are not loaded yet (after restoring a version
    /// or undoing that); files that cannot be found go to the missing-files dialog.
    pub(crate) fn load_missing_assets(&mut self) {
        let failed = self.assets.load_missing(&self.doc.project, self.doc.dir());
        for f in failed {
            if !self.win.relink.missing.contains(&f) {
                self.win.relink.missing.push(f);
            }
        }
        self.load_missing_sfz();
    }

    /// File → Versions…: save the song as a named version, or restore one (undoable).
    pub(crate) fn versions_ui(&mut self, ctx: &egui::Context) {
        let song = self.doc.path.clone();
        match self.win.versions.show(ctx, song.as_deref()) {
            Some(versions::VersionAction::Save(name)) => {
                if let Some(song) = &song {
                    match versions::save(&self.doc.project, song, &name) {
                        Ok(_) => self.set_status("Version saved".to_owned()),
                        Err(e) => self.error = Some(format!("Saving the version failed: {e}")),
                    }
                }
            }
            Some(versions::VersionAction::Restore(path)) => match musiton_project::load(&path) {
                Ok(project) => {
                    let edit = musiton_project::Edit::ReplaceProject(Box::new(project));
                    match self.doc.perform(edit, false) {
                        Ok(()) => {
                            self.arrange.selected_clips.clear();
                            self.arrange.selected = None;
                            self.load_missing_assets();
                            self.set_status("Version restored (Undo goes back)".to_owned());
                        }
                        Err(e) => self.error = Some(format!("Restoring failed: {e}")),
                    }
                }
                Err(e) => self.error = Some(format!("Could not open {}:\n{e}", path.display())),
            },
            None => {}
        }
    }

    /// Starts loading the sample instruments the song uses that are not there yet, except
    /// those the user is being asked about or did not want.
    pub(crate) fn load_missing_sfz(&mut self) {
        for path in self.assets.missing_sfz(&self.doc.project) {
            let asked = self.jobs.large_sfz.iter().any(|(p, _)| *p == path);
            if !asked && !self.jobs.declined_sfz.contains(&path) {
                self.jobs.sfz_problems.remove(&path);
                self.jobs.sfz_loader.start(path, false);
            }
        }
    }

    /// Adds SFZ instruments that finished loading (their tracks start to play).
    pub(crate) fn finish_sfz_loads(&mut self) {
        for (path, result) in self.jobs.sfz_loader.finished() {
            let name = Path::new(&path)
                .file_stem()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone());
            match result {
                Ok(loaded) => {
                    let left_out = match loaded.skipped {
                        0 => String::new(),
                        n => format!(", {n} left out: their sample file is missing or faulty"),
                    };
                    let n = loaded.regions.len();
                    self.set_status(format!("Loaded {name} ({n} samples{left_out})"));
                    self.jobs.sfz_problems.remove(&path);
                    self.assets.insert_sfz(path, loaded);
                }
                Err(e) => {
                    tracing::error!("cannot load {path}: {e}");
                    self.set_status(format!("Loading {name} failed: {e}"));
                    self.jobs.sfz_problems.insert(path.clone(), e.to_string());
                    let asked = self.jobs.large_sfz.iter().any(|(p, _)| *p == path);
                    if !asked && matches!(e, assets::SfzFail::Large { .. }) {
                        self.jobs.large_sfz.push((path, format!("{name}: {e}.")));
                    }
                }
            }
        }
    }

    /// Asks whether an instrument that fills much of the memory should be loaded.
    pub(crate) fn large_sfz_ui(&mut self, ctx: &egui::Context) {
        let Some((_, text)) = self.jobs.large_sfz.first() else {
            return;
        };
        let mut choice = None;
        egui::Modal::new(egui::Id::unique("large-sfz")).show(ctx, |ui| {
            ui.heading("Very large instrument");
            ui.label(text.as_str());
            ui.label("When the memory is full, the whole computer becomes slow.");
            ui.horizontal(|ui| {
                if ui.button("Load it anyway").clicked() {
                    choice = Some(true);
                }
                if ui.button("Do not load").clicked() {
                    choice = Some(false);
                }
            });
        });
        if let Some(load) = choice {
            let (path, _) = self.jobs.large_sfz.remove(0);
            if load {
                self.jobs.sfz_problems.remove(&path);
                self.jobs.sfz_loader.start(path, true);
            } else {
                self.jobs.declined_sfz.insert(path);
            }
        }
    }

    /// The "missing audio files" dialog. Located files are converted in the background.
    pub(crate) fn relink_ui(&mut self, ctx: &egui::Context) {
        let located: Vec<_> = self
            .win
            .relink
            .show(ctx)
            .into_iter()
            .filter_map(|action| match action {
                relink::RelinkAction::Use(id, src) => Some((id, src)),
                relink::RelinkAction::Close => None,
            })
            .collect();
        if let Some(dir) = self.doc.dir().map(Path::to_path_buf) {
            let rate = self.doc.project.sample_rate;
            self.win.relink.convert(located, dir, rate);
        }
        for (id, src, result) in self.win.relink.finished() {
            match result {
                Ok(imported) => {
                    let edit = musiton_project::Edit::RelinkAsset {
                        id,
                        file: imported.rel_path,
                    };
                    match self.doc.perform(edit, false) {
                        Ok(()) => {
                            self.assets.insert(id, imported.audio);
                            self.win.relink.missing.retain(|(m, _)| *m != id);
                        }
                        Err(e) => self.error = Some(format!("Relinking failed: {e}")),
                    }
                }
                Err(e) => {
                    self.error = Some(format!("Could not use {}:\n{e}", src.display()));
                }
            }
        }
        if self.win.relink.busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    /// Converts audio files to the device rate in the background when it differs from
    /// the project rate (otherwise clips would play with simple interpolation).
    pub(crate) fn update_conversion(&mut self) {
        use std::sync::mpsc::TryRecvError;
        if let Some(rx) = &self.jobs.converting {
            match rx.try_recv() {
                Ok(done) => {
                    let rate = self
                        .output
                        .as_ref()
                        .map_or(0, |(_, e)| e.sample_rate() as u32);
                    for (id, audio) in done {
                        match audio {
                            Some(a) => self.assets.insert_playback(id, a),
                            None => {
                                self.jobs.conversion_failed.insert((id, rate));
                            }
                        }
                    }
                    self.jobs.converting = None;
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => self.jobs.converting = None,
            }
        }
        let Some((_, engine)) = &self.output else {
            return;
        };
        let rate = engine.sample_rate() as u32;
        let todo: Vec<_> = self
            .assets
            .needs_conversion(rate)
            .into_iter()
            .filter(|(id, _)| !self.jobs.conversion_failed.contains(&(*id, rate)))
            .collect();
        if todo.is_empty() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("rate-convert".into())
            .spawn(move || {
                let done = todo
                    .into_iter()
                    .map(|(id, a)| {
                        let converted = musiton_io::file::resample((*a).clone(), rate);
                        if let Err(e) = &converted {
                            tracing::error!("converting audio to {rate} Hz failed: {e}");
                        }
                        (id, converted.ok())
                    })
                    .collect();
                let _ = tx.send(done);
            });
        if spawned.is_ok() {
            self.jobs.converting = Some(rx);
            self.set_status(format!("Converting audio to the device rate ({rate} Hz)…"));
        }
    }

    /// Lets the user pick a video, sets it as the project's video and imports its sound.
    pub(crate) fn import_video(&mut self) {
        let Some(file) = rfd::FileDialog::new()
            .add_filter("Video", video_view::EXTENSIONS)
            .pick_file()
        else {
            return;
        };
        match self.video.load(&file, self.doc.project.sample_rate) {
            Ok(v) => match self
                .doc
                .perform(musiton_project::Edit::SetVideo(Some(v)), false)
            {
                Ok(()) => {
                    self.video.open = true;
                    self.set_status("Video imported");
                }
                Err(e) => self.set_status(format!("Importing the video failed: {e}")),
            },
            Err(e) => self.set_status(format!("Cannot import {}: {e}", file.display())),
        }
    }

    /// Keeps the video window in step with the playhead and applies what it asks for.
    pub(crate) fn update_video(&mut self, ctx: &egui::Context) {
        let (tick, playing) = self.playhead();
        let secs = tick.map(|t| self.doc.project.tempo.tick_to_seconds(t));
        for event in self.video.update(ctx, &self.doc.project, secs, playing) {
            match event {
                video_view::VideoEvent::Edit { edit, merge } => {
                    if let Err(e) = self.doc.perform(*edit, merge) {
                        self.set_status(format!("Video change failed: {e}"));
                    }
                }
                video_view::VideoEvent::ImportAudio(path) => {
                    self.import(vec![path], None, musiton_core::Tick(0));
                }
                video_view::VideoEvent::Status(msg) => self.set_status(msg),
            }
        }
    }

    /// Collects finished warp renderings and starts rendering the missing ones (one batch
    /// at a time, so dragging the tempo does not pile up work).
    pub(crate) fn update_warps(&mut self) {
        use std::sync::mpsc::TryRecvError;
        if let Some(rx) = &self.jobs.warping {
            match rx.try_recv() {
                Ok(done) => {
                    for (k, audio) in done {
                        self.assets.insert_warped(k, audio);
                    }
                    self.jobs.warping = None;
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => self.jobs.warping = None,
            }
        }
        let Some((_, engine)) = &self.output else {
            return;
        };
        let rate = engine.sample_rate() as u32;
        let (keys, jobs) = warp::todo(&self.doc.project, &self.assets, rate);
        self.assets.keep_warped(&keys);
        if jobs.is_empty() {
            return;
        }
        let tempo = self.doc.project.tempo.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("warp".into())
            .spawn(move || {
                let done = jobs
                    .into_iter()
                    .map(|(k, clip, audio)| (k, warp::render(&clip, &audio, &tempo, rate)))
                    .collect();
                let _ = tx.send(done);
            });
        if spawned.is_ok() {
            self.jobs.warping = Some(rx);
        }
    }

    /// Starts importing `files`; the first goes to `track`, others onto new tracks.
    pub(crate) fn import(
        &mut self,
        files: Vec<PathBuf>,
        track: Option<musiton_core::ids::TrackId>,
        at: musiton_core::Tick,
    ) {
        if self.doc.dir().is_none() {
            self.set_status("Save the project first: imported audio is copied into its folder.");
            if !self.save_as() {
                return;
            }
        }
        let Some(dir) = self.doc.dir().map(Path::to_path_buf) else {
            return;
        };
        // Audio dropped on an instrument track becomes its sample; on a bus or folder it
        // goes to a new audio track (a clip there would cover the track's notes).
        let dropped_on = track;
        let kind = track
            .and_then(|t| self.doc.project.track(t))
            .map(|t| t.kind);
        let track = track.filter(|_| kind == Some(musiton_project::TrackKind::Audio));
        if let (Some(t), Some(sfz)) = (dropped_on, files.iter().find(|f| browser::is_sfz(f))) {
            if kind == Some(musiton_project::TrackKind::Instrument) {
                let sfz = sfz.clone();
                self.load_sfz_file(t, &sfz);
                return;
            }
        }
        for (i, file) in files.into_iter().enumerate() {
            if browser::is_sfz(&file) {
                self.set_status("Drop an SFZ instrument onto an instrument track.");
                continue;
            }
            if !musiton_io::file::is_audio_file(&file) {
                self.set_status(format!("Not an audio file: {}", file.display()));
                continue;
            }
            if i == 0 && kind == Some(musiton_project::TrackKind::Instrument) {
                if let Some(t) = dropped_on {
                    self.load_sample_file(t, None, &file, &dir);
                    continue;
                }
            }
            let target = ImportTarget::Clip {
                track: if i == 0 { track } else { None },
                at,
            };
            self.jobs
                .importer
                .start(file, dir.clone(), self.doc.project.sample_rate, target);
        }
    }

    /// Puts finished imports where they belong (one undo step per file).
    pub(crate) fn finish_imports(&mut self) {
        for ImportDone {
            source,
            target,
            result,
            heard,
            note,
        } in self.jobs.importer.finished()
        {
            let from_video = video_view::is_extracted(&source);
            if from_video {
                let _ = std::fs::remove_file(&source);
            }
            let imported = match result {
                Ok(i) => i,
                Err(e) => {
                    self.set_status(format!("Import of {} failed: {e}", source.display()));
                    continue;
                }
            };
            let (track, at) = match target {
                ImportTarget::Clip { track, at } => (track, at),
                ImportTarget::Sampler { track, key } => {
                    self.sample_arrived(track, key, &source, imported, note);
                    continue;
                }
                ImportTarget::Room { track, device } => {
                    self.room_arrived(track, device, &source, imported);
                    continue;
                }
            };
            let p = &mut self.doc.project;
            let asset = musiton_core::ids::AssetId(p.alloc_id());
            let clip_id = musiton_core::ids::ClipId(p.alloc_id());
            let sr = f64::from(imported.audio.sample_rate);
            let end = musiton_project::clip_edit::tick_after_frames(
                &p.tempo,
                at,
                imported.audio.frames() as f64,
                sr,
            );
            let mut edits = vec![musiton_project::Edit::AddAsset(Some(
                musiton_project::Asset {
                    id: asset,
                    file: imported.rel_path.clone(),
                },
            ))];
            let track = match track.filter(|t| p.track(*t).is_some()) {
                Some(t) => t,
                None => {
                    let name = source
                        .file_stem()
                        .map_or("Audio".to_owned(), |s| s.to_string_lossy().into_owned());
                    let n = p.tracks.len();
                    let track = musiton_ui::arrange::new_track(
                        p,
                        name,
                        musiton_project::TrackKind::Audio,
                        n,
                    );
                    let id = track.id;
                    edits.push(musiton_project::Edit::AddTrack {
                        index: n,
                        track: Some(track),
                    });
                    id
                }
            };
            edits.push(musiton_project::Edit::AddClip {
                track,
                clip: Some(musiton_project::Clip::Audio(musiton_project::AudioClip {
                    id: clip_id,
                    asset,
                    start: at,
                    length: musiton_core::Tick((end.0 - at.0).max(1)),
                    ..musiton_project::AudioClip::default()
                })),
            });
            self.assets.insert(asset, imported.audio);
            match self.doc.perform(musiton_project::Edit::Batch(edits), false) {
                Ok(()) => {
                    self.set_status(format!("Imported {}", source.display()));
                    if let Some(heard) = heard.filter(|_| !from_video) {
                        self.offer_warp(clip_id, at, &heard);
                    }
                }
                Err(e) => self.set_status(format!("Import failed: {e}")),
            }
        }
    }

    /// Offers to make an imported loop follow the song tempo, when its own is another one.
    fn offer_warp(
        &mut self,
        clip: musiton_core::ids::ClipId,
        at: musiton_core::Tick,
        heard: &musiton_dsp::analysis::Analysis,
    ) {
        use musiton_app::sample_index::{key_text, tempo_text};
        let Some((own, _)) = heard.tempo else {
            return;
        };
        let song = self.doc.project.tempo.bpm_at(at.0 as f64);
        let bpm = musiton_project::clip_edit::loop_tempo(own, song);
        if (bpm / song - 1.0).abs() < SAME_TEMPO {
            return;
        }
        let key = heard
            .key
            .map_or(String::new(), |(k, _)| format!(" · {}", key_text(k)));
        let text = format!(
            "The loop has {} BPM{key}, the song {} BPM.",
            tempo_text(own),
            tempo_text(song)
        );
        let serial = self.doc.serial;
        self.win.notices.offer_warp(serial, clip, bpm, text);
    }

    /// Makes audio clips, given with the tempo of their files, follow the song tempo (one
    /// undo step).
    pub(crate) fn warp_to_tempo(&mut self, clips: &[(musiton_core::ids::ClipId, f64)]) {
        let edits = warp_edits(&self.doc.project, clips);
        if edits.is_empty() {
            return; // Deleted in the meantime.
        }
        let edit = musiton_project::Edit::Batch(edits);
        if let Err(e) = self.doc.perform(edit, false) {
            self.set_status(format!("Warping failed: {e}"));
        }
    }

    /// Sets the root key of the sampler or granular instrument `device`, if it still plays the sample `asset`.
    pub(crate) fn set_root_key(
        &mut self,
        device: musiton_core::ids::DeviceId,
        asset: musiton_core::ids::AssetId,
        key: u8,
    ) {
        let found = self.doc.project.tracks.iter().find(|t| {
            t.devices
                .iter()
                .any(|d| d.id == device && plays_sample(d, asset))
        });
        let Some(t) = found else {
            return; // Deleted in the meantime.
        };
        let (track, mut devices) = (t.id, t.devices.clone());
        for d in devices.iter_mut().filter(|d| d.id == device) {
            if let Some(root) = musiton_devices::root_param(d.type_id()) {
                d.set_param(root, Some(f32::from(key)));
            }
        }
        let edit = musiton_project::Edit::SetDevices { track, devices };
        if let Err(e) = self.doc.perform(edit, false) {
            self.set_status(format!("Setting the root key failed: {e}"));
        }
    }

    /// Collects what was heard in sample files and in the song's own audio.
    pub(crate) fn poll_samples(&mut self, ctx: &egui::Context) {
        let recording = self.takes_busy();
        let playing = self.playhead().1;
        if self.samples.poll(recording, playing) {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        let state = (self.doc.serial, self.doc.revision, self.samples.revision());
        if self.file_tempos.of == Some(state) {
            return;
        }
        let Some(dir) = self.doc.dir().map(Path::to_path_buf) else {
            return;
        };
        self.file_tempos.of = Some(state);
        self.file_tempos.known.clear();
        let p = &self.doc.project;
        // Only files used by clips: a kit's samples have no tempo.
        let used: std::collections::HashSet<_> = p
            .tracks
            .iter()
            .flat_map(|t| &t.clips)
            .filter_map(|c| match c {
                musiton_project::Clip::Audio(a) => Some(a.asset),
                musiton_project::Clip::Midi(_) => None,
            })
            .collect();
        for a in p.assets.iter().filter(|a| used.contains(&a.id)) {
            let heard = self.samples.look(&dir.join(&a.file));
            if let Some((bpm, _)) = heard.and_then(|h| h.tempo) {
                self.file_tempos.known.insert(a.id, bpm);
            }
        }
    }
}

/// Media work running in the background: imports, sample instruments, conversion, warping, previews.
#[derive(Default)]
pub(crate) struct MediaJobs {
    pub(crate) importer: crate::Importer,
    /// SFZ instruments being read in the background.
    pub(crate) sfz_loader: crate::assets::SfzLoader,
    /// Why a sample instrument (SFZ / SoundFont path) could not be loaded.
    pub(crate) sfz_problems: std::collections::HashMap<String, String>,
    /// Sample instruments that fill much of the memory and wait for an answer: path, text.
    pub(crate) large_sfz: Vec<(String, String)>,
    /// Those the user did not want; picking one again asks again.
    pub(crate) declined_sfz: std::collections::HashSet<String>,
    /// Background conversion of the project's audio to the device rate.
    pub(crate) converting: Option<std::sync::mpsc::Receiver<crate::assets::Converted>>,
    /// Assets whose conversion failed (not retried; they play interpolated).
    pub(crate) conversion_failed: std::collections::HashSet<(musiton_core::ids::AssetId, u32)>,
    /// Background time-stretching of warped clips.
    pub(crate) warping:
        Option<std::sync::mpsc::Receiver<Vec<(u64, musiton_core::audio::AudioData)>>>,
    /// A file being read for the browser's preview.
    pub(crate) audition: Option<std::sync::mpsc::Receiver<Box<musiton_engine::Audition>>>,
    /// A song of another program being imported in the background: the new song file
    /// with a hint for the user, or why it failed.
    pub(crate) song_import:
        Option<std::sync::mpsc::Receiver<Result<(std::path::PathBuf, &'static str), String>>>,
}

impl MediaJobs {
    /// Forgets all work for the audio of the song that was open: its results would reach
    /// parts of the new song with the same numbers.
    fn for_new_song(&mut self) {
        self.importer = crate::Importer::default();
        self.sfz_loader = crate::assets::SfzLoader::default();
        self.large_sfz.clear();
        self.declined_sfz.clear();
        self.converting = None;
        self.conversion_failed.clear();
        self.warping = None;
    }
}

/// A loop this near to the song tempo needs no warping.
const SAME_TEMPO: f64 = 0.001;

/// Tempos of the song's audio files.
#[derive(Default)]
pub(crate) struct FileTempos {
    /// The song (serial, revision) and sample results the tempos were made from.
    of: Option<(u64, u64, u64)>,
    /// Tempo by audio file, where it is clear.
    pub(crate) known: std::collections::HashMap<musiton_core::ids::AssetId, f64>,
}

/// Whether the sampler `d` has the sample `asset`.
fn plays_sample(d: &musiton_project::DeviceSlot, asset: musiton_core::ids::AssetId) -> bool {
    matches!(&d.kind, musiton_project::DeviceKind::Builtin { samples, .. }
        if samples.iter().any(|z| z.asset == asset))
}

/// The edits that make those of `clips` that still exist follow the song tempo.
fn warp_edits(
    p: &musiton_project::Project,
    clips: &[(musiton_core::ids::ClipId, f64)],
) -> Vec<musiton_project::Edit> {
    let mut edits = Vec::new();
    let mut done = Vec::new();
    for t in &p.tracks {
        for c in &t.clips {
            let musiton_project::Clip::Audio(a) = c else {
                continue;
            };
            let Some((_, bpm)) = clips.iter().find(|(id, _)| *id == a.id) else {
                continue;
            };
            // Linked clips are warped together.
            if a.link.is_some_and(|l| done.contains(&l)) {
                continue;
            }
            done.extend(a.link);
            edits.extend(musiton_project::links::warp(p, t.id, a, Some(*bpm)));
        }
    }
    edits
}

/// What [`tune_sampler`] did with a sample's note.
#[derive(Debug, PartialEq)]
enum RootKey {
    /// Nothing to do (a pad, a sound without a note, or already right).
    Keep,
    /// The root key is the sample's note now.
    Set,
    /// The track has notes: another root key would transpose them, so the user decides.
    Offer,
}

/// Root key of a sampler or granular instrument until it is set (C4).
const DEFAULT_ROOT: f32 = 60.0;

/// Makes the note of a sample just loaded the root key of the plain sampler (or granular
/// instrument) it is in, so that its keys play their own pitch.
fn tune_sampler(
    devices: &mut [musiton_project::DeviceSlot],
    note: Option<musiton_dsp::analysis::Note>,
    has_notes: bool,
) -> RootKey {
    let Some(d) = devices.first_mut() else {
        return RootKey::Keep;
    };
    let drum = d.type_id() == musiton_devices::SAMPLER
        && d.param(musiton_devices::sampler::id::DRUM).unwrap_or(0.0) >= 0.5;
    let Some(root_id) = musiton_devices::root_param(d.type_id()).filter(|_| !drum) else {
        return RootKey::Keep;
    };
    let root = note.map_or(DEFAULT_ROOT, |n| f32::from(n.key));
    if d.param(root_id).unwrap_or(DEFAULT_ROOT).round() == root {
        return RootKey::Keep;
    }
    if has_notes {
        return match note {
            Some(_) => RootKey::Offer,
            None => RootKey::Keep,
        };
    }
    // Without a note back to the default, so that an earlier sample's root does not stay.
    d.set_param(root_id, note.map(|_| root));
    match note {
        Some(_) => RootKey::Set,
        None => RootKey::Keep,
    }
}

/// The key of the first drum rack pad that is off and has no sample.
fn rack_free_pad(d: &musiton_project::DeviceSlot) -> Option<u8> {
    use musiton_devices::drum_rack::{id, sound, FIRST_KEY, PADS, PARAMS};
    (0..PADS).find_map(|pad| {
        let sound_id = id::pad(pad, id::SOUND);
        let default = PARAMS.get(sound_id as usize)?.default;
        let key = FIRST_KEY + u8::try_from(pad).ok()?;
        let off = d.param(sound_id).unwrap_or(default) == f32::from(sound::OFF);
        let empty = d.samples().iter().all(|z| z.key != key);
        (off && empty).then_some(key)
    })
}

/// Makes `asset` the sample of the first device: drum rack pad `key` (its sound becomes
/// "Sample"), the sampler's pad `key`, or the only sample (`key` = `None`) of a sampler or
/// granular instrument. Any other
/// instrument is replaced by a sampler with id `new_id`.
fn place_sample(
    devices: &mut Vec<musiton_project::DeviceSlot>,
    key: Option<u8>,
    asset: musiton_core::ids::AssetId,
    new_id: musiton_core::ids::DeviceId,
) {
    use musiton_devices::drum_rack::{id, pad_of, sound};
    let rack_pad = key.and_then(pad_of).filter(|_| {
        devices
            .first()
            .is_some_and(|d| d.type_id() == musiton_devices::DRUM_RACK)
    });
    if let (Some(pad), Some(d)) = (rack_pad, devices.first_mut()) {
        d.set_param(id::pad(pad, id::SOUND), Some(f32::from(sound::SAMPLE)));
    } else if devices.first().is_none_or(|d| match d.type_id() {
        musiton_devices::SAMPLER => false,
        musiton_devices::GRANULAR => key.is_some(),
        _ => true,
    }) {
        let d = musiton_project::DeviceSlot::builtin(new_id, musiton_devices::SAMPLER);
        match devices.first_mut() {
            Some(x) => *x = d,
            None => devices.push(d),
        }
    }
    if let Some(musiton_project::DeviceSlot {
        kind: musiton_project::DeviceKind::Builtin { samples, .. },
        ..
    }) = devices.first_mut()
    {
        match key {
            Some(k) => samples.retain(|z| z.key != k),
            None => samples.clear(),
        }
        samples.push(musiton_project::SampleZone::new(key.unwrap_or(60), asset));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_core::ids::{AssetId, DeviceId};
    use musiton_devices::drum_rack::{id, sound};
    use musiton_project::DeviceSlot;

    #[test]
    fn a_sample_on_a_drum_rack_pad_keeps_the_rack() {
        let mut devices = vec![DeviceSlot::builtin(DeviceId(1), musiton_devices::DRUM_RACK)];
        place_sample(&mut devices, Some(38), AssetId(5), DeviceId(9));
        let d = &devices[0];
        assert_eq!(d.type_id(), musiton_devices::DRUM_RACK);
        assert_eq!(d.id, DeviceId(1));
        assert_eq!(
            d.param(id::pad(2, id::SOUND)),
            Some(f32::from(sound::SAMPLE))
        );
        assert_eq!(d.samples().len(), 1);
        assert_eq!((d.samples()[0].key, d.samples()[0].asset), (38, AssetId(5)));
        // A second file on the same pad replaces the first.
        place_sample(&mut devices, Some(38), AssetId(6), DeviceId(9));
        assert_eq!(devices[0].samples().len(), 1);
        // No free pad in the Init kit (every pad plays a sound); one switched off is.
        assert_eq!(rack_free_pad(&devices[0]), None);
        devices[0].set_param(id::pad(4, id::SOUND), Some(f32::from(sound::OFF)));
        assert_eq!(rack_free_pad(&devices[0]), Some(40));
        // A key outside the pads turns the track into a sampler, as before.
        place_sample(&mut devices, None, AssetId(7), DeviceId(9));
        assert_eq!(devices[0].type_id(), musiton_devices::SAMPLER);
    }

    #[test]
    fn the_note_of_a_sample_becomes_the_root_key_unless_the_track_has_notes() {
        use musiton_devices::sampler::id;
        let id0 = musiton_core::ids::DeviceId(1);
        let sampler = || {
            vec![musiton_project::DeviceSlot::builtin(
                id0,
                musiton_devices::SAMPLER,
            )]
        };
        let f1 = Some(musiton_dsp::analysis::Note {
            key: 29,
            cents: 3.0,
        });
        let mut d = sampler();
        assert_eq!(tune_sampler(&mut d, f1, false), RootKey::Set);
        assert_eq!(d[0].param(id::ROOT), Some(29.0));
        assert_eq!(tune_sampler(&mut d, f1, true), RootKey::Keep);
        // The next sample has no note: the last root key must not stay.
        assert_eq!(tune_sampler(&mut d, None, false), RootKey::Keep);
        assert_eq!(d[0].param(id::ROOT), None);
        // With notes on the track only an offer.
        assert_eq!(tune_sampler(&mut d, f1, true), RootKey::Offer);
        assert_eq!(d[0].param(id::ROOT), None);
        // Drum mode and other instruments stay as they are.
        d[0].set_param(id::DRUM, Some(1.0));
        assert_eq!(tune_sampler(&mut d, f1, false), RootKey::Keep);
        let mut rack = vec![musiton_project::DeviceSlot::builtin(
            id0,
            musiton_devices::DRUM_RACK,
        )];
        assert_eq!(tune_sampler(&mut rack, f1, false), RootKey::Keep);
        assert_eq!(rack[0].param(id::ROOT), None);
    }

    #[test]
    fn only_clips_that_still_exist_are_warped() {
        use musiton_core::ids::{AssetId, ClipId, TrackId};
        let mut p = musiton_project::Project::default();
        let song = p.tempo.bpm_at(0.0);
        let clip = musiton_project::AudioClip {
            id: ClipId(5),
            asset: AssetId(1),
            length: musiton_core::Tick(3_840),
            ..musiton_project::AudioClip::default()
        };
        p.tracks.push(musiton_project::Track {
            id: TrackId(2),
            clips: vec![musiton_project::Clip::Audio(clip)],
            ..musiton_project::Track::default()
        });
        let edits = warp_edits(&p, &[(ClipId(5), song * 1.25), (ClipId(6), 90.0)]);
        let [musiton_project::Edit::ReplaceClip {
            clip: musiton_project::Clip::Audio(a),
            ..
        }] = edits.as_slice()
        else {
            panic!("{edits:?}");
        };
        assert_eq!(a.warp.as_ref().map(|w| w.bpm), Some(song * 1.25));
        // The same audio is longer in beats.
        assert!((a.length.0 - 4_800).abs() <= 1, "{}", a.length.0);
        assert!(warp_edits(&p, &[(ClipId(6), 90.0)]).is_empty());
    }

    #[test]
    fn a_granular_instrument_keeps_its_knobs_when_it_gets_a_sample() {
        use musiton_core::ids::{AssetId, DeviceId};
        use musiton_devices::granular::id;
        let grains = DeviceSlot::builtin(DeviceId(1), musiton_devices::GRANULAR);
        let mut devices = vec![grains];
        devices[0].set_param(id::SIZE, Some(0.3));
        for asset in [AssetId(5), AssetId(6)] {
            place_sample(&mut devices, None, asset, DeviceId(9));
            let zones = devices[0].samples();
            assert_eq!((zones.len(), zones[0].asset), (1, asset));
        }
        assert_eq!(devices[0].param(id::SIZE), Some(0.3));
        let note = Some(musiton_dsp::analysis::Note {
            key: 53,
            cents: 0.0,
        });
        assert_eq!(tune_sampler(&mut devices, note, false), RootKey::Set);
        assert_eq!(devices[0].param(id::ROOT), Some(53.0));
        // A pad's sample needs a sampler.
        place_sample(&mut devices, Some(38), AssetId(7), DeviceId(9));
        assert_eq!(devices[0].type_id(), musiton_devices::SAMPLER);
    }

    #[test]
    fn a_root_key_offer_belongs_to_its_sample() {
        use musiton_core::ids::{AssetId, DeviceId};
        let mut devices = Vec::new();
        place_sample(&mut devices, None, AssetId(1), DeviceId(9));
        assert!(plays_sample(&devices[0], AssetId(1)));
        place_sample(&mut devices, None, AssetId(2), DeviceId(10));
        assert!(!plays_sample(&devices[0], AssetId(1)));
    }
}
