//! Song export state of the app: the running export and MCP renders waiting for it.

use super::*;
use crate::plugin_set::PluginSet;

impl App {
    /// Collects the result of a finished export (also while the window is minimized, so an
    /// MCP `render` is answered at once) and starts the next queued MCP `render`.
    pub(crate) fn finish_export(&mut self, ctx: &egui::Context) {
        if let Some(task) = &self.export.task {
            ctx.request_repaint_after(Duration::from_millis(50));
            if self.export.remote_render.is_some() {
                // `ui` is skipped while hidden; keep the passes coming until it is done.
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
            }
            if let Some(result) = task.result() {
                self.export.task = None;
                if let Some(render) = self.export.remote_render.take() {
                    let without = &self.export.without;
                    let _ = render.reply.send(render.answer(&result, without));
                }
                let done = std::mem::take(&mut self.export.plugins);
                self.plugins.set.retire(done);
                match result {
                    Ok(export::ExportDone {
                        files, loudness, ..
                    }) => {
                        let first = files.first().cloned();
                        let name = first
                            .as_deref()
                            .and_then(Path::file_name)
                            .map_or(String::new(), |n| n.to_string_lossy().into_owned());
                        let more = if files.len() > 1 { " and more" } else { "" };
                        let level = loudness.map_or(String::new(), |l| {
                            let lufs = l
                                .integrated
                                .map_or("silent".to_owned(), |v| format!("{v:.1} LUFS"));
                            let warn = if l.true_peak > -1.0 {
                                " (peaks above −1 dBTP can distort on streaming sites)"
                            } else {
                                ""
                            };
                            format!("\nLoudness {lufs}, true peak {:.1} dBTP{warn}", l.true_peak)
                        });
                        self.win.notices.info(
                            format!("Exported {name}{more}{level}"),
                            first.map(|f| {
                                ("Show in folder", notices::NoticeAction::ShowInFolder(f))
                            }),
                        );
                        let without = std::mem::take(&mut self.export.without);
                        if !without.is_empty() {
                            self.win.notices.error(format!(
                                "These plugins are not in the export, because they could not \
                                 be loaded: {}",
                                without.join(", ")
                            ));
                        }
                        if self.settings.ui.export_sound {
                            self.play_chime();
                        }
                    }
                    Err(e) => self.win.notices.error(e),
                }
            }
        }
        self.start_queued_render();
    }

    /// Export window, start of an export, and its progress.
    pub(crate) fn export_ui(&mut self, ctx: &egui::Context) {
        let p = &self.doc.project;
        let selection: Vec<(musiton_core::Tick, musiton_core::Tick)> = p
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .filter(|c| self.arrange.selected_clips.contains(&c.id()))
            .map(|c| (c.start(), c.end()))
            .collect();
        let has_loop = p.loop_range.is_some();
        if self
            .win
            .export_dialog
            .show(ctx, !selection.is_empty(), has_loop)
        {
            let range = match self.win.export_dialog.range {
                export::ExportRange::Song => (musiton_core::Tick(0), export::song_end(p)),
                export::ExportRange::Loop => p
                    .loop_range
                    .unwrap_or((musiton_core::Tick(0), export::song_end(p))),
                export::ExportRange::Selection => (
                    selection.iter().map(|s| s.0).min().unwrap_or_default(),
                    selection.iter().map(|s| s.1).max().unwrap_or_default(),
                ),
            };
            let options = self.win.export_dialog.options();
            let name = self.doc.name();
            let path = if self.win.export_dialog.stems {
                rfd::FileDialog::new()
                    .set_title("Folder for the stems")
                    .pick_folder()
            } else {
                rfd::FileDialog::new()
                    .set_title("Export audio")
                    .add_filter(options.format.extension(), &[options.format.extension()])
                    .set_file_name(format!("{name}.{}", options.format.extension()))
                    .save_file()
            };
            if let Some(path) = path {
                self.settings.export = self.win.export_dialog.choices();
                self.save_settings();
                let job = export::ExportJob {
                    range,
                    tail_secs: self.win.export_dialog.tail,
                    options,
                    stems: self.win.export_dialog.stems,
                    realtime: self.win.export_dialog.realtime,
                    path,
                };
                let assets = self.assets.clone();
                // The export gets its own plugin instances at the song's rate.
                let (keep, plugins) = self.plugins.set.for_export(
                    &self.doc.project,
                    f64::from(self.doc.project.sample_rate),
                    export::BLOCK,
                );
                self.export.without = PluginSet::missing(&self.doc.project, &plugins);
                let old = std::mem::replace(&mut self.export.plugins, keep);
                self.plugins.set.retire(old);
                self.export.task = Some(export::start(
                    job,
                    self.doc.project.clone(),
                    assets,
                    plugins,
                    name,
                ));
            }
        }
        let Some(task) = &self.export.task else {
            return;
        };
        ctx.request_repaint_after(Duration::from_millis(50));
        let progress = task.progress.load(std::sync::atomic::Ordering::Relaxed) as f32 / 1000.0;
        let mut cancel = false;
        egui::Modal::new(egui::Id::unique("export_progress")).show(ctx, |ui| {
            ui.heading("Exporting…");
            ui.add(
                egui::ProgressBar::new(progress)
                    .corner_radius(0.0)
                    .show_percentage()
                    .desired_width(300.0),
            );
            cancel = ui.button("Cancel").clicked();
        });
        if cancel {
            task.cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// The running export and MCP renders waiting for it.
#[derive(Default)]
pub(crate) struct Exports {
    pub(crate) task: Option<crate::export::ExportTask>,
    /// Plugin instances used by a running export.
    pub(crate) plugins: Vec<musiton_plugin_host::Plugin>,
    /// Names of plugins that could not be loaded for the running export.
    pub(crate) without: Vec<String>,
    /// The MCP `render` that `task` is running for: who gets the answer.
    pub(crate) remote_render: Option<crate::app_remote::RemoteRender>,
    /// MCP `render`s waiting for the running export to end.
    pub(crate) queue: std::collections::VecDeque<(
        crate::app_remote::RenderRequest,
        std::sync::mpsc::Sender<serde_json::Value>,
    )>,
}
