//! The remote-control port: commands and the state report.

use super::*;
use crate::plugin_set::PluginSet;
use serde_json::json;

/// The answer for a command that failed with `e`.
fn fail(e: String) -> Option<serde_json::Value> {
    Some(json!({"ok": false, "error": e}))
}

impl App {
    /// Answers the commands that came in over the control port.
    pub(crate) fn serve_remote(&mut self, ctx: &egui::Context) {
        if self.remote.server.is_none() && self.settings.ui.ai_control && !self.remote.failed {
            match remote::Server::start(ctx.clone()) {
                Ok(server) => self.remote.server = Some(server),
                Err(e) => {
                    self.remote.failed = true;
                    self.win
                        .notices
                        .error(format!("AI control could not open its port: {e}"));
                }
            }
        }
        let requests = match &self.remote.server {
            Some(server) => server.take(),
            None => return,
        };
        let ppp = ctx.pixels_per_point();
        let handled = !requests.is_empty();
        for req in requests {
            if std::time::Instant::now() > req.deadline {
                let _ = req.reply.send(serde_json::json!({"ok": false,
                    "error": "Musiton was busy; the command was not carried out"}));
                continue;
            }
            if self.remote.injector.queue(&req.command, ppp, &req.reply) {
                continue;
            }
            if let Some(answer) = self.remote_command(ctx, req.command, &req.reply) {
                let _ = req.reply.send(answer);
            }
        }
        if self.remote.injector.busy() {
            ctx.request_repaint();
        }
        // Commands take effect in `ui` (playback, sound graph, fed input), which eframe
        // skips while the window is minimized or hidden: ask for that pass anyway.
        if handled || self.remote.injector.busy() || self.win.load.is_asked() {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
            ctx.request_repaint();
        }
    }

    /// Carries out one non-input remote command; `None` when the answer comes later.
    pub(crate) fn remote_command(
        &mut self,
        ctx: &egui::Context,
        command: remote::Command,
        reply: &std::sync::mpsc::Sender<serde_json::Value>,
    ) -> Option<serde_json::Value> {
        use remote::Command as C;
        match command {
            C::State => Some(self.remote_state(ctx)),
            C::Load => {
                if self.output.is_none() {
                    return fail("audio is off".into());
                }
                self.win.load.ask(reply.clone());
                None
            }
            C::Open { path } => {
                self.error = None;
                self.open_path(&path);
                match &self.error {
                    Some(e) => fail(e.clone()),
                    None => Some(json!({"ok": true, "song": self.doc.name()})),
                }
            }
            C::OpenSong {
                path,
                discard_unsaved,
            } => self.remote_open_song(path, discard_unsaved),
            C::Params {
                track,
                device,
                midi: false,
            } if self.plugin_at(&track, device).is_some() => self
                .plugin_params_json(&track, device)
                .map_or_else(fail, Some),
            C::Params {
                track,
                device,
                midi,
            } => match ai::params_json(&self.doc.project, &track, device, midi) {
                Ok(mut answer) => {
                    answer["ok"] = json!(true);
                    let d = ai::find_device(&self.doc.project, &track, device, midi);
                    if let Some(sfz) = d.and_then(|d| self.sfz_status(d)) {
                        answer["sfz"] = sfz;
                    }
                    Some(answer)
                }
                Err(e) => fail(e),
            },
            C::SetSamples {
                track,
                device,
                zones,
                replace,
            } => self.remote_set_samples(track, device, zones, replace),
            C::ImportAudio { path, track, bar } => {
                let mut project = self.doc.project.clone();
                let dir = self.doc.dir();
                let done =
                    crate::ai_arrange::import_audio(&mut project, dir, &path, track.as_ref(), bar);
                self.add_files(&project, done)
            }
            C::Render {
                path,
                from_bar,
                to_bar,
                tracks,
                tail_secs,
                overwrite,
            } => {
                let job = RenderRequest {
                    path,
                    from_bar,
                    to_bar,
                    tracks,
                    tail_secs,
                    overwrite,
                };
                self.remote_render(reply, job)
            }
            C::Demo => {
                self.error = None;
                self.open_demo();
                match &self.error {
                    Some(e) => fail(e.clone()),
                    None => Some(json!({"ok": true})),
                }
            }
            C::Save { path, overwrite } => self.remote_save(path, overwrite),
            C::Play | C::Stop => {
                let want = matches!(command, C::Play);
                if self.playhead().1 != want {
                    self.transport.toggle_play = true;
                }
                Some(json!({"ok": true}))
            }
            C::Locate { bar } => {
                let tick = self.doc.project.meter().at_bars((bar - 1.0).max(0.0));
                self.apply_actions(vec![UiAction::Locate(tick)]);
                Some(json!({"ok": true}))
            }
            C::FreezeTrack { track, mode } => self.remote_freeze(reply, &track, mode),
            C::MelodyToNotes {
                track,
                clip,
                bar,
                plain,
            } => {
                let found = self.remote_clip(&track, clip, bar);
                match found.and_then(|(t, c)| self.melody_to_notes(t, c, !plain)) {
                    Ok((track, notes)) => {
                        Some(json!({"ok": true, "track": track.0, "notes": notes}))
                    }
                    Err(e) => fail(e),
                }
            }
            C::ExportScore {
                track,
                path,
                staves,
                shortest,
                overwrite,
            } => {
                let shortest = shortest.unwrap_or(16);
                if ![8, 16, 32].contains(&shortest) {
                    return fail("shortest must be 8, 16 or 32".into());
                }
                let options = musiton_project::score::ScoreOptions {
                    staves,
                    shortest,
                    ..Default::default()
                };
                match self.remote_score(&track, &path, &options, overwrite) {
                    Ok(()) => Some(json!({"ok": true, "path": path.display().to_string()})),
                    Err(e) => fail(e),
                }
            }
            C::SliceClip {
                track,
                clip,
                bar,
                sampler,
            } => self.remote_slice(&track, clip, bar, sampler),
            C::WarpClip {
                track,
                clip,
                bar,
                change,
            } => match self.warp_clip(&track, clip, bar, &change) {
                Ok(answer) => Some(answer),
                Err(e) => fail(e),
            },
            C::AnalyzeSample { path } => self.remote_analyze(reply, path),
            C::FindSimilarSamples {
                path,
                folder,
                limit,
            } => self.remote_find_similar(reply, path, folder, limit.unwrap_or(10).clamp(1, 100)),
            C::Screenshot { path } => self.remote_screenshot(ctx, reply, path),
            C::Log { lines } => {
                Some(json!({"ok": true, "log": remote::log_tail(lines.unwrap_or(50))}))
            }
            C::Quit => {
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                Some(json!({"ok": true}))
            }
            // Input commands are handled by the injector.
            C::Song => {
                let p = &self.doc.project;
                let meter = p.meter();
                let links = musiton_project::links::active(p);
                let tracks: Vec<_> = p
                    .tracks
                    .iter()
                    .map(|t| {
                        let clips: Vec<_> = t
                            .clips
                            .iter()
                            .map(|c| {
                                json!({
                                    "id": c.id().0,
                                    "bar": meter.bars_at(c.start()) + 1.0,
                                    "bars": meter.bars_at(c.end()) - meter.bars_at(c.start()),
                                    "midi": matches!(c, musiton_project::Clip::Midi(_)),
                                    // Clips with the same number are linked.
                                    "link": c.link().filter(|l| links.contains(l)),
                                    "lyrics": ai::lyrics_json(c),
                                    "accompany": crate::ai_chords::accompany_json(c),
                                })
                            })
                            .collect();
                        let devices: Vec<_> = t
                            .devices
                            .iter()
                            .enumerate()
                            .map(|(i, d)| {
                                json!({"index": i, "type": d.type_id(),
                                    "on": !d.bypass,
                                    "paths": crate::ai_paths::paths_json(d),
                                    "in_path": crate::ai_paths::in_path_json(t, d),
                                    "sidechain": ai::sidechain_json(p, d),
                                    "sfz": self.sfz_status(d),
                                    "samples": ai::samples_json(p, d)})
                            })
                            .collect();
                        json!({"id": t.id.0, "name": t.name, "kind": format!("{:?}", t.kind),
                            "mute": t.strip.mute, "solo": t.strip.solo,
                            "frozen": t.frozen.is_some(),
                            "folder": t.parent.map(|f| f.0),
                            "modulators": crate::ai_arrange::modulators_json(t),
                            "output": ai::output_json(p, t), "sends": ai::sends_json(p, t),
                            "automation": ai::automation_json(p, t),
                            "midi_effects": ai::midi_effects_json(t),
                            "devices": devices, "clips": clips})
                    })
                    .collect();
                Some(
                    json!({"ok": true, "text": print_song::describe(p), "tracks": tracks,
                    "chords": crate::ai_chords::chords_json(p),
                    "places": crate::ai_arrange::places_json(p),
                    "song_notes": p.notepad}),
                )
            }
            C::Catalog => {
                let mut catalog = ai::catalog();
                catalog["plugins"] = self.plugin_catalog();
                Some(json!({"ok": true, "catalog": catalog}))
            }
            C::Edit { edit } => self.remote_edit(edit),
            C::Undo => {
                self.undo();
                Some(json!({"ok": true}))
            }
            C::Redo => {
                self.redo();
                Some(json!({"ok": true}))
            }
            C::New { .. } if self.takes_busy() => {
                fail("stop recording first: takes are still being written".into())
            }
            C::New { template } => {
                match template {
                    None => self.request(Pending::New),
                    Some(name) => {
                        let Some(i) = templates::TEMPLATES
                            .iter()
                            .position(|t| t.name.eq_ignore_ascii_case(&name))
                        else {
                            return fail(format!("no template {name}"));
                        };
                        self.request(Pending::Template(i));
                    }
                }
                Some(json!({"ok": true, "song": self.doc.name()}))
            }
            _ => fail("not handled".into()),
        }
    }

    /// [`remote::Command::OpenSong`].
    fn remote_open_song(
        &mut self,
        path: std::path::PathBuf,
        discard_unsaved: bool,
    ) -> Option<serde_json::Value> {
        let song = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION));
        if !path.is_file() || !song {
            return fail(format!("{} is not a .{EXTENSION} file", path.display()));
        }
        if let Err(e) = open_guard(&self.doc.name(), self.doc.is_dirty(), discard_unsaved) {
            return fail(e);
        }
        if self.takes_busy() {
            return fail("stop recording first: takes are still being written".into());
        }
        self.error = None;
        self.open_path(&path);
        match &self.error {
            Some(e) => fail(e.clone()),
            None => Some(json!({"ok": true, "song": self.doc.name(),
                "file": self.doc.path})),
        }
    }

    /// [`remote::Command::SetSamples`].
    fn remote_set_samples(
        &mut self,
        track: crate::ai::TrackRef,
        device: Option<usize>,
        zones: Vec<crate::ai::ZoneSpec>,
        replace: Option<bool>,
    ) -> Option<serde_json::Value> {
        let mut project = self.doc.project.clone();
        let done = ai::set_samples(
            &mut project,
            self.doc.dir(),
            &track,
            device,
            &zones,
            replace.unwrap_or(true),
        );
        self.add_files(&project, done)
    }

    /// Takes over an edit that brings new audio files; `project` is the song it was made for.
    fn add_files(
        &mut self,
        project: &musiton_project::Project,
        done: Result<ai::SamplesEdit, String>,
    ) -> Option<serde_json::Value> {
        match done {
            Ok(done) => {
                self.doc.project.next_id = self.doc.project.next_id.max(project.next_id);
                for (id, audio) in done.audio {
                    self.assets.insert(id, audio);
                }
                match self.doc.perform(done.edit, false) {
                    Ok(()) => {
                        let mut answer = done.answer;
                        answer["ok"] = json!(true);
                        Some(answer)
                    }
                    Err(e) => fail(e.to_string()),
                }
            }
            Err(e) => fail(e),
        }
    }

    /// [`remote::Command::Render`].
    fn remote_render(
        &mut self,
        reply: &std::sync::mpsc::Sender<serde_json::Value>,
        job: RenderRequest,
    ) -> Option<serde_json::Value> {
        if self.export.task.is_some() {
            // An export is running: wait for it instead of refusing.
            if self.export.queue.len() >= MAX_QUEUED_RENDERS {
                return fail("too many renders are waiting for the running export".into());
            }
            self.export.queue.push_back((job, reply.clone()));
            return None;
        }
        match self.start_remote_render(job, reply) {
            Ok(()) => None,
            Err(e) => fail(e),
        }
    }

    /// [`remote::Command::FreezeTrack`].
    fn remote_freeze(
        &mut self,
        reply: &std::sync::mpsc::Sender<serde_json::Value>,
        track: &crate::ai::TrackRef,
        mode: remote::FreezeMode,
    ) -> Option<serde_json::Value> {
        use remote::FreezeMode as M;
        let started = ai::find_track(&self.doc.project, track).and_then(|track| match mode {
            M::Unfreeze => self.unfreeze_track(track).map(|()| true),
            M::Freeze | M::Bounce => self
                .start_freeze(track, mode == M::Bounce, Some(reply.clone()))
                .map(|()| false),
        });
        match started {
            Ok(true) => Some(json!({"ok": true})),
            Ok(false) => None,
            Err(e) => fail(e),
        }
    }

    /// The clip meant by its id or a bar of `track`.
    fn remote_clip(
        &self,
        track: &crate::ai::TrackRef,
        clip: Option<u64>,
        bar: Option<f64>,
    ) -> Result<(musiton_core::ids::TrackId, musiton_core::ids::ClipId), String> {
        let p = &self.doc.project;
        let t = ai::find_track(p, track)?;
        ai::find_clip(p, t, clip, bar).map(|c| (t, c.id()))
    }

    /// [`remote::Command::SliceClip`].
    fn remote_slice(
        &mut self,
        track: &crate::ai::TrackRef,
        clip: Option<u64>,
        bar: Option<f64>,
        sampler: bool,
    ) -> Option<serde_json::Value> {
        let to = if sampler {
            musiton_ui::SliceTo::Sampler
        } else {
            musiton_ui::SliceTo::DrumRack
        };
        let found = self.remote_clip(track, clip, bar);
        match found.and_then(|(track, clip)| self.slice_clip(track, clip, to)) {
            Ok((track, slices)) => Some(json!({"ok": true, "track": track.0, "slices": slices,
                "first_key": musiton_devices::drum_rack::FIRST_KEY})),
            Err(e) => fail(e),
        }
    }

    /// [`remote::Command::AnalyzeSample`], answered by a thread of its own.
    fn remote_analyze(
        &mut self,
        reply: &std::sync::mpsc::Sender<serde_json::Value>,
        path: std::path::PathBuf,
    ) -> Option<serde_json::Value> {
        let listener = self.samples.listener();
        let reply = reply.clone();
        std::thread::spawn(move || {
            let answer = match listener.hear(&path) {
                Some(a) => {
                    let mut answer = sample_json(&a);
                    answer["ok"] = json!(true);
                    answer
                }
                None => json!({"ok": false,
                    "error": format!("{} cannot be read as audio", path.display())}),
            };
            let _ = reply.send(answer);
        });
        None
    }

    /// [`remote::Command::FindSimilarSamples`], answered by a thread of its own.
    fn remote_find_similar(
        &mut self,
        reply: &std::sync::mpsc::Sender<serde_json::Value>,
        path: std::path::PathBuf,
        folder: Option<std::path::PathBuf>,
        limit: usize,
    ) -> Option<serde_json::Value> {
        let folders = match folder {
            Some(f) if f.is_dir() => vec![f],
            Some(f) => return fail(format!("{} is not a folder", f.display())),
            None => {
                let sounds = Settings::data_dir().map(|d| sound_packs::root(&d));
                let song = self.doc.dir().map(std::path::Path::to_path_buf);
                let places = self.settings.browser_places.iter().cloned();
                sounds
                    .into_iter()
                    .chain(places)
                    .chain(browser::song_sounds(song.as_deref()))
                    .collect()
            }
        };
        let listener = self.samples.listener();
        let reply = reply.clone();
        std::thread::spawn(move || {
            let _ = reply.send(find_similar(&listener, &path, &folders, limit));
        });
        None
    }

    /// [`remote::Command::Save`].
    fn remote_save(
        &mut self,
        path: Option<std::path::PathBuf>,
        overwrite: bool,
    ) -> Option<serde_json::Value> {
        let Some(target) = path
            .map(|p| musiton_project::project_dir_for(&p))
            .or_else(|| self.doc.path.clone())
        else {
            return fail("the song has no file yet: give a path".into());
        };
        // Never over another file than this song's own (`project_dir_for` always
        // gives a `.musiton` file in its own song folder).
        let same = |a: &std::path::Path, b: &std::path::Path| match (
            std::fs::canonicalize(a),
            std::fs::canonicalize(b),
        ) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        };
        let own = self.doc.path.as_deref().is_some_and(|p| same(p, &target));
        if let Err(e) = save_guard(&target, target.exists(), own, overwrite) {
            return fail(e);
        }
        if self.takes_busy() {
            return fail("stop recording first: takes are still being written".into());
        }
        let old_dir = self.doc.dir().map(std::path::Path::to_path_buf);
        let moves = old_dir.is_some() && old_dir.as_deref() != target.parent();
        if let Some(wait) = self.files_on_the_way().filter(|_| moves) {
            return fail(wait.into());
        }
        let saved = self.save_to(&target);
        if let (true, Some(old), Some(new)) = (saved, old_dir, target.parent()) {
            if let Err(e) = crate::document::copy_song_files(&self.doc.project, &old, new) {
                return fail(format!("saved, but audio files could not be copied: {e}"));
            }
        }
        Some(json!({"ok": saved}))
    }

    /// [`remote::Command::Screenshot`].
    fn remote_screenshot(
        &mut self,
        ctx: &egui::Context,
        reply: &std::sync::mpsc::Sender<serde_json::Value>,
        path: std::path::PathBuf,
    ) -> Option<serde_json::Value> {
        let png = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("png"));
        if !png {
            return fail("the screenshot path must end in .png".into());
        }
        let reply = reply.clone();
        ctx.request_screenshot(move |image| {
            let answer = match remote::save_png(&image, &path) {
                Ok(()) => {
                    json!({"ok": true, "width": image.size[0], "height": image.size[1]})
                }
                Err(e) => json!({"ok": false, "error": e.to_string()}),
            };
            let _ = reply.send(answer);
        });
        ctx.request_repaint();
        None
    }

    /// [`remote::Command::Edit`].
    fn remote_edit(&mut self, mut edit: crate::ai::SongEdit) -> Option<serde_json::Value> {
        if let Some(answer) = self.remote_plugin_edit(&edit) {
            return answer.map_or_else(fail, Some);
        }
        if let ai::SongEdit::EditClip(c) = &mut edit {
            let p = &self.doc.project;
            let clip = ai::find_track(p, &c.track).and_then(|t| ai::find_clip(p, t, c.clip, c.bar));
            if let Ok(musiton_project::Clip::Audio(a)) = clip {
                let file = self.assets.original(a.asset);
                c.file = file.map(|f| (f.frames(), f.sample_rate));
            }
        }
        let mut project = self.doc.project.clone();
        match ai::edit_for(&mut project, edit) {
            Ok((edit, out)) => {
                // Ids were taken from the copy; keep the counter in step.
                self.doc.project.next_id = self.doc.project.next_id.max(project.next_id);
                match self.doc.perform(edit, false) {
                    Ok(()) => {
                        // A new sample instrument loads in the background.
                        self.load_missing_sfz();
                        let mut answer = json!({"ok": true});
                        if let (Some(a), Some(o)) = (answer.as_object_mut(), out.as_object()) {
                            a.extend(o.clone());
                        }
                        Some(answer)
                    }
                    Err(e) => fail(e.to_string()),
                }
            }
            Err(e) => fail(e),
        }
    }

    /// The state of a sample instrument's file: `{"file", "state": "loading" | "loaded" |
    /// "failed", "regions", "problem"}`, or `None` for any other device.
    pub(crate) fn sfz_status(&self, d: &musiton_project::DeviceSlot) -> Option<serde_json::Value> {
        let file = d.sfz()?;
        let (state, problem, regions) = if let Some(l) = self.assets.sfz(file) {
            let problem = (l.skipped > 0).then(|| {
                format!(
                    "{} region{} left out: sample file not found or unreadable",
                    l.skipped,
                    if l.skipped == 1 { "" } else { "s" }
                )
            });
            ("loaded", problem, Some(l.regions.len()))
        } else if let Some(e) = self.jobs.sfz_problems.get(file) {
            ("failed", Some(e.clone()), None)
        } else {
            ("loading", None, None)
        };
        Some(json!({"file": file, "state": state, "regions": regions, "problem": problem}))
    }

    /// Starts the next MCP `render` that waited for an export to finish.
    pub(crate) fn start_queued_render(&mut self) {
        while self.export.task.is_none() {
            let Some((job, reply)) = self.export.queue.pop_front() else {
                return;
            };
            if let Err(e) = self.start_remote_render(job, &reply) {
                let _ = reply.send(serde_json::json!({"ok": false, "error": e}));
            }
        }
    }

    /// Starts an offline render for the MCP `render` tool; the answer is sent when it ends.
    fn start_remote_render(
        &mut self,
        req: RenderRequest,
        reply: &std::sync::mpsc::Sender<serde_json::Value>,
    ) -> Result<(), String> {
        use musiton_project::TrackKind;
        let wav = req
            .path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("wav"));
        if !wav || !req.path.is_absolute() {
            return Err("the render path must be an absolute path ending in .wav".into());
        }
        if req.path.exists() && !req.overwrite {
            return Err(format!(
                "{} already exists; pass overwrite: true to replace it",
                req.path.display()
            ));
        }
        if !req.path.parent().is_some_and(std::path::Path::is_dir) {
            return Err("the folder of the render path does not exist".into());
        }
        if self.export.task.is_some() {
            return Err("an export is already running".into());
        }
        let p = &self.doc.project;
        let meter = p.meter();
        let from = req.from_bar.unwrap_or(1.0);
        if !from.is_finite() || from < 1.0 {
            return Err("from_bar starts at 1".into());
        }
        let start = meter.at_bars(from - 1.0);
        let end = match req.to_bar {
            Some(b) if b.is_finite() && b > from => meter.at_bars(b - 1.0),
            Some(_) => return Err("to_bar must be after from_bar".into()),
            None => export::song_end(p),
        };
        if end <= start {
            return Err("from_bar is after the end of the song".into());
        }
        let mut project = p.clone();
        let mut names = Vec::new();
        if !req.tracks.is_empty() {
            let mut ids = Vec::new();
            for r in &req.tracks {
                let id = ai::find_track(p, r)?;
                if p.track(id).is_some_and(|t| t.kind == TrackKind::Folder) {
                    return Err("a folder cannot be rendered alone: name its tracks".into());
                }
                ids.push(id);
            }
            for x in &mut project.tracks {
                x.strip.solo = ids.contains(&x.id);
                // As in stems: solo-safe buses (reverb returns) stay, other tracks do not.
                x.strip.solo_safe &= x.kind == TrackKind::Bus;
            }
            names = ids
                .iter()
                .filter_map(|i| p.track(*i).map(|t| t.name.clone()))
                .collect();
        }
        let job = export::ExportJob {
            range: (start, end),
            tail_secs: req.tail_secs.unwrap_or(2.0).clamp(0.0, 60.0),
            options: musiton_io::export::ExportOptions {
                format: musiton_io::export::ExportFormat::Wav32Float,
                normalize: false,
                dither: false,
            },
            stems: false,
            realtime: false,
            path: req.path.clone(),
        };
        let (keep, plugins) =
            self.plugins
                .set
                .for_export(&project, f64::from(project.sample_rate), export::BLOCK);
        self.export.without = PluginSet::missing(&project, &plugins);
        let old = std::mem::replace(&mut self.export.plugins, keep);
        self.plugins.set.retire(old);
        self.export.task = Some(export::start(
            job,
            project,
            self.assets.clone(),
            plugins,
            self.doc.name(),
        ));
        self.export.remote_render = Some(RemoteRender {
            reply: reply.clone(),
            path: req.path,
            from_bar: from,
            to_bar: req.to_bar,
            tracks: names,
        });
        Ok(())
    }

    /// Everything a remote test wants to know about the app right now.
    pub(crate) fn remote_state(&self, ctx: &egui::Context) -> serde_json::Value {
        let level = |id: Option<musiton_core::ids::TrackId>| {
            self.graph.info.meters.get(&id).map(|m| {
                let [l, r] = m.rms();
                let db = |v: f32| (20.0 * v.max(1e-6).log10() * 10.0).round() / 10.0;
                [db(l), db(r)]
            })
        };
        let tracks: Vec<_> = self
            .doc
            .project
            .tracks
            .iter()
            .map(|t| {
                let devices: Vec<_> = t
                    .devices
                    .iter()
                    .map(|d| {
                        let name = match &d.kind {
                            musiton_project::DeviceKind::Builtin { type_id, .. } => type_id.clone(),
                            musiton_project::DeviceKind::Plugin { name, format, .. } => {
                                format!("{name} ({format})")
                            }
                        };
                        let problem = self.plugins.set.problem(d.id);
                        json!({"id": d.id.0, "name": name, "bypass": d.bypass, "problem": problem,
                            "paths": crate::ai_paths::paths_json(d),
                            "in_path": crate::ai_paths::in_path_json(t, d),
                            "sidechain": ai::sidechain_json(&self.doc.project, d),
                            "sfz": self.sfz_status(d),
                            "samples": ai::samples_json(&self.doc.project, d)})
                    })
                    .collect();
                json!({
                    "id": t.id.0,
                    "name": t.name,
                    "kind": format!("{:?}", t.kind),
                    "clips": t.clips.len(),
                    "gain_db": t.strip.gain_db,
                    "mute": t.strip.mute,
                    "solo": t.strip.solo,
                    "output": ai::output_json(&self.doc.project, t),
                    "sends": ai::sends_json(&self.doc.project, t),
                    "midi_effects": ai::midi_effects_json(t),
                    "devices": devices,
                    "level_db": level(Some(t.id)),
                })
            })
            .collect();
        let (playhead, playing) = self.playhead();
        let audio = self.output.as_ref().map(|(_, e)| {
            let shared = e.shared();
            json!({
                "sample_rate": e.sample_rate(),
                "cpu": (shared.cpu_load() * 100.0).round(),
                "dropouts": shared.xruns(),
            })
        });
        let screen = ctx.content_rect();
        let ppp = ctx.pixels_per_point();
        json!({
            "ok": true,
            "song": self.doc.name(),
            "file": self.doc.path,
            "unsaved": self.doc.is_dirty(),
            "playing": playing,
            "position_beats": playhead.map(|t| t / musiton_core::PPQ as f64),
            "tempo_bpm": self.doc.project.tempo.bpm_at(0.0),
            "tracks": tracks,
            "master_level_db": level(None),
            "audio": audio,
            "audio_error": self.audio_io.error,
            "status": self.status.as_ref().map(|(s, _)| s.clone()),
            "error": self.error,
            "dialog_open": self.pending.is_some(),
            "window_px": [screen.width() * ppp, screen.height() * ppp],
            "pixels_per_point": ppp,
        })
    }
}

/// Saving to `target`: refused over another existing file unless `overwrite`.
fn save_guard(
    target: &std::path::Path,
    exists: bool,
    own_file: bool,
    overwrite: bool,
) -> Result<(), String> {
    if exists && !own_file && !overwrite {
        return Err(format!(
            "{} already exists; pass overwrite: true to replace it",
            target.display()
        ));
    }
    Ok(())
}

/// Opening another song: refused while `song` has unsaved changes unless `discard`.
fn open_guard(song: &str, dirty: bool, discard: bool) -> Result<(), String> {
    if dirty && !discard {
        return Err(format!(
            "the open song \"{song}\" has unsaved changes: save it first, or pass              discard_unsaved: true to throw them away"
        ));
    }
    Ok(())
}

/// Renders that may wait for the running export.
const MAX_QUEUED_RENDERS: usize = 8;

/// The arguments of the MCP `render` tool.
pub(crate) struct RenderRequest {
    path: std::path::PathBuf,
    from_bar: Option<f64>,
    to_bar: Option<f64>,
    tracks: Vec<ai::TrackRef>,
    tail_secs: Option<f32>,
    overwrite: bool,
}

/// An MCP `render` that is running: where its answer goes.
pub(crate) struct RemoteRender {
    /// Where the answer goes.
    pub reply: std::sync::mpsc::Sender<serde_json::Value>,
    path: std::path::PathBuf,
    from_bar: f64,
    to_bar: Option<f64>,
    tracks: Vec<String>,
}

impl RemoteRender {
    /// The answer for the finished export: file, length and levels, with a warning when
    /// the mix is silent or louder than 0 dBFS (a 16 / 24-bit copy would clip), or is
    /// `without` plugins that could not be loaded.
    pub(crate) fn answer(
        &self,
        result: &Result<export::ExportDone, String>,
        without: &[String],
    ) -> serde_json::Value {
        let done = match result {
            Ok(d) => d,
            Err(e) => return json!({"ok": false, "error": e}),
        };
        let l = done.loudness;
        let peak = done.peak_db.filter(|p| p.is_finite());
        let clipped = peak.is_some_and(|p| p > 0.0);
        let mut warnings = Vec::new();
        if peak.is_none() {
            warnings.push("the render is silent".to_owned());
        }
        if !without.is_empty() {
            warnings.push(format!(
                "plugins that could not be loaded: {}",
                without.join(", ")
            ));
        }
        if clipped {
            warnings.push(format!(
                "the peak is {:+.1} dBFS: above 0 dB; the 32-bit float file keeps it, but \
                 16 / 24-bit exports and most players would clip. Lower the track volumes",
                peak.unwrap_or(0.0)
            ));
        }
        let round = |v: f64| (v * 10.0).round() / 10.0;
        json!({
            "ok": true,
            "file": self.path,
            "format": "WAV 32-bit float",
            "seconds": (done.seconds * 100.0).round() / 100.0,
            "from_bar": self.from_bar,
            "to_bar": self.to_bar,
            "tracks": if self.tracks.is_empty() { json!("all") } else { json!(self.tracks) },
            "peak_db": peak.map(round),
            "rms_db": done.rms_db.filter(|v| v.is_finite()).map(round),
            "lufs": l.and_then(|l| l.integrated).map(round),
            "true_peak_db": l.map(|l| l.true_peak).filter(|v| v.is_finite()).map(round),
            "clipped": clipped,
            "warning": if warnings.is_empty() { json!(null) } else { json!(warnings.join("; ")) },
        })
    }
}

/// The control port for automated tests and AI control, and the input it feeds in.
#[derive(Default)]
pub(crate) struct RemoteState {
    /// Control port for automated tests (`--remote-control`).
    pub(crate) server: Option<crate::remote::Server>,
    /// The control port for AI control could not open (not retried).
    pub(crate) failed: bool,
    /// Input from remote commands, fed into the window frame by frame.
    pub(crate) injector: crate::remote::Injector,
}

/// How long a search for similar samples listens to files it does not know yet.
const SEARCH_TIME: std::time::Duration = std::time::Duration::from_secs(60);

/// Tempo, key and note of a sample for the assistant.
fn sample_json(a: &musiton_dsp::analysis::Analysis) -> serde_json::Value {
    use musiton_app::sample_index::key_text;
    use musiton_dsp::analysis::Source;
    let source = |s: Source| match s {
        Source::Heard => "heard",
        Source::Name => "name",
    };
    let mut out = json!({"is_loop": a.is_loop});
    if let Some((bpm, s)) = a.tempo {
        out["tempo"] = json!(bpm);
        out["tempo_source"] = json!(source(s));
    }
    if let Some((key, s)) = a.key {
        out["key"] = json!(key_text(key));
        out["key_source"] = json!(source(s));
    }
    if let Some(n) = a.note {
        out["note"] = json!(musiton_project::key_name(n.key));
        out["note_key"] = json!(n.key);
        out["cents"] = json!(n.cents.round());
    }
    out
}

/// The files in `folders` most like `path`.
fn find_similar(
    listener: &musiton_app::sample_index::Listener,
    path: &std::path::Path,
    folders: &[std::path::PathBuf],
    limit: usize,
) -> serde_json::Value {
    use musiton_app::sample_index::{audio_files, rank};
    let Some(to) = listener.hear(path) else {
        return json!({"ok": false,
            "error": format!("{} cannot be read as audio", path.display())});
    };
    let (files, all) = audio_files(folders, browser::SEARCH_LIMIT);
    let start = std::time::Instant::now();
    let mut heard = Vec::new();
    let mut compared = 0;
    for f in &files {
        if start.elapsed() > SEARCH_TIME || listener.recording() {
            break;
        }
        compared += 1;
        if let Some(a) = listener.hear(f).filter(|_| f != path) {
            heard.push((f, a));
        }
    }
    let near = rank(&to, heard.iter().map(|(f, a)| (*f, &**a)), limit);
    let results: Vec<_> = near
        .iter()
        .map(|(f, distance)| {
            let known = heard.iter().find(|(h, _)| *h == f);
            let mut one = known.map_or(json!({}), |(_, a)| sample_json(a));
            one["path"] = json!(f.display().to_string());
            one["distance"] = json!((distance * 100.0).round() / 100.0);
            one
        })
        .collect();
    json!({"ok": true, "similar": results, "compared": compared, "files": files.len(),
        "complete": all && compared == files.len()})
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn open_song_and_save_refuse_by_default() {
        assert!(open_guard("Demo", false, false).is_ok());
        let e = open_guard("Demo", true, false).unwrap_err();
        assert!(
            e.contains("unsaved") && e.contains("discard_unsaved"),
            "{e}"
        );
        assert!(open_guard("Demo", true, true).is_ok());

        let t = Path::new("a/b.musiton");
        let e = save_guard(t, true, false, false).unwrap_err();
        assert!(e.contains("overwrite: true"), "{e}");
        assert!(save_guard(t, true, false, true).is_ok());
        assert!(save_guard(t, true, true, false).is_ok(), "own file");
        assert!(save_guard(t, false, false, false).is_ok(), "new file");
    }

    #[test]
    fn a_render_answer_reports_levels_and_clipping() {
        let render = |tracks: Vec<String>| RemoteRender {
            reply: std::sync::mpsc::channel().0,
            path: "x.wav".into(),
            from_bar: 1.0,
            to_bar: None,
            tracks,
        };
        let done = |peak: f64| export::ExportDone {
            files: vec!["x.wav".into()],
            loudness: Some(musiton_dsp::loudness::Loudness {
                integrated: Some(-14.04),
                true_peak: peak + 0.2,
            }),
            peak_db: Some(peak),
            rms_db: Some(-18.26),
            seconds: 8.0,
        };
        let a = render(vec!["Kick".into()]).answer(&Ok(done(-3.0)), &[]);
        assert_eq!(a["ok"], true);
        assert_eq!(a["peak_db"], -3.0);
        assert_eq!(a["rms_db"], -18.3);
        assert_eq!(a["lufs"], -14.0);
        assert_eq!(a["clipped"], false);
        assert!(a["warning"].is_null());
        assert_eq!(a["tracks"][0], "Kick");
        let a = render(Vec::new()).answer(&Ok(done(2.5)), &[]);
        assert_eq!(a["clipped"], true);
        assert!(a["warning"].as_str().unwrap().contains("+2.5 dBFS"));
        assert_eq!(a["tracks"], "all");
        let silent = export::ExportDone {
            peak_db: Some(f64::NEG_INFINITY),
            ..done(0.0)
        };
        let a = render(Vec::new()).answer(&Ok(silent), &[]);
        assert!(a["peak_db"].is_null());
        assert!(a["warning"].as_str().unwrap().contains("silent"));
        let a = render(Vec::new()).answer(&Ok(done(-3.0)), &["Serum".to_owned()]);
        assert!(a["warning"].as_str().unwrap().contains("Serum"));
        let a = render(Vec::new()).answer(&Err("Export cancelled.".into()), &[]);
        assert_eq!(a["ok"], false);
    }

    #[test]
    fn the_assistant_gets_the_nearest_samples_first() {
        let dir = std::env::temp_dir().join(format!("musiton-similar-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for hz in [110.0_f32, 116.0, 1_500.0] {
            let wave = (0..24_000)
                .map(|i| (std::f32::consts::TAU * hz * i as f32 / 48_000.0).sin() * 0.5)
                .collect();
            let audio = musiton_core::audio::AudioData {
                sample_rate: 48_000,
                channels: vec![wave],
            };
            musiton_io::file::write_wav(&audio, &dir.join(format!("{hz}.wav"))).unwrap();
        }
        let index = SampleIndex::new(None);
        let folders = [dir.clone()];
        let a = find_similar(&index.listener(), &dir.join("110.wav"), &folders, 5);
        assert_eq!((&a["ok"], &a["complete"]), (&json!(true), &json!(true)));
        let similar = a["similar"].as_array().unwrap();
        assert_eq!(similar.len(), 2);
        assert!(similar[0]["path"].as_str().unwrap().ends_with("116.wav"));
        assert_eq!(similar[0]["note"], "A#2");
        let a = find_similar(&index.listener(), &dir.join("no.wav"), &folders, 5);
        assert_eq!(a["ok"], false);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
