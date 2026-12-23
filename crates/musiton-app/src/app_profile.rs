//! Profiling with Timesaver (builds with the cargo feature `profiling`): the `--profile`
//! switch and the entries in the Options menu.

use std::path::{Path, PathBuf};

use eframe::egui;
use musiton_core::profile::{self, ProfileTarget};

use crate::settings::Settings;
use crate::{notices, App};

/// Sends the measurements to Timesaver's window on this computer from the start.
pub const LIVE_ARG: &str = "--profile";
/// Records them into a `.trace` file from the start until Musiton is closed.
pub const FILE_ARG: &str = "--profile=file";

/// Starts the profile asked for on the command line, if any.
pub fn start_from_args(args: &[String]) {
    let asked = args.iter().find_map(|a| match a.as_str() {
        LIVE_ARG => Some(Some(ProfileTarget::Live)),
        FILE_ARG => Some(new_file()),
        _ => None,
    });
    let Some(target) = asked else {
        return;
    };
    match target.map(profile::start) {
        Some(Ok(())) => tracing::info!("profiling started"),
        Some(Err(e)) => tracing::error!("profiling: {e}"),
        None => tracing::error!("profiling: there is no data folder"),
    }
}

/// Ends the running profile, if any.
pub fn finish() {
    match profile::finish() {
        Some(Ok(target)) => tracing::info!(?target, "profiling finished"),
        Some(Err(e)) => tracing::error!("profiling: {e}"),
        None => {}
    }
}

/// The next recording's file, in `profiles` in the data folder.
fn new_file() -> Option<ProfileTarget> {
    Some(ProfileTarget::File(free_name(
        &Settings::data_dir()?.join("profiles"),
    )))
}

/// `profile-1.trace` in `dir`, or the first higher number that is not taken.
fn free_name(dir: &Path) -> PathBuf {
    let mut n = 1_u32;
    loop {
        let path = dir.join(format!("profile-{n}.trace"));
        if !path.exists() {
            return path;
        }
        n += 1;
    }
}

impl App {
    /// The profiler's entries in the Options menu (nothing in normal builds).
    pub(crate) fn profile_menu(&mut self, ui: &mut egui::Ui) {
        if !profile::BUILT_IN {
            return;
        }
        ui.separator();
        let running = profile::running();
        let (mut live, mut file) = match &running {
            Some((ProfileTarget::Live, _)) => (true, false),
            Some((ProfileTarget::File(_), _)) => (false, true),
            None => (false, false),
        };
        let text = match running {
            Some((ProfileTarget::Live, true)) => "Send live to Timesaver (connected)",
            Some((ProfileTarget::Live, false)) => "Send live to Timesaver (waiting for it)",
            _ => "Send live to Timesaver",
        };
        if ui
            .checkbox(&mut live, text)
            .on_hover_text("Shows in Timesaver what Musiton is doing: open it and click \"Live\"")
            .changed()
        {
            self.switch_profile(live.then_some(ProfileTarget::Live));
        }
        if ui
            .checkbox(&mut file, "Record a profile")
            .on_hover_text("Writes a .trace file for Timesaver until you switch it off")
            .changed()
        {
            self.switch_profile(file.then(new_file).flatten());
        }
    }

    /// Ends the running profile and starts one to `target`.
    fn switch_profile(&mut self, target: Option<ProfileTarget>) {
        match profile::finish() {
            Some(Ok(ProfileTarget::File(path))) => {
                self.set_status(format!("Profile saved: {}", path.display()));
                if let Err(e) = notices::show_in_folder(&path) {
                    tracing::warn!("cannot show the profile's folder: {e}");
                }
            }
            Some(Err(e)) => self.set_status(format!("Profiling failed: {e}")),
            Some(Ok(ProfileTarget::Live)) | None => {}
        }
        if let Some(Err(e)) = target.map(profile::start) {
            self.set_status(format!("Profiling failed: {e}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recordings_never_replace_each_other() {
        let dir = std::env::temp_dir().join(format!("musiton-profiles-{}", std::process::id()));
        assert_eq!(free_name(&dir), dir.join("profile-1.trace"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("profile-1.trace"), b"").unwrap();
        assert_eq!(free_name(&dir), dir.join("profile-2.trace"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
