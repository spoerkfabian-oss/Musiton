//! Plugin parameters, sandboxing and editor windows.

use super::*;

impl App {
    /// Moves a plugin parameter from the device panel: the plugin's controller and the
    /// engine both get the value.
    pub(crate) fn set_plugin_param(
        &mut self,
        device: musiton_core::ids::DeviceId,
        param: u32,
        value: f64,
    ) {
        if self.device_is_frozen(device) {
            return;
        }
        self.plugins.set.set_param(device, param, value);
        self.doc.settings_changed();
        self.plugins.dirty = true;
        self.record_plugin_move(device, param, value);
        let project = &self.doc.project;
        let Some(track) = project
            .tracks
            .iter()
            .find(|t| t.devices.iter().any(|d| d.id == device))
        else {
            return;
        };
        let target = musiton_project::ParamTarget::Device {
            device,
            param: u64::from(param),
        };
        if let (Some((node, id, _, _)), Some((_, e))) = (
            self.graph.info.resolve(project, track.id, target),
            &mut self.output,
        ) {
            e.send(musiton_engine::EngineCommand::SetParam {
                node,
                id,
                val: value as f32,
            });
        }
    }

    /// While playing, a plugin parameter move goes into its automation lane if that lane
    /// records (Write, Touch or Latch); otherwise it is kept for "Capture automation".
    pub(crate) fn record_plugin_move(
        &mut self,
        device: musiton_core::ids::DeviceId,
        param: u32,
        value: f64,
    ) {
        let Some((_, engine)) = &self.output else {
            return;
        };
        if !engine.shared().playing() {
            return;
        }
        let p = &self.doc.project;
        let Some(track) = p
            .tracks
            .iter()
            .find(|t| t.devices.iter().any(|d| d.id == device))
            .map(|t| t.id)
        else {
            return;
        };
        let target = musiton_project::ParamTarget::Device {
            device,
            param: u64::from(param),
        };
        let sr = f64::from(engine.sample_rate());
        let tick = musiton_core::Tick(
            p.tempo
                .sample_to_tick(engine.shared().playhead() as f64, sr)
                .round() as i64,
        );
        if auto_record::AutoRecorder::recording_mode(p, track, target).is_none() {
            self.capture.touch(track, target, value as f32, tick);
            return;
        }
        self.auto_rec
            .touch(&self.doc.project, track, target, value as f32, tick);
        self.sync_automation();
    }

    /// Switches the sandbox of a plugin device (one undo step; the plugin reloads with
    /// its current settings).
    pub(crate) fn set_plugin_sandbox(&mut self, device: musiton_core::ids::DeviceId, on: bool) {
        let Some(track) = self
            .doc
            .project
            .tracks
            .iter()
            .find(|t| t.devices.iter().any(|d| d.id == device))
        else {
            return;
        };
        let mut devices = track.devices.clone();
        for d in &mut devices {
            if let musiton_project::DeviceKind::Plugin { sandbox, .. } = &mut d.kind {
                if d.id == device {
                    *sandbox = on;
                }
            }
        }
        let edit = musiton_project::Edit::SetDevices {
            track: track.id,
            devices,
        };
        if let Err(e) = self.doc.perform(edit, false) {
            self.set_status(format!("Could not change the sandbox: {e}"));
        }
    }

    /// Opens the editor window of a plugin device.
    pub(crate) fn open_plugin_editor(&mut self, device: musiton_core::ids::DeviceId) {
        if self.device_is_frozen(device) {
            return;
        }
        let p = &self.doc.project;
        let title = p
            .tracks
            .iter()
            .find_map(|t| {
                let d = t.devices.iter().find(|d| d.id == device)?;
                match &d.kind {
                    musiton_project::DeviceKind::Plugin { name, .. } => {
                        Some(format!("{name} – {}", t.name))
                    }
                    musiton_project::DeviceKind::Builtin { .. } => None,
                }
            })
            .unwrap_or_else(|| "Plugin".to_owned());
        if let Err(e) = self.plugins.set.open_editor(device, &title) {
            self.set_status(format!("The plugin editor could not be opened: {e}"));
        }
    }
}

/// Installed plugins and the open song's plugin instances.
pub(crate) struct PluginState {
    /// Installed plugins and their scanner.
    pub(crate) installed: crate::plugins::Plugins,
    /// Plugin instances of the open song.
    pub(crate) set: crate::plugin_set::PluginSet,
    /// A plugin's settings changed since the last autosave (they are not in the song).
    pub(crate) dirty: bool,
    /// When plugin settings were last autosaved on their own.
    pub(crate) autosaved: std::time::Instant,
}

impl PluginState {
    /// No instances yet; the installed list is cached in `cache`.
    pub(crate) fn new(cache: Option<std::path::PathBuf>) -> Self {
        Self {
            installed: crate::plugins::Plugins::new(cache),
            set: crate::plugin_set::PluginSet::default(),
            dirty: false,
            autosaved: std::time::Instant::now(),
        }
    }
}
