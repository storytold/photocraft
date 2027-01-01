//! #18064: on 8- and 16-bit RGB the Magic Eraser matches a colour when every channel is within
//! the Tolerance T and every halved channel pair `⌊(R − G)/2⌋`, `⌊(G − B)/2⌋`, `⌊(B − R)/2⌋`
//! moved by at most ⌊T/2⌋, all on 8-bit levels. Expected values are the reference
//! application's measurements from the issue.

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn document(w: i32, h: i32, mode: &str, depth: u32, background: [u8; 3]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h, "mode": mode, "depth": depth, "background": hex(background)})).unwrap();
    s
}

/// Fills `r` of the active layer with the opaque float colour `rgb`.
fn paint(s: &mut Session, r: Rect, rgb: [f32; 3]) {
    s.edit("setup", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let px = photocraft_raster::from_rgba(&surf.format(), [rgb[0], rgb[1], rgb[2], 1.0]);
        surf.fill_rect(r, &px);
        Ok(())
    })
    .unwrap();
}

/// A 10 x 10 patch at `x` (y 10..20).
fn patch(s: &mut Session, x: i32, rgb: [f32; 3]) {
    paint(s, Rect::new(x, 10, x + 10, 20), rgb);
}

fn erase(s: &mut Session, tolerance: i32, options: Value) {
    let mut p = json!({"x": 0, "y": 0, "tolerance": tolerance, "contiguous": false, "antiAlias": false});
    p.as_object_mut().unwrap().extend(options.as_object().unwrap().clone());
    s.execute("paint.magicEraser", p).unwrap();
}

fn alpha(s: &Session, x: i32, y: i32) -> f32 {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)[3]
}

fn level8(c: [u8; 3]) -> [f32; 3] {
    c.map(|v| f32::from(v) / 255.0)
}

/// Patches of 8-bit `colours` side by side on a background of `seed`; true where a patch is erased.
fn erased_8bit(seed: [u8; 3], colours: &[[u8; 3]], tolerance: i32, options: Value) -> Vec<bool> {
    let mut s = document(10 + 20 * colours.len() as i32, 30, "rgb", 8, seed);
    for (i, c) in colours.iter().enumerate() {
        patch(&mut s, 10 + 20 * i as i32, level8(*c));
    }
    erase(&mut s, tolerance, options);
    (0..colours.len()).map(|i| alpha(&s, 15 + 20 * i as i32, 15) == 0.0).collect()
}

#[test]
fn random_colours_around_a_red_seed_follow_the_reference_in_8_bit() {
    let seed = [200, 40, 70];
    let at_20 = [[216, 35, 69], [209, 28, 72], [210, 29, 73], [197, 54, 88]];
    assert_eq!(erased_8bit(seed, &at_20, 20, json!({})), [true; 4], "Tolerance 20 erases {at_20:?}");
    let at_15 = [[211, 37, 82], [202, 38, 57]];
    assert_eq!(erased_8bit(seed, &at_15, 15, json!({})), [false; 2], "Tolerance 15 keeps {at_15:?}");
}

#[test]
fn grey_families_stop_where_the_reference_stops() {
    // (last erased, first kept) for the change (+d, −d, 0) and (0, +d, 0) from grey 128.
    for (tolerance, opposite, single) in [(20, (10, 11), (20, 21)), (50, (25, 26), (50, 51))] {
        let colour = |d: u8, opposite: bool| if opposite { [128 + d, 128 - d, 128] } else { [128, 128 + d, 128] };
        let (o, g) = (opposite, single);
        let got = erased_8bit([128; 3], &[colour(o.0, true), colour(o.1, true), colour(g.0, false), colour(g.1, false)], tolerance, json!({}));
        assert_eq!(got, [true, false, true, false], "Tolerance {tolerance}");
    }
}

/// 16-bit levels `u` on the reference's 0..32768 scale, around grey 16384.
fn erased_16bit(colours: &[[i32; 3]], tolerance: i32) -> Vec<bool> {
    let mut s = document(10 + 20 * colours.len() as i32, 30, "rgb", 16, [0; 3]);
    let bounds = s.active().unwrap().doc.bounds();
    paint(&mut s, bounds, [16384.0 / 32768.0; 3]);
    for (i, u) in colours.iter().enumerate() {
        patch(&mut s, 10 + 20 * i as i32, u.map(|u| u as f32 / 32768.0));
    }
    erase(&mut s, tolerance, json!({}));
    (0..colours.len()).map(|i| alpha(&s, 15 + 20 * i as i32, 15) == 0.0).collect()
}

#[test]
fn sixteen_bit_rgb_compares_the_same_8_bit_levels() {
    let opposite = |d: i32| [16384 + d, 16384 - d, 16384];
    assert_eq!(erased_16bit(&[opposite(1408), opposite(1472)], 20), [true, false], "Tolerance 20");
    assert_eq!(erased_16bit(&[opposite(3328), opposite(3392)], 50), [true, false], "Tolerance 50");
    assert_eq!(erased_16bit(&[[16384, 16384 + 2696, 16384], [16384, 16384 + 2700, 16384]], 20), [true, false], "green alone, Tolerance 20");
}

#[test]
fn grayscale_keeps_one_level_within_the_tolerance() {
    for depth in [8, 16] {
        // New Document converts a managed 8-bit gray fill through the gray profile, so set the
        // seed level directly instead of relying on how the fill is converted.
        let mut s = document(50, 30, "grayscale", depth, [255; 3]);
        let bounds = s.active().unwrap().doc.bounds();
        paint(&mut s, bounds, [100.0 / 255.0; 3]);
        patch(&mut s, 10, [120.0 / 255.0; 3]);
        patch(&mut s, 30, [121.0 / 255.0; 3]);
        erase(&mut s, 20, json!({}));
        assert_eq!((alpha(&s, 15, 15), alpha(&s, 35, 15)), (0.0, 1.0), "{depth}-bit");
    }
    // At Tolerance 0 a 16-bit value erases with every value of the seed's 8-bit level.
    let mut s = document(30, 30, "grayscale", 16, [100; 3]);
    patch(&mut s, 10, [(100.0 + 0.3) / 255.0; 3]);
    erase(&mut s, 0, json!({}));
    assert_eq!(alpha(&s, 15, 15), 0.0);
}

#[test]
fn anti_alias_keeps_the_same_colours() {
    let seed = [200, 40, 70];
    let colours = [[216, 35, 69], [197, 54, 88], [211, 37, 82], [202, 38, 57]];
    let tolerance = |i: usize| if i < 2 { 20 } else { 15 };
    for (i, c) in colours.iter().enumerate() {
        let plain = erased_8bit(seed, &[*c], tolerance(i), json!({}));
        let smooth = erased_8bit(seed, &[*c], tolerance(i), json!({"antiAlias": true}));
        assert_eq!(plain, smooth, "{c:?}");
    }
}
