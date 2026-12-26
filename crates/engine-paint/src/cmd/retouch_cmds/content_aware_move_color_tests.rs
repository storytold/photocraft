//! Content-Aware Move's Color control (#12197). Through Color 5 the moved middle stays as it was.
//! At Color 10 a brightness change shifts that middle by the mean difference of the surroundings;
//! a hue change leaves it alone. The edge band still blends. Move and Extend share the fit.

use super::*;

fn session(w: u32, h: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h, "depth": 8, "mode": "rgb"})).unwrap();
    s
}

fn paint(s: &mut Session, f: impl Fn(i32, i32) -> [u8; 3]) {
    s.edit("setup", |doc, active| {
        let b = doc.bounds();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let mut data = Vec::with_capacity(b.width() as usize * b.height() as usize * fmt.channels());
        let mut encoded = [0.0; 8];
        for y in b.y0..b.y1 {
            for x in b.x0..b.x1 {
                let px = f(x, y);
                let rgba = [px[0] as f32 / 255.0, px[1] as f32 / 255.0, px[2] as f32 / 255.0, 1.0];
                let channels = photocraft_raster::from_rgba_into(&fmt, rgba, &mut encoded);
                data.extend_from_slice(&encoded[..channels]);
            }
        }
        surf.write_region(b, &data);
        Ok(())
    })
    .unwrap();
}

fn levels(s: &Session, x: i32, y: i32) -> [i32; 3] {
    let d = s.active().unwrap();
    let px = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y);
    [0, 1, 2].map(|c| (px[c] * 255.0).round() as i32)
}

fn select_and_move(s: &mut Session, [x, y]: [i32; 2], side: i32, dx: i32, color: u64, mode: &str) {
    s.execute("select.rect", json!({"x": x, "y": y, "width": side, "height": side})).unwrap();
    s.execute("paint.contentAwareMove", json!({"offset": [dx, 0], "structure": 4, "color": color, "mode": mode})).unwrap();
}

fn assert_near(got: [i32; 3], want: [i32; 3], tol: i32, what: &str) {
    for (c, (g, w)) in got.iter().zip(want).enumerate() {
        assert!((g - w).abs() <= tol, "{what} channel {c}: {got:?} vs {want:?} (±{tol})");
    }
}

#[test]
fn the_core_fit_shifts_brightness_and_leaves_a_hue_alone() {
    let grey = vec![130.0 / 255.0; 3];
    let bright = vec![176.0 / 255.0; 3];
    assert_eq!(cam_core_fit(3, &grey, &bright, 5, None), vec![(1.0, 0.0); 3], "color 5 does not move the middle");
    let bias = (176.0 - 130.0) / 255.0;
    for (g, b) in cam_core_fit(3, &grey, &bright, 10, None) {
        assert!((g - 1.0).abs() < 1e-5 && (b - bias).abs() < 1e-5, "color 10 is gain 1 plus the mean difference");
    }
    // Grey onto the green: the channels disagree, so the middle is copied.
    let green = vec![40.0 / 255.0, 160.0 / 255.0, 60.0 / 255.0];
    assert_eq!(cam_core_fit(3, &grey, &green, 10, None), vec![(1.0, 0.0); 3]);
    // One colour channel is a brightness change. Alpha is copied, not fitted.
    let from = vec![200.0 / 255.0, 200.0 / 255.0, 200.0 / 255.0, 1.0];
    let to = vec![51.0 / 255.0, 51.0 / 255.0, 51.0 / 255.0, 0.25];
    let gb = cam_core_fit(4, &from, &to, 10, Some(3));
    assert_eq!(gb[3], (1.0, 0.0), "alpha is copied");
    let expect = (51.0 - 200.0) / 255.0;
    assert!((gb[0].1 - expect).abs() < 1e-5 && gb[0].0 == 1.0);
    assert_eq!(cam_core_fit(1, &[200.0 / 255.0], &[51.0 / 255.0], 10, None)[0].0, 1.0);
}

// Each move solves a fill, which takes a second or more, so each case is a test of its own (#19510). The
// landing is made by the same code in Move and Extend (`run_move` step 1); Extend skips Move's second fill,
// of the old place, so a case that only reads the landing runs as Extend.

/// A 40×40 piece of a checker (10 px cells, 60 and 200) moved 170 px onto `ground`, on a document 300 px
/// wide and `height` high: the pixel `x` px into the landing, on its middle row.
///
/// The landing is in the middle of its fill's window (200×200, less on a lower document), which holds
/// only `ground`, as in the 800×600 document the reference was measured on.
fn checker_moved(ground: [u8; 3], height: u32, color: u64) -> impl Fn(i32) -> [i32; 3] {
    let mut s = session(300, height);
    let top = (height as i32 - 40) / 2;
    paint(&mut s, |x, y| if x >= 60 { ground } else { [if (x / 10 + (y - top + 10).div_euclid(10)).rem_euclid(2) == 0 { 60 } else { 200 }; 3] });
    select_and_move(&mut s, [10, top], 40, 170, color, "extend");
    move |x| levels(&s, 180 + x, top + 20)
}

const GREEN: [u8; 3] = [40, 160, 60];

/// The checker cells the landing's middle shows, by px into it.
const MIDDLE: [(i32, i32); 5] = [(10, 200), (15, 200), (20, 60), (25, 60), (30, 200)];

// The edge band's values are the reference's for this selection dropped on this green (#12592).

#[test]
fn color_zero_on_green_keeps_the_checker_and_blends_the_edge() {
    let at = checker_moved(GREEN, 60, 0);
    for (x, v) in MIDDLE {
        assert_eq!(at(x), [v, v, v], "color 0 keeps the checker {x} px in");
    }
    assert_near(at(5), [58, 78, 61], 20, "5 px in");
    assert_near(at(35), [143, 182, 149], 20, "35 px in");
}

#[test]
fn color_ten_on_green_leaves_the_middle_and_blends_the_edge() {
    // With the full window: the fill 35 px in changes by more than the tolerance on a lower document,
    // or with the landing 10 px off the middle.
    let at = checker_moved(GREEN, 200, 10);
    // Not a green tint: within ±5 of the content.
    for (x, v) in MIDDLE {
        assert_near(at(x), [v, v, v], 5, "color 10 middle");
    }
    assert_near(at(5), [55, 86, 60], 20, "5 px in");
    assert_near(at(30), [188, 197, 189], 20, "30 px in");
    assert_near(at(35), [134, 181, 142], 20, "35 px in");
}

#[test]
fn a_brightness_change_shifts_the_middle_only_past_color_five() {
    // The checker around the content has a mean of 130: onto 173 that is the +43 measured on the
    // reference (#12197), in light and dark cells alike.
    let at = checker_moved([173; 3], 60, 10);
    let (light, dark) = (at(10), at(20));
    assert!((230..=252).contains(&light[0]), "color 10 light cell: {light:?}");
    assert!((90..=112).contains(&dark[0]), "color 10 dark cell: {dark:?}");
    assert_eq!(light, [light[0]; 3]);
    assert_eq!(dark, [dark[0]; 3]);
}

/// A flat 204 patch moved onto 51, read in the middle of the landing (#12197).
fn flat_moved(color: u64, mode: &str) -> [i32; 3] {
    let mut s = session(100, 44);
    paint(&mut s, |x, _| if x < 50 { [204; 3] } else { [51; 3] });
    select_and_move(&mut s, [10, 10], 24, 50, color, mode);
    levels(&s, 72, 22)
}

#[test]
fn a_flat_patch_keeps_its_level_at_color_three() {
    assert_eq!(flat_moved(3, "extend"), [204; 3]);
}

#[test]
fn a_flat_patch_matches_the_new_surroundings_at_color_ten() {
    for mode in ["move", "extend"] {
        assert_eq!(flat_moved(10, mode), [51; 3], "{mode}");
    }
}

#[test]
fn the_band_takes_no_colour_from_transparent_content() {
    // The hidden RGB of a pixel with alpha 0 does not show through the blend (#20993 review).
    for depth in 0..=5 {
        assert_eq!(blend_band(0.9, 0.2, depth, 0.0), 0.2, "transparent content at depth {depth}");
    }
    // Opaque content keeps its share, growing with the depth; half-transparent content half of it.
    assert!(blend_band(0.9, 0.2, 5, 1.0) > blend_band(0.9, 0.2, 2, 1.0));
    let (half, full) = (blend_band(0.9, 0.2, 5, 0.5) - 0.2, blend_band(0.9, 0.2, 5, 1.0) - 0.2);
    assert!((half * 2.0 - full).abs() < 1e-6);
}

#[test]
fn the_band_colour_of_a_resampled_edge_ignores_the_hidden_rgb_of_transparent_neighbours() {
    // Two pixels side by side: dark and opaque, bright and fully transparent. Sampled halfway between them.
    let rect = Rect::new(0, 0, 2, 1);
    let src = |alpha: f32| Region { rect, ch: 4, data: vec![0.2, 0.2, 0.2, 1.0, 1.0, 1.0, 1.0, alpha] };
    let halfway = shift(0.5, 0.0);
    let one = Rect::new(0, 0, 1, 1);
    let plain = resample(&src(0.0), &halfway, one);
    let band = resample_straight(&src(0.0), &halfway, one, Some(3));
    assert!(plain.data[0] > 0.5, "the plain resample mixes the transparent pixel's bright RGB in: {:?}", plain.data);
    assert!(band.data[0] < plain.data[0], "the band colour takes less of it: {:?}", band.data);
    assert!((band.data[0] - 0.2).abs() < 1e-5, "all of the colour comes from the opaque pixel: {:?}", band.data);
    assert!((band.data[3] - plain.data[3]).abs() < 1e-6, "the alpha is the same mix");
    // Opaque content is unchanged.
    let opaque = resample_straight(&src(1.0), &halfway, one, Some(3));
    let same = resample(&src(1.0), &halfway, one);
    assert!(opaque.data.iter().zip(&same.data).all(|(a, b)| (a - b).abs() < 1e-5), "{:?} vs {:?}", opaque.data, same.data);
}

#[test]
fn the_band_colour_keeps_float_values_above_one_like_the_plain_resample() {
    // A 32-bit float document holds values over 1.0: the band colour must match the core's, not clip to 1.0.
    let rect = Rect::new(0, 0, 2, 1);
    let src = Region { rect, ch: 4, data: vec![3.0, 2.0, 1.5, 1.0, 3.0, 2.0, 1.5, 1.0] };
    let halfway = shift(0.5, 0.0);
    let one = Rect::new(0, 0, 1, 1);
    let band = resample_straight(&src, &halfway, one, Some(3));
    let plain = resample(&src, &halfway, one);
    assert!(band.data[..3].iter().zip(&plain.data[..3]).all(|(a, b)| (a - b).abs() < 1e-5), "{:?} vs {:?}", band.data, plain.data);
    assert!(band.data[0] > 1.0, "{:?}", band.data);
}

#[test]
fn the_band_colour_keeps_negative_float_values_like_the_plain_resample() {
    // A 32-bit float document can hold colour below 0.0: the band keeps it signed until the blend, as the core does.
    let rect = Rect::new(0, 0, 2, 1);
    let src = Region { rect, ch: 4, data: vec![-0.5, -0.25, 0.5, 1.0, -0.5, -0.25, 0.5, 0.5] };
    let halfway = shift(0.5, 0.0);
    let one = Rect::new(0, 0, 1, 1);
    let band = resample_straight(&src, &halfway, one, Some(3));
    assert!((band.data[0] + 0.5).abs() < 1e-5 && (band.data[1] + 0.25).abs() < 1e-5, "{:?}", band.data);
}
