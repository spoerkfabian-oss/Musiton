//! A/B layers of a layered instrument (the morph synth): which layer a parameter belongs
//! to, and copying or swapping the layers' settings.

use musiton_project::DeviceSlot;

/// Layer (0 = A, 1 = B) of parameter `id` when each layer has `per_layer` parameters;
/// `None` for the instrument's own parameters after the layers.
pub fn layer_of_param(id: u64, per_layer: u64) -> Option<u8> {
    let layer = id / per_layer.max(1);
    u8::try_from(layer).ok().filter(|l| *l < 2)
}

/// `d` with layer B set to layer A (`swap` false) or with A and B swapped. Values left at
/// their default stay unset, so `defaults(id)` gives each parameter's default.
pub fn copy_layer(
    d: &DeviceSlot,
    per_layer: u64,
    swap: bool,
    defaults: &dyn Fn(u64) -> f32,
) -> DeviceSlot {
    let mut out = d.clone();
    for i in 0..per_layer {
        let (a, b) = (i, i + per_layer);
        let value = |id: u64| d.param(id).unwrap_or_else(|| defaults(id));
        let (va, vb) = (value(a), value(b));
        let set = |out: &mut DeviceSlot, id: u64, v: f32| {
            out.set_param(id, (v != defaults(id)).then_some(v));
        };
        set(&mut out, b, va);
        if swap {
            set(&mut out, a, vb);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_core::ids::DeviceId;

    #[test]
    fn copy_and_swap_layers() {
        let defaults = |id: u64| if id.is_multiple_of(2) { 0.5 } else { 0.0 };
        let mut d = DeviceSlot::builtin(DeviceId(1), "morph");
        d.set_param(0, Some(0.9));
        d.set_param(3, Some(0.2));
        d.set_param(4, Some(0.7));
        let copied = copy_layer(&d, 2, false, &defaults);
        assert_eq!(copied.param(2), Some(0.9));
        assert_eq!(copied.param(3), None, "B = A's default");
        assert_eq!(copied.param(0), Some(0.9));
        assert_eq!(copied.param(4), Some(0.7), "own parameters stay");
        let swapped = copy_layer(&d, 2, true, &defaults);
        assert_eq!((swapped.param(0), swapped.param(1)), (None, Some(0.2)));
        assert_eq!((swapped.param(2), swapped.param(3)), (Some(0.9), None));
        assert_eq!(copy_layer(&swapped, 2, true, &defaults), d);
        assert_eq!(layer_of_param(1, 2), Some(0));
        assert_eq!(layer_of_param(3, 2), Some(1));
        assert_eq!(layer_of_param(4, 2), None);
    }
}
