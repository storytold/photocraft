//! #17526, #18665: the Gradient tool's Dissolve paints each pixel whole or leaves it, by a fixed
//! map of the canvas shared with Edit > Fill, and counts opacity in 8-bit levels.

use serde_json::json;

use crate::Session;

const SIZE: i32 = 64;

/// A white `SIZE`-square document.
fn white() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": SIZE, "height": SIZE, "background": "white"})).unwrap();
    s
}

fn grey_values(s: &Session) -> Vec<f32> {
    let d = s.active().unwrap();
    let surface = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
    (0..SIZE).flat_map(|y| (0..SIZE).map(move |x| (x, y))).map(|(x, y)| surface.rgba(x, y)[0]).collect()
}

/// A constant black gradient in Dissolve at `opacity` percent over the whole document.
fn dissolve(s: &mut Session, opacity: f64, extra: serde_json::Value) {
    let mut p = json!({"from": [0, 32], "to": [64, 32], "colors": ["#000000", "#000000"], "mode": "dissolve", "opacity": opacity, "dither": false});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    s.execute("paint.gradient", p).unwrap();
}

fn painted(s: &Session) -> Vec<bool> {
    grey_values(s).iter().map(|v| *v < 0.5).collect()
}

fn share(p: &[bool]) -> f32 {
    p.iter().filter(|b| **b).count() as f32 / p.len() as f32
}

#[test]
fn dissolve_below_full_opacity_gives_whole_pixels_in_about_the_opacity_share() {
    for (percent, want) in [(25.0, 0.25), (50.0, 0.5), (75.0, 0.75)] {
        let mut s = white();
        dissolve(&mut s, percent, json!({}));
        let v = grey_values(&s);
        assert!(v.iter().all(|v| *v < 0.001 || *v > 0.999), "{percent}%: a pixel is between painted and untouched");
        assert!((share(&painted(&s)) - want).abs() < 0.03, "{percent}%: share {}", share(&painted(&s)));
    }
}

#[test]
fn the_same_pixels_are_painted_whatever_the_drag_or_the_history() {
    let mut a = white();
    dissolve(&mut a, 50.0, json!({}));
    let mut b = white();
    dissolve(&mut b, 50.0, json!({"from": [5, 60], "to": [50, 3]}));
    assert_eq!(painted(&a), painted(&b), "another drag");
    let mut c = white();
    dissolve(&mut c, 50.0, json!({"from": [32, 0], "to": [32, 64]}));
    assert_eq!(painted(&a), painted(&c), "a vertical drag");
}

#[test]
fn a_second_draw_at_the_same_opacity_paints_no_new_pixel() {
    let mut s = white();
    dissolve(&mut s, 50.0, json!({}));
    let once = painted(&s);
    dissolve(&mut s, 50.0, json!({}));
    assert_eq!(painted(&s), once);
}

#[test]
fn a_pixel_painted_at_a_level_is_painted_at_every_higher_one() {
    let mut last = vec![false; (SIZE * SIZE) as usize];
    for level in [1.0, 20.0, 64.0, 128.0, 191.0, 254.0] {
        let mut s = white();
        dissolve(&mut s, level * 100.0 / 255.0, json!({}));
        let now = painted(&s);
        assert!(last.iter().zip(&now).all(|(was, is)| !*was || *is), "level {level} lost a pixel");
        last = now;
    }
    let mut s = white();
    dissolve(&mut s, 100.0, json!({}));
    assert!(painted(&s).iter().all(|p| *p), "100 % paints every pixel");
}

#[test]
fn opacity_is_counted_in_levels_not_whole_percent() {
    let pattern = |percent| {
        let mut s = white();
        dissolve(&mut s, percent, json!({}));
        painted(&s)
    };
    assert_eq!(pattern(50.4), pattern(50.6), "both are level 129");
    assert_ne!(pattern(50.4), pattern(50.0));
    assert_ne!(pattern(50.6), pattern(51.0));
}

#[test]
fn a_selection_limits_the_paint_to_the_same_pixels_as_the_plain_draw() {
    let mut plain = white();
    dissolve(&mut plain, 50.0, json!({}));
    let mut s = white();
    s.execute("select.rect", json!({"x": 16, "y": 16, "width": 32, "height": 32, "antiAlias": false})).unwrap();
    dissolve(&mut s, 50.0, json!({}));
    let (all, some) = (painted(&plain), painted(&s));
    for y in 0..SIZE {
        for x in 0..SIZE {
            let i = (y * SIZE + x) as usize;
            let inside = (16..48).contains(&x) && (16..48).contains(&y);
            assert_eq!(some[i], inside && all[i], "({x}, {y})");
        }
    }
}

#[test]
fn a_more_transparent_gradient_paints_fewer_pixels() {
    let mut s = white();
    s.execute(
        "paint.gradient",
        json!({"from": [0, 32], "to": [64, 32], "stops": [[0.0, "#000000"], [1.0, "#000000"]], "transparency": [[0.0, 100], [1.0, 0]], "mode": "dissolve", "dither": false}),
    )
    .unwrap();
    let p = painted(&s);
    let cols = |range: std::ops::Range<i32>| {
        let mut n = 0;
        let mut t = 0;
        for y in 0..SIZE {
            for x in range.clone() {
                n += i32::from(p[(y * SIZE + x) as usize]);
                t += 1;
            }
        }
        n as f32 / t as f32
    };
    assert!(cols(0..16) > cols(24..40) && cols(24..40) > cols(48..64), "{} {} {}", cols(0..16), cols(24..40), cols(48..64));
}

#[test]
fn gradient_and_fill_dissolve_paint_the_same_pixels() {
    let mut g = white();
    dissolve(&mut g, 50.0, json!({}));
    let mut f = white();
    f.execute("edit.fill", json!({"contents": "color", "color": "#000000", "mode": "dissolve", "opacity": 50})).unwrap();
    assert_eq!(painted(&g), painted(&f));
}

#[test]
fn dissolve_on_a_transparent_layer_paints_opaque_pixels_and_leaves_the_rest_empty() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": SIZE, "height": SIZE, "background": "transparent"})).unwrap();
    dissolve(&mut s, 50.0, json!({}));
    let d = s.active().unwrap();
    let surface = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
    let alphas: Vec<f32> = (0..SIZE).flat_map(|y| (0..SIZE).map(move |x| surface.rgba(x, y)[3])).collect();
    assert!(alphas.iter().all(|a| *a < 0.001 || *a > 0.999));
    assert!(alphas.iter().any(|a| *a > 0.999) && alphas.iter().any(|a| *a < 0.001));
}

#[test]
fn full_opacity_dissolve_equals_normal() {
    let mut d = white();
    dissolve(&mut d, 100.0, json!({}));
    let mut n = white();
    dissolve(&mut n, 100.0, json!({"mode": "normal"}));
    assert_eq!(grey_values(&d), grey_values(&n));
}

/// Black to transparent in Dissolve at `opacity` percent on a white document of `depth` bits.
fn fading_dissolve(depth: u32, opacity: f64) -> Vec<bool> {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": SIZE, "height": SIZE, "depth": depth, "background": "white"})).unwrap();
    let params = json!({"from": [0, 32], "to": [64, 32], "stops": [[0.0, "#000000"], [1.0, "#000000"]], "transparency": [[0.0, 100], [1.0, 0]],
        "mode": "dissolve", "opacity": opacity, "dither": false});
    s.execute("paint.gradient", params).unwrap();
    painted(&s)
}

/// The 16-bit Classic gradient's 50 % coverage step (8-bit 128) is Normal's: Dissolve's strength
/// stays the same at every depth and never falls as the opacity rises.
#[test]
fn a_fading_dissolve_at_half_opacity_paints_the_same_pixels_in_16_bit() {
    let eight = fading_dissolve(8, 50.0);
    assert_eq!(fading_dissolve(16, 50.0), eight, "16-bit paints the 8-bit pixels");
    let above = fading_dissolve(16, 50.01);
    assert!(eight.iter().zip(&above).all(|(was, is)| !*was || *is), "a higher opacity lost a pixel");
}
