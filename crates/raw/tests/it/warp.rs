//! DNG `WarpRectilinear` (OpcodeList3, opcode ID 1; DNG specification 1.7, chapter 7), the lens
//! distortion correction cameras record and craft-raw turns Panasonic RW2 and Sony ARW corrections
//! into (#17128). Each test builds the opcode bytes and checks that a known grid point lands where
//! the specification's formula puts it.

use photocraft_raw::testgen::{DngSpec, Val, warp_rectilinear_opcode_list};
use photocraft_raw::*;

/// The DNG tag holding OpcodeList3.
const OPCODE_LIST3: u16 = 51022;
const SIZE: usize = 65;
/// Relative centre 0.5 of a 65-pixel side: pixel 32 (the image spans pixel coordinates 0..64).
const C: usize = 32;
const NOT_APPLIED: &str = "some raw correction opcodes are not applied";

/// The distance from the centre to the farthest corner, which normalises the warp's radius.
fn m() -> f64 {
    (2.0 * (C as f64).powi(2)).sqrt()
}

/// A dark monochrome DNG with one bright pixel at (`x`, `y`) and `list3` as its OpcodeList3.
fn dot(x: usize, y: usize, list3: Option<Vec<u8>>) -> Vec<u8> {
    let mut data = vec![2000u16; SIZE * SIZE];
    data[y * SIZE + x] = 60000;
    let mut spec = DngSpec::monochrome(SIZE, SIZE, data);
    if let Some(list) = list3 {
        spec.raw_extra.push((OPCODE_LIST3, Val::Undefined(list)));
    }
    spec.build()
}

fn grey(d: &Developed, x: usize, y: usize) -> u16 {
    d.rgb[(y * d.width as usize + x) * 3]
}

/// Develops a dot at `src` through a one-plane warp and checks it moved to `dst`.
fn assert_moves(coefficients: [f64; 6], src: (usize, usize), dst: (usize, usize)) {
    let list = warp_rectilinear_opcode_list(&[coefficients], [0.5, 0.5]);
    let plain = develop(&dot(src.0, src.1, None), &DevelopOptions::default()).unwrap();
    let warped = develop(&dot(src.0, src.1, Some(list)), &DevelopOptions::default()).unwrap();
    assert_eq!((warped.width, warped.height), (SIZE as u32, SIZE as u32), "the warp keeps the frame size");
    let (bright, dark) = (grey(&plain, src.0, src.1), grey(&plain, 0, 0));
    assert!(bright > dark + 20_000, "fixture: {bright} vs {dark}");
    let got = grey(&warped, dst.0, dst.1);
    assert!(got.abs_diff(bright) <= 64, "{coefficients:?}: destination {dst:?} reads {got}, the source dot is {bright}");
    if src != dst {
        assert!(grey(&warped, src.0, src.1).abs_diff(dark) <= 64, "{coefficients:?}: the dot is still at its source {src:?}");
    }
    assert!(!warped.warnings.iter().any(|w| w.contains(NOT_APPLIED)), "{:?}", warped.warnings);
}

/// Radial term: `f = kr0 + kr1·r²`. Destination (64, 32) is `Δx = 32/m`, `r² = 0.5`, so with
/// `kr1 = -0.25` it reads from `32 + 32·(1 - 0.125) = 60`; the left edge mirrors it.
#[test]
fn radial_coefficients_move_a_grid_point_where_the_specification_puts_it() {
    let barrel = [1.0, -0.25, 0.0, 0.0, 0.0, 0.0];
    assert_moves(barrel, (60, C), (64, C));
    assert_moves(barrel, (4, C), (0, C));
    assert_moves(barrel, (C, 60), (C, 64));
    // The centre never moves.
    assert_moves([0.5, 0.0, 0.0, 0.0, 0.0, 0.0], (C, C), (C, C));
}

/// Tangential terms: `Δy' = kt1·2ΔxΔy + kt0·(r² + 2Δy²)` and `Δx' = kt0·2ΔxΔy + kt1·(r² + 2Δx²)`.
/// On the horizontal axis at (64, 32), `Δy = 0` and `r² = 0.5`: `kt0 = 16/m` shifts the source
/// 8 pixels down. On the vertical axis at (32, 64), `kt1 = 16/m` shifts it 8 pixels right.
#[test]
fn tangential_coefficients_move_a_grid_point_where_the_specification_puts_it() {
    let k = 16.0 / m();
    assert_moves([1.0, 0.0, 0.0, 0.0, k, 0.0], (64, C + 8), (64, C));
    assert_moves([1.0, 0.0, 0.0, 0.0, 0.0, k], (C + 8, 64), (C, 64));
}

/// The optical centre is relative to the image: (0.25, 0.5) is pixel 16 across. A pure
/// `kr0 = 0.5` zoom about it reads destination (48, 32) from `16 + 0.5·32 = 32`.
#[test]
fn the_optical_centre_is_relative_to_the_image() {
    let list = warp_rectilinear_opcode_list(&[[0.5, 0.0, 0.0, 0.0, 0.0, 0.0]], [0.25, 0.5]);
    let plain = develop(&dot(C, C, None), &DevelopOptions::default()).unwrap();
    let warped = develop(&dot(C, C, Some(list)), &DevelopOptions::default()).unwrap();
    assert!(grey(&warped, 48, C).abs_diff(grey(&plain, C, C)) <= 64);
}

/// The warp runs on the stage-3 image (the active area), before the default crop: a crop that
/// starts 8 pixels in keeps the warp's centre and radius on the whole active area.
#[test]
fn the_warp_is_placed_on_the_active_area_not_the_crop() {
    let list = warp_rectilinear_opcode_list(&[[1.0, -0.25, 0.0, 0.0, 0.0, 0.0]], [0.5, 0.5]);
    let mut data = vec![2000u16; SIZE * SIZE];
    data[C * SIZE + 60] = 60000;
    let mut spec = DngSpec::monochrome(SIZE, SIZE, data);
    spec.default_crop = Some(([8, 8], [57, 49]));
    spec.raw_extra.push((OPCODE_LIST3, Val::Undefined(list)));
    let d = develop(&spec.build(), &DevelopOptions::default()).unwrap();
    assert_eq!((d.width, d.height), (57, 49));
    // Active (64, 32) is crop (56, 24).
    assert!(grey(&d, 56, 24) > grey(&d, 0, 0) + 20_000, "the dot moved to active (64, 32)");
}

/// A crop source outside the crop but inside the active area is read from the active area, not
/// from the crop's edge: `kr0 = 1.25` reads active column 8 (crop column 0) from `32 - 24·1.25 = 2`.
#[test]
fn sources_outside_the_crop_are_read_from_the_active_area() {
    let list = warp_rectilinear_opcode_list(&[[1.25, 0.0, 0.0, 0.0, 0.0, 0.0]], [0.5, 0.5]);
    let mut data = vec![2000u16; SIZE * SIZE];
    data[C * SIZE + 2] = 60000;
    let mut spec = DngSpec::monochrome(SIZE, SIZE, data);
    spec.default_crop = Some(([8, 8], [49, 49]));
    spec.raw_extra.push((OPCODE_LIST3, Val::Undefined(list)));
    let d = develop(&spec.build(), &DevelopOptions::default()).unwrap();
    assert_eq!((d.width, d.height), (49, 49));
    assert!(grey(&d, 0, 24) > grey(&d, 10, 10) + 20_000, "active (8, 32) reads the dot at active (2, 32)");
}

/// A truncated or hostile opcode is reported or bounded, never a panic: cut parameters, a
/// coefficient set count that does not match, coefficients that send every pixel to infinity,
/// a far-off centre, a 1×1 image (zero radius) and a list of many warps.
#[test]
fn truncated_and_hostile_warps_develop_without_panicking() {
    let good = warp_rectilinear_opcode_list(&[[1.0, -0.25, 0.0, 0.0, 0.0, 0.0]], [0.5, 0.5]);
    let mut lists: Vec<Vec<u8>> = vec![
        good[..good.len() - 8].to_vec(),
        good[..20].to_vec(),
        warp_rectilinear_opcode_list(&[[1.0, 0.0, 0.0, 0.0, 0.0, 0.0]; 2], [0.5, 0.5]),
        warp_rectilinear_opcode_list(&[], [0.5, 0.5]),
        warp_rectilinear_opcode_list(&[[1e300, 1e300, -1e300, 1e300, 1e300, -1e300]], [0.5, 0.5]),
        warp_rectilinear_opcode_list(&[[1.0, 0.0, 0.0, 0.0, 0.0, 0.0]], [1e300, -1e300]),
        warp_rectilinear_opcode_list(&[[f64::MAX, 0.0, 0.0, 0.0, 0.0, 0.0]], [0.5, 0.5]),
    ];
    // A count that claims more coefficient sets than the bytes hold.
    let mut count = good.clone();
    count[20..24].copy_from_slice(&u32::MAX.to_be_bytes());
    lists.push(count);
    // 500 warps in one list: the passes are capped.
    let mut many = 500u32.to_be_bytes().to_vec();
    for _ in 0..500 {
        many.extend_from_slice(&good[4..]);
    }
    lists.push(many);
    for (i, list) in lists.into_iter().enumerate() {
        let bytes = dot(C, C, Some(list));
        if let Ok(d) = develop(&bytes, &DevelopOptions::default()) {
            assert_eq!(d.rgb.len(), SIZE * SIZE * 3, "case {i}");
        }
    }
    let mut one = DngSpec::monochrome(1, 1, vec![30000]);
    one.raw_extra.push((OPCODE_LIST3, Val::Undefined(good)));
    let d = develop(&one.build(), &DevelopOptions::default()).unwrap();
    assert_eq!(d.rgb.len(), 3);
}

/// Past the cap on warp passes the rest are left out and the warning says so.
#[test]
fn warps_past_the_cap_are_reported_as_not_applied() {
    let one = warp_rectilinear_opcode_list(&[[1.0, 0.0, 0.0, 0.0, 0.0, 0.0]], [0.5, 0.5]);
    let list = |n: u32| {
        let mut b = n.to_be_bytes().to_vec();
        for _ in 0..n {
            b.extend_from_slice(&one[4..]);
        }
        b
    };
    let few = develop(&dot(C, C, Some(list(2))), &DevelopOptions::default()).unwrap();
    assert!(!few.warnings.iter().any(|w| w.contains(NOT_APPLIED)), "{:?}", few.warnings);
    let many = develop(&dot(C, C, Some(list(40))), &DevelopOptions::default()).unwrap();
    assert!(many.warnings.iter().any(|w| w.contains(NOT_APPLIED)), "{:?}", many.warnings);
}

/// A frame whose lens correction does not fit in the memory limit still opens, uncorrected, and
/// says so (the fused develop needs far less than the warp's two RGB frames).
#[test]
fn a_warp_past_the_memory_limit_is_left_out_and_reported() {
    let list = warp_rectilinear_opcode_list(&[[1.0, -0.25, 0.0, 0.0, 0.0, 0.0]], [0.5, 0.5]);
    let limits = Limits { max_alloc: 90_000, ..Limits::default() };
    let opts = DevelopOptions { limits, ..Default::default() };
    let d = develop(&dot(60, C, Some(list)), &opts).unwrap();
    assert!(d.warnings.iter().any(|w| w.contains("lens distortion correction is not applied")), "{:?}", d.warnings);
    assert!(grey(&d, 60, C) > grey(&d, 0, 0) + 20_000, "uncorrected");
}
