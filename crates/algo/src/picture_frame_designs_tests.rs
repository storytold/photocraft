//! #31595: Picture Frame's bevelled frames, line boxes and added ornaments.

use super::render2::*;
use photocraft_geom::Rect;

/// The sixteen designs that existed before #31595, in the order of their numbers.
pub(crate) const OLD_DESIGNS: [&str; 16] = [
    "vineWithFlowers",
    "vineWithLeaves",
    "ivy",
    "roses",
    "daisies",
    "berries",
    "bamboo",
    "waves",
    "zigzag",
    "dots",
    "rope",
    "scallops",
    "doubleLine",
    "snowflakes",
    "stars",
    "hearts",
];

/// FNV-1a over every number of every primitive, in order. Not `DefaultHasher`, whose output may change between Rust
/// versions.
pub(crate) fn prims_hash(prims: &[Prim]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    let mut eat = |v: u32| {
        for b in v.to_le_bytes() {
            h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for p in prims {
        match p.shape {
            Shape::Capsule { a, b, ra, rb } => {
                eat(1);
                [a.0, a.1, b.0, b.1, ra, rb].map(|v| eat(v.to_bits()));
            }
            Shape::Ellipse { c, rx, ry, angle } => {
                eat(2);
                [c.0, c.1, rx, ry, angle].map(|v| eat(v.to_bits()));
            }
        }
        p.c0.map(|v| eat(v.to_bits()));
        p.c1.map(|v| eat(v.to_bits()));
        eat(p.soft.to_bits());
        eat(match p.blend {
            Blend::Normal => 0,
            Blend::Add => 1,
            Blend::Lighten => 2,
        });
    }
    h
}

/// The primitives of the old design `frame` (1 to 16) with every field written out, on a 400 x 300 canvas: the
/// drawing a step recorded before #31595 asks for.
pub(crate) fn old_design_prims(frame: u32) -> Vec<Prim> {
    let spec = FrameSpec { frame, margin: 4.0, size: 50.0, arrangement: 50.0, lines: 2, thickness: 30.0, fade: 0.0, seed: 3, ..Default::default() };
    picture_frame(&spec, Rect::new(0, 0, 400, 300))
}

/// [`prims_hash`] of [`old_design_prims`] for the designs 1 to 16, recorded on main before the change.
pub(crate) const OLD_DESIGN_HASHES: [u64; 16] = [
    0x4851_c2b9_94e6_b2bc,
    0xf4cb_f4a9_e21c_6afb,
    0xedac_ba9d_67d8_7fdf,
    0xcacf_27cb_08cf_207c,
    0x3361_6580_9e7e_00b4,
    0x4a90_1e76_c73b_8dcc,
    0x556b_f11c_c61b_c319,
    0x76c9_2c17_c6dd_0a48,
    0xa7ee_a5e0_d194_fe7d,
    0xdb96_d9ed_8aec_46d5,
    0xd318_a35f_3636_dfca,
    0xe95c_ba22_aa85_f11a,
    0xa1a1_3435_e478_36d6,
    0xbaca_3c1f_cb4a_73f9,
    0x3e84_3af8_33e4_e1ab,
    0x1df8_97ea_2b60_9f3b,
];

#[test]
fn old_designs_keep_their_numbers_and_drawings() {
    assert_eq!(FRAME_STYLES[..16], OLD_DESIGNS);
    let now: Vec<u64> = (1..=16).map(|k| prims_hash(&old_design_prims(k))).collect();
    assert_eq!(now, OLD_DESIGN_HASHES, "now: {now:#018x?}");
}
