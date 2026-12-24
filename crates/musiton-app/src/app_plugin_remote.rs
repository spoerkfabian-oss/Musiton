//! Plugins for the assistant (MCP): installed plugins as instruments with Musiton's presets,
//! and their parameters by name or id. Plugins are loaded by the app, so these edits cannot
//! be made from the song alone as in `ai.rs`.

use musiton_core::ids::DeviceId;
use musiton_devices::plugin_presets::{plugin_presets, PluginPreset};
use musiton_plugin_host::{PluginInfo, PluginParam};
use musiton_project::{DeviceKind, DeviceSlot, Edit, ParamTarget, TrackKind};
use serde_json::{json, Value};

use super::*;
use crate::ai::{SongEdit, TrackRef};

impl App {
    /// The installed plugins for `get_catalog`.
    pub(crate) fn plugin_catalog(&self) -> Value {
        let plugins = &self.plugins.installed.cache.plugins;
        let list = plugins.iter().map(|p| {
            let presets: Vec<Value> = plugin_presets(&p.id)
                .iter()
                .map(|x| json!({"name": x.name, "about": x.about, "genres": x.genres}))
                .collect();
            json!({"plugin": p.name, "format": p.format.name(), "id": p.id,
                "vendor": p.vendor, "instrument": p.instrument, "presets": presets})
        });
        list.collect()
    }

    /// The device at `index` on `track`, if it is a plugin.
    pub(crate) fn plugin_at(&self, track: &TrackRef, index: usize) -> Option<DeviceId> {
        ai::find_device(&self.doc.project, track, index, false)
            .filter(|d| d.is_plugin())
            .map(|d| d.id)
    }

    /// Every parameter of the plugin at `index` on `track`, for `get_params`.
    pub(crate) fn plugin_params_json(
        &self,
        track: &TrackRef,
        index: usize,
    ) -> Result<Value, String> {
        let d = ai::find_device(&self.doc.project, track, index, false).ok_or("no device")?;
        let plugin = self.plugins.set.loaded(d.id)?;
        let params: Vec<Value> = plugin
            .params()
            .iter()
            .map(|p| {
                let value = plugin.param_value(p.id);
                json!({"name": p.name, "id": p.id, "value": value,
                    "text": plugin.param_text(p.id, value), "default": p.default,
                    "steps": p.steps, "unit": p.unit, "automatable": p.automatable})
            })
            .collect();
        Ok(
            json!({"ok": true, "track": ai::find_track(&self.doc.project, track)?.0,
            "device": index, "type": d.type_id(), "plugin": true, "params": params}),
        )
    }

    /// Carries out `edit` if it is about a plugin; `None` leaves it to `ai::edit_for`.
    pub(crate) fn remote_plugin_edit(&mut self, edit: &SongEdit) -> Option<Result<Value, String>> {
        match edit {
            SongEdit::SetInstrument {
                track,
                plugin: Some(plugin),
                instrument,
                preset,
                sfz,
                ..
            } => Some(if instrument.is_some() || sfz.is_some() {
                Err("give a plugin, an instrument or an sfz path, not several".into())
            } else {
                self.set_plugin_instrument(track, plugin, preset.as_deref())
            }),
            SongEdit::SetParam {
                track,
                device,
                param,
                value,
                midi: false,
            } => {
                let id = self.plugin_at(track, *device)?;
                Some(self.set_plugin_param_by_name(id, param, value))
            }
            SongEdit::SetAutomation {
                track,
                device: Some(device),
                param,
                points,
                midi: false,
            } => {
                let id = self.plugin_at(track, *device)?;
                Some(self.set_plugin_automation(track, id, param, points))
            }
            _ => None,
        }
    }

    fn set_plugin_instrument(
        &mut self,
        track: &TrackRef,
        plugin: &str,
        preset: Option<&str>,
    ) -> Result<Value, String> {
        let installed = &self.plugins.installed.cache.plugins;
        let info = find_instrument(installed, plugin)?.clone();
        let preset = preset.map(|name| find_preset(&info, name)).transpose()?;
        let id = ai::find_track(&self.doc.project, track)?;
        let t = self.doc.project.track(id).ok_or("no track")?;
        if t.kind != TrackKind::Instrument {
            return Err(format!("{} is not an instrument track", t.name));
        }
        let mut devices = t.devices.clone();
        let device = DeviceId(self.doc.project.alloc_id());
        let slot = DeviceSlot {
            id: device,
            bypass: false,
            kind: plugin_kind(&info),
            sidechain: None,
        };
        match devices.first_mut() {
            Some(first) => *first = slot,
            None => devices.push(slot),
        }
        let edit = Edit::SetDevices { track: id, devices };
        self.doc.perform(edit, false).map_err(|e| e.to_string())?;
        if let Some(p) = preset {
            self.plugins.set.start_with(device, p);
        }
        Ok(json!({"ok": true, "plugin": info.name, "format": info.format.name()}))
    }

    fn set_plugin_param_by_name(
        &mut self,
        device: DeviceId,
        param: &str,
        value: &Value,
    ) -> Result<Value, String> {
        let plugin = self.plugins.set.loaded(device)?;
        let p = find_param(plugin.params(), param)?;
        let (id, v) = (p.id, plugin_value(plugin, p, value)?);
        let text = plugin.param_text(id, v);
        if self.device_is_frozen(device) {
            return Err(musiton_project::EditError::Frozen.to_string());
        }
        self.set_plugin_param(device, id, v);
        Ok(json!({"ok": true, "value": v, "text": text}))
    }

    fn set_plugin_automation(
        &mut self,
        track: &TrackRef,
        device: DeviceId,
        param: &str,
        points: &[ai::AutoSpec],
    ) -> Result<Value, String> {
        let plugin = self.plugins.set.loaded(device)?;
        let p = find_param(plugin.params(), param)?;
        if !p.automatable {
            return Err(format!("{} cannot be automated", p.name));
        }
        let target = ParamTarget::Device {
            device,
            param: u64::from(p.id),
        };
        let project = &self.doc.project;
        let id = ai::find_track(project, track)?;
        let value = |v: &Value| plugin_value(plugin, p, v).map(|v| v as f32);
        let (edit, mut answer) = ai::lane_edit(project, id, target, points, &value)?;
        self.doc.perform(edit, false).map_err(|e| e.to_string())?;
        answer["ok"] = json!(true);
        Ok(answer)
    }
}

/// The device for plugin `p`.
pub(crate) fn plugin_kind(p: &PluginInfo) -> DeviceKind {
    DeviceKind::Plugin {
        format: p.format.name().to_owned(),
        path: p.path.display().to_string(),
        plugin_id: p.id.clone(),
        name: p.name.clone(),
        instrument: p.instrument,
        sandbox: false,
    }
}

/// The installed instrument called `wanted`: its name, "name (CLAP)" or its id. When it is
/// there in both formats, the CLAP one.
fn find_instrument<'a>(
    installed: &'a [PluginInfo],
    wanted: &str,
) -> Result<&'a PluginInfo, String> {
    let instruments = || installed.iter().filter(|p| p.instrument);
    let is = |p: &PluginInfo| {
        let full = format!("{} ({})", p.name, p.format.name());
        [&p.name, &full, &p.id]
            .iter()
            .any(|n| n.eq_ignore_ascii_case(wanted))
    };
    instruments()
        .filter(|p| is(p))
        .min_by_key(|p| p.format != musiton_plugin_host::PluginFormat::Clap)
        .ok_or_else(|| {
            let mut names: Vec<&str> = instruments().map(|p| p.name.as_str()).collect();
            names.sort_unstable();
            names.dedup();
            match names.is_empty() {
                true => "no instrument plugin is installed (Options → Plugin downloads)".into(),
                false => format!("no plugin {wanted}; installed are {}", names.join(", ")),
            }
        })
}

/// Musiton's preset `name` for plugin `p`.
fn find_preset(p: &PluginInfo, name: &str) -> Result<&'static PluginPreset, String> {
    let presets = plugin_presets(&p.id);
    presets
        .iter()
        .find(|x| x.name.eq_ignore_ascii_case(name))
        .ok_or_else(|| {
            let names: Vec<&str> = presets.iter().map(|x| x.name).collect();
            match names.is_empty() {
                true => format!("Musiton has no presets for {}", p.name),
                false => format!("no preset {name}; there are {}", names.join(", ")),
            }
        })
}

/// The parameter called `wanted`, or with that id.
fn find_param<'a>(params: &'a [PluginParam], wanted: &str) -> Result<&'a PluginParam, String> {
    let named: Vec<&PluginParam> = params
        .iter()
        .filter(|p| p.name.eq_ignore_ascii_case(wanted))
        .collect();
    match named[..] {
        [one] => Ok(one),
        [] => wanted
            .parse()
            .ok()
            .and_then(|id: u32| params.iter().find(|p| p.id == id))
            .ok_or_else(|| format!("no parameter {wanted}; get_params lists them")),
        _ => {
            let ids: Vec<String> = named.iter().map(|p| p.id.to_string()).collect();
            Err(format!(
                "{wanted} is there {} times; use an id: {}",
                ids.len(),
                ids.join(", ")
            ))
        }
    }
}

/// `value` for parameter `p` as 0..1: a number is taken as it is, a text as the plugin
/// writes it.
fn plugin_value(
    plugin: &musiton_plugin_host::Plugin,
    p: &PluginParam,
    value: &Value,
) -> Result<f64, String> {
    match value {
        Value::Bool(on) => Ok(f64::from(u8::from(*on))),
        Value::Number(n) => n
            .as_f64()
            .filter(|v| (0.0..=1.0).contains(v))
            .ok_or_else(|| {
                format!(
                    "a number for {} goes from 0 to 1; or give a text like \"{}\"",
                    p.name,
                    plugin.param_text(p.id, plugin.param_value(p.id))
                )
            }),
        Value::String(text) => plugin.param_from_text(p.id, text).ok_or_else(|| {
            format!(
                "{} does not understand \"{text}\"; give a number from 0 to 1",
                p.name
            )
        }),
        _ => Err(format!("no value for {}: {value}", p.name)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_plugin_host::PluginFormat;

    fn plugin(name: &str, format: PluginFormat, id: &str, instrument: bool) -> PluginInfo {
        PluginInfo {
            format,
            path: "x".into(),
            id: id.into(),
            name: name.into(),
            vendor: String::new(),
            category: String::new(),
            instrument,
            version: String::new(),
        }
    }

    #[test]
    fn an_instrument_is_found_by_name_format_or_id() {
        let all = [
            plugin("Soundify", PluginFormat::Vst3, "V", true),
            plugin("Soundify", PluginFormat::Clap, "org.soundify.synth", true),
            plugin("Verb", PluginFormat::Clap, "verb", false),
        ];
        let find = |name: &str| find_instrument(&all, name).map(|p| p.id.as_str());
        assert_eq!(find("soundify"), Ok("org.soundify.synth"));
        assert_eq!(find("Soundify (VST3)"), Ok("V"));
        assert_eq!(find("v"), Ok("V"));
        assert_eq!(
            find("Verb"),
            Err("no plugin Verb; installed are Soundify".into())
        );
        assert!(find_instrument(&[], "x").is_err());
        assert!(find_preset(&all[1], "sync screech").is_ok());
        assert!(find_preset(&all[1], "nope").is_err() && find_preset(&all[2], "x").is_err());
    }

    #[test]
    fn a_parameter_is_found_by_name_or_id_and_never_guessed() {
        let param = |id, name: &str| PluginParam {
            id,
            name: name.into(),
            unit: String::new(),
            default: 0.0,
            steps: 0,
            automatable: true,
        };
        let all = [param(7, "Cutoff"), param(8, "Level"), param(9, "Level")];
        assert_eq!(find_param(&all, "cutoff").map(|p| p.id), Ok(7));
        assert_eq!(find_param(&all, "9").map(|p| p.id), Ok(9));
        let twice = find_param(&all, "Level").map(|p| p.id).unwrap_err();
        assert!(twice.ends_with("8, 9"), "{twice}");
        assert!(find_param(&all, "Reso").is_err());
    }
}
