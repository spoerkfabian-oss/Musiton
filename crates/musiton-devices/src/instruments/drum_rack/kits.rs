//! Factory kits of the drum rack, all synthesized (no samples needed). A kit sets every
//! pad, so stepping through kits never leaves a pad of the previous kit behind. Names end
//! in " kit" so they never clash with other devices' presets (genres match by name).

use super::params::{kit, sound::*, Pad, INIT, PADS};

/// Long, deep 808 kick, tight snare and hats, cowbell on the top pad (trap, phonk).
const K808: [Pad; PADS] = {
    let mut k = INIT;
    k[0] = Pad::new(KICK_808).level(0.6);
    k[1] = Pad::new(RIM).level(0.55).pan(0.2);
    k[2] = Pad::new(SNARE_TIGHT).pan(-0.05).tune(-1.0);
    k[3] = Pad::new(CLAP).level(0.85).pan(0.1);
    k[4] = Pad::new(SNARE).level(0.7).tune(2.0).decay(0.8);
    k[6] = Pad::new(CLOSED_HAT)
        .level(0.45)
        .pan(0.25)
        .tune(1.0)
        .decay(0.7)
        .choke(1);
    k[8] = Pad::new(PEDAL_HAT).level(0.4).pan(0.25).decay(0.8).choke(1);
    k[10] = Pad::new(OPEN_HAT).level(0.45).pan(0.25).decay(0.7).choke(1);
    k[5] = Pad::new(TOM_LOW).level(0.75).pan(-0.4).decay(1.6);
    k[7] = Pad::new(TOM_LOW)
        .level(0.75)
        .pan(-0.25)
        .tune(3.0)
        .decay(1.5);
    k[9] = Pad::new(TOM_MID).level(0.75).pan(-0.1).decay(1.4);
    k[11] = Pad::new(TOM_MID).level(0.75).pan(0.1).tune(2.0).decay(1.3);
    k[12] = Pad::new(TOM_HIGH).level(0.75).pan(0.25).decay(1.2);
    k[14] = Pad::new(TOM_HIGH).level(0.75).pan(0.4).tune(3.0).decay(1.2);
    k[15] = Pad::new(COWBELL).level(0.55).pan(-0.2);
    k
};

/// Punchy short kick, bright clap and open hat, ride (house, techno).
const K909: [Pad; PADS] = {
    let mut k = INIT;
    k[0] = Pad::new(KICK_HARD).level(0.95).tune(-2.0).decay(1.3);
    k[2] = Pad::new(SNARE_TIGHT).pan(-0.1).tune(1.0);
    k[3] = Pad::new(CLAP).level(0.8).pan(0.1).decay(1.2);
    k[4] = Pad::new(SNARE).level(0.75).tune(3.0).decay(0.8);
    k[6] = Pad::new(CLOSED_HAT).level(0.5).pan(0.3).tune(2.0).choke(1);
    k[8] = Pad::new(PEDAL_HAT).level(0.45).pan(0.3).tune(2.0).choke(1);
    k[10] = Pad::new(OPEN_HAT)
        .level(0.5)
        .pan(0.3)
        .tune(2.0)
        .decay(0.6)
        .choke(1);
    k[13] = Pad::new(CRASH).level(0.4).pan(-0.3).tune(1.0);
    k[15] = Pad::new(RIDE).level(0.45).pan(0.35).tune(1.0);
    k
};

/// Hard clicky kick, loud clap, bright hats (tekk, hardstyle).
const TEKK: [Pad; PADS] = {
    let mut k = INIT;
    k[0] = Pad::new(KICK_HARD).level(1.0).tune(1.0).decay(0.9);
    k[2] = Pad::new(SNARE_TIGHT).pan(-0.1).tune(2.0);
    k[3] = Pad::new(CLAP).level(0.9).pan(0.1);
    k[6] = Pad::new(CLOSED_HAT)
        .level(0.5)
        .pan(0.3)
        .tune(3.0)
        .decay(0.7)
        .choke(1);
    k[8] = Pad::new(PEDAL_HAT).level(0.45).pan(0.3).tune(3.0).choke(1);
    k[10] = Pad::new(OPEN_HAT)
        .level(0.5)
        .pan(0.3)
        .tune(3.0)
        .decay(0.5)
        .choke(1);
    k[13] = Pad::new(CRASH).level(0.4).pan(-0.3).tune(2.0);
    k[15] = Pad::new(RIDE).level(0.4).pan(0.35).tune(2.0);
    k
};

/// Soft, dark and short: dull kick, low snare, quiet dark hats (lo-fi, phonk).
const LOFI: [Pad; PADS] = {
    let mut k = INIT;
    k[0] = Pad::new(KICK).level(0.9).tune(-2.0).decay(0.6);
    k[1] = Pad::new(RIM).level(0.6).pan(0.2).tune(-3.0);
    k[2] = Pad::new(SNARE).pan(-0.1).tune(-4.0).decay(1.2);
    k[3] = Pad::new(CLAP).level(0.6).pan(0.15).tune(-5.0);
    k[4] = Pad::new(SNARE_TIGHT).level(0.7).tune(-3.0);
    k[6] = Pad::new(CLOSED_HAT)
        .level(0.35)
        .pan(0.3)
        .tune(-7.0)
        .decay(0.8)
        .choke(1);
    k[8] = Pad::new(PEDAL_HAT).level(0.3).pan(0.3).tune(-7.0).choke(1);
    k[10] = Pad::new(OPEN_HAT)
        .level(0.35)
        .pan(0.3)
        .tune(-7.0)
        .decay(0.6)
        .choke(1);
    k[13] = Pad::new(CRASH).level(0.3).pan(-0.3).tune(-5.0).decay(0.7);
    k[15] = Pad::new(RIDE).level(0.3).pan(0.35).tune(-5.0).decay(0.8);
    k
};

/// Big-room drop kit: long punchy kick, wide clap, crash and ride (EDM).
const EDM: [Pad; PADS] = {
    let mut k = INIT;
    k[0] = Pad::new(KICK_HARD).level(1.0).tune(-1.0).decay(1.15);
    k[2] = Pad::new(SNARE).pan(-0.1).tune(2.0).decay(0.9);
    k[3] = Pad::new(CLAP).level(0.85).pan(0.15).decay(1.2);
    k[4] = Pad::new(SNARE_TIGHT).level(0.8).tune(3.0);
    k[6] = Pad::new(CLOSED_HAT).level(0.55).pan(0.3).tune(2.0).choke(1);
    k[8] = Pad::new(PEDAL_HAT).level(0.5).pan(0.3).tune(2.0).choke(1);
    k[10] = Pad::new(OPEN_HAT)
        .level(0.5)
        .pan(0.3)
        .tune(2.0)
        .decay(0.5)
        .choke(1);
    k[13] = Pad::new(CRASH).level(0.45).pan(-0.3);
    k[15] = Pad::new(RIDE).level(0.45).pan(0.35).tune(1.0);
    k
};

const K808_V: [(u64, f32); PADS * 6] = kit(K808);
const K909_V: [(u64, f32); PADS * 6] = kit(K909);
const TEKK_V: [(u64, f32); PADS * 6] = kit(TEKK);
const LOFI_V: [(u64, f32); PADS * 6] = kit(LOFI);
const EDM_V: [(u64, f32); PADS * 6] = kit(EDM);
const INIT_V: [(u64, f32); PADS * 6] = kit(INIT);

/// Factory presets (kits). "Init" lists every pad too, so it also resets a changed kit.
pub const PRESETS: &[(&str, &[(u64, f32)])] = &[
    ("Init", &INIT_V),
    ("808 kit", &K808_V),
    ("909 kit", &K909_V),
    ("Tekk kit", &TEKK_V),
    ("Lo-fi kit", &LOFI_V),
    ("EDM kit", &EDM_V),
];
