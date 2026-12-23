//! A song far bigger than usual (200 tracks): nothing may be capped, and the window and the
//! sound engine have to keep up.

use std::time::{Duration, Instant};

use eframe::egui;
use musiton_app::assets::AssetStore;
use musiton_app::{engine_graph, templates};
use musiton_project::{Edit, Project, TrackKind, UndoStack};

const TRACKS: usize = 200;

/// The House template with its tracks repeated until there are [`TRACKS`].
fn big_song() -> Project {
    let house = templates::TEMPLATES.iter().find(|t| t.name == "House");
    let mut p = (house.expect("the template").build)();
    let mut undo = UndoStack::new();
    let originals = p.tracks.iter().filter(|t| t.kind != TrackKind::Bus);
    let originals: Vec<_> = originals.map(|t| t.id).collect();
    for id in originals.iter().cycle() {
        if p.tracks.len() >= TRACKS {
            break;
        }
        let (track, _) = p.duplicate_track(*id).unwrap();
        let (index, track) = (p.tracks.len(), Some(track));
        undo.perform(&mut p, Edit::AddTrack { index, track }, false)
            .unwrap();
    }
    p
}

/// The usual time of `f` (the median of a few runs).
fn time(what: &str, mut f: impl FnMut()) -> Duration {
    let mut times: Vec<Duration> = (0..9)
        .map(|_| {
            let t = Instant::now();
            f();
            t.elapsed()
        })
        .collect();
    times.sort_unstable();
    println!("{what}: {:.2} ms", times[4].as_secs_f64() * 1e3);
    times[4]
}

#[test]
fn two_hundred_tracks_build_and_show() {
    let mut p = big_song();
    assert_eq!(p.tracks.len(), TRACKS);
    let clips: usize = p.tracks.iter().map(|t| t.clips.len()).sum();
    let devices: usize = p.tracks.iter().map(|t| t.devices.len()).sum();
    println!("{TRACKS} tracks, {clips} clips, {devices} devices");

    time("copy the song", || {
        std::hint::black_box(p.clone());
    });
    time("structure", || {
        std::hint::black_box(engine_graph::structure(&p, 0));
    });
    time("all notes", || {
        std::hint::black_box(engine_graph::all_notes(&p));
    });
    let b = time("build the graph", || {
        let (assets, plugins) = (AssetStore::default(), Default::default());
        let built = engine_graph::build(&p, &assets, &plugins, 48_000.0, 256, 0).unwrap();
        std::hint::black_box(built.info.params(&p, None).len());
    });

    let ctx = egui::Context::default();
    let size = egui::vec2(1920.0, 1080.0);
    let frame = |what: &str, f: &mut dyn FnMut(&mut egui::Ui)| {
        let mut one = || {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| f(ui));
            });
            out.textures_delta.clear();
            std::hint::black_box(ctx.tessellate(out.shapes, out.pixels_per_point));
        };
        for _ in 0..3 {
            one();
        }
        time(what, one)
    };
    let mut arrange = musiton_ui::arrange::Arrange::new();
    let (peaks, targets) = Default::default();
    let (levels, tempos) = Default::default();
    let a = frame("arrangement frame", &mut |ui| {
        let input = musiton_ui::arrange::ArrangeInput {
            playhead: Some(1234.0),
            playing: true,
            peaks: &peaks,
            auto_targets: &targets,
            levels: &levels,
            file_tempo: &tempos,
        };
        arrange.ui(ui, &mut p, &input);
    });
    let mut mixer = musiton_ui::mixer::Mixer::default();
    let levels = p.tracks.iter().map(|t| (Some(t.id), ([0.5; 2], [0.2; 2])));
    let levels = levels.collect();
    let m = frame("mixer frame", &mut |ui| {
        mixer.ui(ui, &p, &levels);
    });
    // Far above the usual times (even unoptimised on a busy machine): this only catches
    // work that grows with the square of the track count.
    for (what, t) in [("build", b), ("arrangement", a), ("mixer", m)] {
        assert!(t < Duration::from_millis(400), "{what} took {t:?}");
    }
}
