//! #17532: `paint.gradient {"mode":"clear"}` erases the layer by the gradient's strength. Reference:
//! at 100 % every pixel becomes alpha 0; at 50 % alpha halves and the colour stays, for red
//! (255,0,0), orange (200,100,50) and a half-transparent blue, in every depth. The unmeasured
//! cases (a mask or channel target, Lock Transparent Pixels) are refused.

use serde_json::{Value, json};

use crate::Session;

/// A 16×8 transparent document whose layer is filled with `color` at `opacity`.
fn filled(depth: u32, color: &str, opacity: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 8, "depth": depth, "background": "transparent"})).unwrap();
    s.execute("paint.bucket", json!({"x": 0, "y": 0, "color": color, "opacity": opacity})).unwrap();
    s
}

fn clear(s: &mut Session, opacity: u32) {
    try_clear(s, opacity, json!("pixels")).unwrap();
}

fn try_clear(s: &mut Session, opacity: u32, target: Value) -> crate::Result<Value> {
    s.execute(
        "paint.gradient",
        json!({"colors": ["#000000", "#ffffff"], "from": [0, 4], "to": [16, 4], "mode": "clear", "opacity": opacity, "dither": false, "target": target}),
    )
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.entries().len()
}

fn pixels(s: &Session) -> Vec<[f32; 4]> {
    let d = s.active().unwrap();
    let l = d.doc.layer(d.active_layer.unwrap()).unwrap();
    let photocraft_doc::LayerContent::Raster(surface) = &l.content else { panic!("a pixel layer") };
    (0..8).flat_map(|y| (0..16).map(move |x| (x, y))).map(|(x, y)| surface.rgba(x, y)).collect()
}

#[test]
fn clear_at_full_opacity_leaves_every_pixel_transparent() {
    for depth in [8, 16, 32] {
        let mut s = filled(depth, "#ff0000", 100);
        assert!(pixels(&s).iter().all(|p| p[3] > 0.99), "{depth}-bit: the layer starts opaque");
        clear(&mut s, 100);
        assert!(pixels(&s).iter().all(|p| p[3] < 0.5 / 255.0), "{depth}-bit: {:?}", pixels(&s)[0]);
    }
}

#[test]
fn clear_at_half_opacity_halves_alpha_and_keeps_the_colour() {
    for depth in [8, 16, 32] {
        for (color, opacity) in [("#ff0000", 100), ("#c86432", 100), ("#0000ff", 25)] {
            let mut s = filled(depth, color, opacity);
            let before = pixels(&s);
            clear(&mut s, 50);
            for (b, a) in before.iter().zip(pixels(&s)) {
                assert!((a[3] - b[3] * 0.5).abs() <= 1.0 / 255.0, "{depth}-bit {color}: alpha {} from {}", a[3], b[3]);
                for c in 0..3 {
                    assert!((a[c] - b[c]).abs() <= 1.0 / 255.0, "{depth}-bit {color}: colour {a:?} from {b:?}");
                }
            }
        }
    }
}

#[test]
fn clear_keeps_the_alpha_outside_the_selection() {
    let mut s = filled(8, "#ff0000", 100);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 8, "height": 8})).unwrap();
    clear(&mut s, 100);
    let p = pixels(&s);
    assert!(p[0][3] < 0.5 / 255.0, "inside the selection is erased: {:?}", p[0]);
    assert!(p[12][3] > 0.99, "outside the selection is kept: {:?}", p[12]);
}

#[test]
fn clear_on_a_mask_or_channel_is_an_error_and_records_nothing() {
    let mut s = filled(8, "#ff0000", 100);
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.new", json!({})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    let before = steps(&s);
    for target in [json!("mask"), json!("quickMask"), json!({"channel": 0})] {
        let err = try_clear(&mut s, 100, target.clone()).expect_err("clear on a mask or channel");
        assert!(err.to_string().contains("clear"), "{target}: {err}");
        assert_eq!(steps(&s), before, "{target}: no History step");
    }
}

#[test]
fn clear_with_locked_transparency_is_an_error_and_keeps_the_layer() {
    let mut s = filled(8, "#ff0000", 100);
    s.execute("layer.lockLayers", json!({"transparency": true})).unwrap();
    let (before, history) = (pixels(&s), steps(&s));
    let err = try_clear(&mut s, 100, json!("pixels")).expect_err("clear with locked transparency");
    assert!(err.to_string().contains("clear"), "{err}");
    assert_eq!(pixels(&s), before, "the layer is unchanged");
    assert_eq!(steps(&s), history, "no History step");
}
