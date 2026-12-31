//! Every built-in effect has a live picture that stays inside its frame at any knob
//! setting (the pictures find the effects' parameters by name).

use musiton_core::params::ParamInfo;
use musiton_ui::device_picture::{pictures, Look};

/// Effects that draw a view of their own instead.
const OWN_VIEW: [&str; 3] = ["eq", "analyzer", "timeshaper"];

#[test]
fn every_effect_draws_inside_its_picture() {
    type Pick = fn(&ParamInfo) -> f32;
    let picks: [Pick; 3] = [|p| p.min, |p| p.max, |p| p.default];
    for t in musiton_devices::EFFECTS {
        for (pick, beat) in picks.iter().flat_map(|p| [(p, None), (p, Some(7.9))]) {
            let look = Look {
                type_id: t.type_id,
                params: t.params,
                value: pick,
                bpm: 128.0,
                time: beat.map(|b| b * 60.0 / 128.0),
                beat,
                bar: 4.0,
                key: None,
            };
            let pics = pictures(&look);
            assert_eq!(
                pics.is_empty(),
                OWN_VIEW.contains(&t.type_id),
                "{}",
                t.type_id
            );
            for pic in pics {
                for p in pic.lines.iter().flat_map(|l| &l.points).chain(&pic.dot) {
                    assert!(
                        (0.0..=1.0).contains(&p[0]) && (0.0..=1.0).contains(&p[1]),
                        "{} {}: {p:?}",
                        t.type_id,
                        pic.title
                    );
                }
            }
        }
    }
}
