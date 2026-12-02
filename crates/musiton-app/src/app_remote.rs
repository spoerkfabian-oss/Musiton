//! The remote-control port: commands and the state report.

use super::*;

impl App {
    /// Answers the commands that came in over the control port.
    pub(crate) fn serve_remote(&mut self, ctx: &egui::Context) {
        if self.remote.is_none() && self.settings.ui.ai_control && !self.remote_failed {
            match remote::Server::start(ctx.clone()) {
                Ok(server) => self.remote = Some(server),
                Err(e) => {
                    self.remote_failed = true;
                    self.notices
                        .error(format!("AI control could not open its port: {e}"));
                }
            }
        }
        let requests = match &self.remote {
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
            if self.injector.queue(&req.command, ppp, &req.reply) {
                continue;
            }
            if let Some(answer) = self.remote_command(ctx, req.command, &req.reply) {
                let _ = req.reply.send(answer);
            }
        }
        if self.injector.busy() {
            ctx.request_repaint();
        }
        // Commands take effect in `ui` (playback, sound graph, fed input), which eframe
        // skips while the window is minimized or hidden: ask for that pass anyway.
        if handled || self.injector.busy() {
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
        use serde_json::json;
        let fail = |e: String| Some(json!({"ok": false, "error": e}));
        match command {
            C::State => Some(self.remote_state(ctx)),
            C::Open { path } => {
                self.error = None;
                self.open_path(&path);
                match &self.error {
                    Some(e) => fail(e.clone()),
                    None => Some(json!({"ok": true, "song": self.doc.name()})),
                }
            }
            C::Demo => {
                self.error = None;
                self.open_demo();
                match &self.error {
                    Some(e) => fail(e.clone()),
                    None => Some(json!({"ok": true})),
                }
            }
            C::Save { path } => {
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
                if target.exists() && !self.doc.path.as_deref().is_some_and(|p| same(p, &target)) {
                    return fail(format!("{} already exists", target.display()));
                }
                let recording = self
                    .output
                    .as_ref()
                    .is_some_and(|(_, e)| e.shared().recording());
                if recording || self.retry.is_some() || !self.writers.iter().all(|w| w.settled()) {
                    return fail("stop recording first: takes are still being written".into());
                }
                let old_dir = self.doc.dir().map(std::path::Path::to_path_buf);
                let saved = self.save_to(&target);
                if let (true, Some(old), Some(new)) = (saved, old_dir, target.parent()) {
                    if let Err(e) = crate::document::copy_song_files(&self.doc.project, &old, new) {
                        return fail(format!("saved, but audio files could not be copied: {e}"));
                    }
                }
                Some(json!({"ok": saved}))
            }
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
            C::Screenshot { path } => {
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
                                })
                            })
                            .collect();
                        let devices: Vec<_> = t
                            .devices
                            .iter()
                            .enumerate()
                            .map(|(i, d)| {
                                json!({"index": i, "type": d.type_id(),
                                    "sidechain": ai::sidechain_json(p, d)})
                            })
                            .collect();
                        json!({"id": t.id.0, "name": t.name, "kind": format!("{:?}", t.kind),
                            "output": ai::output_json(p, t), "sends": ai::sends_json(p, t),
                            "devices": devices, "clips": clips})
                    })
                    .collect();
                Some(json!({"ok": true, "text": print_song::describe(p), "tracks": tracks}))
            }
            C::Catalog => Some(json!({"ok": true, "catalog": ai::catalog()})),
            C::Edit { edit } => {
                let mut project = self.doc.project.clone();
                match ai::edit_for(&mut project, edit) {
                    Ok((edit, out)) => {
                        // Ids were taken from the copy; keep the counter in step.
                        self.doc.project.next_id = self.doc.project.next_id.max(project.next_id);
                        match self.doc.perform(edit, false) {
                            Ok(()) => {
                                let mut answer = json!({"ok": true});
                                if let (Some(a), Some(o)) =
                                    (answer.as_object_mut(), out.as_object())
                                {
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
            C::Undo => {
                self.undo();
                Some(json!({"ok": true}))
            }
            C::Redo => {
                self.redo();
                Some(json!({"ok": true}))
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

    /// Everything a remote test wants to know about the app right now.
    pub(crate) fn remote_state(&self, ctx: &egui::Context) -> serde_json::Value {
        use serde_json::json;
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
                        let problem = self.plugin_set.view(d.id).and_then(|v| v.error);
                        json!({"id": d.id.0, "name": name, "bypass": d.bypass, "problem": problem,
                            "sidechain": ai::sidechain_json(&self.doc.project, d)})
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
            "audio_error": self.audio_error,
            "status": self.status.as_ref().map(|(s, _)| s.clone()),
            "error": self.error,
            "dialog_open": self.pending.is_some(),
            "window_px": [screen.width() * ppp, screen.height() * ppp],
            "pixels_per_point": ppp,
        })
    }
}
