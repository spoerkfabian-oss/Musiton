//! MusiRaw — songs in the Raw style without setting up a synth or finding voicings:
//! click chords (the measured Raw voicing and just intonation follow), choose one of the
//! Raw sounds and turn a few big controls, arrange sections, play, record and export.
//! Engine, synths and export are Musiton's; every song also opens in Musiton.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod build;
mod chords;
mod song;

use musiton_app::settings::Settings;
use musiton_core::profile::{self, ProfileTarget};

/// Window and program name.
const APP_NAME: &str = "MusiRaw";

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();
    let open = std::env::args().nth(1).map(std::path::PathBuf::from);
    let opengl = std::env::var_os("MUSITON_RENDERER").is_some_and(|v| v == "opengl");
    let options = eframe::NativeOptions {
        renderer: if opengl {
            eframe::Renderer::Glow
        } else {
            eframe::Renderer::Wgpu
        },
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(APP_NAME)
            .with_inner_size([1180.0, 760.0]),
        ..Default::default()
    };
    // Timesaver may watch MusiRaw too, unless it is switched off in Musiton's options.
    let settings = Settings::default_path().map(|p| Settings::load_from(&p));
    let build = option_env!("MUSITON_BUILD").unwrap_or("dev");
    profile::set_program(APP_NAME, build);
    profile::remember_crashes();
    if profile::BUILT_IN && settings.unwrap_or_default().ui.timesaver {
        if let Err(e) = profile::start(ProfileTarget::Live) {
            tracing::error!("profiling: {e}");
        }
    }
    let result = eframe::run_native(
        APP_NAME,
        options,
        Box::new(move |_| Ok(Box::new(app::App::new(open)))),
    );
    if let Some(Err(e)) = profile::finish() {
        tracing::error!("profiling: {e}");
    }
    result.map_err(|e| anyhow::anyhow!("{e}"))
}
