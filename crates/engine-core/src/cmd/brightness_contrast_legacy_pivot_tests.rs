//! Regression for #14346: destructive legacy Brightness/Contrast on 8-bit RGB scales
//! contrast about the mean luma of the affected pixels. Fixtures are original strips generated
//! below, and expectations come from their input levels and the documented adjustment equation.

use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

const BC: &str = "image.adjustments.brightnessContrast";

// Nine equal-area strips generated from our own RGB inputs. The first six are gray.
const STRIPS: [[u8; 3]; 9] = [[24; 3], [72; 3], [128; 3], [184; 3], [232; 3], [255; 3], [220, 160, 60], [30, 200, 160], [200, 220, 255]];
const STRIP_WIDTH: i32 = 12;
const STRIP_HEIGHT: i32 = 8;

fn strips() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": STRIP_WIDTH * STRIPS.len() as i32, "height": STRIP_HEIGHT, "background": "white"})).unwrap();
    s.edit("strips", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for (i, rgb) in STRIPS.iter().enumerate() {
            let [r, g, b] = rgb.map(|v| f32::from(v) / 255.0);
            let x = i as i32 * STRIP_WIDTH;
            surf.fill_rect(Rect::new(x, 0, x + STRIP_WIDTH, STRIP_HEIGHT), &[r, g, b, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    s
}

/// The documented 0.30 R + 0.59 G + 0.11 B equation, evaluated in 8-bit level units.
fn luma([r, g, b]: [f64; 3]) -> f64 {
    (30.0 * r + 59.0 * g + 11.0 * b) / 100.0
}

fn strip_pivot() -> f64 {
    // Every pixel is opaque, there is no selection, and the strips have equal area.
    STRIPS.iter().map(|rgb| luma(rgb.map(f64::from))).sum::<f64>() / STRIPS.len() as f64
}

/// The documented affine curve in level units, with gain supplied by the test case.
/// The surface quantizes the clamped result to an 8-bit level.
fn curve_level(input: u8, brightness: i32, gain: f64) -> i32 {
    let pivot = strip_pivot();
    (pivot + gain * (f64::from(input) + f64::from(brightness) - pivot)).clamp(0.0, 255.0).round() as i32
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

fn strip_level(s: &Session, index: usize) -> [i32; 3] {
    level(s, index as i32 * STRIP_WIDTH + STRIP_WIDTH / 2, STRIP_HEIGHT / 2)
}

fn near(got: [i32; 3], want: i32) {
    assert!(got.iter().all(|v| (v - want).abs() <= 1), "got {got:?}, want about {want}");
}

#[test]
fn contrast_up_pivots_at_the_mean_luma_not_at_middle_gray() {
    let mut s = strips();
    bc(&mut s, 0, 50);
    near(strip_level(&s, 2), curve_level(STRIPS[2][0], 0, 2.0));
}

#[test]
fn contrast_down_pulls_the_extremes_toward_the_mean_luma() {
    let mut s = strips();
    bc(&mut s, 0, -50);
    for i in [0, 5] {
        near(strip_level(&s, i), curve_level(STRIPS[i][0], 0, 0.5));
    }
}

#[test]
fn contrast_100_is_a_threshold_at_the_pivot() {
    let mut s = strips();
    bc(&mut s, 0, 100);
    let threshold = strip_pivot().round();
    for (i, rgb) in STRIPS.iter().enumerate() {
        let expected = rgb.map(|channel| if f64::from(channel) >= threshold { 255 } else { 0 });
        assert_eq!(strip_level(&s, i), expected, "threshold on strip {i}");
    }
}

#[test]
fn contrast_minus_100_fills_every_pixel_with_the_pivot() {
    let mut s = strips();
    bc(&mut s, 0, -100);
    for i in 0..STRIPS.len() {
        let got = strip_level(&s, i);
        near(got, strip_pivot().round() as i32);
        assert!(got.iter().all(|&channel| channel == got[0]), "strip {i} is not gray: {got:?}");
    }
}

#[test]
fn brightness_is_added_before_contrast_about_the_original_pivot() {
    let mut s = strips();
    bc(&mut s, 50, 50);
    for i in [1, 2, 3] {
        near(strip_level(&s, i), curve_level(STRIPS[i][0], 50, 2.0));
    }
}

#[test]
fn brightness_is_added_before_negative_contrast_too() {
    let mut s = strips();
    bc(&mut s, 50, -50);
    for i in [0, 2, 5] {
        near(strip_level(&s, i), curve_level(STRIPS[i][0], 50, 0.5));
    }
}

#[test]
fn brightness_alone_is_unchanged() {
    let mut s = strips();
    bc(&mut s, 50, 0);
    near(strip_level(&s, 2), curve_level(STRIPS[2][0], 50, 1.0));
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
    for rgb in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 1.0, 1.0]] {
        let want = (luma(rgb.map(|channel| 255.0 * f64::from(channel))) / 2.0).round() as i32;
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
    let out = crate::adjust_cmds::adjust_as_filter("brightnessContrast", &p, &surf, None, false, None).unwrap().unwrap();
    near([0, 1, 2].map(|c| (out.rgba(2, 2)[c] * 255.0).round() as i32), 128);
    // The destructive command uses the mean luma of an equal-area red and black pair.
    bc(&mut s, 0, -100);
    near(level(&s, 2, 2), (luma([255.0, 0.0, 0.0]) / 2.0).round() as i32);
}

#[test]
fn a_smart_objects_cached_pixels_do_not_set_the_preview_pivot() {
    use crate::adjust_cmds::legacy_contrast_pivot_at_full_size;
    let mut s = strips();
    let params = json!({"legacy": true, "contrast": 40});
    assert!(legacy_contrast_pivot_at_full_size(&s, &params).is_some());
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let st = s.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert!(matches!(&layer.content, photocraft_doc::LayerContent::Smart(smart) if smart.cache.is_some()));
    assert_eq!(legacy_contrast_pivot_at_full_size(&s, &params), None);
}

/// A preview's scratch session runs the command on a reduced proxy with the pivot measured on the
/// full-size document: legacy Brightness/Contrast takes it in place of its own measurement, which
/// [`crate::adjust_cmds::legacy_contrast_pivot_at_full_size`] gives as the command takes it; the
/// modern curve ignores it.
#[test]
fn a_preview_pivot_stands_in_for_the_measurement() {
    let mut s = strips();
    let measured = crate::adjust_cmds::legacy_contrast_pivot_at_full_size(&s, &json!({"legacy": true})).expect("8-bit RGB pixels");
    assert_eq!((measured * 255.0).round() as i32, strip_pivot().round() as i32);
    s.set_preview_legacy_contrast_pivot(Some(Some(50.0 / 255.0)));
    bc(&mut s, 0, -100);
    near(strip_level(&s, 5), 50);

    let modern = json!({"brightness": 0, "contrast": 60});
    let mut plain = strips();
    plain.execute(BC, modern.clone()).unwrap();
    let mut preset = strips();
    preset.set_preview_legacy_contrast_pivot(Some(Some(50.0 / 255.0)));
    preset.execute(BC, modern).unwrap();
    for i in 0..STRIPS.len() {
        assert_eq!(strip_level(&preset, i), strip_level(&plain, i), "strip {i}");
    }
}

#[test]
fn cancelled_legacy_measurement_stops_before_applying_the_adjustment() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 768, "height": 32, "background": "white"})).unwrap();
    let ctx = crate::jobs::JobCtx::new();
    // Three tiles. Cancel on the second tile check, without timing the Rayon workers.
    ctx.cancel_at_check(2);
    s.set_inline_job_ctx(Some(ctx.clone()));
    let result = s.execute(BC, json!({"legacy": true, "brightness": -40, "contrast": 10}));
    s.set_inline_job_ctx(None);
    assert!(matches!(result, Err(crate::EngineError::Cancelled)));
    assert_eq!(level(&s, 0, 0), [255; 3]);
    // Without contrast the edit should do only the usual cancellation checks, just as
    // with a preset pivot. A full-size measurement adds one check per tile.
    let checks = |s: &mut Session| {
        let ctx = crate::jobs::JobCtx::new();
        s.set_inline_job_ctx(Some(ctx.clone()));
        bc(s, -40, 0);
        s.set_inline_job_ctx(None);
        ctx.checks()
    };
    let brightness_only = checks(&mut s);
    assert_eq!(level(&s, 0, 0), [215; 3]);
    s.set_preview_legacy_contrast_pivot(Some(None));
    assert_eq!(brightness_only, checks(&mut s));
}
