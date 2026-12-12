//! #14346: the destructive Image > Adjustments > Brightness/Contrast with Use Legacy scales
//! contrast about the mean luma (0.30 R + 0.59 G + 0.11 B) of the pixels it changes (only the
//! selected ones when there is a selection), not about middle gray. Contrast 100 is a threshold at
//! that pivot, contrast -100 a flat fill with it, and brightness is added before contrast, which
//! is about the pivot of the original pixels. Numbers measured in the reference application on the
//! document [`strips`] builds (mean luma about 165) must come out within one level.

use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

const BC: &str = "image.adjustments.brightnessContrast";

/// The measured document: 340 x 120, 17 gray strips 0, 16, ..., 240, 255 (20 px each) over colour
/// strips (200,50,50), (50,200,50), (50,50,200), (255,128,0), (30,60,90), (128,128,128), then white.
fn strips() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 340, "height": 120, "background": "white"})).unwrap();
    s.edit("strips", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fill = |surf: &mut photocraft_raster::Surface, x: i32, y0: i32, rgb: [u8; 3]| {
            let c = rgb.map(|v| f32::from(v) / 255.0);
            surf.fill_rect(Rect::new(x, y0, x + 20, y0 + 60), &[c[0], c[1], c[2], 1.0]);
        };
        for i in 0..17 {
            let g = if i == 16 { 255 } else { (i * 16) as u8 };
            fill(surf, i * 20, 0, [g; 3]);
        }
        let colours = [[200, 50, 50], [50, 200, 50], [50, 50, 200], [255, 128, 0], [30, 60, 90], [128, 128, 128]];
        for (i, c) in colours.iter().enumerate() {
            fill(surf, i as i32 * 20, 60, *c);
        }
        Ok(())
    })
    .unwrap();
    s
}

fn bc(s: &mut Session, brightness: i32, contrast: i32) {
    s.execute(BC, json!({"brightness": brightness, "contrast": contrast, "legacy": true})).unwrap();
}

/// The active layer's pixel at `x`, `y` in 8-bit levels.
fn level(s: &Session, x: i32, y: i32) -> [i32; 3] {
    let st = s.active().unwrap();
    let px = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y);
    [0, 1, 2].map(|c| (px[c] * 255.0).round() as i32)
}

/// The gray strip holding input level `g` (0, 16, ..., 240, 255).
fn gray_x(g: i32) -> i32 {
    (if g == 255 { 16 } else { g / 16 }) * 20 + 10
}

fn near(got: [i32; 3], want: i32) {
    assert!(got.iter().all(|v| (v - want).abs() <= 1), "got {got:?}, want about {want}");
}

#[test]
fn contrast_up_pivots_at_the_mean_luma_not_at_middle_gray() {
    let mut s = strips();
    bc(&mut s, 0, 50);
    near(level(&s, gray_x(128), 10), 91);
}

#[test]
fn contrast_down_pulls_the_extremes_toward_the_mean_luma() {
    let mut s = strips();
    bc(&mut s, 0, -50);
    near(level(&s, gray_x(0), 10), 82);
    near(level(&s, gray_x(255), 10), 210);
}

#[test]
fn contrast_100_is_a_threshold_at_the_pivot() {
    let mut s = strips();
    bc(&mut s, 0, 100);
    for g in (0..=160).step_by(16) {
        near(level(&s, gray_x(g), 10), 0);
    }
    for g in [176, 192, 208, 224, 240, 255] {
        near(level(&s, gray_x(g), 10), 255);
    }
}

#[test]
fn contrast_minus_100_fills_every_pixel_with_the_pivot() {
    let mut s = strips();
    bc(&mut s, 0, -100);
    for (x, y) in [(10, 10), (330, 10), (10, 70), (50, 70), (130, 70), (330, 110)] {
        near(level(&s, x, y), 165);
        let [r, g, b] = level(&s, x, y);
        assert!(r == g && g == b, "channels differ at {x},{y}: {r} {g} {b}");
    }
}

#[test]
fn brightness_is_added_before_contrast_about_the_original_pivot() {
    let mut s = strips();
    bc(&mut s, 50, 50);
    near(level(&s, gray_x(48), 10), 32);
    near(level(&s, gray_x(64), 10), 63);
    near(level(&s, gray_x(128), 10), 191);
}

#[test]
fn brightness_alone_is_unchanged() {
    let mut s = strips();
    bc(&mut s, 50, 0);
    near(level(&s, gray_x(128), 10), 178);
}

/// A 20 x 10 document, black on the right half and `rgb` on the left.
fn half_black(rgb: [f32; 3]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 20, "height": 10, "background": "white"})).unwrap();
    s.edit("halves", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surf.fill_rect(Rect::new(0, 0, 20, 10), &[0.0, 0.0, 0.0, 1.0]);
        surf.fill_rect(Rect::new(0, 0, 10, 10), &[rgb[0], rgb[1], rgb[2], 1.0]);
        Ok(())
    })
    .unwrap();
    s
}

#[test]
fn the_pivot_is_the_mean_luma_of_the_whole_layer() {
    for (rgb, want) in [([1.0, 0.0, 0.0], 38), ([0.0, 1.0, 0.0], 75), ([0.0, 0.0, 1.0], 14), ([1.0, 1.0, 1.0], 128)] {
        let mut s = half_black(rgb);
        bc(&mut s, 0, -100);
        near(level(&s, 2, 2), want);
        near(level(&s, 17, 2), want);
    }
}

#[test]
fn with_a_selection_only_the_selected_pixels_set_the_pivot() {
    let mut s = half_black([1.0, 1.0, 1.0]);
    s.execute("select.rect", json!({"x": 10, "y": 0, "width": 10, "height": 10})).unwrap();
    bc(&mut s, 0, -100);
    near(level(&s, 17, 2), 0);
    // Outside the selection nothing changes.
    near(level(&s, 2, 2), 255);
}

#[test]
fn adjustment_layers_keep_the_fixed_pivot() {
    use photocraft_compose::{Buffer, adjust};
    // Contrast -100 on an adjustment layer is a flat 128, whatever the pixels around it.
    let adj = photocraft_doc::Adjustment::BrightnessContrast { brightness: 0.0, contrast: -100.0, legacy: true };
    let mut buf = Buffer { rect: Rect::new(0, 0, 2, 1), px: vec![[1.0, 1.0, 1.0, 1.0], [0.0, 0.0, 0.0, 1.0]] };
    adjust::apply_depth(&adj, &mut buf, adjust::Transfer::Srgb, None);
    for p in &buf.px {
        assert!(((p[0] * 255.0).round() as i32 - 128).abs() <= 1, "{p:?}");
    }
}

#[test]
fn contrast_below_minus_50_needs_the_legacy_mode() {
    let mut s = strips();
    assert!(s.execute(BC, json!({"contrast": -100})).is_err());
    assert!(s.execute(BC, json!({"contrast": -101, "legacy": true})).is_err());
    assert!(s.execute(BC, json!({"contrast": -100, "legacy": true})).is_ok());
}

/// The smart filter is outside #14346's scope: it keeps the fixed pivot (like an adjustment layer),
/// so a saved document does not change when it re-renders.
#[test]
fn smart_filter_keeps_the_fixed_pivot() {
    let mut s = half_black([1.0, 0.0, 0.0]);
    let st = s.active().unwrap();
    let surf = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().clone();
    let p = json!({"brightness": 0, "contrast": -100, "legacy": true});
    let out = crate::adjust_cmds::adjust_as_filter("brightnessContrast", &p, &surf, None).unwrap().unwrap();
    near([0, 1, 2].map(|c| (out.rgba(2, 2)[c] * 255.0).round() as i32), 128);
    // The destructive command pivots at the mean luma (38) on the same pixels.
    bc(&mut s, 0, -100);
    near(level(&s, 2, 2), 38);
}
