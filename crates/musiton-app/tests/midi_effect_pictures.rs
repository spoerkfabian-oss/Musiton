//! Every built-in MIDI effect has a live picture that stays inside its frame at any
//! knob setting (the pictures find the effects' parameters by name).

use musiton_core::params::ParamInfo;
use musiton_ui::device_picture::{pictures, Look};

#[test]
fn every_midi_effect_draws_inside_its_picture() {
    type Pick = fn(&ParamInfo) -> f32;
    let picks: [Pick; 3] = [|p| p.min, |p| p.max, |p| p.default];
    for t in musiton_devices::MIDI_EFFECTS {
        for pick in picks {
            let look = Look {
                type_id: t.type_id,
                params: t.params,
                value: &pick,
                bpm: 128.0,
                time: Some(3.7),
                beat: Some(7.9),
                bar: 4.0,
                key: None,
            };
            let pics = pictures(&look);
            assert_eq!(pics.len(), 1, "{} has no picture", t.type_id);
            for p in pics[0]
                .lines
                .iter()
                .flat_map(|l| &l.points)
                .chain(&pics[0].dot)
            {
                assert!(
                    (0.0..=1.0).contains(&p[0]) && (0.0..=1.0).contains(&p[1]),
                    "{}: {p:?}",
                    t.type_id
                );
            }
        }
    }
}
