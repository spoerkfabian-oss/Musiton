//! The whole engine under the allocation guard: playing any template, stopping it and
//! playing on must never allocate or free memory on the audio thread (it would abort).

use musiton_app::assets::AssetStore;
use musiton_app::{export, templates};
use musiton_core::SamplePos;
use musiton_engine::rt::{no_alloc, AllocDisabler};
use musiton_engine::EngineCommand;

#[global_allocator]
static ALLOC: AllocDisabler = AllocDisabler;

const BLOCK: usize = 256;

#[test]
fn the_engine_never_allocates_while_it_plays() {
    let (assets, plugins) = (AssetStore::default(), Default::default());
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(template) = templates::TEMPLATES.get(i) else {
                    break;
                };
                let song = (template.build)();
                let (mut h, mut e) = export::playing_engine(&song, &assets, &plugins, 0)
                    .unwrap_or_else(|| panic!("{} does not build", template.name));
                let mut out = vec![0.0_f32; BLOCK * 2];
                let mut play = |blocks: usize| {
                    let mut peak = 0.0_f32;
                    for _ in 0..blocks {
                        no_alloc(|| e.process(&mut out, 2));
                        peak = out.iter().fold(peak, |p, x| p.max(x.abs()));
                    }
                    peak
                };
                assert!(play(200) > 0.001, "{} is silent", template.name);
                // Stopped: the notes end, devices ring out and fall asleep.
                h.send(EngineCommand::Stop);
                play(300);
                h.send(EngineCommand::Locate(SamplePos(48_000)));
                h.send(EngineCommand::Play);
                play(100);
            });
        }
    });
}
