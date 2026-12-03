//! Factory presets of every built-in effect: valid ids and values, and a sane render.

mod common;

use common::*;
use musiton_devices::{create_effect, EFFECTS};

#[test]
fn every_effect_has_between_four_and_ten_presets_with_unique_names() {
    for t in EFFECTS {
        let n = t.presets.len();
        assert!((4..=10).contains(&n), "{} has {n} presets", t.type_id);
        let mut names: Vec<_> = t.presets.iter().map(|(n, _)| n.to_lowercase()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), n, "{}: duplicate preset names", t.type_id);
    }
}

#[test]
fn every_effect_preset_has_valid_ids_and_values_in_range() {
    for t in EFFECTS {
        for (name, values) in t.presets {
            assert!(!values.is_empty(), "{} \"{name}\" is empty", t.type_id);
            let mut ids: Vec<_> = values.iter().map(|(id, _)| *id).collect();
            ids.sort_unstable();
            let all = ids.len();
            ids.dedup();
            assert_eq!(
                ids.len(),
                all,
                "{} \"{name}\": a parameter is set twice",
                t.type_id
            );
            for &(id, v) in *values {
                let info = t
                    .params
                    .get(id as usize)
                    .unwrap_or_else(|| panic!("{} \"{name}\": no parameter {id}", t.type_id));
                assert_eq!(info.id.0, id);
                assert!(
                    (info.min..=info.max).contains(&v),
                    "{} \"{name}\": {} = {v} is outside {}..{}",
                    t.type_id,
                    info.name,
                    info.min,
                    info.max
                );
            }
        }
    }
}

#[test]
fn every_effect_preset_renders_finite_and_bounded_audio() {
    let input = test_signal();
    for t in EFFECTS {
        for (name, values) in t.presets {
            let mut fx = create_effect(t.type_id, values).0;
            let out = run(fx.as_mut(), &input, 256, &[], &mut |_, _| {});
            assert!(
                out.iter().flatten().all(|s| s.is_finite()),
                "{} \"{name}\" is not finite",
                t.type_id
            );
            let p = peak(&out[0]).max(peak(&out[1]));
            assert!(p < 16.0, "{} \"{name}\" peaks at {p}", t.type_id);
        }
    }
}
