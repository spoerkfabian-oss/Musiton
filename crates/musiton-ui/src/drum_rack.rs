//! Drum rack pads in the device panel: a 4 × 4 grid (pad 1 bottom left, like hardware
//! pads). Clicking a pad selects it and plays it; the panel then shows only its knobs.

use egui::{Sense, Stroke, Ui};
use musiton_core::ids::AssetId;
use musiton_core::params::{ParamInfo, ParamKind};
use musiton_project::{key_name, DeviceKind, DeviceSlot, SampleZone};

/// Where a pad instrument keeps its pads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PadLayout {
    /// Key of pad 1.
    pub first_key: u8,
    /// Number of pads (a multiple of 4).
    pub count: u8,
    /// Parameters per pad (`id = pad × fields + field`); field 0 is the sound and the
    /// last one the choke group.
    pub fields: u64,
    /// Value of the sound parameter that plays the pad's sample.
    pub sound_sample: f32,
}

impl PadLayout {
    /// Pad index of parameter `id`, `None` for the rack's own parameters.
    pub fn pad_of_param(&self, id: u64) -> Option<u8> {
        let pad = id / self.fields.max(1);
        u8::try_from(pad).ok().filter(|p| *p < self.count)
    }

    /// Id of `field` of `pad`.
    pub fn param(&self, pad: u8, field: u64) -> u64 {
        u64::from(pad) * self.fields + field
    }

    /// Puts the pad files `samples` of the old rack onto `kit` (a rack with a newly chosen
    /// kit): pads with a sample keep playing it (their sound becomes Sample), the other
    /// pads take the kit's sounds. Used by the device panel and the MCP `set_instrument`.
    pub fn keep_sample_pads(&self, kit: &mut DeviceSlot, samples: &[SampleZone]) {
        if let DeviceKind::Builtin { samples: own, .. } = &mut kit.kind {
            *own = samples.to_vec();
        }
        for zone in samples {
            if let Some(pad) = zone
                .key
                .checked_sub(self.first_key)
                .filter(|p| *p < self.count)
            {
                kit.set_param(self.param(pad, 0), Some(self.sound_sample));
            }
        }
    }
}

/// What the person did on the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadClick {
    /// Selected and played pad `pad` (0-based).
    Select(u8),
    /// Asked to load a sample onto pad `pad`.
    LoadSample(u8),
}

/// Draws the pads; `value(id)` is a parameter's current value, `samples` the rack's pad
/// files and `asset_name` their names.
pub fn grid(
    ui: &mut Ui,
    layout: PadLayout,
    params: &[ParamInfo],
    value: &dyn Fn(u64) -> f32,
    samples: &[SampleZone],
    asset_name: &dyn Fn(AssetId) -> String,
    selected: u8,
) -> Option<PadClick> {
    let mut click = None;
    let rows = layout.count.div_ceil(4);
    egui::Grid::new("drum_rack_pads")
        .spacing([4.0, 4.0])
        .show(ui, |ui| {
            for row in (0..rows).rev() {
                for col in 0..4 {
                    let pad = row * 4 + col;
                    if pad < layout.count {
                        let label = pad_label(layout, params, value, samples, asset_name, pad);
                        if let Some(c) = pad_button(ui, layout, pad, &label, value, selected) {
                            click = Some(c);
                        }
                    }
                }
                ui.end_row();
            }
        });
    click
}

/// The name a pad shows: its sample's file for a sample pad, else its sound.
pub fn pad_label(
    layout: PadLayout,
    params: &[ParamInfo],
    value: &dyn Fn(u64) -> f32,
    samples: &[SampleZone],
    asset_name: &dyn Fn(AssetId) -> String,
    pad: u8,
) -> String {
    let id = layout.param(pad, 0);
    let v = value(id);
    if v == layout.sound_sample {
        let key = layout.first_key.saturating_add(pad);
        return samples
            .iter()
            .find(|z| z.key == key)
            .map_or_else(|| "(no sample)".to_owned(), |z| asset_name(z.asset));
    }
    params
        .iter()
        .find(|p| p.id.0 == id)
        .and_then(|p| match p.kind {
            ParamKind::Choice(options) => options.get(v.round().max(0.0) as usize).copied(),
            _ => None,
        })
        .unwrap_or("?")
        .to_owned()
}

fn pad_button(
    ui: &mut Ui,
    layout: PadLayout,
    pad: u8,
    label: &str,
    value: &dyn Fn(u64) -> f32,
    selected: u8,
) -> Option<PadClick> {
    let key = layout.first_key.saturating_add(pad);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(104.0, 46.0), Sense::click());
    // Sound option 0 is "Off".
    let off = value(layout.param(pad, 0)) == 0.0;
    let v = ui.visuals();
    let fill = if pad == selected {
        v.selection.bg_fill
    } else if off {
        crate::look::shades(v).sunken
    } else if resp.hovered() {
        v.widgets.hovered.bg_fill
    } else {
        v.widgets.inactive.bg_fill
    };
    let (strong, weak) = (v.strong_text_color(), v.weak_text_color());
    let p = ui.painter();
    p.rect_filled(rect, 0.0, fill);
    if pad == selected {
        p.rect_stroke(
            rect,
            0.0,
            Stroke::new(1.5, crate::look::accent(ui.ctx())),
            egui::StrokeKind::Inside,
        );
    }
    let text = if off { weak } else { strong };
    let small = egui::FontId::proportional(10.0);
    p.text(
        rect.left_top() + egui::vec2(5.0, 4.0),
        egui::Align2::LEFT_TOP,
        format!("{} · {}", pad + 1, key_name(key)),
        small.clone(),
        weak,
    );
    let choke = value(layout.param(pad, layout.fields.saturating_sub(1))).round();
    if choke > 0.0 {
        p.text(
            rect.right_top() + egui::vec2(-5.0, 4.0),
            egui::Align2::RIGHT_TOP,
            format!("C{choke}"),
            small,
            crate::look::accent(ui.ctx()),
        );
    }
    let name: String = if label.chars().count() > 15 {
        label.chars().take(14).chain(['…']).collect()
    } else {
        label.to_owned()
    };
    p.text(
        rect.left_bottom() + egui::vec2(5.0, -5.0),
        egui::Align2::LEFT_BOTTOM,
        name,
        egui::FontId::proportional(13.0),
        text,
    );
    let mut click = None;
    if resp.clicked() {
        click = Some(PadClick::Select(pad));
    }
    resp.on_hover_text(label).context_menu(|ui| {
        if ui.button("Load sample…").clicked() {
            click = Some(PadClick::LoadSample(pad));
            ui.close();
        }
    });
    click
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAYOUT: PadLayout = PadLayout {
        first_key: 36,
        count: 16,
        fields: 6,
        sound_sample: 1.0,
    };

    #[test]
    fn params_map_to_pads() {
        assert_eq!(LAYOUT.pad_of_param(0), Some(0));
        assert_eq!(LAYOUT.pad_of_param(95), Some(15));
        assert_eq!(LAYOUT.pad_of_param(96), None);
        assert_eq!(LAYOUT.param(2, 5), 17);
    }

    #[test]
    fn a_kit_keeps_the_pads_that_have_a_sample() {
        let zone = |key| SampleZone {
            key,
            asset: AssetId(u64::from(key)),
            root_key: None,
            lo_key: None,
            hi_key: None,
            lo_vel: None,
            hi_vel: None,
            tune: 0.0,
        };
        // The kit sets pads 1–3 to synth sounds (values 2–4); pad 2 has a file.
        let mut kit = DeviceSlot::builtin(musiton_core::ids::DeviceId(1), "drumrack");
        for pad in 0..3 {
            kit.set_param(LAYOUT.param(pad, 0), Some(f32::from(pad) + 2.0));
        }
        LAYOUT.keep_sample_pads(&mut kit, &[zone(37)]);
        assert_eq!(kit.samples(), &[zone(37)]);
        assert_eq!(kit.param(LAYOUT.param(1, 0)), Some(LAYOUT.sound_sample));
        assert_eq!(kit.param(LAYOUT.param(0, 0)), Some(2.0));
        assert_eq!(kit.param(LAYOUT.param(2, 0)), Some(4.0));
    }

    #[test]
    fn a_pad_shows_its_sound_or_its_sample() {
        static PARAMS: [ParamInfo; 1] = [ParamInfo::choice(
            0,
            "Pad 1 sound",
            &["Off", "Sample", "Kick"],
            2,
        )];
        let names = |_: AssetId| "kick.wav".to_owned();
        let kick = pad_label(LAYOUT, &PARAMS, &|_| 2.0, &[], &names, 0);
        assert_eq!(kick, "Kick");
        let none = pad_label(LAYOUT, &PARAMS, &|_| 1.0, &[], &names, 0);
        assert_eq!(none, "(no sample)");
        let zone = SampleZone {
            key: 36,
            asset: AssetId(1),
            root_key: None,
            lo_key: None,
            hi_key: None,
            lo_vel: None,
            hi_vel: None,
            tune: 0.0,
        };
        let file = pad_label(LAYOUT, &PARAMS, &|_| 1.0, &[zone], &names, 0);
        assert_eq!(file, "kick.wav");
    }
}
