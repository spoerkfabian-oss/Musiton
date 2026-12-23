//! Headless tests of the piano roll (no window, no GPU).

use egui::{Pos2, RawInput, Rect};
use musiton_core::ids::{ClipId, TrackId};
use musiton_core::{Tick, PPQ};
use musiton_project::{Clip, Edit, MidiClip, Project, Track, TrackKind};
use musiton_ui::piano_roll::PianoRoll;
use musiton_ui::UiAction;

fn project() -> Project {
    let mut p = Project::default();
    p.tracks.push(Track {
        id: TrackId(1),
        kind: TrackKind::Instrument,
        clips: vec![Clip::Midi(MidiClip {
            id: ClipId(2),
            start: Tick(0),
            length: Tick(8 * PPQ),
            notes: Vec::new(),
            cc: Vec::new(),
        })],
        ..Track::default()
    });
    p
}

fn frame(
    ctx: &egui::Context,
    roll: &mut PianoRoll,
    p: &Project,
    events: Vec<egui::Event>,
) -> Vec<UiAction> {
    let mut actions = Vec::new();
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 900.0))),
        events,
        ..RawInput::default()
    };
    let mut out = ctx.run_ui(input, |ui| {
        egui::CentralPanel::default_margins().show(ui, |ui| {
            actions = roll.ui(ui, p);
        });
    });
    out.textures_delta.clear();
    actions
}

fn button(pos: Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

/// Presses at `from`, moves to `to` in steps and releases; returns the committed clip.
fn drag(
    ctx: &egui::Context,
    roll: &mut PianoRoll,
    p: &Project,
    which: egui::PointerButton,
    (from, to): (Pos2, Pos2),
) -> Option<MidiClip> {
    frame(
        ctx,
        roll,
        p,
        vec![egui::Event::PointerMoved(from), button(from, which, true)],
    );
    for k in 1..=8 {
        let pos = from + (to - from) * (k as f32 / 8.0);
        frame(ctx, roll, p, vec![egui::Event::PointerMoved(pos)]);
    }
    let mut actions = frame(ctx, roll, p, vec![button(to, which, false)]);
    actions.extend(frame(ctx, roll, p, vec![]));
    actions.into_iter().find_map(|a| match a {
        UiAction::Edit {
            edit:
                Edit::ReplaceClip {
                    clip: Clip::Midi(m),
                    ..
                },
            ..
        } => Some(m),
        _ => None,
    })
}

#[test]
fn drawing_in_the_controller_lane_adds_changes_and_right_drag_erases_them() {
    let ctx = egui::Context::default();
    let mut p = project();
    let mut roll = PianoRoll::default();
    roll.open(TrackId(1), ClipId(2));
    roll.lane = Some(1);
    frame(&ctx, &mut roll, &p, vec![]);

    // The lane is the bottom 60 px of the panel; draw upwards from left to right.
    let (low, high) = (880.0, 845.0);
    let stroke = (Pos2::new(200.0, low), Pos2::new(600.0, high));
    let clip = drag(&ctx, &mut roll, &p, egui::PointerButton::Primary, stroke)
        .expect("no edit from drawing in the controller lane");
    assert!(clip.cc.len() >= 3, "{:?}", clip.cc);
    assert!(clip.cc.iter().all(|e| e.controller == 1));
    // Sorted in time, rising in value, one change per grid step (1/16 = 240 ticks).
    for w in clip.cc.windows(2) {
        assert!(
            w[0].tick < w[1].tick && w[0].value < w[1].value,
            "{:?}",
            clip.cc
        );
        assert_eq!((w[1].tick.0 - w[0].tick.0) % 240, 0);
    }
    assert!(clip.cc.iter().all(|e| e.tick.0 % 240 == 0));

    // One undo step = the whole stroke. Apply it, then erase the middle with the right button.
    let drawn = clip.cc.len();
    p.tracks[0].clips[0] = Clip::Midi(clip);
    let erase = (Pos2::new(300.0, low), Pos2::new(500.0, low));
    let clip = drag(&ctx, &mut roll, &p, egui::PointerButton::Secondary, erase)
        .expect("no edit from erasing");
    assert!(
        clip.cc.len() < drawn && !clip.cc.is_empty(),
        "{:?}",
        clip.cc
    );

    // The velocity lane leaves the controller data alone.
    roll.lane = None;
    assert!(drag(&ctx, &mut roll, &p, egui::PointerButton::Primary, stroke).is_none());
}

/// Presses `key` with the mouse over the notes.
fn press(ctx: &egui::Context, roll: &mut PianoRoll, p: &Project, key: egui::Key) -> Vec<UiAction> {
    let over = egui::Event::PointerMoved(Pos2::new(800.0, 400.0));
    frame(ctx, roll, p, vec![over]);
    let key = |pressed| egui::Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let mut actions = frame(ctx, roll, p, vec![key(true)]);
    actions.extend(frame(ctx, roll, p, vec![key(false)]));
    actions
}

/// (Start, length, key) of the notes, in time order.
fn notes(clip: &MidiClip) -> Vec<(i64, i64, u8)> {
    let mut v: Vec<_> = clip
        .notes
        .iter()
        .map(|n| (n.start.0, n.length.0, n.pitch))
        .collect();
    v.sort_unstable();
    v
}

const LEFT: egui::PointerButton = egui::PointerButton::Primary;

fn opened(p: &Project) -> (egui::Context, PianoRoll) {
    let ctx = egui::Context::default();
    let mut roll = PianoRoll::default();
    roll.open(TrackId(1), ClipId(2));
    frame(&ctx, &mut roll, p, vec![]);
    (ctx, roll)
}

#[test]
fn painting_fills_every_grid_step_and_leaves_old_notes_alone() {
    let mut p = project();
    let (ctx, mut roll) = opened(&p);
    press(&ctx, &mut roll, &p, egui::Key::P);
    let row = (Pos2::new(200.0, 400.0), Pos2::new(700.0, 400.0));
    let painted = drag(&ctx, &mut roll, &p, LEFT, row).expect("nothing painted");
    let first = notes(&painted);
    assert!(first.len() > 10, "{first:?}");
    let same = first[0].2;
    for (i, n) in first.iter().enumerate() {
        assert_eq!(*n, (first[0].0 + 240 * i as i64, 240, same));
    }
    // Another row two keys up lies beside it.
    p.tracks[0].clips[0] = Clip::Midi(painted.clone());
    let above = (Pos2::new(200.0, 376.0), Pos2::new(700.0, 376.0));
    let both = drag(&ctx, &mut roll, &p, LEFT, above).expect("nothing painted");
    assert_eq!(both.notes.len(), 2 * first.len());
    assert_eq!(both.notes[..first.len()], painted.notes);
}

#[test]
fn a_line_is_filled_with_notes_of_the_song_key() {
    let mut p = project();
    let line = (Pos2::new(200.0, 500.0), Pos2::new(700.0, 300.0));
    let (ctx, mut roll) = opened(&p);
    press(&ctx, &mut roll, &p, egui::Key::N);
    let free = drag(&ctx, &mut roll, &p, LEFT, line).expect("no line");
    let rising = |v: &[(i64, i64, u8)]| v.windows(2).all(|w| w[0].0 < w[1].0 && w[0].2 <= w[1].2);
    assert!(rising(&notes(&free)), "{free:?}");
    let key = musiton_core::scale::KeyMark {
        tick: Tick(0),
        root: 9,
        scale: 1,
    };
    let scale = key.scale().unwrap();
    assert!(notes(&free).iter().any(|n| !scale.contains(n.2)));
    p.keys = vec![key].into();
    let in_key = drag(&ctx, &mut roll, &p, LEFT, line).expect("no line");
    assert!(rising(&notes(&in_key)));
    assert!(notes(&in_key).iter().all(|n| scale.contains(n.2)));
    assert_eq!(in_key.notes.len(), free.notes.len());
}

#[test]
fn chop_cuts_all_notes_with_its_key() {
    let mut p = project();
    let (ctx, mut roll) = opened(&p);
    // Nothing to cut: no undo step.
    assert!(press(&ctx, &mut roll, &p, egui::Key::C).is_empty());
    if let Clip::Midi(m) = &mut p.tracks[0].clips[0] {
        m.notes.push(musiton_project::Note {
            pitch: 60,
            velocity: 77,
            start: Tick(0),
            length: Tick(PPQ),
            channel: 0,
        });
    }
    let actions = press(&ctx, &mut roll, &p, egui::Key::C);
    let [UiAction::Edit {
        edit: Edit::ReplaceClip {
            clip: Clip::Midi(m),
            ..
        },
        ..
    }] = actions.as_slice()
    else {
        panic!("{} actions", actions.len());
    };
    assert_eq!(
        notes(m),
        [(0, 240, 60), (240, 240, 60), (480, 240, 60), (720, 240, 60)]
    );
    assert!(m.notes.iter().all(|n| n.velocity == 77));
}
