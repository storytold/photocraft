//! #11996: with Anti-alias on in 8-bit RGB, the Magic Eraser erases the matched region completely
//! right up to its border and softens only the first non-matching pixel outside, fading with colour
//! distance from the seed. Measured points come from the reference application in the issue.

use serde_json::{Value, json};

use crate::Session;

const RED: [u8; 3] = [220, 30, 30];
const GREEN: [u8; 3] = [30, 180, 60];
const BLUE: [u8; 3] = [40, 60, 220];
const PINK: [u8; 3] = [240, 120, 120];
const WHITE: [u8; 3] = [255, 255, 255];

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn fill(s: &mut Session, [x, y, w, h]: [i32; 4], color: [u8; 3]) {
    s.execute("select.rect", json!({"x": x, "y": y, "width": w, "height": h, "antiAlias": false})).unwrap();
    s.execute("edit.fill", json!({"color": hex(color)})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
}

/// The issue's 800 x 600 document (white Background + active Target layer with four vertical
/// stripes, a white gap cutting the red stripe, and eight 100 px blocks), scaled down 10x where
/// every interior and border pixel sits at the same boundaries (x 30/39 for block 3, y 14 for the
/// white gap, x 20 for the green stripe).
fn stripes_doc() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 60, "mode": "rgb", "depth": 8, "background": "#ffffff"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Target"})).unwrap();
    for (i, color) in [RED, GREEN, BLUE, PINK].into_iter().enumerate() {
        fill(&mut s, [i as i32 * 20, 0, 20, 30], color);
    }
    fill(&mut s, [0, 14, 20, 2], WHITE);
    for i in 0..8u8 {
        fill(&mut s, [i32::from(i) * 10, 30, 10, 30], [200, 40 + 20 * i, 40]);
    }
    s
}

fn erase(s: &mut Session, x: i32, y: i32, options: Value) {
    let mut p = json!({"x": x, "y": y});
    if let Some(map) = options.as_object() {
        p.as_object_mut().unwrap().extend(map.clone());
    }
    s.execute("paint.magicEraser", p).unwrap();
}

fn rgba8(s: &Session, x: i32, y: i32) -> [u8; 4] {
    let d = s.active().unwrap();
    let p = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y);
    p.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn assert_near(got: u8, want: u8, tol: u8, label: &str) {
    assert!(got.abs_diff(want) <= tol, "{label}: got {got}, expected {want} +/- {tol}");
}

#[test]
fn tolerance_zero_on_block_three_erases_border_and_fringe_matches_reference() {
    let mut s = stripes_doc();
    // Click block 3 (x 30..40, y 30..60, colour (200, 100, 40)).
    erase(&mut s, 35, 45, json!({"tolerance": 0, "antiAlias": true, "contiguous": true, "opacity": 100}));

    // Block 3's own border pixels are completely erased.
    assert_eq!(rgba8(&s, 30, 45)[3], 0, "left inner border of block 3");
    assert_eq!(rgba8(&s, 39, 45)[3], 0, "right inner border of block 3");
    assert_eq!(rgba8(&s, 35, 30)[3], 0, "top inner border of block 3");

    // Immediate horizontal neighbours (dG = +/-20) get the measured partial alpha 46 +/- 2.
    assert_near(rgba8(&s, 29, 45)[3], 46, 2, "x=29 left of block 3");
    assert_near(rgba8(&s, 40, 45)[3], 46, 2, "x=40 right of block 3");
    // Second pixel out is untouched.
    assert_eq!(rgba8(&s, 28, 45)[3], 255, "two pixels left of block 3");
    assert_eq!(rgba8(&s, 41, 45)[3], 255, "two pixels right of block 3");

    // Green stripe directly above block 3 (large colour difference) stays fully opaque.
    assert_eq!(rgba8(&s, 35, 29)[3], 255, "green stripe above block 3");
}

#[test]
fn grey_seed_fringe_tables_match_reference_at_tolerance_zero_and_thirty_two() {
    const TABLE_0: [(u8, u8); 8] = [(5, 14), (10, 24), (20, 48), (32, 77), (40, 96), (60, 144), (100, 241), (150, 255)];
    const TABLE_32: [(u8, u8); 8] = [(5, 0), (10, 0), (20, 0), (32, 0), (40, 18), (60, 63), (100, 152), (150, 255)];

    for (tolerance, table) in [(0, &TABLE_0), (32, &TABLE_32)] {
        for &(d, want) in table {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 30, "height": 20, "mode": "rgb", "depth": 8, "background": "#ffffff"})).unwrap();
            s.execute("layer.new.layer", json!({"name": "Target"})).unwrap();
            fill(&mut s, [0, 0, 15, 20], [100, 100, 100]);
            fill(&mut s, [15, 0, 15, 20], [100, 100 + d, 100]);

            erase(&mut s, 5, 10, json!({"tolerance": tolerance, "antiAlias": true, "contiguous": true, "opacity": 100}));

            assert_eq!(rgba8(&s, 14, 10)[3], 0, "tol {tolerance}, d={d}: seed border is fully erased");
            let got = rgba8(&s, 15, 10)[3];
            if want == 0 || want == 255 {
                assert_eq!(got, want, "tol {tolerance}, d={d}: first outside pixel");
            } else {
                assert_near(got, want, 3, &format!("tol {tolerance}, d={d}"));
            }
            if want > 0 {
                assert_eq!(rgba8(&s, 16, 10)[3], 255, "tol {tolerance}, d={d}: second outside pixel stays opaque");
            }
        }
    }
}

#[test]
fn reset_tool_click_on_upper_red_matches_white_gap_and_green_stripe() {
    let mut s = stripes_doc();
    erase(&mut s, 10, 7, json!({"tolerance": 32, "antiAlias": true, "contiguous": true, "opacity": 100}));

    // Upper red interior and borders are completely erased.
    assert_eq!(rgba8(&s, 10, 7)[3], 0, "seed");
    assert_eq!(rgba8(&s, 19, 7)[3], 0, "right border of upper red");
    assert_eq!(rgba8(&s, 10, 13)[3], 0, "bottom border of upper red");

    // First white row gets the measured fringe alpha 193 +/- 3; second white row stays opaque.
    assert_near(rgba8(&s, 10, 14)[3], 193, 3, "first white row y=14");
    assert_eq!(rgba8(&s, 10, 15)[3], 255, "second white row y=15");

    // Green stripe beside upper red stays opaque.
    assert_eq!(rgba8(&s, 20, 7)[3], 255, "green stripe x=20");
}

#[test]
fn anti_alias_off_keeps_hard_edges() {
    let mut s = stripes_doc();
    erase(&mut s, 35, 45, json!({"tolerance": 0, "antiAlias": false, "contiguous": true, "opacity": 100}));
    assert_eq!(rgba8(&s, 30, 45)[3], 0);
    assert_eq!(rgba8(&s, 39, 45)[3], 0);
    assert_eq!(rgba8(&s, 29, 45)[3], 255, "no fringe left of block 3");
    assert_eq!(rgba8(&s, 40, 45)[3], 255, "no fringe right of block 3");

    let mut s = stripes_doc();
    erase(&mut s, 10, 7, json!({"tolerance": 32, "antiAlias": false, "contiguous": true, "opacity": 100}));
    assert_eq!(rgba8(&s, 10, 13)[3], 0);
    assert_eq!(rgba8(&s, 10, 14)[3], 255, "no fringe on white row");
}

#[test]
fn lock_transparent_pixels_blends_white_row_towards_background_colour() {
    let mut s = stripes_doc();
    s.execute("tools.setColors", json!({"background": "#00ff80"})).unwrap();
    s.execute("layer.lockLayers", json!({"transparency": true})).unwrap();

    erase(&mut s, 10, 7, json!({"tolerance": 32, "antiAlias": true, "contiguous": true, "opacity": 100}));

    // Upper red becomes the background colour (0, 255, 128) at full alpha.
    assert_eq!(rgba8(&s, 10, 7), [0, 255, 128, 255], "upper red replaced with background");
    assert_eq!(rgba8(&s, 10, 13), [0, 255, 128, 255], "upper red border replaced with background");

    // White row blends towards (0, 255, 128) by the same fringe coverage (62/255 -> (193, 255, 224)).
    let px = rgba8(&s, 10, 14);
    assert_near(px[0], 193, 3, "white row R");
    assert_eq!(px[1], 255, "white row G");
    assert_near(px[2], 224, 2, "white row B");
    assert_eq!(px[3], 255, "white row alpha stays opaque");

    // Second white row and green stripe stay untouched.
    assert_eq!(rgba8(&s, 10, 15), [255, 255, 255, 255], "second white row untouched");
    assert_eq!(rgba8(&s, 20, 7), [30, 180, 60, 255], "green stripe untouched");
}
