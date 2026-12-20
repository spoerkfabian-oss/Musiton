//! Factory kits of the drum rack. A kit sets every pad, so stepping through kits never
//! leaves a pad of the previous kit behind.

/// Factory presets (kits).
pub const PRESETS: &[(&str, &[(u64, f32)])] = &[("Init", &[])];
