//! Headless tests of the device panel's MIDI-effects rack, driven by the keyboard (Tab to a
//! control by its label, Space to press it).

use std::collections::HashMap;

use egui::{Pos2, RawInput, Rect};
use musiton_core::ids::{DeviceId, TrackId};
use musiton_core::params::ParamInfo;
use musiton_project::{DeviceSlot, Edit, PathRef, Project, Track, TrackKind};
use musiton_ui::device_panel::{DevicePanel, DeviceType, PanelInput};
use musiton_ui::UiAction;

const ARP_PARAMS: [ParamInfo; 1] = [ParamInfo::choice(0, "Rate", &["1/8", "1/16"], 1)];
const CHORD_PARAMS: [ParamInfo; 1] = [ParamInfo::new(0, "Shift 1", -24.0, 24.0, 7.0)];

fn ty(type_id: &'static str, name: &'static str, params: &'static [ParamInfo]) -> DeviceType {
    DeviceType {
        type_id,
        name,
        group: "",
        params,
        uses_samples: false,
        own_sound: false,
        listed: true,
        sfz: false,
        presets: Vec::new(),
        quick: &[],
        drum_param: None,
        root_param: None,
        sidechain_param: None,
        pads: None,
        layers: None,
    }
}

fn song() -> Project {
    let mut p = Project::default();
    p.tracks.push(Track {
        id: TrackId(1),
        name: "Keys".into(),
        kind: TrackKind::Instrument,
        devices: vec![DeviceSlot::builtin(DeviceId(2), "synth")],
        midi_effects: vec![
            DeviceSlot::builtin(DeviceId(5), "arp"),
            DeviceSlot::builtin(DeviceId(6), "chord"),
        ],
        ..Track::default()
    });
    p.next_id = 50;
    p
}

/// Draws the panel once; returns its actions and the widgets that got keyboard focus.
fn frame(
    ctx: &egui::Context,
    panel: &mut DevicePanel,
    p: &Project,
    events: Vec<egui::Event>,
) -> (Vec<UiAction>, Vec<String>) {
    frame_of_song(ctx, panel, (1, p), events)
}

/// [`frame`] for the song number `song`.
fn frame_of_song(
    ctx: &egui::Context,
    panel: &mut DevicePanel,
    (song, p): (u64, &Project),
    events: Vec<egui::Event>,
) -> (Vec<UiAction>, Vec<String>) {
    let instruments = [ty("synth", "Synth", &[])];
    let midi_effects = [
        ty("arp", "Arpeggiator", &ARP_PARAMS),
        ty("chord", "Chord", &CHORD_PARAMS),
    ];
    let effects = [ty("fx", "Fx", &[])];
    let none = HashMap::new();
    let spectra = HashMap::new();
    let analyzers = HashMap::new();
    let input = PanelInput {
        song,
        history_moves: 0,
        track: Some(TrackId(1)),
        instruments: &instruments,
        effects: &effects,
        midi_effects: &midi_effects,
        chains: &[],
        asset_name: &|_| String::new(),
        eq_views: &none,
        spectra: &spectra,
        analyzers: &analyzers,
        playhead: None,
        plugins: &[],
        plugin_view: &|_| None,
        plugin_problem: &|_| None,
    };
    let mut actions = Vec::new();
    let raw = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1400.0, 900.0))),
        events,
        ..RawInput::default()
    };
    let mut out = ctx.run_ui(raw, |ui| {
        egui::CentralPanel::default_margins().show(ui, |ui| {
            actions = panel.ui(ui, p, &input);
        });
    });
    out.textures_delta.clear();
    let focused = out
        .platform_output
        .events
        .iter()
        .filter_map(|e| match e {
            egui::output::OutputEvent::FocusGained(w) => w.label.clone(),
            _ => None,
        })
        .collect();
    (actions, focused)
}

fn key(k: egui::Key) -> Vec<egui::Event> {
    let e = |pressed| egui::Event::Key {
        key: k,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::default(),
    };
    vec![e(true), e(false)]
}

/// Tabs (on a fresh panel) to the `nth` control labelled `label`, presses Space and
/// returns what the panel asked for. `before` labels are pressed first, in order (e.g. a
/// menu button whose menu holds the control).
fn press(p: &Project, before: &[&str], label: &str, nth: usize) -> Vec<UiAction> {
    let ctx = egui::Context::default();
    let mut panel = DevicePanel::default();
    for _ in 0..3 {
        frame(&ctx, &mut panel, p, vec![]);
    }
    let mut steps: Vec<(&str, usize)> = before.iter().map(|l| (*l, 0)).collect();
    steps.push((label, nth));
    let mut last = Vec::new();
    for (want, nth) in steps {
        let mut seen = 0;
        let mut found = false;
        for _ in 0..400 {
            let (_, focused) = frame(&ctx, &mut panel, p, key(egui::Key::Tab));
            if focused.iter().any(|l| l == want) {
                if seen == nth {
                    found = true;
                    break;
                }
                seen += 1;
            }
        }
        assert!(found, "no control labelled {want:?}");
        last = frame(&ctx, &mut panel, p, key(egui::Key::Space)).0;
        for _ in 0..2 {
            last.extend(frame(&ctx, &mut panel, p, vec![]).0);
        }
    }
    last
}

/// The MIDI effects a [`UiAction::NewMidiEffects`] among `actions` asks for.
fn new_midi_effects(actions: Vec<UiAction>) -> Vec<DeviceSlot> {
    actions
        .into_iter()
        .find_map(|a| match a {
            UiAction::NewMidiEffects { track, devices } => {
                assert_eq!(track, TrackId(1));
                Some(devices)
            }
            UiAction::NewDevice { .. } => panic!("the device chain must stay as it is"),
            _ => None,
        })
        .expect("no change to the MIDI effects")
}

#[test]
fn midi_effects_are_bypassed_reordered_removed_and_added() {
    let p = song();
    let ids = |d: &[DeviceSlot]| d.iter().map(|d| d.id.0).collect::<Vec<_>>();

    let fx = new_midi_effects(press(&p, &[], "On", 0));
    assert_eq!(ids(&fx), [5, 6]);
    assert!(
        fx[0].bypass && !fx[1].bypass,
        "the first one is switched off"
    );

    let fx = new_midi_effects(press(&p, &[], ">", 0));
    assert_eq!(ids(&fx), [6, 5], "the arpeggiator moves after the chord");

    let fx = new_midi_effects(press(&p, &[], "x", 1));
    assert_eq!(ids(&fx), [5], "the chord is removed");

    let fx = new_midi_effects(press(&p, &["+ Add MIDI effect"], "Arpeggiator", 0));
    assert_eq!(fx.len(), 3);
    assert_eq!(fx[2].type_id(), "arp");
}

/// Many knobs wrap into rows: none ends up beyond the window's right edge, without and
/// with titled boxes.
#[test]
fn knob_rows_wrap_inside_the_window() {
    knob_rows_wrap(false);
    knob_rows_wrap(true);
}

fn knob_rows_wrap(grouped: bool) {
    const GROUPS: [&str; 4] = ["Oscillators", "Filter", "Amp envelope", "Output"];
    const NAMES: [&str; 24] = [
        "K0", "K1", "K2", "K3", "K4", "K5", "K6", "K7", "K8", "K9", "K10", "K11", "K12", "K13",
        "K14", "K15", "K16", "K17", "K18", "K19", "K20", "K21", "K22", "K23",
    ];
    let params: Vec<ParamInfo> = (0..24)
        .map(|i| match i {
            5 | 11 | 17 => ParamInfo::choice(i, NAMES[i as usize], &["One", "Two"], 0),
            // Menus are wider than knobs: a box full of them still fits.
            1..=4 if grouped => ParamInfo::choice(i, NAMES[i as usize], &["One", "Two"], 0),
            8 | 20 => ParamInfo::toggle(i, NAMES[i as usize], false),
            _ => ParamInfo::new(i, NAMES[i as usize], 0.0, 1.0, 0.5),
        })
        // Boxes of 10, 6, 6 and 2 knobs.
        .map(|p| match grouped {
            true => p.group(
                GROUPS[[
                    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 3, 3,
                ][p.id.0 as usize]],
            ),
            false => p,
        })
        .collect();
    let instruments = [ty("synth", "Synth", params.leak())];
    let mut p = song();
    p.tracks[0].midi_effects.clear();
    let (none, spectra) = (HashMap::new(), HashMap::new());
    let input = PanelInput {
        song: 1,
        history_moves: 0,
        track: Some(TrackId(1)),
        instruments: &instruments,
        effects: &[],
        midi_effects: &[],
        chains: &[],
        asset_name: &|_| String::new(),
        eq_views: &none,
        spectra: &spectra,
        analyzers: &HashMap::new(),
        playhead: None,
        plugins: &[],
        plugin_view: &|_| None,
        plugin_problem: &|_| None,
    };
    let ctx = egui::Context::default();
    let mut panel = DevicePanel::default();
    for width in [700.0, 1_000.0, 1_280.0] {
        let mut found = 0;
        for _ in 0..3 {
            let raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(width, 900.0))),
                ..RawInput::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                egui::CentralPanel::default_margins().show(ui, |ui| {
                    panel.ui(ui, &p, &input);
                });
            });
            out.textures_delta.clear();
            found = 0;
            let mut titles = 0;
            for s in &out.shapes {
                if let egui::Shape::Text(t) = &s.shape {
                    if GROUPS.contains(&t.galley.text()) {
                        titles += 1;
                    }
                    if NAMES.contains(&t.galley.text()) {
                        found += 1;
                        let right = t.pos.x + t.galley.size().x;
                        assert!(right <= width, "{} at {right} of {width}", t.galley.text());
                    }
                }
            }
            assert_eq!(titles, if grouped { 4 } else { 0 }, "box titles at {width}");
        }
        assert_eq!(found, 24, "every knob is drawn at {width}");
    }
}

#[test]
fn an_effect_switches_between_two_settings() {
    let mut p = song();
    let ctx = egui::Context::default();
    let mut panel = DevicePanel::default();
    // Tabs to the first control labelled `label` and presses it.
    let mut push = |p: &Project, label: &str| {
        for _ in 0..400 {
            let (_, focused) = frame(&ctx, &mut panel, p, key(egui::Key::Tab));
            if focused.iter().any(|l| l == label) {
                let mut actions = frame(&ctx, &mut panel, p, key(egui::Key::Space)).0;
                actions.extend(frame(&ctx, &mut panel, p, vec![]).0);
                return actions;
            }
        }
        panic!("no control labelled {label:?}");
    };
    assert!(push(&p, "A/B").is_empty(), "starting changes nothing");
    // B gets another rate than A.
    p.tracks[0].midi_effects[0].set_param(0, Some(0.0));
    let fx = new_midi_effects(push(&p, "A"));
    assert_eq!(fx[0].param(0), None, "A is as it was");
    p.tracks[0].midi_effects = fx;
    let fx = new_midi_effects(push(&p, "B"));
    assert_eq!(fx[0].param(0), Some(0.0));
    assert_eq!(fx[1].param(0), None, "the other effect stays");
}

#[test]
fn another_song_forgets_the_compared_settings() {
    let p = song();
    let ctx = egui::Context::default();
    let mut panel = DevicePanel::default();
    let mut labels = |song: u64, press: Option<&str>| {
        let mut seen = Vec::new();
        for _ in 0..40 {
            let (_, focused) = frame_of_song(&ctx, &mut panel, (song, &p), key(egui::Key::Tab));
            if press.is_some_and(|l| focused.iter().any(|f| f == l)) {
                frame_of_song(&ctx, &mut panel, (song, &p), key(egui::Key::Space));
                return seen;
            }
            seen.extend(focused);
        }
        seen
    };
    labels(1, Some("A/B"));
    assert!(labels(1, None).iter().any(|l| l == "="), "comparing");
    assert!(
        !labels(2, None).iter().any(|l| l == "="),
        "not in the next song"
    );
}

#[test]
fn a_right_click_on_a_knob_lets_you_type_its_value() {
    let ctx = egui::Context::default();
    let (mut panel, p) = (DevicePanel::default(), song());
    let mut run = |events| frame(&ctx, &mut panel, &p, events).0;
    let click = |pos: Pos2, button| {
        let e = |pressed| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        [
            vec![egui::Event::PointerMoved(pos)],
            vec![e(true)],
            vec![e(false)],
        ]
    };
    run(vec![]);
    // The knob is where a right-click opens a menu.
    let places = (0..40).flat_map(|y| (0..70).map(move |x| egui::vec2(x as f32, y as f32) * 20.0));
    let knob = places.into_iter().find(|&at| {
        click(at.to_pos2(), egui::PointerButton::Secondary)
            .into_iter()
            .for_each(|e| drop(run(e)));
        egui::Popup::is_any_open(&ctx)
    });
    assert!(knob.is_some(), "no knob with a menu");
    run(vec![]);
    // The number is the only thing in the menu that can be dragged and typed into.
    let number = ctx.viewport(|v| {
        let widgets = &v.prev_pass.widgets;
        let menus = widgets
            .layer_ids()
            .filter(|l| l.order != egui::Order::Background);
        menus
            .flat_map(|l| widgets.get_layer(l))
            .find(|w| w.sense.senses_drag() && w.sense.is_focusable())
            .map(|w| w.rect.center())
    });
    let number = number.expect("no number in the menu");
    for e in click(number, egui::PointerButton::Primary) {
        run(e);
    }
    run(vec![]);
    assert!(egui::Popup::is_any_open(&ctx), "the menu closed");
    run(vec![egui::Event::Text("12".into())]);
    let mut actions = run(key(egui::Key::Enter));
    actions.extend(run(vec![]));
    let typed = actions.iter().find_map(|a| match a {
        UiAction::Edit {
            edit: Edit::SetDeviceParam { device, value, .. },
            merge: false,
        } => Some((*device, *value)),
        _ => None,
    });
    assert_eq!(typed, Some((DeviceId(6), Some(12.0))));
}

/// An instrument and a parallel device with the paths "Original" and "Dirty"; an effect of the
/// main chain behind it, and two effects in "Dirty".
fn parallel_song() -> Project {
    let mut p = song();
    let mut group = DeviceSlot::parallel(DeviceId(10));
    let slot = group.add_path("Dirty").unwrap();
    let inside = |id| {
        let mut d = DeviceSlot::builtin(DeviceId(id), "fx");
        d.path = Some(PathRef {
            device: DeviceId(10),
            slot,
        });
        d
    };
    let after = DeviceSlot::builtin(DeviceId(13), "fx");
    p.tracks[0].midi_effects.clear();
    p.tracks[0].devices = vec![
        DeviceSlot::builtin(DeviceId(2), "synth"),
        group,
        inside(11),
        after,
        inside(12),
    ];
    p
}

/// The device chain a [`UiAction::NewDevice`] among `actions` asks for, without the
/// instrument.
fn new_chain(actions: Vec<UiAction>) -> Vec<DeviceSlot> {
    actions
        .into_iter()
        .find_map(|a| match a {
            UiAction::NewDevice { devices, .. } => Some(devices[1..].to_vec()),
            _ => None,
        })
        .expect("no change to the devices")
}

#[test]
fn effects_in_a_path_are_moved_and_removed_within_their_path() {
    let p = parallel_song();
    let ids = |d: &[DeviceSlot]| d.iter().map(|d| d.id.0).collect::<Vec<_>>();
    // ">" buttons that work: the parallel device's (next is 13), then 11's (next is 12).
    let c = new_chain(press(&p, &[], ">", 0));
    assert_eq!(ids(&c), [13, 11, 10, 12]);
    let c = new_chain(press(&p, &[], ">", 1));
    assert_eq!(ids(&c), [10, 12, 13, 11]);
    assert!(c[1].path.is_some() && c[3].path.is_some());
    // "x": two paths, then the parallel device's own, which takes its effects along.
    let all: Vec<Vec<u64>> = (0..5)
        .filter_map(|n| {
            press(&p, &[], "x", n).into_iter().find_map(|a| match a {
                UiAction::NewDevice { devices, .. } => Some(ids(&devices[1..])),
                _ => None,
            })
        })
        .collect();
    assert!(all.contains(&vec![13]), "{all:?}");
    assert!(all.contains(&vec![10, 13, 12]), "{all:?}");
}

#[test]
fn paths_are_added_and_effects_change_places() {
    let p = parallel_song();
    let c = new_chain(press(&p, &[], "+ Path", 0));
    let names: Vec<&str> = c[0].paths.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Original", "Dirty", "Path 3"]);
    let level = musiton_core::parallel::id::level(c[0].paths[2].slot);
    assert_eq!(c[0].param(level), Some(musiton_core::parallel::NEW_PATH_DB));
    // The first "Move to" is effect 11's: into the main chain, at its end.
    let c = new_chain(press(&p, &["Move to"], "Main chain", 0));
    assert_eq!((c[3].id.0, c[3].path), (11, None));
    let c = new_chain(press(&p, &["Move to"], "Original", 0));
    let to = c.iter().find(|d| d.id.0 == 11).unwrap().path.unwrap();
    assert_eq!((to.device.0, to.slot), (10, 0));
}

#[test]
fn a_parallel_device_comes_from_the_effect_menu() {
    let mut p = song();
    p.tracks[0].midi_effects.clear();
    let c = new_chain(press(&p, &["+ Add effect"], "Parallel paths", 0));
    assert!(c[0].is_parallel() && c[0].paths.len() == 1);
    let bands = "Parallel: lows, mids, highs";
    let c = new_chain(press(&p, &["+ Add effect"], bands, 0));
    assert_eq!(c[0].paths.len(), 3);
}

#[test]
fn the_effect_menu_finds_what_is_typed() {
    let mut p = song();
    p.tracks[0].midi_effects.clear();
    let ctx = egui::Context::default();
    let mut panel = DevicePanel::default();
    let focus = |panel: &mut DevicePanel| {
        for _ in 0..400 {
            let (_, focused) = frame(&ctx, panel, &p, key(egui::Key::Tab));
            if focused.iter().any(|l| l == "+ Add effect") {
                return;
            }
        }
        panic!("no effect menu");
    };
    // The search field has the keyboard as soon as the menu is open.
    for (typed, types) in [("three path", 1), ("fx", 1), ("nothing like it", 0)] {
        focus(&mut panel);
        frame(&ctx, &mut panel, &p, key(egui::Key::Space));
        frame(&ctx, &mut panel, &p, vec![]);
        let text = egui::Event::Text(typed.into());
        frame(&ctx, &mut panel, &p, vec![text]);
        let mut actions = frame(&ctx, &mut panel, &p, key(egui::Key::Enter)).0;
        actions.extend(frame(&ctx, &mut panel, &p, vec![]).0);
        let added = actions.iter().find_map(|a| match a {
            UiAction::NewDevice { devices, .. } => Some(&devices[1..]),
            _ => None,
        });
        assert_eq!(added.map_or(0, <[_]>::len), types, "{typed}");
        if typed == "three path" {
            assert_eq!(added.unwrap()[0].paths.len(), 3);
        }
        frame(&ctx, &mut panel, &p, key(egui::Key::Escape));
        frame(&ctx, &mut panel, &p, vec![]);
    }
}

#[test]
fn mute_and_level_of_a_path_are_settings_of_the_device() {
    use musiton_core::parallel::id;
    let p = parallel_song();
    let set = press(&p, &[], "M", 1).into_iter().find_map(|a| match a {
        UiAction::Edit {
            edit:
                Edit::SetDeviceParam {
                    device,
                    param,
                    value,
                    ..
                },
            ..
        } => Some((device.0, param, value)),
        _ => None,
    });
    assert_eq!(set, Some((10, id::mute(1), Some(1.0))));
}
