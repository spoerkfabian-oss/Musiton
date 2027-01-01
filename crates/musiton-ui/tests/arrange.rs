//! Headless tests of the arrangement view (no window, no GPU).

use std::time::Instant;

use egui::{Pos2, RawInput, Rect};
use musiton_core::ids::TrackId;
use musiton_project::{Edit, Project, Track, UndoStack};
use musiton_ui::arrange::{Arrange, ArrangeInput};
use musiton_ui::UiAction;

fn project_with_tracks(n: u64) -> Project {
    let mut p = Project::default();
    for i in 0..n {
        let id = TrackId(p.alloc_id());
        p.tracks.push(Track {
            id,
            name: format!("Track {i}"),
            ..Track::default()
        });
    }
    p
}

fn input(events: Vec<egui::Event>) -> RawInput {
    RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 900.0))),
        events,
        ..RawInput::default()
    }
}

fn frame(
    ctx: &egui::Context,
    arrange: &mut Arrange,
    p: &mut Project,
    events: Vec<egui::Event>,
) -> Vec<UiAction> {
    let mut actions = Vec::new();
    let mut out = ctx.run_ui(input(events), |ui| {
        egui::CentralPanel::default_margins().show(ui, |ui| {
            let peaks = Default::default();
            let targets = Default::default();
            let levels = Default::default();
            let tempos = Default::default();
            let input = ArrangeInput {
                playhead: Some(1234.0),
                playing: true,
                peaks: &peaks,
                auto_targets: &targets,
                levels: &levels,
                file_tempo: &tempos,
            };
            actions = arrange.ui(ui, p, &input);
        });
    });
    out.textures_delta.clear();
    actions
}

/// The track whose header is at height `y` (found by clicking on it).
fn track_at(ctx: &egui::Context, a: &mut Arrange, p: &mut Project, y: f32) -> Option<TrackId> {
    let pos = Pos2::new(60.0, y);
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    a.selected = None;
    frame(
        ctx,
        a,
        p,
        vec![egui::Event::PointerMoved(pos), button(true)],
    );
    frame(ctx, a, p, vec![button(false)]);
    a.selected
}

#[test]
fn rows_are_exactly_one_row_height_apart() {
    let mut p = project_with_tracks(12);
    let (ctx, mut a) = (egui::Context::default(), Arrange::default());
    frame(&ctx, &mut a, &mut p, vec![]);
    let first = Some(p.tracks[0].id);
    let top = (0..200)
        .map(|y| y as f32)
        .find(|y| track_at(&ctx, &mut a, &mut p, *y) == first)
        .expect("the first track is there");
    for (k, id) in p.clone().tracks.iter().enumerate() {
        let y = top + (k as f32 + 0.1) * musiton_ui::prefs::Prefs::default().track_height;
        assert_eq!(track_at(&ctx, &mut a, &mut p, y), Some(id.id), "row {k}");
    }
}

#[test]
fn fifty_tracks_render_well_within_a_60fps_frame() {
    let ctx = egui::Context::default();
    let mut p = project_with_tracks(50);
    let mut arrange = Arrange::new();
    // Warm-up (font atlas etc.).
    for _ in 0..5 {
        frame(&ctx, &mut arrange, &mut p, vec![]);
    }
    let frames = 60;
    let start = Instant::now();
    for _ in 0..frames {
        let mut out = ctx.run_ui(input(vec![]), |ui| {
            egui::CentralPanel::default_margins().show(ui, |ui| {
                let peaks = Default::default();
                let targets = Default::default();
                let levels = p.tracks.iter().map(|t| (t.id, [0.3, 0.2])).collect();
                let tempos = Default::default();
                let input = ArrangeInput {
                    playhead: Some(1234.0),
                    playing: true,
                    peaks: &peaks,
                    auto_targets: &targets,
                    levels: &levels,
                    file_tempo: &tempos,
                };
                arrange.ui(ui, &mut p, &input);
            });
        });
        out.textures_delta.clear();
        let _ = ctx.tessellate(out.shapes, out.pixels_per_point);
    }
    let per_frame = start.elapsed() / frames;
    eprintln!("arrange with 50 tracks: {per_frame:?} per frame (layout + tessellation)");
    // 60 fps = 16.7 ms for everything incl. GPU; UI-side work must stay far below.
    assert!(per_frame.as_secs_f64() < 0.008, "too slow: {per_frame:?}");
}

#[test]
fn ctrl_t_adds_track_and_delete_removes_it_with_undo() {
    let ctx = egui::Context::default();
    let mut p = Project::default();
    let mut undo = UndoStack::new();
    let mut arrange = Arrange::new();
    frame(&ctx, &mut arrange, &mut p, vec![]);
    let key = |k, m| egui::Event::Key {
        key: k,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: m,
    };
    for a in frame(
        &ctx,
        &mut arrange,
        &mut p,
        vec![key(egui::Key::T, egui::Modifiers::COMMAND)],
    ) {
        if let UiAction::Edit { edit, merge } = a {
            undo.perform(&mut p, edit, merge).unwrap();
        }
    }
    assert_eq!(p.tracks.len(), 1);
    assert_eq!(p.tracks[0].name, "Audio 1");
    assert_eq!(arrange.selected, Some(p.tracks[0].id));

    let actions = frame(
        &ctx,
        &mut arrange,
        &mut p,
        vec![key(egui::Key::Delete, egui::Modifiers::NONE)],
    );
    assert!(matches!(
        actions.as_slice(),
        [UiAction::Edit {
            edit: Edit::RemoveTrack { .. },
            ..
        }]
    ));
    for a in actions {
        if let UiAction::Edit { edit, merge } = a {
            undo.perform(&mut p, edit, merge).unwrap();
        }
    }
    assert!(p.tracks.is_empty());
    undo.undo(&mut p).unwrap();
    assert_eq!(p.tracks.len(), 1);
}

#[test]
fn clicking_the_ruler_locates_to_snapped_position() {
    let ctx = egui::Context::default();
    let mut p = project_with_tracks(2);
    let mut arrange = Arrange::new();
    frame(&ctx, &mut arrange, &mut p, vec![]);
    // Ruler sits just below the toolbar; click ~1.4 bars in (default zoom 120 px/bar).
    let x = 8.0 + musiton_ui::arrange::HEADER_WIDTH + 1.4 * 120.0;
    let mut found = None;
    for y in (20..80).step_by(4) {
        let pos = Pos2::new(x, y as f32);
        let press = egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        };
        let release = egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        };
        frame(
            &ctx,
            &mut arrange,
            &mut p,
            vec![egui::Event::PointerMoved(pos), press],
        );
        let actions = frame(&ctx, &mut arrange, &mut p, vec![release]);
        if let Some(UiAction::Locate(t)) = actions.into_iter().next() {
            found = Some(t);
            break;
        }
    }
    // Default snap is "Bar": 1.4 bars rounds to bar 2 (tick 3840).
    assert_eq!(found, Some(musiton_core::Tick(3840)));
}

#[test]
fn clicking_a_lane_in_automation_view_adds_a_point() {
    let ctx = egui::Context::default();
    let mut p = project_with_tracks(1);
    let mut arrange = Arrange::new();
    arrange.automation_view = true;
    let click = |ctx: &egui::Context, arrange: &mut Arrange, p: &mut Project, pos: Pos2| {
        let mk = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(
            ctx,
            arrange,
            p,
            vec![egui::Event::PointerMoved(pos), mk(true)],
        );
        frame(ctx, arrange, p, vec![mk(false)])
    };
    frame(&ctx, &mut arrange, &mut p, vec![]);
    let mut got = None;
    // The first track row starts below toolbar and ruler; probe downwards.
    for y in (60..140).step_by(6) {
        let x = 8.0 + musiton_ui::arrange::HEADER_WIDTH + 2.0 * 120.0;
        for a in click(&ctx, &mut arrange, &mut p, Pos2::new(x, y as f32)) {
            if let UiAction::Edit {
                edit: Edit::SetAutomation { lanes, .. },
                ..
            } = a
            {
                got = Some(lanes);
            }
        }
        if got.is_some() {
            break;
        }
    }
    let lanes = got.expect("no automation edit");
    assert_eq!(lanes.len(), 1);
    assert_eq!(lanes[0].target, musiton_project::ParamTarget::Volume);
    assert_eq!(lanes[0].points.len(), 1);
    // Snap is "Bar": two bars in → tick 7680.
    assert_eq!(lanes[0].points[0].tick, musiton_core::Tick(7680));
}

#[test]
fn other_lanes_with_points_get_their_own_editable_row() {
    use musiton_core::Tick;
    use musiton_project::{AutoMode, AutoPoint, AutomationLane, ParamTarget};
    let ctx = egui::Context::default();
    let mut p = project_with_tracks(1);
    let point = |tick| AutoPoint {
        tick: Tick(tick),
        value: 0.5,
        curve: 0.0,
    };
    p.tracks[0].automation.push(AutomationLane {
        target: ParamTarget::Pan,
        points: vec![point(0), point(960)],
        mode: AutoMode::Read,
    });
    let mut arrange = Arrange::new();
    arrange.automation_view = true;
    frame(&ctx, &mut arrange, &mut p, vec![]);
    let x = 8.0 + musiton_ui::arrange::HEADER_WIDTH + 2.0 * 120.0;
    let mut pan_edit_y = None;
    let mut volume_edit_y = None;
    for y in (60..200).step_by(6) {
        let pos = Pos2::new(x, y as f32);
        let mk = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(
            &ctx,
            &mut arrange,
            &mut p,
            vec![egui::Event::PointerMoved(pos), mk(true)],
        );
        for a in frame(&ctx, &mut arrange, &mut p, vec![mk(false)]) {
            if let UiAction::Edit {
                edit: Edit::SetAutomation { lanes, .. },
                ..
            } = a
            {
                let pan = lanes.iter().find(|l| l.target == ParamTarget::Pan).unwrap();
                if pan.points.len() == 3 {
                    pan_edit_y.get_or_insert(y);
                } else if lanes.iter().any(|l| l.target == ParamTarget::Volume) {
                    volume_edit_y.get_or_insert(y);
                }
            }
        }
    }
    // The volume lane is drawn over the clips, the pan lane in the row below it.
    let (v, pan) = (
        volume_edit_y.expect("volume row"),
        pan_edit_y.expect("pan row"),
    );
    assert!(pan > v, "pan row {pan} should be below volume row {v}");
}

#[test]
fn dragging_on_empty_lane_space_selects_clips_in_the_rectangle() {
    use musiton_core::ids::ClipId;
    use musiton_core::{Tick, PPQ};
    use musiton_project::{Clip, MidiClip, TrackKind};
    let ctx = egui::Context::default();
    let mut p = project_with_tracks(2);
    let bar = 4 * PPQ;
    for (t, ids) in [(0, [10, 11]), (1, [20, 21])] {
        p.tracks[t].kind = TrackKind::Instrument;
        for (k, id) in ids.into_iter().enumerate() {
            p.tracks[t].clips.push(Clip::Midi(MidiClip {
                id: ClipId(id),
                start: Tick(k as i64 * 4 * bar),
                length: Tick(bar),
                notes: Vec::new(),
                cc: Vec::new(),
                link: None,
                accompany: None,
            }));
        }
    }
    let mut arrange = Arrange::new();
    arrange.follow = false;
    frame(&ctx, &mut arrange, &mut p, vec![]);
    let lane_x = 8.0 + musiton_ui::arrange::HEADER_WIDTH;
    let px_bar = 120.0;
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    // Find the first track's row by clicking its first clip.
    let mut row0 = None;
    for y in (60..160).step_by(4) {
        let pos = Pos2::new(lane_x + 0.5 * px_bar, y as f32);
        frame(
            &ctx,
            &mut arrange,
            &mut p,
            vec![egui::Event::PointerMoved(pos), button(pos, true)],
        );
        frame(&ctx, &mut arrange, &mut p, vec![button(pos, false)]);
        if arrange.selected_clips.contains(&ClipId(10)) {
            row0 = Some(y as f32);
            break;
        }
    }
    let y0 = row0.expect("first track row");
    // Drag from empty space (bar 3, track 1) up-left to bar 1.5 on track 0.
    let start = Pos2::new(
        lane_x + 2.5 * px_bar,
        y0 + musiton_ui::prefs::Prefs::default().track_height + 20.0,
    );
    let end = Pos2::new(lane_x + 0.5 * px_bar, y0);
    frame(
        &ctx,
        &mut arrange,
        &mut p,
        vec![egui::Event::PointerMoved(start), button(start, true)],
    );
    for k in 1..=5 {
        let t = k as f32 / 5.0;
        let pos = start + (end - start) * t;
        frame(
            &ctx,
            &mut arrange,
            &mut p,
            vec![egui::Event::PointerMoved(pos)],
        );
    }
    frame(&ctx, &mut arrange, &mut p, vec![button(end, false)]);
    frame(&ctx, &mut arrange, &mut p, vec![]);
    let mut got: Vec<u64> = arrange.selected_clips.iter().map(|c| c.0).collect();
    got.sort_unstable();
    assert_eq!(got, vec![10, 20]);
}

#[test]
fn tempo_lane_adds_points_and_toggles_ramps() {
    let ctx = egui::Context::default();
    let mut p = project_with_tracks(1);
    let mut arrange = Arrange::new();
    arrange.show_tempo = true;
    arrange.follow = false;
    frame(&ctx, &mut arrange, &mut p, vec![]);
    let x = 8.0 + musiton_ui::arrange::HEADER_WIDTH + 2.0 * 120.0;
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let click = |ctx: &egui::Context, a: &mut Arrange, p: &mut Project, pos: Pos2| {
        frame(
            ctx,
            a,
            p,
            vec![egui::Event::PointerMoved(pos), button(pos, true)],
        );
        frame(ctx, a, p, vec![button(pos, false)])
    };
    let tempo_edit = |actions: Vec<UiAction>| {
        actions.into_iter().find_map(|a| match a {
            UiAction::Edit {
                edit: Edit::SetTempo(map),
                ..
            } => Some(map),
            _ => None,
        })
    };
    // Probe down from the toolbar until a click lands in the tempo lane.
    let mut found = None;
    for y in (30..140).step_by(4) {
        let pos = Pos2::new(x, y as f32);
        if let Some(map) = tempo_edit(click(&ctx, &mut arrange, &mut p, pos)) {
            found = Some((map, pos));
            break;
        }
    }
    let (_, top) = found.expect("no tempo edit from clicking the tempo lane");
    // Click again in the middle of the lane, so the new tempo stays inside the lane's range.
    let pos = Pos2::new(x, top.y + 20.0);
    let map = tempo_edit(click(&ctx, &mut arrange, &mut p, pos)).expect("tempo edit");
    assert_eq!(map.points().len(), 2);
    // Snap is "Bar": two bars in → tick 7680.
    assert_eq!(map.points()[1].tick, musiton_core::Tick(7680));
    assert!(!map.points()[1].ramp);
    p.tempo = map;

    // Double-click the new point: it becomes a ramp start (its index 1 is the last point,
    // so add a third point first; a last point cannot ramp).
    let later = Pos2::new(x + 2.0 * 120.0, pos.y);
    p.tempo = tempo_edit(click(&ctx, &mut arrange, &mut p, later)).expect("second point");
    // Let time pass, so the clicks above do not count towards a triple-click.
    for _ in 0..40 {
        frame(&ctx, &mut arrange, &mut p, vec![]);
    }
    // The new point sits where it was clicked (the lane's BPM range did not change).
    let mut toggled = None;
    for _ in 0..2 {
        if let Some(map) = tempo_edit(click(&ctx, &mut arrange, &mut p, pos)) {
            toggled = Some(map);
        }
    }
    let map = toggled.expect("double-click did not edit the tempo");
    assert_eq!(map.points().len(), 3);
    assert!(
        map.points()[1].ramp,
        "double-click did not turn the ramp on"
    );
}

#[test]
fn swiping_over_a_take_row_comps_that_range() {
    use musiton_core::ids::{AssetId, ClipId};
    use musiton_core::{SamplePos, Tick, PPQ};
    use musiton_project::{AudioClip, Clip, UndoStack};
    let bar = 4 * PPQ;
    let ctx = egui::Context::default();
    let mut p = project_with_tracks(1);
    let take = |id, asset, muted| {
        Clip::Audio(AudioClip {
            id: ClipId(id),
            asset: AssetId(asset),
            start: Tick(0),
            length: Tick(4 * bar),
            source_offset: SamplePos(0),
            muted,
            ..AudioClip::default()
        })
    };
    p.tracks[0].clips = vec![take(10, 1, true), take(11, 2, false)];
    let mut arrange = Arrange::new();
    arrange.show_takes = true;
    arrange.follow = false;
    frame(&ctx, &mut arrange, &mut p, vec![]);

    let lane_x = 8.0 + musiton_ui::arrange::HEADER_WIDTH;
    let px_bar = 120.0;
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    // Take 1 is the row right below the track: probe downwards for a swipe that comps.
    let mut done = None;
    for y in (80..260).step_by(8) {
        let from = Pos2::new(lane_x + 1.1 * px_bar, y as f32);
        let to = Pos2::new(lane_x + 1.9 * px_bar, y as f32);
        frame(
            &ctx,
            &mut arrange,
            &mut p,
            vec![egui::Event::PointerMoved(from), button(from, true)],
        );
        for k in 1..=6 {
            let pos = from + (to - from) * (k as f32 / 6.0);
            frame(
                &ctx,
                &mut arrange,
                &mut p,
                vec![egui::Event::PointerMoved(pos)],
            );
        }
        let mut actions = frame(&ctx, &mut arrange, &mut p, vec![button(to, false)]);
        actions.extend(frame(&ctx, &mut arrange, &mut p, vec![]));
        // A swipe on the track row itself moves the clip instead: keep probing until an
        // edit makes take 1 play in bar 2.
        for a in actions {
            let UiAction::Edit { edit, .. } = a else {
                continue;
            };
            let mut trial = p.clone();
            if UndoStack::default()
                .perform(&mut trial, edit, false)
                .is_ok()
                && musiton_project::comp::active_take(&trial.tracks[0], bar + bar / 2)
                    == Some(AssetId(1))
            {
                done = Some(trial);
            }
        }
        if done.is_some() {
            break;
        }
    }
    let p = done.expect("no comp edit from swiping over the take row");
    let t = &p.tracks[0];
    let plays = |tick: i64| musiton_project::comp::active_take(t, tick).map(|a| a.0);
    // Snap "Bar": the swipe from bar 2.1 to 2.9 rounds to bars 1…2 (ticks 3840…7680).
    assert_eq!(plays(bar / 2), Some(2));
    assert_eq!(plays(bar + bar / 2), Some(1));
    assert_eq!(plays(3 * bar), Some(2));
}

#[test]
fn a_key_flag_in_the_ruler_opens_the_key_popup() {
    let ctx = egui::Context::default();
    let mut p = project_with_tracks(1);
    p.keys = vec![musiton_core::scale::KeyMark {
        tick: musiton_core::Tick(3_840),
        root: 9,
        scale: 1,
    }]
    .into();
    let mut arrange = Arrange::new();
    arrange.follow = false;
    // The text shapes of a frame and the actions.
    let run = |arrange: &mut Arrange, p: &mut Project, events| {
        let mut actions = Vec::new();
        let mut out = ctx.run_ui(input(events), |ui| {
            egui::CentralPanel::default_margins().show(ui, |ui| {
                let peaks = Default::default();
                let targets = Default::default();
                let levels = Default::default();
                let tempos = Default::default();
                let input = ArrangeInput {
                    playhead: None,
                    playing: false,
                    peaks: &peaks,
                    auto_targets: &targets,
                    levels: &levels,
                    file_tempo: &tempos,
                };
                actions = arrange.ui(ui, p, &input);
            });
        });
        out.textures_delta.clear();
        let mut texts = Vec::new();
        for s in &out.shapes {
            if let egui::Shape::Text(t) = &s.shape {
                texts.push((t.galley.text().to_owned(), t.visual_bounding_rect()));
            }
        }
        (texts, actions)
    };
    let find = |texts: &[(String, Rect)], what: &str| {
        let hit = texts.iter().find(|(t, _)| t == what);
        hit.unwrap_or_else(|| panic!("no {what:?}")).1.center()
    };
    let click = |arrange: &mut Arrange, p: &mut Project, at: Pos2| {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut all = run(arrange, p, vec![egui::Event::PointerMoved(at)]).1;
        all.extend(run(arrange, p, vec![button(true)]).1);
        all.extend(run(arrange, p, vec![button(false)]).1);
        all
    };
    run(&mut arrange, &mut p, vec![]);
    let flag = find(&run(&mut arrange, &mut p, vec![]).0, "Am");
    assert!(click(&mut arrange, &mut p, flag).is_empty(), "no jump");
    run(&mut arrange, &mut p, vec![]);
    let texts = run(&mut arrange, &mut p, vec![]).0;
    click(&mut arrange, &mut p, find(&texts, "Dorian"));
    let actions = click(&mut arrange, &mut p, find(&texts, "OK"));
    let [UiAction::ChangeKeys(keys)] = actions.as_slice() else {
        panic!("{} actions", actions.len());
    };
    let names: Vec<_> = keys
        .marks()
        .iter()
        .map(|m| m.scale().unwrap().name())
        .collect();
    assert_eq!(names, ["A Dorian"]);
}

#[test]
fn linked_copies_by_dragging_shortcuts_and_paste() {
    use egui::{Event, Key, Modifiers};
    use musiton_core::ids::ClipId;
    use musiton_core::{Tick, PPQ};
    use musiton_project::{links, Clip, MidiClip, TrackKind};
    let ctx = egui::Context::default();
    let mut p = project_with_tracks(1);
    let bar = 4 * PPQ;
    p.tracks[0].kind = TrackKind::Instrument;
    let id = ClipId(p.alloc_id());
    p.tracks[0].clips.push(Clip::Midi(MidiClip {
        id,
        length: Tick(bar),
        ..MidiClip::default()
    }));
    let mut undo = UndoStack::new();
    let mut arrange = Arrange::new();
    arrange.follow = false;
    // One frame; its edits go into the song.
    let mut run = |p: &mut Project, arrange: &mut Arrange, mut events: Vec<_>, modifiers| {
        events.insert(0, Event::ModifiersChanged(modifiers));
        let mut actions = Vec::new();
        let mut out = ctx.run_ui(input(events), |ui| {
            egui::CentralPanel::default_margins().show(ui, |ui| {
                let (peaks, targets) = Default::default();
                let (levels, tempos) = Default::default();
                let input = ArrangeInput {
                    playhead: Some(8.0 * bar as f64),
                    playing: false,
                    peaks: &peaks,
                    auto_targets: &targets,
                    levels: &levels,
                    file_tempo: &tempos,
                };
                actions = arrange.ui(ui, p, &input);
            });
        });
        out.textures_delta.clear();
        for a in actions {
            if let UiAction::Edit { edit, merge } = a {
                undo.perform(p, edit, merge).unwrap();
            }
        }
    };
    let starts = |p: &Project| -> Vec<i64> {
        let clips = p.tracks[0].clips.iter();
        clips.map(|c| c.start().0 / bar).collect()
    };
    let linked = |p: &Project| {
        let clips = p.tracks[0].clips.iter();
        clips.filter(|c| links::is_linked(p, c)).count()
    };
    let button = |pos, pressed, modifiers| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers,
    };
    let key = |key, modifiers| Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    let none = Modifiers::NONE;
    run(&mut p, &mut arrange, vec![], none);
    let x = 8.0 + musiton_ui::arrange::HEADER_WIDTH + 60.0;
    let y = (60..160).step_by(4).map(|y| y as f32).find(|y| {
        let pos = Pos2::new(x, *y);
        let press = vec![Event::PointerMoved(pos), button(pos, true, none)];
        run(&mut p, &mut arrange, press, none);
        run(&mut p, &mut arrange, vec![button(pos, false, none)], none);
        arrange.selected_clips.contains(&id)
    });
    let at = Pos2::new(x, y.expect("the clip"));

    // Alt+drag, two bars to the right. Letting go where it began makes nothing.
    for (to, expected) in [(at, vec![0]), (at + egui::vec2(240.0, 0.0), vec![0, 2])] {
        let press = vec![Event::PointerMoved(at), button(at, true, Modifiers::ALT)];
        run(&mut p, &mut arrange, press, Modifiers::ALT);
        for pos in [at + egui::vec2(20.0, 0.0), to] {
            let moved = vec![Event::PointerMoved(pos)];
            run(&mut p, &mut arrange, moved, Modifiers::ALT);
        }
        let release = vec![button(to, false, Modifiers::ALT)];
        run(&mut p, &mut arrange, release, Modifiers::ALT);
        run(&mut p, &mut arrange, vec![], none);
        assert_eq!(starts(&p), expected);
    }
    assert_eq!(linked(&p), 2);
    // The copy is selected; one more after it.
    let shift = Modifiers::COMMAND | Modifiers::SHIFT;
    run(&mut p, &mut arrange, vec![key(Key::L, shift)], shift);
    assert_eq!(starts(&p), [0, 2, 3]);
    assert_eq!((linked(&p), arrange.selected_clips.len()), (3, 1));
    // Ctrl+D copies stay independent, Ctrl+Shift+V pastes a linked one at the playhead.
    let command = Modifiers::COMMAND;
    run(&mut p, &mut arrange, vec![Event::Copy], command);
    run(&mut p, &mut arrange, vec![key(Key::V, shift)], shift);
    assert_eq!((starts(&p), linked(&p)), (vec![0, 2, 3, 8], 4));
    // Shift+Insert (Windows) is a normal paste.
    run(
        &mut p,
        &mut arrange,
        vec![Event::Paste("x".into())],
        Modifiers::SHIFT,
    );
    assert_eq!((p.tracks[0].clips.len(), linked(&p)), (5, 4));
    p.tracks[0].clips.pop();
    arrange.selected_clips = [p.tracks[0].clips[3].id()].into_iter().collect();
    run(&mut p, &mut arrange, vec![key(Key::D, command)], command);
    assert_eq!((starts(&p), linked(&p)), (vec![0, 2, 3, 8, 9], 4));
    // Unlink one.
    arrange.selected_clips = [id].into_iter().collect();
    run(&mut p, &mut arrange, vec![key(Key::U, command)], command);
    assert_eq!(linked(&p), 3);
    assert_eq!(p.tracks[0].clips[0].link(), None);
}

#[test]
fn song_parts_show_under_the_ruler_jump_and_are_renamed() {
    let ctx = egui::Context::default();
    let mut p = project_with_tracks(1);
    let mut arrange = Arrange::new();
    arrange.follow = false;
    // One frame: its texts with their places, and the actions.
    let mut time = 0.0;
    let mut run = |p: &mut Project, events| {
        time += 0.05;
        let mut actions = Vec::new();
        let mut raw = input(events);
        raw.time = Some(time);
        let mut out = ctx.run_ui(raw, |ui| {
            egui::CentralPanel::default_margins().show(ui, |ui| {
                let input = ArrangeInput {
                    playhead: None,
                    playing: false,
                    peaks: &Default::default(),
                    auto_targets: &Default::default(),
                    levels: &Default::default(),
                    file_tempo: &Default::default(),
                };
                actions = arrange.ui(ui, p, &input);
            });
        });
        out.textures_delta.clear();
        let texts = out.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.visual_bounding_rect())),
            _ => None,
        });
        (texts.collect::<Vec<_>>(), actions)
    };
    let place = |texts: &[(String, Rect)], what: &str| {
        let hit = texts.iter().find(|(t, _)| t == what);
        hit.map(|(_, r)| r.center())
    };
    let click = |at: Pos2| {
        [true, false].map(|pressed| {
            vec![
                egui::Event::PointerMoved(at),
                egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        })
    };
    run(&mut p, vec![]);
    let before = run(&mut p, vec![]).0;
    assert_eq!(place(&before, "Song parts"), None, "no lane without parts");

    let chorus = musiton_project::Marker {
        id: musiton_core::ids::MarkerId(900),
        tick: musiton_core::Tick(3_840),
        name: "Chorus".into(),
    };
    p.markers.push(chorus);
    run(&mut p, vec![]);
    let texts = run(&mut p, vec![]).0;
    let at = place(&texts, "Chorus").expect("the part is drawn");
    let mut actions = Vec::new();
    for events in click(at) {
        actions.extend(run(&mut p, events).1);
    }
    let jumps = |a: &UiAction| matches!(a, UiAction::Locate(t) if t.0 == 3_840);
    assert!(actions.iter().any(jumps), "a click jumps to the part");

    // The second click of the double-click opens the popup; "Drop" is one of its names.
    for events in click(at) {
        run(&mut p, events);
    }
    run(&mut p, vec![]);
    let texts = run(&mut p, vec![]).0;
    let drop = place(&texts, "Drop").expect("the popup offers names");
    let mut actions = Vec::new();
    for events in click(drop) {
        actions.extend(run(&mut p, events).1);
    }
    let [UiAction::Edit { edit, .. }] = actions.as_mut_slice() else {
        panic!("{} actions", actions.len());
    };
    edit.apply(&mut p).unwrap();
    let parts: Vec<_> = p.markers.iter().map(|m| (m.tick.0, &*m.name)).collect();
    assert_eq!(parts, [(3_840, "Drop")]);
}
