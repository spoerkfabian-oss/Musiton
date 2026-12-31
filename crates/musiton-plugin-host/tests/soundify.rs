//! Soundify, the synth Musiton offers for download, in Musiton's plugin host.
//!
//! Set `MUSITON_SOUNDIFY_DIR` to a folder with `Soundify.clap` and `Soundify.vst3`. Without
//! it the test is skipped, unless `MUSITON_REQUIRE_SOUNDIFY` is set (CI).

use musiton_core::{MeterSegment, TempoMap};
use musiton_devices::plugin_presets::plugin_presets;
use musiton_engine::node::{AudioIo, Event, EventKind, ProcessContext};
use musiton_plugin_host::{scan_file, Plugin};

/// The loudest sample of `blocks` blocks; `events` come in the first one.
fn render(plugin: &Plugin, events: &[Event], blocks: usize) -> f32 {
    peak(&sound(plugin, &[events], blocks))
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |p, s| p.max(s.abs()))
}

/// `blocks` blocks of the plugin's first channel; `events[b]` come in block `b`.
fn sound(plugin: &Plugin, events: &[&[Event]], blocks: usize) -> Vec<f32> {
    let mut node = plugin.node();
    let tempo = TempoMap::constant(120.0);
    let ins = vec![vec![0.0; 256]; node.num_inputs()];
    let mut outs = vec![vec![0.0; 256]; node.num_outputs()];
    let mut left = Vec::new();
    for b in 0..blocks {
        let ctx = ProcessContext {
            sample_rate: 48_000.0,
            frames: 256,
            playing: true,
            sample_pos: (b * 256) as u64,
            tempo: &tempo,
            meter: MeterSegment::default(),
            key: None,
            metronome: None,
            inputs: &[],
            recording: false,
            live_midi: &[],
            punch: None,
        };
        let mut io = AudioIo::new(&ins, &mut outs, 256);
        node.process(&ctx, &mut io, events.get(b).unwrap_or(&&[][..]));
        left.extend_from_slice(&outs[0]);
    }
    left
}

#[test]
fn soundify_plays_and_understands_its_own_texts() {
    let Some(dir) = std::env::var_os("MUSITON_SOUNDIFY_DIR").map(std::path::PathBuf::from) else {
        assert!(
            std::env::var_os("MUSITON_REQUIRE_SOUNDIFY").is_none(),
            "MUSITON_SOUNDIFY_DIR is not set"
        );
        eprintln!("MUSITON_SOUNDIFY_DIR is not set; skipping");
        return;
    };
    for file in ["Soundify.clap", "Soundify.vst3"] {
        let path = dir.join(file);
        let found = scan_file(&path).unwrap();
        let [info] = &found[..] else {
            panic!("{file} holds {} plugins", found.len());
        };
        assert_eq!(info.name, "Soundify", "{file}");
        assert!(info.instrument, "{file}");
        let load = || Plugin::load(info.format, &path, &info.id, 48_000.0, 256).unwrap();
        let plugin = load();

        let note = Event {
            offset: 0,
            kind: EventKind::NoteOn {
                ch: 0,
                key: 60,
                vel: 0.8,
            },
        };
        assert_eq!(
            render(&plugin, &[], 10),
            0.0,
            "{file}: silent without notes"
        );
        assert!(render(&plugin, &[note], 40) > 0.01, "{file}: a note sounds");

        // It finds the note a pitch or a note-off belongs to.
        let event = |kind| Event { offset: 0, kind };
        let (ch, key) = (0, 60);
        let tune = event(EventKind::Tune {
            ch,
            key,
            semis: 2.0,
        });
        let shade = musiton_core::shade::NoteShade { pan: 50, tone: 20 };
        let shade = event(EventKind::Shade { ch, key, shade });
        let off = event(EventKind::NoteOff { ch, key });
        let ended = sound(&load(), &[&[note, tune, shade], &[tune, off]], 400);
        assert!(
            peak(&ended[..24_000]) > 0.01,
            "{file}: a tuned and panned note sounds"
        );
        assert!(peak(&ended[90_000..]) < 1e-3, "{file}: the note ends");

        for p in plugin.params() {
            for value in [0.0, p.default, 1.0] {
                let text = plugin.param_text(p.id, value);
                let back = plugin
                    .param_from_text(p.id, &text)
                    .unwrap_or_else(|| panic!("{file}: {} does not read {text}", p.name));
                assert_eq!(plugin.param_text(p.id, back), text, "{file}: {}", p.name);
            }
        }

        for preset in plugin_presets(&info.id) {
            let mut plugin = load();
            let values: Vec<_> = preset
                .values
                .iter()
                .map(|(name, text)| {
                    let p = plugin.params().iter().find(|p| p.name == *name);
                    let p = p.unwrap_or_else(|| panic!("{}: no {name}", preset.name));
                    let value = plugin.param_from_text(p.id, text);
                    (p.id, value.unwrap_or_else(|| panic!("{name}: {text}")))
                })
                .collect();
            plugin.set_params_idle(&values);
            // The plugin has the values at once, so saving or exporting now keeps them.
            for (id, value) in values {
                let now = plugin.param_value(id);
                assert!((now - value).abs() < 1e-3, "{}: {now} {value}", preset.name);
            }
            let peak = render(&plugin, &[note], 200);
            assert!((0.05..1.0).contains(&peak), "{}: peak {peak}", preset.name);
        }

        let state = plugin.state().unwrap();
        let other = load();
        other.set_state(&state).unwrap();
        for p in plugin.params() {
            let (a, b) = (plugin.param_value(p.id), other.param_value(p.id));
            assert!((a - b).abs() < 1e-6, "{file}: {} {a} {b}", p.name);
        }
    }
}
