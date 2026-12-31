//! Headless tests of the time shaper's step pattern, driven by the mouse.

use egui::{Pos2, RawInput, Rect};
use musiton_core::params::ParamInfo;
use musiton_ui::device_picture::PicSize;
use musiton_ui::time_steps::{show, Drawn, Value};

const OPTIONS: &[&str] = &["Play", "Repeat 1/8", "Tape stop"];
const PARAMS: [ParamInfo; 8] = [
    ParamInfo::choice(0, "Action 1", OPTIONS, 0),
    ParamInfo::choice(1, "Action 2", OPTIONS, 0),
    ParamInfo::choice(2, "Action 3", OPTIONS, 0),
    ParamInfo::choice(3, "Action 4", OPTIONS, 0),
    ParamInfo::new(4, "Level 1", 0.0, 1.0, 1.0),
    ParamInfo::new(5, "Level 2", 0.0, 1.0, 1.0),
    ParamInfo::new(6, "Level 3", 0.0, 1.0, 1.0),
    ParamInfo::new(7, "Level 4", 0.0, 1.0, 1.0),
];

/// The first level is automated: it is at 0.2, whatever it is set to.
const AUTOMATED: u64 = 4;

/// Moves the pressed mouse along `path`, one frame each, and applies what is drawn.
fn drag(ctx: &egui::Context, values: &mut [f32; 8], path: &[(f32, f32)]) -> Vec<Drawn> {
    let mut all = Vec::new();
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::default(),
    };
    let mut frames: Vec<Vec<egui::Event>> = Vec::new();
    for (i, &(x, y)) in path.iter().enumerate() {
        let pos = Pos2::new(x, y);
        let mut events = vec![egui::Event::PointerMoved(pos)];
        if i == 0 {
            frames.push(events.clone());
            events = vec![button(pos, true)];
        }
        frames.push(events);
    }
    let last = path.last().map_or(Pos2::ZERO, |&(x, y)| Pos2::new(x, y));
    frames.push(vec![button(last, false)]);
    frames.push(vec![]);
    for events in frames {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 400.0))),
            events,
            ..RawInput::default()
        };
        let mut drawn = None;
        let mut out = ctx.run_ui(raw, |ui| {
            let value = |p: &ParamInfo| {
                let set = values[p.id.0 as usize];
                let automated = p.id.0 == AUTOMATED;
                Value {
                    now: if automated { 0.2 } else { set },
                    set,
                    automated,
                }
            };
            drawn = show(
                ui,
                egui::Id::unique("steps"),
                &PARAMS,
                &value,
                None,
                PicSize::L,
            );
        });
        out.textures_delta.clear();
        if let Some(d) = drawn {
            for &(id, v) in &d.values {
                values[id as usize] = v;
            }
            all.push(d);
        }
    }
    all
}

/// The rows start below the buttons; steps are 48 wide.
fn rows(ctx: &egui::Context) -> (f32, f32) {
    for y in 0..200 {
        let mut probe = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        if !drag(ctx, &mut probe, &[(20.0, y as f32)]).is_empty() {
            let y = y as f32;
            return (y + 10.0, y + 28.0 + 4.0);
        }
    }
    panic!("no steps");
}

#[test]
fn a_stroke_paints_steps_and_a_click_takes_them_away() {
    let ctx = egui::Context::default();
    let (actions, _) = rows(&ctx);
    let mut values = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    // Fast, from the second step to the fourth: the third is not left out.
    let drawn = drag(&ctx, &mut values, &[(60.0, actions), (170.0, actions)]);
    assert_eq!(values[..4], [0.0, 2.0, 2.0, 2.0]);
    let merged: Vec<bool> = drawn.iter().map(|d| d.merge).collect();
    assert_eq!(merged, [false, true], "one step to undo");
    let drawn = drag(&ctx, &mut values, &[(110.0, actions)]);
    assert_eq!(values[..4], [0.0, 2.0, 0.0, 2.0]);
    assert!(!drawn[0].merge);
    assert_eq!(values[4..], [1.0; 4]);
}

#[test]
fn levels_are_drawn_as_a_line() {
    let ctx = egui::Context::default();
    let (_, top) = rows(&ctx);
    let mut values = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    drag(&ctx, &mut values, &[(20.0, top + 55.0), (110.0, top + 1.0)]);
    // The automated one keeps what it is set to.
    assert_eq!((values[4], values[6], values[7]), (1.0, 1.0, 1.0));
    assert!((values[5] - 0.5).abs() < 0.02, "{values:?}");
    assert_eq!(values[..4], [0.0; 4]);
}
