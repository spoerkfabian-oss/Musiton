//! Headless tests of the piano roll (no window, no GPU).

use egui::{Pos2, RawInput, Rect};
use musiton_core::ids::{ClipId, TrackId};
use musiton_core::{Tick, PPQ};
use musiton_project::{Clip, Edit, MidiClip, Project, Track, TrackKind};
use musiton_ui::piano_roll::{Lane, PianoRoll};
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
            link: None,
            accompany: None,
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
    roll.lane = Lane::Cc(1);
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
    roll.lane = Lane::Velocity;
    assert!(drag(&ctx, &mut roll, &p, egui::PointerButton::Primary, stroke).is_none());
}

#[test]
fn dragging_in_a_lane_sets_what_belongs_to_the_note() {
    let ctx = egui::Context::default();
    let mut p = project();
    if let Clip::Midi(m) = &mut p.tracks[0].clips[0] {
        m.notes.push(musiton_project::Note {
            pitch: 60,
            velocity: 77,
            start: Tick(0),
            length: Tick(PPQ),
            channel: 0,
            lyric: Default::default(),
            bend: Default::default(),
            skip: 0,
            shade: Default::default(),
        });
    }
    let mut roll = PianoRoll::default();
    roll.open(TrackId(1), ClipId(2));
    roll.lane = Lane::Chance;
    frame(&ctx, &mut roll, &p, vec![]);
    // The bar stands at the left end of the lane: look for it.
    let found = (0..200).step_by(4).find_map(|x| {
        let x = x as f32;
        let stroke = (Pos2::new(x, 850.0), Pos2::new(x, 860.0));
        drag(&ctx, &mut roll, &p, egui::PointerButton::Primary, stroke)
    });
    let clip = found.expect("no bar in the lane");
    assert!(
        (20..90).contains(&clip.notes[0].skip),
        "{}",
        clip.notes[0].skip
    );
    assert_eq!(clip.notes[0].velocity, 77);
    for lane in [Lane::Pan, Lane::Filter] {
        roll.lane = lane;
        let found = (0..200).step_by(4).find_map(|x| {
            let x = x as f32;
            let stroke = (Pos2::new(x, 850.0), Pos2::new(x, 885.0));
            drag(&ctx, &mut roll, &p, egui::PointerButton::Primary, stroke)
        });
        let shade = found.expect("no bar in the lane").notes[0].shade;
        let (moved, other) = match lane {
            Lane::Pan => (shade.pan, shade.tone),
            _ => (shade.tone, shade.pan),
        };
        assert!(moved < -40 && other == 0, "{shade:?}");
    }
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
            lyric: Default::default(),
            bend: Default::default(),
            skip: 0,
            shade: Default::default(),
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

/// The notes of the clip edit in `actions`, if there is one.
fn edited(actions: Vec<UiAction>) -> Option<MidiClip> {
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

fn set_notes(p: &mut Project, new: &[(i64, i64, u8)]) {
    if let Clip::Midi(m) = &mut p.tracks[0].clips[0] {
        m.notes = new
            .iter()
            .map(|&(start, length, pitch)| musiton_project::Note {
                pitch,
                velocity: 100,
                start: Tick(start),
                length: Tick(length),
                channel: 0,
                lyric: Default::default(),
                bend: Default::default(),
                skip: 0,
                shade: Default::default(),
            })
            .collect();
    }
}

#[test]
fn a_line_keeps_its_start_while_the_view_scrolls_and_its_end_when_the_finger_lifts() {
    let p = project();
    let (ctx, mut roll) = opened(&p);
    press(&ctx, &mut roll, &p, egui::Key::N);
    let (a, b) = (Pos2::new(300.0, 500.0), Pos2::new(600.0, 500.0));
    let level = drag(&ctx, &mut roll, &p, LEFT, (a, b)).expect("no line");
    let first = notes(&level)[0];
    let moved = egui::Event::PointerMoved;
    frame(&ctx, &mut roll, &p, vec![moved(a), button(a, LEFT, true)]);
    frame(&ctx, &mut roll, &p, vec![moved(b)]);
    // Three rows up with the wheel.
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, 36.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: egui::Modifiers::NONE,
    };
    frame(&ctx, &mut roll, &p, vec![wheel]);
    for _ in 0..30 {
        frame(&ctx, &mut roll, &p, vec![moved(b)]);
    }
    // A touch ends with the button and the position gone in one frame.
    let up = vec![button(b, LEFT, false), egui::Event::PointerGone];
    let line = edited(frame(&ctx, &mut roll, &p, up)).expect("no line");
    let got = notes(&line);
    assert_eq!(got[0], first, "the start stays");
    assert_eq!(
        got.len(),
        level.notes.len(),
        "the end is where the finger was"
    );
    assert!(got[got.len() - 1].2 > first.2, "scrolled up: {got:?}");
}

#[test]
fn a_single_click_with_line_stays_in_the_key_and_a_right_drag_draws_nothing() {
    let mut p = project();
    let key = musiton_core::scale::KeyMark {
        tick: Tick(0),
        root: 0,
        scale: 0,
    };
    p.keys = vec![key].into();
    let (ctx, mut roll) = opened(&p);
    press(&ctx, &mut roll, &p, egui::Key::N);
    // Twelve rows are every key once.
    for row in 0..12 {
        let at = Pos2::new(400.0, 400.0 + 12.0 * row as f32);
        let clicked = drag(&ctx, &mut roll, &p, LEFT, (at, at)).expect("no note");
        assert_eq!(clicked.notes.len(), 1);
        assert!(key.scale().unwrap().contains(clicked.notes[0].pitch));
    }
    let row = (Pos2::new(200.0, 400.0), Pos2::new(500.0, 400.0));
    let right = egui::PointerButton::Secondary;
    assert!(drag(&ctx, &mut roll, &p, right, row).is_none());
}

#[test]
fn after_undoing_a_cut_the_old_selection_is_gone() {
    let mut p = project();
    let (ctx, mut roll) = opened(&p);
    let before = [(0, PPQ, 60), (PPQ, PPQ, 62)];
    set_notes(&mut p, &before);
    frame(&ctx, &mut roll, &p, vec![]);
    let cut = edited(press(&ctx, &mut roll, &p, egui::Key::C)).expect("nothing cut");
    assert_eq!(cut.notes.len(), 8);
    p.tracks[0].clips[0] = Clip::Midi(cut);
    // The pieces are selected: cutting on finds nothing long enough.
    assert!(press(&ctx, &mut roll, &p, egui::Key::C).is_empty());
    set_notes(&mut p, &before);
    let again = edited(press(&ctx, &mut roll, &p, egui::Key::C)).expect("nothing cut");
    assert_eq!(again.notes.len(), 8, "both notes, not a leftover selection");
}

#[test]
fn alt_dragging_a_note_end_stretches_the_phrase() {
    let mut p = project();
    let (ctx, mut roll) = opened(&p);
    // Find the row of C4 by drawing there.
    let at = Pos2::new(400.0, 400.0);
    let row = drag(&ctx, &mut roll, &p, LEFT, (at, at))
        .expect("no note")
        .notes[0]
        .pitch;
    set_notes(&mut p, &[(0, 960, row), (960, 960, row)]);
    let all = |pressed| egui::Event::Key {
        key: egui::Key::A,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::COMMAND,
    };
    let state = |alt| egui::Modifiers {
        alt,
        ..egui::Modifiers::NONE
    };
    let mut run = |mut events: Vec<egui::Event>, modifiers| {
        let mut actions = Vec::new();
        events.insert(0, egui::Event::ModifiersChanged(modifiers));
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 900.0))),
            events,
            ..RawInput::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default_margins().show(ui, |ui| actions = roll.ui(ui, &p));
        });
        out.textures_delta.clear();
        actions
    };
    let moved = egui::Event::PointerMoved;
    run(vec![moved(at)], state(false));
    run(vec![all(true), all(false)], egui::Modifiers::COMMAND);
    // The grid starts right of the keyboard; 0.12 px per tick: two beats are 230 px.
    let left = 8.0 + 44.0;
    let end = Pos2::new(left + 1_920.0 * 0.12 - 2.0, 400.0);
    let to = end - egui::vec2(960.0 * 0.12, 0.0);
    run(vec![moved(end), button(end, LEFT, true)], state(true));
    run(vec![moved(end - egui::vec2(20.0, 0.0))], state(true));
    run(vec![moved(to)], state(true));
    let clip = edited(run(vec![button(to, LEFT, false)], state(true))).expect("no stretch");
    assert_eq!(notes(&clip), [(0, 480, row), (480, 480, row)]);
}

/// Runs one frame; returns its actions and where each text was drawn.
fn frame_texts(
    ctx: &egui::Context,
    roll: &mut PianoRoll,
    p: &Project,
    events: Vec<egui::Event>,
) -> (Vec<UiAction>, Vec<(String, Pos2)>) {
    let mut actions = Vec::new();
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 900.0))),
        events,
        ..RawInput::default()
    };
    let out = ctx.run_ui(input, |ui| {
        egui::CentralPanel::default_margins().show(ui, |ui| {
            actions = roll.ui(ui, p);
        });
    });
    let texts = out
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => {
                Some((t.galley.text().to_owned(), t.pos + t.galley.size() / 2.0))
            }
            _ => None,
        })
        .collect();
    (actions, texts)
}

/// Presses and releases `which` at `at` in two frames; returns the second frame's actions.
fn click_at(
    ctx: &egui::Context,
    roll: &mut PianoRoll,
    p: &Project,
    at: Pos2,
    which: egui::PointerButton,
) -> Vec<UiAction> {
    let down = vec![egui::Event::PointerMoved(at), button(at, which, true)];
    frame(ctx, roll, p, down);
    frame(ctx, roll, p, vec![button(at, which, false)])
}

#[test]
fn a_right_click_on_an_empty_spot_opens_the_notes_menu() {
    let mut p = project();
    // Two notes off the grid.
    set_notes(&mut p, &[(10, PPQ, 60), (500, PPQ, 64)]);
    let (ctx, mut roll) = opened(&p);
    let quantize = |texts: &[(String, Pos2)]| {
        texts
            .iter()
            .find(|(t, _)| t == "Quantize")
            .map(|(_, at)| *at)
    };
    let (_, texts) = frame_texts(&ctx, &mut roll, &p, vec![]);
    assert!(
        quantize(&texts).is_none(),
        "the menu is open from the start"
    );
    let right = egui::PointerButton::Secondary;
    assert!(click_at(&ctx, &mut roll, &p, Pos2::new(1200.0, 150.0), right).is_empty());
    let (_, texts) = frame_texts(&ctx, &mut roll, &p, vec![]);
    let at = quantize(&texts).expect("the menu shows no Quantize");
    let quantized =
        edited(click_at(&ctx, &mut roll, &p, at, LEFT)).expect("Quantize in the menu made no edit");
    assert!(quantized.notes.iter().all(|n| n.start.0 % 240 == 0));
    // The menu closed.
    let (_, texts) = frame_texts(&ctx, &mut roll, &p, vec![]);
    assert!(quantize(&texts).is_none());
}

#[test]
fn the_click_that_closes_the_right_click_menu_draws_nothing() {
    let p = project();
    let (ctx, mut roll) = opened(&p);
    let right = egui::PointerButton::Secondary;
    click_at(&ctx, &mut roll, &p, Pos2::new(1200.0, 150.0), right);
    let (_, texts) = frame_texts(&ctx, &mut roll, &p, vec![]);
    assert!(texts.iter().any(|(t, _)| t == "Quantize"), "no menu");
    // Draw is the tool: this click would add a note.
    let away = Pos2::new(300.0, 400.0);
    assert!(edited(click_at(&ctx, &mut roll, &p, away, LEFT)).is_none());
    let (_, texts) = frame_texts(&ctx, &mut roll, &p, vec![]);
    assert!(
        !texts.iter().any(|(t, _)| t == "Quantize"),
        "the menu stayed"
    );
    // The next click draws again.
    assert!(edited(click_at(&ctx, &mut roll, &p, away, LEFT)).is_some());
}

#[test]
fn a_click_on_the_bar_numbers_moves_the_song_position() {
    let mut p = project();
    if let Clip::Midi(m) = &mut p.tracks[0].clips[0] {
        m.start = Tick(16 * PPQ);
    }
    let (ctx, mut roll) = opened(&p);
    // The ruler lies between the toolbar and the notes, whose first row is found by
    // clicking: the first height that answers with a position is the ruler.
    let at = |ctx: &egui::Context, roll: &mut PianoRoll, y: f32| {
        let pos = Pos2::new(52.0 + 0.12 * 1000.0, y);
        frame(
            ctx,
            roll,
            &p,
            vec![egui::Event::PointerMoved(pos), button(pos, LEFT, true)],
        );
        let mut actions = frame(ctx, roll, &p, vec![button(pos, LEFT, false)]);
        actions.extend(frame(ctx, roll, &p, vec![]));
        actions.into_iter().find_map(|a| match a {
            UiAction::Locate(t) => Some(t.0),
            _ => None,
        })
    };
    let found = (20..80)
        .step_by(4)
        .find_map(|y| at(&ctx, &mut roll, y as f32));
    // 1000 ticks into the clip, on the 1/16 grid, counted from the song's start.
    assert_eq!(found, Some(16 * PPQ + 960));
}

#[test]
fn typed_lyrics_go_under_the_notes_and_are_one_undo_step() {
    let mut p = project();
    let note = |k: i64| musiton_project::Note {
        pitch: 60,
        velocity: 100,
        start: Tick(k * PPQ),
        length: Tick(PPQ),
        channel: 0,
        lyric: Default::default(),
        bend: Default::default(),
        skip: 0,
        shade: Default::default(),
    };
    if let Clip::Midi(m) = &mut p.tracks[0].clips[0] {
        m.notes = vec![note(0), note(1)];
    }
    let (ctx, mut roll) = opened(&p);
    roll.show_lyrics();
    frame(&ctx, &mut roll, &p, vec![]);
    let mut undo = musiton_project::UndoStack::default();
    for c in "la-la oh".chars() {
        for a in frame(&ctx, &mut roll, &p, vec![egui::Event::Text(c.into())]) {
            if let UiAction::Edit { edit, merge } = a {
                undo.perform(&mut p, edit, merge).unwrap();
            }
        }
    }
    let shown = |p: &Project| match &p.tracks[0].clips[0] {
        Clip::Midi(m) => (m.notes.iter())
            .map(|n| n.lyric.shown())
            .collect::<Vec<_>>(),
        Clip::Audio(_) => Vec::new(),
    };
    assert_eq!(shown(&p), ["la-", "la"]);
    undo.undo(&mut p).unwrap();
    assert_eq!(shown(&p), ["", ""]);
}

/// Key and rectangle of a note over the first two beats in a row well inside the view.
fn long_note(p: &mut Project, ctx: &egui::Context, roll: &mut PianoRoll) -> (u8, Rect) {
    let at = Pos2::new(400.0, 402.0);
    let drawn = drag(ctx, roll, p, LEFT, (at, at)).expect("no note");
    let row = drawn.notes[0].pitch;
    let top = (380..=402).find(|y| {
        let at = Pos2::new(400.0, *y as f32);
        drag(ctx, roll, p, LEFT, (at, at)).is_some_and(|c| c.notes[0].pitch == row)
    });
    set_notes(p, &[(0, 2 * PPQ, row)]);
    // The grid starts right of the keyboard; 0.12 px per tick, 12 px per key.
    let left_top = Pos2::new(8.0 + 44.0, top.expect("no row") as f32);
    (
        row,
        Rect::from_min_size(left_top, egui::vec2(1_920.0 * 0.12, 12.0)),
    )
}

#[test]
fn a_right_click_on_a_note_offers_shapes_and_shift_deletes_it() {
    let mut p = project();
    let (ctx, mut roll) = opened(&p);
    let (_, note) = long_note(&mut p, &ctx, &mut roll);
    let right = egui::PointerButton::Secondary;
    assert!(click_at(&ctx, &mut roll, &p, note.center(), right).is_empty());
    let (_, texts) = frame_texts(&ctx, &mut roll, &p, vec![]);
    let find = |texts: &[(String, Pos2)], name: &str| {
        let found = texts.iter().find(|(t, _)| t == name);
        found.unwrap_or_else(|| panic!("no {name} in the menu")).1
    };
    assert!(!texts.iter().any(|(t, _)| t == "Quantize"));
    let at = find(&texts, "Slide up into it");
    let slide = edited(click_at(&ctx, &mut roll, &p, at, LEFT)).expect("no slide");
    let bend = slide.notes[0].bend;
    assert_eq!((bend.curve(0.0), bend.curve(1.0)), (-2.0, 0.0));
    p.tracks[0].clips[0] = Clip::Midi(slide);

    // Vibrato on top keeps the slide; "Straight again" takes both away.
    frame(&ctx, &mut roll, &p, vec![]);
    for (name, plain) in [("Vibrato", false), ("Straight again", true)] {
        click_at(&ctx, &mut roll, &p, note.center(), right);
        let (_, texts) = frame_texts(&ctx, &mut roll, &p, vec![]);
        let clip = edited(click_at(&ctx, &mut roll, &p, find(&texts, name), LEFT));
        let clip = clip.unwrap_or_else(|| panic!("{name} did nothing"));
        let bend = clip.notes[0].bend;
        assert_eq!(bend.is_plain(), plain);
        assert_eq!(bend.curve(0.0), if plain { 0.0 } else { -2.0 });
        p.tracks[0].clips[0] = Clip::Midi(clip);
        frame(&ctx, &mut roll, &p, vec![]);
    }

    let shift = egui::Modifiers::SHIFT;
    let press = |pressed| {
        vec![
            egui::Event::ModifiersChanged(shift),
            egui::Event::PointerMoved(note.center()),
            egui::Event::PointerButton {
                pos: note.center(),
                button: right,
                pressed,
                modifiers: shift,
            },
        ]
    };
    frame(&ctx, &mut roll, &p, press(true));
    let clip = edited(frame(&ctx, &mut roll, &p, press(false))).expect("nothing deleted");
    assert!(clip.notes.is_empty());
}

#[test]
fn the_pitch_tool_draws_moves_and_removes_points_of_a_note() {
    let mut p = project();
    let (ctx, mut roll) = opened(&p);
    let (row, note) = long_note(&mut p, &ctx, &mut roll);
    press(&ctx, &mut roll, &p, egui::Key::I);
    let mut commit = |roll: &mut PianoRoll, clip: Option<MidiClip>| {
        let clip = clip.expect("no edit");
        assert_eq!(notes(&clip), [(0, 2 * PPQ, row)], "the note itself stays");
        p.tracks[0].clips[0] = Clip::Midi(clip.clone());
        frame(&ctx, roll, &p, vec![]);
        let bend = clip.notes[0].bend;
        (bend, p.clone())
    };
    let points = |b: musiton_core::bend::NoteBend| -> Vec<(u16, i16)> {
        b.points().iter().map(|p| (p.at, p.cents)).collect()
    };
    let p0 = project_with(&[(0, 2 * PPQ, row)]);
    // From the middle of the note two keys up: a new point there, the ends stay on the key.
    let up = note.center() - egui::vec2(0.0, 24.0);
    let clip = drag(&ctx, &mut roll, &p0, LEFT, (note.center(), up));
    let (bend, p1) = commit(&mut roll, clip);
    let drawn = points(bend);
    assert_eq!((drawn[0], drawn[2]), ((0, 0), (1_000, 0)), "{drawn:?}");
    assert!(
        (495..=505).contains(&drawn[1].0) && drawn[1].1 == 200,
        "{drawn:?}"
    );
    // The point again, to the right and down below the key.
    let to = note.center() + egui::vec2(57.6, 12.0);
    let clip = drag(&ctx, &mut roll, &p1, LEFT, (up, to));
    let (bend, p2) = commit(&mut roll, clip);
    let moved = points(bend);
    assert_eq!(moved.len(), 3, "{moved:?}");
    assert!(
        (745..=755).contains(&moved[1].0) && moved[1].1 == -100,
        "{moved:?}"
    );
    // A right-click takes it away again.
    let right = egui::PointerButton::Secondary;
    let clip = edited(click_at(&ctx, &mut roll, &p2, to, right));
    let (bend, p3) = commit(&mut roll, clip);
    assert!(bend.is_plain());
    // Beside the notes nothing is drawn.
    let away = Pos2::new(700.0, 600.0);
    assert!(drag(&ctx, &mut roll, &p3, LEFT, (away, away)).is_none());
}

fn project_with(notes: &[(i64, i64, u8)]) -> Project {
    let mut p = project();
    set_notes(&mut p, notes);
    p
}

#[test]
fn the_pitch_tool_takes_the_nearest_of_neighbouring_notes() {
    let mut p = project();
    let (ctx, mut roll) = opened(&p);
    let (row, note) = long_note(&mut p, &ctx, &mut roll);
    press(&ctx, &mut roll, &p, egui::Key::I);
    let p = project_with(&[(0, 2 * PPQ, row), (0, 2 * PPQ, row + 1)]);
    frame(&ctx, &mut roll, &p, vec![]);
    // Near the upper edge of the lower note: its neighbour is in reach too.
    let at = note.center() - egui::vec2(0.0, 5.0);
    let clip = drag(&ctx, &mut roll, &p, LEFT, (at, at - egui::vec2(0.0, 24.0)));
    let clip = clip.expect("no curve");
    assert!(!clip.notes[0].bend.is_plain());
    assert!(clip.notes[1].bend.is_plain());
}

#[test]
fn a_clip_follows_the_chords_from_the_notes_menu_and_is_kept_with_a_button() {
    let mut p = project();
    let mut undo = musiton_project::UndoStack::new();
    let (ctx, mut roll) = opened(&p);
    let find = |texts: &[(String, Pos2)], name: &str| {
        let found = texts.iter().find(|(t, _)| t == name);
        found.unwrap_or_else(|| panic!("no {name}")).1
    };
    // A second clip has the chord the lane is filled from.
    if let Clip::Midi(m) = &p.tracks[0].clips[0].clone() {
        let mut other = m.clone();
        other.id = ClipId(3);
        p.tracks[0].clips.push(Clip::Midi(other));
    }
    set_notes(&mut p, &[]);
    let chord = project_with(&[(0, 4 * PPQ, 57), (0, 4 * PPQ, 60), (0, 4 * PPQ, 64)]);
    if let (Clip::Midi(to), Clip::Midi(from)) =
        (&mut p.tracks[0].clips[1], &chord.tracks[0].clips[0])
    {
        to.notes.clone_from(&from.notes);
    }
    for name in ["Notes", "Follow the chords", "Bass"] {
        let (_, texts) = frame_texts(&ctx, &mut roll, &p, vec![]);
        // Submenu buttons have an arrow of their own.
        let actions = click_at(&ctx, &mut roll, &p, find(&texts, name), LEFT);
        for a in actions {
            if let UiAction::Edit { edit, merge } = a {
                undo.perform(&mut p, edit, merge).unwrap();
            }
        }
    }
    assert_eq!(p.chords[0].name(), "Am");
    let clip = |p: &Project| match &p.tracks[0].clips[0] {
        Clip::Midi(m) => m.clone(),
        Clip::Audio(_) => panic!("audio"),
    };
    assert_eq!(clip(&p).notes[0].pitch % 12, 9);
    assert!(clip(&p).accompany.is_some());
    // One undo step for chords and notes.
    assert_eq!(undo.history().0.len(), 1);

    frame(&ctx, &mut roll, &p, vec![]);
    let (_, texts) = frame_texts(&ctx, &mut roll, &p, vec![]);
    let at = find(&texts, "Keep as my notes");
    click_at(&ctx, &mut roll, &p, Pos2::new(1500.0, 5.0), LEFT);
    let kept = edited(click_at(&ctx, &mut roll, &p, at, LEFT)).expect("not kept");
    assert_eq!((kept.accompany, kept.notes), (None, clip(&p).notes));
}
